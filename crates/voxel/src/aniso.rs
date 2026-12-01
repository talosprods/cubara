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
use crate::mesh::{Envelope, Mesh};
use crate::storage::ChunkStorage;
use crate::voxel::{greedy_mesh_morph, Chunk, MeshContext, MorphColumns};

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
    /// Per column (`z * nx + x`), the node-local face row of the highest
    /// level-0 column under it ([`with_envelope`](Self::with_envelope)):
    /// what its top faces rise to when the node is drawn late (issue #423).
    /// `None` for a lattice made without one.
    envelope: Option<Box<[i16]>>,
}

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
        }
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
    /// `docs/PHASE3_ARCHITECTURE.md` §9.18): per column (`z * nx + x`), the
    /// node-local face row of the highest level-0 column under it -- the
    /// one above that column's top block. Worked out where the node's
    /// ground is ([`cubara_world::WorldGen::cell_envelope`]'s rule, over
    /// the columns its generation has read already), and read by the
    /// mesher's [`Mesh::bake_rises`](crate::Mesh::bake_rises) through
    /// [`envelope`](Self::envelope).
    pub fn with_envelope(mut self, rows: Vec<i16>) -> Self {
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
            rows: rows.iter().map(|&r| r as i32).collect(),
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
                if y as i32 > tops[z * self.dims[0] + x] as i32 {
                    BlockId::AIR
                } else {
                    self.get(x, y / self.scale[1] as usize, z)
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

    /// Whether the lattice has no solid cells, same contract as
    /// [`Chunk::is_empty`].
    pub fn is_empty(&self) -> bool {
        match &self.storage {
            ChunkStorage::Uniform(id) => *id == BlockId::AIR,
            ChunkStorage::Palette { .. } => {
                (0..Self::volume(self.dims)).all(|idx| self.storage.get(idx) == BlockId::AIR)
            }
        }
    }

    /// [`Chunk::block_at`]'s bounds handling, over the lattice the mesh is
    /// built on ([`mesh_dims`](Self::mesh_dims)).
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
        self.build_mesh_morph(ctx, occluded, may_be_solid, |_, _, _| false, None)
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours),
    /// with the distance morph baked in where `morph` is given (issue #380's
    /// study, [`MorphColumns`]). Only a lattice drawn on block rows can
    /// morph: `None` is used for any other.
    pub fn build_mesh_morph(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        morph: Option<&MorphColumns>,
    ) -> Mesh {
        let dims = self.mesh_dims().map(|n| n as i32);
        let scale = self.mesh_scale();
        greedy_mesh_morph(
            dims,
            scale,
            |x, y, z| self.block_at(x, y, z),
            occluded,
            may_be_solid,
            outside_solid,
            ctx,
            morph.filter(|_| scale[1] == 1),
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
        self.build_mesh_morph(ctx, occluded, may_be_solid, |_, _, _| false, None)
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours),
    /// with the distance morph baked in where `morph` is given (issue #380's
    /// study, [`MorphColumns`]).
    pub fn build_mesh_morph(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        morph: Option<&MorphColumns>,
    ) -> Mesh {
        match self {
            NodeChunk::Uniform(c) => {
                c.build_mesh_morph(ctx, occluded, may_be_solid, outside_solid, morph)
            }
            NodeChunk::Aniso(a) => {
                a.build_mesh_morph(ctx, occluded, may_be_solid, outside_solid, morph)
            }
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
                name: "cubara:stone".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                interact: Interact::None,
            },
        )])
        .expect("fixture registry is valid")
    }

    fn zero_layer(_: &str) -> u32 {
        0
    }

    /// Issue #423 (§9.18): a top face's rise is the highest envelope row
    /// over the lattice columns it covers less its own row, never below 0,
    /// and every corner of a top carries the face's extent while drawing its
    /// own tile coordinate as before; no other face rises.
    #[test]
    fn a_top_face_rises_to_the_highest_envelope_row_it_covers() {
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
        // Every column's envelope row, all different, some under the top.
        let rows: Vec<i16> = (0..n * n).map(|i| [2i16, 3, 4, 9, 5, 7][i % 6]).collect();
        let chunk = chunk.with_envelope(rows.clone());
        let envelope = chunk.envelope().expect("an envelope");
        assert_eq!((envelope.n, envelope.cell), (n as i32, cell));
        let node = NodeChunk::Aniso(chunk);
        let built = node.build_mesh(&ctx);
        let mut baked = node.build_mesh(&ctx);
        baked.bake_rises(&envelope);

        let mut tops = 0;
        for (q, (before, after)) in built
            .vertices
            .as_chunks::<4>()
            .0
            .iter()
            .zip(baked.vertices.as_chunks::<4>().0)
            .enumerate()
        {
            for (b, a) in before.iter().zip(after) {
                // Nothing but the rise and the tile fields moves, and every
                // corner keeps its own tile coordinate as drawn.
                assert_eq!(a.tile(), b.tile(), "quad {q}");
                assert_eq!(
                    (a.x(), a.y(), a.z(), a.face()),
                    (b.x(), b.y(), b.z(), b.face())
                );
                assert_eq!(a.parent(), b.parent());
            }
            if before[0].face() != crate::mesh::Face::PosY {
                assert!(after.iter().all(|v| v.rise() == 0), "quad {q}: not a top");
                continue;
            }
            tops += 1;
            let (x0, x1) = (
                after.iter().map(|v| v.x()).min().unwrap(),
                after.iter().map(|v| v.x()).max().unwrap(),
            );
            let (z0, z1) = (
                after.iter().map(|v| v.z()).min().unwrap(),
                after.iter().map(|v| v.z()).max().unwrap(),
            );
            let row = after[0].y() as i32;
            let mut high = row;
            for z in (z0 / cell as u32)..(z1 / cell as u32) {
                for x in (x0 / cell as u32)..(x1 / cell as u32) {
                    high = high.max(rows[(z * n as u32 + x) as usize] as i32);
                }
            }
            for v in after {
                assert_eq!(
                    v.rise() as i32,
                    high - row,
                    "quad {q} over x {x0}..{x1}, z {z0}..{z1}"
                );
                assert_eq!(
                    (v.u(), v.v()),
                    (z1 - z0, x1 - x0),
                    "quad {q}: its extent at every corner"
                );
            }
        }
        assert!(tops >= 3, "the plain merges around the step: {tops} tops");

        // The tops that rise come first in their run, which holds the same
        // quads as before: what the cover pass draws is every top that
        // rises and nothing else (`Mesh::rising_tops`).
        let k = crate::mesh::Face::DRAW_ORDER
            .iter()
            .position(|&f| f == crate::mesh::Face::PosY)
            .unwrap();
        let start: usize = baked.face_indices[..k].iter().map(|&n| n as usize).sum();
        let run = start..start + baked.face_indices[k] as usize;
        let rises = |q: &[u32]| baked.vertices[q[0] as usize].rise() > 0;
        let rising = baked.indices[run.clone()]
            .chunks(6)
            .filter(|q| rises(q))
            .count();
        assert!(
            rising > 0 && rising < tops,
            "{rising} of {tops} tops rise: the fixture shows both"
        );
        assert_eq!(
            baked.rising_tops(),
            Some((start as u32, (rising * 6) as u32)),
            "every top that rises, first in its run"
        );
        assert!(baked.indices[start..start + rising * 6]
            .chunks(6)
            .all(rises));
        let quads = |m: &crate::mesh::Mesh| {
            let mut q: Vec<Vec<u32>> = m.indices[run.clone()]
                .chunks(6)
                .map(<[u32]>::to_vec)
                .collect();
            q.sort();
            q
        };
        assert_eq!(quads(&baked), quads(&built), "the same tops, reordered");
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
}
