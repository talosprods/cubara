//! The anisotropic node lattice R1b introduces
//! (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R1, decisions 1/2/3/6 of issue #327).
//!
//! A level-0 node is still a plain 16³ [`Chunk`] of 1-block cells. A coarse
//! (level > 0) node keeps its horizontal cells at `2^level` blocks wide, but
//! its *vertical* cells become `v` blocks tall (`v` = 1 at rings 1-2, `v` = 4
//! at ring 3) instead of `2^level` -- the core fix for the ring-edge riser
//! doubling the proposal diagnoses. The node's world footprint and lattice
//! *cell count* on x/z stay 16, exactly as today; only the y cell count and
//! each axis's own vertex-position scale change. [`AnisoChunk`] is that
//! lattice: a rectangular `[nx, ny, nz]` grid, palette-compressed exactly like
//! [`Chunk`] (same [`ChunkStorage`], which was already volume-agnostic), with
//! its own per-axis vertex scale baked in so a mesh built from it already
//! carries final node-local *block* positions (decision 3) rather than
//! lattice-cell ones -- the GPU-side `node_origins.w` scale this node is
//! placed with is then always 1.0.
//!
//! [`NodeChunk`] is the "one storage type" (decision 6) [`crate::World`]'s
//! `node_at` hands to every consumer that needs to read a node's contents --
//! meshing (`cubara_world::mesh`), border/visibility sampling
//! (`cubara_world::mesh::border_samples`), and cave-culling links
//! (`cubara_world::visibility::node_links`) -- so all three read the exact
//! same data for a given node, never a second "reference" copy of it
//! (`ARCHITECTURE.md` Rule 5). It is a thin sum of [`Chunk`] (level 0) and
//! [`AnisoChunk`] (level > 0), not a rewrite of either.

use crate::block::BlockId;
use crate::face_light::MeshLight;
use crate::late_cover::{ColumnRows, Envelope};
use crate::mesh::{Mesh, NodeMesh};
use crate::storage::ChunkStorage;
use crate::voxel::{greedy_mesh_morph, Beside, Chunk, MeshContext, MorphColumns};

/// A rectangular node lattice with independent per-axis cell counts and a
/// fixed per-axis vertex-position scale (R1b). Never used for level 0, which
/// stays a plain [`Chunk`] (decision 1/6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnisoChunk {
    /// Cell counts `[nx, ny, nz]`.
    dims: [usize; 3],
    /// Blocks per cell on each axis -- `[2^level, v, 2^level]` for a coarse
    /// node. Baked into every vertex position [`build_mesh_with_neighbours`]
    /// emits (decision 3), rather than left for the GPU's uniform
    /// `node_origins.w` multiply to apply, because that is a single scalar
    /// and cannot represent a different scale per axis.
    ///
    /// [`build_mesh_with_neighbours`]: Self::build_mesh_with_neighbours
    scale: [i32; 3],
    storage: ChunkStorage,
    /// Per column (`z * nx + x`), the node-local block row of the exact top
    /// of its ground ([`with_tops`](Self::with_tops)); `None` for a lattice
    /// drawn as it is stored.
    tops: Option<Box<[i16]>>,
    /// Per column (`z * nx + x`), three node-local face rows
    /// ([`with_envelope`](Self::with_envelope), [`ColumnRows`]): the cell's
    /// own top, the highest level-0 column under it -- what its top faces
    /// rise to when the node is drawn late (issue #423) -- and the lowest.
    /// `None` for a lattice made without one.
    envelope: Option<Box<[ColumnRows]>>,
    /// The water standing over the cut columns
    /// ([`with_water`](Self::with_water)): the block it is, and per column
    /// the node-local block row of its highest block ([`NO_WATER`] for a dry
    /// column). `None` for a lattice with no water over its tops.
    water: Option<(BlockId, Box<[i16]>)>,
    /// What stands on the cut columns' ground ([`with_stands`](Self::with_stands)): per
    /// column the node-local block row of the ground's top and the block over it.
    /// `None` where no column of this lattice needs it.
    stands: Option<Box<[(i16, BlockId)]>>,
}

/// A column with no water over its top, in [`AnisoChunk::with_water`]'s rows.
pub const NO_WATER: i16 = i16::MIN;

/// A column with nothing on its ground, in [`AnisoChunk::with_stands`]'s rows.
pub const NO_STAND: i16 = i16::MIN;

impl AnisoChunk {
    #[inline]
    fn volume(dims: [usize; 3]) -> usize {
        dims[0] * dims[1] * dims[2]
    }

    #[inline]
    fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    /// Build a lattice of `dims` cells, each `scale` blocks wide on its own
    /// axis, by asking `f` for each cell's id -- the anisotropic counterpart
    /// of [`Chunk::from_fn`], and built the same way (sample into a flat
    /// buffer, then choose `Uniform`/`Palette` in one pass) for the same
    /// reason: a per-cell `set` would visit the promote/repack state machine
    /// every cell, and `f` here is worldgen.
    pub fn from_fn(
        dims: [usize; 3],
        scale: [i32; 3],
        mut f: impl FnMut(usize, usize, usize) -> BlockId,
    ) -> Self {
        let mut ids = Vec::with_capacity(Self::volume(dims));
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    ids.push(f(x, y, z));
                }
            }
        }
        Self {
            dims,
            scale,
            storage: ChunkStorage::from_ids(&ids),
            tops: None,
            envelope: None,
            water: None,
            stands: None,
        }
    }

    /// This lattice with other blocks in some of its cells, all else as it is: `other`
    /// says which, cell by cell. `None` where that is no cell at all.
    pub fn with_others(
        &self,
        other: impl Fn([usize; 3], BlockId) -> Option<BlockId>,
    ) -> Option<Self> {
        if let (ChunkStorage::Uniform(BlockId::AIR), None) = (&self.storage, &self.stands) {
            return None;
        }
        let mut ids = Vec::with_capacity(Self::volume(self.dims));
        let mut any = false;
        for z in 0..self.dims[2] {
            for y in 0..self.dims[1] {
                for x in 0..self.dims[0] {
                    let own = self.get(x, y, z);
                    let told = other([x, y, z], own);
                    any |= told.is_some();
                    ids.push(told.unwrap_or(own));
                }
            }
        }
        let mut stands = self.stands.clone();
        for (column, (ground, block)) in stands.iter_mut().flat_map(|s| s.iter_mut()).enumerate() {
            if *ground == NO_STAND {
                continue;
            }
            let row = i32::from(*ground).div_euclid(self.scale[1]).max(0) as usize;
            let at = [column % self.dims[0], row, column / self.dims[0]];
            if let Some(told) = other(at, *block) {
                any = true;
                *block = told;
            }
        }
        any.then(|| Self {
            storage: ChunkStorage::from_ids(&ids),
            stands,
            ..self.clone()
        })
    }

    /// **Water over the cut columns, to the block** (issue #340). Above a
    /// column's top ([`with_tops`](Self::with_tops)) nothing stored is
    /// drawn, so the water a level-0 column holds over its ground would be
    /// cut away with the rest of the row. `tops` holds, per column
    /// (`z * nx + x`), the node-local block row of the highest block of
    /// `water` standing over it, or [`NO_WATER`]: every block row above the
    /// ground's top and at or under that one is `water`. Exact for the
    /// reason the ground's top is: rows of four alone would put the sea's
    /// surface up to three blocks from where level 0 has it.
    ///
    /// Only for a lattice that is cut at its tops; a lattice drawn as it is
    /// stored holds its water in its cells.
    ///
    /// A column whose water draws no row of this lattice -- it ends under
    /// the lattice, or its ground's top is at or over the lattice's last
    /// row -- is kept as [`NO_WATER`], so a node over the sea that draws
    /// nothing but air stays [`is_empty`](Self::is_empty): water is kept
    /// only where [`drawn`](Self::drawn) can return it.
    pub fn with_water(mut self, water: BlockId, mut tops: Vec<i16>) -> Self {
        let ground = self.tops.as_ref().expect("water tops over a cut lattice");
        assert_eq!(
            tops.len(),
            self.dims[0] * self.dims[2],
            "one water top per column"
        );
        let rows = (self.dims[1] as i32) * self.scale[1];
        for (over, &top) in tops.iter_mut().zip(ground.iter()) {
            // `drawn` gives water at the rows `top + 1 ..= over` inside
            // `0..rows`.
            let first = (top as i32 + 1).max(0);
            let last = (*over as i32).min(rows - 1);
            if *over == NO_WATER || first > last {
                *over = NO_WATER;
            }
        }
        if tops.iter().any(|&t| t != NO_WATER) {
            self.water = Some((water, tops.into_boxed_slice()));
        }
        self
    }

    /// What stands on the ground of these cut columns. A stored row of several blocks
    /// holds one block, and the row with a column's ground top in it holds the ground: what
    /// stands there is kept apart, per column the node-local block row of the ground's top
    /// and the block that the rows over it, to the end of that stored row, show
    /// ([`NO_STAND`] for a column with nothing on it). Rows higher up are stored as ever.
    pub fn with_stands(mut self, stands: Vec<(i16, BlockId)>) -> Self {
        let tops = self.tops.as_ref().expect("stands over a cut lattice");
        assert_eq!(stands.len(), tops.len(), "one ground top per column");
        let (v, rows) = (self.scale[1], self.mesh_dims()[1] as i32);
        // A ground that ends its stored row, or lies outside the lattice, leaves no row.
        let draws = |&(ground, _): &(i16, BlockId)| {
            let over = i32::from(ground) + 1;
            ground != NO_STAND && (0..rows).contains(&over) && over % v != 0
        };
        if stands.iter().any(draws) {
            self.stands = Some(stands.into_boxed_slice());
        }
        self
    }

    /// The block that stands at block row `y` of `column` in place of the stored one.
    #[inline]
    fn standing(&self, column: usize, y: usize) -> Option<BlockId> {
        let (ground, block) = *self.stands.as_ref()?.get(column)?;
        let (ground, v) = (i32::from(ground), self.scale[1]);
        (y as i32 > ground && y as i32 / v == ground.div_euclid(v)).then_some(block)
    }

    /// **Cut every column off at its exact top** (issue #423). `tops` holds,
    /// per column (`z * nx + x`), the node-local block row of the highest
    /// block of ground in it, and nothing above that is drawn -- so a cell
    /// whose rows are taller than a block (level 3's rows of four) still
    /// shows its top face where the ground is, to the block, and the riser
    /// between two columns is as tall as their tops differ. The rows under
    /// the top stay as they are stored.
    ///
    /// Rows of four alone put the top face -1, +2, +1 or 0 blocks from the
    /// ground, by its height mod 4: a plain at 1 mod 4 stood two blocks
    /// above the finer level beside it, a wall ringing the player where the
    /// two meet.
    ///
    /// A top above the lattice cuts nothing; one below it leaves the column
    /// empty. The mesh is then built on rows one block tall
    /// ([`mesh_dims`](Self::mesh_dims)).
    pub fn with_tops(mut self, tops: Vec<i16>) -> Self {
        assert_eq!(
            tops.len(),
            self.dims[0] * self.dims[2],
            "one top per column"
        );
        self.tops = Some(tops.into_boxed_slice());
        self
    }

    /// **Carry each column's envelope** (issue #423;
    /// `docs/PHASE3_ARCHITECTURE.md` §9.25): per column (`z * nx + x`), the
    /// node-local face rows ([`ColumnRows`]) of the cell's own top, of the
    /// highest level-0 column under it and of the lowest -- each the row
    /// above that top block. Worked out where the node's ground is
    /// ([`cubara_world::WorldGen::cell_envelope`]'s rule, over the columns
    /// its generation has read already), and read by the cover's
    /// [`LateCover::of`](crate::LateCover::of) through
    /// [`envelope`](Self::envelope).
    pub fn with_envelope(mut self, rows: Vec<ColumnRows>) -> Self {
        assert_eq!(
            rows.len(),
            self.dims[0] * self.dims[2],
            "one envelope row per column"
        );
        self.envelope = Some(rows.into_boxed_slice());
        self
    }

    /// The envelope [`with_envelope`](Self::with_envelope) gave this
    /// lattice, as the mesher takes it; `None` without one.
    pub fn envelope(&self) -> Option<Envelope> {
        self.envelope.as_ref().map(|rows| Envelope {
            n: self.dims[0] as i32,
            cell: self.scale[0],
            rows: rows.iter().map(|r| r.high as i32).collect(),
            tops: rows.iter().map(|r| r.top as i32).collect(),
            floors: rows.iter().map(|r| r.low as i32).collect(),
        })
    }

    /// The lattice the mesh is built on, and the one a border sample is
    /// asked about: the stored one, or -- cut at exact tops
    /// ([`with_tops`](Self::with_tops)) -- the same columns in rows one
    /// block tall.
    pub fn mesh_dims(&self) -> [usize; 3] {
        match self.tops {
            Some(_) => [
                self.dims[0],
                self.dims[1] * self.scale[1] as usize,
                self.dims[2],
            ],
            None => self.dims,
        }
    }

    /// Blocks per cell of [`mesh_dims`](Self::mesh_dims)' lattice.
    pub fn mesh_scale(&self) -> [i32; 3] {
        match self.tops {
            Some(_) => [self.scale[0], 1, self.scale[2]],
            None => self.scale,
        }
    }

    /// What is drawn at cell `(x, y, z)` of [`mesh_dims`](Self::mesh_dims)'
    /// lattice: the stored cell that holds it, or air above the column's
    /// top. **The one reading of a cut node** -- the mesher, and whoever
    /// asks what a node shows at a block, go through here.
    #[inline]
    pub fn drawn(&self, x: usize, y: usize, z: usize) -> BlockId {
        match &self.tops {
            None => self.get(x, y, z),
            Some(tops) => {
                let column = z * self.dims[0] + x;
                if y as i32 > tops[column] as i32 {
                    match &self.water {
                        Some((water, over)) if y as i32 <= over[column] as i32 => *water,
                        _ => BlockId::AIR,
                    }
                } else {
                    self.standing(column, y)
                        .unwrap_or_else(|| self.get(x, y / self.scale[1] as usize, z))
                }
            }
        }
    }

    pub fn dims(&self) -> [usize; 3] {
        self.dims
    }

    pub fn scale(&self) -> [i32; 3] {
        self.scale
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.storage.get(self.index(x, y, z))
    }

    /// Whether the lattice holds nothing but air, same contract as
    /// [`Chunk::is_empty`].
    pub fn is_empty(&self) -> bool {
        if self.water.is_some() || self.stands.is_some() {
            return false;
        }
        match &self.storage {
            ChunkStorage::Uniform(id) => *id == BlockId::AIR,
            ChunkStorage::Palette { .. } => {
                (0..Self::volume(self.dims)).all(|idx| self.storage.get(idx) == BlockId::AIR)
            }
        }
    }

    /// The block at a place of the lattice the mesh is built on
    /// ([`mesh_dims`](Self::mesh_dims)); anything outside it counts as air.
    fn block_at(&self, x: i32, y: i32, z: i32) -> BlockId {
        if x < 0 || y < 0 || z < 0 {
            return BlockId::AIR;
        }
        let (x, y, z) = (x as usize, y as usize, z as usize);
        let dims = self.mesh_dims();
        if x >= dims[0] || y >= dims[1] || z >= dims[2] {
            return BlockId::AIR;
        }
        self.drawn(x, y, z)
    }

    /// [`Chunk::build_mesh_with_neighbours`], over the lattice this node is
    /// drawn on ([`mesh_dims`](Self::mesh_dims), [`mesh_scale`](Self::mesh_scale))
    /// -- so the emitted vertex positions are already final node-local
    /// *block* coordinates (decision 3), not lattice-cell ones. `occluded`
    /// and `may_be_solid` are asked in that lattice's coordinates.
    pub fn build_mesh_with_neighbours(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
    ) -> Mesh {
        self.build_mesh_morph(
            ctx,
            occluded,
            may_be_solid,
            |_, _, _| false,
            |_, _, _| Beside::Open,
            None,
        )
        .opaque
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours),
    /// with the distance morph baked in where `morph` is given (issue #380's
    /// study, [`MorphColumns`]). Only a lattice drawn on block rows can
    /// morph: `None` is used for any other.
    ///
    /// Both meshes ([`NodeMesh`], issue #341), like
    /// [`Chunk::build_mesh_morph`]: `beside` is asked in the mesh lattice's
    /// coordinates, as `occluded` is.
    pub fn build_mesh_morph(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
    ) -> NodeMesh {
        let light = MeshLight::FULL;
        self.build_mesh_lit(
            ctx,
            occluded,
            may_be_solid,
            outside_solid,
            beside,
            morph,
            light,
        )
    }

    /// [`build_mesh_morph`](Self::build_mesh_morph) in the light `light`
    /// gives the lattice's cells ([`Chunk::build_mesh_lit`]).
    #[allow(clippy::too_many_arguments)]
    pub fn build_mesh_lit(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
        light: MeshLight,
    ) -> NodeMesh {
        let dims = self.mesh_dims().map(|n| n as i32);
        let scale = self.mesh_scale();
        greedy_mesh_morph(
            dims,
            scale,
            |x, y, z| self.block_at(x, y, z),
            occluded,
            may_be_solid,
            outside_solid,
            beside,
            ctx,
            morph.filter(|_| scale[1] == 1),
            light,
        )
    }

    pub fn build_mesh_occluded(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
    ) -> Mesh {
        self.build_mesh_with_neighbours(ctx, occluded, |_, _, _| true)
    }

    pub fn build_mesh(&self, ctx: &MeshContext) -> Mesh {
        self.build_mesh_occluded(ctx, |_, _, _| false)
    }
}

/// The one storage type `World::node_at` hands to meshing, border sampling
/// and visibility links alike (decision 6) -- a level-0 [`Chunk`] unchanged,
/// or a coarse node's [`AnisoChunk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeChunk {
    Uniform(Chunk),
    Aniso(AnisoChunk),
}

impl NodeChunk {
    /// Cell counts `[nx, ny, nz]` -- `[Chunk::SIZE; 3]` for `Uniform`.
    pub fn dims(&self) -> [usize; 3] {
        match self {
            NodeChunk::Uniform(_) => [Chunk::SIZE; 3],
            NodeChunk::Aniso(a) => a.dims(),
        }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        match self {
            NodeChunk::Uniform(c) => c.get(x, y, z),
            NodeChunk::Aniso(a) => a.get(x, y, z),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            NodeChunk::Uniform(c) => c.is_empty(),
            NodeChunk::Aniso(a) => a.is_empty(),
        }
    }

    /// The lattice this node is drawn on, in cells: [`dims`](Self::dims),
    /// but for a coarse node cut at exact tops ([`AnisoChunk::with_tops`]),
    /// whose rows are then one block tall.
    pub fn mesh_dims(&self) -> [usize; 3] {
        match self {
            NodeChunk::Uniform(_) => [Chunk::SIZE; 3],
            NodeChunk::Aniso(a) => a.mesh_dims(),
        }
    }

    /// What this node's top faces rise to when it is drawn late
    /// ([`AnisoChunk::envelope`], issue #423); `None` at level 0, which
    /// nothing finer replaces.
    pub fn envelope(&self) -> Option<Envelope> {
        match self {
            NodeChunk::Uniform(_) => None,
            NodeChunk::Aniso(a) => a.envelope(),
        }
    }

    /// Blocks per cell of [`mesh_dims`](Self::mesh_dims)' lattice.
    pub fn mesh_scale(&self) -> [i32; 3] {
        match self {
            NodeChunk::Uniform(_) => [1; 3],
            NodeChunk::Aniso(a) => a.mesh_scale(),
        }
    }

    /// What this node draws at cell `(x, y, z)` of
    /// [`mesh_dims`](Self::mesh_dims)' lattice ([`AnisoChunk::drawn`]).
    #[inline]
    pub fn drawn(&self, x: usize, y: usize, z: usize) -> BlockId {
        match self {
            NodeChunk::Uniform(c) => c.get(x, y, z),
            NodeChunk::Aniso(a) => a.drawn(x, y, z),
        }
    }

    /// The mesh for this node, with border faces/skirts resolved the same
    /// way [`Chunk::build_mesh_with_neighbours`] does -- already in final
    /// node-local block positions for the `Aniso` case (its own baked
    /// `scale`), and in 0..16 lattice-local positions (equivalently, block
    /// positions at a node-local scale of 1) for `Uniform`.
    pub fn build_mesh_with_neighbours(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
    ) -> Mesh {
        self.build_mesh_morph(
            ctx,
            occluded,
            may_be_solid,
            |_, _, _| false,
            |_, _, _| Beside::Open,
            None,
        )
        .opaque
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours),
    /// with the distance morph baked in where `morph` is given (issue #380's
    /// study, [`MorphColumns`]) -- the whole pass, the node's opaque mesh
    /// and its water ([`NodeMesh`], issue #341), with `beside` the
    /// neighbours' word on the cells just outside it ([`Beside`]).
    pub fn build_mesh_morph(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
    ) -> NodeMesh {
        let light = MeshLight::FULL;
        self.build_mesh_lit(
            ctx,
            occluded,
            may_be_solid,
            outside_solid,
            beside,
            morph,
            light,
        )
    }

    /// [`build_mesh_morph`](Self::build_mesh_morph) in the light `light`
    /// gives the lattice's cells ([`Chunk::build_mesh_lit`]).
    #[allow(clippy::too_many_arguments)]
    pub fn build_mesh_lit(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
        light: MeshLight,
    ) -> NodeMesh {
        match self {
            NodeChunk::Uniform(c) => c.build_mesh_lit(
                ctx,
                occluded,
                may_be_solid,
                outside_solid,
                beside,
                morph,
                light,
            ),
            NodeChunk::Aniso(a) => a.build_mesh_lit(
                ctx,
                occluded,
                may_be_solid,
                outside_solid,
                beside,
                morph,
                light,
            ),
        }
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours), on
    /// its own with no neighbour (every border face drawn, no skirts) --
    /// [`Chunk::build_mesh`]'s contract, for a caller that has a `NodeChunk`
    /// rather than a concrete `Chunk` (e.g. a debug census tool that means to
    /// mesh a node without border covering).
    pub fn build_mesh(&self, ctx: &MeshContext) -> Mesh {
        self.build_mesh_with_neighbours(ctx, |_, _, _| false, |_, _, _| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DropRule, Faces, Interact, Material, Shape};

    fn registry() -> crate::registry::BlockRegistry {
        crate::registry::BlockRegistry::from_materials(vec![(
            std::path::PathBuf::from("test-fixture.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:stone".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )])
        .expect("fixture registry is valid")
    }

    fn zero_layer(_: &str) -> u32 {
        0
    }

    /// Issue #423 (§9.25): a top face's rise is the highest envelope row
    /// over the lattice columns it covers less its own row; the cover holds
    /// a copy of the corners of every top that rises and of nothing else,
    /// each corner the quad's own with the face's extent beside it; and
    /// building it leaves the mesh the main pass draws as the mesher made it.
    #[test]
    fn a_top_face_rises_to_the_highest_envelope_row_it_covers() {
        use crate::late_cover::{LateCover, WallLayers};
        let registry = registry();
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &zero_layer,
        };
        // A level-2-like lattice, cells 4 blocks wide, rows one block tall:
        // a 4 x 4 plain at row 2 (top faces at row 3) with one column a
        // step higher, so the greedy mesher merges the plain's tops into a
        // few wide quads around it.
        let (n, cell) = (4usize, 4i32);
        let ground = |x: usize, z: usize| if (x, z) == (2, 1) { 3 } else { 2 };
        let chunk = AnisoChunk::from_fn([n, 8, n], [cell, 1, cell], |x, y, z| {
            if y <= ground(x, z) {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        // Every column's envelope row, all different, some under the top;
        // its own top the face row over its ground.
        let rows: Vec<i16> = (0..n * n).map(|i| [2i16, 3, 4, 9, 5, 7][i % 6]).collect();
        let chunk = chunk.with_envelope(
            rows.iter()
                .enumerate()
                .map(|(i, &high)| ColumnRows {
                    top: ground(i % n, i / n) as i16 + 1,
                    high,
                    low: 1,
                })
                .collect(),
        );
        let envelope = chunk.envelope().expect("an envelope");
        assert_eq!((envelope.n, envelope.cell), (n as i32, cell));
        assert_eq!(
            (envelope.top(2, 1), envelope.top(0, 0), envelope.floor(3, 3)),
            (4, 3, 1),
            "the three rows, each where it was put"
        );
        let node = NodeChunk::Aniso(chunk);
        let built = node.build_mesh(&ctx);
        let cover = LateCover::of(&built, &envelope, &WallLayers::default());

        // What rises, worked out here from the mesher's quads: per top its
        // quad, its low corner, its extent (along z, along x) and its rise.
        let mut tops = 0;
        let mut want = Vec::new();
        for (q, quad) in built.quads().enumerate() {
            if quad[0].face() != crate::mesh::Face::PosY {
                continue;
            }
            tops += 1;
            let (x0, x1) = (
                quad.iter().map(|v| v.x()).min().unwrap(),
                quad.iter().map(|v| v.x()).max().unwrap(),
            );
            let (z0, z1) = (
                quad.iter().map(|v| v.z()).min().unwrap(),
                quad.iter().map(|v| v.z()).max().unwrap(),
            );
            let row = quad[0].y() as i32;
            let mut high = row;
            for z in (z0 / cell as u32)..(z1 / cell as u32) {
                for x in (x0 / cell as u32)..(x1 / cell as u32) {
                    high = high.max(rows[(z * n as u32 + x) as usize] as i32);
                }
            }
            if high > row {
                want.push((
                    q,
                    (x0, row as u32, z0),
                    (z1 - z0, x1 - x0),
                    (high - row) as u32,
                ));
            }
        }
        assert!(tops >= 3, "the plain merges around the step: {tops} tops");
        assert!(
            !want.is_empty() && want.len() < tops,
            "{} of {tops} tops rise: the fixture shows both",
            want.len()
        );

        // The cover is those tops, in the mesher's order, and nothing else.
        assert_eq!(cover.tops(), want.len(), "every top that rises, no other");
        assert_eq!(cover.indices.len(), want.len() * 6);
        assert_eq!(
            cover.max_rise(),
            want.iter().map(|w| w.3).max().unwrap(),
            "the most any top rises"
        );
        for (k, (copy, &(q, low, extent, rise))) in cover.vertices.chunks(4).zip(&want).enumerate()
        {
            let quad = built.quads().nth(q).unwrap();
            assert_eq!(copy[0].position(), low, "top {k}: its low corner first");
            assert_eq!(
                cover.indices[k * 6..k * 6 + 6],
                [0, 1, 2, 2, 3, 0].map(|i| (k * 4) as u32 + i)
            );
            for v in copy {
                assert_eq!(v.rise(), rise, "top {k} over {low:?}, {extent:?}");
                assert_eq!(v.extent(), extent, "top {k}: its extent at every corner");
                // Each copy is one of the quad's own corners: the one
                // standing where its side bits say, with that corner's
                // shade, texture and morph.
                let (x, y, z) = v.position();
                let (high_z, high_x) = v.high();
                assert_eq!(
                    (x, z),
                    (
                        low.0 + if high_x { extent.1 } else { 0 },
                        low.2 + if high_z { extent.0 } else { 0 }
                    ),
                    "top {k}: a corner stands on the side it says"
                );
                let own = quad
                    .iter()
                    .find(|c| (c.x(), c.y(), c.z()) == (x, y, z))
                    .expect("a corner of the quad");
                assert_eq!(
                    v.shading(),
                    (
                        own.ao(),
                        own.ao_width_log2(),
                        own.tex_layer(),
                        own.morph_level(),
                        own.morph_delta()
                    )
                );
            }
            let sides: std::collections::BTreeSet<_> = copy.iter().map(|v| v.high()).collect();
            assert_eq!(sides.len(), 4, "top {k}: its four corners, each once");
        }

        // The mesh the main pass draws is the mesher's, to the bit: the
        // cover is a copy, and building it writes nothing.
        let again = node.build_mesh(&ctx);
        assert_eq!(built.vertices, again.vertices);
        assert_eq!(built.indices, again.indices);
        assert_eq!(built.face_indices, again.face_indices);
    }

    /// Issue #423: a lattice with rows taller than a block, cut off at its
    /// columns' exact tops. Four columns of 8-block cells in two rows of four
    /// blocks, all solid as stored; their tops at block rows 5, 2, 7 and
    /// under the lattice. Each is drawn up to its top and no further -- the
    /// stored row that holds the top is cut, the one above it is gone, a
    /// column whose top is under the lattice is empty -- and the mesh is
    /// built on block rows, its top faces one above each top.
    #[test]
    fn a_lattice_cut_at_its_tops_is_drawn_up_to_them() {
        let registry = registry();
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &zero_layer,
        };
        let stored = AnisoChunk::from_fn([2, 2, 2], [8, 4, 8], |_, _, _| BlockId::STONE);
        assert_eq!(stored.mesh_dims(), [2, 2, 2], "uncut: drawn as stored");
        assert_eq!(stored.mesh_scale(), [8, 4, 8]);
        assert_eq!(stored.drawn(1, 1, 1), BlockId::STONE);

        // Per column `z * nx + x`.
        let tops = [5i16, 2, 7, -1];
        let cut = stored.clone().with_tops(tops.to_vec());
        assert_eq!(cut.mesh_dims(), [2, 8, 2], "block rows");
        assert_eq!(cut.mesh_scale(), [8, 1, 8]);
        assert_eq!(cut.dims(), [2, 2, 2], "stored as it was");
        for z in 0..2 {
            for x in 0..2 {
                let top = tops[z * 2 + x] as i32;
                for y in 0..8 {
                    let want = if y as i32 <= top {
                        BlockId::STONE
                    } else {
                        BlockId::AIR
                    };
                    assert_eq!(cut.drawn(x, y, z), want, "column ({x}, {z}), block row {y}");
                }
            }
        }

        // The mesh: each column's highest top face is one above its top.
        let mesh = cut.build_mesh(&ctx);
        for z in 0..2u32 {
            for x in 0..2u32 {
                let top = tops[(z * 2 + x) as usize] as i32;
                let highest = mesh
                    .vertices
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|q| q[0].face() == crate::Face::PosY)
                    .filter(|q| {
                        let inside = |f: fn(&crate::Vertex) -> u32, cell: u32| {
                            q.iter().map(f).min().unwrap() <= cell * 8
                                && q.iter().map(f).max().unwrap() >= (cell + 1) * 8
                        };
                        inside(|v| v.x(), x) && inside(|v| v.z(), z)
                    })
                    .map(|q| q[0].y() as i32)
                    .max();
                let want = (top >= 0).then_some(top + 1);
                assert_eq!(highest, want, "column ({x}, {z}): its top face");
            }
        }
        // And the stored lattice, uncut, draws every column to the full
        // eight blocks.
        let whole = stored.build_mesh(&ctx);
        assert!(whole
            .vertices
            .iter()
            .filter(|v| v.face() == crate::Face::PosY)
            .all(|v| v.y() == 8));
    }

    /// What stands on a cut column's ground shows from the row over its top, in the
    /// stored row that holds that top too, and nowhere over the column's own top. A
    /// ground that ends its stored row needs none of it.
    #[test]
    fn what_stands_on_a_cut_column_starts_over_its_ground() {
        let (wood, told) = (BlockId(7), BlockId(9));
        // Two columns of three rows of four blocks: stored ground under, wood over.
        let stored = AnisoChunk::from_fn([2, 3, 1], [8, 4, 8], |_, y, _| match y {
            0 => BlockId::STONE,
            _ => wood,
        });
        let cut = stored.clone().with_tops(vec![9, 9]);
        let stands = cut
            .clone()
            .with_stands(vec![(1, wood), (NO_STAND, BlockId::AIR)]);
        let greens = stands.with_others(|_, block| (block == wood).then_some(told));
        for (node, leaf) in [(&stands, wood), (&greens.expect("a wood"), told)] {
            for y in 0..12 {
                let want = match y {
                    0..=1 => BlockId::STONE,
                    2..=9 => leaf,
                    _ => BlockId::AIR,
                };
                assert_eq!(node.drawn(0, y, 0), want, "the column with a wood, row {y}");
            }
            assert_eq!(node.drawn(1, 3, 0), BlockId::STONE, "the column without");
        }
        assert_eq!(cut.clone().with_stands(vec![(3, wood); 2]), cut);
    }

    /// Issue #340: the water over a cut lattice's columns, to the block. Two
    /// columns of two rows of four blocks; ground up to block row 2 in both.
    /// The first holds water up to row 5, the second none. Above the
    /// ground's top the first is water through row 5 and air from 6 -- in
    /// the stored row that holds the top and in the one above it alike --
    /// and the second is air. Water is not solid, so the opaque mesh is the
    /// ground's (and this registry does not know the id, so there is no
    /// water mesh either: `the_water_over_a_cut_lattice_is_meshed_to_the_block`).
    #[test]
    fn water_stands_over_a_cut_column_to_the_block() {
        let water = BlockId(7);
        let stored = AnisoChunk::from_fn([2, 2, 1], [8, 4, 8], |_, _, _| BlockId::STONE);
        let dry = stored.clone().with_tops(vec![2, 2]);
        let wet = dry.clone().with_water(water, vec![5, NO_WATER]);
        for y in 0..8 {
            let ground = if y <= 2 { BlockId::STONE } else { BlockId::AIR };
            let over = if (3..=5).contains(&y) { water } else { ground };
            assert_eq!(wet.drawn(0, y, 0), over, "the wet column, block row {y}");
            assert_eq!(wet.drawn(1, y, 0), ground, "the dry column, block row {y}");
            assert_eq!(dry.drawn(0, y, 0), ground, "no water given, block row {y}");
        }
        let r = registry();
        let ctx = MeshContext {
            registry: &r,
            layer_of: &zero_layer,
        };
        assert_eq!(
            wet.build_mesh(&ctx).vertices,
            dry.build_mesh(&ctx).vertices,
            "water is not solid: the opaque mesh is the ground's"
        );
        // A lattice of nothing but water over tops under it is not empty.
        let sea = AnisoChunk::from_fn([1, 2, 1], [8, 4, 8], |_, _, _| BlockId::AIR)
            .with_tops(vec![-1])
            .with_water(water, vec![5]);
        assert!(!sea.is_empty());
        assert_eq!(sea.drawn(0, 5, 0), water);
        // And water tops that are all dry change nothing.
        assert_eq!(dry.clone().with_water(water, vec![NO_WATER; 2]), dry);
        // Water that draws no row of the lattice is no water (the review
        // of #507): it ends under the lattice (a node over the sea), or its
        // ground stands at or over the lattice's last row. Both draw nothing
        // but air and ground, so neither may make a node non-empty.
        let air = AnisoChunk::from_fn([1, 2, 1], [8, 4, 8], |_, _, _| BlockId::AIR);
        let under = air.clone().with_tops(vec![-9]).with_water(water, vec![-5]);
        assert!(under.is_empty(), "water ending under the node");
        assert_eq!(under, air.clone().with_tops(vec![-9]));
        let covered = dry.clone().with_water(water, vec![9, NO_WATER]);
        assert_eq!(
            covered.drawn(0, 7, 0),
            water,
            "water over the top, inside the lattice"
        );
        let over_top = stored
            .clone()
            .with_tops(vec![7, 7])
            .with_water(water, vec![12, NO_WATER]);
        assert_eq!(
            over_top,
            stored.clone().with_tops(vec![7, 7]),
            "ground to the last row: its water draws nothing here"
        );
    }

    #[test]
    fn an_aniso_chunk_round_trips_get_at_every_corner() {
        let dims = [16usize, 32, 16];
        let chunk = AnisoChunk::from_fn(dims, [2, 1, 2], |x, y, z| {
            if (x, y, z) == (0, 0, 0) || (x, y, z) == (15, 31, 15) {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        assert_eq!(chunk.get(0, 0, 0), BlockId::STONE);
        assert_eq!(chunk.get(15, 31, 15), BlockId::STONE);
        assert_eq!(chunk.get(1, 1, 1), BlockId::AIR);
        assert!(!chunk.is_empty());
    }

    #[test]
    fn an_empty_aniso_chunk_is_empty() {
        let chunk = AnisoChunk::from_fn([16, 32, 16], [2, 1, 2], |_, _, _| BlockId::AIR);
        assert!(chunk.is_empty());
    }

    /// A single solid cell meshes into exactly six faces, each at the extent
    /// its own axis's baked scale implies -- the same proof R1a's
    /// `a_non_cubic_lattice_scales_each_axis_independently` gives `greedy_mesh`
    /// directly, now through `AnisoChunk`'s own wrapper.
    #[test]
    fn aniso_chunk_bakes_its_own_per_axis_scale_into_positions() {
        let registry = registry();
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &zero_layer,
        };
        let dims = [4usize, 8, 4];
        let chunk = AnisoChunk::from_fn(dims, [2, 1, 2], |x, y, z| {
            if (x, y, z) == (1, 3, 1) {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let mesh = chunk.build_mesh(&ctx);
        assert_eq!(mesh.triangle_count(), 12, "6 unmerged faces, no skirts");
        let (mut min, mut max) = ([u32::MAX; 3], [0u32; 3]);
        for v in &mesh.vertices {
            for (k, c) in [v.x(), v.y(), v.z()].into_iter().enumerate() {
                min[k] = min[k].min(c);
                max[k] = max[k].max(c);
            }
        }
        assert_eq!((min, max), ([2, 3, 2], [4, 4, 4]));
    }

    #[test]
    fn node_chunk_dispatches_to_the_right_variant() {
        let registry = registry();
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &zero_layer,
        };
        let mut level0 = Chunk::from_fn(|_, _, _| BlockId::AIR);
        level0.set(5, 5, 5, BlockId::STONE);
        let uniform = NodeChunk::Uniform(level0);
        assert_eq!(uniform.dims(), [16, 16, 16]);
        assert_eq!(uniform.get(5, 5, 5), BlockId::STONE);
        assert!(!uniform.is_empty());
        assert_eq!(
            uniform
                .build_mesh_with_neighbours(&ctx, |_, _, _| false, |_, _, _| true)
                .triangle_count(),
            12
        );

        let aniso = NodeChunk::Aniso(AnisoChunk::from_fn([16, 32, 16], [2, 1, 2], |x, y, z| {
            if (x, y, z) == (5, 5, 5) {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        }));
        assert_eq!(aniso.dims(), [16, 32, 16]);
        assert_eq!(aniso.get(5, 5, 5), BlockId::STONE);
        assert!(!aniso.is_empty());
        assert_eq!(
            aniso
                .build_mesh_with_neighbours(&ctx, |_, _, _| false, |_, _, _| true)
                .triangle_count(),
            12
        );
    }

    /// Issue #341: the water over a cut lattice's columns is meshed where
    /// [`AnisoChunk::drawn`] says it stands, in blocks. Two columns of cells
    /// eight blocks wide, ground up to block row 2; the first holds water
    /// through row 5. Its surface is one face over the whole cell, one above
    /// the water's top block and lowered; toward the dry column it shows a
    /// side, the row that holds the surface apart from the rows under it;
    /// and the rest of the sea is beside it, so no face on the border.
    #[test]
    fn the_water_over_a_cut_lattice_is_meshed_to_the_block() {
        let material = |name: &str, solid: bool, pass| {
            (
                std::path::PathBuf::from(format!("{name}.ron")),
                Material {
                    pass,
                    name: name.to_string(),
                    solid,
                    faces: Faces::All("any".to_string()),
                    shapes: vec![Shape::Full],
                    drops: DropRule::SameName,
                    requires_tier: 0,
                    hardness: Some(1),
                    tool: None,
                    interact: Interact::None,
                    wood: crate::Wood::None,
                    sapling_of: None,
                    light: None,
                    emits: 0,
                },
            )
        };
        let registry = crate::registry::BlockRegistry::from_materials(vec![
            material("cubara:stone", true, crate::RenderPass::Opaque),
            material("cubara:water", false, crate::RenderPass::Water),
        ])
        .expect("fixture registry is valid");
        let water = registry.id_of("cubara:water").expect("water");
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &zero_layer,
        };
        let wet = AnisoChunk::from_fn([2, 2, 1], [8, 4, 8], |_, _, _| BlockId::STONE)
            .with_tops(vec![2, 2])
            .with_water(water, vec![5, NO_WATER]);
        let mesh = wet.build_mesh_morph(
            &ctx,
            |_, _, _| false,
            |_, _, _| true,
            |_, _, _| false,
            // (The same water beside it, and none higher.)
            |_, y, _| if y < 6 { Beside::Water } else { Beside::Open },
            None,
        );
        let span = |q: &[crate::Vertex], k: fn(&crate::Vertex) -> u32| {
            [
                q.iter().map(k).min().unwrap(),
                q.iter().map(k).max().unwrap(),
            ]
        };
        let mut quads: Vec<_> = mesh
            .water
            .vertices
            .chunks(4)
            .map(|q| {
                (
                    q[0].face(),
                    span(q, |v| v.x()),
                    span(q, |v| v.y()),
                    span(q, |v| v.z()),
                    q.iter().map(|v| v.drop_16ths()).max().unwrap(),
                )
            })
            .collect();
        quads.sort_by_key(|&(f, x, y, z, _)| (f as u32, x, y, z));
        let drop = crate::WATER_SURFACE_DROP_16THS;
        assert_eq!(
            quads,
            vec![
                (crate::Face::PosX, [8, 8], [3, 5], [0, 8], 0),
                (crate::Face::PosX, [8, 8], [5, 6], [0, 8], drop),
                (crate::Face::PosY, [0, 8], [6, 6], [0, 8], drop),
            ]
        );
        // The ground under it is drawn as it is with no water over it.
        let dry = AnisoChunk::from_fn([2, 2, 1], [8, 4, 8], |_, _, _| BlockId::STONE)
            .with_tops(vec![2, 2]);
        assert_eq!(mesh.opaque.vertices, dry.build_mesh(&ctx).vertices);
    }
}
