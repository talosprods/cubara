//! Shared node-geometry arena for GPU-driven rendering.
//!
//! Instead of one vertex/index buffer (and one draw call) per LOD node, every
//! resident node's geometry lives in a pair of large, pooled GPU buffers — a
//! vertex arena and an index arena — with per-node sub-allocations. A node is
//! one mesh, one arena allocation, one draw, covering `2^level` chunks per
//! axis (§6.1) — level 0 is exactly one chunk. Streaming churn (nodes
//! constantly loading/unloading) is absorbed by a first-fit, coalescing
//! [`SlabAllocator`] over each arena, so freed slots are reused.
//!
//! Per frame, the CPU frustum-culls the resident nodes, writes one
//! [`DrawIndexedIndirect`] entry per visible node into an indirect-args buffer,
//! and issues a single `multi_draw_indexed_indirect` — collapsing many draws
//! into one submit (see issue #27 / `PLAN.md` §10). Backends without
//! `MULTI_DRAW_INDIRECT` (checked via the spike, #26) fall back to a loop of
//! `draw_indexed` over the *same* shared buffers, so there is no second geometry
//! path to maintain.
//!
//! The per-node metadata this builds (AABB + geometry offsets) is exactly what
//! the follow-up compute cull (#28) consumes; only *who writes the draw list*
//! moves from CPU to GPU. No throwaway work.

use std::collections::BTreeMap;

use cubara_voxel::{build_mesh_bounded, Chunk, CoverVertex, LateCover, Mesh, MeshContext, Vertex};

use crate::anchor::{self, Anchor, NodeBox};
use crate::culling::{Aabb, Frustum};

/// An opaque, orderable, hashable key for one resident node's arena slot.
///
/// This crate never learns what a "node" or a "level" is (`ARCHITECTURE.md`
/// §1 -- the renderer's inputs are meshes, origins and a camera, nothing that
/// knows what a chunk is); `NodeId` carries no meaning of its own beyond being
/// a fixed, deterministic key, so residency tracking and the deterministic
/// draw order (issue #81) don't depend on request/completion order. Its shape
/// mirrors `cubara_world::node::NodeKey` on purpose, so a caller's conversion
/// from one to the other is a trivial field copy, not an encoding scheme --
/// but the two types share no code and this crate has no dependency on that
/// one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct NodeId {
    pub level: u32,
    pub pos: [i32; 3],
}

/// How many vertices and indices a [`ChunkArena`] can hold: what every
/// resident node's mesh has to fit in together. Past it
/// [`ChunkArena::insert`] refuses the node -- a hole in the world -- so the
/// caller works it out from the selection the arena has to hold (issue
/// #434; `cubara`'s `arena_capacity`), not from a number tried once. This
/// crate does not know what a selection is (Rule 3), so it only takes the
/// answer, and keeps the one rule that is about buffers: the floor and the
/// ceiling.
///
/// A vertex is 16 bytes (the colour morph, `docs/PHASE3_ARCHITECTURE.md`
/// §9.6; 12 in the packed format of #43), an index 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaCapacity {
    pub vertices: u32,
    pub indices: u32,
}

impl ArenaCapacity {
    /// The least an arena is ever made with: 1,000,000 vertices and
    /// 1,500,000 indices (a mesh of quads has six indices to four
    /// vertices). **Chosen, not derived**: room for the explicit-chunk
    /// scenes of the golden tests and a small world, so a tiny setting
    /// still has an arena a few edits cannot fill.
    pub const FLOOR: Self = Self {
        vertices: 1_000_000,
        indices: 1_500_000,
    };

    /// The most one buffer can be: wgpu's default `max_buffer_size`, 256
    /// MiB (`Limits::default()`, what both renderers ask the device for),
    /// in vertices and in indices. A capacity over it cannot be created,
    /// so a setting whose selection needs more is a defect to see at the
    /// settings test, not something to clamp quietly at start-up.
    pub const CEILING: Self = Self {
        vertices: (256 * 1024 * 1024 / std::mem::size_of::<Vertex>()) as u32,
        indices: (256 * 1024 * 1024 / std::mem::size_of::<u32>()) as u32,
    };

    /// `vertices` and `indices` asked for, raised to [`FLOOR`](Self::FLOOR)
    /// and held to [`CEILING`](Self::CEILING). Whether the ceiling cut
    /// anything is [`needs_more_than_a_buffer`](Self::needs_more_than_a_buffer).
    pub fn new(vertices: u64, indices: u64) -> Self {
        Self {
            vertices: vertices.clamp(Self::FLOOR.vertices as u64, Self::CEILING.vertices as u64)
                as u32,
            indices: indices.clamp(Self::FLOOR.indices as u64, Self::CEILING.indices as u64) as u32,
        }
    }

    /// Whether `vertices` and `indices` are more than one buffer can be.
    pub fn needs_more_than_a_buffer(vertices: u64, indices: u64) -> bool {
        vertices > Self::CEILING.vertices as u64 || indices > Self::CEILING.indices as u64
    }
}

/// Max nodes the indirect-args buffer can hold (upper bound on *visible*
/// nodes in one frame). Node-based streaming (§6.1) is what finally lets
/// this shrink: the tuned ring schedule (#109) measured 1,341 of 1,585
/// resident nodes visible at once from a wide-open orbit camera (~85% --
/// nearly everything resident can be visible from the right angle, so this
/// isn't sized as a small fraction of residency). 4,096 is ~2.5× headroom
/// over that -- matching #89's own ~2.6× precedent, just against the new,
/// far smaller peak -- down from 16,384 (a 4× reduction, ~0.23 MiB saved).
///
/// **Raised back to 16,384 for the vertical world.** #109 sized 4,096 against a
/// world three chunk-layers tall; once the streamed band follows the player
/// vertically the resident set is several times that, and 4,096 stops being
/// headroom and becomes a *truncation*. Exceeding it does not warn and does not
/// slow down -- it silently stops drawing nodes, which then measures as a
/// *higher* frame rate on a world with holes in it. A capacity constant whose
/// failure mode is "the benchmark looks better" is the worst kind, and it is why
/// this is sized for the world now streamed rather than the one #109 measured.
const MAX_DRAWS: u32 = 16_384;
/// Max simultaneously *resident* nodes with an origin slot -- a different
/// quantity from `MAX_DRAWS` (the per-frame visible-set cap, checked against
/// its own count rather than this one -- issue #390), though this bounds the
/// whole streamed set and is kept at the same 4× multiple over `MAX_DRAWS` #89
/// originally used (65,536 / 16,384 = 4), so a resident-count regression
/// still trips `ArenaUsage::exhausted`'s "nodes" warning well before ever
/// approaching this hard ceiling. Radius 64's tuned schedule measured
/// 1,585-1,613 resident nodes across four different world positions
/// (`BENCHMARKS.md` footnote 27) -- 16,384 leaves ~10× headroom, down from
/// 65,536 (a 4× reduction, ~0.75 MiB saved).
pub(crate) const MAX_NODES: u32 = 16_384;

/// A free-list index allocator over `0..MAX_NODES`, handing out the node
/// index each resident node uses to find its origin in the storage buffer.
/// The index is baked into every vertex of that node's mesh (`Vertex::
/// with_node_index`, [`insert`](ChunkArena::insert)) and read back by
/// `mesh.wgsl` from vertex data, not `@builtin(instance_index)` — see §5.3
/// for why neither instance-indexing mechanism survived every real backend.
/// Simpler than [`SlabAllocator`]: every unit is exactly one index, so
/// there's no coalescing to do.
pub(crate) struct NodeIndexAllocator {
    next: u32,
    free: Vec<u32>,
}

impl NodeIndexAllocator {
    pub(crate) fn new() -> Self {
        Self {
            next: 0,
            free: Vec::new(),
        }
    }

    /// How many indices have ever been handed out: every index in use is
    /// below it, so it is the prefix of an origins buffer a rebase rewrites.
    pub(crate) fn used(&self) -> u32 {
        self.next
    }

    pub(crate) fn alloc(&mut self) -> Option<u32> {
        if let Some(i) = self.free.pop() {
            return Some(i);
        }
        if self.next < MAX_NODES {
            let i = self.next;
            self.next += 1;
            Some(i)
        } else {
            None
        }
    }

    pub(crate) fn free(&mut self, index: u32) {
        self.free.push(index);
    }
}

/// Capacity headroom for the arena's four fixed-size resources — vertices,
/// indices, resident nodes and per-frame draws. `*_used` is a high-water mark
/// (vertices/indices) or a plain count (resident nodes; draws -- see
/// `visible_draws` below). This is the "requested vs available" figure issue
/// #89 asks for, so a full arena is a reported number rather than a silently
/// truncated frame.
///
/// Nodes and draws are **two different quantities, checked against two
/// different capacities** (issue #390, Windows audit render #3): a resident
/// node is a node with an arena slot at all, capped by `MAX_NODES`; a draw is
/// one entry [`ChunkArena::prepare`] wrote to the indirect-draw buffer for
/// *this frame's* visible set (a node can cost more than one draw -- see
/// `facing_runs`), capped by `MAX_DRAWS`. `resident_nodes` is an upper bound
/// on what a single frame's `visible_draws` could ever need (any resident
/// node could be visible at once), but it is not the same number, and
/// comparing it to `MAX_DRAWS` conflated the two -- it happened to read the
/// same today only because both constants are set to the same value.
#[derive(Clone, Copy, Debug)]
pub struct ArenaUsage {
    pub vertices_used: u32,
    pub vertices_capacity: u32,
    pub indices_used: u32,
    pub indices_capacity: u32,
    /// Nodes with an arena slot right now, against `MAX_NODES`
    /// (`nodes_capacity`).
    pub resident_nodes: u32,
    pub nodes_capacity: u32,
    /// Draws the last [`ChunkArena::prepare`] call wrote, against
    /// `MAX_DRAWS` (`max_draws`) -- zero if `prepare` has never run yet (e.g.
    /// right after loading a scene, before the first frame).
    pub visible_draws: u32,
    pub max_draws: u32,
    /// Inserts this arena refused for want of room, ever (issue #434), and
    /// how many different nodes they were for. Zero is the only right
    /// answer: each is a hole from a full arena, which is not a hole from
    /// loading.
    pub refused_inserts: u64,
    pub refused_nodes: u32,
}

impl ArenaUsage {
    /// Names of the resources at or over capacity — empty when the arena has
    /// headroom on all four.
    pub fn exhausted(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.vertices_used >= self.vertices_capacity {
            out.push("vertices");
        }
        if self.indices_used >= self.indices_capacity {
            out.push("indices");
        }
        if self.resident_nodes >= self.nodes_capacity {
            out.push("nodes");
        }
        if self.visible_draws >= self.max_draws {
            out.push("draws");
        }
        out
    }
}

/// One indirect draw command, matching the GPU's `DrawIndexedIndirect` layout
/// (5 tightly-packed 32-bit words). We define our own `Pod` mirror of
/// `wgpu::util::DrawIndexedIndirectArgs` so a whole visible-set slice can be
/// uploaded with a single `write_buffer`.
#[repr(C)]
#[derive(Copy, Clone, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

/// Where one node's geometry lives inside the shared arenas, plus its bounds
/// for culling. This is the per-node metadata the GPU compute cull (#28)
/// will read straight from a storage buffer.
#[derive(Clone, Copy)]
struct NodeSlot {
    /// First vertex of this node in the vertex arena (used as `base_vertex`).
    base_vertex: u32,
    vertex_len: u32,
    /// First index of this node in the index arena.
    first_index: u32,
    index_count: u32,
    /// Where the node stands: its integer origin and local bounds, from
    /// which `aabb` and the GPU origin are re-derived on a rebase
    /// (issue #379).
    place: NodeBox,
    /// The node's lattice scale (`node_origins.w`), kept to rewrite the
    /// origin entry on a rebase.
    scale: f32,
    /// The culling box, **relative to the arena's anchor** -- the space
    /// `view_proj` and the `Frustum` are in (issue #379 decision 5).
    aabb: Aabb,
    /// This node's slot in the node-origins storage buffer. Baked into every
    /// vertex of this node's mesh at insert time ([`Vertex::with_node_index`]),
    /// so `mesh.wgsl` reads it from vertex data rather than an instance index.
    node_index: u32,
    /// Indices per face direction, in [`Face`](cubara_voxel::Face) order
    /// ([`Mesh::group_by_face`](cubara_voxel::Mesh::group_by_face)), or `None`
    /// for a mesh that was not grouped and is always drawn whole.
    face_indices: Option<[u32; 6]>,
    /// How far below its place the node is drawn while a detail swap slides
    /// (issue #380, R6; [`crate::fade`]), in blocks, `<= 0`: added to its
    /// origin's `y` in the origins buffer, and to the bottom of its culling
    /// box. 0 for every node not sliding. Lives here, beside `place`, so a
    /// rebase rewrites the lifted origin rather than undoing the lift
    /// (`docs/PHASE3_ARCHITECTURE.md` §7, review finding S2).
    lift: f32,
    /// Where the node shows while a detail swap dissolves (issue #492;
    /// [`crate::dissolve`]): [`FULL`](crate::dissolve::FULL) for every node
    /// not dissolving, which [`ChunkArena::prepare`] draws with the frame's
    /// own pipeline.
    cover: [f32; 2],
    /// A lamp lights this node, or a block of it gives light: one of its
    /// corners carries lamp light (`docs/LIGHT.md` §6.4). Such a node is
    /// drawn by the lamp's pipeline, which adds that light to the corner's own;
    /// every other node by the frame's own, which does not know of lamps.
    lamp: bool,
    /// The cover pass's own copy of this node's rising tops (issue #423;
    /// [`cubara_voxel::LateCover`]): how many vertices and indices of it
    /// follow the node's own in the two buffers -- at `base_vertex +
    /// vertex_len` and `first_index + index_count`, one allocation with
    /// them -- which the main pass never draws. Both 0 for a node with
    /// nothing to cover, which the cover pass never draws.
    late_vertices: u32,
    late_indices: u32,
    /// The most any top face of this node rises when it is drawn late
    /// ([`cubara_voxel::LateCover::max_rise`]), in blocks: how far up its
    /// culling box grows while it is late.
    max_rise: u32,
}

impl NodeSlot {
    /// This slot's culling box against `anchor`: its place, grown down by
    /// its lift, so a node drawn below its place is never culled where it
    /// shows (nor a face of it dropped that could face the camera there --
    /// [`faces_facing`] is conservative over the whole box).
    fn culling_box(&self, anchor: Anchor) -> Aabb {
        let mut b = self.place.relative_to(anchor);
        b.min.y += self.lift.min(0.0);
        b
    }

    /// This slot's entry in the origins buffer against `anchor`: its
    /// origin, lowered by its lift, and its scale.
    fn origin_entry(&self, anchor: Anchor) -> [f32; 4] {
        let o = anchor::offset(self.place.origin(), anchor);
        [o.x, o.y + self.lift, o.z, self.scale]
    }
}

/// The floor of the node whose lifted origin is `lifted_y` (anchor-relative,
/// blocks): `mesh.wgsl`'s and `trees.wgsl`'s `node_floor` (`morph.wgsl`),
/// on the CPU. A node's floor is a multiple of 16 blocks from the anchor (a
/// node is 16 x 2^level blocks tall and stands on its own grid; the anchor
/// is a multiple of 4,096), and a sliding node is drawn at most
/// [`MAX_LIFT`](crate::fade::MAX_LIFT) = 8 blocks below it (exclusive), so
/// the nearest multiple of 16 is the floor, exactly -- what the morph's slab
/// is found from (`docs/PHASE3_ARCHITECTURE.md` §9.6.3): a lifted origin
/// read as the floor would put the node's vertices in the slab below
/// whenever its floor is a slab's (`a_lifted_nodes_slab_is_its_floors`).
/// Rounds a half to the even one, as WGSL's `round` does (never reached:
/// a half is a lift of exactly 8).
pub fn node_floor(lifted_y: f32) -> f32 {
    (lifted_y / 16.0).round_ties_even() * 16.0
}

/// Whether the node whose origin is `y` (anchor-relative, blocks) is drawn
/// below its place -- sliding in a detail swap: `mesh.wgsl`'s `node_lifted`
/// (`morph.wgsl`), on the CPU. A node at rest stands on its floor, a
/// multiple of 16 blocks and an exact `f32`, so this is true exactly while a
/// lift moves its origin (issue #380 amendment H: such a node loses every
/// depth tie, `LIFTED_DEPTH_SCALE`). A lift too small to change the
/// origin's `f32` reads as none -- and draws nothing but the node at its
/// place.
pub fn node_lifted(y: f32) -> bool {
    y != node_floor(y)
}

/// How far behind a face's plane the camera may be and still have the face
/// drawn. The planes are exact; the eye is recovered from the view-projection
/// matrix (`Frustum::eye`), good to about a thousandth of a block.
const FACING_MARGIN: f32 = 0.05;

/// Whether the distance morph may tilt a top face of a node bounded by
/// `aabb` this frame, with its level's morph `band` (`(start, end)` in
/// blocks of the metric; `None`: the level does not morph) measured from
/// `eye` (both relative to the same anchor).
///
/// **[`faces_facing`] assumes a face lies in its axis plane, and a morphing
/// top face does not.** Its corners move up by `delta * factor`, each at its
/// own factor, so where the factor changes across it -- inside the band --
/// it tilts: up away from the eye where it rises, by `delta / (end - start)`
/// a block, and seen from 100 blocks away a face tilted that much faces a
/// camera standing several blocks below it. The box test called the camera
/// under the node and dropped every top face: what showed there was the
/// riser behind, starting at the morphed top, with a line of sky between
/// (the 1-pixel cracks along block edges the acceptance tour found at the
/// cliff, 2026-11-27, `docs/PHASE3_ARCHITECTURE.md` §9.6.2).
///
/// A face tilts only if its corners' factors differ, which needs one of its
/// corners strictly inside the band by horizontal distance: the factor of a
/// corner is that of `max(horizontal, vertical)`, the vertical part is the
/// same at every corner of a top face, and a factor that is 0 or 1 at every
/// corner is the same at all four. So the test is the horizontal distances
/// of the box against the band -- conservative, and no second copy of the
/// metric's vertical rule (`cubara_world::morph::morph_metric`). Walls stay
/// in their planes (their corners move only up and down them) and never
/// turn over -- every corner of a wall's vertical edge has one factor, the
/// metric's vertical part being its slab's (#460: a wall whose foot ran
/// ahead of its top faced the eye from the side this box test drops, and
/// the gap it closed showed through) -- and the morph moves no bottom face,
/// so only the top faces need it.
pub fn morph_may_tilt(aabb: &Aabb, band: Option<(f32, f32)>, eye: glam::Vec3) -> bool {
    let Some((start, end)) = band else {
        return false;
    };
    let (lo, hi) = (aabb.min, aabb.max);
    let near = |e: f32, l: f32, h: f32| (l - e).max(e - h).max(0.0);
    let far = |e: f32, l: f32, h: f32| (e - l).abs().max((e - h).abs());
    let nearest = near(eye.x, lo.x, hi.x).hypot(near(eye.z, lo.z, hi.z));
    let farthest = far(eye.x, lo.x, hi.x).hypot(far(eye.z, lo.z, hi.z));
    nearest < end && farthest > start
}

/// [`faces_facing`] for a node the distance morph may move: its level's
/// `morph` band and the eye that band is measured from. A top face the
/// morph may tilt ([`morph_may_tilt`]) is drawn whatever the box says; the
/// GPU's back-face culling still drops it where it faces away.
pub fn faces_facing_morphed(
    aabb: &Aabb,
    eye: glam::Vec3,
    (band, morph_eye): (Option<(f32, f32)>, glam::Vec3),
) -> [bool; 6] {
    let mut facing = faces_facing(aabb, eye);
    if morph_may_tilt(aabb, band, morph_eye) {
        facing[cubara_voxel::Face::PosY as usize] = true;
    }
    facing
}

/// Which face directions of a node bounded by `aabb` can face a camera at
/// `eye`, in [`Face`](cubara_voxel::Face) order.
///
/// A `PosX` face on the plane `x = p` is seen only from `x > p`, from behind
/// it is back-face culled; and every face of the node lies within its box, so
/// if the camera is not past the box's low x, no `PosX` face of it can show.
/// About half of what a node draws points away from any one camera -- and
/// without this each of those vertices is still run through the vertex shader,
/// only for the triangle to be thrown away after.
pub fn faces_facing(aabb: &Aabb, eye: glam::Vec3) -> [bool; 6] {
    let (lo, hi) = (aabb.min, aabb.max);
    [
        eye.x > lo.x - FACING_MARGIN,
        eye.x < hi.x + FACING_MARGIN,
        eye.y > lo.y - FACING_MARGIN,
        eye.y < hi.y + FACING_MARGIN,
        eye.z > lo.z - FACING_MARGIN,
        eye.z < hi.z + FACING_MARGIN,
    ]
}

/// The draws for one grouped node: `counts` indices per direction, in
/// [`Face::DRAW_ORDER`](cubara_voxel::Face::DRAW_ORDER) from `first_index`,
/// and `facing` per direction in `Face` order ([`faces_facing`]). Adjacent
/// directions that are both drawn share one draw, handed to `emit` as
/// `(first_index, index_count)`. From outside the box that is at most two
/// draws, which is what `DRAW_ORDER` is for.
fn facing_runs(
    first_index: u32,
    counts: [u32; 6],
    facing: [bool; 6],
    mut emit: impl FnMut(u32, u32),
) {
    let mut start = first_index;
    let mut run: Option<(u32, u32)> = None;
    for (count, face) in counts.into_iter().zip(cubara_voxel::Face::DRAW_ORDER) {
        if count > 0 {
            if facing[face as usize] {
                run = Some(match run {
                    Some((first, n)) => (first, n + count),
                    None => (start, count),
                });
            } else if let Some((first, n)) = run.take() {
                emit(first, n);
            }
        }
        start += count;
    }
    if let Some((first, n)) = run {
        emit(first, n);
    }
}

/// First-fit free-list suballocator over a fixed capacity of fixed-size units
/// (vertices or indices). Free ranges are kept sorted and coalesced so repeated
/// load/unload churn doesn't permanently fragment the arena.
#[derive(Clone)]
pub(crate) struct SlabAllocator {
    capacity: u32,
    /// Sorted, non-overlapping, non-adjacent `(offset, len)` free ranges.
    free: Vec<(u32, u32)>,
    /// Highest unit ever handed out — a coarse fragmentation/occupancy gauge.
    high_water: u32,
}

impl SlabAllocator {
    pub(crate) fn new(capacity: u32) -> Self {
        Self {
            capacity,
            free: vec![(0, capacity)],
            high_water: 0,
        }
    }

    pub(crate) fn capacity(&self) -> u32 {
        self.capacity
    }

    /// One past the last unit in use: 0 for an empty arena, and never more
    /// than the capacity. What a single draw of everything in use has to
    /// cover (the water's, `water.rs`) -- unlike `high_water`, it comes back
    /// down when the last allocation is freed.
    pub(crate) fn used_end(&self) -> u32 {
        match self.free.last() {
            Some(&(off, len)) if off + len == self.capacity => off,
            _ => self.capacity,
        }
    }

    /// Reserve `n` contiguous units, returning the start offset, or `None` if no
    /// free range is large enough.
    pub(crate) fn alloc(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        for i in 0..self.free.len() {
            let (off, len) = self.free[i];
            if len >= n {
                if len == n {
                    self.free.remove(i);
                } else {
                    self.free[i] = (off + n, len - n);
                }
                self.high_water = self.high_water.max(off + n);
                return Some(off);
            }
        }
        None
    }

    /// Return `[off, off + n)` to the free list, coalescing with adjacent ranges.
    pub(crate) fn free(&mut self, off: u32, n: u32) {
        if n == 0 {
            return;
        }
        debug_assert!(off + n <= self.capacity, "freeing outside the arena");
        // Find the first free range that starts after `off`.
        let idx = self.free.partition_point(|&(o, _)| o < off);

        // Coalesce with the previous range if it ends exactly at `off`.
        if idx > 0 {
            let (poff, plen) = self.free[idx - 1];
            if poff + plen == off {
                let merged_len = plen + n;
                // Also bridge to the next range if now adjacent.
                if idx < self.free.len() && poff + merged_len == self.free[idx].0 {
                    let (_, nlen) = self.free.remove(idx);
                    self.free[idx - 1] = (poff, merged_len + nlen);
                } else {
                    self.free[idx - 1] = (poff, merged_len);
                }
                return;
            }
        }
        // Coalesce with the next range if `off + n` meets its start.
        if idx < self.free.len() && off + n == self.free[idx].0 {
            let (_, nlen) = self.free[idx];
            self.free[idx] = (off, n + nlen);
            return;
        }
        // No neighbour to merge with — insert a standalone range.
        self.free.insert(idx, (off, n));
    }
}

/// Every resident node's geometry in shared vertex/index buffers, drawn with one
/// indirect submit (or a `draw_indexed` loop on backends without MDI).
pub struct ChunkArena {
    /// The torches that stand in the resident nodes, which are not faces of
    /// theirs.
    torches: crate::torch::Torches,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    /// One `DrawIndexedIndirect` per visible node, rewritten each frame.
    indirect_buffer: wgpu::Buffer,
    /// One **anchor-relative** origin (plus scale in `.w`) per resident
    /// node, indexed by the `node_index` baked into each vertex -- what
    /// `mesh.wgsl` adds (and multiplies) into a packed vertex's node-local
    /// position (see [`build_node_mesh`]), and what `trees.wgsl` adds to a
    /// node-relative tree instance.
    origins_buffer: wgpu::Buffer,
    origins_bind_group: wgpu::BindGroup,
    /// The CPU copy of `origins_buffer`, every slot: a rebase (issue #379)
    /// rewrites the resident entries here and uploads the used prefix in
    /// one `write_buffer`, rather than one write per node.
    origins: Vec<[f32; 4]>,
    /// The render anchor (`crate::anchor`) every origin and `aabb` above is
    /// relative to.
    anchor: Anchor,

    vertices: SlabAllocator,
    indices: SlabAllocator,
    nodes: NodeIndexAllocator,
    slots: BTreeMap<NodeId, NodeSlot>,

    /// Whether the device supports `multi_draw_indexed_indirect`.
    multi_draw: bool,
    /// Per-frame scratch: the visible draw list built by [`prepare`](Self::prepare).
    visible: Vec<DrawIndexedIndirect>,
    /// What the last [`prepare`](Self::prepare) drew: nodes, triangles, and
    /// the draw-list entries themselves (`visible.len()` at the time --
    /// `visible` is reused and cleared next frame, so this is kept
    /// separately for [`usage`](Self::usage) to read back later; issue #390).
    visible_nodes: u32,
    visible_triangles: u64,
    visible_draws: u32,
    /// Per-insert scratch: this node's vertices with `node_index` stamped in.
    /// Reused across inserts so streaming churn doesn't allocate and free a
    /// whole mesh's worth of vertices per node ([`insert`](Self::insert)).
    stamped: Vec<Vertex>,
    /// True while we've already warned about the *current* exhaustion episode,
    /// so a full arena logs once rather than once per rejected node. Cleared
    /// by the next successful insert, so a later episode is reported again
    /// instead of being silently swallowed for the rest of the process.
    warned_full: bool,
    /// Inserts refused because the arena was full, over its whole life, and
    /// the nodes they were for (a refused node is retried every frame, so
    /// the first count says how long, the second how many holes): issue
    /// #434's "an overflow is counted, not just logged".
    refused: u64,
    refused_nodes: std::collections::BTreeSet<NodeId>,
    /// Each level's morph band and the eye its metric is measured from
    /// (anchor-relative), for [`morph_may_tilt`] in [`prepare`](Self::prepare):
    /// set every frame with the camera ([`set_morph`](Self::set_morph)).
    morph: [(Option<(f32, f32)>, glam::Vec3); 4],
    /// The origin slots [`set_lift`](Self::set_lift) changed since the last
    /// [`flush_lifts`](Self::flush_lifts): one bit a slot.
    lifted: LiftedSlots,

    /// One cover per origin slot (issue #492; [`crate::dissolve`]): read by
    /// `dissolve.wgsl` for the nodes drawn through it, and by
    /// `tree_dissolve.wgsl` for **every** tree in the frame while anything
    /// dissolves -- so a slot's entry is right for each node that holds one:
    /// written when a node takes it, and all of them once at the start.
    covers_buffer: wgpu::Buffer,
    covers_bind_group: wgpu::BindGroup,
    /// The CPU copy of `covers_buffer`, and the range of it changed since
    /// the last [`flush_covers`](Self::flush_covers), inclusive.
    covers: Vec<[f32; 2]>,
    covered: Option<(u32, u32)>,
    /// Per-frame scratch: the draws of the nodes in view that are
    /// dissolving, which [`prepare`](Self::prepare) puts after the others
    /// in `visible` and the indirect buffer.
    dissolving: Vec<DrawIndexedIndirect>,
    /// How many of `visible`'s draws, the last ones, are dissolving nodes'.
    dissolving_draws: u32,
    /// Per-frame scratch: the draws of the nodes in view that a lamp lights
    /// ([`NodeSlot::lamp`]), which [`prepare`](Self::prepare) puts between
    /// the others and the dissolving ones. Empty wherever no lamp is.
    lamps: Vec<DrawIndexedIndirect>,
    /// How many of `visible`'s draws, before the dissolving ones, are those.
    lamp_draws: u32,
    /// What a node's lateness is measured by ([`crate::late::LateBands`]):
    /// the morph the frame draws, as [`set_morph`](Self::set_morph) last
    /// had it, and the ring schedule's bands
    /// ([`set_late_bands`](Self::set_late_bands)), which say where a node
    /// should have split whatever the frame draws.
    late_bands: crate::late::LateBands,
    /// The cover pass (issue #423, [`crate::late`]): how many of `visible`'s
    /// draws, after the `visible_draws` of the main pass, are late nodes'
    /// covers -- listed by [`prepare`](Self::prepare) in the same indirect
    /// buffer. 0 at rest.
    late_cover_draws: u32,
    /// How late each node stands, by slot (`node_late` in `cover.wgsl` and
    /// `trees.wgsl`, the origins group's second binding): the CPU copy of
    /// `late_buffer`, and the slots the last [`prepare`](Self::prepare) set,
    /// which the next one puts back to 0. All 0 at rest, and then nothing
    /// is written.
    late: Vec<f32>,
    late_slots: Vec<u32>,
    late_buffer: wgpu::Buffer,
}

/// **The origin slots a lift changed** since the last flush (#380, #477):
/// one bit a slot of the origins buffer, and the range of words any is in,
/// so a flush looks at no word outside it. Slots are reused
/// last-in-first-out (`NodeIndexAllocator`), so after some streaming the
/// sliding nodes' slots are scattered, and the range between the lowest and
/// the highest -- what one write of it covers -- tends towards the whole
/// used prefix, up to [`MAX_NODES`] x 16 bytes, every frame of a slide.
#[derive(Clone, Debug)]
struct LiftedSlots {
    bits: Vec<u64>,
    /// The words of `bits` any set bit is in, inclusive.
    words: Option<(usize, usize)>,
}

/// What one [`ChunkArena::flush_lifts`] wrote (#477): the slots a slide
/// changed; the slots written -- those, and the unchanged slots of any gap
/// the flush closed ([`LIFT_MERGE_GAP`]); in how many writes; and the range
/// from the lowest changed slot to the highest, which one write of it
/// covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiftFlush {
    pub changed: u32,
    pub written: u32,
    pub writes: u32,
    pub span: u32,
}

impl LiftFlush {
    /// The bytes written: a slot's origin is a `vec4<f32>`.
    pub fn bytes(&self) -> u64 {
        u64::from(self.written) * 16
    }

    /// The bytes one write of the range covers.
    pub fn span_bytes(&self) -> u64 {
        u64::from(self.span) * 16
    }
}

/// Runs of changed slots no more than `gap` unchanged slots apart, written
/// as one (#477): the slots between are written again from the arena's
/// mirror, which changes nothing on the GPU, and the write they would have
/// split off is saved. `runs` lowest first, as [`LiftedSlots::take_runs`]
/// gives them; `u32::MAX` closes every gap, one write of the range.
fn merge_runs(runs: &[(u32, u32)], gap: u32) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(runs.len());
    for &(first, count) in runs {
        match out.last_mut() {
            Some((f, n)) if first - (*f + *n) <= gap => *n = first + count - *f,
            _ => out.push((first, count)),
        }
    }
    out
}

/// **How many unchanged slots a flush writes again to save a write**
/// ([`merge_runs`], #477): runs of sliding slots at most this far apart go
/// up in one `write_buffer`. wgpu makes a staging buffer for every write,
/// so a write costs something of its own besides its bytes: on the M3, 2.3
/// to 5.7 us a write, and a slot's 16 bytes about 1.7 ns
/// (`lift_flush_cost_report`), so closing a gap is the cheaper up to some
/// 1,400 to 3,400 slots. Scattered as the low flight's slides are -- 31
/// sliding slots over 1,400 at p50, 115 over 1,790 at p99 -- that is one
/// write a frame, 0.013 ms, where a write a run took 0.072 and 0.258 ms;
/// with 2,000 sliding over every slot (#380's budget case), 0.037 ms
/// against 4.97. **Chosen, not derived**: a power of two under the
/// break-even, so that slides in clusters further apart than that -- where
/// one write of the range would be mostly unchanged slots -- are written
/// apart.
pub const LIFT_MERGE_GAP: u32 = 1_024;

impl LiftedSlots {
    fn new() -> Self {
        Self {
            bits: vec![0; (MAX_NODES as usize).div_ceil(64)],
            words: None,
        }
    }

    fn set(&mut self, slot: u32) {
        let w = slot as usize / 64;
        self.bits[w] |= 1 << (slot % 64);
        self.words = Some(match self.words {
            Some((lo, hi)) => (lo.min(w), hi.max(w)),
            None => (w, w),
        });
    }

    fn clear(&mut self) {
        if let Some((lo, hi)) = self.words.take() {
            self.bits[lo..=hi].fill(0);
        }
    }

    /// Every run of adjacent set slots, `(first, count)`, lowest first; all
    /// cleared.
    fn take_runs(&mut self) -> Vec<(u32, u32)> {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let Some((lo, hi)) = self.words.take() else {
            return runs;
        };
        for w in lo..=hi {
            let mut word = std::mem::take(&mut self.bits[w]);
            while word != 0 {
                let start = word.trailing_zeros();
                let len = (word >> start).trailing_ones();
                let first = (w * 64) as u32 + start;
                match runs.last_mut() {
                    Some((f, n)) if *f + *n == first => *n += len,
                    _ => runs.push((first, len)),
                }
                word &= if start + len >= 64 {
                    0
                } else {
                    !((1u64 << (start + len)) - 1)
                };
            }
        }
        runs
    }
}

impl ChunkArena {
    /// How many nodes can be resident at once, whatever the vertex capacity:
    /// every node has one of this many origin slots. An insert past it is
    /// refused (and counted) like one past the vertices.
    pub const NODES_CAPACITY: u32 = MAX_NODES;

    /// How many vertices and indices this arena was made to hold.
    pub fn capacity(&self) -> ArenaCapacity {
        ArenaCapacity {
            vertices: self.vertices.capacity(),
            indices: self.indices.capacity(),
        }
    }

    /// Create the arena and its GPU buffers. `multi_draw` selects the fast indirect
    /// path; when false, drawing falls back to a per-chunk `draw_indexed` loop over
    /// the same shared buffers. `anchor` is the render anchor the first
    /// nodes are placed against ([`rebase`](Self::rebase) moves it later).
    pub fn new(
        device: &wgpu::Device,
        multi_draw: bool,
        anchor: Anchor,
        capacity: ArenaCapacity,
    ) -> Self {
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-vertices"),
            size: capacity.vertices as u64 * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-indices"),
            size: capacity.indices as u64 * std::mem::size_of::<u32>() as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let indirect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-indirect"),
            size: MAX_DRAWS as u64 * std::mem::size_of::<DrawIndexedIndirect>() as u64,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // vec4 (16 bytes) per node: storage buffers want their elements
        // aligned to 16 bytes anyway, and it leaves a spare float per entry
        // (unused today) rather than fighting alignment padding.
        let origins_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-node-origins"),
            size: MAX_NODES as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // How late each node stands (issue #423, `crate::late`): one `f32` a
        // slot, zeroed at creation, so a node never written stands at rest.
        let late_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-node-late"),
            size: MAX_NODES as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let origins_bgl = crate::render::origins_bind_group_layout(device);
        let origins_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("chunk-arena-node-origins-bind-group"),
            layout: &origins_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: origins_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: late_buffer.as_entire_binding(),
                },
            ],
        });
        // A vec2 per node (issue #492): 128 KiB, written only while a swap
        // dissolves. One read-only storage buffer the vertex stage reads
        // (`covers_bind_group_layout`).
        let covers_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-arena-node-covers"),
            size: MAX_NODES as u64 * 8,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let covers_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("chunk-arena-node-covers-bind-group"),
            layout: &crate::render::covers_bind_group_layout(device),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: covers_buffer.as_entire_binding(),
            }],
        });

        Self {
            vertex_buffer,
            index_buffer,
            indirect_buffer,
            origins_buffer,
            origins_bind_group,
            origins: vec![[0.0; 4]; MAX_NODES as usize],
            anchor,
            vertices: SlabAllocator::new(capacity.vertices),
            indices: SlabAllocator::new(capacity.indices),
            nodes: NodeIndexAllocator::new(),
            slots: BTreeMap::new(),
            multi_draw,
            visible: Vec::new(),
            visible_nodes: 0,
            visible_triangles: 0,
            visible_draws: 0,
            stamped: Vec::new(),
            warned_full: false,
            refused: 0,
            refused_nodes: std::collections::BTreeSet::new(),
            morph: [(None, glam::Vec3::ZERO); 4],
            lifted: LiftedSlots::new(),
            covers_buffer,
            covers_bind_group,
            covers: vec![crate::dissolve::FULL; MAX_NODES as usize],
            covered: Some((0, MAX_NODES - 1)),
            dissolving: Vec::new(),
            torches: Default::default(),
            dissolving_draws: 0,
            lamps: Vec::new(),
            lamp_draws: 0,
            late_bands: crate::late::LateBands::OFF,
            late_cover_draws: 0,
            late: vec![0.0; MAX_NODES as usize],
            late_slots: Vec::new(),
            late_buffer,
        }
    }

    /// The distance morph [`prepare`](Self::prepare) culls for: each level's
    /// band (`params`) and the eye it is measured from (`eyes`, relative to
    /// this arena's anchor) -- what the frame draws with, so a top face the
    /// morph tilts toward the camera is not culled ([`morph_may_tilt`]).
    pub fn set_morph(&mut self, params: &crate::render::MorphParams, eyes: [glam::Vec3; 4]) {
        for (level, slot) in self.morph.iter_mut().enumerate() {
            *slot = (params.bands[level], eyes[level]);
        }
        self.late_bands.drawn = *params;
    }

    /// **The ring schedule's bands, for lateness** (issue #423, the review
    /// of 2026-12-09): where each level's band ends is where the selection
    /// splits the next coarser node, and that is so whatever the frame
    /// draws. Under `--transition dither` and `--no-morph` the frame draws
    /// no morph ([`set_morph`](Self::set_morph) is left off), and a node
    /// inside its finer level's band is late all the same -- wholly, since
    /// the finer level stands at its own heights there
    /// ([`crate::late::late_rise`]). It moves no vertex and turns no morph
    /// on: only [`prepare`](Self::prepare)'s pick of the late nodes reads
    /// it. Off until handed in, and then lateness goes by the drawn morph
    /// alone.
    pub fn set_late_bands(&mut self, schedule: &crate::render::MorphParams) {
        self.late_bands.schedule = *schedule;
    }

    /// Make the arena over with `capacity`, empty: new buffers, nothing
    /// resident, the render anchor and the count of refused inserts kept.
    /// What a change of settings does (issue #434): the capacity follows
    /// from the selection, and a different selection is a different size.
    /// The resident nodes are gone -- their meshes are not kept CPU-side --
    /// so whoever changed the setting streams them in again.
    pub fn reset_with_capacity(&mut self, device: &wgpu::Device, capacity: ArenaCapacity) {
        let mut fresh = Self::new(device, self.multi_draw, self.anchor, capacity);
        fresh.refused = self.refused;
        fresh.refused_nodes = std::mem::take(&mut self.refused_nodes);
        *self = fresh;
    }

    /// The bind group for `@group(1)` in `mesh.wgsl` -- the node-origins
    /// storage buffer this arena's resident chunks are indexed into.
    pub fn origins_bind_group(&self) -> &wgpu::BindGroup {
        &self.origins_bind_group
    }

    /// The bind group for `@group(3)` in `dissolve.wgsl`: every node's
    /// cover, by the slot its origin is read by (issue #492).
    pub fn covers_bind_group(&self) -> &wgpu::BindGroup {
        &self.covers_bind_group
    }

    /// The render anchor every origin and culling box here is relative to.
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Re-express every resident node against `anchor` (issue #379
    /// decision 2): one `vec4` per node in the CPU copy of the origins, one
    /// `write_buffer` of the used prefix, and the culling boxes. Nothing
    /// per vertex, nothing per tree instance. A no-op for the anchor the
    /// arena already has.
    ///
    /// **`origins` is the truth for `origins_buffer`.** This rewrites every
    /// resident entry from `NodeSlot`, lift included: #380's R6 slide
    /// lowers `node_origins[i].y` by up to a cell, and that lift lives in
    /// `NodeSlot` and reaches the buffer only through
    /// [`set_lift`](Self::set_lift), [`insert`](Self::insert) and this
    /// (`docs/PHASE3_ARCHITECTURE.md` §7, S2) -- a `write_buffer` into
    /// `origins_buffer` from outside would be silently undone by the next
    /// rebase and leave the mirror stale.
    pub fn rebase(&mut self, queue: &wgpu::Queue, anchor: Anchor) {
        if anchor == self.anchor {
            return;
        }
        self.anchor = anchor;
        for slot in self.slots.values_mut() {
            slot.aabb = slot.culling_box(anchor);
            self.origins[slot.node_index as usize] = slot.origin_entry(anchor);
        }
        // The used prefix goes up whole below, lifts and all.
        self.lifted.clear();
        // Every slot ever handed out, in one write; an empty arena writes
        // zero bytes, which wgpu ignores.
        let used = self.nodes.next as usize;
        queue.write_buffer(
            &self.origins_buffer,
            0,
            bytemuck::cast_slice(&self.origins[..used]),
        );
    }

    /// Mesh `chunk` (placed at `origin`, one lattice cell = `scale` world
    /// units) and upload it — the synchronous path used by the headless
    /// bench/screenshot/golden tests and by [`render_chunks`](crate::headless::render_chunks)'s
    /// explicit-chunk scenes. The live renderer instead meshes off-thread
    /// (`cubara_world::mesh::MeshPool`) and calls [`insert`](Self::insert)
    /// with the result directly. No-op if `id` is already resident or the
    /// chunk produced no geometry.
    pub fn upload_node(
        &mut self,
        queue: &wgpu::Queue,
        id: NodeId,
        origin: [i32; 3],
        scale: f32,
        chunk: &Chunk,
        ctx: &MeshContext,
    ) -> bool {
        match build_mesh_bounded(chunk, ctx, scale) {
            Some((mesh, local_aabb)) => self.insert(queue, id, origin, scale, &mesh, local_aabb),
            None => false,
        }
    }

    /// Sub-allocate an already-built node-local `mesh` (with its precomputed
    /// bounds `local_aabb`, **relative to `origin`**) into the shared arenas
    /// and upload it, plus a node-origins slot recording `origin`/`scale`
    /// for the vertex shader to add/multiply back (§5.2 -- vertices
    /// themselves stay node-local). The origin is a block position, an
    /// integer: it is what the trees (`TreeArena::insert`) and the render
    /// anchor (issue #379) subtract from, and an integer subtraction is
    /// exact where a float one is not; the bounds being local is what keeps
    /// an absolute `f32` position out of this crate altogether. No-op if
    /// `id` is already resident. Returns whether the geometry was added.
    /// This is the GPU-side step, kept separate from meshing so the latter
    /// can run on a worker thread or in a different crate entirely
    /// (`cubara_world::mesh`, since #110) -- `pub`, not `pub(crate)`, because
    /// "already-meshed data in, uploaded, here" is exactly that boundary.
    pub fn insert(
        &mut self,
        queue: &wgpu::Queue,
        id: NodeId,
        origin: [i32; 3],
        scale: f32,
        mesh: &Mesh,
        local_aabb: Aabb,
    ) -> bool {
        self.insert_covered(
            queue,
            id,
            origin,
            scale,
            mesh,
            &LateCover::default(),
            local_aabb,
        )
    }

    /// [`insert`](Self::insert), with the node's **late cover** (issue #423;
    /// [`cubara_voxel::LateCover`]): the cover pass's own copy of the
    /// corners of its tops that rise, 88 bytes a top, uploaded behind the
    /// node's own vertices and indices in the same allocation -- so a node
    /// and its cover come and go together, and the arena's usage counts
    /// both. The main pass draws none of it (its draws end at the node's
    /// own indices); the cover pass draws nothing else
    /// ([`encode_late_covers`](Self::encode_late_covers)). An empty cover is
    /// [`insert`](Self::insert) exactly: not a byte more.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_covered(
        &mut self,
        queue: &wgpu::Queue,
        id: NodeId,
        origin: [i32; 3],
        scale: f32,
        mesh: &Mesh,
        late_cover: &LateCover,
        local_aabb: Aabb,
    ) -> bool {
        if self.slots.contains_key(&id) {
            return false;
        }
        let late_vertices = late_cover.vertices.len() as u32;
        let late_indices = late_cover.indices.len() as u32;
        // What is allocated: the node's own and its cover's, as one run.
        let own_vertices = mesh.vertices.len() as u32;
        let own_indices = mesh.indices.len() as u32;
        let vertex_len = own_vertices + late_vertices;
        let index_count = own_indices + late_indices;

        // Attempt all three up front and name every result, so a partial
        // failure below can free exactly what *did* succeed rather than
        // guessing -- re-calling `alloc` in the failure branch would hand
        // back a fresh (different) offset, not the one that leaked.
        let base_vertex = self.vertices.alloc(vertex_len);
        let first_index = self.indices.alloc(index_count);
        let node_index = self.nodes.alloc();

        let (Some(base_vertex), Some(first_index), Some(node_index)) =
            (base_vertex, first_index, node_index)
        else {
            if let Some(v) = base_vertex {
                self.vertices.free(v, vertex_len);
            }
            if let Some(i) = first_index {
                self.indices.free(i, index_count);
            }
            if let Some(n) = node_index {
                self.nodes.free(n);
            }
            self.refused += 1;
            self.refused_nodes.insert(id);
            if !self.warned_full {
                log::warn!(
                    "chunk arena full (v {}/{}, i {}/{}, nodes {}/{}) — skipping chunks; \
                     the capacity does not follow from the selection",
                    self.vertices.high_water,
                    self.vertices.capacity,
                    self.indices.high_water,
                    self.indices.capacity,
                    self.nodes.next,
                    MAX_NODES,
                );
                self.warned_full = true;
            }
            return false;
        };

        // `node_index` is only known now (the mesh was built off-thread, before
        // this node had an arena slot), so stamp it into every vertex here
        // rather than baking it into the mesh's own output. Into a reused
        // buffer: streaming churn calls this for every node that arrives, and
        // a fresh `Vec` per call would allocate, copy and free a whole mesh's
        // vertices each time, for a value that is one field wide.
        self.stamped.clear();
        // Whether a lamp lights it, seen in the same pass: a corner with lamp
        // light, a glowing face's among them.
        let mut lamp = false;
        self.stamped.extend(mesh.vertices.iter().map(|v| {
            lamp |= v.block_light() > 0;
            v.with_node_index(node_index)
        }));
        // The cover's corners behind them, stamped with the same slot: 16
        // bytes each as a `Vertex` is, read by `cover.wgsl` alone.
        self.stamped.extend(
            late_cover
                .vertices
                .iter()
                .map(|v| bytemuck::cast::<CoverVertex, Vertex>(v.with_node_index(node_index))),
        );
        queue.write_buffer(
            &self.vertex_buffer,
            base_vertex as u64 * std::mem::size_of::<Vertex>() as u64,
            bytemuck::cast_slice(&self.stamped),
        );
        queue.write_buffer(
            &self.index_buffer,
            first_index as u64 * std::mem::size_of::<u32>() as u64,
            bytemuck::cast_slice(&mesh.indices),
        );
        if late_indices > 0 {
            queue.write_buffer(
                &self.index_buffer,
                (first_index + own_indices) as u64 * std::mem::size_of::<u32>() as u64,
                bytemuck::cast_slice(&late_cover.indices),
            );
        }
        // `.w` carries the node's scale (world units per lattice step, §5.2/
        // §5.3): 1.0 at level 0, exactly matching every chunk's implicit
        // scale before nodes existed; `mesh.wgsl` multiplies it into the
        // local position before adding the origin. `.xyz` is the origin
        // relative to the render anchor (issue #379): an exact integer
        // subtraction, then a small number the GPU's `f32` holds exactly.
        let place = NodeBox::new(origin, local_aabb);
        let o = anchor::offset(origin, self.anchor);
        self.torches.set(id, origin, &mesh.torches);
        // Drawn everywhere, whatever the last node of this slot was: while a swap
        // dissolves, every tree in the frame reads its node's cover.
        self.write_cover(node_index, crate::dissolve::FULL);
        // Placed at its place: a slide lowers it with `set_lift`.
        self.origins[node_index as usize] = [o.x, o.y, o.z, scale];
        queue.write_buffer(
            &self.origins_buffer,
            node_index as u64 * 16,
            bytemuck::bytes_of(&self.origins[node_index as usize]),
        );

        // The arena took a node, so whatever episode of exhaustion the latch
        // was suppressing is over; arm it again for the next one.
        self.warned_full = false;
        self.slots.insert(
            id,
            NodeSlot {
                base_vertex,
                vertex_len: own_vertices,
                first_index,
                index_count: own_indices,
                aabb: place.relative_to(self.anchor),
                place,
                scale,
                node_index,
                face_indices: mesh.is_grouped_by_face().then_some(mesh.face_indices),
                lift: 0.0,
                cover: crate::dissolve::FULL,
                lamp,
                late_vertices,
                late_indices,
                max_rise: late_cover.max_rise(),
            },
        );
        true
    }

    /// Draw `id` `lift` blocks below its place (`<= 0`, over `-MAX_LIFT`;
    /// issue #380, R6): its origin's `y` in the CPU copy of the origins and
    /// its culling box. The buffer catches up in one write per frame,
    /// [`flush_lifts`](Self::flush_lifts). A no-op for a node not resident.
    pub fn set_lift(&mut self, id: NodeId, lift: f32) {
        let Some(slot) = self.slots.get_mut(&id) else {
            return;
        };
        debug_assert!(
            lift <= 0.0 && lift > -crate::fade::MAX_LIFT,
            "a lift of {lift} blocks: the shaders find a node's floor only under MAX_LIFT"
        );
        slot.lift = lift;
        slot.aabb = slot.culling_box(self.anchor);
        let i = slot.node_index;
        self.origins[i as usize] = slot.origin_entry(self.anchor);
        self.lifted.set(i);
    }

    /// Where `id` is drawn now, in blocks below its place (0 for a node not
    /// sliding, or not resident).
    pub fn lift(&self, id: NodeId) -> f32 {
        self.slots.get(&id).map_or(0.0, |slot| slot.lift)
    }

    /// `id`'s entry in the CPU copy of the origins buffer and its culling
    /// box, if resident: what a test of the lift reads (#380).
    #[cfg(test)]
    pub(crate) fn origin_and_box(&self, id: NodeId) -> Option<([f32; 4], Aabb)> {
        let slot = self.slots.get(&id)?;
        Some((self.origins[slot.node_index as usize], slot.aabb))
    }

    /// Upload the origins [`set_lift`](Self::set_lift) changed since the last
    /// call, from the arena's own mirror (#380), runs of changed slots no
    /// more than [`LIFT_MERGE_GAP`] apart in one `write_buffer` (#477).
    /// Nothing when none changed. Returns what it wrote.
    pub fn flush_lifts(&mut self, queue: &wgpu::Queue) -> LiftFlush {
        self.flush_lifts_merging(queue, LIFT_MERGE_GAP)
    }

    /// [`flush_lifts`](Self::flush_lifts) closing gaps of up to `gap`
    /// unchanged slots ([`merge_runs`]): 0 writes each run of adjacent
    /// changed slots alone, `u32::MAX` the whole range in one write. The
    /// game's is [`LIFT_MERGE_GAP`]; another is a measurement's
    /// (`lift_flush_cost_report`).
    pub fn flush_lifts_merging(&mut self, queue: &wgpu::Queue, gap: u32) -> LiftFlush {
        let runs = self.lifted.take_runs();
        let mut out = LiftFlush::default();
        if let (Some(first), Some(last)) = (runs.first(), runs.last()) {
            out.span = last.0 + last.1 - first.0;
        }
        out.changed = runs.iter().map(|&(_, count)| count).sum();
        for (first, count) in merge_runs(&runs, gap) {
            let written = &self.origins[first as usize..(first + count) as usize];
            queue.write_buffer(
                &self.origins_buffer,
                u64::from(first) * 16,
                bytemuck::cast_slice(written),
            );
            // What was handed to the write, not what was meant to be.
            out.written += written.len() as u32;
            out.writes += 1;
        }
        out
    }

    /// Show `id` where `cover` says (issue #492; [`crate::dissolve`]):
    /// [`FULL`](crate::dissolve::FULL) is a node drawn everywhere, by the
    /// frame's own pipeline; any other is drawn by the dissolve's. The
    /// buffer catches up in one write per frame,
    /// [`flush_covers`](Self::flush_covers). A no-op for a node not
    /// resident.
    pub fn set_cover(&mut self, id: NodeId, cover: [f32; 2]) {
        let Some(slot) = self.slots.get_mut(&id) else {
            return;
        };
        slot.cover = cover;
        let i = slot.node_index;
        self.write_cover(i, cover);
    }

    /// Slot `i`'s cover, for the next [`flush_covers`](Self::flush_covers); nothing
    /// if it is that already.
    fn write_cover(&mut self, i: u32, cover: [f32; 2]) {
        if self.covers[i as usize] == cover {
            return;
        }
        self.covers[i as usize] = cover;
        self.covered = Some(match self.covered {
            Some((lo, hi)) => (lo.min(i), hi.max(i)),
            None => (i, i),
        });
    }

    /// Where `id` shows now ([`FULL`](crate::dissolve::FULL) for a node not
    /// dissolving, or not resident).
    pub fn cover(&self, id: NodeId) -> [f32; 2] {
        self.slots
            .get(&id)
            .map_or(crate::dissolve::FULL, |slot| slot.cover)
    }

    /// Upload the covers [`set_cover`](Self::set_cover) changed since the
    /// last call, in one `write_buffer` of the range they span. Nothing
    /// when none changed -- every frame in which nothing dissolves.
    pub fn flush_covers(&mut self, queue: &wgpu::Queue) {
        let Some((lo, hi)) = self.covered.take() else {
            return;
        };
        queue.write_buffer(
            &self.covers_buffer,
            lo as u64 * 8,
            bytemuck::cast_slice(&self.covers[lo as usize..=hi as usize]),
        );
    }

    /// Free a node's slots back to the arenas, returning the bounds it was
    /// drawn with -- **relative to the arena's anchor**, the space
    /// `view_proj` is in (issue #379), so a caller projecting them uses the
    /// renderer's anchor (`--bench flight`'s pops). `None`, and a no-op, if
    /// not resident.
    pub fn remove(&mut self, id: NodeId) -> Option<Aabb> {
        self.torches.remove(id);
        let slot = self.slots.remove(&id)?;
        // The node's own and its late cover's: one allocation (`insert_covered`).
        self.vertices
            .free(slot.base_vertex, slot.vertex_len + slot.late_vertices);
        self.indices
            .free(slot.first_index, slot.index_count + slot.late_indices);
        self.nodes.free(slot.node_index);
        // A slot freed while its node stood late is not left late for the
        // node that takes it next: the next `prepare` writes its 0.
        Some(slot.aabb)
    }

    /// Free every node.
    pub fn clear(&mut self) {
        let ids: Vec<NodeId> = self.slots.keys().copied().collect();
        for id in ids {
            self.remove(id);
        }
        self.torches.clear();
    }

    /// The torches that stand in node `id` ([`Mesh::torches`]), whose low corner
    /// is the block `origin`, from now on. [`insert`](Self::insert) does it for a
    /// node with faces; this is for one that has nothing else, which has no slot
    /// here.
    pub(crate) fn stand_torches(
        &mut self,
        id: NodeId,
        origin: [i32; 3],
        torches: &[cubara_voxel::Torch],
    ) {
        self.torches.set(id, origin, torches);
    }

    /// The part of `block` that the torch in it fills, if one stands there.
    pub(crate) fn torch_box(&self, block: [i32; 3]) -> Option<[[f32; 3]; 2]> {
        self.torches.box_in(block)
    }

    /// The torches in view of the frame last [`prepare`](Self::prepare)d.
    pub(crate) fn torches_in_sight(&self) -> &[crate::torch::InSight] {
        self.torches.in_sight()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.slots.contains_key(&id)
    }

    /// Every resident node, in `NodeId` order.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.slots.keys().copied()
    }

    /// `id`'s slot in the node-origins buffer, if resident -- what a
    /// node-relative tree instance carries (`TreeArena::insert`) so
    /// `trees.wgsl` can add the same origin `mesh.wgsl` does.
    pub fn node_index(&self, id: NodeId) -> Option<u32> {
        self.slots.get(&id).map(|slot| slot.node_index)
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Every resident node's `(base_vertex, first_index)`, keyed by node — the
    /// arena's actual GPU-slot layout. A normal `pub` introspection method
    /// (alongside `usage`/`bounds`/`len`), not test-only: the issue #83
    /// regression test (two different *insertion* orders of the same node
    /// batch must land every node at the same offsets once both orders are
    /// sorted first) lives in `crates/render/tests/` as an integration test
    /// against `cubara_world::mesh`, which can only see this crate's public
    /// surface -- `#[cfg(test)]` items compiled into *this* crate's own unit
    /// tests aren't visible there.
    pub fn slot_offsets(&self) -> std::collections::BTreeMap<NodeId, (u32, u32)> {
        self.slots
            .iter()
            .map(|(&node, slot)| (node, (slot.base_vertex, slot.first_index)))
            .collect()
    }

    /// A snapshot of how full the arena is against its fixed capacities — the
    /// "requested vs available" numbers a legible exhaustion report needs (see
    /// issue #89). Cheap: everything here is already tracked incrementally, so
    /// this is safe to call after every region load, not just on failure.
    pub fn usage(&self) -> ArenaUsage {
        ArenaUsage {
            vertices_used: self.vertices.high_water,
            vertices_capacity: self.vertices.capacity,
            indices_used: self.indices.high_water,
            indices_capacity: self.indices.capacity,
            resident_nodes: self.slots.len() as u32,
            nodes_capacity: MAX_NODES,
            visible_draws: self.visible_draws,
            max_draws: MAX_DRAWS,
            refused_inserts: self.refused,
            refused_nodes: self.refused_nodes.len() as u32,
        }
    }

    /// World-space (absolute, not anchor-relative) bounds over all resident
    /// nodes, for framing a camera.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        if self.slots.is_empty() {
            return None;
        }
        let mut min = glam::Vec3::splat(f32::MAX);
        let mut max = glam::Vec3::splat(f32::MIN);
        for slot in self.slots.values() {
            let aabb = slot.place.absolute();
            min = min.min(aabb.min);
            max = max.max(aabb.max);
        }
        Some((min.to_array(), max.to_array()))
    }

    /// CPU frustum-cull the resident nodes and upload the visible set's indirect
    /// draw args: for each node in view, one draw per run of face directions
    /// that can face the camera ([`faces_facing`]). Returns the number of draws
    /// of the nodes drawn everywhere, [`encode`](Self::encode)'s; the nodes
    /// a lamp lights (`docs/LIGHT.md` §6.4) are listed after them, for
    /// [`encode_lamps`](Self::encode_lamps), and after those the nodes a
    /// swap is dissolving (issue #492), for
    /// [`encode_dissolving`](Self::encode_dissolving). A node a lamp lights
    /// that is dissolving is with the dissolving ones: for the quarter of a
    /// second of its swap it is drawn without the lamp's light, rather than
    /// by a fourth pipeline.
    /// Call once per frame, before beginning the render pass; then
    /// [`encode`](Self::encode). `frustum` must be built from the same
    /// anchor-relative `view_proj` the frame draws with (issue #379 decision
    /// 5): the boxes it is tested against are relative to this arena's
    /// anchor, and so is the eye it recovers.
    pub fn prepare(&mut self, queue: &wgpu::Queue, frustum: &Frustum) -> u32 {
        self.prepare_veiled(queue, frustum, &crate::veil::Veil::default())
    }

    /// [`prepare`](Self::prepare), leaving out the nodes `veil` hides
    /// (issue #465, [`crate::veil`]): uploaded, resident, and in no draw
    /// list until the caller lifts the veil. The live renderer's frame; a
    /// one-shot scene has no veil and calls [`prepare`](Self::prepare).
    pub fn prepare_veiled(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        veil: &crate::veil::Veil,
    ) -> u32 {
        puffin::profile_function!();
        self.visible.clear();
        self.dissolving.clear();
        self.lamps.clear();
        self.torches.look(frustum, self.anchor, veil);
        self.visible_nodes = 0;
        self.visible_triangles = 0;
        let eye = frustum.eye();
        // `slots` is a BTreeMap, so this iterates in `NodeId` order every frame,
        // regardless of the order workers finished meshing in. That makes the draw
        // list — and therefore the rendered frame — deterministic (issue #81), and
        // also makes the MAX_DRAWS cap below drop a stable set of nodes rather than
        // whichever ones a hash happened to visit last.
        //
        // Stable is the weaker half of it. `NodeId` compares `level` before `pos`,
        // so the tail this truncates is the *highest levels* — the coarsest nodes,
        // each covering 2^level chunks per axis out at the horizon (§6.1). Running
        // out of draws therefore sheds the most distant, least detailed geometry
        // first, which is the graceful direction to fail in. That property is
        // load-bearing and lives entirely in the field order of a struct with a
        // derived `Ord`, so it is pinned by
        // `node_ids_sort_by_level_first_so_truncation_drops_the_coarsest` rather
        // than by this comment.
        'nodes: for (id, slot) in &self.slots {
            if !frustum.intersects_aabb(&slot.aabb)
                || slot.cover == crate::dissolve::HIDDEN
                || veil.hides(*id)
            {
                continue;
            }
            // A node is drawn whole or not at all: never half its faces
            // because the draw list ran out part-way through it.
            let listed = self.visible.len() + self.lamps.len() + self.dissolving.len();
            if listed as u32 + 3 > MAX_DRAWS {
                break 'nodes;
            }
            // A node of a swap that dissolves goes to the dissolve's
            // pipeline; on every other frame this list stays empty. So does
            // the lamps' wherever no lamp is. A dissolving node needs no
            // lamp: a lamp's light has faded out where swaps happen
            // (`docs/LIGHT.md` §9.4).
            let draws = if slot.cover != crate::dissolve::FULL {
                &mut self.dissolving
            } else if slot.lamp {
                &mut self.lamps
            } else {
                &mut self.visible
            };
            self.visible_nodes += 1;
            let draw = |first_index: u32, index_count: u32| DrawIndexedIndirect {
                index_count,
                instance_count: 1,
                first_index,
                base_vertex: slot.base_vertex as i32,
                // Not used to look up the node origin -- that index is
                // baked into vertex data instead (§5.3) -- so this is
                // always the default single-instance draw.
                first_instance: 0,
            };
            let Some(counts) = slot.face_indices else {
                draws.push(draw(slot.first_index, slot.index_count));
                self.visible_triangles += slot.index_count as u64 / 3;
                continue;
            };
            let morph = self.morph[(id.level as usize).min(3)];
            let facing = faces_facing_morphed(&slot.aabb, eye, morph);
            facing_runs(slot.first_index, counts, facing, |first, n| {
                draws.push(draw(first, n));
                self.visible_triangles += n as u64 / 3;
            });
        }
        let solid = self.visible.len() as u32;
        self.lamp_draws = self.lamps.len() as u32;
        self.visible.append(&mut self.lamps);
        self.dissolving_draws = self.dissolving.len() as u32;
        self.visible.append(&mut self.dissolving);
        self.visible_draws = self.visible.len() as u32;
        // The late nodes' covers after them, in the same buffer (issue
        // #423): none at rest.
        self.prepare_late_covers(queue, frustum, veil);
        if !self.visible.is_empty() {
            queue.write_buffer(
                &self.indirect_buffer,
                0,
                bytemuck::cast_slice(&self.visible),
            );
        }
        solid
    }

    /// Draws of dissolving nodes the last [`prepare`](Self::prepare)
    /// listed (issue #492): 0 on every frame in which no swap dissolves.
    pub fn dissolving_draws(&self) -> u32 {
        self.dissolving_draws
    }

    /// Draws of the nodes a lamp lights that the last
    /// [`prepare`](Self::prepare) listed (`docs/LIGHT.md` §6.4): 0 on every
    /// frame with no lamp in view.
    pub fn lamp_draws(&self) -> u32 {
        self.lamp_draws
    }

    /// **The cover pass's draws** (issue #423, [`crate::late`]): every
    /// resident node standing late at this frame's eye -- its rise
    /// ([`crate::late::late_rise`], from the finer level's band and eye) over
    /// 0 -- with a top face that rises, in view once its culling box is
    /// grown up by how far its faces rise. Its cover -- the copy of its
    /// rising tops' corners behind its own vertices
    /// ([`insert_covered`](Self::insert_covered)) -- and its rise, for
    /// [`encode_late_covers`](Self::encode_late_covers): one draw a node,
    /// listed in `visible` after the main pass's (the caller writes the
    /// indirect buffer once, after this). At rest none: no node is drawn
    /// that near, and nothing is written.
    ///
    /// **What the scan costs at rest** (every frame: the eye moves): the
    /// coarse nodes only -- `slots` is ordered by level first, so level 0,
    /// most of what is resident, is passed by whole -- each passed by on
    /// its horizontal distance alone where that is already past its finer
    /// band's end ([`LateBands::reach`](crate::late::LateBands::reach): the
    /// metric is never under it), which at rest is nearly all of them. Only
    /// what is left is asked its rise.
    ///
    /// **A node with no top that rises stands late too**: it has no cover
    /// to draw, but its trees are swept down as well as up
    /// (`crate::trees::TreePlacement::drop`), and a cell whose mean rounds
    /// up to its highest column has a drop and no rise.
    ///
    /// **A node coming in, or staged, does not stand late** (issue #492): it
    /// is what the rest was waiting for. One going out does until it has
    /// gone, or the sky its cover hid would show again for the time of the
    /// dissolve; where swaps dissolve a cover is drawn behind everything
    /// (`scene.rs`), so it never stands over the dissolve itself.
    ///
    /// **Nor does a node behind the veil** (issue #465, [`crate::veil`]):
    /// nothing of it is drawn, its cover no more than its mesh. The cover
    /// used to be: after a jump of 1.5 km the lids of the old box's coarse
    /// nodes hung over ground the far terrain was drawing, until the hole
    /// reached them.
    fn prepare_late_covers(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        veil: &crate::veil::Veil,
    ) {
        debug_assert_eq!(self.visible.len() as u32, self.visible_draws);
        // The slots the last frame set, back to 0, and the range written.
        let mut changed: Option<(u32, u32)> = None;
        let touch = |slot: u32, changed: &mut Option<(u32, u32)>| {
            *changed = Some(changed.map_or((slot, slot), |(a, b)| (a.min(slot), b.max(slot))));
        };
        for slot in std::mem::take(&mut self.late_slots) {
            self.late[slot as usize] = 0.0;
            touch(slot, &mut changed);
        }
        // Per level, how far off a node can stand late at all, squared: a
        // level with no finer band (level 0, or every level with nothing
        // handed in) is never looked at.
        let reach: [Option<f32>; 4] = std::array::from_fn(|level| {
            self.late_bands
                .reach(level as u32)
                .map(crate::late::reach_squared)
        });
        if reach.iter().any(Option::is_some) {
            let coarse = NodeId {
                level: 1,
                pos: [i32::MIN; 3],
            };
            for (id, slot) in self.slots.range(coarse..) {
                if slot.cover[0] < 1.0 {
                    continue;
                }
                let Some(reach) = reach.get(id.level as usize).copied().flatten() else {
                    continue;
                };
                let side = (16u32 << id.level) as f32;
                let min = anchor::offset(slot.place.origin(), self.anchor);
                let max = min + glam::Vec3::splat(side);
                let eye = self.morph[(id.level - 1) as usize].1;
                // Past the band's end on the ground plane: at rest,
                // whatever its rows, and no square root spent on it.
                if crate::late::past_reach(min, max, eye, reach) {
                    continue;
                }
                let rise = crate::late::late_rise(min, max, id.level, eye, &self.late_bands);
                if rise <= 0.0 || veil.hides(*id) {
                    continue;
                }
                // Late wherever it is: its trees rise with it in view or not.
                self.late[slot.node_index as usize] = rise;
                self.late_slots.push(slot.node_index);
                touch(slot.node_index, &mut changed);
                let mut shown = slot.aabb;
                shown.max.y += rise * slot.max_rise as f32;
                if !frustum.intersects_aabb(&shown) {
                    continue;
                }
                // A cover past the draw list's end is not drawn, as a node
                // past it is not (`MAX_DRAWS`): the node's own draws came
                // first.
                if slot.late_indices == 0 || self.visible.len() as u32 >= MAX_DRAWS {
                    continue;
                }
                self.visible.push(DrawIndexedIndirect {
                    index_count: slot.late_indices,
                    instance_count: 1,
                    first_index: slot.first_index + slot.index_count,
                    base_vertex: (slot.base_vertex + slot.vertex_len) as i32,
                    first_instance: 0,
                });
            }
        }
        self.late_cover_draws = self.visible.len() as u32 - self.visible_draws;
        if let Some((a, b)) = changed {
            queue.write_buffer(
                &self.late_buffer,
                a as u64 * 4,
                bytemuck::cast_slice(&self.late[a as usize..=b as usize]),
            );
        }
    }

    /// How many late nodes the last [`prepare`](Self::prepare) found for
    /// the cover pass: 0 at rest.
    pub fn late_covers(&self) -> usize {
        self.late_cover_draws as usize
    }

    /// How late each slot stood at the last [`prepare`](Self::prepare), by
    /// `node_index` (issue #423, [`crate::late`]): what `node_late` holds on
    /// the GPU. **Empty at rest** -- no node stood late -- so what reads it
    /// then reads nothing: the tree arena grows a late node's culling box
    /// by it (`crate::trees::TreeArena::prepare`), and the scene draws the
    /// trees swept only while it is not empty
    /// ([`any_late`](Self::any_late)).
    pub fn late(&self) -> &[f32] {
        if self.late_slots.is_empty() {
            &[]
        } else {
            &self.late
        }
    }

    /// Whether any resident node stood late at the last
    /// [`prepare`](Self::prepare), in view or not: while none does -- at
    /// rest -- the trees are drawn by the pipeline that reads nothing of
    /// this (`trees.wgsl`'s `vs_main`).
    pub fn any_late(&self) -> bool {
        !self.late_slots.is_empty()
    }

    /// How late the slot `node_index` stood at the last
    /// [`prepare`](Self::prepare): 0 at rest, and for a slot no node has.
    pub fn late_at(&self, node_index: u32) -> f32 {
        self.late.get(node_index as usize).copied().unwrap_or(0.0)
    }

    /// The slots standing late at the last [`prepare`](Self::prepare), as
    /// `node_index`es: none at rest.
    pub fn late_slots(&self) -> &[u32] {
        &self.late_slots
    }

    /// What the late covers resident now take of the two buffers, as
    /// `(vertices, indices)`: 4 and 6 per top that rises, 88 bytes. Part of
    /// [`usage`](Self::usage)'s totals, counted apart here.
    pub fn late_cover_usage(&self) -> (u64, u64) {
        self.slots.values().fold((0, 0), |(v, i), slot| {
            (v + slot.late_vertices as u64, i + slot.late_indices as u64)
        })
    }

    /// Draw the late nodes' covers (issue #423) with the pipeline the caller
    /// has set, one of the cover pass's three (`cover.wgsl`: the raised
    /// faces, the walls across x, the walls across z): each late node's own
    /// copy of its rising tops, one draw a node, how late it stands read by
    /// its slot. **Indirect, like the terrain** -- the same call, over the
    /// draws [`prepare`](Self::prepare) listed after the main pass's -- so
    /// the cover's shader reads neither `instance_index` nor `vertex_index`
    /// (`scripts/check-architecture.sh`, Rule 5). The caller has set the
    /// cover's bind groups.
    pub fn encode_late_covers(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.encode_draws(pass, self.visible_draws, self.late_cover_draws);
    }

    /// Nodes the last [`prepare`](Self::prepare) found in view.
    pub fn visible_nodes(&self) -> u32 {
        self.visible_nodes
    }

    /// Triangles the last [`prepare`](Self::prepare) queued to draw.
    pub fn visible_triangles(&self) -> u64 {
        self.visible_triangles
    }

    /// Bind the shared buffers and issue the draws for the `count` visible chunks
    /// prepared this frame — one `multi_draw_indexed_indirect` on MDI backends, or a
    /// `draw_indexed` loop over the same buffers otherwise.
    pub fn encode(&self, pass: &mut wgpu::RenderPass<'_>, count: u32) {
        self.encode_draws(pass, 0, count);
    }

    /// The draws of the nodes a swap is dissolving (issue #492), listed by
    /// the last [`prepare`](Self::prepare) after the others: the same
    /// buffers, for the dissolve's pipeline. Nothing when none is.
    pub fn encode_dissolving(&self, pass: &mut wgpu::RenderPass<'_>) {
        let first = self.visible_draws - self.dissolving_draws;
        self.encode_draws(pass, first, self.dissolving_draws);
    }

    /// The draws of the nodes a lamp lights (`docs/LIGHT.md` §6.4), listed
    /// by the last [`prepare`](Self::prepare) after the others and before
    /// the dissolving ones: the same buffers, for the lamp's pipeline.
    /// Nothing when there is none.
    pub fn encode_lamps(&self, pass: &mut wgpu::RenderPass<'_>) {
        let first = self.visible_draws - self.dissolving_draws - self.lamp_draws;
        self.encode_draws(pass, first, self.lamp_draws);
    }

    /// `count` of the prepared draws from `first` on.
    fn encode_draws(&self, pass: &mut wgpu::RenderPass<'_>, first: u32, count: u32) {
        if count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        if self.multi_draw {
            pass.multi_draw_indexed_indirect(
                &self.indirect_buffer,
                first as u64 * std::mem::size_of::<DrawIndexedIndirect>() as u64,
                count,
            );
        } else {
            for draw in &self.visible[first as usize..(first + count) as usize] {
                pass.draw_indexed(
                    draw.first_index..draw.first_index + draw.index_count,
                    draw.base_vertex,
                    0..1,
                );
            }
        }
    }

    /// Build and upload every node in `meshed` into a fresh arena — the
    /// headless bench/screenshot/golden-test entry point. Unlike the live
    /// renderer (which streams nodes in over several frames via a worker
    /// pool), these callers mesh a whole scene up front and just want it
    /// uploaded: `meshed` is expected to already be filtered to
    /// actually-non-empty nodes (whoever built it, e.g.
    /// `cubara_world::mesh::mesh_region`, already knows which nodes had no
    /// geometry) and sorted (`cubara_world::mesh::sort_batch`'s ordering) --
    /// this function does no filtering or reordering of its own, so it stays
    /// ignorant of what a "node" even is beyond the plain data in
    /// [`MeshedNode`].
    pub fn from_meshed(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        multi_draw: bool,
        anchor: Anchor,
        meshed: impl IntoIterator<Item = MeshedNode>,
    ) -> Self {
        // The scene is whole and known: the arena is as big as it needs to
        // be, plus one of each so that a scene that fits to the unit is not
        // reported as `exhausted` (never under the floor), so there is no
        // capacity to outgrow here (issue #434).
        let meshed: Vec<MeshedNode> = meshed.into_iter().collect();
        let (vertices, indices) = meshed.iter().fold((0u64, 0u64), |(v, i), n| {
            (
                v + (n.mesh.vertices.len() + n.late_cover.vertices.len()) as u64,
                i + (n.mesh.indices.len() + n.late_cover.indices.len()) as u64,
            )
        });
        let mut arena = Self::new(
            device,
            multi_draw,
            anchor,
            ArenaCapacity::new(vertices + 1, indices + 1),
        );
        let mut total_tris = 0u32;
        for node in meshed {
            // A node of nothing but water (issue #341) has no blocks to
            // place here: its water is the water arena's.
            if node.mesh.indices.is_empty() {
                arena.stand_torches(node.id, node.origin, &node.mesh.torches);
                continue;
            }
            if arena.insert_covered(
                queue,
                node.id,
                node.origin,
                node.scale,
                &node.mesh,
                &node.late_cover,
                node.local_aabb,
            ) {
                if let Some(slot) = arena.slots.get(&node.id) {
                    total_tris += slot.index_count / 3;
                }
            }
        }
        let usage = arena.usage();
        log::info!(
            "{} nodes meshed, {total_tris} triangles (arena v {}/{}, i {}/{}, n {}/{})",
            usage.resident_nodes,
            usage.vertices_used,
            usage.vertices_capacity,
            usage.indices_used,
            usage.indices_capacity,
            usage.resident_nodes,
            usage.nodes_capacity,
        );
        // `visible_draws` is still 0 here -- `prepare` (and so the real
        // per-frame draw count) hasn't run yet for this freshly-built arena,
        // so only vertices/indices/nodes can be exhausted at this point.
        let exhausted = usage.exhausted();
        if !exhausted.is_empty() {
            log::warn!(
                "region exceeds arena capacity: {} — requested {} resident nodes against {} \
                 vertices/{} indices/{} nodes available; excess nodes are silently dropped from \
                 whichever frame's visible set overflows first (arena.rs \
                 MAX_NODES, and the capacity the caller asked for). See issue #89.",
                exhausted.join(", "),
                usage.resident_nodes,
                usage.vertices_capacity,
                usage.indices_capacity,
                usage.nodes_capacity,
            );
        }
        arena
    }
}

/// One already-meshed node, ready for [`ChunkArena::from_meshed`] to upload --
/// everything [`ChunkArena::insert`] needs, bundled so a caller building a
/// whole scene can collect a plain `Vec<MeshedNode>` rather than four parallel
/// ones.
pub struct MeshedNode {
    pub id: NodeId,
    /// The node's minimum-corner block, in world blocks: an integer, so
    /// what is subtracted from it (the trees below, the render anchor of
    /// issue #379) is subtracted exactly.
    pub origin: [i32; 3],
    pub scale: f32,
    pub mesh: Mesh,
    /// What the node draws over its tops when it is drawn late (issue #423;
    /// `cubara_world::mesh::NodeGeometry::late_cover`): the cover pass's own
    /// copy of the corners of its tops that rise. Empty
    /// (`LateCover::default()`) for level 0 and for any scene that is never
    /// drawn late.
    pub late_cover: LateCover,
    /// The mesh's bounds **relative to `origin`** (what the mesher
    /// produces, `cubara_voxel::build_mesh_bounded`): the renderer places
    /// them against its anchor with one exact integer subtraction, so no
    /// absolute `f32` position ever enters this crate (issue #379).
    pub local_aabb: Aabb,
    /// The trees this node's footprint grows: where each stands (the
    /// trunk's base block, in world blocks; issue #332, R2 decision 2), its
    /// trunk height and its morph (#433) -- empty for a node with none,
    /// which is every level-0 node (its trees are already in `mesh`) and
    /// any coarse node whose footprint happens to grow none.
    pub trees: Vec<crate::trees::TreePlacement>,
    /// Which model `trees` draws with: the real oak at levels 1-2, its
    /// silhouette from level 3 (decision 3, #433). Meaningless when `trees`
    /// is empty.
    pub tree_model: crate::trees::TreeModel,
    /// How far below its place this node comes in, in blocks, when it
    /// replaces drawn nodes -- its swap's `delta`, which it rises from over
    /// the first half of the fade (issue #380, R6; [`crate::fade`]) -- and 0
    /// when it replaces nothing drawn. Ignored while no fade is set, and for
    /// a node already drawn and not sliding (an edit stands at once).
    pub rise: f32,
    /// The node's water (issue #341), or `None` for a node with none. It
    /// goes to its own arena ([`crate::WaterArena`]), not this one -- and a
    /// node may be nothing but water: `mesh` is then empty and nothing of
    /// the node is placed here.
    pub water: Option<crate::water::WaterMesh>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A flush finds exactly the slots a lift changed** (#477): every run
    /// of adjacent set slots, lowest first, across word boundaries, each
    /// slot once however often it was set -- and then none.
    #[test]
    fn the_lifted_slots_are_the_runs_of_the_slots_set() {
        let mut lifted = LiftedSlots::new();
        assert!(lifted.take_runs().is_empty(), "nothing set");
        let set = [
            3, 4, 5, 4, 63, 64, 65, 200, 1000, 999, 16_383, 0, 3, 127, 128,
        ];
        for slot in set {
            lifted.set(slot);
        }
        assert_eq!(
            lifted.take_runs(),
            vec![
                (0, 1),
                (3, 3),
                (63, 3),
                (127, 2),
                (200, 1),
                (999, 2),
                (16_383, 1)
            ]
        );
        assert!(lifted.take_runs().is_empty(), "taken, so cleared");
        // Every slot of a word, and of the next: one run.
        for slot in 64..192 {
            lifted.set(slot);
        }
        assert_eq!(lifted.take_runs(), vec![(64, 128)]);
        lifted.set(9);
        lifted.clear();
        assert!(lifted.take_runs().is_empty(), "cleared by a rebase");
    }

    /// **A flush closes only the gaps it may** (#477): runs of changed
    /// slots at most `gap` unchanged slots apart are written as one, and a
    /// wider gap is never written; 0 closes none, `u32::MAX` every one --
    /// one write of the range, as #470 built it.
    #[test]
    fn a_flush_closes_only_the_gaps_it_may() {
        let runs = [(0, 1), (3, 3), (63, 3), (127, 2), (200, 1)];
        assert_eq!(merge_runs(&runs, 0), runs.to_vec());
        assert_eq!(merge_runs(&runs, 1), runs.to_vec(), "a gap of 2 stays");
        assert_eq!(
            merge_runs(&runs, 2),
            vec![(0, 6), (63, 3), (127, 2), (200, 1)]
        );
        assert_eq!(merge_runs(&runs, 57), vec![(0, 66), (127, 2), (200, 1)]);
        assert_eq!(merge_runs(&runs, 70), vec![(0, 129), (200, 1)]);
        assert_eq!(merge_runs(&runs, u32::MAX), vec![(0, 201)]);
        assert!(merge_runs(&[], u32::MAX).is_empty());
    }

    /// `node_floor`, the CPU twin of `morph.wgsl`'s (#380): from a sliding
    /// node's lifted origin, its floor -- and so the slab the morph measures
    /// the node's vertices from (§9.6.3) -- at every level's floors,
    /// negative ones included, for every lift a slide can make. Read as the
    /// floor, the lifted origin puts a node whose floor is a slab's in the
    /// slab below: counted, so this test is seen to fail without the
    /// rounding.
    #[test]
    fn a_lifted_nodes_slab_is_its_floors() {
        // `morph.wgsl`'s slab of a row, for a node at `level`.
        let slab = |row: f32, level: u32| {
            let h = (32u32 << level) as f32;
            (row / h).floor() * h
        };
        let mut unrounded_wrong = 0;
        for level in 0..3u32 {
            let height = 16i32 << level;
            for k in -40..40 {
                let floor = (k * height) as f32;
                for lift in [0.0, -0.001, -0.01, -0.5, -1.0, -3.99, -4.0, -7.99] {
                    let lifted = floor + lift;
                    assert_eq!(
                        node_floor(lifted),
                        floor,
                        "level {level}, floor {floor}, lift {lift}"
                    );
                    assert_eq!(slab(node_floor(lifted), level), slab(floor, level));
                    unrounded_wrong += usize::from(slab(lifted, level) != slab(floor, level));
                }
            }
        }
        assert!(
            unrounded_wrong > 0,
            "the lifted origin finds the floor's slab anyway"
        );
    }

    /// The shaders read a node's floor through `node_floor`, the function
    /// [`a_lifted_nodes_slab_is_its_floors`] holds to its CPU twin.
    #[test]
    fn the_shaders_find_a_sliding_nodes_slab_from_its_floor() {
        assert!(include_str!("shaders/morph.wgsl").contains("return round(y / 16.0) * 16.0;"));
        assert!(include_str!("shaders/mesh.wgsl")
            .contains("morph_metric(on_lattice, node_floor(node_origin.y), morph_level)"));
        assert!(include_str!("shaders/trees.wgsl")
            .contains("let under = node_floor(origin.y) + in.instance_pos.y - 1.0;"));
    }

    /// `node_lifted`, the CPU twin of `morph.wgsl`'s (#380 amendment H): a
    /// node is lifted exactly while its origin is below its floor -- at
    /// every level's floors, negative ones included, for every lift a slide
    /// makes -- and never at rest, which is what keeps every settled frame
    /// bit for bit what it was. The swap slide's GPU test
    /// (`an_on_time_swap_shows_nothing_while_it_slides`) is what sees the
    /// rule drawn.
    #[test]
    fn a_node_is_lifted_exactly_while_it_stands_below_its_place() {
        for level in 0..4u32 {
            let height = 16i32 << level;
            for k in -40..40 {
                let floor = (k * height) as f32;
                assert!(!node_lifted(floor), "level {level}: at rest on {floor}");
                for lift in [-0.001, -0.01, -0.5, -1.0, -3.99, -4.0, -7.99] {
                    assert!(
                        node_lifted(floor + lift),
                        "level {level}, floor {floor}, lift {lift}"
                    );
                }
            }
        }
    }

    /// `mesh.wgsl` moves a lifted node's depth back by `morph.wgsl`'s
    /// `LIFTED_DEPTH_SCALE` through `node_lifted`, the function
    /// [`a_node_is_lifted_exactly_while_it_stands_below_its_place`] holds to
    /// its CPU twin; nothing else of the clip position changes.
    #[test]
    fn the_terrain_shader_moves_only_a_lifted_nodes_depth_back() {
        let morph = include_str!("shaders/morph.wgsl");
        assert!(morph.contains("return y != node_floor(y);"));
        assert!(morph.contains("const LIFTED_DEPTH_SCALE: f32 = 1.0 - 1.0 / 262144.0;"));
        assert!(include_str!("shaders/mesh.wgsl")
            .contains("select(clip.z, clip.z * LIFTED_DEPTH_SCALE, node_lifted(node_origin.y)),"));
    }

    /// A usage snapshot with headroom everywhere, so each test below only
    /// has to change the one field it's exercising.
    fn roomy_usage() -> ArenaUsage {
        ArenaUsage {
            vertices_used: 0,
            vertices_capacity: 100,
            indices_used: 0,
            indices_capacity: 100,
            resident_nodes: 0,
            nodes_capacity: 100,
            visible_draws: 0,
            max_draws: 100,
            refused_inserts: 0,
            refused_nodes: 0,
        }
    }

    /// Issue #434: a capacity is never under the floor nor over what one
    /// buffer can be, and the ceiling is what wgpu's default limit allows.
    #[test]
    fn a_capacity_is_held_between_the_floor_and_the_ceiling() {
        assert_eq!(ArenaCapacity::new(0, 0), ArenaCapacity::FLOOR);
        assert_eq!(
            ArenaCapacity::new(u64::MAX, u64::MAX),
            ArenaCapacity::CEILING
        );
        let mid = ArenaCapacity::new(5_000_000, 7_500_000);
        assert_eq!((mid.vertices, mid.indices), (5_000_000, 7_500_000));
        let limit = wgpu::Limits::default().max_buffer_size;
        assert!(
            ArenaCapacity::CEILING.vertices as u64 * std::mem::size_of::<Vertex>() as u64 <= limit
        );
        assert!(ArenaCapacity::CEILING.indices as u64 * 4 <= limit);
        assert!(ArenaCapacity::needs_more_than_a_buffer(
            ArenaCapacity::CEILING.vertices as u64 + 1,
            0
        ));
        assert!(!ArenaCapacity::needs_more_than_a_buffer(
            ArenaCapacity::CEILING.vertices as u64,
            ArenaCapacity::CEILING.indices as u64
        ));
    }

    #[test]
    fn exhausted_is_empty_with_headroom_on_all_four() {
        assert_eq!(roomy_usage().exhausted(), Vec::<&str>::new());
    }

    #[test]
    fn exhausted_names_vertices_at_capacity() {
        let usage = ArenaUsage {
            vertices_used: 100,
            ..roomy_usage()
        };
        assert_eq!(usage.exhausted(), vec!["vertices"]);
    }

    #[test]
    fn exhausted_names_indices_at_capacity() {
        let usage = ArenaUsage {
            indices_used: 100,
            ..roomy_usage()
        };
        assert_eq!(usage.exhausted(), vec!["indices"]);
    }

    /// Issue #390: resident nodes are checked against the *node* capacity,
    /// not `max_draws` -- a scene that fills every node slot is "nodes"
    /// exhausted even while this frame drew nothing (`visible_draws: 0`,
    /// `roomy_usage`'s default), which the old code (comparing
    /// `resident_nodes` to `max_draws`) would have gotten right only by the
    /// two constants happening to share a value.
    #[test]
    fn exhausted_names_nodes_at_capacity_against_node_capacity_not_max_draws() {
        let usage = ArenaUsage {
            resident_nodes: 100,
            nodes_capacity: 100,
            max_draws: 9_999, // deliberately different from nodes_capacity
            ..roomy_usage()
        };
        assert_eq!(usage.exhausted(), vec!["nodes"]);
    }

    /// The companion half of #390: a frame's real visible-draw count is
    /// checked against `max_draws`, independently of node residency -- a
    /// scene with plenty of free node slots can still truncate its draw
    /// list if one node costs several draws (`facing_runs`).
    #[test]
    fn exhausted_names_draws_at_capacity_independently_of_node_capacity() {
        let usage = ArenaUsage {
            visible_draws: 100,
            max_draws: 100,
            nodes_capacity: 9_999, // plenty of room on the node side
            ..roomy_usage()
        };
        assert_eq!(usage.exhausted(), vec!["draws"]);
    }

    #[test]
    fn exhausted_names_every_resource_at_once() {
        let usage = ArenaUsage {
            vertices_used: 100,
            indices_used: 100,
            resident_nodes: 100,
            visible_draws: 100,
            ..roomy_usage()
        };
        assert_eq!(
            usage.exhausted(),
            vec!["vertices", "indices", "nodes", "draws"]
        );
    }

    #[test]
    fn alloc_is_contiguous_and_bump_style_when_empty() {
        let mut a = SlabAllocator::new(100);
        assert_eq!(a.alloc(10), Some(0));
        assert_eq!(a.alloc(20), Some(10));
        assert_eq!(a.alloc(5), Some(30));
        assert_eq!(a.high_water, 35);
    }

    #[test]
    fn used_end_is_one_past_the_last_unit_in_use() {
        let mut a = SlabAllocator::new(100);
        assert_eq!(a.used_end(), 0);
        let first = a.alloc(10).unwrap();
        let second = a.alloc(20).unwrap();
        assert_eq!(a.used_end(), 30);
        // A hole below the last allocation does not shorten what is in use.
        a.free(first, 10);
        assert_eq!(a.used_end(), 30);
        // Freeing the last one does: back to nothing, the hole joined.
        a.free(second, 20);
        assert_eq!(a.used_end(), 0);
        // Full to the last unit: there is no free range at the end.
        assert_eq!(a.alloc(100), Some(0));
        assert_eq!(a.used_end(), 100);
    }

    #[test]
    fn alloc_none_when_too_big() {
        let mut a = SlabAllocator::new(16);
        assert_eq!(a.alloc(20), None);
        // The failed request left the arena untouched.
        assert_eq!(a.alloc(16), Some(0));
    }

    #[test]
    fn freed_slot_is_reused() {
        let mut a = SlabAllocator::new(100);
        let x = a.alloc(10).unwrap();
        let _y = a.alloc(10).unwrap();
        a.free(x, 10);
        // First-fit picks the just-freed hole at the front.
        assert_eq!(a.alloc(10), Some(x));
    }

    #[test]
    fn adjacent_frees_coalesce_into_one_range() {
        let mut a = SlabAllocator::new(30);
        let x = a.alloc(10).unwrap();
        let y = a.alloc(10).unwrap();
        let z = a.alloc(10).unwrap();
        // Free the two ends, then the middle — everything should merge back so a
        // full-capacity allocation succeeds again.
        a.free(x, 10);
        a.free(z, 10);
        a.free(y, 10);
        assert_eq!(a.free.len(), 1);
        assert_eq!(a.alloc(30), Some(0));
    }

    #[test]
    fn coalesce_with_next_only() {
        let mut a = SlabAllocator::new(30);
        let x = a.alloc(10).unwrap();
        let y = a.alloc(10).unwrap();
        let _z = a.alloc(10).unwrap();
        // Free y first (no left neighbour free), then x merges left-to-right.
        a.free(y, 10);
        a.free(x, 10);
        assert_eq!(a.free.len(), 1);
        assert_eq!(a.free[0], (0, 20));
    }

    #[test]
    fn node_ids_sort_by_level_first_so_truncation_drops_the_coarsest() {
        // `prepare` walks `slots` (a BTreeMap keyed by NodeId) in order and
        // stops at MAX_DRAWS. *Which* nodes that drops is decided entirely by
        // NodeId's derived `Ord`, which compares `level` before `pos` -- so
        // the truncated tail is the highest levels, and a higher level is a
        // coarser node covering more world further away. Shedding the horizon
        // is the graceful failure; shedding the ground under the player is the
        // opposite one.
        //
        // This holds *only* because `level` is declared before `pos`. Swapping
        // those two fields still compiles, still derives `Ord`, and still
        // passes every other test in this crate -- while silently inverting
        // which geometry survives a full draw list. Nothing else pins it.
        let near_fine = NodeId {
            level: 0,
            pos: [i32::MAX, i32::MAX, i32::MAX],
        };
        let far_coarse = NodeId {
            level: 1,
            pos: [i32::MIN, i32::MIN, i32::MIN],
        };
        assert!(
            near_fine < far_coarse,
            "a level-0 node must sort before any level-1 node, whatever their positions"
        );
    }

    #[test]
    fn truncating_the_slot_order_keeps_the_finest_levels() {
        // The same walk `prepare` does, against a mixed-level set: iterate in
        // key order, stop at a cap, and check what survived.
        let mut slots = BTreeMap::new();
        for level in 0..4u32 {
            for x in 0..4i32 {
                slots.insert(
                    NodeId {
                        level,
                        pos: [x, 0, 0],
                    },
                    (),
                );
            }
        }
        let kept: Vec<NodeId> = slots.keys().copied().take(6).collect();
        assert!(
            kept.iter().all(|n| n.level <= 1),
            "a truncated draw list must keep the finest levels, got {kept:?}"
        );
    }

    #[test]
    fn a_direction_is_left_out_only_when_no_face_of_it_could_face_the_camera() {
        // Faces on planes anywhere inside the box, cameras all around it: a
        // face the camera is in front of must never have its direction left
        // out, and a direction left out must be one no plane in the box could
        // show -- so the test cannot pass by drawing everything either.
        let aabb = Aabb::new(glam::vec3(16.0, -32.0, 48.0), glam::vec3(32.0, 0.0, 80.0));
        let normals = [
            glam::Vec3::X,
            -glam::Vec3::X,
            glam::Vec3::Y,
            -glam::Vec3::Y,
            glam::Vec3::Z,
            -glam::Vec3::Z,
        ];
        let mut left_out = 0;
        let steps = [
            -40.0, 0.0, 15.9, 16.0, 16.1, 24.0, 31.9, 32.0, 32.1, 60.0, 90.0,
        ];
        for &ex in &steps {
            for &ey in &steps {
                for &ez in &steps {
                    let eye = glam::vec3(ex, ey - 32.0, ez + 32.0);
                    let facing = faces_facing(&aabb, eye);
                    for (k, normal) in normals.iter().enumerate() {
                        // A face on each plane through the box along this axis.
                        let axis = k / 2;
                        let (lo, hi) = (aabb.min[axis], aabb.max[axis]);
                        let seen_on_some_plane = (0..=16).any(|i| {
                            let mut on_plane = aabb.min;
                            on_plane[axis] = lo + (hi - lo) * i as f32 / 16.0;
                            (eye - on_plane).dot(*normal) > 0.0
                        });
                        if seen_on_some_plane {
                            assert!(
                                facing[k],
                                "eye {eye}: direction {k} left out but a face shows"
                            );
                        }
                        if !facing[k] {
                            left_out += 1;
                        }
                    }
                }
            }
        }
        assert!(left_out > 0, "nothing was ever left out");
    }

    /// **A top face the distance morph tilts toward the camera is drawn**
    /// (the cracks of `docs/PHASE3_ARCHITECTURE.md` §9.6.2). Its corners rise
    /// by `delta * factor`, each at its own factor, so inside the band it
    /// leans up away from the eye and can face a camera standing below its
    /// node's box -- the cliff of the acceptance tour, a wall 100 blocks off
    /// and 4.4 above the eye. Faces one block across, from before the band
    /// to past it, each moved as `mesh.wgsl` moves it (by the horizontal
    /// metric, which is the larger here): wherever one faces the eye, its
    /// direction is drawn. And the band is what keeps it -- nodes before and
    /// past the band, and a level that does not morph, are culled from below
    /// as before. Goes red with the box test alone, or a band test that
    /// misses the faces it tilts.
    #[test]
    fn a_top_face_the_morph_tilts_toward_the_camera_is_drawn() {
        let band = (96.0f32, 128.0f32);
        let eye = glam::vec3(0.5, 124.62, 0.5);
        let factor = |p: glam::Vec3| {
            let d = p - eye;
            let h = d.x.hypot(d.z);
            ((h - band.0) / (band.1 - band.0)).clamp(0.0, 1.0)
        };
        let up = cubara_voxel::Face::PosY as usize;
        let mut leaning_toward = 0;
        for i in 0..80 {
            let x = 80.0 + i as f32 * 0.75;
            for delta in [1.0f32, 3.0, 8.0] {
                let built = [
                    glam::vec3(x, 129.0, 3.0),
                    glam::vec3(x + 1.0, 129.0, 3.0),
                    glam::vec3(x + 1.0, 129.0, 4.0),
                    glam::vec3(x, 129.0, 4.0),
                ];
                let moved = built.map(|c| c + glam::Vec3::Y * delta * factor(c));
                // Either triangle of the quad facing the eye shows it.
                let faces_eye = [(0, 1, 3), (1, 2, 3)].iter().any(|&(a, b, c)| {
                    let normal = (moved[c] - moved[a]).cross(moved[b] - moved[a]);
                    normal.y > 0.0 && (eye - moved[a]).dot(normal) > 0.0
                });
                // The node's box holds where its vertices are and go (`mesh_aabb`).
                let aabb = Aabb::new(
                    glam::vec3(x, 129.0, 3.0),
                    glam::vec3(x + 1.0, 129.0 + delta, 4.0),
                );
                assert!(!faces_facing(&aabb, eye)[up], "the box alone culls it");
                if faces_eye {
                    leaning_toward += 1;
                    assert!(
                        faces_facing_morphed(&aabb, eye, (Some(band), eye))[up],
                        "a face at {x} moved by {delta} faces the eye but is culled"
                    );
                }
            }
        }
        assert!(
            leaning_toward > 20,
            "only {leaning_toward} faces leaned toward the eye"
        );
        // Culling from below still works where the morph tilts nothing.
        for (lo, hi) in [(40.0, 56.0), (140.0, 156.0)] {
            let node = Aabb::new(glam::vec3(lo, 129.0, 0.0), glam::vec3(hi, 145.0, 16.0));
            assert!(
                !faces_facing_morphed(&node, eye, (Some(band), eye))[up],
                "{lo}..{hi}"
            );
        }
        let in_band = Aabb::new(
            glam::vec3(100.0, 129.0, 0.0),
            glam::vec3(116.0, 145.0, 16.0),
        );
        assert!(faces_facing_morphed(&in_band, eye, (Some(band), eye))[up]);
        assert!(!faces_facing_morphed(&in_band, eye, (None, eye))[up]);
    }

    /// From each of the eight corners outside a node, its faces that can show
    /// are at most two draws -- the point of `Face::DRAW_ORDER`, which in
    /// `Face` order would be three from half of them. And the draws are
    /// exactly the facing directions' indices, each once, so the bound cannot
    /// be met by dropping or merging a direction that should not be.
    #[test]
    fn a_node_seen_from_any_corner_is_at_most_two_draws() {
        let aabb = Aabb::new(glam::vec3(16.0, -32.0, 48.0), glam::vec3(32.0, 0.0, 80.0));
        // A different count per direction, so a run's length says which
        // directions it holds.
        let counts = [6, 12, 24, 48, 96, 192];
        let first = 1_000;
        for corner in 0..8 {
            let pick = |bit: u32, lo: f32, hi: f32| {
                if corner & (1 << bit) == 0 {
                    lo - 10.0
                } else {
                    hi + 10.0
                }
            };
            let eye = glam::vec3(
                pick(0, aabb.min.x, aabb.max.x),
                pick(1, aabb.min.y, aabb.max.y),
                pick(2, aabb.min.z, aabb.max.z),
            );
            let facing = faces_facing(&aabb, eye);
            assert_eq!(facing.iter().filter(|&&f| f).count(), 3, "eye {eye}");
            let mut draws = Vec::new();
            facing_runs(first, counts, facing, |f, n| draws.push((f, n)));
            assert!(
                draws.len() <= 2,
                "eye {eye}: {} draws, {draws:?}",
                draws.len()
            );
            // Every index drawn belongs to a facing direction, and every
            // facing direction's indices are drawn.
            let mut drawn = vec![false; counts.iter().sum::<u32>() as usize];
            for (f, n) in draws {
                for i in f..f + n {
                    assert!(!drawn[(i - first) as usize], "index {i} drawn twice");
                    drawn[(i - first) as usize] = true;
                }
            }
            let mut start = 0;
            for (k, face) in cubara_voxel::Face::DRAW_ORDER.into_iter().enumerate() {
                let end = start + counts[k] as usize;
                assert!(
                    drawn[start..end]
                        .iter()
                        .all(|&d| d == facing[face as usize]),
                    "eye {eye}: {face:?} drawn {} but facing {}",
                    drawn[start],
                    facing[face as usize]
                );
                start = end;
            }
        }
    }

    #[test]
    fn draw_indexed_indirect_is_tightly_packed_20_bytes() {
        assert_eq!(std::mem::size_of::<DrawIndexedIndirect>(), 20);
    }
}
