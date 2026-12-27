//! Rendering a frame with no window, to pixels in memory.
//!
//! Used by `--screenshot` and by the golden-image tests. It goes through the same
//! [`SceneRenderer::encode_scene`] the window does (`ARCHITECTURE.md` Rule 5), which
//! is what makes a committed reference image *evidence*: if this rendered anything
//! other than what the game renders, a passing golden test would prove nothing.

use cubara_voxel::{Chunk, ChunkCoord, MeshContext, WaterLook};

use crate::anchor::{self, Anchor};
use crate::arena::{ChunkArena, MeshedNode, NodeId};
use crate::culling::Frustum;
use crate::render::{gpu_driven_features, load_mesh_assets_in, load_tree_models, CameraUniform};
use crate::scene::{SceneFrame, SceneRenderer, TreeDraw};
use crate::trees::TreeArena;
use crate::water::{WaterArena, WaterMesh};

/// A rendered frame: tightly-packed RGBA8, `width * height * 4` bytes.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// What to render. Deliberately small and explicit: a golden test's scene must be
/// reproducible from these numbers alone.
/// Which screen a [`Shot`] has open.
///
/// An enum rather than a bare width because the furnace screen (block 2.4c) is
/// not a grid of any width -- it is input, fuel and output. Encoding it as a
/// magic width would make `Shot` unreadable at the call site, and `Shot`'s whole
/// contract is that a golden's scene is reproducible from these values alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelLayout {
    /// The inventory or a bench: a grid this many cells on a side.
    Grid(usize),
    /// A furnace: input, fuel, output.
    Furnace,
    /// A chest: 27 places in three rows of nine.
    Chest,
}

impl PanelLayout {
    pub(crate) fn build(self, width: u32, height: u32) -> crate::panel::InventoryPanel {
        match self {
            PanelLayout::Grid(w) => crate::panel::InventoryPanel::layout(width, height, w),
            PanelLayout::Furnace => crate::panel::InventoryPanel::layout_furnace(width, height),
            PanelLayout::Chest => crate::panel::InventoryPanel::layout_chest(width, height),
        }
    }
}

/// An open inventory screen in a [`Shot`]: which screen, one entry per slot in
/// its layout's `slots()` order, what the cursor holds, and where the cursor is
/// in pixels.
pub type PanelShot = (
    PanelLayout,
    Vec<Option<crate::scene::HotbarSlot>>,
    Option<crate::scene::HotbarSlot>,
    (f32, f32),
);

/// What lies on the floor in a headless frame, and what is in the hand. The
/// torches that stand in its land are drawn by these looks too: none without.
#[derive(Clone, Debug, Default)]
pub struct Floor {
    pub looks: crate::floor::FloorLooks,
    pub items: Vec<crate::floor::FloorItem>,
    /// The kind of item in the hand.
    pub held: Option<u16>,
    /// Seconds, for how far round and how high each thing is.
    pub time: f64,
}

/// Not `Copy`: `panel` holds the screen's slot contents, whose length depends
/// on the grid width. `Clone` is enough -- a `Shot` is built once per test.
#[derive(Clone, Debug)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// Square chunk radius of the region to build.
    pub region_radius: i32,
    /// Virtual time for the orbit camera — fixes the viewpoint deterministically.
    /// Ignored when `camera` overrides the viewpoint.
    pub orbit_t: f32,
    /// An explicit `(eye, look_dir)` camera, overriding the default auto-framed
    /// orbit. `None` (the default) keeps the orbit: frame the whole scene's AABB
    /// and view it from `orbit_t`'s angle, always somewhat above it (`eye.y =
    /// center.y + radius * 0.45` — see `CameraUniform::view_proj_matrix`). That
    /// fixed elevation can't produce a grazing, near-ground viewpoint at any
    /// scale (shrinking the region shrinks the eye's height by the same factor
    /// as its distance, so the angle never changes) — which a shot that needs to
    /// look *into* something at ground level, like a cave mouth, needs. The
    /// eye is `f64`, as [`crate::CameraPose`]'s is (issue #379).
    pub camera: Option<(glam::DVec3, glam::Vec3)>,
    /// The render anchor to draw against (issue #379), or `None` for the
    /// one the renderer itself would pick for this eye
    /// ([`crate::anchor::anchor_for`]) -- which is every real shot.
    /// **Tests only:** `Some` exists so a test can pin the anchor, and its
    /// one use is to make the renderer wrong on purpose -- forcing the
    /// origin for a scene a million blocks away is how `golden.rs` shows
    /// the frame falling apart *without* the anchor, which is what proves
    /// the byte-identical test can fail. No measurement or screenshot sets
    /// it.
    pub anchor: Option<Anchor>,
    /// Other players to draw as figures, or empty for none (block 2.12b).
    ///
    /// Explicit rather than derived: a headless shot has no simulation to ask,
    /// and a golden image of a figure has to put it somewhere the camera is
    /// known to be looking.
    pub players: Vec<crate::figure::PlayerView>,
    /// A block to draw the selected-block outline around (issue #52), or
    /// `None` for no outline. In the real game this is `cubara_sim::Sim::target`
    /// (the sim's own raycast); a golden test sets it explicitly to whatever
    /// block its `camera` is known to be looking at.
    pub highlighted_block: Option<[i32; 3]>,
    /// A block to draw cracks on, and how far the dig has got. `None` for none.
    pub cracking: Option<([i32; 3], f32)>,
    /// Saplings to draw, by block (`SEASONS.md` §8.2).
    pub props: Vec<([i32; 3], &'static str)>,
    /// What lies on the floor, or nothing.
    pub floor: Floor,
    /// Hotbar slots to draw along the bottom, or `None` for no HUD. Plain data
    /// -- a golden test builds it directly, with no sim and no inventory,
    /// which is the point of `HotbarView` carrying colours and counts rather
    /// than items.
    ///
    /// A fixed nine so `Shot` stays `Copy`. Nine is this struct's choice, not a
    /// contract: [`crate::scene::HotbarView`] takes a slice and draws whatever
    /// length it is given, which is what lets the renderer stay ignorant of
    /// `cubara_sim::HOTBAR_WIDTH` (it cannot depend on that crate anyway --
    /// dependencies point one way, Rule 3).
    pub hotbar: Option<[Option<crate::scene::HotbarSlot>; 9]>,
    /// An open inventory screen: `(grid_width, slot contents, held, cursor)`.
    ///
    /// `contents` is parallel to `InventoryPanel::layout(..).slots()`, which a
    /// golden test builds directly -- no sim, no inventory, which is the point
    /// of the view being colours and counts.
    pub panel: Option<PanelShot>,
    /// Hearts to draw, as `(points, max_points)`. `None` draws none.
    pub health: Option<(u8, u8)>,
    /// The breath's bubbles to draw, as `(left, full)` (issue #343). `None`
    /// draws none: a breath that is full is not on screen.
    pub breath: Option<(u16, u16)>,
    /// Draw the centre crosshair.
    pub crosshair: bool,
    /// A tooltip beside the panel's cursor. Ignored without a `panel`.
    pub tooltip: Option<String>,
    /// Furnace meters as `(burn, progress)`. Ignored without a `panel`.
    pub gauges: Option<(f32, f32)>,
    /// Item icons that [`crate::HotbarSlot::icon`] indexes into.
    pub icons: Vec<Option<Vec<u8>>>,
    /// Static overlay text -- the pause menu or command console
    /// (`crate::scene::Hud::menu`'s headless counterpart), not the live F3
    /// debug text: that one is excluded on purpose (see this struct's
    /// `overlay` handling in `render_arena`) because it shows real FPS,
    /// which would make every golden non-deterministic. `menu` text is
    /// static, so it carries no such risk.
    pub menu: Option<String>,
    /// Sun, ambient and fog for this shot. `Lighting::default()` (fog off)
    /// keeps every existing golden byte-identical; a shot that wants to show
    /// fog (there is exactly one, for the fog feature itself) sets it
    /// explicitly rather than this crate guessing a render radius from
    /// `region_radius` -- a golden's whole point is a fixed, chosen scene.
    pub lighting: crate::render::Lighting,
    /// The distance morph's bands (issue #380), or `None` for none: every
    /// vertex is then drawn where it was meshed, as before the morph. `Some`
    /// measures each level's metric from the shot's own eye.
    ///
    /// What is drawn morphed, and the rings' own bands, over which the
    /// finest level's shade goes also where nothing is
    /// ([`LateBands::light`](crate::late::LateBands::light)): the game's
    /// picture, whose swaps dissolve, is the second without the first.
    pub morph: Option<crate::late::LateBands>,
    /// The shot's view of the water (issue #341): whether its eye is in
    /// water, and where the far terrain joins. Explicit, like everything
    /// else a shot shows: a headless shot has no world to ask whether its
    /// eye's cell is water. The default is an eye in the air and no join.
    pub water: crate::water::WaterView,
}

impl Default for Shot {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            region_radius: 6,
            orbit_t: 6.0,
            camera: None,
            anchor: None,
            players: Vec::new(),
            highlighted_block: None,
            cracking: None,
            props: Vec::new(),
            floor: Floor::default(),
            hotbar: None,
            panel: None,
            health: None,
            breath: None,
            crosshair: false,
            tooltip: None,
            gauges: None,
            icons: Vec::new(),
            menu: None,
            lighting: crate::render::Lighting::default(),
            morph: None,
            water: crate::water::WaterView::default(),
        }
    }
}

pub(crate) const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Is `CUBARA_REQUIRE_GPU` set (to anything but empty or `0`)?
///
/// Test-quality audit #4 (2026-11-09, `handover/2026-11-09-windows`): every
/// GPU/golden test `eprintln!("SKIP...")`s and returns `Ok` when no adapter is
/// available, so a CI runner that silently lost its adapter -- or never had
/// one -- goes green having rendered nothing, and nothing makes that loud. A
/// runner known to have a real adapter sets this (wired into
/// `.github/workflows/ci.yml` only for the runners confirmed to actually run
/// the goldens; see the PR), and [`skip_or_require_gpu`] turns every one of
/// those skip points into a hard failure instead.
pub fn gpu_is_required() -> bool {
    env_requires_gpu(std::env::var("CUBARA_REQUIRE_GPU").ok())
}

/// [`gpu_is_required`]'s parsing rule, on an already-read value -- split out
/// so it is a pure function a unit test can drive directly, rather than one
/// that has to mutate the real process environment (racy: other tests in
/// this process read it too, and `cargo test` runs them concurrently).
fn env_requires_gpu(v: Option<String>) -> bool {
    match v {
        Some(v) => !v.is_empty() && v != "0",
        None => false,
    }
}

/// Call this at every "no GPU adapter, so skip" point instead of a bare
/// `eprintln!` -- one implementation of the decision (`ARCHITECTURE.md` Rule
/// 5: two pieces of code answering the same question is a bug), so wiring
/// [`gpu_is_required`] into CI covers every GPU/golden test at once rather
/// than needing each one updated separately, and a future test that skips on
/// no adapter gets the hard-failure behaviour for free instead of a copy of
/// this `if`.
///
/// Behaves exactly as the old bare `eprintln!` did when GPU is not required
/// (quiet skip, loudly logged); panics instead when it is, so a runner that
/// has lost its adapter -- or a config mistake that points CI at one with no
/// adapter at all -- turns the build red instead of silently testing zero
/// frames.
pub fn skip_or_require_gpu(test_name: &str) {
    skip_or_require_gpu_decided(test_name, gpu_is_required());
}

/// [`skip_or_require_gpu`]'s decision, taking the already-resolved flag
/// instead of reading the real environment -- a unit test can drive both
/// branches directly this way (see [`env_requires_gpu`]'s doc comment for
/// why the real env is off limits to a test).
fn skip_or_require_gpu_decided(test_name: &str, required: bool) {
    if required {
        panic!(
            "{test_name}: no GPU adapter available, and CUBARA_REQUIRE_GPU is set -- \
             this runner is expected to have one"
        );
    }
    eprintln!("SKIPPED {test_name}: no GPU adapter available on this machine");
}

/// Call this at every "adapter exists, but lacks a feature this test needs"
/// skip point -- distinct from [`skip_or_require_gpu`]'s "no adapter at
/// all".
///
/// Test-quality audit #5 (2026-11-10, PR #376): `bench.rs`'s
/// `test_gpu_timer_device` and `gpu_timestamps.rs`'s `test_device` used to
/// return `None` for *either* "no adapter" *or* "adapter has no
/// `TIMESTAMP_QUERY`" and route both through [`skip_or_require_gpu`]. That
/// made `CUBARA_REQUIRE_GPU=1` panic on the macOS runner, which has a real
/// Metal adapter but whose driver does not report `TIMESTAMP_QUERY` --
/// `CUBARA_REQUIRE_GPU` only promises a runner *has an adapter*; it says
/// nothing about which optional features that adapter's driver implements.
/// So this one, unlike [`skip_or_require_gpu`], never panics: a missing
/// optional feature is a legitimate skip on any runner, required-GPU or not.
///
/// One implementation (`ARCHITECTURE.md` Rule 5) so every test with this
/// "adapter present, feature missing" shape gets the same loud, named
/// `SKIPPED` line instead of a hand-rolled `eprintln!`.
pub fn skip_missing_feature(test_name: &str, feature: &str) {
    eprintln!("SKIPPED {test_name}: adapter has no {feature} feature on this machine");
}

/// Render an already-meshed scene offscreen and read the pixels back.
///
/// This crate never touches a `World` (`ARCHITECTURE.md` §1): a caller that
/// wants to render a real world region meshes it first --
/// `cubara_world::mesh::mesh_region` for a whole region synchronously (what
/// `--screenshot` and the golden-image tests do), or the live renderer's own
/// `cubara_world::mesh::MeshPool` for the incremental case -- and hands the
/// result here. Returns `None` if no GPU adapter is available, so callers can
/// decide whether that is a skip or a failure.
pub fn render(meshed: impl IntoIterator<Item = MeshedNode>, shot: Shot) -> Option<Frame> {
    render_with_far(meshed, &[], None, shot)
}

/// [`render`], with the far terrain beyond the voxels
/// (`docs/PROPOSAL_FAR_VIEW.md`): `far` are its patches and `far_params` its
/// hole and colour. A separate function rather than [`Shot`] fields because
/// `Shot` is `Copy` and a far terrain is a few hundred patches of heights.
pub fn render_with_far(
    meshed: impl IntoIterator<Item = MeshedNode>,
    far: &[crate::far::FarPatch<'_>],
    far_params: Option<crate::far::FarParams>,
    shot: Shot,
) -> Option<Frame> {
    render_with_far_culled(
        meshed,
        far,
        far_params,
        crate::far::FarCulling::default(),
        shot,
    )
}

/// The trees on the far terrain of a one-shot render (issue #433 item 1).
#[derive(Clone, Copy, Debug)]
pub struct FarTreesShot<'a> {
    /// The trees the far patches carry.
    pub trees: &'a [crate::far_trees::FarTreePlacement],
    /// How densely trees stand per trunk height where every column may grow
    /// one (`cubara_world::far_trees::density`): what the tops' tint shows
    /// of the trees no longer drawn one by one. Empty: no tint.
    pub density: &'a [f32],
    /// The game's ([`crate::far_trees::Fade::GAME`]), or a measurement's.
    pub fade: crate::far_trees::Fade,
    /// The game's ([`crate::far_trees::TintView::LineOfSight`]), or a
    /// measurement's.
    pub view: crate::far_trees::TintView,
    /// The game's ([`crate::far_trees::TintArea::default`]), or a
    /// measurement's.
    pub area: crate::far_trees::TintArea,
}

impl<'a> FarTreesShot<'a> {
    /// `trees` and `density`, drawn as the game draws them.
    pub fn game(trees: &'a [crate::far_trees::FarTreePlacement], density: &'a [f32]) -> Self {
        Self {
            trees,
            density,
            fade: crate::far_trees::Fade::GAME,
            view: crate::far_trees::TintView::LineOfSight,
            area: crate::far_trees::TintArea::FacesSummed,
        }
    }

    /// No trees and no tint: bare far ground.
    pub const NONE: FarTreesShot<'static> = FarTreesShot {
        trees: &[],
        density: &[],
        fade: crate::far_trees::Fade::GAME,
        view: crate::far_trees::TintView::LineOfSight,
        area: crate::far_trees::TintArea::FacesSummed,
    };
}

/// [`render_with_far`] with the trees on the far terrain (issue #433 item
/// 1, [`FarTreesShot`]). [`FarTreesShot::NONE`] is [`render_with_far`].
pub fn render_with_far_trees(
    meshed: impl IntoIterator<Item = MeshedNode>,
    far: &[crate::far::FarPatch<'_>],
    far_params: Option<crate::far::FarParams>,
    far_trees: FarTreesShot<'_>,
    shot: Shot,
) -> Option<Frame> {
    render_with_far_trees_in(
        meshed,
        far,
        far_params,
        far_trees,
        shot,
        &crate::materials::Palette::default(),
        WaterLook::GAME,
    )
}

/// [`render_with_far_trees`] with the ground recoloured by `palette`: the
/// diagnostic `--dirt-color` of issue #493, for the owner to choose a soil
/// colour from candidates. The default palette is the game.
///
/// **`palette` alone decides the ground's colours here.** The voxels'
/// textures are loaded under it, at every level of detail, and the far
/// ground's colours are those textures' means under it
/// ([`crate::far::ground_materials_in`]) -- taken from the palette and not
/// from `far_params.materials`, of which only the soil's depth is read and the
/// grounds of the world's biomes, which only that world can name -- so
/// a caller cannot recolour the one and forget the other (#423).
///
/// And with the water that runs drawn as `water_look` says: `--water-look`,
/// for the same kind of choice ([`WaterLook::GAME`] is the game's).
pub fn render_with_far_trees_in(
    meshed: impl IntoIterator<Item = MeshedNode>,
    far: &[crate::far::FarPatch<'_>],
    far_params: Option<crate::far::FarParams>,
    far_trees: FarTreesShot<'_>,
    shot: Shot,
    palette: &crate::materials::Palette,
    water_look: WaterLook,
) -> Option<Frame> {
    let mut frame = None;
    let hours = [shot.lighting];
    let mut keep = |f| frame = Some(f);
    render_hours(
        meshed, far, far_params, far_trees, shot, palette, water_look, &hours, &mut keep,
    )?;
    frame
}

/// [`render_with_far_trees_in`] once for each light of `hours`, in place of
/// the shot's own: the scene is built once, and `each` gets the pictures in
/// their order as they come. `None` if there is no GPU.
#[allow(clippy::too_many_arguments)]
pub fn render_hours(
    meshed: impl IntoIterator<Item = MeshedNode>,
    far: &[crate::far::FarPatch<'_>],
    far_params: Option<crate::far::FarParams>,
    far_trees: FarTreesShot<'_>,
    shot: Shot,
    palette: &crate::materials::Palette,
    water_look: WaterLook,
    hours: &[crate::render::Lighting],
    each: &mut dyn FnMut(Frame),
) -> Option<()> {
    let far_params = far_params.map(|p| crate::far::FarParams {
        materials: crate::far::in_palette(p.materials, palette),
        ..p
    });
    let nodes: Vec<MeshedNode> = meshed.into_iter().collect();
    let tree_data: Vec<NodeTrees> = nodes.iter().map(NodeTrees::of).collect();
    render_arena_at(
        (hours, each),
        shot,
        (palette, water_look),
        (far, far_params, crate::far::FarCulling::default()),
        far_trees,
        tree_data,
        |device, queue, multi_draw, anchor, _ctx| {
            let water = water_of(device, queue, anchor, &nodes);
            (
                ChunkArena::from_meshed(device, queue, multi_draw, anchor, nodes),
                water,
            )
        },
    )
}

/// [`render_with_far`] with the far terrain culled as `culling` says, not as
/// the game culls it -- for a test that every level of culling draws the
/// same pixels (`golden.rs`).
pub fn render_with_far_culled(
    meshed: impl IntoIterator<Item = MeshedNode>,
    far: &[crate::far::FarPatch<'_>],
    far_params: Option<crate::far::FarParams>,
    culling: crate::far::FarCulling,
    shot: Shot,
) -> Option<Frame> {
    // Collected rather than left as the iterator `ChunkArena::from_meshed`
    // wants: trees (issue #332, R2) are a *second* GPU-side arena
    // (`TreeArena`), built from the same nodes before they are moved into
    // the chunk one -- `trees`/`tree_model` are small enough to clone,
    // which keeps `MeshedNode` itself intact for `from_meshed` right after.
    let nodes: Vec<MeshedNode> = meshed.into_iter().collect();
    let tree_data: Vec<NodeTrees> = nodes.iter().map(NodeTrees::of).collect();
    render_arena(
        shot,
        (&crate::materials::Palette::default(), WaterLook::GAME),
        (far, far_params, culling),
        FarTreesShot::NONE,
        tree_data,
        |device, queue, multi_draw, anchor, _ctx| {
            let water = water_of(device, queue, anchor, &nodes);
            (
                ChunkArena::from_meshed(device, queue, multi_draw, anchor, nodes),
                water,
            )
        },
    )
}

/// Render explicit `(coord, chunk)` pairs offscreen -- for scenes worldgen
/// can't produce yet, e.g. several distinct block ids side by side. Otherwise
/// identical to [`render`]: same device setup, same
/// [`SceneRenderer::encode_scene`] path (`ARCHITECTURE.md` Rule 5). Each
/// chunk is its own level-0 node (`scale` 1.0, one lattice cell = one world
/// block), placed at its own `ChunkCoord::world_offset`.
pub fn render_chunks(chunks: &[(ChunkCoord, Chunk)], shot: Shot) -> Option<Frame> {
    render_arena(
        shot,
        (&crate::materials::Palette::default(), WaterLook::GAME),
        (&[], None, crate::far::FarCulling::default()),
        FarTreesShot::NONE,
        Vec::new(),
        |device, queue, multi_draw, anchor, ctx| {
            let mut arena =
                ChunkArena::new(device, multi_draw, anchor, crate::ArenaCapacity::FLOOR);
            // A chunk's water (issue #341), as the game draws it: each chunk
            // on its own, so water shows a face at a chunk's border.
            let mut water = Vec::new();
            for (coord, chunk) in chunks {
                let id = NodeId {
                    level: 0,
                    pos: [coord.x, coord.y, coord.z],
                };
                arena.upload_node(queue, id, coord.world_block(), 1.0, chunk, ctx);
                let mesh = chunk.build_node_mesh(ctx).water;
                if !mesh.indices.is_empty() {
                    let mesh = WaterMesh {
                        mesh,
                        coarser: Vec::new(),
                    };
                    water.push((id, coord.world_block(), mesh));
                }
            }
            let water = WaterArena::from_meshed(
                device,
                queue,
                anchor,
                water.iter().map(|(id, origin, mesh)| (*id, *origin, mesh)),
            );
            (arena, water)
        },
    )
}

/// The water arena of a whole meshed scene: every node's water, each node
/// placed by its own origin.
fn water_of(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    anchor: Anchor,
    nodes: &[MeshedNode],
) -> WaterArena {
    WaterArena::from_meshed(
        device,
        queue,
        anchor,
        nodes
            .iter()
            .filter_map(|n| n.water.as_ref().map(|w| (n.id, n.origin, w))),
    )
}

/// One node's trees, as [`TreeArena::insert`] wants them, pulled out of a
/// [`MeshedNode`] before `ChunkArena::from_meshed` consumes it. Used by every
/// one-shot scene builder (here, `--bench`), so the "trees of a node the
/// arena did not take draw nowhere" rule lives in one place.
pub struct NodeTrees {
    pub id: NodeId,
    pub origin: [i32; 3],
    pub model: crate::trees::TreeModel,
    pub trees: Vec<crate::trees::TreePlacement>,
    /// The node's bounds relative to `origin` ([`MeshedNode::local_aabb`]).
    pub local_aabb: crate::culling::Aabb,
}

impl NodeTrees {
    pub fn of(node: &MeshedNode) -> Self {
        Self {
            id: node.id,
            origin: node.origin,
            model: node.tree_model,
            trees: node.trees.clone(),
            local_aabb: node.local_aabb,
        }
    }

    /// Record these trees against `arena`, which must already hold the node
    /// -- the instances carry its slot in the origins buffer. A node the
    /// arena did not take (full) draws no trees either, same as the live
    /// renderer's `drain_uploads`.
    pub fn insert_into(self, trees: &mut TreeArena, arena: &ChunkArena) {
        if let Some(node_index) = arena.node_index(self.id) {
            trees.insert(
                self.id,
                node_index,
                self.origin,
                self.model,
                self.trees,
                self.local_aabb,
            );
        }
    }
}

/// Shared device setup, camera framing and readback for [`render`] and
/// [`render_chunks`]; `build_arena` is the one part that differs between
/// them. `tree_data` is each node's already-resolved tree positions +
/// model (issue #332, R2) -- empty for [`render_chunks`], which has no
/// `cubara_world::mesh::BuiltNode`s to have carried any. `palette` is what
/// the block textures are loaded under and `water_look` how water that runs
/// is drawn: the game's everywhere but [`render_with_far_trees_in`].
fn render_arena(
    shot: Shot,
    look: (&crate::materials::Palette, WaterLook),
    far: FarShot<'_>,
    far_trees: FarTreesShot<'_>,
    tree_data: Vec<NodeTrees>,
    build_arena: impl BuildArena,
) -> Option<Frame> {
    let mut frame = None;
    let hours = [shot.lighting];
    let mut keep = |f| frame = Some(f);
    render_arena_at(
        (&hours, &mut keep),
        shot,
        look,
        far,
        far_trees,
        tree_data,
        build_arena,
    )?;
    frame
}

/// The far terrain of a shot: its patches, its parameters, its culling.
type FarShot<'a> = (
    &'a [crate::far::FarPatch<'a>],
    Option<crate::far::FarParams>,
    crate::far::FarCulling,
);

/// What makes a shot's arenas once there is a device to make them on.
trait BuildArena:
    FnOnce(&wgpu::Device, &wgpu::Queue, bool, Anchor, &MeshContext) -> (ChunkArena, WaterArena)
{
}
impl<F> BuildArena for F where
    F: FnOnce(&wgpu::Device, &wgpu::Queue, bool, Anchor, &MeshContext) -> (ChunkArena, WaterArena)
{
}

/// [`render_arena`] for each light of `hours` in turn, over one scene.
fn render_arena_at(
    (hours, each): (&[crate::render::Lighting], &mut dyn FnMut(Frame)),
    shot: Shot,
    (palette, water_look): (&crate::materials::Palette, WaterLook),
    (far, far_params, culling): FarShot<'_>,
    far_trees: FarTreesShot<'_>,
    tree_data: Vec<NodeTrees>,
    build_arena: impl BuildArena,
) -> Option<()> {
    let instance = crate::new_instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;

    let (features, multi_draw) = gpu_driven_features(&adapter);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cubara-headless-device"),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .ok()?;

    let Shot {
        width,
        height,
        region_radius: _,
        orbit_t,
        camera,
        anchor: forced_anchor,
        players,
        highlighted_block,
        cracking,
        props,
        floor,
        hotbar,
        panel,
        health,
        breath,
        crosshair,
        tooltip,
        gauges,
        icons,
        menu,
        lighting: _,
        morph,
        water: water_view,
    } = shot;
    // Slot 0 held: a fixed choice, so a golden reference has a stable
    // selection highlight to compare against.
    let hotbar_selected = 0u8;
    // The open screen, if this shot wants one: the layout, its contents, the
    // cursor's stack and where the cursor is.
    let panel_view = panel.map(|(layout, contents, held, cursor)| {
        (layout.build(width, height), contents, held, cursor)
    });

    let (mesh_assets, tex_view, tex_sampler) = load_mesh_assets_in(&device, &queue, palette);
    let tree_models = load_tree_models(&device, &queue, &mesh_assets);
    let layer_of = |name: &str| mesh_assets.layers.layer_of(name);
    let ctx = MeshContext {
        registry: &mesh_assets.registry,
        layer_of: &layer_of,
    };
    // Built against the world origin, then rebased to the eye's anchor once
    // the eye is known -- the orbit camera is framed from the arena's own
    // bounds, which do not exist until it is built. Same code the window
    // runs when the eye crosses a grid line (`ChunkArena::rebase`), and a
    // no-op for every shot near the origin.
    let (mut arena, mut water) = build_arena(&device, &queue, multi_draw, anchor::ORIGIN, &ctx);
    let bounds = arena.bounds();

    let mut trees = TreeArena::new(
        crate::trees::TreeShapes::of(&mesh_assets.structures),
        anchor::ORIGIN,
    );
    for node in tree_data {
        node.insert_into(&mut trees, &arena);
    }

    let (eye, look_dir) = match camera {
        Some((eye, look_dir)) => (eye, look_dir),
        None => {
            // The orbit frames the voxels; with none there is nothing to frame.
            let (min, max) = bounds?;
            let look_target = [
                (min[0] + max[0]) * 0.5,
                (min[1] + max[1]) * 0.5,
                (min[2] + max[2]) * 0.5,
            ];
            let view_radius = (max[0] - min[0]).max(max[2] - min[2]) * 0.75;
            let eye = glam::Vec3::from(CameraUniform::orbit_eye(orbit_t, look_target, view_radius));
            (eye.as_dvec3(), glam::Vec3::from(look_target) - eye)
        }
    };
    let pose = crate::render::CameraPose { eye, look_dir };
    let anchor = forced_anchor.unwrap_or_else(|| anchor::anchor_for(eye));
    arena.rebase(&queue, anchor);
    water.rebase(&queue, anchor);
    trees.rebase(anchor);
    let eye_rel = pose.relative_eye(anchor);
    let vp = pose.view_proj(width as f32 / height as f32, anchor);
    let frustum = Frustum::from_view_proj(vp);
    if let Some(bands) = &morph {
        arena.set_morph(&bands.drawn, [eye_rel; 4]);
    }
    let draw_count = arena.prepare(&queue, &frustum);
    trees.prepare(&device, &queue, &frustum, arena.late());
    let far_terrain = (!far.is_empty()).then(|| {
        // Built against the origin and rebased, like the arenas above: the
        // one-shot path then runs the same `FarTerrain::rebase` the window
        // runs at a grid line, so a shot far from the origin tests it.
        let mut terrain = crate::far::FarTerrain::holding(&device, &queue, far, anchor::ORIGIN);
        terrain.set_culling(culling);
        if let Some(params) = far_params {
            terrain.set_params(&queue, params);
        }
        terrain.rebase(&queue, anchor);
        terrain.prepare(&queue, &frustum, eye_rel);
        terrain
    });
    // The trees on the far terrain (issue #433 item 1), as the window draws
    // them: one patch of them is as good as many here.
    let mut far_tree_set = None;
    if !far_trees.trees.is_empty() || !far_trees.density.is_empty() {
        let mut set = crate::render::load_far_trees(&device, &queue, &mesh_assets, anchor);
        set.insert(0, far_trees.trees.to_vec());
        set.set_hole(far_params.and_then(|p| p.hole));
        set.set_fade(far_trees.fade);
        set.prepare(&device, &queue, (&frustum, eye_rel), anchor, height);
        far_tree_set = Some(set);
    }
    let mut far_terrain = far_terrain;
    if let (Some(terrain), Some(set)) = (far_terrain.as_mut(), far_tree_set.as_ref()) {
        let tint = (!far_trees.density.is_empty()).then(|| crate::far_trees::FarTreeTint {
            fade: far_trees.fade,
            view: far_trees.view,
            area: far_trees.area,
            ..crate::far_trees::FarTreeTint::new(far_trees.density, set.stand_ins())
        });
        terrain.set_tree_tint(
            &queue,
            tint.as_ref(),
            crate::far_trees::px_per_block(height),
        );
    }

    let mut scene = SceneRenderer::new(
        &device,
        &queue,
        COLOR_FORMAT,
        width,
        height,
        &tex_view,
        &tex_sampler,
        tree_models,
        mesh_assets.water_paint(water_look),
    );
    scene.set_props(props);
    if !floor.looks.looks.is_empty() {
        scene.set_floor_looks(&device, &queue, &floor.looks);
        scene.set_floor(floor.items, floor.time);
        scene.set_held(floor.held);
    }
    if !icons.is_empty() {
        scene.set_icons(&device, &queue, &icons);
    }

    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless-color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());

    for lighting in hours {
        // Fog off: a golden test wants the same pixels every run, and this
        // crate's headless callers have no render-radius concept of their own
        // to derive a fog range from anyway (`ARCHITECTURE.md` Rule 3 -- that's
        // `cubara-app`'s job, which is why `--screenshot`/the golden tests never
        // see it either).
        scene.set_camera(
            &device,
            &queue,
            vp,
            eye_rel,
            anchor,
            *lighting,
            morph.map(|bands| (bands, [eye_rel; 4])),
        );
        // A one-shot capture (headless render/golden/`--screenshot`): the mesh
        // pipeline must match `lighting` in this exact frame, not a frame or two
        // later once a background rebuild lands. Nor are its clouds.
        scene.wait_for_lighting_rebuild();
        scene.finish_clouds(&device, &queue);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("headless-encoder"),
        });
        // The live F3 debug HUD is excluded on purpose -- it shows real FPS,
        // which would make any golden reference differ on every run. `menu`
        // (the pause menu/console) is static text a caller supplies, so it
        // carries none of that risk; `highlighted_block` goes through for the
        // same reason -- a golden test needs to be able to show the outline.
        scene.encode_scene(
            &device,
            &queue,
            &mut encoder,
            &color_view,
            SceneFrame {
                arena: &arena,
                draw_count,
                anchor,
                selected_block: highlighted_block,
                cracking,
                players: &players,
                far: far_terrain.as_ref(),
                far_trees: far_tree_set.as_ref(),
                trees: Some(TreeDraw {
                    oak: trees.oak_instances(),
                    silhouette: trees.silhouette_instances(),
                    standin: trees.standin_draw(),
                    anchor: trees.anchor(),
                }),
                overlay: menu.as_deref(),
                hotbar: hotbar.as_ref().map(|slots| crate::scene::HotbarView {
                    slots: slots.as_slice(),
                    selected: hotbar_selected,
                }),
                health: health
                    .map(|(points, max_points)| crate::scene::HealthView { points, max_points }),
                breath: breath.map(|(left, full)| crate::scene::BreathView { left, full }),
                panel: panel_view.as_ref().map(|(p, contents, held, cursor)| {
                    crate::scene::PanelView {
                        panel: p,
                        contents,
                        held: *held,
                        cursor: *cursor,
                        tooltip: tooltip.as_deref(),
                        gauges: gauges
                            .map(|(burn, progress)| crate::scene::FurnaceGauges { burn, progress }),
                    }
                }),
                water: Some(crate::scene::WaterFrame {
                    arena: &water,
                    view: water_view,
                }),
                crosshair,
                // No GPU timing: a golden test wants pixels, not a query set the
                // adapter may not even support.
                gpu_timestamps: None,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        each(read_texture(&device, &queue, &color, width, height));
    }
    Some(())
}

/// Read `color` (`width` x `height`, [`COLOR_FORMAT`]) back as tightly-packed
/// pixels, once everything submitted before has drawn into it.
pub(crate) fn read_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    color: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Frame {
    Frame {
        width,
        height,
        pixels: read_texels(
            device,
            queue,
            color,
            wgpu::TextureAspect::All,
            width,
            height,
        ),
    }
}

/// Read `aspect` of `texture` (`width` x `height`, four bytes a texel: the
/// colour target's RGBA, or a `Depth32Float`'s depth) back as tightly-packed
/// rows, once everything submitted before has drawn into it.
pub(crate) fn read_texels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    aspect: wgpu::TextureAspect,
    width: u32,
    height: u32,
) -> Vec<u8> {
    // Readback rows must be a multiple of 256 bytes.
    let unpadded_bpr = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("headless-readback"),
        size: (padded_bpr * height) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("headless-readback-encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));

    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    let data = slice.get_mapped_range().expect("read back mapped range");
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = (row * padded_bpr) as usize;
        pixels.extend_from_slice(&data[start..start + unpadded_bpr as usize]);
    }
    drop(data);
    readback.unmap();
    pixels
}

/// How two frames differ.
pub struct Diff {
    /// Fraction of pixels whose per-channel difference exceeds the tolerance.
    pub differing_fraction: f64,
    /// Largest single per-channel difference seen.
    pub max_channel_delta: u8,
}

/// Compare `actual` against `expected`, treating a per-channel difference of up to
/// `tolerance` as equal.
///
/// Tolerance is not laziness: the same scene rasterises slightly differently across
/// backends and driver versions, so an exact match would make this test a
/// false-alarm generator and it would be deleted. What it must catch is a *feature
/// disappearing* — geometry, shading or an overlay — which moves far more than a
/// couple of levels on many pixels.
pub fn compare(actual: &[u8], expected: &[u8], tolerance: u8) -> Diff {
    debug_assert_eq!(actual.len(), expected.len());
    let mut differing = 0u64;
    let mut max_delta = 0u8;
    for (a, e) in actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
    {
        let mut over = false;
        for c in 0..4 {
            let d = a[c].abs_diff(e[c]);
            max_delta = max_delta.max(d);
            if d > tolerance {
                over = true;
            }
        }
        if over {
            differing += 1;
        }
    }
    let total = (actual.len() / 4) as f64;
    Diff {
        differing_fraction: differing as f64 / total,
        max_channel_delta: max_delta,
    }
}

#[cfg(test)]
mod gpu_required_tests {
    use super::*;

    #[test]
    fn env_requires_gpu_treats_unset_and_zero_as_off() {
        assert!(!env_requires_gpu(None));
        assert!(!env_requires_gpu(Some(String::new())));
        assert!(!env_requires_gpu(Some("0".to_string())));
    }

    #[test]
    fn env_requires_gpu_treats_any_other_value_as_on() {
        assert!(env_requires_gpu(Some("1".to_string())));
        assert!(env_requires_gpu(Some("true".to_string())));
        // Not just "1": a `0` elsewhere in the string (e.g. a typo'd "10")
        // must still count as on, not silently parse as a number.
        assert!(env_requires_gpu(Some("10".to_string())));
    }

    /// The behaviour every existing call site relied on before this existed:
    /// silent (well, loudly-logged) skip when the switch is off.
    #[test]
    fn decided_false_does_not_panic() {
        skip_or_require_gpu_decided("some_test", false);
    }

    /// The whole point of the audit fix (#4): with the switch on, "no GPU
    /// adapter" must turn the build red, not print SKIP and pass.
    #[test]
    fn decided_true_panics_and_names_the_test() {
        let result = std::panic::catch_unwind(|| {
            skip_or_require_gpu_decided("some_test_name", true);
        });
        let err = result.expect_err("must panic when required and no adapter");
        let message = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&str>().copied())
            .expect("panic payload is a string");
        assert!(
            message.contains("some_test_name"),
            "panic message {message:?} does not name the test"
        );
    }

    /// Audit #5's fix: "adapter present, optional feature missing" is a
    /// legitimate skip on *any* runner -- unlike [`skip_or_require_gpu`], it
    /// must never panic, not even when `CUBARA_REQUIRE_GPU` is set. (It
    /// takes no `required` flag at all; this test is what pins that it
    /// can't quietly grow one that panics, the way `skip_or_require_gpu`
    /// does for the other skip reason.)
    #[test]
    fn skip_missing_feature_never_panics() {
        let result = std::panic::catch_unwind(|| {
            skip_missing_feature("some_test_name", "TIMESTAMP_QUERY");
        });
        assert!(
            result.is_ok(),
            "a missing optional feature must never panic, regardless of CUBARA_REQUIRE_GPU"
        );
    }
}
