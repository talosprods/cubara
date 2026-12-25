//! **What a column wears**, asked of the generator (`docs/BIOMES.md` §7.3): the
//! climate and the bend of a job's area, and the one answer for a block, a
//! coarse cell, a far quad and a tree.
//!
//! The rules themselves are pure and stand in [`biome`](super::biome)
//! ([`Surfaces::pick`](super::biome::Surfaces::pick)); this is where their
//! inputs come from.

use std::sync::Arc;

use cubara_voxel::Chunk;

use super::biome::{bend_at, Bend, BendView, BiomeId, Place, Surface, SurfaceId, Surfaces};
use super::climate::{Climate, ClimateRow, ClimateView, LATTICE};
use super::{
    ChunkCells, Column, Ground, GroundLayer, WorldGen, GROUND_DIRECTIONS, PICKED_GROUND, SOIL_DEPTH,
};

/// The widest area a job keeps the points of its bend for, blocks a side
/// (chosen: the nodes' and the finer far patches' areas; beyond it the columns
/// asked lie too far apart to share a point).
const BEND_KEPT_SIDE: i32 = 1_024;

/// What a job's area knows of the climate, taken once: an accelerator, never a
/// source. A column outside it is answered as one asked alone.
#[derive(Clone, Default)]
pub(crate) struct Skies {
    climate: Option<Arc<ClimateView>>,
    bend: Option<Arc<BendView>>,
}

impl std::fmt::Debug for Skies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = |some: bool| if some { "held" } else { "none" };
        write!(
            f,
            "Skies(climate {}, bend {})",
            held(self.climate.is_some()),
            held(self.bend.is_some())
        )
    }
}

/// What a wide far quad asks **once**, at its middle, for all of its columns
/// (`docs/BIOMES.md` §10): no border of two biomes shows inside a quad.
pub(super) struct QuadSky<'a> {
    gen: &'a WorldGen,
    surfaces: &'a Surfaces,
    middle: [i32; 2],
    climate: Climate,
    biome: BiomeId,
}

impl QuadSky<'_> {
    /// What the quad's column `at` wears on level ground: the bare rock of a slope is
    /// a share of the whole quad ([`WorldGen::bare_rock`]).
    pub(super) fn wears(&self, at: Place) -> SurfaceId {
        let [x, z] = self.middle;
        let level = || [at.surface; 4];
        let bend = || self.gen.bend_here(x, z);
        self.surfaces
            .pick(at, Some(self.biome), level, || self.climate, bend)
    }
}

/// **The falls between which a wide quad's faces turn to rock**, in blocks a block:
/// none of its top or of its walls is bare up to the first, all of it from the second.
/// Of level 0's columns the ones with a step of three beside them are bare. PROVISIONAL:
/// no land of today falls more than three quarters of a block a block over a wide quad,
/// and there level 0 has one column in 500 bare at most (`what_a_slope_bares`), so
/// these are not drawn through anything. Land with steep flanks draws them anew with it.
const BARE_TOPS: [f32; 2] = [1.0, 3.0];
const BARE_WALLS: [f32; 2] = [1.0, 3.0];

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
        Skies {
            climate: Some(self.maps.climate_square(x, z)),
            bend: self.bend_over(min, max),
        }
    }

    /// The skies of a far patch of quads `q` wide: **one view of its own** (§10,
    /// [`ClimateView::of_quads`]).
    pub(crate) fn skies_of_patch(&self, q: i32, min: [i32; 2], max: [i32; 2]) -> Skies {
        if self.surfaces.is_none() {
            return Skies::default();
        }
        Skies {
            climate: Some(Arc::new(ClimateView::of_quads(&self.maps, min, max, q))),
            bend: self.bend_over(min, max),
        }
    }

    fn bend_over(&self, min: [i32; 2], max: [i32; 2]) -> Option<Arc<BendView>> {
        let narrow = (0..2).all(|a| max[a] - min[a] <= BEND_KEPT_SIDE);
        narrow.then(|| Arc::new(BendView::over(self.maps.seed(), min, max)))
    }

    /// The climate at a column, from the job's view where it covers it.
    pub(crate) fn climate_here(&self, x: i32, z: i32) -> Climate {
        self.climate_row(x, z).at(x)
    }

    /// The climate along the row `z` of the lattice cell column `(x, z)` lies in.
    fn climate_row(&self, x: i32, z: i32) -> ClimateRow {
        match &self.skies.climate {
            Some(view) if view.covers(x, z) => view.row(x, z),
            _ => self.maps.climate_square(x, z).row(x, z),
        }
    }

    fn bend_here(&self, x: i32, z: i32) -> Bend {
        match &self.skies.bend {
            Some(view) => view.at(x, z),
            None => bend_at(self.maps.seed(), x, z),
        }
    }

    /// The table of grounds, in a world with biomes.
    pub fn surfaces(&self) -> Option<&Arc<Surfaces>> {
        self.surfaces.as_ref()
    }

    /// The biome of a column, or `None` in a world without them: by the ground
    /// this generator has there (a far patch's own for a far quad).
    pub fn biome_at(&self, x: i32, z: i32) -> Option<BiomeId> {
        let biomes = self.surfaces.as_ref()?.biomes();
        let climate = self.climate_here(x, z);
        let surface = self.surface_height(x, z);
        Some(biomes.pick_asking(&climate, surface, || self.bend_here(x, z)))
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
        let climate = || self.climate_here(x, z);
        surfaces.pick(at, None, beside, climate, || self.bend_here(x, z))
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

    /// **The sky of the wide far quad** over the `w` x `w` columns from `(x0, z0)`,
    /// its ground some `y` high; `None` for a quad of up to [`PICKED_GROUND`] blocks,
    /// whose columns are asked one by one, and in a world without biomes.
    pub(super) fn sky_of_quad(&self, [x0, z0]: [i32; 2], w: i32, y: i32) -> Option<QuadSky<'_>> {
        let surfaces = self.surfaces.as_deref().filter(|_| w > PICKED_GROUND)?;
        let [x, z] = [x0 + w / 2, z0 + w / 2];
        let climate = self.climate_here(x, z);
        let bend = || self.bend_here(x, z);
        Some(QuadSky {
            biome: surfaces.biomes().pick_asking(&climate, y, bend),
            surfaces,
            climate,
            gen: self,
            middle: [x, z],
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
        let share = |[from, to]: [f32; 2]| ((fall - from) / (to - from)).clamp(0.0, 1.0);
        [share(BARE_TOPS), share(BARE_WALLS)]
    }

    /// **A chunk asks once** (§6.3): the one biome of every column of the square of
    /// `w` blocks whose lowest column is `(x0, z0)` and whose ground stands between
    /// `lo` and `hi`, or `None` where a border may run through it. The climate is
    /// bilinear inside its cell of 256 blocks, which a chunk on its lattice does not
    /// leave: its extremes are at the square's four corners.
    pub(crate) fn biome_of_square(
        &self,
        [x0, z0]: [i32; 2],
        w: i32,
        lo: i32,
        hi: i32,
    ) -> Option<BiomeId> {
        let surfaces = self.surfaces.as_ref()?;
        let [x1, z1] = [x0, z0].map(|v| v + w - 1);
        let is_split = |a: i32, b: i32| a.div_euclid(LATTICE) != b.div_euclid(LATTICE);
        if is_split(x0, x1) || is_split(z0, z1) {
            return None;
        }
        let (near, far) = (self.climate_row(x0, z0), self.climate_row(x0, z1));
        let corners = [near.at(x0), near.at(x1), far.at(x0), far.at(x1)];
        let bound = |of: fn(i32, i32) -> i32| {
            let mut c = corners[0];
            for o in &corners[1..] {
                c.t_sl = of(c.t_sl, o.t_sl);
                c.amp = of(c.amp, o.amp);
                c.wet = of(c.wet, o.wet);
            }
            c
        };
        surfaces
            .biomes()
            .certain(&bound(i32::min), &bound(i32::max), lo, hi)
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
    /// The biome is asked once for the chunk where no border of two can lie in it, and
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
        let heights = (0..SIZE * SIZE).map(|i| own(i).surface);
        let heights = heights.filter(|y| shown.contains(y));
        let (Some(lo), Some(hi)) = (heights.clone().min(), heights.max()) else {
            return out;
        };
        let once = self.gen.biome_of_square([x0, z0], size, lo, hi);
        for (row, z) in out.as_chunks_mut::<SIZE>().0.iter_mut().zip(z0..) {
            let climate = self.gen.climate_row(x0, z);
            for (wears, x) in row.iter_mut().zip(x0..) {
                let column = self.column(x, z);
                if !shown.contains(&column.surface) {
                    continue;
                }
                let bend = || self.gen.bend_here(x, z);
                let biome = once.unwrap_or_else(|| {
                    surfaces
                        .biomes()
                        .pick(&climate.at(x), column.surface, bend())
                });
                let beside = || GROUND_DIRECTIONS.map(|[dx, dz]| self.surface(x + dx, z + dz));
                let climate = || climate.at(x);
                *wears = surfaces.pick(Place::from(&column), Some(biome), beside, climate, bend);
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
