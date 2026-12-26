//! Trees beyond the first ring (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R2,
//! issue #332; made to match level 0 by #433): the instance models, and the
//! arena that tracks which resident node contributed which instances.
//!
//! **Positions and meshes only** (`ARCHITECTURE.md` Rule 3) -- this module
//! never sees a `WorldGen` or a `NodeKey`; it reads
//! [`cubara_voxel::StructureRegistry`]/[`cubara_voxel::BlockRegistry`] (the
//! same lower layer `cubara-world` reads to resolve `TerrainBlocks`) only to
//! build the *models*, once, at startup -- not to decide where a tree
//! stands. `cubara-app`'s streaming glue (`crates/app/src/streaming.rs`)
//! is the only caller that knows about `cubara_world::mesh::node_trees`; it
//! hands this module plain [`TreePlacement`]s.
//!
//! **A tree looks the same at every distance** (#433, measured by
//! `tests/lod_consistency`'s tree harness). Every model is built from the
//! one tree shape ([`cubara_voxel::tree_part_at`]) by the voxel mesher a
//! level-0 tree is meshed with, one per trunk height the oak can have:
//!
//! - **its own height**: an instance draws the model of its tree's trunk
//!   height ([`TreePlacement::height`]), not one height for all;
//! - **its own shade**: the mesher's baked AO is kept, as each vertex's
//!   openness, and `trees.wgsl` lights it as `mesh.wgsl` lights a block;
//! - **its own outline at level 3**: the [`TreeModel::Silhouette`] is the
//!   oak's own surface merged into as few quads as it takes, in flat
//!   colours that are the oak's own per face direction -- the same outline
//!   from every side, in fewer triangles and no texture. It replaced two
//!   boxes, whose square canopy changed the outline at the 512 m edge.

use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytemuck::Zeroable;

use cubara_voxel::{
    AnisoChunk, BlockId, BlockRegistry, Crowns, MeshContext, StructureRegistry, TreeLook,
};

use crate::anchor::{Anchor, NodeBox};
use crate::arena::NodeId;

/// Which model a node's trees draw with (issue #332 decision 3, #433 item
/// 4): the real oak at levels 1-2, its silhouette from level 3. One per
/// resident node -- a node is wholly one level, so its trees are wholly
/// one model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TreeModel {
    Oak,
    Silhouette,
}

/// One tree a node draws (issue #433): where its trunk's base block stands,
/// in world blocks; how tall its trunk is (which model of that height it is
/// drawn with); and how far the distance morph moves it at the end of its
/// node's band, in blocks -- the move of the ground under its trunk
/// (`cubara_world::mesh::NodeTree`), so the two ride the band together.
/// And how far it sweeps when its node is drawn late (issue #423,
/// [`crate::late`]), in blocks: **up**, its cell's envelope less the top it
/// stands on (`cubara_world::mesh::NodeTree::rise`), and **down**, that top
/// less its cell's lowest column (`NodeTree::drop`) -- the heights between
/// which the same tree stands at any finer level. `boxes`: a tree of a wood that
/// is far enough to be the fewer boxes of its two models
/// (`NodeTree::boxes`, `docs/BIOMES.md` §8.3). `look`: which of a wood's trees it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreePlacement {
    pub base: [i32; 3],
    pub height: i32,
    pub morph: i32,
    pub rise: i32,
    pub drop: i32,
    pub boxes: bool,
    pub look: TreeLook,
}

/// The shapes every tree model is built for, from `assets/structures`: the
/// oak's trunk heights, one model of each, and its canopy radius. In a world of
/// woods its crowns instead, two models each: of a few boxes, and of fewer
/// ([`TreePlacement::boxes`], [`crate::crowns`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeShapes {
    pub heights: RangeInclusive<i32>,
    pub canopy_radius: i32,
    /// The crowns of a world of woods.
    pub crowns: Option<Arc<Crowns>>,
}

impl Default for TreeShapes {
    /// Empty on purpose: no oak, no heights, no models.
    fn default() -> Self {
        Self {
            #[allow(clippy::reversed_empty_ranges)]
            heights: 1..=0,
            canopy_radius: 0,
            crowns: None,
        }
    }
}

impl TreeShapes {
    /// `oak.ron`'s own numbers, or no shape at all when the structure did
    /// not load -- a world with no tree data grows no trees
    /// (`cubara_world::TerrainBlocks::with_oak` has the same tolerance), so
    /// there is nothing to build a model for.
    pub fn of(structures: &StructureRegistry) -> Self {
        let shapes = structures.get("cubara:oak").map(|def| Self {
            heights: def.trunk.height.0..=def.trunk.height.1,
            canopy_radius: def.canopy.radius,
            crowns: structures.woods().cloned(),
        });
        shapes.unwrap_or_default()
    }

    /// How many shapes a tree has: one a trunk height, or one a form of crown.
    pub fn count(&self) -> usize {
        match &self.crowns {
            Some(crowns) => crowns.forms().count(),
            None => self.heights.clone().count(),
        }
    }

    /// How many models of each kind there are: one a shape, and in a world of woods
    /// after those one of fewer boxes a form.
    pub fn forms(&self) -> usize {
        self.count() * (1 + usize::from(self.crowns.is_some()))
    }

    /// Which of the [`forms`](Self::forms) draws `tree`.
    pub fn form(&self, tree: &TreePlacement) -> usize {
        debug_assert!(self.crowns.is_some() || !tree.boxes, "no such model");
        let boxes = usize::from(self.crowns.is_some() && tree.boxes);
        self.shape(tree.height, tree.look) + boxes * self.count()
    }

    /// Which shape a tree has: by its trunk, or in a world of woods by its crown.
    pub fn shape(&self, height: i32, look: TreeLook) -> usize {
        match &self.crowns {
            Some(crowns) => crowns.form_of(look),
            None => self.index(height),
        }
    }

    /// How far under its own foot the model of a tree stands, in blocks: a form of
    /// crown has one model, on the tallest trunk it has.
    pub fn sunk(&self, height: i32, look: TreeLook) -> i32 {
        let crown = self.crowns.as_ref().map(|crowns| crowns.get(look));
        crown.map_or(0, |crown| (crown.trunk().1 - height).max(0))
    }

    /// Which model draws a trunk `height` blocks tall: its index in
    /// [`heights`](Self::heights). Every placement comes from the same
    /// structure data, so a height outside the range is a bug; it is drawn
    /// as the nearest rather than not at all.
    pub fn index(&self, height: i32) -> usize {
        debug_assert!(
            self.heights.contains(&height),
            "a tree {height} blocks tall, outside the oak's {:?}",
            self.heights
        );
        (height.clamp(*self.heights.start(), *self.heights.end()) - self.heights.start()) as usize
    }

    /// The local bounding box the tallest tree occupies, relative to its
    /// own position (the trunk's base block) -- in continuous world-space
    /// extents, not `tree_bounds`' own block-*index* convention (its `max`
    /// names the highest solid block's index; that block's own far corner,
    /// in continuous space, is one past it, so the upper bound here is
    /// `tree_bounds`' `max` plus one on every axis; the lower bound needs no
    /// such adjustment, since a block's near corner *is* its index).
    ///
    /// What [`TreeArena::insert`] grows a node's culling AABB by: a canopy
    /// rising above the node's own terrain must not be culled while the
    /// ground under it sits just outside the frustum (issue #332 decision
    /// 2's follow-up -- a node's drawn geometry and its trees are not the
    /// same shape, and culling by the first alone can cut off the second).
    pub fn local_bounds(&self) -> (glam::Vec3, glam::Vec3) {
        if self.count() == 0 {
            return (glam::Vec3::ZERO, glam::Vec3::ZERO);
        }
        let (min, max) = match &self.crowns {
            None => cubara_voxel::tree_bounds(*self.heights.end(), self.canopy_radius),
            // (The trunk's foot can stand in the ground, where nothing is seen.)
            Some(crowns) => {
                let top = |c: &cubara_voxel::Crown| c.trunk().1 - 1 + c.rows().1;
                let (r, high) = (crowns.reach(), crowns.all().iter().map(top).max());
                ([-r, 0, -r], [r, high.unwrap_or(0), r])
            }
        };
        (
            glam::Vec3::new(min[0] as f32, min[1] as f32, min[2] as f32),
            glam::Vec3::new(
                max[0] as f32 + 1.0,
                max[1] as f32 + 1.0,
                max[2] as f32 + 1.0,
            ),
        )
    }
}

/// One tree-model vertex: a local position (the trunk's base block is
/// `(0, 0, 0)`), a face normal, this corner's own texel-tile coordinate (as
/// `mesh.wgsl`'s `u`/`v`), the texture-array layer to sample -- or a
/// negative value, meaning "untextured, use `color` instead" (the
/// silhouette's flat colours) -- that colour, and how open the corner is,
/// `0..=1`: what `trees.wgsl` lights it by, `mix(ao_floor, 1, open)`, as
/// `mesh.wgsl` lights a block (#433 item 3).
///
/// What a model is built, tested and measured in; the GPU is handed two faces' corners
/// at a time ([`TreeCorner`]).
///
/// Unpacked floats rather than `cubara_voxel::Vertex`'s packed 16 bytes:
/// a tree model is a few hundred vertices built once at startup, not a
/// greedy-meshed arena of millions, so there is nothing to amortise a packed
/// format against, and a flat layout keeps this module independent of the
/// arena's bit-packing scheme.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TreeVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub layer: f32,
    pub color: [f32; 3],
    pub open: f32,
    /// 1 for a corner on its quad's upper edge that does not look down -- a
    /// top face's every corner, a wall's top two -- else 0 ([`mark_upper`]):
    /// what `trees.wgsl`'s `vs_late` lifts when the tree's node is drawn
    /// late (issue #423), while it lowers every other corner, so the tree
    /// is drawn swept over every height it can stand at between its cell's
    /// lowest column and its envelope. `vs_main`, which draws every resting
    /// frame, does not read it.
    pub upper: f32,
}

/// One instance: where the model's local origin (the trunk's base block)
/// stands, **relative to its node's origin**, and one packed word: that
/// node's slot in the `node_origins` storage buffer (`crate::arena`) and the
/// distance morph's level and lift (#433) -- `trees.wgsl` adds the origin
/// the way `mesh.wgsl` places a packed vertex, and moves the tree with the
/// ground under it.
///
/// Node-relative rather than absolute (issue #379 decision 2, after review
/// finding F16): the render anchor moves every 2,048 blocks of travel, and
/// when it does, every absolute position the GPU holds has to be rewritten.
/// With the instances relative to their node, a rebase rewrites one `vec4`
/// per resident node (`ChunkArena::rebase`) and nothing per instance; this
/// buffer is only ever rewritten when the set of *contributing nodes*
/// changes (`TreeArena::prepare`), exactly as before.
///
/// The word is laid out as `cubara_voxel::Vertex`'s word 2 lays out the
/// same three things: node index in bits 0-15, the morph's level in 20-21,
/// its lift at full morph in 22-31, signed, in steps of
/// [`cubara_voxel::MORPH_DELTA_STEP`] -- so `trees.wgsl` reads them with
/// `mesh.wgsl`'s own shifts.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TreeInstance {
    pub position: [f32; 3],
    pub packed: u32,
    /// How far the tree sweeps when its node is drawn late, in blocks: up
    /// ([`TreePlacement::rise`]) and down ([`TreePlacement::drop`], issue
    /// #423). `trees.wgsl`'s `vs_late` lifts the model's upper corners by
    /// the first and lowers the others by the second, times how late the
    /// node stands; `vs_main`, which draws every resting frame, reads
    /// neither.
    pub sweep: [f32; 2],
}

const NODE_INDEX_MASK: u32 = 0xFFFF;
/// How a tree of a wood is turned and how green it is ([`TreeLook`]): two bits each.
const TURN_SHIFT: u32 = 16;
const SHADE_SHIFT: u32 = 18;
const MORPH_LEVEL_SHIFT: u32 = 20;
const MORPH_DELTA_SHIFT: u32 = 22;
/// The lift's range, in steps: ten signed bits.
const MORPH_DELTA_STEPS: RangeInclusive<i32> = -512..=511;

impl TreeInstance {
    /// An instance at `position` (relative to its node) of the node in
    /// slot `node_index`, lifted `morph` blocks at the end of the band of
    /// `morph_level`.
    pub fn new(position: [f32; 3], node_index: u32, morph_level: u32, morph: i32) -> Self {
        debug_assert!(node_index <= NODE_INDEX_MASK, "node index out of range");
        let steps = (morph as f32 / cubara_voxel::MORPH_DELTA_STEP).round() as i32;
        debug_assert!(
            MORPH_DELTA_STEPS.contains(&steps),
            "a tree's morph of {morph} blocks does not fit its ten bits"
        );
        let steps = steps.clamp(*MORPH_DELTA_STEPS.start(), *MORPH_DELTA_STEPS.end());
        Self {
            position,
            packed: (node_index & NODE_INDEX_MASK)
                | ((morph_level & 0b11) << MORPH_LEVEL_SHIFT)
                | ((steps as u32) << MORPH_DELTA_SHIFT),
            sweep: [0.0; 2],
        }
    }

    /// This instance sweeping `rise` blocks up and `drop` blocks down when
    /// its node is drawn late (issue #423).
    pub fn with_sweep(self, rise: i32, drop: i32) -> Self {
        Self {
            sweep: [rise.max(0) as f32, drop.max(0) as f32],
            ..self
        }
    }

    /// This instance as a tree of a wood looks: turned about its trunk, its leaves in
    /// their shade. The lone oak's look changes nothing.
    pub fn with_look(self, look: TreeLook) -> Self {
        let (turn, shade) = (u32::from(look.turn & 3), u32::from(look.shade & 3));
        Self {
            packed: self.packed | turn << TURN_SHIFT | shade << SHADE_SHIFT,
            ..self
        }
    }

    pub fn node_index(self) -> u32 {
        self.packed & NODE_INDEX_MASK
    }

    pub fn morph_level(self) -> u32 {
        (self.packed >> MORPH_LEVEL_SHIFT) & 0b11
    }

    /// The lift at full morph, in blocks: the arithmetic shift carries the
    /// sign, as `trees.wgsl`'s does.
    pub fn morph(self) -> f32 {
        ((self.packed as i32) >> MORPH_DELTA_SHIFT) as f32 * cubara_voxel::MORPH_DELTA_STEP
    }
}

/// A model's CPU-side triangle data, before it goes to the GPU.
#[derive(Clone, Debug, Default)]
pub struct TreeModelMesh {
    pub vertices: Vec<TreeVertex>,
    pub indices: Vec<u32>,
}

/// One flat quad, its corners ordered so it winds counter-clockwise seen
/// from outside -- the tree pipeline's `front_face: Ccw` / `cull_mode:
/// Back` -- whatever order they were given in (checked by cross product in
/// this module's tests).
fn push_quad(
    mesh: &mut TreeModelMesh,
    mut corners: [[f32; 3]; 4],
    normal: [f32; 3],
    color: [f32; 3],
    open: f32,
) {
    let v = corners.map(glam::Vec3::from);
    if (v[1] - v[0])
        .cross(v[2] - v[0])
        .dot(glam::Vec3::from(normal))
        < 0.0
    {
        corners.reverse();
    }
    let base = mesh.vertices.len() as u32;
    for position in corners {
        mesh.vertices.push(TreeVertex {
            position,
            normal,
            uv: [0.0, 0.0],
            layer: -1.0,
            color,
            open,
            upper: 0.0,
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// The real oak with a trunk `height` blocks tall, meshed from
/// `assets/structures/oak.ron` with the same voxel mesher a level-0 tree is
/// built with (decision 3): local positions are block coordinates relative
/// to the trunk's base block, so an instance at a tree site's
/// `(x, base, z)` lands exactly where the real voxel trunk would. `None` if
/// the structure or any of its blocks is missing -- same tolerance
/// [`cubara_world::TerrainBlocks::with_oak`] has, for a world with no tree
/// data yet.
///
/// **One model per height** (#433 item 2): the tree's own trunk height, as
/// `tree_part_at` grows it, rather than one representative height whose
/// canopy jumped a block up or down at the 160 m edge.
///
/// **With level 0's shade** (#433 item 3): the mesher bakes AO by the corner
/// rule a level-0 tree's faces get (`cubara_voxel::face_ao_of`), and every
/// vertex keeps it as its openness ([`cubara_voxel::Vertex::openness`]).
/// The tree is meshed standing on a layer of the first block it grows on, so the
/// foot of its trunk is shaded as level 0 shades it on level ground; that
/// layer's own faces (everything at or under the tree's foot) are left out.
pub fn build_oak_mesh(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    height: i32,
) -> Option<TreeModelMesh> {
    let def = structures.get("cubara:oak")?;
    let log = registry.id_of(&def.trunk.block)?;
    let leaves = registry.id_of(&def.canopy.block)?;
    let ground = registry.id_of(def.grows_on.first()?)?;
    let r = def.canopy.radius;
    let bounds = cubara_voxel::tree_bounds(height, r);
    let part =
        |[dx, dy, dz]: [i32; 3]| cubara_voxel::tree_part_at(dx.abs(), dz.abs(), dy, height, r);
    let blocks = [log, leaves, ground];
    Some(tree_mesh(registry, layer_of, bounds, blocks, part))
}

/// A tree meshed by the voxel mesher on the block it grows on: `part` says what is in
/// each cell of `(min, max)`, from the trunk's base block, and `blocks` what a trunk,
/// leaves and the ground are.
pub(crate) fn tree_mesh(
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    (min, max): ([i32; 3], [i32; 3]),
    [log, leaves, ground]: [BlockId; 3],
    part: impl Fn([i32; 3]) -> Option<cubara_voxel::TreePart>,
) -> TreeModelMesh {
    // One row under the tree's own box: the ground it stands on.
    let floor = min[1] - 1;
    // No test pins these three `+ 1`s individually (`check-tests-can-fail.sh`
    // found the middle one survive a `+1` -> `+2` mutation): `tree_part_at`
    // only ever returns `Some` inside `tree_bounds`' own box, so a lattice
    // sized *larger* than necessary samples extra all-air cells at the
    // excess rows/columns -- the mesher emits no faces for those, so the
    // model's actual triangles are unaffected either way. A lattice sized
    // *smaller* than `tree_bounds` would be a real bug (a clipped canopy),
    // and `every_model_is_its_tree_to_the_block` would see it.
    let dims = [
        (max[0] - min[0] + 1) as usize,
        (max[1] - floor + 1) as usize,
        (max[2] - min[2] + 1) as usize,
    ];
    let chunk = AnisoChunk::from_fn(dims, [1, 1, 1], |x, y, z| {
        let dx = x as i32 + min[0];
        let dy = y as i32 + floor;
        let dz = z as i32 + min[2];
        if dy < min[1] {
            return ground;
        }
        match part([dx, dy, dz]) {
            Some(cubara_voxel::TreePart::Trunk | cubara_voxel::TreePart::Bough) => log,
            Some(cubara_voxel::TreePart::Canopy) => leaves,
            None => BlockId::AIR,
        }
    });
    let ctx = MeshContext { registry, layer_of };
    // Nothing outside the lattice: no border face is covered and no skirt
    // is laid; out of it is air, for the faces and for their AO alike.
    let mesh = chunk.build_mesh_with_neighbours(&ctx, |_, _, _| false, |_, _, _| false);
    let mut out = TreeModelMesh::default();
    for six in mesh.indices.chunks(6) {
        let base = *six.iter().min().expect("six indices") as usize;
        let corners = &mesh.vertices[base..base + 4];
        // The ground's faces: its top, under the tree's foot, and its sides.
        if corners.iter().all(|v| v.y() as i32 + floor <= min[1]) {
            continue;
        }
        let first = out.vertices.len() as u32;
        out.vertices.extend(corners.iter().map(|v| TreeVertex {
            position: [
                v.x() as f32 + min[0] as f32,
                v.y() as f32 + floor as f32,
                v.z() as f32 + min[2] as f32,
            ],
            normal: v.face().normal(),
            // One tile a block, from where the corner stands in the
            // lattice (`Vertex::tile`); the sampler repeats.
            uv: [v.tile().0 as f32, v.tile().1 as f32],
            layer: v.tex_layer() as f32,
            color: [1.0, 1.0, 1.0],
            open: v.openness(),
            upper: 0.0,
        }));
        // The quad as the mesher triangulated it (its diagonal follows its
        // AO), moved to where its corners now are.
        out.indices
            .extend(six.iter().map(|&i| first + (i - base as u32)));
    }
    mark_upper(&mut out);
    out
}

/// Mark every corner of `model` that a late node's tree lifts (issue #423,
/// [`TreeVertex::upper`]): per quad, the corners on its upper edge, unless
/// the face looks down. Lifting those by `d` and lowering the rest by `e`
/// draws the tree swept over every height from `e` under where it stands to
/// `d` above -- each vertical line through the oak meets it in one run of
/// blocks (trunk under canopy, layers narrowing upward), whose foot sinks
/// and whose top rises -- so a late node's tree hides at least what its
/// finer replacement's does, standing anywhere between its cell's lowest
/// column and its envelope. (Lifted only, as first built, it left a finer
/// tree that stands *lower* bare under the late tree's lowest leaves.)
pub fn mark_upper(model: &mut TreeModelMesh) {
    for six in model.indices.chunks(6) {
        let mut corners: Vec<u32> = six.to_vec();
        corners.sort_unstable();
        corners.dedup();
        let top = corners
            .iter()
            .map(|&i| model.vertices[i as usize].position[1])
            .fold(f32::MIN, f32::max);
        for i in corners {
            let v = &mut model.vertices[i as usize];
            v.upper = (v.normal[1] >= 0.0 && v.position[1] == top) as u32 as f32;
        }
    }
}

/// One quad of an oak model, as the silhouette and the far trees read it:
/// the face direction (+X -X +Y -Y +Z -Z, `Face` order), the plane it lies
/// in, its texture layer, its rectangle on the plane's two other axes (`lo`
/// to `hi`, in blocks, along `(axis + 1) % 3` and `(axis + 2) % 3`), and the
/// mean of its openness over the two triangles it is drawn as.
pub(crate) struct OakQuad {
    pub(crate) dir: usize,
    pub(crate) plane: i32,
    pub(crate) layer: u32,
    pub(crate) lo: [i32; 2],
    pub(crate) hi: [i32; 2],
    pub(crate) open: f64,
}

/// `oak`'s quads ([`OakQuad`]), a tree's as the voxel mesher makes it.
pub(crate) fn model_quads(oak: &TreeModelMesh) -> impl Iterator<Item = OakQuad> + '_ {
    oak.indices.chunks(6).map(|six| {
        let base = *six.iter().min().expect("six indices") as usize;
        let vs = &oak.vertices[base..base + 4];
        let n = vs[0].normal;
        let axis = (0..3).find(|&a| n[a] != 0.0).expect("an axis-aligned face");
        let dir = 2 * axis + usize::from(n[axis] < 0.0);
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let lo = |a: usize| {
            vs.iter()
                .map(|p| p.position[a])
                .fold(f32::MAX, f32::min)
                .round() as i32
        };
        let hi = |a: usize| {
            vs.iter()
                .map(|p| p.position[a])
                .fold(f32::MIN, f32::max)
                .round() as i32
        };
        // The quad's mean openness over the two triangles it is drawn as:
        // the corners on the shared diagonal count in both.
        let o: Vec<f64> = vs.iter().map(|p| p.open as f64).collect();
        let open = if six[0] as usize == base {
            (2.0 * (o[0] + o[2]) + o[1] + o[3]) / 6.0
        } else {
            (2.0 * (o[1] + o[3]) + o[0] + o[2]) / 6.0
        };
        OakQuad {
            dir,
            plane: vs[0].position[axis].round() as i32,
            layer: vs[0].layer as u32,
            lo: [lo(u), lo(v)],
            hi: [hi(u), hi(v)],
            open,
        }
    })
}

/// **How open the oak is, per face direction and texture**: the area mean
/// of its quads' openness (`+X -X +Y -Y +Z -Z`, `Face` order, by texture
/// layer). What the silhouette shades each of its flat colours by
/// ([`build_silhouette_mesh`]), and so what the far trees' stand-in shades
/// its faces by (`crate::far_trees`, #433 item 1): one table for both.
pub fn oak_shades(oak: &TreeModelMesh) -> BTreeMap<(usize, u32), f32> {
    let mut sums: BTreeMap<(usize, u32), (f64, f64)> = BTreeMap::new();
    for q in model_quads(oak) {
        let area = ((q.hi[0] - q.lo[0]) * (q.hi[1] - q.lo[1])) as f64;
        let s = sums.entry((q.dir, q.layer)).or_default();
        s.0 += area;
        s.1 += q.open * area;
    }
    sums.into_iter()
        .map(|(k, (area, open))| (k, (open / area) as f32))
        .collect()
}

/// **The oak's own outline in flat colours** (#433 item 4): `oak`'s surface
/// -- the same faces, so the same silhouette from every side -- merged into
/// as few quads as it takes, each face direction and texture one flat
/// colour: the texture's mean (`colour_of(layer)`), shaded by the mean of
/// the oak's openness over those faces. `trees.wgsl` lights a vertex by
/// `mix(ao_floor, 1, open)`, which is linear in `open`, so each direction's
/// area-weighted colour is the oak's exactly: what level 2 shows of a tree
/// in the mean, per direction, level 3 shows too.
///
/// It is what level 3 draws (a tree there is a few pixels tall, under the
/// size a texture or an AO gradient shows at). The two boxes it replaced
/// had the same size but a square canopy, so the outline changed at the
/// 512 m edge, in flat colours that were not the oak's.
pub fn build_silhouette_mesh(
    oak: &TreeModelMesh,
    colour_of: &dyn Fn(u32) -> [f32; 3],
) -> TreeModelMesh {
    // Per face direction (+X -X +Y -Y +Z -Z, `Face` order), the plane, and
    // the texture: the unit cells the oak's quads cover there.
    type Key = (usize, i32, u32);
    let mut cells: BTreeMap<Key, std::collections::BTreeSet<(i32, i32)>> = BTreeMap::new();
    for q in model_quads(oak) {
        let set = cells.entry((q.dir, q.plane, q.layer)).or_default();
        for a in q.lo[0]..q.hi[0] {
            for b in q.lo[1]..q.hi[1] {
                set.insert((a, b));
            }
        }
    }
    let shade = oak_shades(oak);
    let mut out = TreeModelMesh::default();
    for ((dir, plane, layer), mut set) in cells {
        let axis = dir / 2;
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut normal = [0.0f32; 3];
        normal[axis] = if dir % 2 == 0 { 1.0 } else { -1.0 };
        let open = shade[&(dir, layer)];
        let colour = colour_of(layer);
        // Greedy rectangles: the first cell left, as far along `u` as the
        // row runs, then as many rows along `v` as run as far.
        while let Some(&(a0, b0)) = set.iter().next() {
            let mut a1 = a0 + 1;
            while set.contains(&(a1, b0)) {
                a1 += 1;
            }
            let mut b1 = b0 + 1;
            while (a0..a1).all(|a| set.contains(&(a, b1))) {
                b1 += 1;
            }
            for b in b0..b1 {
                for a in a0..a1 {
                    set.remove(&(a, b));
                }
            }
            let corner = |a: i32, b: i32| {
                let mut p = [0.0f32; 3];
                p[axis] = plane as f32;
                p[u] = a as f32;
                p[v] = b as f32;
                p
            };
            push_quad(
                &mut out,
                [
                    corner(a0, b0),
                    corner(a1, b0),
                    corner(a1, b1),
                    corner(a0, b1),
                ],
                normal,
                colour,
                open,
            );
        }
    }
    mark_upper(&mut out);
    out
}

/// Every model of both kinds, CPU-side, one per trunk height in
/// [`TreeShapes::heights`]: what [`build_tree_models`] uploads, and what
/// `tests/lod_consistency` measures. Empty when the oak's data is missing.
pub fn tree_model_meshes(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
) -> (Vec<TreeModelMesh>, Vec<TreeModelMesh>) {
    if structures.woods().is_some() {
        // Both kinds the same: a wood's crowns as boxes, and as fewer.
        let of = |n| crate::crowns::models(registry, structures, layer_of, n);
        let all = [of(cubara_voxel::NEAR_BY), of(cubara_voxel::WIDE_BY)].concat();
        return (all.clone(), all);
    }
    let names = registry.texture_names();
    let colour_of = |layer: u32| {
        names
            .iter()
            .find(|name| layer_of(name) == layer)
            .and_then(|name| crate::materials::mean_color(name))
            .unwrap_or([0.5, 0.5, 0.5])
    };
    let oaks: Option<Vec<TreeModelMesh>> = TreeShapes::of(structures)
        .heights
        .map(|h| build_oak_mesh(registry, structures, layer_of, h))
        .collect();
    let oaks = oaks.unwrap_or_default();
    let silhouettes = oaks
        .iter()
        .map(|oak| build_silhouette_mesh(oak, &colour_of))
        .collect();
    (oaks, silhouettes)
}

/// One corner of one face as the GPU reads it: a [`TreeVertex`] without what its
/// [`TreeCorner`] says of it already.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TreeFaceCorner {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub layer: f32,
    pub open: f32,
    pub color: [f32; 3],
}

impl TreeFaceCorner {
    fn of(v: &TreeVertex) -> Self {
        Self {
            position: v.position,
            uv: v.uv,
            layer: v.layer,
            open: v.open,
            color: v.color,
        }
    }
}

/// One corner of a slot ([`face_slots`]): what it is on the slot's face that looks along
/// its axis' positive way, and on the one that looks the other way. `trees.wgsl`'s
/// `facing` takes the one on the eye's side.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TreeCorner {
    pub faces: [TreeFaceCorner; 2],
    /// The axis the faces lie across (0, 1 or 2), and where along it the eye goes over
    /// from the one face to the other.
    pub slot: [f32; 2],
    /// Each face's [`TreeVertex::upper`].
    pub upper: [f32; 2],
}

/// A model as the GPU is handed it ([`face_slots`]): four corners and two triangles a slot.
#[derive(Clone, Debug, Default)]
pub struct TreeSlots {
    pub corners: Vec<TreeCorner>,
    pub indices: Vec<u32>,
}

/// **A model as slots of two faces that the eye never sees both** (#365): one looks along
/// an axis' positive way, the other the opposite way and does not lie past it, so that no
/// eye is in front of the one and of the other. `trees.wgsl` draws the face on the eye's
/// side, and a tree is handed over as half its faces: what is left out looks away from the
/// eye, where it was culled before, and no pixel changes. A face without a partner has a
/// slot to itself.
///
/// The faces of each way keep the model's order: of two boxes of a crown whose faces lie in
/// one plane, the first drawn is the one that shows.
///
/// With `each_its_own` no two share a slot: every face is handed over, as `--bench gate` may
/// ask to hold it beside this ([`TreesDrawn`]).
pub fn face_slots(model: &TreeModelMesh, each_its_own: bool) -> TreeSlots {
    type Face = [TreeVertex; 4];
    let mut out = TreeSlots::default();
    let axis_of = |face: &Face| {
        let n = face[0].normal;
        (0..3).find(|&a| n[a] != 0.0).expect("a face along an axis")
    };
    let mut slot = |plus: &Face, minus: &Face| {
        let axis = axis_of(plus);
        let turns_at = (plus[0].position[axis] + minus[0].position[axis]) / 2.0;
        let first = out.corners.len() as u32;
        out.corners.extend((0..4).map(|k| TreeCorner {
            faces: [&plus[k], &minus[k]].map(TreeFaceCorner::of),
            slot: [axis as f32, turns_at],
            upper: [plus[k].upper, minus[k].upper],
        }));
        out.indices.extend([0, 1, 2, 0, 2, 3].map(|k| first + k));
    };
    // Per axis, the faces that look its positive way and those that look the other.
    let mut ways: [[Vec<Face>; 2]; 3] = Default::default();
    for six in model.indices.chunks(6) {
        // Both triangles from the quad's first corner, along the diagonal its shade asked for.
        let &[a, b, c, again, opposite, d] = six else {
            panic!("a face is two triangles");
        };
        assert_eq!(
            (a, c),
            (again, opposite),
            "two triangles along one diagonal"
        );
        let face = [a, b, c, d].map(|i| model.vertices[i as usize]);
        if each_its_own {
            slot(&face, &face);
        } else {
            let axis = axis_of(&face);
            ways[axis][usize::from(face[0].normal[axis] < 0.0)].push(face);
        }
    }
    for (axis, [plus, minus]) in ways.iter().enumerate() {
        let (mut plus, mut minus) = (plus.as_slice(), minus.as_slice());
        loop {
            let place = |face: &Face| face[0].position[axis];
            match (plus.split_first(), minus.split_first()) {
                (Some((p, ps)), Some((m, ms))) if place(m) <= place(p) => {
                    slot(p, m);
                    (plus, minus) = (ps, ms);
                }
                (Some((p, ps)), _) => {
                    slot(p, p);
                    plus = ps;
                }
                (None, Some((m, ms))) => {
                    slot(m, m);
                    minus = ms;
                }
                (None, None) => break,
            }
        }
    }
    out
}

/// **How the trees beyond the first ring are drawn** (#365): the game's way is
/// [`GAME`](Self::GAME), and `--bench gate` may ask for another to hold beside it
/// ([`crate::SceneRenderer::draw_trees_as`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreesDrawn {
    /// Of a model the faces on the eye's side alone are handed over ([`face_slots`]).
    pub toward_the_eye: bool,
    /// The haze is worked out at the corners of a face, not at every pixel of it.
    pub haze_at_corners: bool,
}

impl TreesDrawn {
    pub const GAME: TreesDrawn = TreesDrawn {
        toward_the_eye: true,
        haze_at_corners: true,
    };
}

/// One model's GPU buffers, uploaded once and never rewritten.
pub struct TreeModelGpu {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
}

fn upload_model(device: &wgpu::Device, queue: &wgpu::Queue, mesh: &TreeSlots) -> TreeModelGpu {
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tree-model-vertices"),
        size: (mesh.corners.len().max(1) * std::mem::size_of::<TreeCorner>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !mesh.corners.is_empty() {
        queue.write_buffer(&vertex_buffer, 0, bytemuck::cast_slice(&mesh.corners));
    }
    let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tree-model-indices"),
        size: (mesh.indices.len().max(1) * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !mesh.indices.is_empty() {
        queue.write_buffer(&index_buffer, 0, bytemuck::cast_slice(&mesh.indices));
    }
    TreeModelGpu {
        vertex_buffer,
        index_buffer,
        index_count: mesh.indices.len() as u32,
    }
}

/// Every model's GPU buffers, built once when the renderer starts
/// ([`crate::SceneRenderer::new`]): per kind, one per trunk height, in
/// [`TreeShapes::form`] order -- the order [`TreeArena`]'s ranges
/// are in. Both empty only when `assets/structures/oak.ron`'s data is
/// missing, and then no tree is ever placed either.
pub struct TreeModels {
    pub oak: Vec<TreeModelGpu>,
    pub silhouette: Vec<TreeModelGpu>,
}

impl TreeModels {
    /// The models of `kind`, by [`TreeShapes::form`].
    pub fn of(&self, kind: TreeModel) -> &[TreeModelGpu] {
        match kind {
            TreeModel::Oak => &self.oak,
            TreeModel::Silhouette => &self.silhouette,
        }
    }
}

/// Build [`TreeModels`] from the already-loaded registry/structures this
/// renderer's other startup code resolved -- no new file I/O beyond what
/// [`crate::render::load_mesh_assets`]'s caller already does for the block
/// registry; this loads `assets/structures` itself, the same file
/// `cubara_server::assets::load_structure_registry` loads for the live
/// streaming glue, since `cubara-render` cannot depend on either that crate
/// or `cubara-world` (Rule 3) to share the already-loaded one.
///
/// `each_its_own`: with every face in a slot to itself ([`face_slots`]).
pub fn build_tree_models(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    each_its_own: bool,
) -> TreeModels {
    let (oaks, silhouettes) = tree_model_meshes(registry, structures, layer_of);
    let upload = |models: &[TreeModelMesh]| {
        let models = models.iter().map(|m| face_slots(m, each_its_own));
        models.map(|m| upload_model(device, queue, &m)).collect()
    };
    TreeModels {
        oak: upload(&oaks),
        silhouette: upload(&silhouettes),
    }
}

/// Grow-on-demand instance buffer bookkeeping, one per model kind -- the
/// same "grow and keep the new capacity" shape `SceneRenderer`'s figure
/// vertex buffer already uses -- and which of its instances each height's
/// model draws.
struct InstanceBuffer {
    buffer: Option<wgpu::Buffer>,
    capacity: usize,
    /// Per model (in [`TreeShapes::form`] order), the instances that model
    /// draws: consecutive, in that order.
    ranges: Vec<Range<u32>>,
}

/// One instance in the buffer, in bytes.
const INSTANCE_BYTES: usize = std::mem::size_of::<TreeInstance>();

/// What one [`InstanceBuffer::upload`] did: the instances it wrote, and how
/// long laying them out and copying them took against handing them to the
/// queue ([`TreeWork`]).
#[derive(Clone, Copy, Default)]
struct Uploaded {
    instances: u32,
    flatten: Duration,
    upload: Duration,
}

/// Where each trunk height's instances go in one buffer: `ranges` becomes,
/// per height, the consecutive range `slices(height, ..)` fills, one height
/// after the other. Returns how many instances that is in all.
///
/// `slices(h, run)` calls `run` with each run of height `h`'s instances, in
/// the order they are drawn in: the one description of a list that both
/// this and [`fill`] read, so the ranges and the bytes cannot disagree.
fn lay_out(
    ranges: &mut Vec<Range<u32>>,
    heights: usize,
    slices: &impl Fn(usize, &mut dyn FnMut(&[TreeInstance])),
) -> u32 {
    ranges.clear();
    let mut start = 0u32;
    for h in 0..heights {
        let mut n = 0u32;
        slices(h, &mut |run| n += run.len() as u32);
        ranges.push(start..start + n);
        start += n;
    }
    start
}

/// Copy the list [`lay_out`] measured to where it goes: `put(at, run)` is
/// called with each run and the index of its first instance in the buffer,
/// every height's runs one after the other from its range's start. One copy
/// of every instance and no allocation: the destination is whatever `put`
/// writes to -- the queue's own staging memory in
/// [`InstanceBuffer::upload`], a `Vec` in the tests
/// ([`TreeArena::listed`]).
fn fill(
    ranges: &[Range<u32>],
    slices: &impl Fn(usize, &mut dyn FnMut(&[TreeInstance])),
    put: &mut impl FnMut(usize, &[TreeInstance]),
) {
    for (h, range) in ranges.iter().enumerate() {
        let mut at = range.start as usize;
        slices(h, &mut |run| {
            if !run.is_empty() {
                put(at, run);
                at += run.len();
            }
        });
    }
}

impl InstanceBuffer {
    const fn new() -> Self {
        Self {
            buffer: None,
            capacity: 0,
            ranges: Vec::new(),
        }
    }

    /// Upload the list `slices` describes ([`lay_out`]) -- per height, its
    /// instances, one height after the other.
    ///
    /// **Written once, into the queue's staging memory** (#392 decision 3,
    /// "flatten into a reused buffer without reallocation"): the old path
    /// pushed every instance into a `Vec` per height, concatenated those
    /// into another, and had `write_buffer` copy that a third time -- three
    /// copies and `heights + 1` allocations, growing as they filled, on
    /// every frame the contributing set changed, which under a turning
    /// camera is nearly every frame. `write_buffer_with` hands out the
    /// staging memory itself, and each node's instances are filed per
    /// height already ([`TreeNode::of_height`]), so a node's are one
    /// `memcpy` per height straight to where the GPU copy reads them. The
    /// same bytes in the same order as before
    /// (`the_list_is_the_one_the_old_flatten_made_over_1000_frusta`).
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        heights: usize,
        slices: impl Fn(usize, &mut dyn FnMut(&[TreeInstance])),
    ) -> Uploaded {
        let started = Instant::now();
        let total = lay_out(&mut self.ranges, heights, &slices) as usize;
        let Some(size) = wgpu::BufferSize::new((total * INSTANCE_BYTES) as u64) else {
            // Nothing to draw: the ranges are empty, and say so.
            return Uploaded::default();
        };
        // Reuse the existing GPU buffer whenever it already has room,
        // rather than allocating a new one on every call --
        // `check-tests-can-fail.sh` found this condition survive an "always
        // reallocate" mutation: the difference is GPU buffer *identity*
        // across calls, which nothing in this module's test surface can
        // observe without instrumenting wgpu itself.
        if self.buffer.is_none() || total > self.capacity {
            self.capacity = total.next_power_of_two();
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tree-instances"),
                size: (self.capacity * INSTANCE_BYTES) as u64,
                // `COPY_SRC` for the test that reads the list back
                // (`tests/tree_culling.rs`); nothing else copies from it.
                usage: wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }));
        }
        let buffer = self.buffer.as_ref().expect("just ensured");
        let staging = Instant::now();
        // `None` is a write the device refused, and has reported itself;
        // then nothing is drawn rather than whatever the buffer held.
        let Some(mut view) = queue.write_buffer_with(buffer, 0, size) else {
            self.ranges.clear();
            return Uploaded::default();
        };
        let copying = Instant::now();
        fill(&self.ranges, &slices, &mut |at, run| {
            view.slice(at * INSTANCE_BYTES..(at + run.len()) * INSTANCE_BYTES)
                .copy_from_slice(bytemuck::cast_slice(run));
        });
        let copied = Instant::now();
        // Dropping the view is what queues the copy to the buffer.
        drop(view);
        Uploaded {
            instances: total as u32,
            flatten: (staging - started) + (copied - copying),
            upload: (copying - staging) + copied.elapsed(),
        }
    }

    /// The buffer and each height's range of it, or `None` with nothing to
    /// draw.
    fn instances(&self) -> Option<(&wgpu::Buffer, &[Range<u32>])> {
        self.buffer
            .as_ref()
            .filter(|_| self.ranges.iter().any(|r| !r.is_empty()))
            .map(|b| (b, self.ranges.as_slice()))
    }
}

/// One model's instances: the buffer, and the nodes it was last written
/// from.
struct ModelList {
    buffer: InstanceBuffer,
    /// The node ids [`TreeArena::prepare`] found contributing this model's
    /// instances when it last wrote the buffer, in the same (fixed,
    /// `NodeId`-ordered) order they were visited in -- so two calls' lists
    /// compare equal exactly when the same nodes passed the frustum test
    /// both times, with nothing having to hash or sort anything to find
    /// out. When they do, `prepare` writes nothing for this model.
    contributors: Vec<NodeId>,
    /// This frame's, kept for its capacity: no allocation per frame.
    next: Vec<NodeId>,
    /// A node in `contributors` was inserted again since the buffer was
    /// written -- replaced, or removed and put back -- or every node was
    /// dropped ([`TreeArena::clear`]): the same ids no longer mean the same
    /// instances, so the next `prepare` writes the buffer whether the ids
    /// changed or not.
    stale: bool,
}

impl ModelList {
    const fn new() -> Self {
        Self {
            buffer: InstanceBuffer::new(),
            contributors: Vec::new(),
            next: Vec::new(),
            stale: false,
        }
    }

    /// `id`'s instances changed: if the buffer holds them, it is stale.
    /// `contributors` is in `NodeId` order, so this is a binary search --
    /// and a node the buffer does not hold (off screen, the common case
    /// while streaming) costs no rewrite.
    fn touch(&mut self, id: NodeId) {
        if self.contributors.binary_search(&id).is_ok() {
            self.stale = true;
        }
    }
}

/// **What the last [`TreeArena::prepare`] did, and what each part of it
/// took** (#392 decision 3): the frustum test over the tree-bearing nodes
/// (`cull`), laying out and copying the contributing nodes' instances
/// (`flatten`), and handing them to the queue (`upload`) -- the three
/// `--bench` prints, so the part that costs is measured before a lever is
/// chosen for it. The counts are the work itself, which a test can assert
/// where a time cannot be: `rebuilt` and `instances` are 0 on every frame
/// the contributing set did not change and no contributing node was
/// inserted again or the arena cleared since the list was written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeWork {
    pub cull: Duration,
    pub flatten: Duration,
    pub upload: Duration,
    /// Tree-bearing resident nodes tested against the frustum.
    pub tested: u32,
    /// Those of them in it: the nodes whose trees are drawn.
    pub contributing: u32,
    /// Models (of two) whose instance list was written again.
    pub rebuilt: u32,
    /// Instances written for them.
    pub instances: u32,
}

impl std::ops::AddAssign for TreeWork {
    /// Over several frames: every part and every count summed.
    fn add_assign(&mut self, more: Self) {
        self.cull += more.cull;
        self.flatten += more.flatten;
        self.upload += more.upload;
        self.tested += more.tested;
        self.contributing += more.contributing;
        self.rebuilt += more.rebuilt;
        self.instances += more.instances;
    }
}

/// Per-node tree positions, by resident node: what each resident node
/// contributed, plus a culling AABB that encloses *both* the node's own
/// terrain and every one of its trees (not the terrain's AABB alone --
/// issue #332 decision 2's follow-up: a canopy rising above the node's
/// drawn ground must stay visible even on a frame where that ground itself
/// is just outside the frustum, or a tree whose base is off-screen but
/// whose crown is not would pop at the screen edge). Dropping or replacing
/// a node drops exactly its own trees and nothing else's.
///
/// **Only drawn (frustum-visible) nodes contribute** (decision 2) --
/// [`prepare`](Self::prepare) re-filters `by_node` by the *same* frustum
/// test [`crate::arena::ChunkArena::prepare`] culls the terrain with
/// (`Frustum::intersects_aabb`, called here rather than reimplemented,
/// `ARCHITECTURE.md` Rule 5), every frame a camera is rendered from. That
/// visibility test runs unconditionally every frame (it has to: the camera
/// can move), but copying the surviving instances to the GPU does not --
/// `prepare` only does that when the actual *set* of contributing nodes
/// changed since the last call, which on a still camera (plenty of real
/// play) is never, and then in one copy ([`InstanceBuffer::upload`], #392).
/// See [`ModelList::contributors`].
pub struct TreeArena {
    by_node: BTreeMap<NodeId, TreeNode>,
    /// The trunk heights there are models of, and how far the tallest tree
    /// reaches from its own position -- `(min, max)` offsets added to a
    /// node's own AABB, over every tree it contributes, in
    /// [`insert`](Self::insert). Fixed for the arena's whole lifetime.
    shapes: TreeShapes,
    local_bounds: (glam::Vec3, glam::Vec3),
    /// The render anchor every node's culling box is relative to -- the
    /// same one the `ChunkArena` whose `node_origins` the instances index
    /// has, since the two are rebased together (`crate::anchor`).
    anchor: Anchor,
    oak: ModelList,
    silhouette: ModelList,
    /// What the last [`prepare`](Self::prepare) did ([`TreeWork`]).
    work: TreeWork,
    /// The trees of the far terrain's stand-in for a strip of the voxels'
    /// box still loading ([`StandInTrees`], #459).
    standin: StandInTrees,
}

/// **The trees of the far terrain's stand-in** (`docs/PHASE3_ARCHITECTURE.md`
/// §9.11, #459): while a strip of the voxels' box waits for its nodes, the
/// far terrain draws the strip as the coarsest voxel level will, and these
/// are that level's trees on it -- the ones the strip's nodes will draw,
/// each where its node will stand it ([`TreeArena::set_standin`]).
///
/// **Drawn as the node's own trees are, bit for bit.** A node's instance
/// is its tree's base less the node's origin, and `trees.wgsl` adds back
/// the origin less the render anchor: two exact integer differences, so
/// their `f32` sum is exactly the base less the anchor. A stand-in instance
/// is that difference itself, added to an origin of zero ([`Self::origins`]):
/// the same foot, the same model, the same morph word, so the same pixels
/// -- and the hand-over from the stand-in to the nodes changes none.
struct StandInTrees {
    /// The coarsest voxel level's morph word and model.
    level: u32,
    model: TreeModel,
    /// Where each stands, in world blocks.
    trees: Vec<TreePlacement>,
    /// The anchor `instances` were made against; `None` when they must be
    /// made again.
    made_for: Option<Anchor>,
    instances: InstanceBuffer,
    /// One origin, zero: the node every stand-in instance is relative to is
    /// the anchor itself, and it never stands late (issue #423). Made with
    /// the first stand-in; the buffers are kept for the bind group.
    origins: Option<(wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup)>,
}

/// What the scene pass needs to draw the stand-in's trees
/// ([`crate::scene::TreeDraw::standin`]): their model, the instances per
/// trunk height, and the origins they are relative to.
#[derive(Clone, Copy)]
pub struct StandInDraw<'a> {
    pub model: TreeModel,
    pub instances: (&'a wgpu::Buffer, &'a [Range<u32>]),
    pub origins: &'a wgpu::BindGroup,
}

impl TreeArena {
    pub fn new(shapes: TreeShapes, anchor: Anchor) -> Self {
        Self {
            by_node: BTreeMap::new(),
            local_bounds: shapes.local_bounds(),
            shapes,
            anchor,
            oak: ModelList::new(),
            silhouette: ModelList::new(),
            work: TreeWork::default(),
            standin: StandInTrees {
                level: 0,
                model: TreeModel::Silhouette,
                trees: Vec::new(),
                made_for: None,
                instances: InstanceBuffer::new(),
                origins: None,
            },
        }
    }

    /// **Draw `trees` as the far terrain's stand-in's** (#459) from the next
    /// [`prepare`](Self::prepare) on, in place of any it drew: the trees the
    /// nodes of a strip still loading will draw, at their `level` with its
    /// `model`, each [`TreePlacement`] as such a node hands it to
    /// [`insert`](Self::insert). Empty: none.
    pub fn set_standin(&mut self, level: u32, model: TreeModel, trees: Vec<TreePlacement>) {
        let s = &mut self.standin;
        if (s.level, s.model, &s.trees) == (level, model, &trees) {
            return;
        }
        s.level = level;
        s.model = model;
        s.trees = trees;
        s.made_for = None;
    }

    /// How many trees the stand-in draws ([`set_standin`](Self::set_standin)):
    /// every one, each frame there is a stand-in -- they are a strip's, a few
    /// hundred at most, so they are not culled.
    pub fn standin_trees(&self) -> usize {
        self.standin.trees.len()
    }

    /// The stand-in's trees to draw, or `None` with none
    /// ([`set_standin`](Self::set_standin)).
    pub fn standin_draw(&self) -> Option<StandInDraw<'_>> {
        let s = &self.standin;
        let instances = s.instances.instances()?;
        let (_, _, origins) = s.origins.as_ref()?;
        Some(StandInDraw {
            model: s.model,
            instances,
            origins,
        })
    }

    /// The stand-in's instances against this arena's anchor
    /// ([`StandInTrees`]): each tree's base less the anchor, per trunk
    /// height, in the order given.
    fn standin_instances(&self) -> Vec<Vec<TreeInstance>> {
        let s = &self.standin;
        let mut by_form = vec![Vec::new(); self.shapes.forms()];
        for t in &s.trees {
            let [x, y, z] = t.base;
            let foot = [x, y - self.shapes.sunk(t.height, t.look), z];
            let foot = crate::anchor::offset(foot, self.anchor).to_array();
            let instance = TreeInstance::new(foot, 0, s.level, t.morph);
            by_form[self.shapes.form(t)].push(instance.with_look(t.look));
        }
        by_form
    }

    /// Record (or replace) `id`'s trees: each [`TreePlacement`]'s base (the
    /// trunk's base block, in world blocks) is stored relative to the
    /// node's `origin` -- an exact integer subtraction -- alongside
    /// `node_index`, the node's slot in the arena's `node_origins` buffer
    /// that `trees.wgsl` adds back, and the morph of `id`'s level
    /// ([`TreeInstance`]); and filed under its trunk height's model.
    /// `node_local_aabb` is the node's own (terrain) bounds **relative to
    /// `origin`**, as the mesher gives them; the box actually stored is that
    /// grown by the tallest tree's reach around every tree, where it stands
    /// and where the morph takes it -- all of it node-local, so no absolute
    /// `f32` position is formed -- so a tall canopy standing near a node's
    /// edge is never culled while the node's own ground is still in view,
    /// or vice versa. An empty `trees` is the same as having none --
    /// removed outright, so a node that grows no trees never occupies a slot
    /// [`prepare`](Self::prepare) has to visit for nothing.
    pub fn insert(
        &mut self,
        id: NodeId,
        node_index: u32,
        origin: [i32; 3],
        model: TreeModel,
        trees: Vec<TreePlacement>,
        node_local_aabb: crate::culling::Aabb,
    ) {
        if trees.is_empty() {
            self.remove(id);
            return;
        }
        // The CPU invariant behind `trees.wgsl`'s `node_origins[node_index]`
        // (issue #412): every instance stored here indexes the `ChunkArena`'s
        // origins buffer, which is exactly `MAX_NODES` entries long, and a
        // real slot always comes from that arena's allocator over
        // `0..MAX_NODES` (`ChunkArena::node_index`, read right after a
        // successful insert -- `render.rs`'s `ArenaSink::try_insert`). A
        // standalone caller (a test, a future second arena) that makes up an
        // index past the buffer would be an out-of-bounds storage read on
        // the GPU -- zero on a real GPU, a fault on a software rasteriser
        // with no robust buffer access -- so it is refused here, on the CPU,
        // never clamped in the shader.
        debug_assert!(
            node_index < crate::arena::MAX_NODES,
            "tree node_index {node_index} is past the node-origins buffer \
             ({} slots) -- an instance may only reference a slot the ChunkArena \
             can have handed out",
            crate::arena::MAX_NODES
        );
        let (local_min, local_max) = self.local_bounds;
        let mut min = node_local_aabb.min;
        let mut max = node_local_aabb.max;
        let tagged: Vec<(usize, TreeInstance)> = trees
            .iter()
            .map(|t| {
                // Where the tree stands relative to its node: integers, so
                // exact, and small, so exact in `f32` too.
                let sunk = self.shapes.sunk(t.height, t.look);
                let rel = glam::Vec3::new(
                    (t.base[0] as i64 - origin[0] as i64) as f32,
                    (t.base[1] as i64 - origin[1] as i64 - i64::from(sunk)) as f32,
                    (t.base[2] as i64 - origin[2] as i64) as f32,
                );
                let lifted = rel + glam::Vec3::Y * t.morph as f32;
                min = min.min(rel + local_min).min(lifted + local_min);
                max = max.max(rel + local_max).max(lifted + local_max);
                (
                    self.shapes.form(t),
                    TreeInstance::new(rel.to_array(), node_index, id.level, t.morph)
                        .with_sweep(t.rise, t.drop)
                        .with_look(t.look),
                )
            })
            .collect();
        // Filed per height, each height's in the order given: what a
        // height's model draws of this node is then one run, copied whole.
        let mut ends = vec![0u32; self.shapes.forms()];
        for &(h, _) in &tagged {
            ends[h] += 1;
        }
        let mut next = Vec::with_capacity(ends.len());
        let mut sum = 0u32;
        for end in &mut ends {
            next.push(sum as usize);
            sum += *end;
            *end = sum;
        }
        let mut instances = vec![TreeInstance::zeroed(); tagged.len()];
        for (h, instance) in tagged {
            instances[next[h]] = instance;
            next[h] += 1;
        }
        let place = NodeBox::new(origin, crate::culling::Aabb::new(min, max));
        let most = |of: fn(&TreePlacement) -> i32| {
            trees.iter().map(|t| of(t).max(0)).max().unwrap_or(0) as f32
        };
        let (max_rise, max_drop) = (most(|t| t.rise), most(|t| t.drop));
        self.by_node.insert(
            id,
            TreeNode {
                model,
                instances,
                ends,
                aabb: place.relative_to(self.anchor),
                place,
                node_index,
                max_rise,
                max_drop,
            },
        );
        // Under an id a buffer may hold: what it holds is not this.
        self.oak.touch(id);
        self.silhouette.touch(id);
    }

    /// Nothing is marked stale here: a list written from `id` holds an id
    /// the next visibility pass cannot find, so it differs and is written
    /// again -- unless `id` is inserted again first, and
    /// [`insert`](Self::insert) marks it.
    pub fn remove(&mut self, id: NodeId) {
        self.by_node.remove(&id);
    }

    /// The render anchor every culling box here is relative to. Carried in
    /// [`crate::scene::TreeDraw`] so the one scene pass can check it against
    /// the `ChunkArena` whose `node_origins` the instances index.
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Re-express every node's culling box against `anchor` (issue #379
    /// decision 2). The instances are node-relative and are not touched --
    /// their node's origin moves in the `ChunkArena`'s buffer, which is
    /// rebased alongside this.
    pub fn rebase(&mut self, anchor: Anchor) {
        if anchor == self.anchor {
            return;
        }
        self.anchor = anchor;
        for node in self.by_node.values_mut() {
            node.aabb = node.place.relative_to(anchor);
        }
    }

    /// Forget every node at once -- the streamed world was just replaced
    /// ([`crate::Renderer::clear_nodes`]). The buffers still hold the old
    /// world's instances, so both are stale: the next
    /// [`prepare`](Self::prepare) writes them from what is there then --
    /// nothing, until the new world's nodes arrive -- rather than compare
    /// an empty list with an emptied memory, conclude nothing changed, and
    /// go on drawing the old world's trees.
    pub fn clear(&mut self) {
        self.by_node.clear();
        for list in [&mut self.oak, &mut self.silhouette] {
            list.contributors.clear();
            list.stale = true;
        }
    }

    /// Re-test every resident node's (tree-inclusive) AABB against
    /// `frustum` -- the same test, on the same per-node AABBs in spirit,
    /// [`crate::arena::ChunkArena::prepare`] culls the terrain with (issue
    /// #332 decision 2) -- every frame ([`cull`]). Only when the resulting
    /// *set* of contributing nodes differs from the one a model's buffer
    /// was written from, or a node of that set was replaced since
    /// ([`ModelList::stale`]), is the model's instance list written again
    /// ([`InstanceBuffer::upload`]). Call once per frame, alongside
    /// `ChunkArena::prepare`; [`last_work`](Self::last_work) says what it
    /// did.
    ///
    /// `late` is how late each arena slot stands (issue #423,
    /// `crate::arena::ChunkArena::late`; **empty at rest**): a late node's
    /// trees are drawn swept up by their rise and down by their drop, times
    /// it (`trees.wgsl`'s `vs_late`), so its box grows by as much each way
    /// before it is tested -- the cover pass's rule for the terrain. At
    /// rest no box grows, and no slot is looked up.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frustum: &crate::culling::Frustum,
        late: &[f32],
    ) {
        self.prepare_veiled(device, queue, frustum, late, &crate::veil::Veil::default());
    }

    /// [`prepare`](Self::prepare), leaving out the trees of the nodes
    /// `veil` hides (issue #465, [`crate::veil`]): a veiled node draws
    /// nothing, its trees included -- the far terrain still draws that
    /// ground, with its own.
    pub fn prepare_veiled(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frustum: &crate::culling::Frustum,
        late: &[f32],
        veil: &crate::veil::Veil,
    ) {
        puffin::profile_function!();
        let started = Instant::now();
        let heights = self.shapes.forms();
        let picked = cull(
            &self.by_node,
            frustum,
            late,
            veil,
            [&mut self.oak.next, &mut self.silhouette.next],
        );
        let mut work = TreeWork {
            cull: started.elapsed(),
            tested: self.by_node.len() as u32,
            contributing: (picked[0].len() + picked[1].len()) as u32,
            ..TreeWork::default()
        };
        for (list, picked) in [&mut self.oak, &mut self.silhouette]
            .into_iter()
            .zip(&picked)
        {
            if !list.stale && list.next == list.contributors {
                continue;
            }
            let done = list
                .buffer
                .upload(device, queue, heights, |h, run| slices_of(picked, h, run));
            std::mem::swap(&mut list.contributors, &mut list.next);
            list.stale = false;
            work.rebuilt += 1;
            work.instances += done.instances;
            work.flatten += done.flatten;
            work.upload += done.upload;
        }
        self.work = work;
        // The stand-in's, made again when they or the anchor changed.
        if self.standin.made_for != Some(self.anchor) {
            let by_height = self.standin_instances();
            self.standin
                .instances
                .upload(device, queue, heights, |h, run| run(&by_height[h]));
            self.standin.made_for = Some(self.anchor);
            if self.standin.origins.is_none() && !self.standin.trees.is_empty() {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tree-standin-origins"),
                    size: 16,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                // `.xyz` zero (the anchor), `.w` a scale `trees.wgsl` does
                // not read.
                queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&[0.0f32, 0.0, 0.0, 1.0]));
                // And a stand-in never stands late (issue #423): it draws
                // the finished frame's level, level 3, so its one slot's
                // `node_late` is 0 (a buffer created zeroed).
                let late = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tree-standin-late"),
                    size: 16,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                let layout = crate::render::origins_bind_group_layout(device);
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tree-standin-origins-bind-group"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: late.as_entire_binding(),
                        },
                    ],
                });
                self.standin.origins = Some((buffer, late, group));
            }
        }
    }

    /// The oak instances to draw: the buffer, and per trunk height (in
    /// [`TreeShapes::heights`] order) the range of it that height's model
    /// draws.
    pub fn oak_instances(&self) -> Option<(&wgpu::Buffer, &[Range<u32>])> {
        self.oak.buffer.instances()
    }

    /// [`oak_instances`](Self::oak_instances), for the silhouette.
    pub fn silhouette_instances(&self) -> Option<(&wgpu::Buffer, &[Range<u32>])> {
        self.silhouette.buffer.instances()
    }

    /// What the last [`prepare`](Self::prepare) did and what its parts took
    /// ([`TreeWork`]); all zero before the first.
    pub fn last_work(&self) -> TreeWork {
        self.work
    }

    /// **What [`prepare`](Self::prepare) would write for `frustum`, without
    /// a device**: per model (oak, then silhouette) the contributing nodes,
    /// each height's range, and the instances in buffer order -- through
    /// the same [`cull`], [`lay_out`] and [`fill`] `prepare` writes with,
    /// into a `Vec` in place of the queue's staging memory. For the tests
    /// that pin the list itself; what `prepare` adds -- when it writes, and
    /// the buffer -- is `tests/tree_culling.rs`'s, which has a device.
    #[cfg(test)]
    fn listed(&self, frustum: &crate::culling::Frustum) -> [Listed; 2] {
        let (mut oak, mut silhouette) = (Vec::new(), Vec::new());
        let picked = cull(
            &self.by_node,
            frustum,
            &[],
            &crate::veil::Veil::default(),
            [&mut oak, &mut silhouette],
        );
        let heights = self.shapes.forms();
        let list = |ids: Vec<NodeId>, picked: &[&TreeNode]| {
            let slices = |h: usize, run: &mut dyn FnMut(&[TreeInstance])| slices_of(picked, h, run);
            let mut ranges = Vec::new();
            let total = lay_out(&mut ranges, heights, &slices) as usize;
            // Not zeroed: an instance `fill` leaves unwritten must not pass
            // for one that happens to be all zeros.
            let unwritten = TreeInstance {
                position: [f32::NAN; 3],
                packed: u32::MAX,
                sweep: [f32::NAN; 2],
            };
            let mut instances = vec![unwritten; total];
            fill(&ranges, &slices, &mut |at, run| {
                instances[at..at + run.len()].copy_from_slice(run);
            });
            Listed {
                ids,
                ranges,
                instances,
            }
        };
        [list(oak, &picked[0]), list(silhouette, &picked[1])]
    }

    /// How many nodes are currently recorded, resident or not -- a white-box
    /// accessor for this crate's tests, which can check `insert`/`remove`'s
    /// bookkeeping (and `ArenaSink::try_insert`'s, `crate::render`) without
    /// a device to call [`prepare`](Self::prepare) through. The
    /// frustum-culling behaviour itself is proven in
    /// `tests/tree_culling.rs`, which does have one.
    #[cfg(test)]
    pub(crate) fn node_count(&self) -> usize {
        self.by_node.len()
    }

    /// The stored (tree-inclusive) culling AABB for `id`, if resident -- a
    /// white-box accessor for this module's own unit tests, which check
    /// [`insert`](Self::insert)'s AABB union directly rather than through a
    /// real `Frustum`/device (that proof lives in `tests/tree_culling.rs`).
    #[cfg(test)]
    fn aabb_of(&self, id: NodeId) -> Option<crate::culling::Aabb> {
        self.by_node.get(&id).map(|node| node.aabb)
    }

    /// The node-relative instances stored for `id`, each with its height's
    /// model index -- white-box, for the unit test that pins the
    /// subtraction [`insert`](Self::insert) does.
    #[cfg(test)]
    fn instances_of(&self, id: NodeId) -> Option<Vec<(usize, TreeInstance)>> {
        self.by_node.get(&id).map(|node| {
            (0..node.ends.len())
                .flat_map(|h| node.of_height(h).iter().map(move |&i| (h, i)))
                .collect()
        })
    }
}

/// One model's list as [`TreeArena::listed`] gives it.
#[cfg(test)]
#[derive(Debug, PartialEq)]
struct Listed {
    ids: Vec<NodeId>,
    ranges: Vec<Range<u32>>,
    instances: Vec<TreeInstance>,
}

/// What one resident node contributed: its model, its instances (already
/// node-relative, [`TreeInstance`]) filed per trunk height, and the culling
/// box enclosing both the node's terrain and every one of its trees --
/// `place` in world terms, and `aabb` relative to the arena's anchor, which
/// is what the frustum tests.
struct TreeNode {
    model: TreeModel,
    /// Every height's instances, one height after the other, each height's
    /// in the order its trees were given.
    instances: Vec<TreeInstance>,
    /// Per height (in [`TreeShapes::heights`] order), where its instances
    /// end in `instances`; they begin where the height before ends.
    ends: Vec<u32>,
    place: NodeBox,
    aabb: crate::culling::Aabb,
    /// The node's slot in the arena (`node_index`), where how late it
    /// stands is read ([`TreeArena::prepare`]'s `late`), and the most any of
    /// its trees sweeps up and down when it does ([`TreePlacement::rise`]
    /// and [`drop`](TreePlacement::drop), issue #423): how far its culling
    /// box grows each way while it is late.
    node_index: u32,
    max_rise: f32,
    max_drop: f32,
}

impl TreeNode {
    /// The instances the model of height index `h` draws of this node.
    fn of_height(&self, h: usize) -> &[TreeInstance] {
        let start = if h == 0 { 0 } else { self.ends[h - 1] };
        &self.instances[start as usize..self.ends[h] as usize]
    }
}

/// **The one visibility pass over the tree-bearing nodes**: every node
/// whose (tree-inclusive) box `frustum` intersects, per model (oak, then
/// silhouette) -- its id into `ids` (cleared first, so the caller's `Vec`s
/// are reused) and the node itself into the returned lists, so writing the
/// instances looks nothing up again.
///
/// `late` grows a late node's box as [`TreeArena::prepare`] says.
///
/// `BTreeMap` iteration order is `NodeId`'s `Ord` (level then pos) -- fixed,
/// so two calls that found the same nodes in view produce identically
/// ordered lists, which is what makes comparing them a correct "did
/// anything actually change" test rather than a false negative from pure
/// reordering.
fn cull<'a>(
    by_node: &'a BTreeMap<NodeId, TreeNode>,
    frustum: &crate::culling::Frustum,
    late: &[f32],
    veil: &crate::veil::Veil,
    ids: [&mut Vec<NodeId>; 2],
) -> [Vec<&'a TreeNode>; 2] {
    let [oak_ids, silhouette_ids] = ids;
    oak_ids.clear();
    silhouette_ids.clear();
    // About as many as last time: one allocation each, of pointers.
    let mut oak = Vec::with_capacity(oak_ids.capacity());
    let mut silhouette = Vec::with_capacity(silhouette_ids.capacity());
    for (&id, node) in by_node {
        let mut aabb = node.aabb;
        if !late.is_empty() {
            let r = late.get(node.node_index as usize).copied().unwrap_or(0.0);
            if r > 0.0 {
                aabb.max.y += r * node.max_rise;
                aabb.min.y -= r * node.max_drop;
            }
        }
        if !frustum.intersects_aabb(&aabb) || veil.hides(id) {
            continue;
        }
        match node.model {
            TreeModel::Oak => {
                oak_ids.push(id);
                oak.push(node);
            }
            TreeModel::Silhouette => {
                silhouette_ids.push(id);
                silhouette.push(node);
            }
        }
    }
    [oak, silhouette]
}

/// Height index `h`'s instances of every node in `picked`, in their order:
/// what [`lay_out`] and [`fill`] read a model's list through.
fn slices_of(picked: &[&TreeNode], h: usize, run: &mut dyn FnMut(&[TreeInstance])) {
    for node in picked {
        run(node.of_height(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_assets() -> (
        BlockRegistry,
        StructureRegistry,
        crate::materials::TextureLayers,
    ) {
        let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let registry = cubara_voxel::BlockRegistry::load(&repo_root.join("assets/blocks"))
            .expect("assets/blocks must load");
        let structures =
            cubara_voxel::StructureRegistry::load(&repo_root.join("assets/structures"))
                .expect("assets/structures must load");
        let layers = crate::materials::TextureLayers::from_registry(&registry);
        (registry, structures, layers)
    }

    /// Every face of every model must wind so its cross product points the
    /// same way as the normal it carries, or the tree pipeline's back-face
    /// culling (`front_face: Ccw`) would drop exactly the faces a viewer
    /// outside the tree needs to see. The oak's come from the mesher; the
    /// silhouette's from [`push_quad`], which orders them itself.
    #[test]
    fn every_model_face_winds_outward() {
        let (registry, structures, layers) = real_assets();
        let (oaks, silhouettes) =
            tree_model_meshes(&registry, &structures, &|n| layers.layer_of(n));
        assert!(!oaks.is_empty(), "oak.ron ships");
        for mesh in oaks.iter().chain(&silhouettes) {
            for tri in mesh.indices.chunks(3) {
                let p = |k: usize| glam::Vec3::from(mesh.vertices[tri[k] as usize].position);
                let normal = glam::Vec3::from(mesh.vertices[tri[0] as usize].normal);
                let cross = (p(1) - p(0)).cross(p(2) - p(0));
                assert!(
                    cross.normalize().dot(normal) > 0.99,
                    "a face at {:?} wound inward: cross {cross:?} vs normal {normal:?}",
                    p(0)
                );
            }
        }
    }

    /// **The eye is handed every face that looks at it, and half of a model** (#365,
    /// [`face_slots`]): of the lone oak's models and of every crown's of a wood, from eyes all
    /// round, over and under a tree and between the planes of its own faces, the faces
    /// `trees.wgsl` takes that look at the eye are the model's own that do -- with their
    /// texture and their shade, and each way's in the model's order. The shader's one line
    /// that takes them is read off its text; that it finds the eye right on a turned tree is
    /// `a_frame_is_the_same_however_its_near_trees_are_drawn`'s.
    #[test]
    fn the_eye_is_handed_every_face_it_sees() {
        let wgsl = include_str!("shaders/trees.wgsl");
        assert!(wgsl.contains("let plus = dot(eye, axis) > in.slot.y;"));
        type Face = [TreeFaceCorner; 4];
        // Which way a face looks, and whether at `eye`: by the way it winds.
        let looks = |face: &Face, eye: glam::Vec3| {
            let at = |k: usize| glam::Vec3::from(face[k].position);
            let out = (at(1) - at(0)).cross(at(2) - at(0)).normalize();
            let way = out.to_array().map(|n| n.round() as i32);
            (way, (eye - at(0)).dot(out) > 0.0)
        };
        let seen = |faces: &[Face], eye: glam::Vec3| {
            let mut out: BTreeMap<[i32; 3], Vec<Face>> = BTreeMap::new();
            for face in faces {
                if let (way, true) = looks(face, eye) {
                    out.entry(way).or_default().push(*face);
                }
            }
            out
        };
        let registry = crate::render::load_registry();
        let of = |structures: &StructureRegistry| {
            let (near, wide) = tree_model_meshes(&registry, structures, &|_| 0);
            [near, wide].concat()
        };
        let mut models = of(&crate::render::load_structures());
        let alone = models.len();
        models.extend(of(&crate::render::load_structures().in_a_wood()));
        assert!(alone >= 2 && models.len() > alone + 40, "{}", models.len());
        let level = [-60.0, -2.5, 0.25, 0.5, 1.0, 3.5, 60.0];
        for (m, model) in models.iter().enumerate() {
            let faces: Vec<Face> = model
                .indices
                .chunks(6)
                .map(|six| {
                    [six[0], six[1], six[2], six[5]]
                        .map(|i| TreeFaceCorner::of(&model.vertices[i as usize]))
                })
                .collect();
            let slots = face_slots(model, false);
            assert_eq!(slots.indices.len() / 6, slots.corners.len() / 4);
            assert!(
                10 * slots.corners.len() / 4 <= 7 * faces.len(),
                "model {m}: {} slots for {} faces",
                slots.corners.len() / 4,
                faces.len()
            );
            for x in level {
                for y in [-30.0, 0.5, 4.0, 6.5, 12.25, 30.5, 90.0] {
                    for z in level {
                        let eye = glam::Vec3::new(x, y, z);
                        let taken: Vec<Face> = slots
                            .corners
                            .chunks(4)
                            .map(|slot| {
                                let [axis, at] = slot[0].slot;
                                let side = usize::from(eye[axis as usize] <= at);
                                std::array::from_fn(|k| slot[k].faces[side])
                            })
                            .collect();
                        assert_eq!(seen(&taken, eye), seen(&faces, eye), "model {m} from {eye}");
                    }
                }
            }
            // And with a slot each, every face, whichever side the eye is on.
            let whole = face_slots(model, true);
            assert_eq!(whole.corners.len(), 4 * faces.len());
            assert!(whole.corners.iter().all(|c| c.faces[0] == c.faces[1]));
        }
    }

    /// Two walls that look at each other over a gap are both seen from between them, so
    /// they share no slot; the two sides of one block do.
    #[test]
    fn faces_an_eye_sees_together_share_no_slot() {
        let slots = |plus_at: f32, minus_at: f32| {
            let mut mesh = TreeModelMesh::default();
            for (x, way) in [(plus_at, 1.0), (minus_at, -1.0)] {
                let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
                let corners = corners.map(|[y, z]| [x, y, z]);
                push_quad(&mut mesh, corners, [way, 0.0, 0.0], [1.0; 3], 1.0);
            }
            face_slots(&mesh, false).corners.len() / 4
        };
        assert_eq!(slots(1.0, 0.0), 1, "a block's two sides");
        assert_eq!(slots(1.0, 1.0), 1, "in one plane");
        assert_eq!(slots(1.0, 5.0), 2, "two walls over a gap");
    }

    /// **At rest a tree vertex reads nothing of lateness** (issue #423; the
    /// review of 2026-12-09, point 4): `trees.wgsl`'s `vs_main`, which draws
    /// every frame in which no node stands late, and the functions it
    /// calls mention neither `node_late` nor the two attributes only the
    /// sweep reads -- so the resting frame costs a tree vertex what it did
    /// before the cover pass. `vs_late` reads all three. Read off the
    /// shader's text, since no pixel shows a read that is multiplied by 0:
    /// that read was the cover pass's whole cost at rest (`BENCHMARKS.md`
    /// ¹²⁴), and it was in the one entry point there was.
    #[test]
    fn at_rest_a_tree_vertex_reads_nothing_of_lateness() {
        // A Windows checkout ends its lines with `\r\n`.
        let wgsl = include_str!("shaders/trees.wgsl").replace("\r\n", "\n");
        // The code of the function `name`: from its `fn` to the brace that
        // closes it at the start of a line, comments dropped.
        let body = |name: &str| -> String {
            let start = wgsl
                .find(&format!("fn {name}("))
                .unwrap_or_else(|| panic!("trees.wgsl has no fn {name}"));
            let rest = &wgsl[start..];
            let end = rest.find("\n}\n").expect("the function ends") + 2;
            rest[..end]
                .lines()
                .map(|l| l.split("//").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let late_only = ["node_late", "sweep", "upper"];
        for name in ["vs_main", "stands", "facing", "placed"] {
            let code = body(name);
            for word in late_only {
                assert!(
                    !code.contains(word),
                    "trees.wgsl: `{name}`, which every resting frame runs, reads `{word}`"
                );
            }
        }
        let main = body("vs_main");
        for call in ["stands(in)", "facing(in, s)", "placed(c,"] {
            assert!(main.contains(call), "`vs_main` no longer has {call}");
        }
        let late = body("vs_late");
        for word in late_only {
            assert!(
                late.contains(word),
                "trees.wgsl: `vs_late` reads no `{word}`"
            );
        }
        // And the resting pipeline's layouts hand it neither attribute.
        for late in [false, true] {
            let locations: Vec<u32> = crate::render::tree_vertex_layout(late)
                .attributes
                .iter()
                .chain(crate::render::tree_instance_layout(late).attributes)
                .map(|a| a.shader_location)
                .collect();
            assert_eq!(
                (locations.contains(&8), locations.contains(&9)),
                (late, late),
                "late {late}: locations {locations:?}"
            );
        }
    }

    /// **A late node's tree is drawn swept both ways** (issue #423,
    /// [`mark_upper`]; `trees.wgsl`'s `vs_late`): its marked corners lifted
    /// by `d` and the others lowered by `e`, every model covers itself
    /// standing anywhere from `e` under where it stands to `d` above. Every
    /// vertical line through a block column of a model meets it in one run
    /// -- its top a face looking up, its foot a face looking down or the
    /// open trunk's foot -- and swept, in the same run with its top `d`
    /// higher and its foot `e` lower; every wall lifts its top by `d` and
    /// lowers its foot by `e`. Goes red with a face that looks down marked,
    /// a wall's foot marked, or nothing marked.
    #[test]
    fn a_late_tree_is_drawn_swept_both_ways() {
        let (registry, structures, layers) = real_assets();
        let (oaks, silhouettes) =
            tree_model_meshes(&registry, &structures, &|n| layers.layer_of(n));
        let (d, e) = (5.0, 3.0);
        for (m, mesh) in oaks.iter().chain(&silhouettes).enumerate() {
            // As `vs_late` moves a corner of a node standing wholly late.
            let swept = |v: &TreeVertex| v.position[1] + v.upper * d - (1.0 - v.upper) * e;
            let quads: Vec<Vec<&TreeVertex>> = mesh
                .indices
                .chunks(6)
                .map(|six| {
                    let mut c = six.to_vec();
                    c.sort_unstable();
                    c.dedup();
                    c.iter().map(|&i| &mesh.vertices[i as usize]).collect()
                })
                .collect();
            let span = |q: &[&TreeVertex], f: &dyn Fn(&TreeVertex) -> f32| {
                q.iter()
                    .map(|v| f(v))
                    .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)))
            };
            let mut walls_to_the_foot = 0;
            let foot = mesh
                .vertices
                .iter()
                .map(|v| v.position[1])
                .fold(f32::MAX, f32::min);
            for q in quads.iter().filter(|q| q[0].normal[1] == 0.0) {
                let (lo, hi) = span(q, &|v| v.position[1]);
                assert_eq!(
                    span(q, &swept),
                    (lo - e, hi + d),
                    "model {m}: a wall from {lo} to {hi}"
                );
                walls_to_the_foot += (lo == foot) as usize;
            }
            // The open trunk's foot is closed by its walls: they reach it,
            // and sink with it.
            assert!(walls_to_the_foot >= 4, "model {m}: no wall at its foot");
            let (x0, x1) = span(&mesh.vertices.iter().collect::<Vec<_>>(), &|v| {
                v.position[0]
            });
            let (z0, z1) = span(&mesh.vertices.iter().collect::<Vec<_>>(), &|v| {
                v.position[2]
            });
            let mut lines = 0;
            for x in x0 as i32..x1 as i32 {
                for z in z0 as i32..z1 as i32 {
                    let (px, pz) = (x as f32 + 0.5, z as f32 + 0.5);
                    // The flat faces looking up (`1`) or down (`-1`) over
                    // the line: where, and where swept.
                    let meets = |ny: f32| -> Vec<(f32, f32)> {
                        quads
                            .iter()
                            .filter(|q| q[0].normal[1] == ny)
                            .filter(|q| {
                                let (a, b) = span(q, &|v| v.position[0]);
                                let (c, e) = span(q, &|v| v.position[2]);
                                a < px && px < b && c < pz && pz < e
                            })
                            .map(|q| (q[0].position[1], swept(q[0])))
                            .collect()
                    };
                    let (ups, downs) = (meets(1.0), meets(-1.0));
                    if ups.is_empty() && downs.is_empty() {
                        continue;
                    }
                    lines += 1;
                    assert!(
                        ups.len() == 1 && downs.len() <= 1,
                        "model {m}: the line ({px}, {pz}) meets it in more than one run: \
                         tops {ups:?}, feet {downs:?}"
                    );
                    let (top, top_swept) = ups[0];
                    // No face looking down: the trunk's open foot, which
                    // its walls take down with them (above).
                    let (bottom, bottom_swept) = downs.first().copied().unwrap_or((foot, foot - e));
                    assert!(bottom < top, "model {m} at ({px}, {pz})");
                    assert_eq!(
                        (bottom_swept, top_swept),
                        (bottom - e, top + d),
                        "model {m}: the line ({px}, {pz}), {bottom} to {top}"
                    );
                }
            }
            assert!(lines >= 9, "model {m}: {lines} lines through it");
        }
    }

    /// The cells a model's faces enclose, as a set of blocks: a block is in
    /// the tree when the faces seen along +x from outside it cross an odd
    /// number of times before it (the model's faces bound a closed solid,
    /// the trunk's foot open onto the ground).
    fn solid_cells(mesh: &TreeModelMesh) -> std::collections::BTreeSet<[i32; 3]> {
        // Every x-facing face, as the unit squares it covers.
        let mut walls: BTreeMap<(i32, i32), Vec<i32>> = BTreeMap::new();
        for q in mesh.indices.chunks(6) {
            let base = *q.iter().min().unwrap() as usize;
            let vs = &mesh.vertices[base..base + 4];
            if vs[0].normal[0] == 0.0 {
                continue;
            }
            let x = vs[0].position[0].round() as i32;
            let lo = |a: usize| vs.iter().map(|v| v.position[a]).fold(f32::MAX, f32::min) as i32;
            let hi = |a: usize| vs.iter().map(|v| v.position[a]).fold(f32::MIN, f32::max) as i32;
            for y in lo(1)..hi(1) {
                for z in lo(2)..hi(2) {
                    walls.entry((y, z)).or_default().push(x);
                }
            }
        }
        let mut out = std::collections::BTreeSet::new();
        for ((y, z), mut xs) in walls {
            xs.sort();
            for pair in xs.chunks(2) {
                for x in pair[0]..pair[1] {
                    out.insert([x, y, z]);
                }
            }
        }
        out
    }

    /// **Every model is its tree, to the block** (#433 items 2 and 4): the
    /// oak and the silhouette of each trunk height enclose exactly the
    /// blocks `tree_part_at` grows for that height -- so an instance stands
    /// as tall as its own tree, not one representative height, and the
    /// silhouette has the oak's outline from every side. Goes red when a
    /// model is built for the wrong height, a lattice clips the canopy, or
    /// the silhouette's merge drops or adds a cell.
    #[test]
    fn every_model_is_its_tree_to_the_block() {
        let (registry, structures, layers) = real_assets();
        let shapes = TreeShapes::of(&structures);
        let (oaks, silhouettes) =
            tree_model_meshes(&registry, &structures, &|n| layers.layer_of(n));
        assert_eq!(shapes.heights, 4..=6, "oak.ron's trunk heights");
        assert_eq!((oaks.len(), silhouettes.len()), (3, 3));
        for (k, height) in shapes.heights.clone().enumerate() {
            let r = shapes.canopy_radius;
            let mut want = std::collections::BTreeSet::new();
            let (min, max) = cubara_voxel::tree_bounds(height, r);
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    for x in min[0]..=max[0] {
                        if cubara_voxel::tree_part_at(x.abs(), z.abs(), y, height, r).is_some() {
                            want.insert([x, y, z]);
                        }
                    }
                }
            }
            assert_eq!(solid_cells(&oaks[k]), want, "the oak {height} blocks tall");
            assert_eq!(
                solid_cells(&silhouettes[k]),
                want,
                "the silhouette {height} blocks tall"
            );
        }
    }

    /// **The silhouette is the oak's surface in fewer quads, each direction
    /// the oak's own colour** (#433 item 4): per face direction the same
    /// area, and the same area-weighted openness per texture -- which
    /// `trees.wgsl`'s `mix(ao_floor, 1, open)` turns into the same mean
    /// light -- in fewer triangles than the oak. Goes red when the merge
    /// loses area, a direction's shade is averaged with another's, or the
    /// openness is not area-weighted.
    #[test]
    fn the_silhouette_shows_the_oaks_area_and_shade_per_direction() {
        let (registry, structures, layers) = real_assets();
        let (oaks, silhouettes) =
            tree_model_meshes(&registry, &structures, &|n| layers.layer_of(n));
        let per_direction = |mesh: &TreeModelMesh| {
            let mut out: BTreeMap<(i32, i32, i32), (f64, f64)> = BTreeMap::new();
            for q in mesh.indices.chunks(6) {
                let base = *q.iter().min().unwrap() as usize;
                let vs = &mesh.vertices[base..base + 4];
                let p = |k: usize| glam::Vec3::from(vs[k].position);
                let area = (p(1) - p(0)).cross(p(3) - p(0)).length() as f64;
                let o: Vec<f64> = vs.iter().map(|v| v.open as f64).collect();
                let open = if q[0] as usize == base {
                    (2.0 * (o[0] + o[2]) + o[1] + o[3]) / 6.0
                } else {
                    (2.0 * (o[1] + o[3]) + o[0] + o[2]) / 6.0
                };
                let n = vs[0].normal.map(|c| c as i32);
                let e = out.entry((n[0], n[1], n[2])).or_default();
                e.0 += area;
                e.1 += open * area;
            }
            out
        };
        for (oak, silhouette) in oaks.iter().zip(&silhouettes) {
            let (a, b) = (per_direction(oak), per_direction(silhouette));
            assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for (dir, (area, open)) in &a {
                let (s_area, s_open) = b[dir];
                assert!(
                    (area - s_area).abs() < 1e-6,
                    "{dir:?}: area {area} against {s_area}"
                );
                assert!(
                    (open / area - s_open / s_area).abs() < 1e-5,
                    "{dir:?}: openness {} against {}",
                    open / area,
                    s_open / s_area
                );
            }
            let (t_oak, t_sil) = (oak.indices.len() / 3, silhouette.indices.len() / 3);
            eprintln!("TREE MODEL: oak {t_oak} triangles, silhouette {t_sil}");
            assert!(
                t_sil < t_oak,
                "silhouette {t_sil} against the oak's {t_oak}"
            );
            // A guard against the merge silently stopping (the oak's own
            // quads re-emitted one by one are as many as the oak's), not an
            // exact pin: the canopy's stepped edge is most of what is left.
            // Chosen, not derived.
            assert!(t_sil <= 120, "the silhouette grew to {t_sil} triangles");
            assert!(
                silhouette.vertices.iter().all(|v| v.layer < 0.0),
                "flat colours"
            );
        }
    }

    /// **The oak keeps level 0's shade** (#433 item 3): its vertices carry
    /// the mesher's baked openness, not a constant -- dark under the canopy
    /// and at the trunk's foot, where it stands on the ground it was meshed
    /// on -- and none of that ground's faces is in the model.
    #[test]
    fn the_oak_is_shaded_where_level_0_shades_it() {
        let (registry, structures, layers) = real_assets();
        let (oaks, _) = tree_model_meshes(&registry, &structures, &|n| layers.layer_of(n));
        for oak in &oaks {
            assert!(
                oak.vertices.iter().all(|v| v.position[1] >= 0.0),
                "the ground's faces were left in"
            );
            // The trunk's side faces: the corners at its foot sit on the
            // ground, the ones under the canopy are under the leaves.
            let trunk_foot: Vec<f32> = oak
                .vertices
                .iter()
                .filter(|v| v.normal[1] == 0.0 && v.position[1] == 0.0)
                .map(|v| v.open)
                .collect();
            assert!(!trunk_foot.is_empty(), "the trunk reaches the ground");
            assert!(
                trunk_foot.iter().all(|&o| o < 1.0),
                "the trunk's foot is not shaded: {trunk_foot:?}"
            );
            assert!(
                oak.vertices.iter().any(|v| v.open == 1.0),
                "nothing is open: the openness is not the mesher's"
            );
        }
    }

    /// The packed word round-trips: slot, level and a lift of either sign,
    /// as `trees.wgsl` reads them.
    #[test]
    fn an_instance_carries_its_slot_and_its_morph() {
        for (slot, level, morph) in [(0, 0, 0), (17, 1, -3), (16_383, 2, 23), (5, 3, -128)] {
            let t = TreeInstance::new([1.0, 2.0, 3.0], slot, level, morph);
            assert_eq!(
                (t.node_index(), t.morph_level(), t.morph()),
                (slot, level, morph as f32)
            );
        }
    }

    /// No reach beyond the node's own AABB -- for tests that only care about
    /// `insert`/`remove` bookkeeping, not the AABB union itself.
    fn no_local_bounds() -> TreeArena {
        let mut arena = TreeArena::new(
            TreeShapes {
                heights: 4..=6,
                canopy_radius: 2,
                crowns: None,
            },
            crate::anchor::ORIGIN,
        );
        arena.local_bounds = (glam::Vec3::ZERO, glam::Vec3::ZERO);
        arena
    }

    fn tree(base: [i32; 3]) -> TreePlacement {
        TreePlacement {
            base,
            height: 5,
            morph: 0,
            rise: 0,
            drop: 0,
            boxes: false,
            look: Default::default(),
        }
    }

    #[test]
    fn tree_arena_starts_with_no_instances() {
        let arena = no_local_bounds();
        assert!(arena.oak_instances().is_none());
        assert!(arena.silhouette_instances().is_none());
    }

    fn unit_aabb() -> crate::culling::Aabb {
        crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::ONE)
    }

    #[test]
    fn inserting_an_empty_list_is_the_same_as_having_none() {
        let mut arena = no_local_bounds();
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        arena.insert(id, 0, [0; 3], TreeModel::Oak, Vec::new(), unit_aabb());
        assert_eq!(arena.node_count(), 0, "an empty insert recorded a node");
    }

    /// Issue #412: `trees.wgsl` reads `node_origins[node_index]` with no
    /// bounds check (a clamp there would hide the bug, decision 2), so the
    /// invariant that every stored instance indexes a slot the origins
    /// buffer actually has (`0..MAX_NODES`) is enforced on the CPU, at
    /// `insert`. The live path cannot produce such an index (the slot comes
    /// from the `ChunkArena`'s own allocator); this pins what happens when a
    /// standalone caller makes one up. `debug_assert`, so a debug build --
    /// every test and every CI run -- is what catches it.
    #[test]
    #[should_panic(expected = "past the node-origins buffer")]
    #[cfg(debug_assertions)]
    fn an_instance_may_not_reference_a_slot_the_origins_buffer_does_not_have() {
        let mut arena = no_local_bounds();
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        arena.insert(
            id,
            crate::arena::MAX_NODES,
            [0; 3],
            TreeModel::Oak,
            vec![tree([0, 0, 0])],
            unit_aabb(),
        );
    }

    /// The companion to the test above: the last slot the arena can hand out
    /// (`MAX_NODES - 1`) is a valid index, not an off-by-one rejection.
    #[test]
    fn the_last_slot_the_arena_can_hand_out_is_a_valid_instance_index() {
        let mut arena = no_local_bounds();
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        arena.insert(
            id,
            crate::arena::MAX_NODES - 1,
            [0; 3],
            TreeModel::Oak,
            vec![tree([0, 0, 0])],
            unit_aabb(),
        );
        assert_eq!(arena.node_count(), 1);
    }

    #[test]
    fn insert_and_remove_track_exactly_what_is_recorded() {
        let mut arena = no_local_bounds();
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        arena.remove(id);
        assert_eq!(arena.node_count(), 0, "nothing was there to remove");
        arena.insert(
            id,
            0,
            [0; 3],
            TreeModel::Silhouette,
            vec![tree([1, 2, 3])],
            unit_aabb(),
        );
        assert_eq!(arena.node_count(), 1);
        arena.remove(id);
        assert_eq!(
            arena.node_count(),
            0,
            "removing a present node must drop it"
        );
    }

    /// `insert`'s own AABB math: the stored culling box is the union of the
    /// node's AABB and every tree's position grown by the tallest tree's
    /// reach -- where it stands and where its morph takes it -- not the
    /// node's AABB alone (issue #332 decision 2's follow-up). A CPU-only
    /// complement to `tree_culling.rs`'s real-frustum proof of the same
    /// thing.
    #[test]
    fn insert_grows_the_aabb_to_cover_every_tree() {
        let shapes = TreeShapes {
            heights: 4..=6,
            canopy_radius: 2,
            crowns: None,
        };
        let local_bounds = shapes.local_bounds();
        assert_eq!(
            local_bounds,
            (glam::vec3(-2.0, 0.0, -2.0), glam::vec3(3.0, 7.0, 3.0)),
            "the tallest oak's box, one past its highest block"
        );
        let mut arena = TreeArena::new(shapes, crate::anchor::ORIGIN);
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        let node_aabb =
            crate::culling::Aabb::new(glam::vec3(0.0, 0.0, 0.0), glam::vec3(16.0, 4.0, 16.0));
        // A tree standing right at the node's edge, tall enough that its
        // canopy reaches well above the node's own (short) AABB, and one
        // the morph lowers below it.
        let tall = TreePlacement {
            base: [15, 4, 2],
            height: 6,
            morph: 3,
            rise: 0,
            drop: 0,
            boxes: false,
            look: Default::default(),
        };
        let sunk = TreePlacement {
            base: [1, 1, 1],
            height: 4,
            morph: -5,
            rise: 0,
            drop: 0,
            boxes: false,
            look: Default::default(),
        };
        arena.insert(id, 0, [0; 3], TreeModel::Oak, vec![tall, sunk], node_aabb);
        let stored = arena.aabb_of(id).expect("just inserted");
        // The canopy's top where the morph lifts it: 4 + 3 + 7 = 14.
        assert_eq!(stored.max.y, 14.0);
        assert_eq!(stored.max.x, 18.0, "the canopy past the node's edge");
        // The sunk tree's foot at full morph: 1 - 5 = -4.
        assert_eq!(stored.min.y, -4.0);
    }

    /// `TreeShapes::local_bounds`' own `max + 1` conversion (block-index to
    /// continuous extent), checked against `tree_bounds` directly at the
    /// tallest height.
    #[test]
    fn local_bounds_converts_block_indices_to_continuous_extents() {
        let shapes = TreeShapes {
            heights: 3..=5,
            canopy_radius: 2,
            crowns: None,
        };
        let (min, max) = shapes.local_bounds();
        let (expect_min, expect_max) = cubara_voxel::tree_bounds(5, 2);
        assert_eq!(
            min,
            glam::Vec3::new(
                expect_min[0] as f32,
                expect_min[1] as f32,
                expect_min[2] as f32
            ),
            "the min corner needs no adjustment -- a block's near corner is its own index"
        );
        assert_eq!(
            max,
            glam::Vec3::new(
                expect_max[0] as f32 + 1.0,
                expect_max[1] as f32 + 1.0,
                expect_max[2] as f32 + 1.0,
            ),
            "the max corner is one past the highest solid block's index on every axis"
        );
    }

    /// Issue #379 decision 2: an instance is stored relative to its node's
    /// origin, with the node's slot in `node_origins`, so `trees.wgsl` adds
    /// the origin back from the same buffer `mesh.wgsl` reads -- and a
    /// rebase of that buffer moves the trees with their node, touching no
    /// instance. Each carries its node's level and its own morph, and is
    /// filed under its height's model. The culling box is built from the
    /// node-local bounds and the same node-relative offsets, then placed
    /// against the anchor (the origin here, so it comes out in world blocks).
    #[test]
    fn instances_are_relative_to_their_node_and_carry_its_slot() {
        let mut arena = no_local_bounds();
        let id = NodeId {
            level: 2,
            pos: [3, 0, -1],
        };
        let origin = [192, 0, -64];
        let node_local_aabb =
            crate::culling::Aabb::new(glam::vec3(0.0, 0.0, 0.0), glam::vec3(64.0, 20.0, 64.0));
        arena.insert(
            id,
            17,
            origin,
            TreeModel::Oak,
            vec![
                TreePlacement {
                    base: [200, 12, -60],
                    height: 6,
                    morph: -2,
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: Default::default(),
                },
                TreePlacement {
                    base: [255, 9, -1],
                    height: 4,
                    morph: 0,
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: Default::default(),
                },
            ],
            node_local_aabb,
        );
        // Filed per trunk height (#392), so the shorter tree comes first.
        assert_eq!(
            arena.instances_of(id),
            Some(vec![
                (0, TreeInstance::new([63.0, 9.0, 63.0], 17, 2, 0)),
                (2, TreeInstance::new([8.0, 12.0, 4.0], 17, 2, -2)),
            ])
        );
        let stored = arena.aabb_of(id).expect("just inserted");
        assert_eq!(
            (stored.min, stored.max),
            (glam::vec3(192.0, 0.0, -64.0), glam::vec3(256.0, 20.0, 0.0)),
            "with no local reach, trees inside the node leave its box as it is, \
             placed at the node's origin"
        );
    }

    /// **A stand-in's tree stands where its node stands it, bit for bit**
    /// (#459): `trees.wgsl` places an instance at its node's origin (less
    /// the anchor, as the arena writes it) plus its position. For the
    /// node's own instance ([`TreeArena::insert`]) and the stand-in's
    /// ([`TreeArena::set_standin`], whose node is the anchor itself) the
    /// two sums are the same `f32`s, with the same model and morph word --
    /// so the same pixels, and the hand-over between them changes none.
    /// Far from the world's origin and from the anchor, where an `f32`
    /// that is not an exact integer would show it.
    #[test]
    fn a_stand_in_tree_stands_where_its_node_stands_it() {
        let shapes = TreeShapes {
            heights: 4..=6,
            canopy_radius: 2,
            crowns: None,
        };
        let anchor: crate::anchor::Anchor = [2_048 * 731, 0, -2_048 * 409];
        let origin = [anchor[0] + 1_920, -128, anchor[2] - 3_968];
        let trees = vec![
            TreePlacement {
                base: [origin[0] + 37, 81, origin[2] + 99],
                height: 6,
                morph: 0,
                rise: 0,
                drop: 0,
                boxes: false,
                look: Default::default(),
            },
            TreePlacement {
                base: [origin[0] + 127, 140, origin[2]],
                height: 4,
                morph: 0,
                rise: 0,
                drop: 0,
                boxes: false,
                look: Default::default(),
            },
        ];
        let id = NodeId {
            level: 3,
            pos: [origin[0] >> 7, -1, origin[2] >> 7],
        };
        let mut arena = TreeArena::new(shapes, anchor);
        arena.insert(
            id,
            211,
            origin,
            TreeModel::Silhouette,
            trees.clone(),
            crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(128.0)),
        );
        arena.set_standin(3, TreeModel::Silhouette, trees.clone());
        assert_eq!(arena.standin_trees(), 2);
        // The arena's origin for the node, as `ChunkArena::insert` writes it.
        let node_origin = crate::anchor::offset(origin, anchor);
        let node: Vec<(usize, glam::Vec3, u32)> = arena
            .instances_of(id)
            .expect("just inserted")
            .iter()
            .map(|&(h, t)| {
                (
                    h,
                    node_origin + glam::Vec3::from(t.position),
                    t.packed >> 16,
                )
            })
            .collect();
        let standin: Vec<(usize, glam::Vec3, u32)> = arena
            .standin_instances()
            .into_iter()
            .enumerate()
            .flat_map(|(h, at)| at.into_iter().map(move |t| (h, t)))
            .map(|(h, t)| {
                assert_eq!(t.node_index(), 0, "the stand-in's one origin");
                (
                    h,
                    glam::Vec3::ZERO + glam::Vec3::from(t.position),
                    t.packed >> 16,
                )
            })
            .collect();
        let mut node = node;
        node.sort_by_key(|&(h, _, _)| h);
        assert_eq!(standin, node);
        for (_, foot, _) in &standin {
            for v in foot.to_array() {
                assert_eq!(v, v.round(), "{v} is not a whole block");
            }
        }
        // A new stand-in replaces the last; an empty one draws none.
        arena.set_standin(3, TreeModel::Silhouette, trees[..1].to_vec());
        assert_eq!(arena.standin_trees(), 1);
        arena.set_standin(3, TreeModel::Silhouette, Vec::new());
        assert_eq!(arena.standin_trees(), 0);
        assert!(arena.standin_instances().iter().all(Vec::is_empty));
    }

    /// A small deterministic generator (SplitMix64): the pinning test's
    /// thousand frusta are the same thousand on every machine and run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// In `lo..hi`.
        fn range(&mut self, lo: i32, hi: i32) -> i32 {
            lo + (self.next() % (hi - lo) as u64) as i32
        }

        /// In `-1.0..1.0`.
        fn unit(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }
    }

    /// One node of [`a_forest`], as the test gave it to the arena.
    struct Given {
        id: NodeId,
        index: u32,
        origin: [i32; 3],
        model: TreeModel,
        trees: Vec<TreePlacement>,
    }

    /// 400 nodes around the origin, 64 blocks a side, of both models and
    /// all three trunk heights, some with no trees at all -- about what
    /// stands around a player -- and what each was given.
    fn a_forest(rng: &mut Rng) -> (TreeArena, Vec<Given>) {
        let shapes = TreeShapes {
            heights: 4..=6,
            canopy_radius: 2,
            crowns: None,
        };
        let mut arena = TreeArena::new(shapes, crate::anchor::ORIGIN);
        let mut given = Vec::new();
        let places = (-10i32..10).flat_map(|x| (-10i32..10).map(move |z| (x, z)));
        for (index, (x, z)) in places.enumerate() {
            let level = if x.abs().max(z.abs()) > 6 { 3 } else { 1 };
            let id = NodeId {
                level,
                pos: [x, 0, z],
            };
            let origin = [x * 64, rng.range(-8, 8), z * 64];
            let trees: Vec<TreePlacement> = (0..rng.range(0, 12))
                .map(|_| TreePlacement {
                    base: [
                        origin[0] + rng.range(0, 64),
                        origin[1] + rng.range(0, 24),
                        origin[2] + rng.range(0, 64),
                    ],
                    height: rng.range(4, 7),
                    morph: rng.range(-3, 4),
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: Default::default(),
                })
                .collect();
            let model = if level == 3 {
                TreeModel::Silhouette
            } else {
                TreeModel::Oak
            };
            arena.insert(
                id,
                index as u32,
                origin,
                model,
                trees.clone(),
                crate::culling::Aabb::new(glam::Vec3::ZERO, glam::vec3(64.0, 24.0, 64.0)),
            );
            given.push(Given {
                id,
                index: index as u32,
                origin,
                model,
                trees,
            });
        }
        (arena, given)
    }

    /// A camera somewhere in the forest looking somewhere.
    fn a_frustum(rng: &mut Rng) -> crate::culling::Frustum {
        let eye = glam::vec3(
            rng.unit() * 300.0,
            10.0 + rng.unit() * 40.0,
            rng.unit() * 300.0,
        );
        let look = glam::vec3(rng.unit(), rng.unit() * 0.6, rng.unit());
        let look = if look.length() < 0.1 {
            glam::Vec3::X
        } else {
            look
        };
        crate::culling::Frustum::from_view_proj(crate::CameraUniform::look_view_proj(
            16.0 / 9.0,
            eye,
            look,
        ))
    }

    /// **The list is the one the old flatten made, over 1,000 frusta**
    /// (#392's test (b), `ARCHITECTURE.md` Rule 6: written against the
    /// two-step `prepare` -- a visibility pass collecting ids, then
    /// `flatten` looking each id up again and pushing its instances per
    /// height -- before that was rewritten, and unchanged by the rewrite).
    /// What is drawn is worked out here from what the test itself gave the
    /// arena, by the rule and with nothing of the arena's but each node's
    /// box: per model, the nodes whose box the frustum intersects, in
    /// `NodeId` order; per trunk height, those nodes' trees of that height
    /// in the order given; each relative to its node, with its slot and
    /// morph. The contributing ids, each height's range and every instance
    /// in buffer order must be exactly that.
    #[test]
    fn the_list_is_the_one_the_old_flatten_made_over_1000_frusta() {
        let mut rng = Rng(392);
        let (arena, mut given) = a_forest(&mut rng);
        given.sort_by_key(|g| g.id);
        let (mut partial, mut compared) = (0, 0);
        for round in 0..1000 {
            let frustum = a_frustum(&mut rng);
            let listed = arena.listed(&frustum);
            for (model, listed) in [TreeModel::Oak, TreeModel::Silhouette].iter().zip(&listed) {
                let seen: Vec<&Given> = given
                    .iter()
                    .filter(|g| g.model == *model && !g.trees.is_empty())
                    .filter(|g| frustum.intersects_aabb(&arena.aabb_of(g.id).expect("resident")))
                    .collect();
                let ids: Vec<NodeId> = seen.iter().map(|g| g.id).collect();
                let mut ranges = Vec::new();
                let mut instances = Vec::new();
                for height in 4..=6 {
                    let start = instances.len() as u32;
                    for g in &seen {
                        for t in g.trees.iter().filter(|t| t.height == height) {
                            let rel = [
                                (t.base[0] - g.origin[0]) as f32,
                                (t.base[1] - g.origin[1]) as f32,
                                (t.base[2] - g.origin[2]) as f32,
                            ];
                            instances.push(TreeInstance::new(rel, g.index, g.id.level, t.morph));
                        }
                    }
                    ranges.push(start..instances.len() as u32);
                }
                let of_model = given.iter().filter(|g| g.model == *model).count();
                partial += usize::from(!ids.is_empty() && ids.len() < of_model / 2);
                compared += instances.len();
                assert_eq!(
                    *listed,
                    Listed {
                        ids,
                        ranges,
                        instances
                    },
                    "frustum {round}, {model:?}"
                );
            }
        }
        // The frusta are worth the name: most see some of the nodes, and
        // the lists compared are not empty ones.
        assert!(partial > 1500, "only {partial} of 2,000 lists were partial");
        assert!(compared > 100_000, "{compared} instances compared");
    }
}
