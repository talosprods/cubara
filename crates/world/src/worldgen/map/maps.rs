//! [`Maps`]: the one value that makes the maps of a seed and answers questions
//! about the land from them (§12, #350 part 2). The game reaches it through
//! `WorldGen::maps`; nothing in the game calls it yet (part 3).
//!
//! It holds the seed's steepness, its land field and the cache of regions
//! ([`cache`](super::cache)), and is shared by every clone of the `WorldGen` and
//! by every thread. All new functions are methods of it:
//!
//! - [`land_field`](Maps::land_field): land or sea at a place;
//! - [`ground`](Maps::ground) and [`ground_lod`](Maps::ground_lod): the height of
//!   the ground at a place on map level 3, or on the coarser level a far quad's
//!   width asks for, with the rise that stands in for the streams it leaves out;
//! - [`surface_bound`](Maps::surface_bound): the lowest and highest the ground can
//!   be over an area, from the regions alone;
//! - [`view`](Maps::view): the regions of an area taken once, so many columns can
//!   be answered without meeting a lock;
//! - [`wanted`], [`make_next`](Maps::make_next) and [`ready`](Maps::ready): who
//!   makes regions, and when a place has what it needs. No thread of its own:
//!   the mesh workers call `make_next` (part 3).
//!
//! **Heights out** are integers: the floor of 1/256 block above sea level, taken
//! once, at the end.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock, Weak};

use super::basin::Basin;
use super::cache::{Cache, Lookup, MakerGuard, RegionKey, KEEP};
use super::fits::{self, Fits};
use super::ground::{fit_plane, Ground, GroundNode, Made, BOUND_LEVELS, FIT_REACH};
use super::lakes::LAKE_REACH;
use super::land::{
    Field, LandField, LandRules, LandSampler, NearSeas, GROUP_LEVEL_SEEN, ISLAND_LEVEL,
};
use super::level::compute_window;
use super::node::KEY_SHIFT;
use super::provisional::{ISLAND_RADIUS, ISLAND_WOBBLE};
use super::region::{assemble_patch, cut_region, Region};
use super::river_line::LineEnv;
use super::rock::{FaultLine, Side};
use super::steepness::{RangeSteepness, Steepness, LIFTS_WITHIN, REACH, TOP};
use super::tilts::Tilts;
use super::water::{ground0_area, ClimateSource, WaterEnv};
use super::{Window, LEVELS, MARGIN, REGION_NODES, SPACING};
use crate::worldgen::canyon::calm::{self, Calm, Calms};
use crate::worldgen::canyon::floor::Floors;
use crate::worldgen::canyon::ground::{ground_alone, valley_alone, Patch, Shaped};
use crate::worldgen::canyon::walls::{self as canyon_walls, Walls};
use crate::worldgen::canyon::{cells_meeting, lifts, Canyon, CellPlan, Store};
use crate::worldgen::climate::{Climate, ClimateRules, KeptClimate};
use crate::worldgen::hydro::{bed_height, Hydro};
use crate::worldgen::layers::{Layers, Squares};
use crate::worldgen::SEA_LEVEL;

/// The steepness of the land the maps are made with. #351 changes this one line
/// (and `steepness.rs`) when ranges land.
pub type Steep = RangeSteepness;

/// Blocks per kilometre.
const KM: f64 = 1000.0;
/// The sea floor under a land field value `k < 0`: `k * 130 km * 0.04` (the
/// prototype's rule for the coast and the sea: the floor follows the field).
pub(super) const SEA_FLOOR_PER_FIELD: f64 = 130.0 * KM * 0.04;
/// The rise `f` of §12.7 for drawing map level 0, 1 or 2 instead of the finer one
/// (`worldmap rise 1`): the mean of the finer level lies above the coarse node by
/// `f x steepness of the finer level x spacing of the coarser one`.
pub const RISE: [f64; 3] = [0.138, 0.165, 0.185];

/// The far quad width from which each map level is used (§12.7, decision 3):
/// below 512 map level 3, from 512 map level 2, from 2,048 map level 1.
pub const LOD_SWITCH: [i32; 2] = [512, 2048];

/// The map level a far quad of width `q` blocks reads.
pub fn lod_level(q: i32) -> usize {
    if q < LOD_SWITCH[0] {
        3
    } else if q < LOD_SWITCH[1] {
        2
    } else {
        1
    }
}

/// The maps of one seed: its steepness, its land field and the cache of regions.
pub struct Maps {
    seed: u64,
    steep: Steep,
    land: LandField,
    cache: Cache,
    /// Regions made by a caller that was not [`make_next`](Maps::make_next)
    /// (a tick, a mesh worker asking for a column): after the cold start none
    /// in flight (#350 decision 6).
    made_by_others: AtomicU64,
    /// Columns read one at a time, each with a view of its own
    /// ([`ground`](Maps::ground), [`ground_lod`](Maps::ground_lod)): what a tile
    /// or a view over an area exists to avoid. A job over an area reads none.
    single_reads: AtomicU64,
    /// Views opened ([`view`](Maps::view)): each looks up the regions of its area.
    views_opened: AtomicU64,
    /// Map level 3's fits the jobs share ([`tile`](Maps::tile)).
    fits: Fits,
    /// The list the workers make regions from, and the level-3 region of the
    /// eye it was made for ([`follow`](Maps::follow)).
    current: RwLock<Option<(RegionKey, Arc<Wanted>)>>,
    /// [`REACH`](super::steepness::REACH), unless a test measures it.
    reach: f64,
    /// Whether lakes are made (§12.18); off by default.
    lakes: bool,
    /// The giant canyons (§12.21), when these maps have them
    /// ([`with_canyons`](Maps::with_canyons)); off in the game until §12.21.11's
    /// last pull request.
    canyons: Option<Store>,
    /// The water level of each closed basin worked out, by the basin's id
    /// ([`Maps::basin_level`]): an accelerator, the level is a pure function of the
    /// basin and the maps.
    basin_levels: std::sync::Mutex<std::collections::HashMap<u64, Option<i64>>>,
    /// Whether the rock lies in layers with ore ([`with_layers`](Maps::with_layers)):
    /// then those layers, and the ground's heights that say how far rock is from the
    /// open. Off in the game, and then no job reads or prepares more than without.
    layers: Option<Layered>,
    /// The climate of the squares last asked column by column.
    kept_climate: KeptClimate,
    /// These maps themselves, for what makes a canyon's record: the river query
    /// takes a share of the maps. Weak, so the maps do not keep themselves.
    me: Weak<Maps>,
}

/// How many basin levels [`Maps::basin_level`] keeps before it starts over (chosen: far
/// more than a walk meets, about 64 KiB at most).
const BASIN_LEVELS_KEPT: usize = 4096;

/// What the maps of a world with rock layers keep of them.
#[derive(Default)]
struct Layered {
    /// Made with the first question: they are laid round the canyons' stack.
    layers: OnceLock<Layers>,
    squares: Squares,
}

impl Maps {
    pub fn new(seed: u64) -> Arc<Self> {
        Self::with_keep(seed, KEEP)
    }

    /// With the cache keeping `keep` regions of each map level before it evicts
    /// (a test uses small numbers so that eviction happens).
    pub fn with_keep(seed: u64, keep: [usize; LEVELS]) -> Arc<Self> {
        Self::build(seed, Steep::new(seed), keep, REACH, false)
    }

    /// With the share of a cell's spacing the finer levels may climb above a
    /// parent's line set to `reach` instead of [`REACH`]: `surface_bound_holds`
    /// measures how much is needed.
    pub fn with_reach(seed: u64, reach: f64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed), KEEP, reach, false)
    }

    /// The maps of a land with rock layers (§12.15), with the share of a cell's
    /// spacing the finer levels may climb set to `reach`.
    pub fn with_rock_reach(seed: u64, reach: f64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed).with_rock(), KEEP, reach, false)
    }

    /// The maps of a land whose rock has every layer of hardness 1: the proof that
    /// the rock's machinery adds nothing of its own.
    pub fn with_uniform_rock(seed: u64) -> Arc<Self> {
        Self::build(
            seed,
            Steep::new(seed).with_uniform_rock(),
            KEEP,
            REACH,
            false,
        )
    }

    /// The maps of a land with lakes (#353 part 2): the same seed, with the climb
    /// cheaper across them. Without them (every other constructor) not one bit
    /// differs.
    pub fn with_lakes(seed: u64) -> Arc<Self> {
        Self::with_lakes_reach(seed, REACH)
    }

    /// The maps of a land with lakes, with the share of a cell's spacing the finer
    /// levels may climb set to `reach` (what `reach_covers_the_climb_of_the_finer_levels`
    /// measures, with the lakes).
    pub fn with_lakes_reach(seed: u64, reach: f64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed), KEEP, reach, true)
    }

    /// The maps of a land with rock layers.
    pub fn with_rock(seed: u64) -> Arc<Self> {
        Self::with_rock_reach(seed, REACH)
    }

    /// The maps of a land with the giant canyons (§12.21): the ground of every
    /// column the canyons lift is lifted and cut by their walls
    /// (`WorldGen::surface_height`), and the bounds, `prepare` and `ready` know
    /// them. Off in the game until §12.21.11's last pull request.
    pub fn with_canyons(seed: u64) -> Arc<Self> {
        Self::build_with(seed, Steep::new(seed), KEEP, REACH, [false, true, false])
    }

    /// [The game's maps](Self::for_the_game) with the canyons' floors chosen
    /// (§12.21.13): [`Floors::Drawn`] is the game, the others are what a floor is
    /// compared by. Where no canyon lifts the land not one bit differs.
    pub fn with_canyon_floors(seed: u64, floors: Floors) -> Arc<Self> {
        let rules = LandRules::DECIDED;
        let steep = Self::steep_of_the_game(seed, rules);
        let on = [true, true, false];
        Self::build_floors(seed, steep, KEEP, REACH, on, rules, floors)
    }

    /// The maps of a land with the giant canyons whose rock lies in layers
    /// (`docs/ROCK_LAYERS.md`): the one switch the layers are turned on with. The
    /// ground is that of [`with_canyons`](Self::with_canyons) to the bit; a job
    /// over voxels prepares the land the ore in them reads besides its own, and the
    /// canyons that still the rock round it.
    ///
    /// It takes the game's own switches (the lakes with the basins' water, and the
    /// canyons) with the layers on top, or the lakes would go out of the world with the
    /// layers coming in: `the_layers_come_with_all_that_the_game_has` goes red when the
    /// two differ. Its land is the one before world version 9 (`LandRules::AS_BUILT`):
    /// the canyons that its tests and pictures stand on lie there.
    pub fn with_layers(seed: u64) -> Arc<Self> {
        Self::build_with(seed, Steep::new(seed), KEEP, REACH, [true, true, true])
    }

    /// **The game's maps**: the giant canyons and the lakes (with the basins' water) both
    /// on (§12.21, §12.18 to §12.28; `WORLDGEN_VERSION` 8), over the land as the
    /// owner decided it, as far as it is built: the sea's share and arms and the
    /// islands (`docs/LAND.md` steps 1 and 2; `WORLDGEN_VERSION` 9), every canyon with a
    /// floor of its own (§12.21.13; `WORLDGEN_VERSION` 17), and the rock in the climb,
    /// the summits and the steep hills ([`steep_of_the_game`](Self::steep_of_the_game);
    /// `WORLDGEN_VERSION` 18).
    pub fn for_the_game(seed: u64) -> Arc<Self> {
        Self::game_on(seed, LandRules::DECIDED)
    }

    /// The game's switches over the land of `rules`: with
    /// [`LandRules::AS_BUILT`] the game's maps as they were before the decided
    /// land (`WORLDGEN_VERSION` 8), which the proofs that nothing but the rules
    /// changed are kept on.
    pub fn game_on(seed: u64, rules: LandRules) -> Arc<Self> {
        Self::game_keeping(seed, KEEP, rules)
    }

    fn game_keeping(seed: u64, keep: [usize; LEVELS], rules: LandRules) -> Arc<Self> {
        // The floors came after the decided land, and the land as it was before it
        // had none.
        let floors = if rules == LandRules::DECIDED {
            Floors::Drawn
        } else {
            Floors::Valley
        };
        Self::build_floors(
            seed,
            Self::steep_of_the_game(seed, rules),
            keep,
            REACH,
            [true, true, false],
            rules,
            floors,
        )
    }

    /// The maps of the land of `rules` (`docs/LAND.md` §7, #569): with
    /// [`LandRules::AS_BUILT`] the maps of [`new`](Self::new) to the bit, with
    /// [`LandRules::DECIDED`] the land as the owner decided it, as far as it is
    /// built. Nothing in the game calls it before the design's last step.
    pub fn with_rules(seed: u64, rules: LandRules) -> Arc<Self> {
        Self::build_on(
            seed,
            Steep::new(seed).with_rules(rules),
            KEEP,
            REACH,
            [false, false, false],
            rules,
        )
    }

    /// How steep the game's land is: the ranges and rings with the rock in the climb, the
    /// summits that stand alone and the steep hills (`docs/MOUNTAINS.md` §8). The land as
    /// it was before the owner decided it has none of the three: it is kept for proofs.
    pub fn steep_of_the_game(seed: u64, rules: LandRules) -> Steep {
        let steep = Steep::new(seed).with_rules(rules);
        if rules == LandRules::AS_BUILT {
            return steep;
        }
        steep.with_rock().with_summits()
    }

    /// The game's maps with the cache keeping `keep` regions of each level (a test of
    /// the cache uses small numbers so that eviction happens).
    #[cfg(test)]
    pub(crate) fn for_the_game_keeping(seed: u64, keep: [usize; LEVELS]) -> Arc<Self> {
        Self::game_keeping(seed, keep, LandRules::DECIDED)
    }

    /// The game's land and lakes with no canyon in it: what a canyon changed is seen beside
    /// it.
    #[cfg(test)]
    pub(crate) fn for_the_game_without_canyons(seed: u64) -> Arc<Self> {
        let rules = LandRules::DECIDED;
        let steep = Self::steep_of_the_game(seed, rules);
        let lakes_alone = [true, false, false];
        Self::build_on(seed, steep, KEEP, REACH, lakes_alone, rules)
    }

    /// [The game's land](Self::with_canyon_floors) as it was before the summits and the steep
    /// hills (`WORLDGEN_VERSION` 17): for a rule that has a case there and none in the game.
    #[cfg(test)]
    pub(crate) fn without_mountains(seed: u64, floors: Floors) -> Arc<Self> {
        let rules = LandRules::DECIDED;
        let steep = Steep::new(seed).with_rules(rules);
        let on = [true, true, false];
        Self::build_floors(seed, steep, KEEP, REACH, on, rules, floors)
    }

    /// The one place the maps of a seed are put together.
    fn build(seed: u64, steep: Steep, keep: [usize; LEVELS], reach: f64, lakes: bool) -> Arc<Self> {
        Self::build_with(seed, steep, keep, reach, [lakes, false, false])
    }

    fn build_with(
        seed: u64,
        steep: Steep,
        keep: [usize; LEVELS],
        reach: f64,
        switches: [bool; 3],
    ) -> Arc<Self> {
        Self::build_on(seed, steep, keep, reach, switches, LandRules::AS_BUILT)
    }

    fn build_on(
        seed: u64,
        steep: Steep,
        keep: [usize; LEVELS],
        reach: f64,
        switches: [bool; 3],
        rules: LandRules,
    ) -> Arc<Self> {
        Self::build_floors(seed, steep, keep, reach, switches, rules, Floors::Valley)
    }

    fn build_floors(
        seed: u64,
        steep: Steep,
        keep: [usize; LEVELS],
        reach: f64,
        [lakes, canyons, layers]: [bool; 3],
        rules: LandRules,
        floors: Floors,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            seed,
            steep,
            land: LandField::with_rules(seed, rules),
            cache: Cache::new(keep),
            made_by_others: AtomicU64::new(0),
            single_reads: AtomicU64::new(0),
            views_opened: AtomicU64::new(0),
            fits: Fits::new(fits::KEEP),
            current: RwLock::new(None),
            reach,
            lakes,
            canyons: canyons.then(|| Store::new(floors)),
            basin_levels: Default::default(),
            layers: layers.then(Layered::default),
            kept_climate: Default::default(),
            me: me.clone(),
        })
    }

    /// Maps of the same land for a world with biomes (`docs/BIOMES.md`): the
    /// climate by [`ClimateRules::BIOMES`], so the water on them too. The game's
    /// have it already, and are these same maps.
    pub fn with_biomes(&self) -> Arc<Self> {
        self.in_climate(true)
    }

    /// ...and with the climate, the water and the canyons' floors the game had before the
    /// ten lands: where a fault once lay at a place, that place is still there.
    #[cfg(test)]
    pub(crate) fn before_the_lands(&self) -> Arc<Self> {
        self.in_climate(false)
    }

    /// These maps in the climate of the lands or in the one before them: made anew
    /// with every other switch as it stands here, unless it is theirs already.
    fn in_climate(&self, of_the_lands: bool) -> Arc<Self> {
        let [lakes, canyons, layers] = [self.lakes, self.canyons.is_some(), self.layers.is_some()];
        let mut rules = self.land.rules();
        if let (true, Some(same)) = (rules.climate == of_the_lands, self.me.upgrade()) {
            return same;
        }
        rules.climate = of_the_lands;
        Self::build_floors(
            self.seed,
            self.steep.anew(),
            KEEP,
            self.reach,
            [lakes, canyons, layers],
            rules,
            self.floors(),
        )
    }

    /// The numbers the climate of these maps is made with.
    pub fn climate_rules(&self) -> ClimateRules {
        ClimateRules::of(self.land.rules().climate)
    }

    /// The climate at one column, from the squares kept for it. For an area
    /// take a [`ClimateView`](crate::worldgen::climate::ClimateView).
    pub fn climate_at(&self, x: i32, z: i32) -> Climate {
        self.kept_climate.at(self, x, z)
    }

    /// The kept climate of the square column `(x, z)` lies in.
    pub(crate) fn climate_square(
        &self,
        x: i32,
        z: i32,
    ) -> Arc<crate::worldgen::climate::ClimateView> {
        self.kept_climate.square(self, x, z)
    }

    /// The humidity of the air at one place after another, per-mille, out of the kept squares
    /// of the climate: the last one is held on to, for places that lie close together.
    pub(crate) fn wet_by_squares(&self) -> impl FnMut(i32, i32) -> i32 + '_ {
        let mut held: Option<Arc<crate::worldgen::climate::ClimateView>> = None;
        move |x, z| {
            let view = match held.take() {
                Some(view) if view.covers(x, z) => view,
                _ => self.climate_square(x, z),
            };
            held.insert(view).at(x, z).wet
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn steepness(&self) -> &Steep {
        &self.steep
    }

    /// Whether the windows make lakes (§12.18).
    pub fn has_lakes(&self) -> bool {
        self.lakes
    }

    pub fn land(&self) -> &LandField {
        &self.land
    }

    /// The land field at a place in blocks: land above zero, sea below, and
    /// whether the sea there is an inland one.
    pub fn land_field(&self, x: f64, z: f64) -> (f64, bool) {
        self.land.sample(x, z)
    }

    // ---------------------------------------------------------------- regions

    /// Region `key`, made (and kept) if it is not there yet. Waits if another
    /// thread is making it.
    pub fn made(&self, key: RegionKey) -> Arc<Made> {
        self.made_for(key, false)
    }

    /// How many views were opened.
    pub fn views_opened(&self) -> u64 {
        self.views_opened.load(Ordering::Relaxed)
    }

    /// How many columns were read one at a time ([`ground`](Self::ground),
    /// [`ground_lod`](Self::ground_lod)), each with a view of its own.
    pub fn single_reads(&self) -> u64 {
        self.single_reads.load(Ordering::Relaxed)
    }

    /// How many regions were made by a caller that asked for a column rather
    /// than by [`make_next`](Self::make_next) or a worker's
    /// [`prepare`](Self::prepare). The tick must not add to it in a flight
    /// (`the_tick_never_makes_a_region_in_flight`).
    pub fn made_by_others(&self) -> u64 {
        self.made_by_others.load(Ordering::Relaxed)
    }

    fn made_for(&self, key: RegionKey, by_make_next: bool) -> Arc<Made> {
        loop {
            match self.cache.lookup(key) {
                Lookup::Made(m) => return m,
                Lookup::Making(p) => p.wait(),
                Lookup::Absent(pending) => {
                    let mut guard = MakerGuard {
                        cache: &self.cache,
                        key,
                        pending,
                        finished: false,
                    };
                    if !by_make_next {
                        self.made_by_others.fetch_add(1, Ordering::Relaxed);
                    }
                    let made = Arc::new(self.compute(key));
                    self.cache.finish(key, &guard.pending, made.clone());
                    guard.finished = true;
                    return made;
                }
            }
        }
    }

    /// The rivers of region `(rx, rz)` of map level 0, 1 or 2. Map level 3 keeps
    /// none (nothing reads them before #353).
    pub fn region(&self, level: usize, rx: i64, rz: i64) -> Arc<Region> {
        self.made(RegionKey::new(level, rx, rz))
            .rivers
            .clone()
            .expect("map level 3 keeps the ground only")
    }

    /// **The water level of a closed basin**, in 1/256 block above the sea, or
    /// `None` where it is a dry salt flat (section 12.23): the height at which a lake is
    /// just large enough to evaporate what flows in, found among the nodes of map
    /// level 1 that drain into the basin ([`Basin::level`]). The same from every
    /// region that holds the basin, since the basin record is the same one and the
    /// level reads only regions of map level 1. A basin with no node of map level 1
    /// found (the regions of the box hold none) is dry.
    pub fn basin_level(&self, basin: &Basin) -> Option<i64> {
        if let Some(l) = self
            .basin_levels
            .lock()
            .expect("the level cache is never held across a panic")
            .get(&basin.id)
        {
            return *l;
        }
        let level = self.basin_level_uncached(basin);
        let mut cache = self
            .basin_levels
            .lock()
            .expect("the level cache is never held across a panic");
        // An entry is 16 bytes and a player meets few basins, but the map may not
        // grow without end: past the cap it starts over (a level is worked out
        // again from the regions, so a clear costs time only).
        if cache.len() >= BASIN_LEVELS_KEPT {
            cache.clear();
        }
        cache.insert(basin.id, level);
        level
    }

    /// [`basin_level`](Self::basin_level) without the cache.
    pub fn basin_level_uncached(&self, basin: &Basin) -> Option<i64> {
        let ([x0, z0], [x1, z1]) = basin.level_1_box()?;
        let r = REGION_NODES as i64;
        let mut heights = Vec::new();
        for rz in z0.div_euclid(r)..=z1.div_euclid(r) {
            for rx in x0.div_euclid(r)..=x1.div_euclid(r) {
                let region = self.region(1, rx, rz);
                let grid = &region.grid;
                for z in z0.max(rz * r)..=z1.min(rz * r + r - 1) {
                    for x in x0.max(rx * r)..=x1.min(rx * r + r - 1) {
                        let Some(n) = grid.get(x, z) else { continue };
                        if n.basin > 0 && grid.basins[n.basin as usize - 1].id == basin.id {
                            heights.push(basin.deepen(n.key >> KEY_SHIFT));
                        }
                    }
                }
            }
        }
        basin.level(&mut heights)
    }

    /// Make a region from its parents, no cache involved in the result.
    fn compute(&self, key: RegionKey) -> Made {
        let level = key.level as usize;
        let margin = MARGIN[level];
        let window = Window::of_region(level, key.rx, key.rz, margin);
        let parent = if level == 0 {
            None
        } else {
            let (qx, qz, qw, qh) = window.parent_rect();
            Some(assemble_patch(level - 1, qx, qz, qw, qh, &mut |rx, rz| {
                self.region(level - 1, rx, rz)
            }))
        };
        let (lo, hi) = window.blocks();
        let near = NearSeas::over(lo, hi);
        let sampler = LandSampler::new(&self.land, &near).for_level(level);
        let spacing = SPACING[level];
        let steep_near = self.steep.near(
            [
                (window.x0 - 2) as f64 * spacing,
                (window.z0 - 2) as f64 * spacing,
            ],
            [
                (window.x0 + window.n as i64 + 2) as f64 * spacing,
                (window.z0 + window.n as i64 + 2) as f64 * spacing,
            ],
        );
        // The ground of map level 0 round the window, for the rain shadow of the
        // water's climate (map level 0 reads its own window).
        let view0 = (level > 0).then(|| {
            let (lo, hi) = ground0_area(level, window.blocks());
            self.view(0, lo, hi)
        });
        let ground0 = view0
            .as_ref()
            .map(|v| move |x: i32, z: i32| v.ground_lod(x, z));
        let wenv = WaterEnv {
            rules: self.climate_rules(),
            ground0: ground0
                .as_ref()
                .map(|f| f as &(dyn Fn(i32, i32) -> i32 + Sync)),
            source: ClimateSource::Lattice,
            lattice_nodes: None,
            wet_shift: 0,
        };
        let env = LineEnv {
            seed: self.seed,
            land: &sampler,
            steep: &self.steep,
            near: &steep_near,
            water: Some(&wenv),
            lakes: self.lakes,
            lake_list: &[],
        };
        let g = compute_window(&env, &window, parent.as_ref());
        let region = cut_region(level, key.rx, key.rz, margin, &g);
        // What the finer levels can climb above each node, where a bound needs it
        // (map levels 1 and 2): worked out once, when the region is made.
        let blocks = [region.rx, region.rz].map(|r| (r as f64 + 0.5) * REGION_NODES as f64);
        let [mx, mz] = blocks.map(|r| r * spacing);
        let wide = REGION_NODES as f64 * spacing;
        let mut lift: Vec<i32> = Vec::new();
        if level > 0 && (wide > LIFTS_WITHIN || self.steep.lifts_within(&steep_near, mx, mz, wide))
        {
            let nodes = region.grid.nodes.iter();
            let at = |x: f64, z: f64| self.steep.lift(&steep_near, level, x, z);
            lift.extend(nodes.map(|n| (at(n.x, n.z) * 256.0).floor() as i32));
            if lift.iter().all(|&l| l == 0) {
                lift.clear();
            }
        }
        // (On map level 3 a mountain's form alone, between two nodes.)
        let up = if level == 1 || level == 2 || !lift.is_empty() {
            region
                .grid
                .nodes
                .iter()
                .map(|n| {
                    let coast = sampler.sample(n.x, n.z).0.max(0.0);
                    let blocks = self.steep.climb_above(&steep_near, level, n.x, n.z, coast)
                        * self.reach
                        / REACH;
                    (blocks * 16.0).ceil().min(u16::MAX as f64) as u16
                })
                .collect()
        } else {
            Vec::new()
        };
        let ground = Ground::from_region(&region, up, lift);
        let water = region.water.clone();
        let lakes = Arc::new(region.grid.lakes.clone());
        Made {
            ground,
            water,
            lakes,
            // Map level 3 keeps the ground only: nothing reads its rivers before
            // #353, and keeping them is the difference between 34 and 230 MB.
            rivers: (level < 3).then(|| Arc::new(region)),
        }
    }

    /// The regions of map level `level - 1` that region `key` is made from.
    pub fn parents_of(key: RegionKey) -> Vec<RegionKey> {
        let level = key.level as usize;
        if level == 0 {
            return vec![];
        }
        let (qx, qz, qw, qh) =
            Window::of_region(level, key.rx, key.rz, MARGIN[level]).parent_rect();
        regions_of(level - 1, qx, qz, qw as i64, qh as i64)
    }

    /// Whether region `key` is made (not merely being made).
    pub fn is_made(&self, key: RegionKey) -> bool {
        self.cache.state(key) == Some(true)
    }

    /// Bytes of the regions kept, and how many, per map level.
    pub fn census(&self) -> [(usize, usize); LEVELS] {
        self.cache.census()
    }

    /// Forget the regions nobody holds.
    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    // ------------------------------------------------------------------ views

    /// The regions of map level `level` that the ground of every column in
    /// `[min, max]` (blocks, inclusive) reads, taken once.
    pub fn view(&self, level: usize, min: [i32; 2], max: [i32; 2]) -> View<'_> {
        self.view_as(MapsRef::Borrowed(self), level, min, max)
    }

    /// [`view`](Self::view) that owns a share of the maps, so it can be kept in
    /// a value that outlives the borrow (a `WorldGen` made for one far patch).
    pub fn view_shared(
        self: &Arc<Self>,
        level: usize,
        min: [i32; 2],
        max: [i32; 2],
    ) -> View<'static> {
        self.view_as(MapsRef::Shared(Arc::clone(self)), level, min, max)
    }

    fn view_as<'a>(
        &self,
        maps: MapsRef<'a>,
        level: usize,
        min: [i32; 2],
        max: [i32; 2],
    ) -> View<'a> {
        self.views_opened.fetch_add(1, Ordering::Relaxed);
        let sp = SPACING[level];
        let reach = (LATTICE + 1) as f64;
        // The lattice a tile is made of reaches `LATTICE` blocks past the area.
        let node = |v: i32, d: i64| (v as f64 / sp).floor() as i64 + d;
        let (i0, i1) = (node(min[0] - LATTICE, -2), node(max[0] + LATTICE, 2));
        let (j0, j1) = (node(min[1] - LATTICE, -2), node(max[1] + LATTICE, 2));
        let r = REGION_NODES as i64;
        let (rx0, rz0) = (i0.div_euclid(r), j0.div_euclid(r));
        let (nx, nz) = (
            (i1.div_euclid(r) - rx0 + 1) as usize,
            (j1.div_euclid(r) - rz0 + 1) as usize,
        );
        let mut cells = Vec::with_capacity(nx * nz);
        for rz in rz0..rz0 + nz as i64 {
            for rx in rx0..rx0 + nx as i64 {
                cells.push(self.made(RegionKey::new(level, rx, rz)));
            }
        }
        View {
            maps,
            level,
            rx0,
            rz0,
            nx,
            nz,
            cells,
            near: NearSeas::over(
                [min[0] - LATTICE, min[1] - LATTICE],
                [max[0] + LATTICE, max[1] + LATTICE],
            ),
            steep_near: self.steep.near(
                [min[0] as f64 - reach, min[1] as f64 - reach],
                [max[0] as f64 + reach, max[1] as f64 + reach],
            ),
            area: (min, max),
            land: OnceLock::new(),
            tilts: OnceLock::new(),
            faults: OnceLock::new(),
            #[cfg(test)]
            exact_land: false,
        }
    }

    /// The ground of every column of `[min, max]` on map level 3: what
    /// [`View::tile`] makes of the area, from the fits every job shares, so
    /// that only the ones no job has made yet are made ([`fits`](super::fits)).
    pub fn tile(&self, min: [i32; 2], max: [i32; 2]) -> Tile {
        let ((i0, j0), (w, h)) = lattice_over(min, max);
        let g = self.fits.over((i0, j0), (w, h), |min, max| {
            self.view(3, min, max).tile(min, max).g
        });
        Tile { i0, j0, w, h, g }
    }

    /// The fits the jobs share: what a test counts the made ones by.
    pub fn fits(&self) -> &Fits {
        &self.fits
    }

    /// The ground at one column on map level 3, in 1/256 block above sea level: from the fits
    /// the jobs share where they have made them (a job that asks a column beside its tile, the
    /// player's own feet), else from fits of its own. For many columns take a
    /// [`view`](Self::view) once.
    pub fn ground(&self, x: i32, z: i32) -> i32 {
        self.single_reads.fetch_add(1, Ordering::Relaxed);
        let [i, j] = [x, z].map(|v| v.div_euclid(LATTICE));
        match self.fits.peek((i, j)) {
            Some(fits) => mix(fits, x.rem_euclid(LATTICE), z.rem_euclid(LATTICE)),
            None => self.view(3, [x, z], [x, z]).ground(x, z),
        }
    }

    /// The ground a far quad of width `q` blocks is drawn from at one column:
    /// `q <= 8` is [`ground`](Self::ground); below 512 map level 3, from 512 to
    /// below 2,048 map level 2, from 2,048 map level 1, each with the rise that
    /// stands in for the levels it leaves out (§12.7).
    pub fn ground_lod(&self, x: i32, z: i32, q: i32) -> i32 {
        self.single_reads.fetch_add(1, Ordering::Relaxed);
        self.view_lod(q, [x, z], [x, z]).ground_lod(x, z)
    }

    /// A [`View`] for [`ground_lod`](Self::ground_lod) at `q` over an area.
    pub fn view_lod(&self, q: i32, min: [i32; 2], max: [i32; 2]) -> View<'_> {
        self.view(lod_level(q), min, max)
    }

    // ---------------------------------------------------------- who makes what

    /// Make the first of `wanted` that nobody has made or is making, its parents
    /// first. Any thread may call it. True if it made a region, false if there
    /// was nothing for it to do (everything is made, or being made by others).
    ///
    /// The list has a cursor that steps over what is made and never goes back, so
    /// with everything made this is one atomic load (a new list is made when the
    /// eye moves on).
    pub fn make_next(&self, wanted: &Wanted) -> bool {
        let start = wanted.next.load(Ordering::Relaxed);
        if start >= wanted.keys.len() {
            return false;
        }
        let mut in_front = true;
        for (i, &key) in wanted.keys.iter().enumerate().skip(start) {
            match self.cache.state(key) {
                Some(true) => {
                    if in_front {
                        wanted.next.fetch_max(i + 1, Ordering::Relaxed);
                    }
                    continue;
                }
                Some(false) => {
                    in_front = false;
                    continue;
                }
                None => in_front = false,
            }
            if let Some(k) = self.first_makeable(key) {
                self.made_for(k, true);
                return true;
            }
        }
        false
    }

    /// `key`, or the lowest of its parents that nobody has, whose own parents
    /// are all made; `None` if what it needs is all being made by other threads.
    fn first_makeable(&self, key: RegionKey) -> Option<RegionKey> {
        for p in Self::parents_of(key) {
            if self.cache.state(p).is_none() {
                if let Some(k) = self.first_makeable(p) {
                    return Some(k);
                }
            }
        }
        let all_made = Self::parents_of(key)
            .into_iter()
            .all(|p| self.cache.state(p) == Some(true));
        all_made.then_some(key)
    }

    /// Keep the list the workers make regions from for the eye: a new
    /// [`wanted`] list only when the eye has crossed into another level-3
    /// region (or the first time); otherwise one read lock and a comparison.
    /// Cheap enough for every frame. `heading` is the direction of movement,
    /// `reach` the view distance in blocks.
    /// True when this made a new list: the idle workers are to be told
    /// ([`pump`](Self::pump)).
    pub fn follow(&self, eye: [f64; 2], heading: [f64; 2], reach: f64) -> bool {
        let size = REGION_NODES as f64 * SPACING[LEVELS - 1];
        let here = RegionKey::new(
            LEVELS - 1,
            (eye[0] / size).floor() as i64,
            (eye[1] / size).floor() as i64,
        );
        if self
            .current
            .read()
            .expect("wanted lock")
            .as_ref()
            .is_some_and(|(k, _)| *k == here)
        {
            return false;
        }
        let list = Arc::new(wanted(eye, heading, reach));
        *self.current.write().expect("wanted lock") = Some((here, list));
        true
    }

    /// Make the next region of the eye's list, if it has one left: what an
    /// idle worker loops on. False when the list is done (or there is none).
    pub fn pump(&self) -> bool {
        let list = self
            .current
            .read()
            .expect("wanted lock")
            .as_ref()
            .map(|(_, w)| Arc::clone(w));
        list.is_some_and(|w| self.make_next(&w))
    }

    /// The list [`follow`](Self::follow) keeps (a test reads it).
    #[cfg(test)]
    pub(crate) fn current_list(&self) -> Option<Arc<Wanted>> {
        self.current
            .read()
            .unwrap()
            .as_ref()
            .map(|(_, w)| Arc::clone(w))
    }

    /// **What a worker calls before it starts a node or a patch**: make the
    /// regions the area at width `q` reads (its own, parents first), and one
    /// more of the eye's list ([`follow`](Self::follow)), so the list moves on
    /// at the pace the jobs come at. Nothing on the thread that draws or ticks
    /// makes a region (#350 decision 5, 6): after this, the column reads of
    /// the job find every region made.
    pub fn prepare(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        self.prepare_land(min, max, q);
        if self.shows_layers(q) {
            self.prepare_calms(min, max);
        }
        // And what the bound of the area reads (`surface_bound`: the sky test
        // of a node, the box of a patch), which may be another map level.
        if self.surface_bound_known(min, max).is_none() {
            let _ = self.node_range_in(min, max, &|k| Some(self.made_for(k, true)));
            let _ = self.canyon_floor_bound(min, max, Some(true));
        }
    }

    /// Make the ground itself, and the ground the ore reads: what
    /// [`land_ready`](Self::land_ready) asks.
    pub(crate) fn prepare_land(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        self.prepare_ground(min, max, q);
        let ore = self.ore_area(min, max, q);
        if let Some((min, max)) = ore {
            for k in regions_for_area(lod_level(q), min, max) {
                self.make_with_parents(k);
            }
        }
        // The canyons' parts the job reads (§12.21.4), before the bound, which
        // reads part 1.
        if self.canyons.is_some() {
            let (min, max) = ore.unwrap_or((min, max));
            self.prepare_canyons(min, max, q);
        }
    }

    /// Make region `k`, its parents first, as a worker does.
    fn make_with_parents(&self, k: RegionKey) {
        while self.cache.state(k) != Some(true) {
            match self.first_makeable(k) {
                Some(m) => {
                    self.made_for(m, true);
                }
                // What it needs is being made by other threads: wait.
                None => {
                    self.made_for(k, true);
                }
            }
        }
    }

    fn prepare_ground(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        // **The job's own regions first**, parents before children, nearest
        // the job's eye by construction (the pools ask nearest first): going
        // through the eye's list from its start made a job at the eye wait
        // for every coarse region of the whole view before its own.
        for k in regions_for_area(lod_level(q), min, max) {
            self.make_with_parents(k);
        }
        // Then, since a worker is here and the list is for whoever has the
        // time, one more region of it: the list moves on at the pace the
        // jobs come at, nearest first.
        let list = self
            .current
            .read()
            .expect("wanted lock")
            .as_ref()
            .map(|(_, w)| Arc::clone(w));
        if let Some(w) = list {
            self.make_next(&w);
        }
    }

    /// Whether `ground_lod` at width `q` over the area needs nothing that is not
    /// made yet.
    pub fn ready(&self, min: [i32; 2], max: [i32; 2], q: i32) -> bool {
        if self.shows_layers(q) && !self.calms_ready(min, max) {
            return false;
        }
        let (min, max) = self.ore_area(min, max, q).unwrap_or((min, max));
        self.land_ready(min, max, q)
    }

    /// Whether the ground itself is made over the area, at width `q`.
    pub(crate) fn land_ready(&self, min: [i32; 2], max: [i32; 2], q: i32) -> bool {
        let level = lod_level(q);
        regions_for_area(level, min, max)
            .into_iter()
            .all(|k| self.cache.state(k) == Some(true))
            && self.canyons_ready(min, max, q)
    }
}

// ------------------------------------------------------------- rock layers

impl Maps {
    /// The ground's heights the ore reads, for maps whose rock lies in layers
    /// ([`with_layers`](Self::with_layers)).
    pub(crate) fn layers(&self) -> Option<&Squares> {
        self.layers.as_ref().map(|layered| &layered.squares)
    }

    /// The layers the rock lies in, laid round the stack the canyons' walls climb;
    /// `None` for maps without them.
    pub(crate) fn rock_layers(&self) -> Option<&Layers> {
        let layered = self.layers.as_ref()?;
        Some(layered.layers.get_or_init(|| {
            let climb = self.store().climb(self.seed);
            Layers::new(climb.stack(), self.seed)
        }))
    }

    /// Whether a job over cells or quads `q` wide reads how the canyons still the
    /// layers ([`calms`](Self::calms)): the voxels, and the far terrain as far as it
    /// reads the canyons' walls ([`reads_walls`]).
    fn shows_layers(&self, q: i32) -> bool {
        self.layers.is_some() && reads_walls(q)
    }

    /// **The canyons that still the rock** of a job over `[min, max]` (blocks,
    /// inclusive), as far as the rock's folds and its roll are not whole there
    /// (`docs/ROCK_LAYERS.md` §2). Whatever of them is not made yet is made here,
    /// and counted as made by others: a worker's [`prepare`](Self::prepare) makes
    /// it first.
    pub(crate) fn calms(&self, min: [i32; 2], max: [i32; 2]) -> Calms<'_> {
        let mut calms = Calms::new(self);
        let (lo, hi) = calm::roll_area(min, max);
        for (plan, k) in self.canyons_meeting(lo, hi, false) {
            let near = Self::folds_near(&plan, k, min, max);
            let calm = near.then(|| self.canyon_calm_by(&plan, k, false));
            calms.add(&plan.canyons[k], calm);
        }
        calms
    }

    /// Whether canyon `k` of `plan` may still the folds of a job over `[min, max]`.
    fn folds_near(plan: &CellPlan, k: usize, min: [i32; 2], max: [i32; 2]) -> bool {
        let (lo, hi) = calm::fold_area(min, max);
        lifts(&plan.canyons[k], lo, hi)
    }

    fn canyon_calm_by(&self, plan: &CellPlan, k: usize, worker: bool) -> Arc<Calm> {
        let walls = || self.canyon_walls_by(plan, k, worker);
        let (calm, made) = self.store().calm(plan, k, self, walls);
        if made && !worker {
            self.made_by_others.fetch_add(1, Ordering::Relaxed);
        }
        calm
    }

    /// Make what [`calms`](Self::calms) reads, the regions it is made from first.
    fn prepare_calms(&self, min: [i32; 2], max: [i32; 2]) {
        let (lo, hi) = calm::roll_area(min, max);
        for (ci, cj) in cells_meeting(lo, hi) {
            let plan = self.prepare_cell(ci, cj);
            for k in 0..plan.canyons.len() {
                if Self::folds_near(&plan, k, min, max) {
                    self.prepare_walls(&plan, k);
                    self.canyon_calm_by(&plan, k, true);
                }
            }
        }
    }

    /// Whether everything [`calms`](Self::calms) reads is made.
    fn calms_ready(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        let (lo, hi) = calm::roll_area(min, max);
        cells_meeting(lo, hi).all(|(ci, cj)| {
            let Some(plan) = self.store().peek_cell(ci, cj) else {
                return false;
            };
            (0..plan.canyons.len())
                .all(|k| !Self::folds_near(&plan, k, min, max) || self.store().has_calm(ci, cj, k))
        })
    }

    /// The land that the ore in a job over `[min, max]` at width `q` reads: how
    /// far the rock is from the open. `None` where there is no ore: in a world
    /// without the layers, and in every job over cells of more than one block,
    /// which show none.
    fn ore_area(&self, min: [i32; 2], max: [i32; 2], q: i32) -> Option<([i32; 2], [i32; 2])> {
        (self.layers.is_some() && q == 1).then(|| Squares::area(min, max))
    }
}

// ------------------------------------------------------------------- valleys

/// Blocks along a square of the land that has one valley's level
/// ([`Maps::valley_level`]).
pub const VALLEY_SQUARE: i32 = 512;
/// The square of nodes of map level 3 that is one: 2 to this power of them a side.
const VALLEY_NODES: usize = 4;

const _: () = assert!(VALLEY_SQUARE as f64 == SPACING[3] * (1 << VALLEY_NODES) as f64);

impl Maps {
    /// **The level of the valley** of a square of the land, by the square's number,
    /// as the row of a block (`docs/CAVES.md` §4.3): the lowest node of the square.
    /// Every node drains down a valley, so that is the floor of the lowest valley in
    /// it, and the river's bed where there is a river. A node at sea stands at the
    /// sea's level, so the caves of a coast follow the water line. Land that a canyon
    /// lifts carries its level up with it, by the ground rule at the square's middle.
    pub fn valley_level(&self, square: [i32; 2]) -> i32 {
        self.valley_over(self.lowest_node(square), middle(square))
    }

    /// The level of a valley whose lowest node is `lowest` (1/256 block above the sea),
    /// read at one column: over the valley's own ground, so that a canyon's caves are the
    /// same whatever floor it has (§12.21.13).
    pub(crate) fn valley_over(&self, lowest: i32, [x, z]: [i32; 2]) -> i32 {
        let level = self.canyon_at(x, z, |canyon, walls| {
            valley_alone(canyon, walls, lowest, x, z)
        });
        SEA_LEVEL + level.unwrap_or(lowest).div_euclid(256)
    }

    /// The lowest node of a square of the land, 1/256 block above the sea.
    pub(crate) fn lowest_node(&self, square: [i32; 2]) -> i32 {
        let first = square.map(|v| i64::from(v) << VALLEY_NODES);
        let [rx, rz] = first.map(|v| v.div_euclid(REGION_NODES as i64));
        let [i, j] = first.map(|v| v.rem_euclid(REGION_NODES as i64) as usize);
        let made = self.made(RegionKey::new(3, rx, rz));
        let (lowest, highest, _) = made.ground.square(VALLEY_NODES - 1, i, j);
        // (A square that the climb never came to has no node to read.)
        if lowest <= highest {
            lowest
        } else {
            0
        }
    }

    /// Make what [`valley_level`](Self::valley_level) reads in the squares from
    /// `first` to `last`, as [`prepare`](Self::prepare) does for the land of a job.
    pub fn prepare_valleys(&self, first: [i32; 2], last: [i32; 2]) {
        let node = |v: i32| i64::from(v) << VALLEY_NODES;
        let [w, h] = [0, 1].map(|a| node(last[a] - first[a] + 1));
        for key in regions_of(3, node(first[0]), node(first[1]), w, h) {
            self.make_with_parents(key);
        }
        if self.canyons.is_some() {
            self.prepare_canyons(middle(first), middle(last), 1);
        }
    }
}

/// The block in the middle of a valley's square.
fn middle(square: [i32; 2]) -> [i32; 2] {
    square.map(|v| v * VALLEY_SQUARE + VALLEY_SQUARE / 2)
}

// ------------------------------------------------------------------ canyons

/// The widest far quad whose ground is read column by column from a tile
/// (`WorldGen::lod`).
pub const TILED_QUAD: i32 = 16;

/// Whether far quads `q` wide read the canyons' walls (§12.21.5): those of map
/// level 3, up to 511 wide, at their samples; the wider ones read the lift
/// alone until parts 1 and 2 hold their lines (§12.21.11).
pub fn reads_walls(q: i32) -> bool {
    lod_level(q) == 3
}

impl Maps {
    /// Whether their canyons have floors of their own
    /// ([`with_canyon_floors`](Self::with_canyon_floors)).
    pub fn has_floors(&self) -> bool {
        self.floors() != Floors::Valley
    }

    /// Which floors their canyons have; the valley's ground where there are none.
    pub(crate) fn floors(&self) -> Floors {
        let store = self.canyons.as_ref();
        store.map_or(Floors::Valley, |s| s.floors())
    }

    /// Whether these maps have the giant canyons ([`with_canyons`](Self::with_canyons)).
    pub fn has_canyons(&self) -> bool {
        self.canyons.is_some()
    }

    /// The steepness of the land: the canyons' walls read the rock's folds
    /// from it (§12.21.4).
    pub(crate) fn steep(&self) -> &Steep {
        &self.steep
    }

    pub(crate) fn store(&self) -> &Store {
        self.canyons.as_ref().expect("maps with canyons")
    }

    /// The query a canyon is decided from: no lake is left out of it (`Hydro::lifted`
    /// reads the plans, and a plan reads a river's water that a guard must not have changed),
    /// and its lines are the maps' own, without the level of the lake ahead (§12.30): a
    /// canyon is where it was before that rule, and a plan reads no further than it did.
    fn hydro(&self) -> Hydro {
        Hydro::unguarded(self.me.upgrade().expect("the maps are alive while asked"))
    }

    /// The query a canyon's walls are made from: the one the columns are made from, with
    /// the guard. Where a lake under the lift is dropped the river runs through, so the
    /// walls have its course there; made from `hydro` they would cut every line at the
    /// lake's shore, hold no course inside the outline and lift all of it.
    fn walls_hydro(&self) -> Hydro {
        Hydro::new(self.me.upgrade().expect("the maps are alive while asked"))
    }

    /// The canyons of cell `(ci, cj)` (§12.21.3), decided if they are not yet
    /// (and then counted as made by others: a worker's `prepare` decides them
    /// first). `None` for maps without canyons.
    pub fn canyon_cell(&self, ci: i64, cj: i64) -> Option<Arc<CellPlan>> {
        self.canyons
            .is_some()
            .then(|| self.canyon_cell_by(ci, cj, false))
    }

    fn canyon_cell_by(&self, ci: i64, cj: i64, worker: bool) -> Arc<CellPlan> {
        let (plan, made) = self.store().cell(ci, cj, || self.hydro());
        if made && !worker {
            self.made_by_others.fetch_add(1, Ordering::Relaxed);
        }
        plan
    }

    /// The walls (part 3 of the record, §12.21.4) of canyon `k` of `plan`, made
    /// if they are not yet (and then counted as made by others).
    pub fn canyon_walls(&self, plan: &CellPlan, k: usize) -> Arc<Walls> {
        self.canyon_walls_by(plan, k, false)
    }

    fn canyon_walls_by(&self, plan: &CellPlan, k: usize, worker: bool) -> Arc<Walls> {
        let (walls, made) = self.store().walls(plan, k, || self.walls_hydro());
        if made && !worker {
            self.made_by_others.fetch_add(1, Ordering::Relaxed);
        }
        walls
    }

    /// The canyons whose lifted land meets `[min, max]` (blocks, inclusive),
    /// as their cell's plan and their index in it.
    fn canyons_meeting(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        worker: bool,
    ) -> Vec<(Arc<CellPlan>, usize)> {
        let mut out = Vec::new();
        for (ci, cj) in cells_meeting(min, max) {
            let plan = self.canyon_cell_by(ci, cj, worker);
            for k in 0..plan.canyons.len() {
                if lifts(&plan.canyons[k], min, max) {
                    out.push((plan.clone(), k));
                }
            }
        }
        out
    }

    /// Whether land a canyon lifts meets `[min, max]` (blocks, inclusive); never for
    /// maps without canyons.
    pub(crate) fn canyon_meets(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        self.canyons.is_some() && !self.canyons_meeting(min, max, false).is_empty()
    }

    /// The ground at one column with the canyons, its ground without them `g`
    /// (1/256 block above the sea): `g` itself for maps without canyons or a
    /// column no canyon lifts. A job over an area takes a [`Patch`] instead.
    #[inline]
    pub fn canyon_ground(&self, g: i32, x: i32, z: i32) -> i32 {
        self.canyon_column(g, x, z).ground
    }

    /// [`canyon_ground`](Self::canyon_ground), what the column wears (§12.21.2) and
    /// the canyon's own water (§12.21.13): the land as it is for maps without
    /// canyons.
    pub fn canyon_column(&self, g: i32, x: i32, z: i32) -> Shaped {
        let ask = |canyon: &Canyon, walls: &Walls| ground_alone(canyon, walls, g, x, z);
        self.canyon_at(x, z, ask).unwrap_or(Shaped::land(g))
    }

    /// How far a giant canyon lifts the land at a column, 1/256 block: the land it is cut
    /// into, its walls and its floor not in it. 0 where none does.
    pub(crate) fn canyon_lift(&self, x: i32, z: i32) -> i32 {
        if self.canyons.is_none() {
            return 0;
        }
        let cell = |v: i32| i64::from(v).div_euclid(crate::worldgen::canyon::CELL);
        let plan = self.canyon_cell_by(cell(x), cell(z), false);
        let mut lifts = plan.canyons.iter().map(|canyon| canyon.lift_at(x, z));
        lifts.find(|&lift| lift != 0).unwrap_or(0)
    }

    /// Whether a column whose ground without canyons is `g` (1/256 block above the sea) lies
    /// in a canyon: its walls or a floor, which are cut out of the land it lifts.
    pub(crate) fn is_in_a_canyon(&self, g: i32, x: i32, z: i32) -> bool {
        let is_cut = |canyon: &Canyon, walls: &Walls| {
            let lifted = g.saturating_add(canyon.lift_at(x, z));
            ground_alone(canyon, walls, g, x, z).ground < lifted
        };
        self.canyon_at(x, z, is_cut).unwrap_or(false)
    }

    /// Whether a canyon with a floor of its own (§12.21.13) lifts the land at a column. The
    /// lift is asked first: nearly all land says no at once.
    pub(crate) fn has_a_floor_at(&self, x: i32, z: i32) -> bool {
        self.canyon_at(x, z, |_, walls| walls.floor().is_some())
            .unwrap_or(false)
    }

    /// What `ask` says of the canyon that lifts a column and its walls, if one does.
    fn canyon_at<T>(&self, x: i32, z: i32, ask: impl FnOnce(&Canyon, &Walls) -> T) -> Option<T> {
        self.canyons.as_ref()?;
        let plan = self.canyon_cell_by(
            i64::from(x).div_euclid(crate::worldgen::canyon::CELL),
            i64::from(z).div_euclid(crate::worldgen::canyon::CELL),
            false,
        );
        for (k, canyon) in plan.canyons.iter().enumerate() {
            if canyon.lift_at(x, z) == 0 {
                continue;
            }
            let walls = self.canyon_walls_by(&plan, k, false);
            return Some(ask(canyon, &walls));
        }
        None
    }

    /// **The tilt of a canyon's rock at a column**, 1/256 block (§12.21.9),
    /// for the column alone: `None` where no canyon lifts the land, and for
    /// maps without canyons. What a job's patch answers for its own columns
    /// (`canyon::ground::Patch::rock_tilt`).
    pub fn canyon_rock_tilt(&self, x: i32, z: i32) -> Option<i64> {
        self.canyons.as_ref()?;
        let plan = self.canyon_cell_by(
            i64::from(x).div_euclid(crate::worldgen::canyon::CELL),
            i64::from(z).div_euclid(crate::worldgen::canyon::CELL),
            false,
        );
        let k = plan.canyons.iter().position(|c| c.lift_at(x, z) != 0)?;
        Some(self.canyon_walls_by(&plan, k, false).tilt(x, z))
    }

    /// **The canyons' rock**: the climb whose stack the walls climb and whose
    /// layers colour them (§12.21.9). `None` for maps without canyons.
    pub(crate) fn canyon_rock(&self) -> Option<std::sync::Arc<canyon_walls::Climb>> {
        self.canyons.as_ref().map(|store| store.climb(self.seed))
    }

    /// What a job over `[min, max]` (blocks, inclusive) reads of the canyons:
    /// with the walls for a tile's columns and the far quads of map level 3,
    /// these a line's term only where its canyon is at least `min_w` across
    /// (0: every line, §12.21.5); the lift alone for the wider far quads.
    /// `None` for maps without canyons.
    pub fn canyon_patch(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        with_walls: bool,
        min_w: f64,
    ) -> Option<Arc<Patch>> {
        self.canyons.as_ref()?;
        let parts = self
            .canyons_meeting(min, max, false)
            .into_iter()
            .map(|(plan, k)| {
                let walls = with_walls.then(|| self.canyon_walls_by(&plan, k, false));
                (plan, k, walls)
            })
            .collect();
        Some(Arc::new(Patch::new(min, max, parts, min_w)))
    }

    /// Make the canyons' parts a job over `[min, max]` at width `q` reads, the
    /// regions they are made from first: part 1 of every cell it meets, and
    /// part 3 of every canyon that lifts it when the job reads the walls.
    fn prepare_canyons(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        // The lake guard (`Hydro::lifted`) asks whether a canyon lifts the square of a
        // lake the job reads, whose middle lies up to the gather's reach outside the area
        // and whose square reaches up to 1.6 radii from it: the plans of the cells that
        // area meets are made here too, on the worker, not by the thread that asks.
        if self.lakes {
            let grow = LAKE_GUARD_GROW;
            for (ci, cj) in cells_meeting(
                [min[0] - grow, min[1] - grow],
                [max[0] + grow, max[1] + grow],
            ) {
                for k in part1_regions(ci, cj) {
                    self.make_with_parents(k);
                }
                self.canyon_cell_by(ci, cj, true);
            }
        }
        for (ci, cj) in cells_meeting(min, max) {
            let plan = self.prepare_cell(ci, cj);
            if !reads_walls(q) {
                continue;
            }
            for k in 0..plan.canyons.len() {
                if lifts(&plan.canyons[k], min, max) {
                    self.prepare_walls(&plan, k);
                }
            }
        }
    }

    /// Part 1 of cell `(ci, cj)`, by a worker: the regions it is made from first.
    fn prepare_cell(&self, ci: i64, cj: i64) -> Arc<CellPlan> {
        for k in part1_regions(ci, cj) {
            self.make_with_parents(k);
        }
        self.canyon_cell_by(ci, cj, true)
    }

    /// Part 3 of canyon `k` of `plan`, by a worker: the regions it is made from
    /// first.
    fn prepare_walls(&self, plan: &CellPlan, k: usize) {
        let ((ci, cj), canyon) = (plan.cell, &plan.canyons[k]);
        if self.store().peek_walls(ci, cj, k).is_some() {
            return;
        }
        let (lo, hi) = canyon_walls::relief_area(canyon);
        let _ = self.node_range_in(lo, hi, &|key| Some(self.made_for(key, true)));
        let climb = self.store().climb(self.seed);
        let m = canyon_walls::margin(self, canyon, &climb);
        for key in canyon_walls::regions(canyon, m) {
            self.make_with_parents(key);
        }
        self.canyon_walls_by(plan, k, true);
    }

    /// Whether every canyon part a job over `[min, max]` at width `q` reads is
    /// made: never makes one and never waits.
    fn canyons_ready(&self, min: [i32; 2], max: [i32; 2], q: i32) -> bool {
        let Some(store) = &self.canyons else {
            return true;
        };
        cells_meeting(min, max).all(|(ci, cj)| {
            let Some(plan) = store.peek_cell(ci, cj) else {
                return false;
            };
            !reads_walls(q)
                || (0..plan.canyons.len()).all(|k| {
                    !lifts(&plan.canyons[k], min, max) || store.peek_walls(ci, cj, k).is_some()
                })
        })
    }

    /// The lowest the canyons' own floors cut the land to over `[min, max]`, 1/256
    /// block (§12.21.13); `i32::MAX` where none does. From part 1 and the land's
    /// bound alone: a floor is cut [`FloorKind::deepest`] under its own river at most,
    /// which lies over the land's lowest there, and it reaches no farther from that river
    /// than the floor. `make`: `None` for the parts and regions that are
    /// made and nothing else (`None` if one is not), else whether a worker asks.
    fn canyon_floor_bound(&self, min: [i32; 2], max: [i32; 2], make: Option<bool>) -> Option<i32> {
        /// The river's own half width and what the floor's record reaches beyond
        /// its edge, at most, blocks.
        const ROUND: i32 = 128;
        let mut low = i32::MAX;
        let Some(store) = self.canyons.as_ref() else {
            return Some(low);
        };
        if store.floors() == Floors::Valley {
            return Some(low);
        }
        for (ci, cj) in cells_meeting(min, max) {
            let plan = match make {
                Some(worker) => self.canyon_cell_by(ci, cj, worker),
                None => store.peek_cell(ci, cj)?,
            };
            for c in &plan.canyons {
                let Some(kind) = c.bottom.filter(|_| c.max_lift_in(min, max) != 0) else {
                    continue;
                };
                let by = c.floor.ceil() as i32 + ROUND;
                let (a, b) = (min.map(|v| v - by), max.map(|v| v + by));
                let (lo, hi, wet) = self.node_range_in(a, b, &|k| match make {
                    Some(worker) => Some(self.made_for(k, worker)),
                    None => self.cache.peek(k),
                })?;
                let (lo, _) = widen(bound_level(a, b), lo, hi, wet, self.reach);
                low = low.min(lo - kind.deepest() * 256);
            }
        }
        Some(low)
    }

    /// The most the canyons lift the land over `[min, max]`, 1/256 block, from
    /// part 1 alone; `None` if a cell's part 1 is not made and `make` is false.
    fn canyon_lift_bound(&self, min: [i32; 2], max: [i32; 2], make: bool) -> Option<i32> {
        let Some(store) = &self.canyons else {
            return Some(0);
        };
        let mut top = 0;
        for (ci, cj) in cells_meeting(min, max) {
            let plan = if make {
                self.canyon_cell_by(ci, cj, false)
            } else {
                store.peek_cell(ci, cj)?
            };
            for c in &plan.canyons {
                top = top.max(c.max_lift_in(min, max));
            }
        }
        Some(top)
    }
}

/// How far past the area a job reads a lake's square can reach, blocks (chosen, covers the
/// biggest lake: 0.13 of a spacing of 16,384 is 2,130 radius, 1.6 of it 3,408, and the
/// gather's pad of half a spacing, 8,192, is more than the middle can lie outside).
const LAKE_GUARD_GROW: i32 = 8_192 + 3_500;

/// The map-level-1 regions part 1 of cell `(ci, cj)` reads: the cell and 32 km
/// round it (its lines' query reaches three node spacings out, and a
/// candidate's stretch is walked down up to eight nodes, some 23 km, from a
/// node at least 6 km inside the cell before it is found to leave it).
fn part1_regions(ci: i64, cj: i64) -> Vec<RegionKey> {
    use crate::worldgen::canyon::CELL;
    let pad = 32_768;
    let lo = [ci * CELL - pad, cj * CELL - pad];
    let hi = [(ci + 1) * CELL + pad, (cj + 1) * CELL + pad];
    let rsz = REGION_NODES as i64 * SPACING[1] as i64;
    let mut out = vec![];
    for rz in lo[1].div_euclid(rsz)..=hi[1].div_euclid(rsz) {
        for rx in lo[0].div_euclid(rsz)..=hi[0].div_euclid(rsz) {
            out.push(RegionKey::new(1, rx, rz));
        }
    }
    out
}

impl std::fmt::Debug for Maps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Maps(seed {})", self.seed)
    }
}

/// The regions of `level` that hold nodes `[x0, x0 + w) x [z0, z0 + h)`.
fn regions_of(level: usize, x0: i64, z0: i64, w: i64, h: i64) -> Vec<RegionKey> {
    let r = REGION_NODES as i64;
    let mut out = vec![];
    for rz in z0.div_euclid(r)..=(z0 + h - 1).div_euclid(r) {
        for rx in x0.div_euclid(r)..=(x0 + w - 1).div_euclid(r) {
            out.push(RegionKey::new(level, rx, rz));
        }
    }
    out
}

/// The regions of `level` a view over `[min, max]` blocks reads.
fn regions_for_area(level: usize, min: [i32; 2], max: [i32; 2]) -> Vec<RegionKey> {
    let sp = SPACING[level];
    let node = |v: i32, d: i64| (v as f64 / sp).floor() as i64 + d;
    let (i0, i1) = (node(min[0] - LATTICE, -2), node(max[0] + LATTICE, 2));
    let (j0, j1) = (node(min[1] - LATTICE, -2), node(max[1] + LATTICE, 2));
    regions_of(level, i0, j0, i1 - i0 + 1, j1 - j0 + 1)
}

/// The regions a view from `eye` needs, in the order they should be made: coarse
/// map levels before fine, then nearest first, then those ahead of the movement
/// (a pure function: the same arguments give the same list).
///
/// `heading` is the direction of movement (any length, zero for none), `reach`
/// the view distance in blocks. Map level 3 is needed to 30 km, map level 2 to
/// 90 km, levels 1 and 0 to `reach` (§12.7); the parents these need are made by
/// [`Maps::make_next`] as it goes, so they need not be listed.
pub fn wanted(eye: [f64; 2], heading: [f64; 2], reach: f64) -> Wanted {
    const REACH: [f64; LEVELS] = [f64::INFINITY, f64::INFINITY, 90_000.0, 30_000.0];
    let hl = (heading[0] * heading[0] + heading[1] * heading[1]).sqrt();
    let mut out: Vec<(usize, i64, i64, RegionKey)> = vec![];
    for level in 0..LEVELS {
        let size = REGION_NODES as f64 * SPACING[level];
        let reach = reach.min(REACH[level]);
        let (a0, a1) = (
            ((eye[0] - reach) / size).floor() as i64,
            ((eye[0] + reach) / size).floor() as i64,
        );
        let (b0, b1) = (
            ((eye[1] - reach) / size).floor() as i64,
            ((eye[1] + reach) / size).floor() as i64,
        );
        for rz in b0..=b1 {
            for rx in a0..=a1 {
                // Distance from the eye to the nearest point of the region.
                let (lx, lz) = (rx as f64 * size, rz as f64 * size);
                let dx = (lx - eye[0]).max(eye[0] - (lx + size)).max(0.0);
                let dz = (lz - eye[1]).max(eye[1] - (lz + size)).max(0.0);
                let d = (dx * dx + dz * dz).sqrt();
                if d > reach {
                    continue;
                }
                // How far ahead the region's middle lies: higher is more ahead.
                let (mx, mz) = (lx + size / 2.0 - eye[0], lz + size / 2.0 - eye[1]);
                let ml = (mx * mx + mz * mz).sqrt().max(1e-9);
                let ahead = if hl > 0.0 {
                    (mx * heading[0] + mz * heading[1]) / (ml * hl)
                } else {
                    0.0
                };
                // Nearest first by rings of a 64th of a region; ahead breaks the ties.
                out.push((
                    level,
                    (d / (size / 64.0)).floor() as i64,
                    -((ahead * 1000.0).round() as i64),
                    RegionKey::new(level, rx, rz),
                ));
            }
        }
    }
    out.sort();
    Wanted::new(out.into_iter().map(|t| t.3).collect())
}

/// The regions a view needs, in the order they should be made, with a cursor
/// that [`Maps::make_next`] moves over what is made. One list per position of the
/// eye: when it moves on, make a new one.
#[derive(Debug)]
pub struct Wanted {
    keys: Vec<RegionKey>,
    next: AtomicUsize,
}

impl Wanted {
    pub fn new(keys: Vec<RegionKey>) -> Self {
        Self {
            keys,
            next: AtomicUsize::new(0),
        }
    }

    pub fn keys(&self) -> &[RegionKey] {
        &self.keys
    }

    /// How many of the first keys are known to be made.
    pub fn done(&self) -> usize {
        self.next.load(Ordering::Relaxed)
    }
}

/// The maps a [`View`] reads its land field and steepness from: borrowed, or a
/// share of them.
enum MapsRef<'a> {
    Borrowed(&'a Maps),
    Shared(Arc<Maps>),
}

impl std::ops::Deref for MapsRef<'_> {
    type Target = Maps;
    fn deref(&self) -> &Maps {
        match self {
            MapsRef::Borrowed(m) => m,
            MapsRef::Shared(m) => m,
        }
    }
}

/// A column and the land the fit gave it.
type Fit = ((i32, i32), i32);

/// Sixteen fits of map level 3, those of the columns asked last, each in the slot its place
/// on the lattice gives it: four by four beside each other have one each. An accelerator.
#[derive(Default)]
pub(crate) struct LastFits(std::sync::Mutex<[Option<Fit>; 16]>);

/// A rectangle of regions of one map level, held so that columns can be answered
/// without a lock.
pub struct View<'a> {
    maps: MapsRef<'a>,
    level: usize,
    rx0: i64,
    rz0: i64,
    nx: usize,
    nz: usize,
    cells: Vec<Arc<Made>>,
    near: NearSeas,
    steep_near: <Steep as Steepness>::Near,
    /// The area the view was taken for (blocks, inclusive).
    area: ([i32; 2], [i32; 2]),
    /// The corners of the land field's lattice over the area, made once, on
    /// the first read of a coarse level ([`View::land_at`]).
    land: OnceLock<LandCorners>,
    /// The rock's tilt over the area, from the first read of map level 3 on
    /// ([`View::tilt`]); `None` on a land without rock.
    tilts: OnceLock<Option<Tilts>>,
    /// The faults that throw the rock where a fit of the area reads a node, from the first
    /// fit on ([`View::side`]).
    faults: OnceLock<Vec<(FaultLine, f64)>>,
    /// A test reads the land field exactly, to measure the lattice against.
    #[cfg(test)]
    exact_land: bool,
}

impl View<'_> {
    /// This view with the land field read exactly at every column: what the
    /// lattice is compared with.
    #[cfg(test)]
    pub(crate) fn with_exact_land(mut self) -> Self {
        self.exact_land = true;
        self
    }

    pub fn level(&self) -> usize {
        self.level
    }

    /// The land at a column as [`Maps::ground`] has it, where this view is of map level 3
    /// and was taken for that column: with no lock and no view of the column's own.
    pub(crate) fn land_here(&self, x: i32, z: i32, last: &LastFits) -> Option<i32> {
        let ([x0, z0], [x1, z1]) = self.area;
        let here = (x0..=x1).contains(&x) && (z0..=z1).contains(&z);
        (self.level == 3 && here).then(|| self.ground_beside(x, z, last))
    }

    fn node(&self, i: i64, j: i64) -> GroundNode {
        let r = REGION_NODES as i64;
        let (rx, rz) = (i.div_euclid(r) - self.rx0, j.div_euclid(r) - self.rz0);
        assert!(
            (0..self.nx as i64).contains(&rx) && (0..self.nz as i64).contains(&rz),
            "a column outside the area the view was taken for"
        );
        self.cells[rz as usize * self.nx + rx as usize]
            .ground
            .node(i.rem_euclid(r) as usize, j.rem_euclid(r) as usize)
    }

    /// The ground at a column of this view's map level, in blocks, with no rise,
    /// and the land field there if it was asked for.
    ///
    /// Map level 3 asks the field only at a coast (a node at sea in the window).
    /// The coarse levels always: a bay or a lagoon narrower than about 1.6
    /// spacings has no node at sea in the window and would be drawn as land,
    /// turning to water at the switch to map level 3. Where the field says sea
    /// the sea floor is the answer, whatever the nodes say.
    fn ground_parts(&self, x: i32, z: i32) -> (f64, Option<f64>) {
        self.ground_parts_with(f64::from(x), f64::from(z), || self.tilt(x, z))
    }

    /// The tilt of the rock at a column, 1/256 block, as this view's map level sees it. Map
    /// level 3 reads it from what the whole view shares ([`Tilts`]).
    fn tilt(&self, x: i32, z: i32) -> i32 {
        let (steep, near) = (&self.maps.steep, &self.steep_near);
        if self.level != 3 {
            return steep.tilt(near, self.level, f64::from(x), f64::from(z));
        }
        let tilts = self
            .tilts
            .get_or_init(|| steep.tilts(self.area.0, self.area.1));
        tilts
            .as_ref()
            .map_or(0, |tilts| steep.tilt_over(tilts, near, x, z))
    }

    /// The side of the rock's faults that a column lies on, for the nodes its fit reads;
    /// `None` where no fault throws them apart.
    fn side(&self, x: f64, z: f64) -> Option<Side<'_>> {
        let reach = FIT_REACH * SPACING[self.level];
        // (The lattice of a tile reaches a cell past the area.)
        let faults = self.faults.get_or_init(|| {
            let ([x0, z0], [x1, z1]) = self.area;
            let min = [x0 - LATTICE, z0 - LATTICE];
            let max = [x1 + LATTICE, z1 + LATTICE];
            self.maps.steep.faults(min, max, reach)
        });
        Side::of(self.maps.steep.seed(), faults, (x, z), reach)
    }

    /// The plane fitted through the 5 x 5 nodes round a column, each as high as `seen` says:
    /// they lie in one region almost everywhere, so find it once and read them by index (the
    /// same nodes in the same order, so the same bits) instead of working the
    /// region out again for every one of the 25.
    fn fit_nodes(&self, x: f64, z: f64, seen: impl Fn(&GroundNode) -> f64) -> (f64, bool) {
        let sp = SPACING[self.level];
        let (i0, j0) = ((x / sp).floor() as i64 - 2, (z / sp).floor() as i64 - 2);
        let r = REGION_NODES as i64;
        let (rx, rz) = (i0.div_euclid(r) - self.rx0, j0.div_euclid(r) - self.rz0);
        let (li, lj) = (i0.rem_euclid(r), j0.rem_euclid(r));
        if li + 4 < r
            && lj + 4 < r
            && (0..self.nx as i64).contains(&rx)
            && (0..self.nz as i64).contains(&rz)
        {
            let ground = &self.cells[rz as usize * self.nx + rx as usize].ground;
            let mut node =
                |i: i64, j: i64| ground.node((li + i - i0) as usize, (lj + j - j0) as usize);
            fit_plane(sp, x, z, &mut node, seen)
        } else {
            fit_plane(sp, x, z, &mut |i, j| self.node(i, j), seen)
        }
    }

    /// [`ground_parts`](Self::ground_parts) with the rock's tilt given by `tilt`, which is
    /// asked where there is rock.
    fn ground_parts_with(&self, x: f64, z: f64, tilt: impl Fn() -> i32) -> (f64, Option<f64>) {
        // Every node is carried to the column along the form of the mountain it stands on:
        // what lies between two nodes is the mountain's own flank, and its top is a point on
        // every map level.
        let lift = self.maps.steep.lift(&self.steep_near, self.level, x, z);
        let (t, coast) = match self.maps.steep.rock().filter(|_| self.level >= 2) {
            None => self.fit_nodes(x, z, |n| n.h + (lift - n.lift)),
            Some(stack) => {
                // The plane is fitted through the nodes' R (the height within the
                // stack) and turned back with the tilt of the column itself:
                // ledges stay sharp at the layer's own edge (§12.15). A node across a fault
                // is seen in the rock of the column's own side, or level land would be as
                // rough there as the fault throws the rock.
                const R_UNIT: f64 = 256.0 * 65536.0;
                let side = self.side(x, z);
                let (r, coast) = self.fit_nodes(x, z, |n| {
                    let h = ((n.h - n.lift + lift) * 256.0).round() as i64;
                    let moved = |side: &Side| (side.moved(n.x, n.z) * 256.0).round() as i64;
                    let moved = side.as_ref().map_or(0, moved);
                    stack.r(h - i64::from(n.tilt) - moved) as f64 / R_UNIT
                });
                let up = i64::from(tilt()) + stack.rinv((r * R_UNIT).floor() as i64);
                (up as f64 / 256.0, coast)
            }
        };
        if !coast && self.level == 3 {
            return (t, None);
        }
        let k = self.land_at(x, z);
        if k < 0.0 {
            (k * SEA_FLOOR_PER_FIELD, Some(k))
        } else if coast {
            (t.max(0.3), Some(k))
        } else {
            (t, Some(k))
        }
    }

    /// **The land field at a column** (§12.4): exact on map level 3, where a
    /// coast needs it; on map levels 1 and 2 the bilinear mix of its exact
    /// values at the corners of the world-aligned cells of [`LAND_CELL`]
    /// blocks (one node spacing of level 1, level 2's own). The field's detail
    /// narrower than that is what those levels leave out anyway, and the
    /// corners are made once for a patch ([`LandCorners`]): one definition for
    /// a single sample and for a patch, to the bit.
    pub(crate) fn land_at(&self, x: f64, z: f64) -> f64 {
        self.land_of(x, z)
    }

    /// The field itself at a place, as this view's map level sees it: with the
    /// islands from [`ISLAND_LEVEL`] on.
    fn land_exact(&self, x: f64, z: f64) -> f64 {
        self.maps
            .land
            .sample_level(Some(&self.near), self.level, x, z)
            .0
    }

    fn land_of(&self, x: f64, z: f64) -> f64 {
        let Some(cell) = LAND_CELL[self.level] else {
            return self.land_exact(x, z);
        };
        #[cfg(test)]
        if self.exact_land {
            return self.land_exact(x, z);
        }
        let k = self.land_mix(cell, x, z);
        // Near a coast the field is slow (a few 1e-5 a block) and a mix that is
        // out by 1e-4 puts the shore tens of blocks off: there it is read exactly.
        if k.abs() < land_zone(self.maps.land.rules(), self.level) {
            return self.land_exact(x, z);
        }
        // An island of a group is narrower than the lattice and far from zero
        // in it: where one may stand, map level 2 reads the field itself.
        if self.level >= GROUP_LEVEL_SEEN && self.maps.land.near_a_group(x, z) {
            return self.land_exact(x, z);
        }
        k
    }

    /// The mix of the corners alone, with no coast zone: what the bound test
    /// measures.
    #[cfg(test)]
    pub(crate) fn land_mix_only(&self, x: f64, z: f64) -> f64 {
        self.land_mix(LAND_CELL[self.level].expect("a level with a lattice"), x, z)
    }

    fn land_mix(&self, cell: i32, x: f64, z: f64) -> f64 {
        let l = f64::from(cell);
        let (cx, cz) = ((x / l).floor(), (z / l).floor());
        let table = self.land.get_or_init(|| self.land_corners(cell));
        let corner = |di: i64, dj: i64| {
            let (i, j) = (cx as i64 + di, cz as i64 + dj);
            let at = || self.land_exact(i as f64 * l, j as f64 * l);
            table
                .get(i, j)
                .map_or_else(at, |slot| *slot.get_or_init(at))
        };
        fold_mix(
            [corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)],
            (x - cx * l) / l,
            (z - cz * l) / l,
        )
    }

    /// The table of the land field's corners over the view's area, plus one
    /// cell on every side (a column at the edge mixes the next corner). Empty:
    /// each corner is made when first read, so an area far larger than the
    /// columns read from it (the root patches') costs what is read.
    fn land_corners(&self, cell: i32) -> LandCorners {
        let (min, max) = self.area;
        let c = |v: i32| v.div_euclid(cell) as i64;
        let (i0, j0) = (c(min[0]), c(min[1]));
        let (w, h) = ((c(max[0]) + 2 - i0) as usize, (c(max[1]) + 2 - j0) as usize);
        LandCorners {
            i0,
            j0,
            w,
            h,
            k: (0..w * h).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The lowest and the highest of the nodes that the ground of a column is fitted through,
    /// each carried to the column along the mountain's form, blocks.
    #[cfg(test)]
    pub(crate) fn nodes_round(&self, x: i32, z: i32) -> [f64; 2] {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let lift = self.maps.steep.lift(&self.steep_near, self.level, fx, fz);
        let between = std::cell::Cell::new([f64::MAX, f64::MIN]);
        self.fit_nodes(fx, fz, |n| {
            let (h, [low, high]) = (n.h - n.lift + lift, between.get());
            between.set([low.min(h), high.max(h)]);
            h
        });
        between.get()
    }

    /// [`ground_fit`](Self::ground_fit) with the fold made exactly at the column
    /// instead of on its lattice: what the lattice is compared with.
    #[cfg(test)]
    pub(crate) fn ground_fit_exact_fold(&self, x: i32, z: i32) -> i32 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let exact = || self.maps.steep.tilt(&self.steep_near, self.level, fx, fz);
        (self.ground_parts_with(fx, fz, exact).0 * 256.0).floor() as i32
    }

    /// The ground of this view's map level at a column, in 1/256 block above sea
    /// level, no rise. On map level 3 this is the lattice definition (§12.13): the
    /// fit is made at every `LATTICE`th block and the columns between are the
    /// bilinear mix of the four corners, in integers; on the lattice it is the fit
    /// itself. The other levels are one fit a column.
    pub fn ground(&self, x: i32, z: i32) -> i32 {
        if self.level != 3 {
            return self.ground_fit(x, z);
        }
        self.mixed(x, z, |i, j| self.ground_fit(i * LATTICE, j * LATTICE))
    }

    /// [`ground`](Self::ground) of map level 3 for columns that are asked beside each other:
    /// from the fits of the `last` ones where they are there.
    fn ground_beside(&self, x: i32, z: i32, last: &LastFits) -> i32 {
        let mut last = last.0.lock().expect("the last fits' lock");
        self.mixed(x, z, |i, j| {
            let kept = &mut last[((j & 3) << 2 | i & 3) as usize];
            match *kept {
                Some((at, fit)) if at == (i, j) => fit,
                _ => {
                    let fit = self.ground_fit(i * LATTICE, j * LATTICE);
                    *kept = Some(((i, j), fit));
                    fit
                }
            }
        })
    }

    /// [`ground_lod`](Self::ground_lod) for columns that are asked beside each other.
    pub(crate) fn ground_lod_beside(&self, x: i32, z: i32, last: &LastFits) -> i32 {
        match self.level {
            3 => self.ground_beside(x, z, last),
            _ => self.ground_lod(x, z),
        }
    }

    /// The mix of the lattice's fits round a column on map level 3.
    fn mixed(&self, x: i32, z: i32, mut fit: impl FnMut(i32, i32) -> i32) -> i32 {
        let (i, j) = (x.div_euclid(LATTICE), z.div_euclid(LATTICE));
        let (u, v) = (x.rem_euclid(LATTICE), z.rem_euclid(LATTICE));
        let mut at = |di: i32, dj: i32| fit(i + di, j + dj);
        if u == 0 && v == 0 {
            return at(0, 0);
        }
        mix([at(0, 0), at(1, 0), at(0, 1), at(1, 1)], u, v)
    }

    /// The fit itself at a column of this view's map level, in 1/256 block: the
    /// lattice of [`ground`](Self::ground) is made of it.
    pub fn ground_fit(&self, x: i32, z: i32) -> i32 {
        (self.ground_parts(x, z).0 * 256.0).floor() as i32
    }

    /// The ground of every column of `[min, max]` on map level 3: the lattice
    /// made once, after that a column is four reads, no lock and no fit. Equal to
    /// [`ground`](Self::ground) at every column.
    pub fn tile(&self, min: [i32; 2], max: [i32; 2]) -> Tile {
        assert_eq!(self.level, 3, "a tile is of map level 3");
        let ((i0, j0), (w, h)) = lattice_over(min, max);
        let (i1, j1) = (i0 + w as i32 - 1, j0 + h as i32 - 1);
        let mut g = Vec::with_capacity(w * h);
        for j in j0..=j1 {
            for i in i0..=i1 {
                g.push(self.ground_fit(i * LATTICE, j * LATTICE));
            }
        }
        Tile { i0, j0, w, h, g }
    }

    /// [`ground_lod`](Self::ground_lod) at a column, or at the nearest one of the view's area.
    pub(crate) fn ground_in_reach(&self, x: i32, z: i32) -> i32 {
        let ([x0, z0], [x1, z1]) = self.area;
        self.ground_lod(x.clamp(x0, x1), z.clamp(z0, z1))
    }

    /// As [`Maps::ground_lod`]: the ground with the rise that stands in for the
    /// finer levels this view's map level leaves out. The rises add up: map level
    /// 1 stands in for 2 and for 3.
    pub fn ground_lod(&self, x: i32, z: i32) -> i32 {
        if self.level == 3 {
            return self.ground(x, z);
        }
        let (fx, fz) = (x as f64, z as f64);
        let (mut g, k) = self.ground_parts(x, z);
        // The rise only where it is land: a sea floor is the field's.
        if let Some(k) = k.filter(|&k| k >= 0.0 && self.level < 3) {
            for l in self.level..3 {
                g += RISE[l]
                    * self.maps.steep.steep(&self.steep_near, l + 1, fx, fz, k)
                    * SPACING[l];
            }
        }
        (g * 256.0).floor() as i32
    }
}

/// Blocks between the points the ground is fitted at on map level 3.
pub const LATTICE: i32 = 4;

/// Blocks between the corners of the land field's lattice, per map level:
/// `None` where the field is read exactly (level 3 and the voxels' own).
/// **Chosen**, not derived: one node spacing of the level up to level 2's 256
/// blocks and level 1's 2,048 (a patch then needs at most 129 x 129 corners),
/// proven under a quarter pixel by `the_land_lattice_stays_under_a_quarter_pixel`.
pub const LAND_CELL: [Option<i32>; LEVELS] = [None, Some(2048), Some(256), None];

/// How far from zero the lattice's value must be for the lattice to answer, per
/// map level: nearer than this to a coast the field is read exactly. It is
/// more than twice the most the mix was ever found out by
/// (`the_land_lattice_is_out_by_less_than_its_zone`), so the sign of the field,
/// the shore, is always the exact one. **Chosen**, not derived.
/// The zone is also wide enough that the sea floor is exact down to 64 blocks
/// (64 blocks is 0.0123 of the field, and the mix is out by up to 0.0053 there): water shallower than that is seen
/// through up close, and a floor the lattice moved would show
/// (`the_sea_floor_error_of_the_lattice_is_known`); deeper, beyond the join the
/// far terrain's water is opaque.
pub const LAND_ZONE: [f64; LEVELS] = [0.0, 0.02, 0.015, 0.0];

/// How far an island of a group reaches from its shore to its top at most, in
/// blocks: what a bound of a coarser map level over the sea is raised by.
const GROUP_REACH: f64 = 3000.0;

/// [`LAND_ZONE`] on the decided land: the side of an arm is steeper in the
/// field than an open coast, and an inland sea's edge is pulled at harder, so
/// the mix is out by more (`tests_land::the_land_lattice_is_out_by_less_than_its_zone`).
pub const LAND_ZONE_ARMS: [f64; LEVELS] = [0.0, 0.15, 0.015, 0.0];

/// The zone of the lattice of a map level under `rules`.
pub fn land_zone(rules: LandRules, level: usize) -> f64 {
    match rules.field {
        Field::AsBuilt => LAND_ZONE[level],
        Field::Arms => LAND_ZONE_ARMS[level],
    }
}

/// The land field at the corners of a lattice of cells, over an area, each
/// made when first read.
#[derive(Debug)]
struct LandCorners {
    i0: i64,
    j0: i64,
    w: usize,
    h: usize,
    k: Vec<OnceLock<f64>>,
}

impl LandCorners {
    fn get(&self, i: i64, j: i64) -> Option<&OnceLock<f64>> {
        let (di, dj) = (i - self.i0, j - self.j0);
        ((0..self.w as i64).contains(&di) && (0..self.h as i64).contains(&dj))
            .then(|| &self.k[dj as usize * self.w + di as usize])
    }
}

/// Blocks between the points the rock's fold tilt is made at, on map level 3.
pub(crate) const FOLD_LATTICE: i32 = 16;

/// The bilinear mix of four corner values `[00, 10, 01, 11]` at `(u, v)`, both 0
/// to 1: one function for the rock's fold and for the land field's lattice
/// (every read of a lattice goes through it), and for the direct fit and the
/// tile, so they agree to the bit.
#[inline]
pub(crate) fn fold_mix(c: [f64; 4], u: f64, v: f64) -> f64 {
    (c[0] * (1.0 - u) + c[1] * u) * (1.0 - v) + (c[2] * (1.0 - u) + c[3] * u) * v
}

/// The bilinear mix of the four corners `[00, 10, 01, 11]` at `(u, v)` of a
/// lattice cell, in integers: exact on the corners.
#[inline]
fn mix(c: [i32; 4], u: i32, v: i32) -> i32 {
    let (u, v) = (u as i64, v as i64);
    let l = LATTICE as i64;
    (((l - u) * (l - v) * c[0] as i64
        + u * (l - v) * c[1] as i64
        + (l - u) * v * c[2] as i64
        + u * v * c[3] as i64)
        >> 4) as i32
}

/// The lattice points a tile over `[min, max]` (blocks, inclusive) holds: its
/// first, and how many each way -- the corners of every lattice cell the area
/// touches.
fn lattice_over(min: [i32; 2], max: [i32; 2]) -> ((i32, i32), (usize, usize)) {
    let first = min.map(|v| v.div_euclid(LATTICE));
    let last = max.map(|v| v.div_euclid(LATTICE) + 1);
    let count = |k: usize| (last[k] - first[k] + 1) as usize;
    ((first[0], first[1]), (count(0), count(1)))
}

/// The ground of an area of map level 3: the lattice, made once.
#[derive(Debug, PartialEq, Eq)]
pub struct Tile {
    i0: i32,
    j0: i32,
    w: usize,
    h: usize,
    g: Vec<i32>,
}

impl Tile {
    /// How many fits the tile holds: what the tests count a chunk's ground by.
    pub fn fits(&self) -> usize {
        self.g.len()
    }

    /// The highest lattice point of the tile (1/256 block): no column of it is higher.
    pub fn max_ground(&self) -> i32 {
        self.g.iter().copied().max().unwrap_or(0)
    }

    /// The ground at a column, or `None` outside the rectangle the tile was made for.
    pub fn get(&self, x: i32, z: i32) -> Option<i32> {
        self.inside(x, z).then(|| self.ground(x, z))
    }

    fn inside(&self, x: i32, z: i32) -> bool {
        let (i, j) = (
            x.div_euclid(LATTICE) - self.i0,
            z.div_euclid(LATTICE) - self.j0,
        );
        i >= 0 && j >= 0 && (i as usize) + 1 < self.w && (j as usize) + 1 < self.h
    }

    /// The columns the tile answers for, `(min, max)` in blocks, inclusive.
    pub fn area(&self) -> ([i32; 2], [i32; 2]) {
        let first = [self.i0, self.j0];
        let cells = [self.w as i32 - 1, self.h as i32 - 1];
        (
            first.map(|i| i * LATTICE),
            [0, 1].map(|k| (first[k] + cells[k]) * LATTICE - 1),
        )
    }

    /// Whether every column of `[min, max]` (inclusive) is inside the tile.
    pub fn covers(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        self.inside(min[0], min[1]) && self.inside(max[0], max[1])
    }

    /// The ground at a column, in 1/256 block: four reads.
    #[inline]
    pub fn ground(&self, x: i32, z: i32) -> i32 {
        let (i, j) = (
            x.div_euclid(LATTICE) - self.i0,
            z.div_euclid(LATTICE) - self.j0,
        );
        assert!(
            i >= 0 && j >= 0 && (i as usize) + 1 < self.w && (j as usize) + 1 < self.h,
            "a column outside the tile"
        );
        let k = j as usize * self.w + i as usize;
        mix(
            [
                self.g[k],
                self.g[k + 1],
                self.g[k + self.w],
                self.g[k + self.w + 1],
            ],
            x.rem_euclid(LATTICE),
            z.rem_euclid(LATTICE),
        )
    }
}

/// The widest an area `surface_bound` reads from each map level: one region of
/// that level.
pub(super) fn bound_level(min: [i32; 2], max: [i32; 2]) -> usize {
    let extent = ((max[0] as i64 - min[0] as i64).max(max[1] as i64 - min[1] as i64) + 1) as f64;
    // The finest level whose region is at least as wide as the area, so no
    // region of a finer level is made for an area wider than it.
    (0..LEVELS)
        .rev()
        .find(|&l| extent <= REGION_NODES as f64 * SPACING[l])
        .unwrap_or(0)
}

impl Maps {
    /// The lowest and highest the ground can be over `[min, max]` (blocks,
    /// inclusive), in 1/256 block above sea level, from the regions alone.
    ///
    /// Derivation: the area reads map level `L` (the finest whose region is as wide
    /// as the area: never a level-3 region for an area wider than one), and the
    /// lowest and highest node of the squares of the pyramid that cover it and the
    /// nodes the plane fit reads around it; the fitted plane may lie outside the
    /// nodes by `OVERSHOOT` of their spread, and the finer levels climb above
    /// their parent's river by at most `CLIMB[L]` inside a cell (never under it,
    /// so only upward); a square with sea in it reaches down to `SEA_FLOOR_MIN`.
    /// `surface_bound_holds` is the judge.
    ///
    /// With the canyons (§12.21.6) the lower bound is the maps' own (lifting
    /// never lowers), or what a canyon's own floor is cut to
    /// ([`canyon_floor_bound`](Self::canyon_floor_bound)), and the upper one adds
    /// the most `P` lifts the area.
    pub fn surface_bound(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32) {
        let (lo, hi) = self.ground_bound(min, max);
        let made = "made on demand";
        let (lo, hi) = self
            .lakes_widen(min, max, lo, hi, &|k| Some(self.made(k)))
            .expect(made);
        let lift = self.canyon_lift_bound(min, max, true).expect(made);
        let floor = self.canyon_floor_bound(min, max, Some(false)).expect(made);
        (lo.min(floor), hi.saturating_add(lift))
    }

    /// **The bound with the lakes in it** (section 12.19 item 10): the ground's
    /// `(lo, hi)` taken down to the floor of every lake that can reach the area
    /// (`lake_ground` lies up to [`LAKE_FLOOR_MAX`] under the water) and up to its
    /// water's top (the nodes inside a lake stand under its water, so a patch's box
    /// built on the nodes' top can end under the water). Lakes are those of the
    /// bound level's regions, which list every lake whose extent touches them; a
    /// bound level of 0 or 1 (an area over 16 km across) lists no lake of the finer
    /// levels, so there the low side is taken down by the deepest floor outright.
    /// Without lakes (`has_lakes` off) the bound is returned as it is, to the bit.
    fn lakes_widen(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        lo: i32,
        hi: i32,
        get: &dyn Fn(RegionKey) -> Option<Arc<Made>>,
    ) -> Option<(i32, i32)> {
        if !self.lakes {
            return Some((lo, hi));
        }
        let level = bound_level(min, max);
        let size = REGION_NODES as f64 * SPACING[level];
        let (mut lo, mut hi) = (lo, hi);
        if level < 2 {
            lo = lo.saturating_sub(LAKE_FLOOR_MAX);
        }
        let (r0, r1) = (
            [
                (min[0] as f64 / size).floor() as i64,
                (min[1] as f64 / size).floor() as i64,
            ],
            [
                (max[0] as f64 / size).floor() as i64,
                (max[1] as f64 / size).floor() as i64,
            ],
        );
        for rz in r0[1]..=r1[1] {
            for rx in r0[0]..=r1[0] {
                let made = get(RegionKey::new(level, rx, rz))?;
                for l in made.lakes.iter() {
                    let reach = LAKE_REACH * l.r;
                    if l.x + reach < f64::from(min[0])
                        || l.x - reach > f64::from(max[0])
                        || l.z + reach < f64::from(min[1])
                        || l.z - reach > f64::from(max[1])
                    {
                        continue;
                    }
                    let top = bed_height(l.h);
                    // (A dry lake has no water: its flat is at its top, no floor.)
                    lo = lo.min(if l.dry { top } else { top - LAKE_FLOOR_MAX });
                    hi = hi.max(top);
                }
            }
        }
        // The water of a closed basin (§12.26) stands at its level, never over its rim
        // less `LEVEL_UNDER_RIM`, and the basin's nodes lie in the box of its level-0
        // nodes (a node's reach is a node more all round): the bound's top takes in
        // that cap. The cap, not the level: the level reads regions that a bound
        // never makes, and a bound is one rule made or not (`surface_bound_known`).
        let sp0 = SPACING[0];
        let size0 = REGION_NODES as f64 * sp0;
        let pad = sp0;
        for rz in ((f64::from(min[1]) - pad) / size0).floor() as i64
            ..=((f64::from(max[1]) + pad) / size0).floor() as i64
        {
            for rx in ((f64::from(min[0]) - pad) / size0).floor() as i64
                ..=((f64::from(max[0]) + pad) / size0).floor() as i64
            {
                let made = get(RegionKey::new(0, rx, rz))?;
                for b in made.ground.basins() {
                    if b.bounds[0] > b.bounds[2] || b.inflow <= 0 || b.rim > i64::from(i32::MAX) / 2
                    {
                        continue;
                    }
                    let (x0, z0) = (
                        (b.bounds[0] - 1) as f64 * sp0 - pad,
                        (b.bounds[1] - 1) as f64 * sp0 - pad,
                    );
                    let (x1, z1) = (
                        (b.bounds[2] + 2) as f64 * sp0 + pad,
                        (b.bounds[3] + 2) as f64 * sp0 + pad,
                    );
                    if x1 < f64::from(min[0])
                        || x0 > f64::from(max[0])
                        || z1 < f64::from(min[1])
                        || z0 > f64::from(max[1])
                    {
                        continue;
                    }
                    let cap = b.rim - super::basin::LEVEL_UNDER_RIM;
                    hi = hi.max(i32::try_from(cap).unwrap_or(i32::MAX));
                }
            }
        }
        Some((lo, hi))
    }

    /// [`surface_bound`](Self::surface_bound) of the ground without the
    /// canyons: what a canyon's record reads of the land round it.
    pub fn ground_bound(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32) {
        let (lo, hi, wet) = self.node_range(min, max);
        self.over_islands(
            bound_level(min, max),
            wet,
            widen(bound_level(min, max), lo, hi, wet, self.reach),
            [min, max],
        )
    }

    /// The lowest and highest node (1/256 block) of the squares of the bound's map
    /// level that cover the area and the nodes a fit reads around it, and whether
    /// any is at sea: what [`surface_bound`](Self::surface_bound) widens.
    pub fn node_range(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32, bool) {
        self.node_range_in(min, max, &|k| Some(self.made(k)))
            .expect("made on demand")
    }

    /// The land round a column by the nodes of map level 3 as they stand, 1/256 block: the
    /// height of the node the column belongs to, and the lowest and the highest within
    /// `reach` blocks along both axes. The regions are found once, and no plane is fitted
    /// through the nodes nor a fold of the rock made for it, so a search asks it of hundreds
    /// of places for what a few reads of the ground cost.
    pub fn nodes_round(&self, x: i32, z: i32, reach: i32) -> (i32, i32, i32) {
        let view = self.view(3, [x - reach, z - reach], [x + reach, z + reach]);
        let node = |v: i32| (f64::from(v) / SPACING[3]).floor() as i64;
        let height = |i: i64, j: i64| Some(view.node(i, j)).filter(|n| !n.bad).map(|n| n.h);
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for j in node(z - reach)..node(z + reach) {
            for h in (node(x - reach)..node(x + reach)).filter_map(|i| height(i, j)) {
                (low, high) = (low.min(h), high.max(h));
            }
        }
        [height(node(x), node(z)).unwrap_or(low), low, high]
            .map(|h| (h * 256.0) as i32)
            .into()
    }

    /// [`surface_bound`](Self::surface_bound) from the regions that are made and
    /// nothing else: `None` if one it needs is not. Never makes a region and never
    /// waits, so the render thread may call it.
    pub fn surface_bound_known(&self, min: [i32; 2], max: [i32; 2]) -> Option<(i32, i32)> {
        let (lo, hi, wet) = self.node_range_in(min, max, &|k| self.cache.peek(k))?;
        let level = bound_level(min, max);
        let (lo, hi) = self.over_islands(
            level,
            wet,
            widen(level, lo, hi, wet, self.reach),
            [min, max],
        );
        let (lo, hi) = self.lakes_widen(min, max, lo, hi, &|k| self.cache.peek(k))?;
        let lift = self.canyon_lift_bound(min, max, false)?;
        let floor = self.canyon_floor_bound(min, max, None)?;
        Some((lo.min(floor), hi.saturating_add(lift)))
    }

    /// Whether a lone island's land may lie in the blocks `[min, max]`
    /// ([`LandField::lone_in`]): where the bound of a wide area is raised.
    pub fn lone_island_in(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        self.land.lone_in(min, max)
    }

    /// A bound from the nodes of a map level that does not see the islands,
    /// over an area with sea in it, raised to the highest an island can stand:
    /// its widest radius at the steepest a stream climbs on the finest level.
    /// Loose on purpose (some 800 blocks over open sea): an island the bound
    /// does not know would be culled.
    fn over_islands(
        &self,
        level: usize,
        wet: bool,
        (lo, hi): (i32, i32),
        [min, max]: [[i32; 2]; 2],
    ) -> (i32, i32) {
        if !wet || level >= ISLAND_LEVEL || !self.land.rules().islands {
            return (lo, hi);
        }
        let hard = (self.reach / REACH).max(1.0);
        // Only where a lone island stands in the area: open sea without one
        // keeps the water's own bound, which is what lets a far patch over
        // it lie inside the voxels' hole (`far::maps_bound`).
        let lone = if self.land.lone_in(min, max) {
            ISLAND_RADIUS.1 * (1.0 + ISLAND_WOBBLE) * TOP[3] * hard
        } else {
            0.0
        };
        // An island of a group is at most some 3 km from its shore to its top.
        let group = if level < GROUP_LEVEL_SEEN {
            GROUP_REACH * TOP[2] * hard
        } else {
            0.0
        };
        let lift = lone.max(group);
        if lift <= 0.0 {
            return (lo, hi);
        }
        (lo, hi.max((lift * 256.0).ceil() as i32))
    }

    fn node_range_in(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        get: &dyn Fn(RegionKey) -> Option<Arc<Made>>,
    ) -> Option<(i32, i32, bool)> {
        let level = bound_level(min, max);
        let sp = SPACING[level];
        let r = REGION_NODES as i64;
        let node = |v: i32, d: i64| (v as f64 / sp).floor() as i64 + d;
        let (i0, i1) = (node(min[0] - LATTICE, -2), node(max[0] + LATTICE, 2));
        let (j0, j1) = (node(min[1] - LATTICE, -2), node(max[1] + LATTICE, 2));
        let (mut lo, mut hi, mut wet) = (i32::MAX, i32::MIN, false);
        // The largest squares of the pyramid that keep the number of them small.
        let mut k = BOUND_LEVELS; // `k == BOUND_LEVELS`: one whole region
        while k > 0 {
            let side = 2i64 << (k - 1); // square of side `2^k` nodes
            if (i1.div_euclid(side) - i0.div_euclid(side) + 1)
                * (j1.div_euclid(side) - j0.div_euclid(side) + 1)
                >= 4
            {
                break;
            }
            k -= 1;
        }
        // `k` is now the exponent of the square side used (0: single nodes).
        let side = 1i64 << k;
        for sj in j0.div_euclid(side)..=j1.div_euclid(side) {
            for si in i0.div_euclid(side)..=i1.div_euclid(side) {
                let (ni, nj) = (si * side, sj * side);
                let made = get(RegionKey::new(level, ni.div_euclid(r), nj.div_euclid(r)))?;
                let (li, lj) = (ni.rem_euclid(r) as usize, nj.rem_euclid(r) as usize);
                let (a, b, w) = if k == 0 {
                    let (n, top) = made.ground.node_top(li, lj);
                    (n, top, false)
                } else {
                    made.ground.square(k - 1, li, lj)
                };
                lo = lo.min(a);
                hi = hi.max(b);
                wet |= w;
            }
        }
        Some((lo, hi, wet))
    }
}

/// The bound from the nodes: widened for the plane and for the finer levels.
///
/// The low side is one 256th lower still. The ground is the floor of a plane
/// fitted through the nodes ([`fit_plane`]), whose weights start at `1e-12`: over
/// nodes of one height it lands a hair under them, and its floor one 256th under,
/// where the spread is 0 and widens nothing. The land has no such area; the floor
/// of a lake has (a finer level climbs across a parent's lake for nothing, §12.18).
fn widen(level: usize, lo: i32, hi: i32, wet: bool, reach: f64) -> (i32, i32) {
    let spread = (hi - lo) as f64;
    let (low, high) = (
        lo as f64 - OVERSHOOT * spread,
        hi as f64 + OVERSHOOT * spread + ceiling(level, reach) * 256.0,
    );
    let low = if wet {
        low.min(SEA_FLOOR_MIN * 256.0)
    } else {
        low
    };
    (low.floor() as i32 - 1, high.ceil() as i32)
}

/// How far the fitted plane may lie outside the nodes it is fitted through, as a
/// fraction of their spread. Chosen, not derived: `surface_bound_holds` measures
/// the real worst case and this keeps clear of it.
const OVERSHOOT: f64 = 0.6;
/// What a bound adds above the highest node of map level `level`, in blocks:
/// nothing for levels 1 to 3 (the nodes of 1 and 2 carry their own climb, level
/// 3 has no finer level), and for level 0 a constant: its nodes are 16 km apart,
/// a whole range fits between two, so what the finer levels can climb is the
/// steepest table over the three finer levels. Only an area wider than 131 km
/// reads it, so it may be loose.
fn ceiling(level: usize, reach: f64) -> f64 {
    if level != 0 {
        return 0.0;
    }
    let mut sum = 0.0;
    for m in 1..LEVELS {
        sum += TOP[m] * SPACING[m - 1];
    }
    reach * sum
}
/// How far under its water a lake's ground can lie, in 1/256 block: 40 blocks of
/// depth and half a block more (`hydro::lake_floor_depth` at its cap).
pub const LAKE_FLOOR_MAX: i32 = 40 * 256 + 128;
/// The deepest the sea floor goes, in blocks: the field reaches about -1.2.
pub const SEA_FLOOR_MIN: f64 = -6500.0;
