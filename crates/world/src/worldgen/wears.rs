//! **What a column wears**, asked of the generator (`docs/BIOMES.md` §7.3): the
//! climate and the bend of a job's area, and the one answer for a block, a
//! coarse cell, a far quad and a tree.
//!
//! The rules themselves are pure and stand in [`biome`](super::biome)
//! ([`Surfaces::pick`](super::biome::Surfaces::pick)); this is where their
//! inputs come from.

use std::sync::Arc;

use super::biome::{bend_at, Bend, BendView, BiomeId, Place, Surface, SurfaceId, Surfaces};
use super::climate::{Climate, ClimateView};
use super::{Ground, GroundLayer, WorldGen, GROUND_DIRECTIONS, SOIL_DEPTH};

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

impl WorldGen {
    /// The skies of a chunk's or a node's tile: the kept square of the climate
    /// its lowest corner lies in. Nothing in a world without biomes.
    pub(crate) fn skies_of_tile(&self, min: [i32; 2], max: [i32; 2]) -> Skies {
        if self.surfaces.is_none() {
            return Skies::default();
        }
        Skies {
            climate: Some(self.maps.climate_square(min[0], min[1])),
            bend: self.bend_over(min, max),
        }
    }

    /// The skies of a far patch of quads `q` wide: **one view of its own**
    /// (§10), its points 256 blocks apart, or a quad apart where quads are
    /// wider.
    pub(crate) fn skies_of_patch(&self, q: i32, min: [i32; 2], max: [i32; 2]) -> Skies {
        if self.surfaces.is_none() {
            return Skies::default();
        }
        Skies {
            climate: Some(Arc::new(ClimateView::stepped(&self.maps, min, max, q))),
            bend: self.bend_over(min, max),
        }
    }

    fn bend_over(&self, min: [i32; 2], max: [i32; 2]) -> Option<Arc<BendView>> {
        let narrow = (0..2).all(|a| max[a] - min[a] <= BEND_KEPT_SIDE);
        narrow.then(|| Arc::new(BendView::over(self.maps.seed(), min, max)))
    }

    /// The climate at a column, from the job's view where it covers it.
    pub(crate) fn climate_here(&self, x: i32, z: i32) -> Climate {
        match &self.skies.climate {
            Some(view) if view.covers(x, z) => view.at(x, z),
            _ => self.maps.climate_at(x, z),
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

    /// The biome of a column whose surface block is at `surface`. The bend is
    /// made only where it can turn the answer.
    fn biome_of(
        &self,
        surfaces: &Surfaces,
        [x, z]: [i32; 2],
        surface: i32,
        climate: &Climate,
    ) -> BiomeId {
        let biomes = surfaces.biomes();
        biomes
            .certain(climate, climate, surface, surface)
            .unwrap_or_else(|| biomes.pick(climate, surface, self.bend_here(x, z)))
    }

    /// The biome of a column, or `None` in a world without them: by the ground
    /// this generator has there (a far patch's own for a far quad).
    pub fn biome_at(&self, x: i32, z: i32) -> Option<BiomeId> {
        let surfaces = self.surfaces.as_ref()?;
        let climate = self.climate_here(x, z);
        Some(self.biome_of(surfaces, [x, z], self.surface_height(x, z), &climate))
    }

    /// **What the column `(x, z)` wears** (§7.3): the one answer for a block, a
    /// coarse cell, a far quad and a tree. In a world without biomes what the
    /// canyons make of it ([`SurfaceId::of_cover`]).
    pub fn surface_at(&self, x: i32, z: i32) -> SurfaceId {
        self.wears_over(x, z, self.ground_at(x, z), None)
    }

    /// [`surface_at`](Self::surface_at) of a column whose ground is known,
    /// its neighbours' asked.
    pub(super) fn wears_over(
        &self,
        x: i32,
        z: i32,
        own: Ground,
        biome: Option<BiomeId>,
    ) -> SurfaceId {
        if self.surfaces.is_none() {
            return SurfaceId::of_cover(own.cover);
        }
        let beside = GROUND_DIRECTIONS.map(|[dx, dz]| self.ground_at(x + dx, z + dz).surface);
        self.wears(
            [x, z],
            Place {
                surface: own.surface,
                water: own.water,
                cover: own.cover,
                beside,
            },
            biome,
        )
    }

    /// [`surface_at`](Self::surface_at) of a column known with its neighbours;
    /// `biome` where the caller has asked for its whole area at once.
    pub(super) fn wears(&self, [x, z]: [i32; 2], at: Place, biome: Option<BiomeId>) -> SurfaceId {
        let Some(surfaces) = &self.surfaces else {
            return SurfaceId::of_cover(at.cover);
        };
        let climate = self.climate_here(x, z);
        let biome = biome.unwrap_or_else(|| self.biome_of(surfaces, [x, z], at.surface, &climate));
        surfaces.pick(biome, &climate, at, || self.bend_here(x, z))
    }

    /// **A chunk asks once** (§6.3): the one biome of every column of the chunk
    /// whose lowest column is `(x0, z0)` and whose ground stands between `lo`
    /// and `hi`, or `None` where a border may run through it. The climate is
    /// bilinear inside its cell of 256 blocks, which a chunk on its lattice
    /// does not leave: its extremes are at the chunk's four corners.
    pub(crate) fn biome_of_chunk(&self, x0: i32, z0: i32, lo: i32, hi: i32) -> Option<BiomeId> {
        let surfaces = self.surfaces.as_ref()?;
        let size = cubara_voxel::Chunk::SIZE as i32;
        if x0.rem_euclid(size) != 0 || z0.rem_euclid(size) != 0 {
            return None;
        }
        let corners = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .map(|(a, b)| self.climate_here(x0 + a * (size - 1), z0 + b * (size - 1)));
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
