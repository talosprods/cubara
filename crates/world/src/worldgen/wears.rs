//! **What a column wears**, asked of the generator (`docs/BIOMES.md` §7.3): the air
//! over a job's area, and the one answer for a block, a coarse cell, a far quad and a
//! tree.
//!
//! The rules themselves are pure and stand in [`biome`](super::biome)
//! ([`Surfaces::pick`](super::biome::Surfaces::pick)); this is where their
//! inputs come from.

use std::sync::Arc;

use cubara_voxel::Chunk;

use super::biome::{
    air_between, bend_at, bend_node, Air, AirView, BiomeId, Biomes, Place, Surface, SurfaceId,
    Surfaces, NODE,
};
use super::climate::{ClimateRow, ClimateView};
use super::{
    ChunkCells, Column, Ground, GroundLayer, WorldGen, GROUND_DIRECTIONS, PICKED_GROUND, SOIL_DEPTH,
};

/// The widest area a job keeps the points of its air for, blocks a side
/// (chosen: the nodes' and the finer far patches' areas; beyond it the columns
/// asked lie too far apart to share a point).
const AIR_KEPT_SIDE: i32 = 1_024;

/// What a job's area knows of the climate, taken once: an accelerator, never a
/// source. A column outside it is answered as one asked alone.
#[derive(Clone, Default)]
pub(crate) struct Skies {
    climate: Option<Arc<ClimateView>>,
    air: Option<Arc<AirView>>,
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

/// What a wide far quad asks **once**, at its middle, for all of its columns
/// (`docs/BIOMES.md` §10): no border of two biomes shows inside a quad.
pub(super) struct QuadSky<'a> {
    surfaces: &'a Surfaces,
    biome: BiomeId,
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
        }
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

    /// The air over a square of `w` blocks: over its middle, and for one so wide that the
    /// points of its columns are not worked out as [`sky_of_quad`](Self::sky_of_quad) has it.
    pub(super) fn air_over(&self, [x0, z0]: [i32; 2], w: i32) -> Air {
        let [x, z] = [x0 + w / 2, z0 + w / 2];
        if w <= PICKED_GROUND {
            return self.air_at(x, z);
        }
        let still = self.still_air(x, z, self.plane_at(x, z).0);
        still.bent(bend_at(self.maps.seed(), x, z))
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

    /// The biome of a column. The bend costs more than all the rest together, and is asked
    /// only where it can matter.
    fn biome_here(&self, biomes: &Biomes, x: i32, z: i32) -> BiomeId {
        let still = air_between(x, z, |i, j| self.still_node(i, j));
        biomes
            .certain(&Air::whatever_the_bend([still; 2]))
            .unwrap_or_else(|| biomes.pick(&self.air_at(x, z)))
    }

    /// The table of grounds, in a world with biomes.
    pub fn surfaces(&self) -> Option<&Arc<Surfaces>> {
        self.surfaces.as_ref()
    }

    /// The biome of a column, or `None` in a world without them.
    pub fn biome_at(&self, x: i32, z: i32) -> Option<BiomeId> {
        let surfaces = self.surfaces.as_ref()?;
        Some(self.biome_here(surfaces.biomes(), x, z))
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
        let biome = || self.biome_here(surfaces.biomes(), x, z);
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
        let certain = surfaces
            .biomes()
            .certain(&Air::whatever_the_bend([still; 2]));
        Some(QuadSky {
            biome: certain.unwrap_or_else(|| {
                let air = still.bent(bend_at(seed, x, z));
                surfaces.biomes().pick(&air)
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
        [share(BARE_TOPS), share(BARE_WALLS)]
    }

    /// **A chunk asks once** (§6.3): the one biome of every column of the square of
    /// `w` blocks whose lowest column is `(x0, z0)`, or `None` where a border may run
    /// through it. The air over a column is mixed out of the four points round it: what
    /// the square's points hold for, every column of it does. They are asked without their
    /// bend first, which settles most of the world.
    pub(crate) fn biome_of_square(&self, [x0, z0]: [i32; 2], w: i32) -> Option<BiomeId> {
        let biomes = self.surfaces.as_ref()?.biomes();
        let [i0, j0] = [x0, z0].map(|v| v.div_euclid(NODE));
        let [i1, j1] = [x0, z0].map(|v| (v + w - 1).div_euclid(NODE) + 1);
        let within = |node: &dyn Fn(i32, i32) -> Air| {
            let points = (j0..=j1).flat_map(|j| (i0..=i1).map(move |i| (i, j)));
            let all = [node(i0, j0); 2];
            points.fold(all, |all, (i, j)| Air::bounds(all, node(i, j)))
        };
        let still = within(&|i, j| self.still_node(i, j));
        biomes
            .certain(&Air::whatever_the_bend(still))
            .or_else(|| biomes.certain(&within(&|i, j| self.air_node(i, j))))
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
        if !(0..SIZE * SIZE).any(|i| shown.contains(&own(i).surface)) {
            return out;
        }
        let once = self.gen.biome_of_square([x0, z0], size);
        for (row, z) in out.as_chunks_mut::<SIZE>().0.iter_mut().zip(z0..) {
            for (wears, x) in row.iter_mut().zip(x0..) {
                let column = self.column(x, z);
                if !shown.contains(&column.surface) {
                    continue;
                }
                let air = || self.gen.air_at(x, z);
                let biome = || once.unwrap_or_else(|| surfaces.biomes().pick(&air()));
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
