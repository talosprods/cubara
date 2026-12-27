//! **What a column wears**, asked of the generator (`docs/BIOMES.md` §7.3): the air
//! over a job's area, and the one answer for a block, a coarse cell, a far quad and a
//! tree.
//!
//! The rules themselves are pure and stand in [`biome`](super::biome)
//! ([`Surfaces::pick`](super::biome::Surfaces::pick)); this is where their
//! inputs come from.

use std::sync::{Arc, OnceLock};

use cubara_voxel::Chunk;

use super::biome::{
    air_between, bend_at, bend_node, Air, AirView, BiomeId, Biomes, Place, Surface, SurfaceId,
    Surfaces, NODE,
};
use super::climate::{ClimateRow, ClimateView};
use super::flats::{self, Flats, FLAT};
use super::hydro::Hydro;
use super::map::steepness::Steepness;
use super::river_ground::{Reach, PAD};
use super::soak::{counted, ragged, Lies, Soaks, BESIDE, WHOLE};
use super::{
    ChunkCells, Column, Cover, Ground, GroundLayer, WorldGen, GROUND_DIRECTIONS, PICKED_GROUND,
    SEA_LEVEL, SOIL_DEPTH,
};

/// The widest area a job keeps the points of its air for, blocks a side
/// (chosen: the nodes' and the finer far patches' areas; beyond it the columns
/// asked lie too far apart to share a point).
const AIR_KEPT_SIDE: i32 = 1_024;

/// The widest far quad that shows what a river wets: a strip or a swamp is a few hundred
/// blocks wide, and of wider quads no chain without a gap ([`Soaks::over`]).
pub(super) const SOAKED_QUAD: i32 = 64;

/// The widest far quad that shows a swamp. What makes one are the brooks of map level 3, which
/// the lines of wider quads' own levels do not have: up to this width a patch asks for them,
/// where its air is wetter than the second number, per-mille. PROVISIONAL.
const SWAMP_QUAD: (i32, i32) = (64, 750);
/// The quads that ask the lines of map level 3.
const BROOKS: i32 = 32;

/// **Where a swamp holds shallow water** ([`WorldGen::with_pools`]): on one step of the land in
/// so many. A patch of mud is some three steps wide: it holds one sheet of water, or two far
/// apart, and never a stair of them. PROVISIONAL, as the next two are.
const POOL_EVERY: i32 = 3;
/// How flat the land must lie for it (of [`FLAT`]).
const POOL_FLAT: i32 = FLAT * 2 / 5;
/// How much of a block its bed must stand over the next step down: the bank of mud on that side.
const POOL_BANK: f64 = 0.2;
/// How far it keeps off a river or a lake, blocks: so many in the heart of its patch, and up to
/// so many more towards its edge. PROVISIONAL.
const POOL_SHORE: [f64; 2] = [3.0, 9.0];

/// What a job's area knows of the climate, taken once: an accelerator, never a
/// source. A column outside it is answered as one asked alone.
#[derive(Clone, Default)]
pub(crate) struct Skies {
    climate: Option<Arc<ClimateView>>,
    air: Option<Arc<AirView>>,
    /// How flat the land lies, for a job over single columns.
    flats: Option<Arc<Flats>>,
    /// The waters of a far patch of wide quads, whose own ground has no river in it. Every
    /// other job has them with its rivers ([`WorldGen::with_soaks`]).
    soaks: Option<Arc<FarSoaks>>,
}

/// The waters that wet the ground of a far patch of quads `q` wide, looked up when its first
/// quad asks: a patch that is only measured against, for its heights, never does.
struct FarSoaks {
    q: i32,
    area: [[i32; 2]; 2],
    made: OnceLock<Soaks>,
}

impl std::fmt::Debug for Skies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = |some: bool| if some { "held" } else { "none" };
        write!(
            f,
            "Skies(climate {}, air {})",
            held(self.climate.is_some()),
            held(self.air.is_some())
        )
    }
}

/// What water makes of the ground of a place that it wets.
pub(super) struct Wetted {
    /// The air over it, with what the water gives the ground.
    pub(super) air: Air,
    /// How soaked the ground is, of [`WHOLE`].
    soak: i32,
    /// Whether the water is a lake's.
    pub(super) lake: bool,
}

impl Wetted {
    /// By the water that gives a place the `most`, under `air`, where the land lies as `flat`
    /// as [`flats`] says.
    fn by(most: Option<(f64, Lies)>, air: Air, flat: impl FnOnce() -> i32) -> Option<Self> {
        let (soak, lies) = most?;
        let soak = counted(soak);
        Some(Self {
            air: air.soaked(soak, flat),
            soak,
            lake: lies.lake,
        })
    }

    /// How soaked the ground is, in 1,000.
    pub(super) fn in_1000(&self) -> i32 {
        self.soak * 1000 / WHOLE
    }
}

/// What a wide far quad asks **once**, at its middle, for all of its columns
/// (`docs/BIOMES.md` §10): no border of two biomes shows inside a quad.
pub(super) struct QuadSky<'a> {
    surfaces: &'a Surfaces,
    pub(super) biome: BiomeId,
    inland: i32,
    /// The air at its middle, and where that is: the bend in it is asked only on a shore.
    still: Air,
    middle: [i32; 2],
    seed: u64,
}

impl QuadSky<'_> {
    /// What the quad's column `at` wears on level ground: the bare rock of a slope is
    /// a share of the whole quad ([`WorldGen::bare_rock`]).
    pub(super) fn wears(&self, at: Place) -> SurfaceId {
        let [x, z] = self.middle;
        let air = || self.still.bent(bend_at(self.seed, x, z));
        self.surfaces
            .pick_from_afar(at, self.biome, self.inland, air)
    }
}

/// **Over which falls a wide quad's faces turn to rock**: from the first fall, in
/// blocks a block, its share of rock grows evenly to the third number, reached at the
/// second. Drawn through what level 0 bares over the dry steep quads of three worlds
/// (`what_a_slope_bares`): a top keeps most of its ground, a wall turns to stone.
const BARE_TOPS: [f32; 3] = [0.65, 1.65, 0.1];
const BARE_WALLS: [f32; 3] = [0.45, 1.75, 0.9];
pub static WALL_LINE: std::sync::Mutex<[f32; 3]> = std::sync::Mutex::new(BARE_WALLS);

impl From<&Ground> for Place {
    fn from(own: &Ground) -> Self {
        Self {
            surface: own.surface,
            water: own.water,
            cover: own.cover,
        }
    }
}

impl From<&Column> for Place {
    fn from(own: &Column) -> Self {
        Self {
            surface: own.surface,
            water: own.water_top,
            cover: own.cover,
        }
    }
}

impl WorldGen {
    /// The skies of a chunk's or a node's tile: the kept square of the climate
    /// its middle lies in, which is all of the chunk's or the node's own (the
    /// tile's rim may lie in the next). Nothing in a world without biomes.
    pub(crate) fn skies_of_tile(&self, min: [i32; 2], max: [i32; 2]) -> Skies {
        if self.surfaces.is_none() {
            return Skies::default();
        }
        let [x, z] = [0, 1].map(|a| min[a] + (max[a] - min[a]) / 2);
        let narrow = (0..2).all(|a| max[a] - min[a] <= AIR_KEPT_SIDE);
        Skies {
            climate: Some(self.maps.climate_square(x, z)),
            air: narrow.then(|| Arc::new(AirView::over(min, max))),
            flats: Some(Arc::new(Flats::over(min, max))),
            soaks: None,
        }
    }

    /// The skies of a far patch of quads `q` wide, wider than [`PICKED_GROUND`]: **one
    /// view of its own** (§10, [`ClimateView::of_quads`]), and no air kept, for each quad
    /// asks at one point.
    pub(crate) fn skies_of_patch(&self, q: i32, min: [i32; 2], max: [i32; 2]) -> Skies {
        if self.surfaces.is_none() {
            return Skies::default();
        }
        Skies {
            climate: Some(Arc::new(ClimateView::of_quads(&self.maps, min, max, q))),
            air: None,
            flats: None,
            soaks: (q <= SOAKED_QUAD).then(|| {
                Arc::new(FarSoaks {
                    q,
                    area: [min, max],
                    made: OnceLock::new(),
                })
            }),
        }
    }

    /// The waters that wet the ground of this generator's far patch, where its quads are
    /// narrow enough to show that ([`SOAKED_QUAD`]).
    fn far_soaks(&self) -> Option<&Soaks> {
        let far = self.skies.soaks.as_deref()?;
        let climate = self.skies.climate.as_deref()?;
        Some(far.made.get_or_init(|| {
            let ([min, max], q) = (far.area, far.q);
            let at = |k: i32, a: usize| min[a] + (max[a] - min[a]) / 4 * k;
            let swampy = (0..25).any(|k| climate.at(at(k % 5, 0), at(k / 5, 1)).wet > SWAMP_QUAD.1);
            let lines = if q <= SWAMP_QUAD.0 && swampy {
                q.min(BROOKS)
            } else {
                q
            };
            let (from, to) = (
                min.map(|v| f64::from(v) - PAD),
                max.map(|v| f64::from(v) + PAD),
            );
            let reach = self.with_near(|near| {
                Hydro::new(self.maps.clone()).near_area(from, to, lines, near);
                let mut reach = Reach::default();
                reach.fill(near);
                reach
            });
            // (A river just outside the patch may lie beside the patch's own climate.)
            let mut beside = self.maps.wet_by_squares();
            Soaks::over(&reach, min, max, q, |x, z| match climate.covers(x, z) {
                true => climate.at(x, z).wet,
                false => beside(x, z),
            })
        }))
    }

    /// This generator, keeping the points of its air over `[min, max]`: for many questions
    /// about a small piece of a far patch.
    pub(crate) fn keeping_air(&self, min: [i32; 2], max: [i32; 2]) -> WorldGen {
        let mut own = self.clone();
        own.skies.air = Some(Arc::new(AirView::over(min, max)));
        own
    }

    /// The climate along the row `z` of the lattice cell column `(x, z)` lies in, from the
    /// job's view where it covers it.
    fn climate_row(&self, x: i32, z: i32) -> ClimateRow {
        match &self.skies.climate {
            Some(view) if view.covers(x, z) => view.row(x, z),
            _ => self.maps.climate_square(x, z).row(x, z),
        }
    }

    /// The air over a column whose land without canyons is `plane` high (1/256 block above
    /// the sea), its bend not in it: a canyon's floor is of the land it is cut into, as a
    /// river's bed is.
    fn still_air(&self, x: i32, z: i32, plane: i32) -> Air {
        let row = self.climate_row(x, z);
        let land = plane + self.maps.canyon_lift(x, z);
        Air::over(row.fine(x), row.lapse, land)
    }

    /// The air at the point `(i, j)` of its lattice, the bend not in it.
    fn still_node(&self, i: i32, j: i32) -> Air {
        let make = || {
            let [x, z] = [i * NODE, j * NODE];
            self.still_air(x, z, self.plane_before_rivers(x, z))
        };
        match &self.skies.air {
            Some(view) => view.still(i, j, make),
            None => make(),
        }
    }

    /// The air at the point `(i, j)` of its lattice.
    fn air_node(&self, i: i32, j: i32) -> Air {
        let make = || bend_node(self.maps.seed(), i * NODE, j * NODE);
        let bend = match &self.skies.air {
            Some(view) => view.bend(i, j, make),
            None => make(),
        };
        self.still_node(i, j).bent(bend)
    }

    /// The air over a column.
    pub(crate) fn air_at(&self, x: i32, z: i32) -> Air {
        air_between(x, z, |i, j| self.air_node(i, j))
    }

    /// What `ask` makes of **the waters that wet the ground round the column `(x, z)`**:
    /// those the job's rivers know, or those of the columns' own square.
    pub(super) fn with_soaks<R>(&self, x: i32, z: i32, ask: impl FnOnce(&Soaks) -> R) -> R {
        if self.on_test_land() {
            return ask(&Soaks::default());
        }
        let of_the_tile = self.rivers.as_ref().filter(|_| self.tile.is_some());
        match of_the_tile.filter(|rivers| rivers.contains(x, z)) {
            Some(rivers) => ask(rivers.soaks()),
            None => ask(self.lone_rivers(x, z).soaks()),
        }
    }

    /// The air over a column, with what the water beside it gives its ground (§5): what its
    /// biome goes by. **To the 256th of a block**, not by whole ones: the edge of the wet
    /// ground is then a line and leaves no loose columns along every step of the land.
    pub(super) fn soaked_air(&self, at @ [x, z]: [i32; 2]) -> Air {
        self.soaked(at, self.air_at(x, z))
    }

    /// [`soaked_air`](Self::soaked_air) of a column whose own `air` is known.
    fn soaked(&self, at: [i32; 2], air: Air) -> Air {
        self.wetted(at, air).map_or(air, |wetted| wetted.air)
    }

    /// **What the trees of a square of `w` blocks go by**, asked at its middle, in two
    /// halves: the air over it here, as if there were no water, which costs a small part of
    /// the whole, and what water makes of that in [`water_over`](Self::water_over). The two
    /// together are what the ground there goes by: near by to the bit
    /// ([`soaked_air`](Self::soaked_air)), and in a far patch of wide quads by the waters its
    /// own ground is drawn from ([`sky_of_quad`](Self::sky_of_quad)).
    pub(super) fn dry_air_over(&self, [x0, z0]: [i32; 2], w: i32) -> Air {
        let [x, z] = [x0 + w / 2, z0 + w / 2];
        if w <= PICKED_GROUND {
            self.air_at(x, z)
        } else {
            let still = self.still_air(x, z, self.plane_at(x, z).0);
            still.bent(bend_at(self.maps.seed(), x, z))
        }
    }

    /// What water makes of that air where it wets the ground ([`Wetted`]); `None` where
    /// none does.
    pub(super) fn water_over(&self, [x0, z0]: [i32; 2], w: i32, air: Air) -> Option<Wetted> {
        let at = [x0 + w / 2, z0 + w / 2];
        if w > PICKED_GROUND || self.lod.is_some() {
            self.wetted_from_afar(at, air)
        } else {
            self.wetted(at, air)
        }
    }

    /// What water makes of the ground of a column whose own `air` is known; `None` where none
    /// wets it.
    fn wetted(&self, at @ [x, z]: [i32; 2], air: Air) -> Option<Wetted> {
        let most = self.with_soaks(x, z, |soaks| {
            soaks.winner(at, || self.land_height(x, z), air.patch, || None)
        });
        Wetted::by(most, air, || self.flat_at(x, z))
    }

    /// The same as a far patch of wide quads has it, whose own ground has no river in it.
    fn wetted_from_afar(&self, at @ [x, z]: [i32; 2], air: Air) -> Option<Wetted> {
        let soaks = self.far_soaks()?;
        let steep = || Some(self.steep_at(x, z));
        let most = soaks.winner(at, || self.land_height(x, z), air.patch, steep);
        Wetted::by(most, air, || self.flat_from_afar(x, z))
    }

    /// Whether some water may wet the ground at a column: far cheaper than what it makes of it.
    pub(super) fn may_be_wet(&self, x: i32, z: i32) -> bool {
        match self.lod {
            Some(_) => self.far_soaks().is_some_and(|soaks| soaks.may_wet(x, z)),
            None => self.with_soaks(x, z, |soaks| soaks.may_wet(x, z)),
        }
    }

    /// The most any column of the square `w` blocks a side from `min` on can be soaked, of
    /// [`WHOLE`]. Only a far patch knows its waters as a whole; elsewhere all of it may be.
    pub(super) fn soak_within(&self, min: [i32; 2], w: i32) -> i32 {
        match self.lod {
            // (As if its ground lay under every water: no height takes anything away.)
            Some(_) => {
                (self.far_soaks()).map_or(0, |soaks| soaks.most_within(min, w, f64::NEG_INFINITY))
            }
            None => WHOLE,
        }
    }

    /// The same of the water of a lake or a pond.
    pub(super) fn may_be_by_a_lake(&self, x: i32, z: i32) -> bool {
        match self.lod {
            Some(_) => (self.far_soaks()).is_some_and(|soaks| soaks.may_be_a_lake(x, z)),
            None => self.with_soaks(x, z, |soaks| soaks.may_be_a_lake(x, z)),
        }
    }

    /// How flat the land lies round a column, of [`FLAT`].
    fn flat_at(&self, x: i32, z: i32) -> i32 {
        let height = |x, z| self.plane_before_rivers(x, z);
        match self.skies.flats.as_deref().filter(|f| f.covers(x, z)) {
            Some(flats) => flats.at(x, z, height),
            None => Flats::over([x, z], [x, z]).at(x, z, height),
        }
    }

    /// Whether the land round a column lies flat enough for the pools of a swamp.
    #[cfg(any(test, feature = "test-land"))]
    pub(super) fn lies_flat(&self, x: i32, z: i32) -> bool {
        self.flat_at(x, z) >= POOL_FLAT
    }

    /// The same for the middle of a wide far quad, from the ground its patch is drawn from.
    fn flat_from_afar(&self, x: i32, z: i32) -> i32 {
        let height = |x, z| match &self.lod {
            Some(far) => far.view.ground_in_reach(x, z),
            None => self.plane_before_rivers(x, z),
        };
        let beside = |[a, b]: [i32; 2]| height(x + a * flats::APART, z + b * flats::APART);
        flats::flat_of(height(x, z), GROUND_DIRECTIONS.map(beside))
    }

    /// **The shallow pools of a swamp** (§5): in its mud a column's top block is water instead,
    /// on one step of the land in three ([`POOL_EVERY`]), where the land lies flat and the
    /// ground holds it: no column beside it stands lower. So a pool is one level sheet with a
    /// bank of mud round it, and no water of a pool runs. A stream does, and falls a block on
    /// its way past one: between them lie a few blocks of mud ([`POOL_SHORE`]), and not a dam.
    /// (Wide far quads show the swamp alone.)
    pub(super) fn with_pools(&self, surfaces: &Surfaces, own: Ground, [x, z]: [i32; 2]) -> Ground {
        let holds_none = own.water.is_some() || own.bank.is_some() || own.dry_bed || own.sunk;
        let out_of_place = holds_none
            || own.surface.rem_euclid(POOL_EVERY) != 0
            || own.cover != Cover::Land
            || own.surface <= SEA_LEVEL;
        let still = |i: i32, j: i32| self.still_node(i, j);
        // (What costs the least comes first: nearly every column is out here.)
        if out_of_place
            || self.lod.is_some()
            || self.skies.air.is_some()
                && (self.biome_of_cell([x, z])).is_some_and(|land| !surfaces.has_pools(land))
            || surfaces.too_dry_for_pools(air_between(x, z, still).wet)
            || !self.with_soaks(x, z, |soaks| soaks.may_wet(x, z))
        {
            return own;
        }
        let air = self.air_at(x, z);
        let on_the_edge = || self.land_height(x, z).rem_euclid(1.0) < POOL_BANK;
        let shore = POOL_SHORE[0] + POOL_SHORE[1] * (1.0 - ragged(air.patch));
        let shore = shore.min(BESIDE);
        let by_other_water = || self.with_soaks(x, z, |soaks| soaks.is_within([x, z], shore));
        if !surfaces.is_deep_in_a_patch(air.patch)
            || self.flat_at(x, z) < POOL_FLAT
            || on_the_edge()
            || !surfaces.is_pool(&self.soaked([x, z], air))
            || by_other_water()
            || (GROUND_DIRECTIONS.iter())
                .any(|[dx, dz]| self.ground_without_pools(x + dx, z + dz).surface < own.surface)
        {
            return own;
        }
        Ground {
            surface: own.surface - 1,
            water: Some(own.surface),
            fill16: 16,
            pool: true,
            ..own
        }
    }

    /// **Bounds of the air over every column** of the ground `w` blocks a side from the column
    /// `min` on, both a multiple of the power of two `w`, whatever the bend in it is. `None`
    /// where the land's own bounds are not known yet ([`Maps::surface_bound_known`]).
    ///
    /// The air of a column is mixed out of points no further than `w` from `min`. Between two
    /// points of its own the climate is a line both ways, so over a cell of those it is least
    /// and most at a corner; and it gets colder with the land's height alone.
    ///
    /// [`Maps::surface_bound_known`]: super::map::maps::Maps::surface_bound_known
    pub(super) fn air_within(&self, min: [i32; 2], w: i32) -> Option<[Air; 2]> {
        let (low, high) = self.maps.surface_bound_known(min, min.map(|v| v + w))?;
        let step = w.min(super::climate::LATTICE);
        let corners = |k: usize| (0..=w / step).map(move |n| min[k] + n * step);
        let columns = corners(1).flat_map(|z| corners(0).map(move |x| [x, z]));
        let airs = columns.flat_map(|[x, z]| {
            let row = self.climate_row(x, z);
            [low, high].map(|land| Air::over(row.fine(x), row.lapse, land))
        });
        let bounds = airs.fold(None, |all: Option<[Air; 2]>, air| {
            Some(Air::bounds(all.unwrap_or([air; 2]), air))
        });
        bounds.map(Air::whatever_the_bend)
    }

    /// The biome of a column, out of what the job remembers where it remembers.
    fn biome_here(&self, biomes: &Biomes, [x, z]: [i32; 2]) -> BiomeId {
        let ask = || self.biome_worked_out(biomes, [x, z]);
        match &self.columns {
            Some(kept) => kept.land(x, z, ask),
            None => ask(),
        }
    }

    /// [`biome_here`](Self::biome_here) worked out. The bend and the soak cost more than all
    /// the rest together, and are asked only where they can matter.
    fn biome_worked_out(&self, biomes: &Biomes, at @ [x, z]: [i32; 2]) -> BiomeId {
        if self.skies.air.is_some() {
            let whole = self.biome_of_cell(at);
            return whole.unwrap_or_else(|| biomes.pick(&self.soaked_air(at)));
        }
        let still = air_between(x, z, |i, j| self.still_node(i, j));
        let mut any = Air::whatever_the_bend([still; 2]);
        if self.with_soaks(x, z, |soaks| soaks.may_wet(x, z)) {
            any[1] = any[1].soaked(WHOLE, || self.flat_at(x, z));
        }
        (biomes.certain(&any)).unwrap_or_else(|| biomes.pick(&self.soaked_air(at)))
    }

    /// The one biome of every column of the cell of the air's lattice that holds a column, or
    /// `None` where a border may run through it. The job keeps it: most of the world is
    /// settled so, for 64 columns at once.
    fn biome_of_cell(&self, [x, z]: [i32; 2]) -> Option<BiomeId> {
        const LOWEST: i32 = i32::MIN / 2;
        let [i, j] = [x, z].map(|v| v.div_euclid(NODE));
        let make = || self.biome_round([x, z], [i * NODE, j * NODE], NODE, LOWEST);
        // (Of a cell that sticks out of the job's area its answer holds for the columns in it.)
        let inside = (self.rivers.as_ref()).is_some_and(|rivers| rivers.contains(x, z));
        match &self.skies.air {
            Some(view) if inside => view.land(i, j, make),
            _ => make(),
        }
    }

    /// How steep the land is at a column, blocks climbed per block walked: what a river's
    /// bank climbs by there.
    fn steep_at(&self, x: i32, z: i32) -> f64 {
        let (steep, [x, z]) = (self.maps.steepness(), [x, z].map(f64::from));
        steep.steep(&steep.near([x, z], [x, z]), 3, x, z, 1.0)
    }

    /// How the water that wets the column `(x, z)` most lies to it, if one does.
    pub fn wetted_by(&self, x: i32, z: i32) -> Option<Lies> {
        let (ground, patch) = (|| self.land_height(x, z), self.air_at(x, z).patch);
        let most = self.with_soaks(x, z, |soaks| soaks.winner([x, z], ground, patch, || None));
        most.map(|(_, lies)| lies)
    }

    /// The table of grounds, in a world with biomes.
    pub fn surfaces(&self) -> Option<&Arc<Surfaces>> {
        self.surfaces.as_ref()
    }

    /// The biome of a column, or `None` in a world without them.
    pub fn biome_at(&self, x: i32, z: i32) -> Option<BiomeId> {
        let surfaces = self.surfaces.as_ref()?;
        Some(self.biome_here(surfaces.biomes(), [x, z]))
    }

    /// **What the column `(x, z)` wears** (§7.3): the one answer for a block, a
    /// coarse cell, a far quad and a tree. In a world without biomes what the
    /// canyons make of it ([`SurfaceId::of_cover`]).
    pub fn surface_at(&self, x: i32, z: i32) -> SurfaceId {
        self.wears_over(x, z, self.ground_at(x, z))
    }

    /// [`surface_at`](Self::surface_at) of a column whose ground is known.
    pub(super) fn wears_over(&self, x: i32, z: i32, own: Ground) -> SurfaceId {
        self.wears([x, z], Place::from(&own), || self.surfaces_beside(x, z))
    }

    /// [`surface_at`](Self::surface_at) of the column `at`, its neighbours' surfaces
    /// asked where a rule comes to them.
    pub(super) fn wears(
        &self,
        [x, z]: [i32; 2],
        at: Place,
        beside: impl FnOnce() -> [i32; 4],
    ) -> SurfaceId {
        let Some(surfaces) = &self.surfaces else {
            return SurfaceId::of_cover(at.cover);
        };
        let biome = || self.biome_here(surfaces.biomes(), [x, z]);
        let inland = || self.climate_row(x, z).at(x).inland;
        let wears = surfaces.pick(at, biome, beside, inland, || self.air_at(x, z));
        surfaces.strewn(wears, [x, z])
    }

    /// The surface of a column, out of what the job remembers
    /// ([`remembering`](Self::remembering)) where it remembers.
    fn surface_known(&self, x: i32, z: i32) -> i32 {
        match self.columns {
            Some(_) => self.column(x, z).surface,
            None => self.ground_at(x, z).surface,
        }
    }

    /// The surfaces of the four columns beside a column.
    pub(super) fn surfaces_beside(&self, x: i32, z: i32) -> [i32; 4] {
        GROUND_DIRECTIONS.map(|[dx, dz]| self.surface_known(x + dx, z + dz))
    }

    /// **The sky of the wide far quad** over the `w` x `w` columns from `(x0, z0)`; `None`
    /// for a quad of up to [`PICKED_GROUND`] blocks, whose columns are asked one by one,
    /// and in a world without biomes.
    pub(super) fn sky_of_quad(&self, [x0, z0]: [i32; 2], w: i32) -> Option<QuadSky<'_>> {
        let surfaces = self.surfaces.as_deref().filter(|_| w > PICKED_GROUND)?;
        let middle @ [x, z] = [x0 + w / 2, z0 + w / 2];
        let seed = self.maps.seed();
        let still = self.still_air(x, z, self.plane_at(x, z).0);
        let dry = !self.far_soaks().is_some_and(|s| s.may_wet(x, z));
        let certain = surfaces
            .biomes()
            .certain(&Air::whatever_the_bend([still; 2]))
            .filter(|_| dry);
        Some(QuadSky {
            biome: certain.unwrap_or_else(|| {
                let air = still.bent(bend_at(seed, x, z));
                let wetted = self.wetted_from_afar(middle, air);
                (surfaces.biomes()).pick(&wetted.map_or(air, |wetted| wetted.air))
            }),
            inland: self.climate_row(x, z).at(x).inland,
            surfaces,
            still,
            middle,
            seed,
        })
    }

    /// **How much of a wide quad's top and of its walls is bare rock** for its slope, 0
    /// to 1: by its fall, half that between the tops of the quads on both sides of it
    /// (`beside`, in the order of [`GROUND_DIRECTIONS`]), the steeper of the two ways. No
    /// column of a quad `q` wide is asked for its neighbours. Nothing in a world without
    /// biomes, and nothing for a quad of up to [`PICKED_GROUND`] blocks.
    pub fn bare_rock(&self, q: i32, [east, west, south, north]: [i32; 4]) -> [f32; 2] {
        if self.surfaces.is_none() || q <= PICKED_GROUND {
            return [0.0; 2];
        }
        let fall = (east - west).abs().max((south - north).abs()) as f32 / (2 * q) as f32;
        let share =
            |[from, to, most]: [f32; 3]| most * ((fall - from) / (to - from)).clamp(0.0, 1.0);
        [share(BARE_TOPS), share(*WALL_LINE.lock().unwrap())]
    }

    /// **A chunk asks once** (§6.3): the one biome of every column of the square of
    /// `w` blocks whose lowest column is `(x0, z0)`, or `None` where a border may run
    /// through it. The air over a column is mixed out of the four points round it: what
    /// the square's points hold for, every column of it does. They are asked without their
    /// bend first, which settles most of the world. No column of it has its surface under
    /// `lowest`: high over its water ground stays dry.
    pub(crate) fn biome_of_square(&self, square: [i32; 2], w: i32, lowest: i32) -> Option<BiomeId> {
        self.biome_round(square, square, w, lowest)
    }

    /// [`biome_of_square`](Self::biome_of_square) for the columns of it that `at`, one of
    /// them, shares its waters with: those of the job, where `at` is one of the job's.
    fn biome_round(
        &self,
        at: [i32; 2],
        [x0, z0]: [i32; 2],
        w: i32,
        lowest: i32,
    ) -> Option<BiomeId> {
        let biomes = self.surfaces.as_ref()?.biomes();
        let [i0, j0] = [x0, z0].map(|v| v.div_euclid(NODE));
        let [i1, j1] = [x0, z0].map(|v| (v + w - 1).div_euclid(NODE) + 1);
        let within = |node: &dyn Fn(i32, i32) -> Air| {
            let points = (j0..=j1).flat_map(|j| (i0..=i1).map(move |i| (i, j)));
            let all = [node(i0, j0); 2];
            points.fold(all, |all, (i, j)| Air::bounds(all, node(i, j)))
        };
        // The ground is at least as wet as its air, and at most as wet as water makes it.
        let lowest = f64::from(lowest - SEA_LEVEL);
        let most = self.with_soaks(at[0], at[1], |soaks| soaks.most_within([x0, z0], w, lowest));
        let height = |x, z| self.plane_before_rivers(x, z);
        let flat = || match self.skies.flats.as_deref() {
            Some(flats) if flats.covers(x0, z0) && flats.covers(x0 + w - 1, z0 + w - 1) => {
                flats.most_within([x0, z0], w, height)
            }
            _ => FLAT,
        };
        let wetted = |[lo, hi]: [Air; 2]| [lo, hi.soaked(most, flat)];
        let still = within(&|i, j| self.still_node(i, j));
        biomes
            .certain(&wetted(Air::whatever_the_bend(still)))
            .or_else(|| biomes.certain(&wetted(within(&|i, j| self.air_node(i, j)))))
    }

    /// The table's row of `wears`, but for the grounds every world has: what those
    /// are is known without a table, and a world without biomes has none.
    pub(super) fn own_ground(&self, wears: SurfaceId) -> Option<Surface> {
        let surfaces = self.surfaces.as_ref()?;
        (wears >= SurfaceId::COMMON).then(|| surfaces.get(wears))
    }

    /// The block a layer of loose ground is made of on the ground `wears`; the
    /// rock under it is the terrain's.
    pub(super) fn loose(
        &self,
        wears: SurfaceId,
        layer: GroundLayer,
        blocks: &super::TerrainBlocks,
    ) -> cubara_voxel::BlockId {
        let (top, sub) = match (self.own_ground(wears), wears.loose()) {
            (Some(own), _) => (own.top, own.sub),
            (None, Some(k)) => (blocks.loose[k], blocks.loose[k]),
            (None, None) => (blocks.grass, blocks.soil),
        };
        match layer {
            GroundLayer::Surface => top,
            _ => sub,
        }
    }

    /// The most blocks of loose ground any column has over its rock: deeper
    /// than this every ground is rock, and none need be asked.
    pub(super) fn deepest_loose(&self) -> i32 {
        let own = self.surfaces.as_ref().map_or(0, |s| s.deepest());
        own.max(SOIL_DEPTH)
    }
}

impl ChunkCells {
    /// **What each of the chunk's columns wears**, row by row:
    /// [`surface_at`](WorldGen::surface_at) of every column whose loose ground lies in
    /// the chunk, [`SurfaceId::PLAIN`] for the others, which show none of it.
    ///
    /// The biome is asked once for the chunk where no border of two lies in it, and
    /// a column outside it only where a dry column stands beside it.
    pub(super) fn wears(&self) -> [SurfaceId; Chunk::SIZE * Chunk::SIZE] {
        const SIZE: usize = Chunk::SIZE;
        let own = |i: usize| self.columns[i / SIZE + 1][i % SIZE + 1];
        let Some(surfaces) = &self.gen.surfaces else {
            return std::array::from_fn(|i| SurfaceId::of_cover(own(i).cover));
        };
        let [x0, y0, z0] = self.origin;
        let size = SIZE as i32;
        let shown = y0..y0 + size + self.gen.deepest_loose();
        let mut out = [SurfaceId::PLAIN; SIZE * SIZE];
        let surfaces_shown = (0..SIZE * SIZE).map(|i| own(i).surface);
        let Some(lowest) = surfaces_shown.filter(|y| shown.contains(y)).min() else {
            return out;
        };
        let once = self.gen.biome_of_square([x0, z0], size, lowest);
        for (row, z) in out.as_chunks_mut::<SIZE>().0.iter_mut().zip(z0..) {
            for (wears, x) in row.iter_mut().zip(x0..) {
                let column = self.column(x, z);
                if !shown.contains(&column.surface) {
                    continue;
                }
                let air = || self.gen.air_at(x, z);
                let here = || self.gen.biome_here(surfaces.biomes(), [x, z]);
                let biome = || once.unwrap_or_else(here);
                let beside = || GROUND_DIRECTIONS.map(|[dx, dz]| self.surface(x + dx, z + dz));
                let inland = || self.gen.climate_row(x, z).at(x).inland;
                let picked = surfaces.pick(Place::from(&column), biome, beside, inland, air);
                *wears = surfaces.strewn(picked, [x, z]);
            }
        }
        out
    }

    /// The ground of a column of the chunk or of the apron it asked for.
    fn column(&self, x: i32, z: i32) -> Ground {
        let [ax, az] = [x - self.origin[0] + 1, z - self.origin[2] + 1];
        self.columns[az as usize][ax as usize]
    }

    /// The surface of a column of the chunk or beside it.
    fn surface(&self, x: i32, z: i32) -> i32 {
        let inside = |v: i32, from: i32| (from..from + Chunk::SIZE as i32).contains(&v);
        if self.has_apron || inside(x, self.origin[0]) && inside(z, self.origin[2]) {
            self.column(x, z).surface
        } else {
            self.gen.surface_known(x, z)
        }
    }
}
