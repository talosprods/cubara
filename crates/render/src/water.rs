//! The voxel water: where its geometry lives, and which of it is drawn
//! (issue #341).
//!
//! Water is the one translucent thing the world holds, and translucent
//! geometry cannot be drawn the way the blocks are. A block's fragment
//! replaces what is behind it, so it does not matter that two nodes are
//! drawn over the same ground for a few frames while one replaces the other
//! (`uploads.rs`: "two nearly identical surfaces rather than none"). Water
//! drawn twice is water twice as thick: a patch of sea that darkens while a
//! swap is on its way and clears when it lands. So water has its own arena,
//! and its own rule for what is drawn.
//!
//! ## The draws: water that stands, then what runs
//!
//! Every node's water is in one vertex buffer and one index buffer, and the
//! frame draws the used ranges of the indices with **direct** `draw_indexed`s
//! (decision 3): not a draw per node, which on the machine where draws are
//! the binding constraint is hundreds along a coast. A vertex finds its
//! node's origin by the index it carries, as a block's does, so nothing per
//! node is needed at draw time; the indices are written already offset by
//! where their node's vertices are. What is not drawn is not left out of the
//! range but written as zeros: three times vertex 0 is a triangle with no
//! area, which no pixel is in. A freed allocation is zeros, and so is a
//! node's water that is resident and not shown.
//!
//! Not sorted by distance, and not culled: the GPU clips what is out of view.
//! But water writes no depth, so of two water faces over one pixel the later
//! draw is on top, and deep water is opaque: a fall in front of the sea is
//! gone wherever the sea's node comes later in the buffer, and so is the
//! river over its lip, through which one sees the pool and the river below.
//! So **water that stands is drawn first, then the tops of water that runs
//! from the lowest up, then its sides**, whichever order the nodes came in
//! (`docs/WATER_FLOW.md` D18): of two tops an eye sees from above, the
//! higher is the nearer. The index buffer is three regions for it
//! ([`IndexRegions`]). What stands is one draw and the sides are one; the
//! tops are one a node, so that they can be in that order. A world where
//! nothing runs has one draw.
//!
//! Water that runs is drawn from its outside only, by its winding
//! ([`build_water_pipelines`]). Where a fall or a river's bend is seen from
//! inside, it is seen through a nearer face of the same water, and drawn
//! later it would lie over that one. An eye in the water sees every face.
//!
//! Water that stands keeps the order its mesh has, walls and all: where a
//! cave cuts a lake its wall is as often seen through the lake's top as from
//! the cave, so no one order is right for it.
//!
//! ## Which water is drawn
//!
//! A node replaces coarser or finer nodes over the same ground, and for a
//! while both are resident. **A node's water is drawn unless a coarser node
//! over it is resident with water of its own** ([`Cover`]). While a coarse
//! node is held and its finer replacements arrive one by one, the coarse
//! water is the one drawn; the frame the coarse node leaves, the finer water
//! shows, all of it at once. The other way round, the coarse node's water
//! shows the frame it arrives and the finer nodes' is hidden from then on.
//! At no time is the same sea drawn twice, and at no time is it not drawn.
//!
//! The renderer does not know what a level of detail is (Rule 3): the caller
//! says which nodes are coarser than the one it hands over
//! ([`WaterMesh::coarser`]), and this module only keeps the rule.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cubara_voxel::water::{WaterLook, CLOCK_SECONDS, STILL};
use cubara_voxel::{Face, Mesh, Vertex};

use crate::anchor::{self, Anchor};
use crate::arena::{NodeId, NodeIndexAllocator, SlabAllocator};
use crate::flow_tile;
use crate::haze::Haze;

/// How much of what is behind it water hides, near the eye (issue #341,
/// decision 4): the issue's number. Toward the far terrain's join it rises
/// to 1 ([`join_uniform`]).
pub const WATER_ALPHA: f32 = 0.65;

/// How far the eye sees under water, in blocks: past it everything is the
/// haze's colour (issue #341, decision 5 said 24; the owner chose 48 from
/// images, decision 7: chosen, not derived).
pub const UNDER_WATER_SIGHT: f32 = 48.0;

/// What "fully" is taken to mean in [`UNDER_WATER_SIGHT`]: an exponential
/// haze never hides a thing altogether, so what is left of it at that
/// distance is one step of an 8-bit colour. Chosen, not derived.
pub const UNDER_WATER_REMAINDER: f32 = 1.0 / 256.0;

/// The haze a frame is drawn with while the eye is in water: as thick at any
/// height (`1 / scale_height` is 0, so it is `1 - exp(-density * distance)`),
/// and thick enough that [`UNDER_WATER_REMAINDER`] of a thing is left at
/// [`UNDER_WATER_SIGHT`].
pub fn under_water_haze() -> Haze {
    Haze {
        density: -UNDER_WATER_REMAINDER.ln() / UNDER_WATER_SIGHT,
        scale_height: f32::INFINITY,
    }
}

/// The colour of the haze under water at the surface and far below it
/// (linear RGB), and the depth scale, in blocks, over which it goes from the
/// one to the other. They are written here only: every pass reads the frame's haze colour, at the hour.
/// Chosen, not derived: the owner's, from images (issue #341, decision 7).
pub const UNDER_WATER_SURFACE_COLOUR: [f32; 3] = [0.25, 0.50, 0.80];
pub const UNDER_WATER_DEEP_COLOUR: [f32; 3] = [0.01, 0.10, 0.35];
pub const UNDER_WATER_DEPTH_SCALE: f32 = 6.0;

/// How far toward the deep colour the haze is for an eye `depth` blocks
/// under the surface.
pub fn depth_amount(depth: f32) -> f32 {
    1.0 - (-depth.max(0.0) / UNDER_WATER_DEPTH_SCALE).exp()
}

/// The colour of the water's haze for an eye `depth` blocks under the
/// surface. Everything the frame draws fades into it -- the pipelines that
/// haze per fragment by their own constants (`mesh.wgsl`, `water.wgsl`), the
/// rest through the frame uniform's fog colour, and the sky through the
/// clear colour -- so the three cannot disagree.
pub fn haze_colour(depth: f32) -> glam::Vec3 {
    glam::Vec3::from(UNDER_WATER_SURFACE_COLOUR).lerp(
        glam::Vec3::from(UNDER_WATER_DEEP_COLOUR),
        depth_amount(depth),
    )
}

/// `FrameUniform::haze` under water: `[density, 0, 0, 0]`, as thick at any
/// height.
pub fn under_water_uniform() -> [f32; 4] {
    [under_water_haze().density, 0.0, 0.0, 0.0]
}

/// `constants` with `uw_haze` -- the per-fragment haze under water, whose
/// density it is -- set, for the second set of pipelines.
pub fn with_haze<'a>(constants: &[(&'a str, f64)]) -> Vec<(&'a str, f64)> {
    constants
        .iter()
        .copied()
        .filter(|(name, _)| *name != "uw_haze")
        .chain([("uw_haze", under_water_haze().density as f64)])
        .collect()
}

/// The colour laid over the whole frame while the eye is in water, linear
/// RGB and how much of it (issue #341, decision 5). Chosen, not derived:
/// the first value tried, and the owner's to change from images
/// (decision 7).
pub const UNDER_WATER_TINT: [f32; 4] = [0.02, 0.10, 0.30, 0.40];

/// `FrameUniform::water` for a frame whose far terrain joins the voxels
/// `join` blocks from the eye: the water is [`WATER_ALPHA`] up to half of
/// that and opaque from the join on, as the far terrain's water beyond it is
/// (#342). `None`, a frame with no far terrain to meet: `[0, 0]`, which
/// `water.wgsl` reads as "[`WATER_ALPHA`] at any distance".
pub fn join_uniform(join: Option<f32>) -> [f32; 4] {
    match join {
        Some(join) if join > 0.0 => [0.5 * join, join, 0.0, 0.0],
        _ => [0.0; 4],
    }
}

/// How opaque water `distance` blocks from the eye is, in a frame whose far
/// terrain joins at `join`: `water.wgsl`'s vertex stage, on the CPU.
pub fn alpha_at(distance: f32, join: Option<f32>) -> f32 {
    let [start, end, ..] = join_uniform(join);
    let toward_join = if end > start {
        ((distance - start) / (end - start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    WATER_ALPHA + (1.0 - WATER_ALPHA) * toward_join
}

/// How opaque water is where the view runs `path` blocks through it
/// (issue #341): [`WATER_ALPHA`] at a path of 0 -- the look of a shore, the
/// owner's -- rising linearly to 1 at [`UNDER_WATER_SIGHT`], the distance one
/// sees under water (one constant, not two), and 1 from there on, so deep
/// water is closed and nothing behind it shows through. `water.wgsl`'s
/// fragment stage, on the CPU. The far terrain's water is opaque, so at 1
/// the near water is that colour and the two meet without another rule.
pub fn path_alpha(path: f32) -> f32 {
    WATER_ALPHA + (1.0 - WATER_ALPHA) * (path / UNDER_WATER_SIGHT).clamp(0.0, 1.0)
}

/// The way the view runs through water at one pixel, in blocks along the
/// ray: the water's surface fragment is at view depth `surface`, what the
/// scene's depth holds behind it at `scene` (both in blocks along the view
/// axis, [`crate::render`]'s depth constants undo the buffer's value), and
/// `ray_scale` is `sqrt(1 + x^2 + y^2)` of the pixel's off-axis tangents,
/// which turns a distance along the axis into one along the ray.
/// `water.wgsl` computes the same from the pixel.
pub fn view_path(scene: f32, surface: f32, ray_scale: f32) -> f32 {
    (scene - surface).max(0.0) * ray_scale
}

/// The opacity the fragment of a water surface is drawn with: the larger of
/// [`alpha_at`] (the far terrain's join, per vertex) and [`path_alpha`] of
/// the way through. `path` is `None` for a frame whose eye is in water: what
/// is behind the surface seen from under it is air, so the way behind the
/// fragment says nothing and the surface keeps [`alpha_at`]'s alone (the
/// view under water, #341 decision 5/7, does not move).
pub fn alpha_through(distance: f32, join: Option<f32>, path: Option<f32>) -> f32 {
    let near = alpha_at(distance, join);
    match path {
        Some(path) => near.max(path_alpha(path)),
        None => near,
    }
}

/// What the water's pipelines are built with beside the scene's constants
/// ([`crate::MeshAssets::water_paint`]): the still water's layer of the block
/// texture array, that texture's mean colour in linear light, which a river
/// has too, and how moving water looks. Fixed for as long as a renderer draws
/// with it, like the light's fog and unlike the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterPaint {
    pub layer: u32,
    pub mean: [f32; 3],
    pub look: WaterLook,
}

/// `water.wgsl`'s pipeline constants: `mesh` is the mesh pipeline's
/// ([`crate::render::mesh_pipeline_constants`]) -- the same light, fog and
/// viewport -- less the ambient-occlusion floor, which water has none of,
/// and with the water's own: its texture layer, its alpha, and how it looks
/// where it runs.
pub fn pipeline_constants(
    mesh: &[(&'static str, f64)],
    WaterPaint { layer, mean, look }: WaterPaint,
) -> Vec<(&'static str, f64)> {
    // Four bits a speed, the slowest lowest.
    let speeds = look.speeds.iter().rev().fold(0u32, |all, s| {
        debug_assert!(*s < 16, "a speed is four bits");
        (all << 4) | u32::from(*s)
    });
    let shares = [
        ("water_alpha", WATER_ALPHA),
        ("water_sight", UNDER_WATER_SIGHT),
        ("uw_haze", 0.0),
        ("water_r", mean[0]),
        ("water_g", mean[1]),
        ("water_b", mean[2]),
        ("foam_mix", look.foam),
        ("foam_alpha", look.foam_alpha),
        ("white_from", look.white),
        ("edge_foam", look.edge),
        // A line of no width has no foam and divides by nothing.
        ("edge_wide", look.edge_wide.max(0.01)),
        ("streaks", look.streaks),
        ("fall_shade", look.fall),
        ("fall_alpha", look.fall_alpha),
        ("run_alpha", look.run_alpha),
        ("strands_alpha", look.strands),
        ("mist_alpha", look.mist),
        ("tile_blocks", flow_tile::BLOCKS as f32),
    ];
    mesh.iter()
        .copied()
        .filter(|(name, _)| *name != "ao_floor")
        .chain([
            ("water_layer", layer as f64),
            ("flow_speeds", speeds as f64),
        ])
        .chain(shares.map(|(name, share)| (name, share as f64)))
        .collect()
}

/// What a frame's caller knows of its view of the water, and this crate
/// cannot (Rule 3: it has no world and no ring schedule).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterView {
    /// The eye is in water -- the world's to say, of the eye's cell. The
    /// frame is then hazed as water hazes ([`under_water_haze`]) and tinted
    /// ([`UNDER_WATER_TINT`]).
    pub under_water: bool,
    /// How many blocks under the water's surface the eye is (0 in air): what
    /// the haze's colour deepens by ([`haze_colour`]).
    pub depth: f32,
    /// How far from the eye the far terrain takes over from the voxels, in
    /// blocks, or `None` for a frame with no far terrain to meet: the water
    /// is opaque from there on, as the far terrain's is ([`join_uniform`]).
    pub join: Option<f32>,
    /// How long the water has been running, in seconds, from any moment on:
    /// what moves the tiles of water that runs. The caller's own time on
    /// screen, no part of the world: two frames with one clock are the same
    /// frame, and a picture without a clock is drawn at 0.
    pub clock: f64,
    /// Whether drops jump up where water falls ([`crate::drops`]).
    pub drops: bool,
}

/// `FrameUniform::water` for a frame that sees the water as `view` says: the
/// far terrain's join ([`join_uniform`]) and the clock of the running water,
/// which starts again every [`CLOCK_SECONDS`] so that an `f32` still counts
/// it in parts of a texel after a day.
pub fn frame_uniform(view: &WaterView) -> [f32; 4] {
    let [start, end, ..] = join_uniform(view.join);
    [start, end, view.clock.rem_euclid(CLOCK_SECONDS) as f32, 0.0]
}

/// A node's water, as the mesher made it, and what the arena needs to know
/// to draw it once.
#[derive(Default)]
pub struct WaterMesh {
    /// The water faces, in blocks from the node's corner whatever the
    /// node's level (`cubara_voxel::NodeMesh::water`).
    pub mesh: Mesh,
    /// Every node that covers this one's ground more coarsely -- its
    /// ancestors in the caller's tree, in any order. While one of them is
    /// resident with water of its own, this node's is not drawn.
    pub coarser: Vec<NodeId>,
}

/// Which resident water is drawn: the rule of the module's header, with no
/// buffer in it.
#[derive(Default)]
struct Cover {
    /// Every resident node, and the nodes coarser than it.
    coarser: BTreeMap<NodeId, Vec<NodeId>>,
    /// For a node, resident or not: the resident nodes it is coarser than.
    finer: BTreeMap<NodeId, BTreeSet<NodeId>>,
}

impl Cover {
    /// Whether a coarser node than `id` is resident: `id`'s water is then
    /// not drawn.
    fn covered(&self, id: NodeId) -> bool {
        self.coarser
            .get(&id)
            .is_some_and(|coarser| coarser.iter().any(|c| self.coarser.contains_key(c)))
    }

    /// `id` becomes resident. Returns the resident nodes it is coarser
    /// than: what it covers from now on.
    fn arrive(&mut self, id: NodeId, coarser: Vec<NodeId>) -> Vec<NodeId> {
        for &c in &coarser {
            self.finer.entry(c).or_default().insert(id);
        }
        self.coarser.insert(id, coarser);
        self.finer_than(id)
    }

    /// `id` is resident no longer. Returns the resident nodes it was
    /// coarser than: what it covered, and may cover no longer.
    fn leave(&mut self, id: NodeId) -> Vec<NodeId> {
        for c in self.coarser.remove(&id).unwrap_or_default() {
            if let Some(set) = self.finer.get_mut(&c) {
                set.remove(&id);
                if set.is_empty() {
                    self.finer.remove(&c);
                }
            }
        }
        self.finer_than(id)
    }

    fn finer_than(&self, id: NodeId) -> Vec<NodeId> {
        self.finer
            .get(&id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }
}

/// Which of the frame's draws a face is in, in the order they are drawn, and
/// so which region of the index buffer its indices are in (the module's
/// header): water that stands, the tops of water that runs, its other faces.
const STANDS: usize = 0;
const TOPS: usize = 1;
const SIDES: usize = 2;
const DRAWS: usize = 3;

/// The draw a face with this vertex is in.
fn draw_of(vertex: &Vertex) -> usize {
    if vertex.flow().0 == STILL {
        STANDS
    } else if vertex.face() == Face::PosY {
        TOPS
    } else {
        SIDES
    }
}

/// `mesh`'s triangles by the draw they are in, each in the mesh's own order
/// but the tops that run, which are from the lowest up. By what a triangle's
/// first vertex says and not by [`Mesh::face_indices`], which a mesh nobody
/// grouped has not.
fn by_draw(mesh: &Mesh) -> [Vec<u32>; DRAWS] {
    let mut draws: [Vec<[u32; 3]>; DRAWS] = Default::default();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let draw = draw_of(&mesh.vertices[triangle[0] as usize]);
        draws[draw].push(*triangle);
    }
    draws[TOPS].sort_by_key(|triangle| highest(mesh, triangle));
    // A fall's body, the strands before it, and the mist before them.
    draws[SIDES].sort_by_key(|triangle| mesh.vertices[triangle[0] as usize].sheet() as u32);
    draws.map(Vec::into_flattened)
}

/// How high the highest corner of these `indices` of `mesh` stands over the
/// node's own, in sixteenths of a block.
fn highest(mesh: &Mesh, indices: &[u32]) -> i32 {
    let corners = indices.iter().map(|&i| &mesh.vertices[i as usize]);
    corners
        .map(|corner| corner.y() as i32 * 16 - corner.drop_16ths() as i32)
        .max()
        .unwrap_or(0)
}

/// The index buffer as one region for each draw. Water that stands has the
/// front of the buffer. What runs has the rest, its tops from the front of
/// that and its sides from the back, growing toward each other: how much of
/// a flood is sides is anything from none to most of it.
#[derive(Clone)]
struct IndexRegions {
    /// Where the part of the water that runs begins.
    runs_at: u32,
    capacity: u32,
    /// What is taken in each region, counted from the end it grows from. The
    /// tops and the sides could each fill the part they share; that they
    /// never meet is [`alloc`](Self::alloc)'s to hold.
    regions: [SlabAllocator; DRAWS],
}

impl IndexRegions {
    fn new([stands, runs]: [u32; 2]) -> Self {
        Self {
            runs_at: stands,
            capacity: stands + runs,
            regions: [stands, runs, runs].map(SlabAllocator::new),
        }
    }

    /// Room for `n` indices of `draw`: where they go in the buffer, or
    /// `None` when there is none.
    fn alloc(&mut self, draw: usize, n: u32) -> Option<u32> {
        let off = self.regions[draw].alloc(n)?;
        if self.used_end(TOPS) + self.used_end(SIDES) > self.capacity - self.runs_at {
            self.regions[draw].free(off, n);
            return None;
        }
        Some(match draw {
            STANDS => off,
            TOPS => self.runs_at + off,
            _ => self.capacity - off - n,
        })
    }

    fn free(&mut self, draw: usize, at: u32, n: u32) {
        let off = match draw {
            STANDS => at,
            TOPS => at - self.runs_at,
            _ => self.capacity - at - n,
        };
        self.regions[draw].free(off, n);
    }

    fn used_end(&self, draw: usize) -> u32 {
        self.regions[draw].used_end()
    }

    /// What is taken of the buffer, region by region.
    fn used(&self) -> [Range<u32>; DRAWS] {
        [
            0..self.used_end(STANDS),
            self.runs_at..self.runs_at + self.used_end(TOPS),
            self.capacity - self.used_end(SIDES)..self.capacity,
        ]
    }
}

/// Where a node's water is in the arena.
struct Slot {
    base_vertex: u32,
    vertex_len: u32,
    /// The node's indices as the index buffer holds them while it is drawn,
    /// and where: each draw's, offset by `base_vertex`. Kept, so that water
    /// hidden under a coarser node's can be shown again without its mesh.
    runs: [IndexWrite; DRAWS],
    /// The node's entry in the arena's origins.
    node_index: u32,
    /// The node's corner, in world blocks: what a rebase re-expresses.
    origin: [i32; 3],
    /// How high the highest of its tops that run stands in the world, in
    /// sixteenths of a block: when they are drawn.
    height: i32,
    /// Whether the index buffer holds `runs` (drawn) or zeros (not).
    drawn: bool,
}

impl Slot {
    /// The writes that put the node's indices in the index buffer, or zeros
    /// in their place.
    fn writes(&self, drawn: bool) -> impl Iterator<Item = IndexWrite> + '_ {
        let runs = self.runs.iter().filter(|run| !run.indices.is_empty());
        runs.map(move |run| IndexWrite {
            at: run.at,
            indices: if drawn {
                run.indices.clone()
            } else {
                vec![0; run.indices.len()]
            },
        })
    }

    fn index_len(&self) -> u32 {
        self.runs.iter().map(|run| run.indices.len() as u32).sum()
    }
}

/// Something to write to the index buffer: `indices` at index `at`.
#[derive(Debug, PartialEq, Eq)]
struct IndexWrite {
    at: u32,
    indices: Vec<u32>,
}

impl IndexWrite {
    fn range(&self) -> Range<u32> {
        self.at..self.at + self.indices.len() as u32
    }
}

/// What a node's water was given, for the arena to upload its vertices by.
struct Placed {
    base_vertex: u32,
    node_index: u32,
    writes: Vec<IndexWrite>,
}

/// The arena without its buffers: what is allocated where, which water is
/// drawn, and so what the index buffer has to hold. Everything the arena
/// decides is decided here, where a test can read it with no GPU.
///
/// **Every index outside a drawn node's range is zero.** The buffer starts
/// as zeros, a node that is hidden or freed has zeros written over it, and
/// nothing else is written.
struct Ledger {
    vertices: SlabAllocator,
    indices: IndexRegions,
    nodes: NodeIndexAllocator,
    slots: BTreeMap<NodeId, Slot>,
    /// Where the tops that run are of each node that is drawn and has any,
    /// by their height: from the lowest up, the order they are drawn in.
    tops: BTreeMap<(i32, NodeId), Range<u32>>,
    cover: Cover,
    /// Nodes whose water is uploaded and not drawn: the veil's (issue #465,
    /// [`crate::veil`]), which hides a node's blocks, trees and water alike.
    veiled: std::collections::HashSet<NodeId>,
}

impl Ledger {
    /// Room for `vertices`, and for the indices of water that stands and of
    /// water that runs.
    fn new(vertices: u32, indices: [u32; 2]) -> Self {
        Self {
            vertices: SlabAllocator::new(vertices),
            indices: IndexRegions::new(indices),
            nodes: NodeIndexAllocator::new(),
            slots: BTreeMap::new(),
            tops: BTreeMap::new(),
            cover: Cover::default(),
            veiled: std::collections::HashSet::new(),
        }
    }

    /// Take room for a node's water -- `vertex_len` vertices, and the
    /// indices of each draw ([`by_draw`]), counted from its own first
    /// vertex, its tops that run at `height` ([`Slot::height`]) -- in place
    /// of any it had. `None` when there is no room, and
    /// then nothing has changed: water the node had is still held, and still
    /// drawn if it was. A sea whose shore a flood re-meshes in a full arena
    /// is the sea it was a moment ago, not a hole.
    ///
    /// A veiled node stays veiled.
    fn place(
        &mut self,
        id: NodeId,
        (origin, height): ([i32; 3], i32),
        vertex_len: u32,
        draws: [Vec<u32>; DRAWS],
        coarser: Vec<NodeId>,
    ) -> Option<Placed> {
        // The room of the water it replaces counts, so that is given back
        // before any is asked for -- and taken back as it was, by what the
        // allocators held before, if the asking fails.
        let old = self.slots.remove(&id).map(|old| {
            let held = (self.vertices.clone(), self.indices.clone());
            self.release(&old);
            (old, held)
        });
        let lens = draws.each_ref().map(|indices| indices.len() as u32);
        let node_index = match &old {
            Some((old, _)) => Some(old.node_index),
            None => self.nodes.alloc(),
        };
        let room = node_index.and_then(|n| Some((n, self.room(vertex_len, lens)?)));
        let Some((node_index, (base_vertex, at))) = room else {
            match (old, node_index) {
                (Some((old, (vertices, indices))), _) => {
                    self.vertices = vertices;
                    self.indices = indices;
                    self.slots.insert(id, old);
                }
                (None, Some(n)) => self.nodes.free(n),
                (None, None) => {}
            }
            return None;
        };
        // What it had is wiped before what it has is written: the two may
        // share room.
        let mut writes = Vec::new();
        if let Some((old, _)) = &old {
            if old.drawn {
                writes.extend(old.writes(false));
            }
            self.tops.remove(&(old.height, id));
            self.cover.leave(id);
        }
        let runs = std::array::from_fn(|draw| IndexWrite {
            at: at[draw],
            indices: draws[draw].iter().map(|i| i + base_vertex).collect(),
        });
        self.slots.insert(
            id,
            Slot {
                base_vertex,
                vertex_len,
                runs,
                node_index,
                origin,
                height,
                // Its room in the buffer is zeros: nothing of it is drawn
                // until `show` says so below.
                drawn: false,
            },
        );
        let covers = self.cover.arrive(id, coarser);
        for node in std::iter::once(id).chain(covers) {
            writes.extend(self.show(node));
        }
        Some(Placed {
            base_vertex,
            node_index,
            writes,
        })
    }

    /// Room for `vertices` and for the indices of each draw, all of it or
    /// none: the first vertex, and where each draw's indices go.
    fn room(&mut self, vertices: u32, indices: [u32; DRAWS]) -> Option<(u32, [u32; DRAWS])> {
        let base_vertex = self.vertices.alloc(vertices)?;
        let mut at = [0; DRAWS];
        for (draw, n) in indices.into_iter().enumerate() {
            let Some(room) = self.indices.alloc(draw, n) else {
                self.vertices.free(base_vertex, vertices);
                for (taken, (at, n)) in at.into_iter().zip(indices).enumerate().take(draw) {
                    self.indices.free(taken, at, n);
                }
                return None;
            };
            at[draw] = room;
        }
        Some((base_vertex, at))
    }

    /// Give back the room `slot`'s vertices and indices are in.
    fn release(&mut self, slot: &Slot) {
        self.vertices.free(slot.base_vertex, slot.vertex_len);
        for (draw, run) in slot.runs.iter().enumerate() {
            self.indices.free(draw, run.at, run.indices.len() as u32);
        }
    }

    /// Free `id`'s water. `None` if it holds none.
    fn remove(&mut self, id: NodeId) -> Option<Vec<IndexWrite>> {
        let slot = self.slots.remove(&id)?;
        self.veiled.remove(&id);
        let mut writes = Vec::new();
        if slot.drawn {
            writes.extend(slot.writes(false));
        }
        self.tops.remove(&(slot.height, id));
        self.release(&slot);
        self.nodes.free(slot.node_index);
        for node in self.cover.leave(id) {
            writes.extend(self.show(node));
        }
        Some(writes)
    }

    /// Make the index buffer hold what the rule says of `id`: its indices
    /// if no coarser node is resident, zeros if one is. The writes that do
    /// it, none when the buffer already does.
    fn show(&mut self, id: NodeId) -> Vec<IndexWrite> {
        let drawn = !self.cover.covered(id) && !self.veiled.contains(&id);
        let slot = self.slots.get_mut(&id);
        let Some(slot) = slot.filter(|slot| slot.drawn != drawn) else {
            return Vec::new();
        };
        slot.drawn = drawn;
        let tops = slot.runs[TOPS].range();
        if drawn && !tops.is_empty() {
            self.tops.insert((slot.height, id), tops);
        } else {
            self.tops.remove(&(slot.height, id));
        }
        slot.writes(drawn).collect()
    }

    /// What the frame draws, in the order it is drawn in: each a range of the
    /// index buffer, and whether its water runs.
    fn draws(&self) -> impl Iterator<Item = (Range<u32>, bool)> + '_ {
        let [stands, _, sides] = self.indices.used();
        let tops = self.tops.values().map(|tops| (tops.clone(), true));
        std::iter::once((stands, false))
            .chain(tops)
            .chain([(sides, true)])
            .filter(|(range, _)| !range.is_empty())
    }

    /// How many indices the frame's draws cover together.
    fn drawn_indices(&self) -> u32 {
        self.draws().map(|(range, _)| range.len() as u32).sum()
    }
}

/// How full a [`WaterArena`] is, and what it has refused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaterUsage {
    /// Nodes with water resident, drawn or not.
    pub nodes: u32,
    pub vertices_used: u32,
    pub vertices_capacity: u32,
    pub indices_used: u32,
    pub indices_capacity: u32,
    /// The indices the frame's draws cover.
    pub drawn_indices: u32,
    /// Inserts refused because the arena was full, over its whole life:
    /// each one is a node drawn with the water it had before, or with none
    /// if it had none.
    pub refused: u64,
}

/// Every resident node's water in one vertex and one index buffer, drawn
/// with two direct `draw_indexed`s (the module's header).
pub struct WaterArena {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    /// One origin per resident node, as [`ChunkArena`](crate::ChunkArena)'s
    /// are -- anchor-relative, the scale in `.w` -- but this arena's own: a
    /// node of nothing but water has no slot in that one, and a node sliding
    /// into place (issue #380) lowers its blocks there, not the sea.
    origins_buffer: wgpu::Buffer,
    origins_bind_group: wgpu::BindGroup,
    /// The CPU copy of `origins_buffer`: a rebase rewrites the resident
    /// entries and uploads the used prefix in one write.
    origins: Vec<[f32; 4]>,
    anchor: Anchor,
    ledger: Ledger,
    /// Where drops jump up from this water ([`crate::drops`]).
    drops: crate::drops::Drops,
    /// Per-insert scratch: a node's vertices with its origin slot stamped in.
    stamped: Vec<Vertex>,
    refused: u64,
    /// True while the current episode of being full has been warned about.
    warned_full: bool,
}

impl WaterArena {
    /// How many vertices and indices the streamed world's water may take.
    /// Chosen, not derived. A calm sea is one quad a node (its surface merges
    /// whole), 6,400 vertices of it at radius 64; water that runs is a quad a
    /// cell, and a large flood has 118,000 cells running at once (measured on
    /// a prototype, `docs/WATER_FLOW.md` section 8), 472,000 vertices. This
    /// is twice that: 16 MiB and 6 MiB. An insert past it is refused, counted
    /// ([`WaterUsage::refused`]) and warned about, and the node keeps the
    /// water it had.
    ///
    /// A quarter of the indices is for water that stands: as much as all
    /// water had before any of it ran, 40 times a calm sea at radius 64.
    pub const VERTICES: u32 = 1_048_576;
    pub const INDICES: [u32; 2] = [Self::VERTICES / 8 * 3, Self::VERTICES / 8 * 9];

    /// An empty arena of the streamed world's size.
    pub fn new(device: &wgpu::Device, anchor: Anchor) -> Self {
        Self::with_capacity(device, anchor, Self::VERTICES, Self::INDICES)
    }

    /// An empty arena holding at most `vertices`, and so many indices of
    /// water that stands and of water that runs.
    pub fn with_capacity(
        device: &wgpu::Device,
        anchor: Anchor,
        vertices: u32,
        [stands, runs]: [u32; 2],
    ) -> Self {
        // Never zero-sized: a buffer of no bytes cannot be bound.
        let (vertices, stands) = (vertices.max(4), stands.max(6));
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water-arena-vertices"),
            size: vertices as u64 * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Zeros until written (WebGPU's rule for a new buffer), which is
        // what an index nothing draws has to be.
        let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water-arena-indices"),
            size: (stands + runs) as u64 * std::mem::size_of::<u32>() as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let origins_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water-arena-node-origins"),
            size: crate::arena::MAX_NODES as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The origins group's second binding is how late each node stands
        // (issue #423, `crate::late`). The water does not sweep and its
        // shader reads none, but the layout is the chunk arena's: this is
        // that binding, zeroed and never written.
        let late_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water-arena-node-late"),
            size: crate::arena::MAX_NODES as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let origins_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water-arena-node-origins-bind-group"),
            layout: &crate::render::origins_bind_group_layout(device),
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
        Self {
            vertex_buffer,
            index_buffer,
            origins_buffer,
            origins_bind_group,
            origins: vec![[0.0; 4]; crate::arena::MAX_NODES as usize],
            anchor,
            ledger: Ledger::new(vertices, [stands, runs]),
            drops: crate::drops::Drops::new(device),
            stamped: Vec::new(),
            refused: 0,
            warned_full: false,
        }
    }

    /// An arena exactly as big as a whole, known scene's water, holding it:
    /// each node's id, its corner in world blocks, and its water.
    pub fn from_meshed<'a>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        anchor: Anchor,
        nodes: impl IntoIterator<Item = (NodeId, [i32; 3], &'a WaterMesh)>,
    ) -> Self {
        let nodes: Vec<_> = nodes.into_iter().collect();
        let (mut vertices, mut stands, mut runs) = (0, 0, 0);
        for (_, _, water) in &nodes {
            let draws = by_draw(&water.mesh).map(|indices| indices.len() as u32);
            vertices += water.mesh.vertices.len() as u32;
            stands += draws[STANDS];
            runs += draws[TOPS] + draws[SIDES];
        }
        let mut arena = Self::with_capacity(device, anchor, vertices, [stands, runs]);
        for (id, origin, water) in nodes {
            arena.insert(queue, id, origin, water);
        }
        // What a whole scene's water comes to, beside the chunk arena's line
        // (`ChunkArena::from_meshed`): the measure the streamed arena's
        // fixed size ([`Self::VERTICES`]) is to be read against.
        log::info!(
            "{} nodes with water, {vertices} vertices and {} indices of it",
            arena.usage().nodes,
            stands + runs
        );
        arena
    }

    /// Take `water`, the water of the node `id` whose corner is the block
    /// `origin`, in place of any the node had. Returns whether it was taken:
    /// not when it is empty (the node then has none), and not when the arena
    /// is full, which is counted, and the node keeps what it had. Whether it
    /// is drawn is the rule's ([`is_drawn`](Self::is_drawn)).
    pub fn insert(
        &mut self,
        queue: &wgpu::Queue,
        id: NodeId,
        origin: [i32; 3],
        water: &WaterMesh,
    ) -> bool {
        if water.mesh.indices.is_empty() {
            self.remove(queue, id);
            return false;
        }
        let draws = by_draw(&water.mesh);
        let height = origin[1] * 16 + highest(&water.mesh, &draws[TOPS]);
        let Some(placed) = self.ledger.place(
            id,
            (origin, height),
            water.mesh.vertices.len() as u32,
            draws,
            water.coarser.clone(),
        ) else {
            self.refused += 1;
            if !self.warned_full {
                let usage = self.usage();
                log::warn!(
                    "water arena full (v {}/{}, i {}/{}, nodes {}) -- a node keeps the water it \
                     had, or has none; WaterArena::VERTICES and INDICES are chosen, not derived",
                    usage.vertices_used,
                    usage.vertices_capacity,
                    usage.indices_used,
                    usage.indices_capacity,
                    usage.nodes,
                );
                self.warned_full = true;
            }
            return false;
        };
        self.warned_full = false;
        self.stamped.clear();
        self.stamped.extend(
            water
                .mesh
                .vertices
                .iter()
                .map(|v| v.with_node_index(placed.node_index)),
        );
        queue.write_buffer(
            &self.vertex_buffer,
            placed.base_vertex as u64 * std::mem::size_of::<Vertex>() as u64,
            bytemuck::cast_slice(&self.stamped),
        );
        // In blocks from the node's corner at any level, so the scale is 1.
        let o = anchor::offset(origin, self.anchor);
        self.origins[placed.node_index as usize] = [o.x, o.y, o.z, 1.0];
        queue.write_buffer(
            &self.origins_buffer,
            placed.node_index as u64 * 16,
            bytemuck::bytes_of(&self.origins[placed.node_index as usize]),
        );
        self.write(queue, &placed.writes);
        let node = (origin, placed.node_index);
        self.drops.insert(queue, id, node, &water.mesh.splashes);
        true
    }

    /// Hide `id`'s water behind the veil (`veiled`), or show it again
    /// (issue #465, [`crate::veil`]): held either way, the index buffer's
    /// zeros or its indices, in the frame this is called before. A node
    /// with no water here is not remembered.
    pub fn set_veiled(&mut self, queue: &wgpu::Queue, id: NodeId, veiled: bool) {
        if veiled {
            if !self.ledger.slots.contains_key(&id) {
                return;
            }
            self.ledger.veiled.insert(id);
        } else if !self.ledger.veiled.remove(&id) {
            return;
        }
        let writes = self.ledger.show(id);
        self.write(queue, &writes);
    }

    /// Stop holding `id`'s water. Returns whether it held any.
    pub fn remove(&mut self, queue: &wgpu::Queue, id: NodeId) -> bool {
        self.drops.remove(id);
        match self.ledger.remove(id) {
            Some(writes) => {
                self.write(queue, &writes);
                true
            }
            None => false,
        }
    }

    /// Free every node's water.
    pub fn clear(&mut self, queue: &wgpu::Queue) {
        let ids: Vec<NodeId> = self.ledger.slots.keys().copied().collect();
        for id in ids {
            self.remove(queue, id);
        }
    }

    fn write(&self, queue: &wgpu::Queue, writes: &[IndexWrite]) {
        for w in writes {
            queue.write_buffer(
                &self.index_buffer,
                w.at as u64 * std::mem::size_of::<u32>() as u64,
                bytemuck::cast_slice(&w.indices),
            );
        }
    }

    /// The render anchor the origins are relative to.
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Re-express every resident node's origin against `anchor` (issue
    /// #379), as [`ChunkArena::rebase`](crate::ChunkArena::rebase) does: one
    /// write of the used prefix, nothing per vertex.
    pub fn rebase(&mut self, queue: &wgpu::Queue, anchor: Anchor) {
        if anchor == self.anchor {
            return;
        }
        self.anchor = anchor;
        for slot in self.ledger.slots.values() {
            let o = anchor::offset(slot.origin, anchor);
            self.origins[slot.node_index as usize] = [o.x, o.y, o.z, 1.0];
        }
        let used = self.ledger.nodes.used() as usize;
        queue.write_buffer(
            &self.origins_buffer,
            0,
            bytemuck::cast_slice(&self.origins[..used]),
        );
    }

    /// Whether `id` has water here, drawn or not.
    pub fn contains(&self, id: NodeId) -> bool {
        self.ledger.slots.contains_key(&id)
    }

    /// Whether `id`'s water is drawn: it is resident, and no coarser node
    /// over it is.
    pub fn is_drawn(&self, id: NodeId) -> bool {
        self.ledger.slots.get(&id).is_some_and(|slot| slot.drawn)
    }

    pub fn usage(&self) -> WaterUsage {
        let slots = || self.ledger.slots.values();
        WaterUsage {
            nodes: self.ledger.slots.len() as u32,
            vertices_used: slots().map(|s| s.vertex_len).sum(),
            vertices_capacity: self.ledger.vertices.capacity(),
            indices_used: slots().map(Slot::index_len).sum(),
            indices_capacity: self.ledger.indices.capacity,
            drawn_indices: self.ledger.drawn_indices(),
            refused: self.refused,
        }
    }

    /// How many indices the frame's draws cover: 0 when no water is resident,
    /// and the frame then binds nothing for it.
    pub fn drawn_indices(&self) -> u32 {
        self.ledger.drawn_indices()
    }

    /// `@group(1)` of `water.wgsl`: this arena's origins.
    pub(crate) fn origins_bind_group(&self) -> &wgpu::BindGroup {
        &self.origins_bind_group
    }

    /// The drops over this water, `each` a place, for an eye `from` that anchor:
    /// of the nodes whose water is drawn, and before it. Returns how many
    /// places there were.
    pub(crate) fn encode_drops(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        (pipeline, camera): (&wgpu::RenderPipeline, &wgpu::BindGroup),
        from: glam::Vec3,
        each: u8,
    ) -> u32 {
        let with = (pipeline, camera, &self.origins_bind_group);
        let from = (self.anchor, from);
        self.drops
            .encode(pass, with, from, each, |id| self.is_drawn(id))
    }

    /// Every index in use, directly, and no draw where there is nothing to
    /// draw. The bind groups are the caller's (`scene.rs`), and the pipelines:
    /// of water that `stands`, and of water that `runs`.
    pub(crate) fn encode(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        [stands, runs]: [&wgpu::RenderPipeline; 2],
    ) {
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        let mut set = None;
        for (range, running) in self.ledger.draws() {
            if set.replace(running) != Some(running) {
                pass.set_pipeline(if running { runs } else { stands });
            }
            pass.draw_indexed(range, 0, 0..1);
        }
    }
}

/// The layout of the water pass's one extra group (group 3 of `water.wgsl`):
/// the scene's depth, bound as a texture while the pass attaches it
/// read-only, which is read by `textureLoad` and never filtered; and the tile
/// water runs in.
pub(crate) fn depth_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("water-scene-depth-bgl"),
        entries: &[
            entry(0, wgpu::TextureSampleType::Depth),
            entry(1, wgpu::TextureSampleType::Float { filterable: true }),
        ],
    })
}

/// The bind group of the scene's depth view and the tile water runs in
/// ([`crate::flow_tile`]) for [`depth_bind_group_layout`]: remade wherever
/// the depth buffer is.
pub(crate) fn depth_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    depth: &wgpu::TextureView,
    flow_tile: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let entry = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water-scene-depth"),
        layout,
        entries: &[entry(0, depth), entry(1, flow_tile)],
    })
}

/// `water.wgsl`'s shader module and pipeline layout: built once, like the
/// mesh pipeline's, and the same groups -- the frame, an arena's origins,
/// the block textures -- and the scene's depth (the water pass's own).
pub(crate) fn build_water_shader_and_layout(
    device: &wgpu::Device,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    textures_bgl: &wgpu::BindGroupLayout,
    depth_bgl: &wgpu::BindGroupLayout,
) -> (wgpu::ShaderModule, wgpu::PipelineLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("water-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::WATER_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("water-layout"),
        bind_group_layouts: &[
            Some(camera_bgl),
            Some(origins_bgl),
            Some(textures_bgl),
            Some(depth_bgl),
        ],
        immediate_size: 0,
    });
    (shader, layout)
}

/// The two water pipelines, of water that stands and of water that runs. The
/// first draws a surface from below too (issue #341, decision 4), the second
/// a face from its outside only (the module's header) unless the eye is
/// `in_water`.
pub(crate) fn build_water_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    constants: &[(&str, f64)],
    in_water: bool,
) -> [wgpu::RenderPipeline; 2] {
    let outside = (!in_water).then_some(wgpu::Face::Back);
    [
        ("vs_main", "fs_main", None),
        ("vs_runs", "fs_runs", outside),
    ]
    .map(|stages| {
        build_water_pipeline_from_module(device, format, shader, layout, constants, stages)
    })
}

/// The water pipeline of the shader's two `stages` and what it culls, for
/// `constants` ([`pipeline_constants`]): the packed vertex of the mesh
/// pipeline, blended over what is drawn already, tested against its depth and
/// writing none.
fn build_water_pipeline_from_module(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    constants: &[(&str, f64)],
    (vs, fs, cull_mode): (&str, &str, Option<wgpu::Face>),
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("water-pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
            buffers: &[Some(crate::render::vertex_layout())],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: crate::render::DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            // Reversed-Z: nearer fragments have greater depth.
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The blend constant of the tint's pass at an hour `over` the daylight:
/// what its colour is multiplied by before it is laid over the frame, the
/// tint's own share of it included.
pub(crate) fn tint_blend_constant(over: glam::Vec3) -> wgpu::Color {
    let share = f64::from(UNDER_WATER_TINT[3]);
    wgpu::Color {
        r: share * f64::from(over.x),
        g: share * f64::from(over.y),
        b: share * f64::from(over.z),
        a: 1.0,
    }
}

/// The pipeline of the tint laid over the frame while the eye is in water
/// (`tint.wgsl`): one triangle over the whole screen, blended, with no depth
/// test and nothing bound. Built once: the hour reaches it as the pass's
/// blend constant ([`tint_blend_constant`]).
pub(crate) fn build_tint_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tint-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/tint.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tint-layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let [r, g, b, a] = UNDER_WATER_TINT.map(f64::from);
    let constants = [("tint_r", r), ("tint_g", g), ("tint_b", b), ("tint_a", a)];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tint-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Constant,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: crate::render::DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::water::FALLING;
    use cubara_voxel::Sheet;

    fn id(level: u32, x: i32) -> NodeId {
        NodeId {
            level,
            pos: [x, 0, 0],
        }
    }

    /// One quad of water: four vertices, six indices.
    const QUAD: [u32; 6] = [0, 1, 2, 2, 3, 0];

    /// The index buffer, as the ledger's writes leave it.
    struct Buffer(Vec<u32>);

    impl Buffer {
        fn new(len: u32) -> Self {
            Self(vec![0; len as usize])
        }

        fn apply(&mut self, writes: &[IndexWrite]) {
            for w in writes {
                let at = w.at as usize;
                self.0[at..at + w.indices.len()].copy_from_slice(&w.indices);
            }
        }

        /// The triangles with any area the frame's draws hold, in the order
        /// they are drawn in: the ones whose three indices are not one
        /// vertex.
        fn drawn(&self, ledger: &Ledger) -> Vec<[u32; 3]> {
            let draws = ledger.draws();
            let indices = draws.flat_map(|(r, _)| &self.0[r.start as usize..r.end as usize]);
            let indices: Vec<u32> = indices.copied().collect();
            let mut triangles = indices.as_chunks::<3>().0.to_vec();
            triangles.retain(|t| !(t[0] == t[1] && t[1] == t[2]));
            triangles
        }

        fn triangles(&self, ledger: &Ledger) -> usize {
            self.drawn(ledger).len()
        }
    }

    /// Put water with so many `quads` for each draw in the ledger as `id`'s,
    /// the vertices of the first draw's before the next's, and all of it as
    /// high as `id` is.
    fn put(
        ledger: &mut Ledger,
        buffer: &mut Buffer,
        id: NodeId,
        quads: [u32; DRAWS],
        coarser: &[NodeId],
    ) -> bool {
        let mut next = 0u32..;
        let draws = quads.map(|n| {
            let quads = next.by_ref().take(n as usize);
            quads.flat_map(|q| QUAD.map(|i| i + 4 * q)).collect()
        });
        let vertices = 4 * quads.iter().sum::<u32>();
        let origin = [0, id.pos[1], 0];
        match ledger.place(
            id,
            (origin, 16 * origin[1]),
            vertices,
            draws,
            coarser.to_vec(),
        ) {
            Some(placed) => {
                buffer.apply(&placed.writes);
                true
            }
            None => false,
        }
    }

    /// One quad of sea.
    fn place(ledger: &mut Ledger, buffer: &mut Buffer, id: NodeId, coarser: &[NodeId]) -> bool {
        put(ledger, buffer, id, [1, 0, 0], coarser)
    }

    fn remove(ledger: &mut Ledger, buffer: &mut Buffer, id: NodeId) {
        let writes = ledger.remove(id).expect("resident");
        buffer.apply(&writes);
    }

    fn drawn(ledger: &Ledger) -> Vec<NodeId> {
        ledger
            .slots
            .iter()
            .filter(|(_, slot)| slot.drawn)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The buffer holds exactly the drawn nodes' indices, each offset by
    /// where its vertices are, and zeros everywhere else.
    fn assert_buffer_is_the_drawn_nodes(ledger: &Ledger, buffer: &Buffer) {
        let mut expected = vec![0u32; buffer.0.len()];
        for slot in ledger.slots.values().filter(|s| s.drawn) {
            // Its quads one after the other, draw by draw.
            let vertices = slot.base_vertex..slot.base_vertex + slot.vertex_len;
            let mut quads = vertices.step_by(4).flat_map(|v| QUAD.map(|i| i + v));
            for run in &slot.runs {
                let at = run.at as usize;
                for cell in &mut expected[at..at + run.indices.len()] {
                    assert_eq!(*cell, 0, "two nodes share room");
                    *cell = quads.next().expect("no more indices than quads");
                }
            }
            assert_eq!(quads.next(), None, "a quad is in no draw");
        }
        assert_eq!(buffer.0, expected);
    }

    #[test]
    fn a_nodes_indices_are_offset_by_where_its_vertices_are() {
        let mut ledger = Ledger::new(64, [96, 0]);
        let mut buffer = Buffer::new(96);
        assert!(place(&mut ledger, &mut buffer, id(0, 0), &[]));
        assert!(place(&mut ledger, &mut buffer, id(0, 1), &[]));
        // The second node's vertices are after the first's four: a direct
        // draw has no base vertex to add, so the indices carry it.
        assert_eq!(&buffer.0[..12], &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
        assert_eq!(ledger.drawn_indices(), 12);
        assert_eq!(buffer.triangles(&ledger), 4);
    }

    /// Issue #341, decision 3: what a freed allocation leaves in the range
    /// the frame still draws is triangles with no area.
    #[test]
    fn a_freed_allocation_is_zeros_in_the_range_still_drawn() {
        let mut ledger = Ledger::new(64, [96, 0]);
        let mut buffer = Buffer::new(96);
        for x in 0..3 {
            assert!(place(&mut ledger, &mut buffer, id(0, x), &[]));
        }
        remove(&mut ledger, &mut buffer, id(0, 1));
        // The middle node's range is inside what is drawn, and holds zeros.
        assert_eq!(ledger.drawn_indices(), 18);
        assert_eq!(&buffer.0[6..12], &[0; 6]);
        assert_eq!(buffer.triangles(&ledger), 4);
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        // The last one freed: the range drawn ends where the first ends.
        remove(&mut ledger, &mut buffer, id(0, 2));
        assert_eq!(ledger.drawn_indices(), 6);
        // And its room is taken again by the next to come.
        assert!(place(&mut ledger, &mut buffer, id(0, 7), &[]));
        assert_eq!(ledger.drawn_indices(), 12);
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
    }

    /// `docs/WATER_FLOW.md` T32: whichever order the nodes come in, water
    /// that stands is drawn first, then the tops of water that runs from the
    /// lowest up, then its sides: a fall is not under the sea it falls into,
    /// nor a river's lip under the pool and the river below it. The tops and
    /// the sides share their part of the buffer to its last index and never
    /// each other's room.
    #[test]
    fn water_that_runs_is_drawn_after_all_that_stands_and_its_sides_last() {
        let (sea, river, fall) = ([1, 0, 0], [1, 2, 0], [0, 2, 3]);
        for nodes in [
            [sea, river, fall],
            [fall, river, sea],
            [river, fall, river],
            [fall, sea, fall],
        ] {
            let quads: u32 = nodes.iter().flatten().sum();
            let stands = nodes.iter().map(|n| n[STANDS]).sum::<u32>();
            let mut ledger = Ledger::new(4 * quads + 4, [6 * stands, 6 * (quads - stands)]);
            let mut buffer = Buffer::new(6 * quads);
            // When the quad each vertex is the first of is drawn: its draw,
            // and for a top that runs how high it is.
            let mut when = BTreeMap::new();
            for ((x, y), quads) in [(0, 2), (1, 3), (2, 1)].into_iter().zip(nodes) {
                let id = NodeId {
                    level: 0,
                    pos: [x, y, 0],
                };
                assert!(put(&mut ledger, &mut buffer, id, quads, &[]));
                let mut vertex = ledger.slots[&id].base_vertex;
                for (draw, n) in quads.into_iter().enumerate() {
                    for _ in 0..n {
                        when.insert(vertex, (draw, if draw == TOPS { y } else { 0 }));
                        vertex += 4;
                    }
                }
            }
            assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
            let drawn = buffer.drawn(&ledger);
            assert_eq!(drawn.len() as u32, 2 * quads, "all of it is drawn");
            let order: Vec<_> = drawn.iter().map(|t| when[&(t[0] / 4 * 4)]).collect();
            assert!(order.is_sorted(), "{nodes:?} are drawn in turn {order:?}");
            // The buffer is full to its last index: no region grows into
            // another, though there are vertices left.
            for more in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
                assert!(!put(&mut ledger, &mut buffer, id(0, 9), more, &[]));
            }
            assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        }
    }

    /// A river made anew at another height is drawn once, and in its new turn.
    #[test]
    fn a_river_made_anew_is_drawn_once() {
        let mut ledger = Ledger::new(8, [0, 12]);
        for height in [40, 24, 32] {
            let draws = [vec![], QUAD.to_vec(), vec![]];
            let placed = ledger.place(id(0, 0), ([0; 3], height), 4, draws, Vec::new());
            assert!(placed.is_some());
            assert_eq!(ledger.drawn_indices(), 6, "at {height}");
        }
    }

    /// Water that stands is in the first draw whole, in the order its mesh
    /// has: that is the picture every sea and lake had with one draw. Of water
    /// that runs, whichever way, the tops are in the second and every other
    /// face in the third, a fall's body before the strands that hang before it
    /// and the mist before both. A mesh is split alike whether it was grouped
    /// or not.
    #[test]
    fn a_face_is_drawn_in_its_waters_turn() {
        let faces = [Face::NegX, Face::PosY, Face::NegY, Face::PosZ, Face::PosY];
        let water = |way| {
            let mut mesh = Mesh::default();
            for (q, face) in (0..).zip(faces) {
                let vertex = Vertex::new(0, 0, 0, 3, face, 0);
                mesh.vertices.extend([vertex.with_flow(way, 0); 4]);
                mesh.indices.extend(QUAD.map(|i| i + 4 * q));
            }
            mesh
        };
        let quads = |mesh: &Mesh| {
            by_draw(mesh).map(|draw| draw.chunks(6).map(|q| q[0] / 4).collect::<Vec<_>>())
        };
        let still = [vec![0u32, 1, 2, 3, 4], vec![], vec![]];
        assert_eq!(quads(&water(STILL)), still);
        for way in 1..=FALLING {
            let mut mesh = water(way);
            let runs = [vec![], vec![1u32, 4], vec![0u32, 2, 3]];
            assert_eq!(quads(&mesh), runs, "way {way}");
            mesh.group_by_face();
            let grouped = quads(&mesh).map(|quads| quads.len());
            assert_eq!(grouped, [0, 2, 3], "way {way}, grouped");
        }
        let mut fall = Mesh::default();
        let sheets = [
            Sheet::Mist,
            Sheet::Fall,
            Sheet::Strands,
            Sheet::Water,
            Sheet::Fall,
        ];
        for (q, sheet) in (0..).zip(sheets) {
            let vertex = Vertex::new(0, 0, 0, 3, Face::PosX, 0).with_sheet(sheet);
            fall.vertices.extend([vertex.with_flow(FALLING, 3); 4]);
            fall.indices.extend(QUAD.map(|i| i + 4 * q));
        }
        assert_eq!(quads(&fall), [vec![], vec![], vec![3, 1, 4, 2, 0]]);
        // Of one node's tops that run the lowest is first: a river and the
        // one it falls into can be in one node.
        let mut stairs = Mesh::default();
        for (q, (y, drop)) in (0..).zip([(9, 0), (2, 5), (5, 9), (5, 2), (2, 7)]) {
            let vertex = Vertex::new(0, y, 0, 3, Face::PosY, 0).with_drop(drop);
            stairs.vertices.extend([vertex.with_flow(1, 0); 4]);
            stairs.indices.extend(QUAD.map(|i| i + 4 * q));
        }
        assert_eq!(quads(&stairs), [vec![], vec![4, 1, 2, 3, 0], vec![]]);
        assert_eq!(highest(&stairs, &stairs.indices), 9 * 16);
        assert_eq!(highest(&stairs, &QUAD.map(|i| i + 4)), 2 * 16 - 5);
    }

    /// A coarse node held while its finer replacements arrive: the coarse
    /// water is the one drawn until it leaves, and then the finer is, all of
    /// it -- never both, never neither.
    #[test]
    fn finer_water_waits_for_the_coarser_node_over_it_to_leave() {
        let mut ledger = Ledger::new(64, [96, 0]);
        let mut buffer = Buffer::new(96);
        let parent = id(1, 0);
        assert!(place(&mut ledger, &mut buffer, parent, &[]));
        for x in 0..4 {
            assert!(place(&mut ledger, &mut buffer, id(0, x), &[parent]));
            assert_eq!(drawn(&ledger), vec![parent], "after child {x}");
            assert_eq!(buffer.triangles(&ledger), 2, "the sea is drawn once");
        }
        remove(&mut ledger, &mut buffer, parent);
        assert_eq!(drawn(&ledger), (0..4).map(|x| id(0, x)).collect::<Vec<_>>());
        assert_eq!(buffer.triangles(&ledger), 8);
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
    }

    /// The other way round: the coarse node's water shows the frame it
    /// arrives, and the finer nodes' is hidden from then on.
    #[test]
    fn coarser_water_hides_the_finer_under_it_when_it_arrives() {
        let mut ledger = Ledger::new(64, [96, 0]);
        let mut buffer = Buffer::new(96);
        let parent = id(1, 0);
        for x in 0..4 {
            assert!(place(&mut ledger, &mut buffer, id(0, x), &[parent]));
        }
        // A neighbour the parent is not over stays as it is.
        let beside = id(0, 9);
        assert!(place(&mut ledger, &mut buffer, beside, &[id(1, 1)]));
        assert_eq!(buffer.triangles(&ledger), 10);

        assert!(place(&mut ledger, &mut buffer, parent, &[]));
        assert_eq!(drawn(&ledger), vec![beside, parent]);
        assert_eq!(buffer.triangles(&ledger), 4);
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);

        // The finer nodes leave one by one: nothing changes on screen.
        for x in 0..4 {
            remove(&mut ledger, &mut buffer, id(0, x));
            assert_eq!(drawn(&ledger), vec![beside, parent]);
        }
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
    }

    /// Two levels up counts as much as one: a node is hidden while *any*
    /// coarser node over it is resident, and shown only when the last is
    /// gone.
    #[test]
    fn water_stays_hidden_until_every_coarser_node_over_it_has_left() {
        let mut ledger = Ledger::new(64, [96, 0]);
        let mut buffer = Buffer::new(96);
        let (fine, parent, grandparent) = (id(0, 0), id(1, 0), id(2, 0));
        assert!(place(
            &mut ledger,
            &mut buffer,
            fine,
            &[parent, grandparent]
        ));
        assert!(place(&mut ledger, &mut buffer, parent, &[grandparent]));
        assert!(place(&mut ledger, &mut buffer, grandparent, &[]));
        assert_eq!(drawn(&ledger), vec![grandparent]);
        remove(&mut ledger, &mut buffer, parent);
        assert_eq!(
            drawn(&ledger),
            vec![grandparent],
            "the grandparent still covers it"
        );
        remove(&mut ledger, &mut buffer, grandparent);
        assert_eq!(drawn(&ledger), vec![fine]);
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        // A coarser node that is named and not resident covers nothing; it
        // is remembered only for as long as a node that names it is here.
        assert!(ledger.cover.finer.contains_key(&parent));
        remove(&mut ledger, &mut buffer, fine);
        assert!(
            ledger.cover.finer.is_empty(),
            "nothing is remembered of a node that left"
        );
        assert!(ledger.cover.coarser.is_empty());
    }

    #[test]
    fn a_full_arena_refuses_and_keeps_what_it_has() {
        // Room for two quads' vertices and three quads' indices: the third
        // quad fails on the vertices, and its indices must come back.
        let mut ledger = Ledger::new(8, [18, 0]);
        let mut buffer = Buffer::new(18);
        assert!(place(&mut ledger, &mut buffer, id(0, 0), &[]));
        assert!(place(&mut ledger, &mut buffer, id(0, 1), &[]));
        assert!(!place(&mut ledger, &mut buffer, id(0, 2), &[]));
        assert_eq!(drawn(&ledger), vec![id(0, 0), id(0, 1)]);
        assert_eq!(
            ledger.drawn_indices(),
            12,
            "the refused node's indices were given back"
        );
        let slot = ledger.nodes.alloc();
        assert_eq!(slot, Some(2), "and its origin slot");
        ledger.nodes.free(2);
        assert!(!ledger.cover.coarser.contains_key(&id(0, 2)));
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        // With room again it is taken.
        remove(&mut ledger, &mut buffer, id(0, 0));
        assert!(place(&mut ledger, &mut buffer, id(0, 2), &[]));
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
    }

    /// `docs/WATER_FLOW.md` T45: a node re-meshed in a full arena keeps the
    /// water it had, drawn as it was and holding what it held. A sea must not
    /// go because a flood along its shore made its mesh too big.
    #[test]
    fn a_full_arena_keeps_the_water_it_had() {
        // Room for the vertices of sixteen quads and the indices of twelve,
        // four of them of water that stands. The sea is between two others,
        // so what is free and what it holds itself are not one stretch.
        let mut ledger = Ledger::new(64, [24, 48]);
        let mut buffer = Buffer::new(72);
        let (sea, finer) = (id(1, 1), id(0, 5));
        assert!(put(&mut ledger, &mut buffer, id(1, 0), [1, 1, 1], &[]));
        assert!(put(&mut ledger, &mut buffer, sea, [1, 1, 1], &[]));
        assert!(put(&mut ledger, &mut buffer, id(1, 2), [1, 1, 1], &[]));
        assert!(put(&mut ledger, &mut buffer, finer, [1, 1, 0], &[sea]));
        let before = buffer.0.clone();
        let held = |l: &Ledger| (l.vertices.used_end(), l.indices.used());
        let used = held(&ledger);

        // Too much that stands, too many tops, too many sides; room for the
        // tops and not for the sides after them; and too many vertices.
        for flooded in [[3, 0, 0], [0, 4, 0], [0, 0, 4], [1, 1, 2], [1, 2, 9]] {
            assert!(!put(&mut ledger, &mut buffer, sea, flooded, &[]));
            assert_eq!(drawn(&ledger), vec![id(1, 0), sea, id(1, 2)], "{flooded:?}");
            assert_eq!(buffer.0, before, "{flooded:?}: the buffer changed");
            assert_eq!(held(&ledger), used, "{flooded:?}: room was lost");
            assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        }
        // One that had no water is refused without a trace too: there is
        // room for its top, and none for the side after it.
        assert!(!put(&mut ledger, &mut buffer, id(1, 9), [0, 1, 1], &[]));
        assert_eq!(held(&ledger), used, "room was lost");
        // Behind the veil it is held as it was too, not shown by the refusal.
        ledger.veiled.insert(sea);
        buffer.apply(&ledger.show(sea));
        assert!(!put(&mut ledger, &mut buffer, sea, [9, 9, 9], &[]));
        assert_eq!(drawn(&ledger), vec![id(1, 0), id(1, 2)]);
        ledger.veiled.remove(&sea);
        buffer.apply(&ledger.show(sea));
        assert_eq!(buffer.0, before);

        // With the buffer full, one that fits only where its own water was is
        // taken, and the finer water under it stays hidden through it.
        assert!(put(&mut ledger, &mut buffer, id(1, 3), [0, 0, 1], &[]));
        assert_eq!(ledger.indices.used(), [0..24, 24..48, 48..72]);
        assert!(put(&mut ledger, &mut buffer, sea, [1, 1, 1], &[]));
        assert_eq!(
            drawn(&ledger),
            vec![id(1, 0), sea, id(1, 2), id(1, 3)],
            "its replacement is drawn once, over the finer water"
        );
        assert_buffer_is_the_drawn_nodes(&ledger, &buffer);
        assert_eq!(ledger.nodes.used(), 5, "a slot for an origin was lost");
        // And everything is given back in the end.
        for node in [id(1, 0), sea, id(1, 2), id(1, 3), finer] {
            remove(&mut ledger, &mut buffer, node);
        }
        assert_eq!((ledger.vertices.used_end(), ledger.drawn_indices()), (0, 0));
        assert!(buffer.0.iter().all(|i| *i == 0));
    }

    #[test]
    fn the_water_is_opaque_by_the_join_and_translucent_up_to_half_of_it() {
        let join = Some(1024.0);
        assert_eq!(join_uniform(join), [512.0, 1024.0, 0.0, 0.0]);
        assert_eq!(alpha_at(0.0, join), WATER_ALPHA);
        assert_eq!(alpha_at(512.0, join), WATER_ALPHA);
        assert!((alpha_at(768.0, join) - (WATER_ALPHA + 1.0) / 2.0).abs() < 1e-6);
        assert_eq!(alpha_at(1024.0, join), 1.0);
        assert_eq!(alpha_at(4000.0, join), 1.0);
        // No far terrain to meet: the same water at any distance.
        assert_eq!(join_uniform(None), [0.0; 4]);
        assert_eq!(alpha_at(4000.0, None), WATER_ALPHA);
    }

    #[test]
    fn the_opacity_grows_with_the_way_through_the_water_and_is_whole_at_the_sight() {
        // Today's look at no way through; whole from the sight on.
        assert_eq!(path_alpha(0.0), WATER_ALPHA);
        assert_eq!(path_alpha(UNDER_WATER_SIGHT), 1.0);
        assert_eq!(path_alpha(200.0), 1.0);
        assert_eq!(path_alpha(5000.0), 1.0);
        // Linear in between, and never falling.
        assert!((path_alpha(24.0) - (WATER_ALPHA + 1.0) / 2.0).abs() < 1e-6);
        let mut last = 0.0;
        for p in 0..=60 {
            let a = path_alpha(p as f32);
            assert!(a >= last);
            last = a;
        }
        // A negative path (a depth that is not behind) is no path.
        assert_eq!(path_alpha(-3.0), WATER_ALPHA);
    }

    #[test]
    fn the_way_through_is_the_depth_behind_the_surface_along_the_ray() {
        assert_eq!(view_path(30.0, 10.0, 1.0), 20.0);
        assert!((view_path(30.0, 10.0, 1.25) - 25.0).abs() < 1e-6);
        // Nothing behind (the scene is nearer): no way through.
        assert_eq!(view_path(5.0, 10.0, 1.0), 0.0);
    }

    #[test]
    fn the_surface_takes_the_larger_of_the_joins_opacity_and_the_paths() {
        let join = Some(1024.0);
        // Near, shallow: today's.
        assert_eq!(alpha_through(10.0, join, Some(0.0)), WATER_ALPHA);
        // Near, deep: the path's.
        assert_eq!(alpha_through(10.0, join, Some(60.0)), 1.0);
        // Far over a shallow bed: the join's, not lowered by the path.
        assert_eq!(alpha_through(1024.0, join, Some(1.0)), 1.0);
        // The eye in water: the way behind says nothing, the surface keeps
        // today's alone.
        assert_eq!(alpha_through(10.0, join, None), WATER_ALPHA);
        assert_eq!(alpha_through(10.0, None, None), WATER_ALPHA);
    }

    #[test]
    fn under_water_a_thing_is_gone_at_the_sight_distance() {
        let haze = under_water_haze();
        let eye = glam::vec3(8.0, 12.0, 8.0);
        let at = |d: f32, up: f32| haze.amount(eye, eye + glam::vec3(d, up, 0.0).normalize() * d);
        // One 8-bit step is left at the sight distance, in every direction
        // and at any depth: the haze does not thin with height.
        for up in [-1.0, 0.0, 0.5, 3.0] {
            let left = 1.0 - at(UNDER_WATER_SIGHT, up);
            assert!(
                (left - UNDER_WATER_REMAINDER).abs() < 1e-5,
                "{left} looking {up}"
            );
        }
        assert!(at(2.0, 0.0) < 0.4, "what is at arm's length is still seen");
        assert_eq!(
            haze.uniform()[1],
            0.0,
            "no scale height: as thick at any depth"
        );
    }

    /// `water.wgsl` declares exactly the constants its pipeline is given: a
    /// constant the shader does not declare fails the pipeline's creation,
    /// which only a machine with a GPU would find.
    #[test]
    fn the_water_shader_declares_the_constants_its_pipeline_is_given() {
        let lighting = crate::render::Lighting::default();
        let mesh = crate::render::mesh_pipeline_constants(&lighting, 1280, 720);
        let constants = pipeline_constants(&mesh, PAINT);
        let given: BTreeSet<&str> = constants.iter().map(|c| c.0).collect();
        let declared: BTreeSet<&str> = crate::haze::WATER_WGSL
            .lines()
            .filter_map(|line| line.strip_prefix("override "))
            .filter_map(|rest| rest.split(':').next())
            .collect();
        assert_eq!(given, declared);
        assert!(!given.contains("ao_floor"));
    }

    const PAINT: WaterPaint = WaterPaint {
        layer: 3,
        mean: [0.125, 0.25, 0.5],
        look: WaterLook::GAME,
    };

    /// Each field of the look reaches the constant the shader reads it from,
    /// and the shader's own defaults are the game's look.
    #[test]
    fn a_waters_look_reaches_its_pipeline() {
        let constant = |look: WaterLook, name: &str| {
            let constants = pipeline_constants(&[], WaterPaint { look, ..PAINT });
            let found: Vec<f64> = constants
                .iter()
                .filter(|c| c.0 == name)
                .map(|c| c.1)
                .collect();
            assert_eq!(found.len(), 1, "{name}");
            found[0]
        };
        let game = WaterLook::GAME;
        for (name, value) in [
            ("water_layer", 3.0),
            ("water_r", 0.125),
            ("water_g", 0.25),
            ("water_b", 0.5),
            ("tile_blocks", 8.0),
        ] {
            assert_eq!(constant(game, name), value, "{name}");
        }
        let fields = [
            ("foam", "foam_mix"),
            ("foam_alpha", "foam_alpha"),
            ("white", "white_from"),
            ("edge", "edge_foam"),
            ("edge_wide", "edge_wide"),
            ("streaks", "streaks"),
            ("fall", "fall_shade"),
            ("fall_alpha", "fall_alpha"),
            ("run_alpha", "run_alpha"),
            ("strands", "strands_alpha"),
            ("mist", "mist_alpha"),
        ];
        let look = WaterLook::parse("speeds=1/2/3/15").unwrap();
        assert_eq!(constant(look, "flow_speeds"), f64::from(0xF321));
        for (field, name) in fields {
            let look = WaterLook::parse(&format!("{field}=0.375")).unwrap();
            assert_eq!(constant(look, name), 0.375, "{field}");
        }

        let source = include_str!("shaders/water.wgsl");
        let written = |name: &str| {
            let line = source
                .lines()
                .find(|l| l.starts_with(&format!("override {name}:")));
            let line = line.unwrap_or_else(|| panic!("{name} is declared"));
            line.rsplit("= ").next().unwrap().trim_end_matches(';')
        };
        assert_eq!(written("flow_speeds"), "0x4321u");
        assert_eq!(constant(game, "flow_speeds"), f64::from(0x4321));
        for name in fields.iter().map(|f| f.1).chain(["tile_blocks"]) {
            let value: f32 = written(name).parse().unwrap();
            assert_eq!(constant(game, name), f64::from(value), "{name}");
        }
    }

    /// The shader's table of the ways water runs is the one the mesher picks
    /// from, number for number.
    #[test]
    fn the_shader_runs_the_ways_the_mesher_names() {
        let source = include_str!("shaders/water.wgsl");
        let table = source.split("const FLOW = ").nth(1).expect("the table");
        // A checkout on Windows ends its lines with \\r\\n.
        let table = table.split(");").next().expect("its end");
        let numbers: Vec<f32> = table
            .split(['(', ')', ',', '<', '>', ' ', '\r', '\n'])
            .filter_map(|word| word.parse().ok())
            .collect();
        // The first number is the array's length.
        assert_eq!(numbers[0], 14.0);
        let ways = numbers[1..].as_chunks::<2>().0;
        assert_eq!(ways, cubara_voxel::water::FLOW);
        assert!(source.contains(&format!("const FALLING: u32 = {FALLING}u;")));
        assert_eq!(cubara_voxel::water::SPREADING, FALLING + 1);
    }

    /// `docs/WATER_FLOW.md` T33, the renderer's half: the clock a frame is
    /// given is the caller's, started again where no tile is halfway, and it
    /// goes beside the join without moving it.
    #[test]
    fn the_clock_starts_again_where_no_tile_is_halfway() {
        let view = |clock| WaterView {
            join: Some(1024.0),
            clock,
            ..WaterView::default()
        };
        assert_eq!(frame_uniform(&view(0.0)), join_uniform(Some(1024.0)));
        assert_eq!(frame_uniform(&WaterView::default()), [0.0; 4]);
        // A day in, the water is where it is in the first minutes.
        let day = 24.0 * 3600.0;
        for seconds in [0.25, 3.5, 255.75] {
            let first = frame_uniform(&view(seconds));
            assert_eq!(first, [512.0, 1024.0, seconds as f32, 0.0]);
            let wraps = (day / CLOCK_SECONDS).ceil() * CLOCK_SECONDS;
            assert_eq!(frame_uniform(&view(wraps + seconds)), first);
        }
        // The frames on either side of the start again: at every speed the
        // tile is as far on as the time between them says, whole tiles left
        // out.
        let frame = 1.0 / 128.0;
        let [before, after] =
            [0.0, frame].map(|t| frame_uniform(&view(CLOCK_SECONDS - frame / 2.0 + t))[2]);
        assert!(after < before, "it started again between the two");
        for speed in 1..16 {
            let ran = f64::from(after - before) * f64::from(speed);
            let step = f64::from(speed) * frame;
            assert!(
                (ran - step).rem_euclid(1.0).abs() < 1.0e-6,
                "{speed}: {ran}"
            );
        }
    }

    /// The water's haze goes from the surface's colour to the deep one, as
    /// thick for every pipeline.
    #[test]
    fn the_water_haze_goes_from_the_surfaces_colour_to_the_deep_one() {
        // The colour starts at the surface's, ends at the deep one, and goes
        // monotonically between.
        assert_eq!(haze_colour(0.0).to_array(), UNDER_WATER_SURFACE_COLOUR);
        let deep = haze_colour(1.0e4);
        for c in 0..3 {
            assert!((deep[c] - UNDER_WATER_DEEP_COLOUR[c]).abs() < 1e-4);
        }
        assert!(
            haze_colour(3.0).z < haze_colour(1.0).z
                || UNDER_WATER_DEEP_COLOUR[2] > UNDER_WATER_SURFACE_COLOUR[2]
        );
        // The per-fragment pipelines are given the density the uniform's
        // passes use, and the frame's own haze is as thick at any height.
        let density = under_water_haze().density as f64;
        assert!(with_haze(&[("a", 1.0)]).contains(&("uw_haze", density)));
        assert_eq!(
            under_water_uniform(),
            [under_water_haze().density, 0.0, 0.0, 0.0]
        );
    }

    /// The packed vertex is decoded by one text, in both shaders that draw
    /// one (issue #341, decision 4).
    #[test]
    fn the_packed_vertex_is_decoded_once_for_both_shaders() {
        let decode = include_str!("shaders/vertex_decode.wgsl");
        for (name, source) in [
            ("mesh.wgsl", crate::haze::MESH_WGSL),
            ("water.wgsl", crate::haze::WATER_WGSL),
        ] {
            assert_eq!(source.matches(decode).count(), 1, "{name}");
            assert_eq!(source.matches("struct VsIn").count(), 1, "{name}");
            assert_eq!(source.matches("fn vertex_local_pos(").count(), 1, "{name}");
        }
        // And what only a water vertex carries is read where `Vertex` packs
        // it.
        let source = include_str!("shaders/water.wgsl");
        let still = Vertex::new(1, 2, 3, 3, Face::PosY, 0);
        for (read, v, value) in [
            (
                "let drop = f32((in.packed2 >> 20u) & 0xFu) / 16.0;",
                still.with_drop(5),
                5,
            ),
            (
                "let flow_dir = (in.packed2 >> 24u) & 0xFu;",
                still.with_flow(9, 0),
                9,
            ),
            (
                "let speed = (in.packed2 >> 18u) & 0x3u;",
                still.with_flow(0, 2),
                2,
            ),
            (
                "let foam = f32((in.packed3 >> 0u) & 0xFu) / 15.0;",
                still.with_foam(11),
                11,
            ),
            (
                "let sheet = (in.packed3 >> 14u) & 0x3u;",
                still.with_sheet(Sheet::Strands),
                2,
            ),
            (
                "let lane = (in.packed3 >> 16u) & 0xFu;",
                still.with_lane(13),
                13,
            ),
            (
                "let beside = (in.packed3 >> 20u) & 0xFFu;",
                still.with_beside(0xA5),
                0xA5,
            ),
            (
                "let thin = f32((in.packed3 >> 28u) & 0xFu) / 15.0;",
                still.with_thin(9),
                9,
            ),
            (
                "let own_sky = sky_curve(f32((in.packed0 >> 24u) & 0xFu));",
                still.with_sky(6, 0),
                6,
            ),
            (
                "let parent_sky = sky_curve(f32(in.packed0 >> 28u));",
                still.with_sky(0, 9),
                9,
            ),
        ] {
            assert_eq!(source.matches(read).count(), 1, "{read}");
            let number = |after: &str| {
                let text = read.split(after).nth(1).expect("written as the others");
                let text = text.trim_start_matches("0x");
                let end = text.find('u').expect("a u32");
                u32::from_str_radix(&text[..end], if after == ">> " { 10 } else { 16 }).unwrap()
            };
            let words: [u32; 4] = bytemuck::cast(v);
            let word = (0..4).find(|w| read.contains(&format!("in.packed{w} ")));
            let word = words[word.expect("it reads one word")];
            // The last field of a word has nothing over it to mask off.
            let mask = if read.contains("& ") {
                number("& ")
            } else {
                u32::MAX
            };
            assert_eq!((word >> number(">> ")) & mask, value, "{read}");
        }
        // The shift has a sign: its bits go to the top of an i32 and back.
        let read = "vec2<i32>(vec2<u32>(in.packed3 << 23u, in.packed3 << 18u)) >> vec2<u32>(27u)";
        assert_eq!(source.matches(read).count(), 1);
        for shift in [[-15, 7], [3, -1], [15, 15], [0, -15]] {
            let words: [u32; 4] = bytemuck::cast(still.with_shift(shift));
            let read = [23, 18].map(|up| ((words[3] << up) as i32) >> 27);
            assert_eq!(read, shift);
        }
        // And the sheets are the numbers the shader tells them apart by.
        for (sheet, name) in Sheet::ALL.iter().zip(["WATER", "FALL", "STRANDS", "MIST"]) {
            let named = format!("const {name}: u32 = {}u;", *sheet as u32);
            assert_eq!(source.matches(&named).count(), 1, "{named}");
        }
    }

    /// Issue #465 (the merge with the veil): a veiled node's water is
    /// uploaded and not drawn, and drawn again the frame the veil lifts.
    #[test]
    fn a_veiled_nodes_water_is_held_and_not_drawn_until_the_veil_lifts() {
        let mut ledger = Ledger::new(64, [64, 0]);
        let mut buffer = Buffer::new(64);
        assert!(place(&mut ledger, &mut buffer, id(0, 0), &[]));
        assert_eq!(buffer.triangles(&ledger), 2);

        ledger.veiled.insert(id(0, 0));
        buffer.apply(&ledger.show(id(0, 0)));
        assert_eq!(buffer.triangles(&ledger), 0, "veiled water is drawn");
        assert_eq!(ledger.slots.len(), 1, "veiled water is not held");

        ledger.veiled.remove(&id(0, 0));
        buffer.apply(&ledger.show(id(0, 0)));
        assert_eq!(buffer.triangles(&ledger), 2, "unveiled water is not drawn");
    }
}
