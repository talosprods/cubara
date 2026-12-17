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

use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use super::cache::{Cache, Lookup, MakerGuard, RegionKey, KEEP};
use super::fits::{self, Fits};
use super::ground::{fit_plane, Ground, GroundNode, Made, BOUND_LEVELS, R_UNIT};
use super::land::{LandField, LandSampler, NearSeas};
use super::level::compute_window;
use super::region::{assemble_patch, cut_region, Region};
use super::river_line::LineEnv;
use super::rock::Stack;
use super::steepness::{RangeSteepness, Steepness, REACH, ROCK_FROM, TOP};
use super::water::{ground0_area, ClimateSource, WaterEnv};
use super::{Window, LEVELS, MARGIN, REGION_NODES, SPACING};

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
    /// The canyon of each 12 km cell, made once when first asked.
    canyons: std::sync::Mutex<
        std::collections::HashMap<(i64, i64), Arc<OnceLock<Option<Arc<super::canyon::Canyon>>>>>,
    >,
    /// Whether lakes are made (§12.18); off by default.
    lakes: bool,
}

impl Maps {
    pub fn new(seed: u64) -> Arc<Self> {
        // TEMP (canyon pictures): the flight build's rock layers by environment.
        if std::env::var_os("CUBARA_ROCK").is_some() {
            return Self::with_rock(seed);
        }
        Self::with_keep(seed, KEEP)
    }

    /// With the cache keeping `keep` regions of each map level before it evicts
    /// (a test uses small numbers so that eviction happens).
    pub fn with_keep(seed: u64, keep: [usize; LEVELS]) -> Arc<Self> {
        Self::build(seed, Steep::new(seed).with_rock(), keep, REACH)
    }

    /// With the share of a cell's spacing the finer levels may climb above a
    /// parent's line set to `reach` instead of [`REACH`]: `surface_bound_holds`
    /// measures how much is needed.
    pub fn with_reach(seed: u64, reach: f64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed), KEEP, reach)
    }

    /// The maps of a land with rock layers (§12.15), with the share of a cell's
    /// spacing the finer levels may climb set to `reach`.
    pub fn with_rock_reach(seed: u64, reach: f64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed).with_rock(), KEEP, reach)
    }

    /// The maps of a land whose rock has every layer of hardness 1: the proof that
    /// the rock's machinery adds nothing of its own.
    pub fn with_uniform_rock(seed: u64) -> Arc<Self> {
        Self::build(seed, Steep::new(seed).with_uniform_rock(), KEEP, REACH)
    }

    /// The maps of a land with lakes (#353 part 2): the same seed, with the climb
    /// cheaper across them. Without them (every other constructor) not one bit
    /// differs.
    pub fn with_lakes(seed: u64) -> Arc<Self> {
        let mut maps = Self::build(seed, Steep::new(seed), KEEP, REACH);
        Arc::get_mut(&mut maps)
            .expect("new maps are not shared")
            .lakes = true;
        maps
    }

    /// The maps of a land with rock layers.
    pub fn with_rock(seed: u64) -> Arc<Self> {
        Self::with_rock_reach(seed, REACH)
    }

    /// The one place the maps of a seed are put together.
    fn build(seed: u64, steep: Steep, keep: [usize; LEVELS], reach: f64) -> Arc<Self> {
        Arc::new(Self {
            seed,
            steep,
            land: LandField::new(seed),
            cache: Cache::new(keep),
            made_by_others: AtomicU64::new(0),
            single_reads: AtomicU64::new(0),
            views_opened: AtomicU64::new(0),
            fits: Fits::new(fits::KEEP),
            current: RwLock::new(None),
            reach,
            canyons: Default::default(),
            lakes: false,
        })
    }

    /// The canyons whose reach touches `[min, max]`: almost always none.
    pub(crate) fn canyons_near(
        &self,
        min: [i32; 2],
        max: [i32; 2],
    ) -> Vec<Arc<super::canyon::Canyon>> {
        let (c0, c1) = (super::canyon::cells_of(min), super::canyon::cells_of(max));
        let mut out = Vec::new();
        for j in c0.1 - super::canyon::REACH_CELLS..=c1.1 + super::canyon::REACH_CELLS {
            for i in c0.0 - super::canyon::REACH_CELLS..=c1.0 + super::canyon::REACH_CELLS {
                let slot = Arc::clone(self.canyons.lock().unwrap().entry((i, j)).or_default());
                let made = slot.get_or_init(|| super::canyon::make(self, i, j).map(Arc::new));
                if let Some(c) = made.as_ref().filter(|c| c.touches(min, max)) {
                    out.push(Arc::clone(c));
                }
            }
        }
        out
    }

    /// The canyons whose reach touches `[min, max]` **if every cell they could
    /// come from is already made**, else `None`. Never makes a cell and never
    /// waits (making one reads map level 2 along 24 lines: seconds), so the
    /// thread that draws may ask it. The workers make cells, once each:
    /// [`canyons_near`](Self::canyons_near) holds a `OnceLock` per cell.
    pub(crate) fn canyons_known(
        &self,
        min: [i32; 2],
        max: [i32; 2],
    ) -> Option<Vec<Arc<super::canyon::Canyon>>> {
        let (c0, c1) = (super::canyon::cells_of(min), super::canyon::cells_of(max));
        let mut out = Vec::new();
        for j in c0.1 - super::canyon::REACH_CELLS..=c1.1 + super::canyon::REACH_CELLS {
            for i in c0.0 - super::canyon::REACH_CELLS..=c1.0 + super::canyon::REACH_CELLS {
                let slot = self.canyons.lock().unwrap().get(&(i, j)).cloned()?;
                let made = slot.get()?;
                if let Some(c) = made.as_ref().filter(|c| c.touches(min, max)) {
                    out.push(Arc::clone(c));
                }
            }
        }
        Some(out)
    }

    /// The canyons touching `[min, max]`, as a summary: start, end, kind,
    /// length, depth in the middle, floor half width, rim to rim.
    pub fn canyon_table(&self, min: [i32; 2], max: [i32; 2]) -> Vec<super::canyon::Summary> {
        self.canyons_near(min, max)
            .iter()
            .map(|c| c.summary(self.seed))
            .collect()
    }

    /// Whether the column at ground height `g` (blocks over the sea) is bare
    /// canyon rock: for the pictures.
    pub fn canyon_bare(&self, x: f64, z: f64, g: f64) -> bool {
        self.canyons_near([x as i32, z as i32], [x as i32, z as i32])
            .iter()
            .any(|c| {
                c.apply(self.seed, x, z, g)
                    .is_some_and(|(_, b)| b == super::canyon::Cover::Bare)
            })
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
        let sampler = LandSampler::new(&self.land, &near);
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
            // Without canyons: the regions are the map before them (a region
            // asking the canyons would ask the regions it is made of).
            self.view(0, lo, hi).without_canyons()
        });
        let ground0 = view0
            .as_ref()
            .map(|v| move |x: i32, z: i32| v.ground_lod(x, z));
        let wenv = WaterEnv {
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
        };
        let g = compute_window(&env, &window, parent.as_ref());
        let region = cut_region(level, key.rx, key.rz, margin, &g);
        // What the finer levels can climb above each node, where a bound needs it
        // (map levels 1 and 2): worked out once, when the region is made.
        let up = if level == 1 || level == 2 {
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
        let ground = Ground::from_region(&region, up, self.rock_of(level));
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

    /// The rock layers the ground of map level `level` is fitted in: those of
    /// the land, from [`ROCK_FROM`] on.
    fn rock_of(&self, level: usize) -> Option<&Stack> {
        self.steep.rock().filter(|_| level >= ROCK_FROM)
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
            folds: OnceLock::new(),
            kept: None,
            canyons: OnceLock::new(),
            #[cfg(test)]
            exact_land: false,
            #[cfg(test)]
            exact_fold: false,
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

    /// The ground at one column on map level 3, in 1/256 block above sea level.
    /// For many columns take a [`view`](Self::view) once.
    pub fn ground(&self, x: i32, z: i32) -> i32 {
        self.single_reads.fetch_add(1, Ordering::Relaxed);
        self.view(3, [x, z], [x, z]).ground(x, z)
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
        self.prepare_ground(min, max, q);
        // And what the bound of the area reads (`surface_bound`: the sky test
        // of a node, the box of a patch), which may be another map level.
        if self.surface_bound_known(min, max).is_none() {
            let _ = self.node_range_in(min, max, &|k| Some(self.made_for(k, true)));
        }
    }

    fn prepare_ground(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        // **The job's own regions first**, parents before children, nearest
        // the job's eye by construction (the pools ask nearest first): going
        // through the eye's list from its start made a job at the eye wait
        // for every coarse region of the whole view before its own.
        for k in regions_for_area(lod_level(q), min, max) {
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
        let level = lod_level(q);
        regions_for_area(level, min, max)
            .into_iter()
            .all(|k| self.cache.state(k) == Some(true))
    }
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
    land: OnceLock<Corners>,
    /// The corners of the fold's lattice over the area, the same way
    /// ([`View::fold_at`]).
    folds: OnceLock<Corners>,
    /// The fits made so far, if the view keeps them ([`View::remembering`]).
    kept: Option<KeptFits>,
    /// The canyons that touch the view's area, asked once.
    canyons: OnceLock<Vec<Arc<super::canyon::Canyon>>>,
    /// A test reads the land field exactly, to measure the lattice against.
    #[cfg(test)]
    exact_land: bool,
    /// A test reads the fold exactly, the same way.
    #[cfg(test)]
    exact_fold: bool,
}

impl View<'_> {
    /// This view with no canyon: the ground the regions are made from.
    pub(super) fn without_canyons(mut self) -> Self {
        self.canyons = OnceLock::from(Vec::new());
        self
    }

    /// This view with the land field read exactly at every column: what the
    /// lattice is compared with.
    #[cfg(test)]
    pub(crate) fn with_exact_land(mut self) -> Self {
        self.exact_land = true;
        self
    }

    /// This view with the rock's fold made exactly at every column, the same way.
    #[cfg(test)]
    pub(crate) fn with_exact_fold(mut self) -> Self {
        self.exact_fold = true;
        self
    }

    /// This view of map level 3 with the fits it makes kept: for a job that asks
    /// for columns apart from one another, over and over. A far patch's does: the
    /// top of a quad, what it wears, its walls, its envelope and its gap to the
    /// finer quads are all read off the same few lattice points. (A job that
    /// reads every column makes a [`tile`](Self::tile) instead.)
    ///
    /// **An accelerator only** (`docs/PHASE3_ARCHITECTURE.md` §3): a fit is a
    /// pure function of the seed and its place.
    pub fn remembering(mut self) -> Self {
        let (min, max) = self.area;
        self.kept = (self.level == 3).then(|| KeptFits::over(min, max));
        self
    }

    /// How many fits the view keeps, `None` if it keeps none: what a test counts
    /// a far patch's ground by.
    pub fn fits_kept(&self) -> Option<usize> {
        self.kept.as_ref().map(KeptFits::made)
    }

    pub fn level(&self) -> usize {
        self.level
    }

    /// The node `(i, j)` of the view's map level, read with `read` from the
    /// ground that holds it.
    fn node(
        &self,
        i: i64,
        j: i64,
        read: &impl Fn(&Ground, usize, usize) -> GroundNode,
    ) -> GroundNode {
        let r = REGION_NODES as i64;
        let (rx, rz) = (i.div_euclid(r) - self.rx0, j.div_euclid(r) - self.rz0);
        assert!(
            (0..self.nx as i64).contains(&rx) && (0..self.nz as i64).contains(&rz),
            "a column outside the area the view was taken for"
        );
        let ground = &self.cells[rz as usize * self.nx + rx as usize].ground;
        read(ground, i.rem_euclid(r) as usize, j.rem_euclid(r) as usize)
    }

    /// The ground at a column of this view's map level, in blocks, with no rise,
    /// and the land field there if it was asked for.
    ///
    /// Map level 3 asks the field only at a coast (a node at sea in the window).
    /// The coarse levels always: a bay or a lagoon narrower than about 1.6
    /// spacings has no node at sea in the window and would be drawn as land,
    /// turning to water at the switch to map level 3. Where the field says sea
    /// the sea floor is the answer, whatever the nodes say.
    ///
    /// `relief` holds the land at this column once it is read: the fold here
    /// and the rise of [`ground_lod`](Self::ground_lod) share one reading.
    fn ground_parts(&self, x: f64, z: f64, relief: &Relief) -> (f64, Option<f64>) {
        self.ground_parts_with(x, z, &|x, z| self.fold_at(x, z, relief))
    }

    /// [`ground_parts`](Self::ground_parts) with the fold given by `fold`: the
    /// ground without canyons ([`plain_parts_with`](Self::plain_parts_with)),
    /// lowered by the canyons that lie over the view's area (#535 canyons: the
    /// land itself, so every level, the far quads and the trees follow).
    fn ground_parts_with(
        &self,
        x: f64,
        z: f64,
        fold: &dyn Fn(f64, f64) -> f64,
    ) -> (f64, Option<f64>) {
        let ((g, k), _tilt) = self.plain_parts_with(x, z, fold);
        let canyons = self.canyons.get_or_init(|| {
            let (min, max) = self.area;
            self.maps.canyons_near(min, max)
        });
        if canyons.is_empty() || k.is_some_and(|k| k < 0.0) {
            return (g, k);
        }
        let mut g = g;
        for c in canyons.iter() {
            if let Some((cut, _)) = c.apply(self.maps.seed, x, z, g) {
                g = cut;
            }
        }
        (g, k)
    }

    /// The ground **without canyons**: what a canyon reads the land from
    /// (and what the map was before them), and the tilt the rock gave it.
    pub(super) fn plain_parts(&self, x: f64, z: f64) -> (f64, Option<f64>) {
        self.plain_parts_with(x, z, &|x, z| self.fold_at(x, z, &Relief::new())).0
    }

    fn plain_parts_with(
        &self,
        x: f64,
        z: f64,
        fold: &dyn Fn(f64, f64) -> f64,
    ) -> ((f64, Option<f64>), i64) {
        let mut tilt_out = 0i64;
        let (t, coast) = match self.maps.rock_of(self.level) {
            None => self.fit_nodes(x, z, &|ground, i, j| ground.node(i, j)),
            Some(stack) => {
                // The plane is fitted through the nodes' R (the height within the
                // stack) and turned back with the tilt of the column itself:
                // ledges stay sharp at the layer's own edge (§12.15).
                let (r, coast) =
                    self.fit_nodes(x, z, &|ground, i, j| ground.node_in_rock(i, j, stack));
                let tilt = self
                    .maps
                    .steep
                    .tilt_with_fold(&self.steep_near, self.level, x, z, fold(x, z))
                    as i64;
                tilt_out = tilt;
                let up = tilt + stack.rinv((r * R_UNIT).floor() as i64);
                (up as f64 / 256.0, coast)
            }
        };
        if !coast && self.level == 3 {
            return ((t, None), tilt_out);
        }
        let k = self.land_at(x, z);
        let parts = if k < 0.0 {
            (k * SEA_FLOOR_PER_FIELD, Some(k))
        } else if coast {
            (t.max(0.3), Some(k))
        } else {
            (t, Some(k))
        };
        (parts, tilt_out)
    }

    /// The plane fitted through the 5 x 5 nodes round a column, each read with
    /// `read`: they lie in one region almost everywhere, so find it once and read
    /// them by index (the same nodes in the same order, so the same bits) instead
    /// of working the region out again for every one of the 25.
    fn fit_nodes(
        &self,
        x: f64,
        z: f64,
        read: &impl Fn(&Ground, usize, usize) -> GroundNode,
    ) -> (f64, bool) {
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
            fit_plane(sp, x, z, &mut |i, j| {
                read(ground, (li + i - i0) as usize, (lj + j - j0) as usize)
            })
        } else {
            fit_plane(sp, x, z, &mut |i, j| self.node(i, j, read))
        }
    }

    /// The fold of the rock's tilt at a column of this view's fit. On map level 3
    /// the fit is made at lattice points only, and there the fold is the bilinear
    /// mix of its exact values at the corners of a `FOLD_LATTICE` cell (the folds
    /// vary over kilometres: the error is a few hundredths of a block), each made
    /// once for the view ([`Corners`]): a corner serves sixteen fits of a tile.
    /// Elsewhere it is exact.
    fn fold_at(&self, x: f64, z: f64, relief: &Relief) -> f64 {
        let fold = |x: f64, z: f64| self.maps.steep.fold(&self.steep_near, self.level, x, z);
        #[cfg(test)]
        if self.exact_fold {
            return fold(x, z);
        }
        if self.level != 3 {
            let r = relief.get_or_init(|| self.maps.steep.relief_at(&self.steep_near, x, z));
            return self.maps.steep.fold_from(r, self.level, x, z);
        }
        let corners = self
            .folds
            .get_or_init(|| Corners::over(FOLD_LATTICE, self.area));
        corners.mix_at(x, z, fold)
    }

    /// **The land field at a column** (§12.4): exact on map level 3, where a
    /// coast needs it; on map levels 1 and 2 the bilinear mix of its exact
    /// values at the corners of the world-aligned cells of [`LAND_CELL`]
    /// blocks (one node spacing of level 1, level 2's own). The field's detail
    /// narrower than that is what those levels leave out anyway, and the
    /// corners are made once for a patch ([`Corners`]): one definition for
    /// a single sample and for a patch, to the bit.
    pub(crate) fn land_at(&self, x: f64, z: f64) -> f64 {
        let Some(cell) = LAND_CELL[self.level] else {
            return self.maps.land.sample_near(&self.near, x, z).0;
        };
        #[cfg(test)]
        if self.exact_land {
            return self.maps.land.sample_near(&self.near, x, z).0;
        }
        let k = self.land_mix(cell, x, z);
        // Near a coast the field is slow (a few 1e-5 a block) and a mix that is
        // out by 1e-4 puts the shore tens of blocks off: there it is read exactly.
        if k.abs() < LAND_ZONE[self.level] {
            return self.maps.land.sample_near(&self.near, x, z).0;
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
        let corners = self.land.get_or_init(|| Corners::over(cell, self.area));
        corners.mix_at(x, z, |x, z| self.maps.land.sample_near(&self.near, x, z).0)
    }

    fn ground_blocks(&self, x: f64, z: f64) -> f64 {
        self.ground_parts(x, z, &Relief::new()).0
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
        let (i, j) = (x.div_euclid(LATTICE), z.div_euclid(LATTICE));
        let (u, v) = (x.rem_euclid(LATTICE), z.rem_euclid(LATTICE));
        let at = |di: i32, dj: i32| {
            // A corner the mix gives no weight is not worth a fit: a column on a
            // line of the lattice is made of two, one on a point of it of one.
            if (di != 0 && u == 0) || (dj != 0 && v == 0) {
                return 0;
            }
            let (i, j) = (i + di, j + dj);
            let fit = || self.ground_fit(i * LATTICE, j * LATTICE);
            match &self.kept {
                Some(kept) => kept.get(i, j, fit),
                None => fit(),
            }
        };
        mix([at(0, 0), at(1, 0), at(0, 1), at(1, 1)], u, v)
    }

    /// The fit itself at a column of this view's map level, in 1/256 block: the
    /// lattice of [`ground`](Self::ground) is made of it.
    pub fn ground_fit(&self, x: i32, z: i32) -> i32 {
        (self.ground_blocks(x as f64, z as f64) * 256.0).floor() as i32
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

    /// As [`Maps::ground_lod`]: the ground with the rise that stands in for the
    /// finer levels this view's map level leaves out. The rises add up: map level
    /// 1 stands in for 2 and for 3.
    pub fn ground_lod(&self, x: i32, z: i32) -> i32 {
        if self.level == 3 {
            return self.ground(x, z);
        }
        let (fx, fz) = (x as f64, z as f64);
        // One reading of the land for the column: the fold of the fit and the
        // rise of every level it stands in for.
        let relief = Relief::new();
        let (mut g, k) = self.ground_parts(fx, fz, &relief);
        // The rise only where it is land: a sea floor is the field's.
        if let Some(k) = k.filter(|&k| k >= 0.0 && self.level < 3) {
            let r = relief.get_or_init(|| self.maps.steep.relief_at(&self.steep_near, fx, fz));
            for l in self.level..3 {
                g += RISE[l]
                    * self
                        .maps
                        .steep
                        .steep_from(&self.steep_near, r, l + 1, fx, fz, k)
                    * SPACING[l];
            }
        }
        (g * 256.0).floor() as i32
    }
}

/// The land at one column, read once ([`Steepness::relief_at`]).
type Relief = std::cell::OnceCell<<Steep as Steepness>::Relief>;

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

/// A field at the corners of a lattice of cells, over an area, each made when it
/// is first read: the land field's ([`LAND_CELL`]) and the fold's
/// ([`FOLD_LATTICE`]). So an area far larger than the columns read from it (the
/// root patches') costs what is read.
#[derive(Debug)]
struct Corners {
    /// Blocks between two corners.
    cell: i32,
    i0: i64,
    j0: i64,
    w: usize,
    h: usize,
    k: Vec<OnceLock<f64>>,
}

impl Corners {
    /// Nothing made yet, for the corners of every `cell` blocks over the columns
    /// of `(min, max)`, the next corner past its far edges included (a column at
    /// the edge mixes it).
    fn over(cell: i32, (min, max): ([i32; 2], [i32; 2])) -> Self {
        let c = |v: i32| v.div_euclid(cell) as i64;
        let (i0, j0) = (c(min[0]), c(min[1]));
        let (w, h) = ((c(max[0]) + 2 - i0) as usize, (c(max[1]) + 2 - j0) as usize);
        Self {
            cell,
            i0,
            j0,
            w,
            h,
            k: (0..w * h).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The bilinear mix of the four corners round `(x, z)`, each `make`'s value
    /// at its place in blocks: kept inside the table, made every time outside it.
    fn mix_at(&self, x: f64, z: f64, make: impl Fn(f64, f64) -> f64) -> f64 {
        let l = f64::from(self.cell);
        let (cx, cz) = ((x / l).floor(), (z / l).floor());
        let corner = |di: i64, dj: i64| {
            let (i, j) = (cx as i64 + di, cz as i64 + dj);
            let made = || make(i as f64 * l, j as f64 * l);
            match self.get(i, j) {
                Some(slot) => *slot.get_or_init(made),
                None => made(),
            }
        };
        fold_mix(
            [corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)],
            (x - cx * l) / l,
            (z - cz * l) / l,
        )
    }

    fn get(&self, i: i64, j: i64) -> Option<&OnceLock<f64>> {
        let (di, dj) = (i - self.i0, j - self.j0);
        ((0..self.w as i64).contains(&di) && (0..self.h as i64).contains(&dj))
            .then(|| &self.k[dj as usize * self.w + di as usize])
    }
}

/// The fits of map level 3's lattice over an area, each made when it is first
/// read ([`View::remembering`]). Row by row: a patch of wide quads reads one row
/// in four or fewer, and a row nobody reads costs nothing.
struct KeptFits {
    i0: i32,
    j0: i32,
    w: usize,
    rows: Vec<OnceLock<Box<[AtomicI32]>>>,
}

/// What a fit nobody has made yet reads as: no height (2^23 blocks down).
const NOT_MADE: i32 = i32::MIN;

impl KeptFits {
    /// None yet, for the lattice the columns of `[min, max]` are mixed from.
    fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let ((i0, j0), (w, h)) = lattice_over(min, max);
        Self {
            i0,
            j0,
            w,
            rows: (0..h).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The fit at lattice point `(i, j)`, from `fit` the first time; every time,
    /// for a point outside the area. Two threads that ask at once both make it,
    /// and make the same.
    #[inline]
    fn get(&self, i: i32, j: i32, fit: impl FnOnce() -> i32) -> i32 {
        // Before the area is past its end as well, unsigned.
        let (di, dj) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        let (di, dj) = (di as u32 as usize, dj as u32 as usize);
        if di >= self.w || dj >= self.rows.len() {
            return fit();
        }
        let row =
            self.rows[dj].get_or_init(|| (0..self.w).map(|_| AtomicI32::new(NOT_MADE)).collect());
        let kept = row[di].load(Ordering::Relaxed);
        if kept != NOT_MADE {
            return kept;
        }
        let made = fit();
        row[di].store(made, Ordering::Relaxed);
        made
    }

    /// How many were made.
    fn made(&self) -> usize {
        let rows = self.rows.iter().filter_map(OnceLock::get);
        rows.flat_map(|row| row.iter())
            .filter(|fit| fit.load(Ordering::Relaxed) != NOT_MADE)
            .count()
    }
}

/// Blocks between the points the rock's fold tilt is made at, on map level 3.
const FOLD_LATTICE: i32 = 16;

/// The bilinear mix of four corner values `[00, 10, 01, 11]` at `(u, v)`, both 0
/// to 1: one function for the rock's fold and for the land field's lattice
/// (every read of a lattice goes through it), and for the direct fit and the
/// tile, so they agree to the bit.
#[inline]
fn fold_mix(c: [f64; 4], u: f64, v: f64) -> f64 {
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
    pub fn surface_bound(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32) {
        let (lo, hi, wet) = self.node_range(min, max);
        let (lo, hi) = widen(bound_level(min, max), lo, hi, wet, self.reach);
        self.with_canyons(min, max, lo, hi)
    }

    /// A bound widened by the canyons that touch the area: their floors reach
    /// lower than the nodes, and their flat tops can lie higher.
    fn with_canyons(&self, min: [i32; 2], max: [i32; 2], lo: i32, hi: i32) -> (i32, i32) {
        Self::widen_by(self.canyons_near(min, max), lo, hi)
    }

    fn widen_by(canyons: Vec<Arc<super::canyon::Canyon>>, lo: i32, hi: i32) -> (i32, i32) {
        let (mut lo, mut hi) = (lo, hi);
        for c in canyons {
            lo = lo.min((c.lowest_floor() * 256.0).floor() as i32);
            hi = hi.max((c.highest_land() * 256.0).ceil() as i32);
        }
        (lo, hi)
    }

    /// The lowest and highest node (1/256 block) of the squares of the bound's map
    /// level that cover the area and the nodes a fit reads around it, and whether
    /// any is at sea: what [`surface_bound`](Self::surface_bound) widens.
    pub fn node_range(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32, bool) {
        self.node_range_in(min, max, &|k| Some(self.made(k)))
            .expect("made on demand")
    }

    /// [`surface_bound`](Self::surface_bound) from the regions that are made and
    /// nothing else: `None` if one it needs is not. Never makes a region and never
    /// waits, so the render thread may call it.
    pub fn surface_bound_known(&self, min: [i32; 2], max: [i32; 2]) -> Option<(i32, i32)> {
        let (lo, hi, wet) = self.node_range_in(min, max, &|k| self.cache.peek(k))?;
        let (lo, hi) = widen(bound_level(min, max), lo, hi, wet, self.reach);
        // The render thread never makes a canyon's cell: one not made yet is
        // answered with the widest a canyon can do (the deepest floor, 450
        // blocks under the nodes; a canyon only lowers the land), so nothing
        // is culled wrongly.
        Some(match self.canyons_known(min, max) {
            Some(cs) => Self::widen_by(cs, lo, hi),
            None => (lo - 450 * 256, hi),
        })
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
    (low.floor() as i32, high.ceil() as i32)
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
/// The deepest the sea floor goes, in blocks: the field reaches about -1.2.
pub const SEA_FLOOR_MIN: f64 = -6500.0;
