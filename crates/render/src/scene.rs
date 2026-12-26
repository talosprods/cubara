//! The one scene-render path.
//!
//! Everything that draws the world — the window, `--bench`, `--screenshot` — goes
//! through [`SceneRenderer::encode_scene`]. There is exactly one implementation, and
//! [`scripts/check-single-render-path.sh`](../../../scripts/check-single-render-path.sh)
//! fails the build if a second one appears (`ARCHITECTURE.md` Rule 5).
//!
//! This exists because the three paths used to be separate copies. The bitmap text
//! overlay landed in the window's copy only, so `--screenshot` silently stopped
//! rendering what the game renders — which quietly destroyed its value as
//! verification and made a whole class of change unprovable. Callers now supply a
//! camera, a target and geometry; what a frame *is* lives here.

use glam::Mat4;

use crate::anchor::{self, Anchor};
use crate::arena::ChunkArena;
use crate::materials;
use crate::panel::{InventoryPanel, PanelSlotKind};
use crate::render::{
    build_far_pipeline, build_far_tree_pipeline, build_figure_pipeline,
    build_mesh_pipeline_from_module, build_outline_pipeline, build_pipeline, build_tree_pipelines,
    camera_bind_group_layout, create_depth_view, far_bind_group_layout, mesh_pipeline_constants,
    origins_bind_group_layout, outline_bind_group_layout, FrameUniform, Lighting, OutlineUniform,
    OUTLINE_CUBE_EDGES,
};
use crate::text::font;
use crate::text::TextRenderer;
use crate::trees::{TreeModel, TreeModels, TreesDrawn};
use crate::water::{self, WaterArena};

/// What [`SceneRenderer::encode_scene`] put in the frame's main pass: whether
/// the voxel nodes' block bound its pipeline, and how many far trees it drew.
/// What a test of a block's gate reads (#477); a frame decides nothing by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoded {
    /// The voxel nodes' pipeline and its three bind groups were bound: only
    /// for a frame that draws a voxel node.
    pub voxels: bool,
    /// Draws of dissolving nodes encoded through the dissolve's pipeline
    /// (issue #492) -- or, with none made, the nodes' own: what
    /// [`ChunkArena::dissolving_draws`] listed, when their block ran.
    pub dissolving: u32,
    /// Draws of the nodes a lamp lights, encoded through the lamp's
    /// pipeline (`docs/LIGHT.md` §6.4): what [`ChunkArena::lamp_draws`]
    /// listed. None for a frame with no lamp in view, which binds no second
    /// pipeline.
    pub lamps: u32,
    /// Triangles of the trees' models handed over: their faces toward the eye
    /// ([`crate::trees::face_slots`]).
    pub tree_triangles: u32,
    /// Far trees drawn (handed to the GPU, which drops those off screen or
    /// faded out): none when their block was skipped.
    pub far_trees: u32,
    /// The voxel water's draws were encoded (issue #341): only for a
    /// frame that holds water.
    pub water: bool,
    /// How many places drops jump up from were drawn (`crate::drops`).
    pub splashes: u32,
    /// Draws of the sky (`sky_pass.rs`): none for a frame without an hour.
    pub sky: u32,
    /// Tiles of the clouds' next map drawn before the pass (`clouds.rs`):
    /// none without clouds, and in most frames of a fast machine.
    pub cloud_tiles: u32,
    /// Strips of the finished sky's next map drawn before the pass
    /// (`sky_pass.rs`): none while the clock stands still.
    pub sky_strips: u32,
    /// The under-water tint was drawn: only for a frame whose eye is in
    /// water.
    pub tint: bool,
    /// The frame was drawn with the per-fragment haze pipelines: its eye
    /// was in water, and no other frame's is.
    pub under_water_pipelines: bool,
}

/// The trees drawn another way than the game's ([`SceneRenderer::draw_trees_as`]).
struct TreesTried {
    drawn: TreesDrawn,
    whole: TreeModels,
    hazed_by_pixel: wgpu::RenderPipeline,
}

/// What one frame draws, beyond the camera (already uploaded via
/// [`SceneRenderer::set_camera`]) and the destination (`encode_scene`'s own
/// `color`/`encoder` parameters -- mechanism, not content). Bundled rather
/// than passed as five separate arguments, the same reasoning [`crate::Shot`]
/// documents for headless rendering: what a frame *is* should be small and
/// explicit at the call site.
pub struct SceneFrame<'a> {
    /// All resident chunk geometry, drawn with one indirect submit.
    pub arena: &'a ChunkArena,
    /// From [`ChunkArena::prepare`], which the caller runs first so it can
    /// also report how many chunks survived the cull.
    pub draw_count: u32,
    /// The render anchor this frame draws against (issue #379,
    /// [`crate::anchor`]): what the outline, the cracks and the figures are
    /// placed relative to, and what `arena`, `far` and `trees` must have
    /// been rebased to -- the same value that went into
    /// [`SceneRenderer::set_camera`]'s uniform. Passed, not remembered, so
    /// a frame drawn from several views (#394) or after a rebase cannot
    /// pick up a stale one.
    pub anchor: Anchor,
    /// A block to draw the selection outline around (issue #52), or `None`.
    pub selected_block: Option<[i32; 3]>,
    /// A block being dug and how far along, `0.0..1.0`, to draw cracks on
    /// (see [`crate::crack`]), or `None`.
    pub cracking: Option<([i32; 3], f32)>,
    /// Screen-space debug text, or `None`.
    pub overlay: Option<&'a str>,
    /// The hotbar to draw along the bottom, or `None` to draw none.
    pub hotbar: Option<HotbarView<'a>>,
    /// The open inventory screen, or `None` when it is closed.
    pub panel: Option<PanelView<'a>>,
    /// The other players in sight, to draw as figures (block 2.12b).
    ///
    /// Empty in singleplayer and in every headless shot that does not ask for
    /// one. The local player is **not** in here: you are the camera.
    pub players: &'a [crate::figure::PlayerView],
    /// The far terrain beyond the voxel rings (`docs/PROPOSAL_FAR_VIEW.md`),
    /// already [`prepare`](crate::far::FarTerrain::prepare)d for this frame's
    /// camera, or `None` for none.
    pub far: Option<&'a crate::far::FarTerrain>,
    /// The trees on the far terrain (issue #433 item 1), already
    /// [`prepare`](crate::far_trees::FarTrees::prepare)d for this frame's
    /// camera, or `None` for none.
    pub far_trees: Option<&'a crate::far_trees::FarTrees>,
    /// Trees beyond the first ring (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3
    /// R2, issue #332): the instance buffers to draw with the two static
    /// models, or `None` to draw none (a headless shot with no trees at
    /// all).
    pub trees: Option<TreeDraw<'a>>,
    /// Health in **points**, or `None` to draw no hearts.
    ///
    /// Points, not hearts, and not a fraction: this crate is told the number
    /// and works out how many full and half hearts that is. It does not know
    /// what full health is, what hurt the player, or that 20 is the maximum --
    /// the app passes both numbers (`ARCHITECTURE.md` Rule 3, the same
    /// boundary [`HotbarView`] draws).
    pub health: Option<HealthView>,
    /// The breath left, or `None` to draw no bubbles (issue #343). The
    /// caller decides when: the game shows them only while breath is below
    /// full. Numbers, like [`HealthView`]: this crate does not know what a
    /// breath is or how long one lasts.
    pub breath: Option<BreathView>,
    /// The voxel water (issue #341), or `None` to draw none: one
    /// translucent draw after everything opaque, and the view from within.
    pub water: Option<WaterFrame<'a>>,
    /// Whether to draw the crosshair at the centre of the screen.
    ///
    /// The caller decides, because only it knows whether the player is looking
    /// through the camera or at a screen: a crosshair over an inventory is a
    /// mark on nothing.
    pub crosshair: bool,
    /// Where to write GPU timestamps immediately before and after the main
    /// scene pass, or `None` to write none. `cubara-app`'s bench uses this
    /// for GPU/frame timing; the window and headless paths pass `None` so
    /// this changes nothing about what either draws.
    pub gpu_timestamps: Option<GpuTimestamps<'a>>,
}

/// The voxel water of a frame (issue #341): what holds it, and the two
/// things about the frame's view that change how it is drawn
/// ([`water::WaterView`]).
///
/// [`SceneRenderer::encode_scene`] writes what follows from them into the
/// frame's uniform, over what [`SceneRenderer::set_camera`] put there: so a
/// frame's water, its haze and its tint cannot disagree, and `set_camera`
/// comes first, as it does every frame.
#[derive(Clone, Copy)]
pub struct WaterFrame<'a> {
    /// Every resident node's water, rebased to the frame's anchor.
    pub arena: &'a WaterArena,
    /// Whether the eye is in water, and where the far terrain joins.
    pub view: water::WaterView,
}

/// Where [`SceneRenderer::encode_scene`] writes the two timestamps bracketing
/// the frame's passes: what is drawn of the sky's maps if any is, the main pass
/// (terrain, figures, outline) and the water's -- not the overlay text pass,
/// which is comparatively free and not what a caller measuring draw cost wants
/// included.
///
/// The caller owns the query set, any resolve/readback buffers, and the
/// bookkeeping that makes reading them back safe ([`crate::TimestampRing`]);
/// this only says *where* to write. Written via the pass descriptor's own
/// `timestamp_writes` field (not `CommandEncoder::write_timestamp` outside
/// the pass, which this used at first: on Metal, wgpu-hal's encoder-level
/// timestamps both sample at the same "stage boundary" and come back
/// identical, always reading 0ms). That needs only the base
/// `wgpu::Features::TIMESTAMP_QUERY` -- not `TIMESTAMP_QUERY_INSIDE_PASSES`,
/// which gates the separate, imperative `RenderPass::write_timestamp` call
/// (for writing more than one timestamp inside a single pass), a different
/// wgpu-core code path this crate doesn't use.
pub struct GpuTimestamps<'a> {
    pub query_set: &'a wgpu::QuerySet,
    /// Index written just before the first of them begins.
    pub begin: u32,
    /// Index written just after the last of them ends.
    pub end: u32,
}

/// The tree-instance buffers to draw this frame -- per model kind, the
/// buffer and, per trunk height (in [`crate::TreeShapes::heights`] order),
/// the range of it that height's model draws; `None` where that kind has
/// nothing to draw (issue #332, R2 decision 2: an empty model draws zero
/// times rather than once with zero instances; #433: one draw per height
/// with instances, so each tree is drawn at its own height).
#[derive(Clone, Copy)]
pub struct TreeDraw<'a> {
    pub oak: Option<(&'a wgpu::Buffer, &'a [std::ops::Range<u32>])>,
    pub silhouette: Option<(&'a wgpu::Buffer, &'a [std::ops::Range<u32>])>,
    /// The trees of the far terrain's stand-in for a strip still loading
    /// ([`crate::TreeArena::set_standin`], #459): the same pipeline and
    /// models, through origins of their own.
    pub standin: Option<crate::trees::StandInDraw<'a>>,
    /// The anchor the tree arena's culling boxes are relative to
    /// ([`crate::TreeArena::anchor`]), checked against
    /// [`SceneFrame::anchor`] in the pass.
    pub anchor: Anchor,
}

/// Everything drawn over the world in screen space, as the window hands it to
/// [`crate::Renderer::render`]. Grouped because each is one more optional
/// piece of HUD, and a new one should be a field here rather than another
/// positional argument at every call site.
#[derive(Clone, Copy, Debug)]
pub struct Hud<'a> {
    pub hotbar: Option<HotbarView<'a>>,
    pub panel: Option<PanelView<'a>>,
    pub health: Option<HealthView>,
    /// See [`SceneFrame::breath`].
    pub breath: Option<BreathView>,
    /// See [`SceneFrame::crosshair`].
    pub crosshair: bool,
    /// The pause menu or command console's text, drawn the same top-left
    /// overlay the F3 debug text uses (`Renderer::render` picks one -- both
    /// are "read this instead of looking at the world", so there is nothing
    /// useful about showing both at once). `None` the rest of the time,
    /// which is every existing call site (`Hud { .. }`'s `Default`-style
    /// construction covers them, no golden image changes).
    pub menu: Option<&'a str>,
}

/// What the renderer needs to draw hearts: two numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthView {
    pub points: u8,
    pub max_points: u8,
}

/// What the renderer needs to draw the breath's bubbles: how much is left,
/// of how much. In any unit (the game's is ticks); only the ratio is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreathView {
    pub left: u16,
    pub full: u16,
}

impl BreathView {
    /// How many of `of` bubbles this much breath shows: a part of a bubble
    /// is a bubble, so the last one goes when the breath does, and a breath
    /// one tick short of full still shows them all.
    pub fn bubbles(self, of: u32) -> u32 {
        if self.full == 0 {
            return 0;
        }
        (u32::from(self.left.min(self.full)) * of).div_ceil(u32::from(self.full))
    }
}

/// What the renderer needs to draw the inventory screen.
///
/// Like [`HotbarView`], colours and counts rather than items -- `contents` is
/// parallel to `panel.slots()`, so the app fills it by walking the same layout
/// the renderer draws from. One layout, two consumers (see [`crate::panel`]).
#[derive(Clone, Copy, Debug)]
pub struct PanelView<'a> {
    pub panel: &'a InventoryPanel,
    /// One entry per slot in `panel.slots()`, same order.
    pub contents: &'a [Option<HotbarSlot>],
    /// What the cursor is carrying, and where the cursor is in pixels.
    pub held: Option<HotbarSlot>,
    pub cursor: (f32, f32),
    /// A label to show beside the cursor -- the name of the item under it --
    /// or `None`. Already a string: this crate does not know what an item is.
    pub tooltip: Option<&'a str>,
    /// A furnace's two meters, or `None` on any other screen.
    pub gauges: Option<FurnaceGauges>,
}

/// How far a furnace has got, as two fractions in `0.0..=1.0`.
///
/// Fractions rather than tick counts, so this crate never learns how long a
/// log burns or a recipe takes (Rule 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FurnaceGauges {
    /// Burn left in the fuel alight: 1 just lit, 0 out.
    pub burn: f32,
    /// Progress on the item being smelted: 0 just started, 1 done.
    pub progress: f32,
}

/// One hotbar slot's contents, already reduced to what drawing needs.
#[derive(Clone, Copy, Debug)]
pub struct HotbarSlot {
    /// The swatch colour standing in for an item icon. Item art does not exist
    /// yet; the caller derives a stable colour from the item's name, the same
    /// way a block with no texture file gets a placeholder
    /// (`materials::placeholder_color`).
    pub color: [f32; 3],
    pub count: u8,
    /// Which icon to draw instead of the swatch -- an index into the icons
    /// last given to [`SceneRenderer::set_icons`] -- or `None` for the swatch.
    /// An index the renderer has no icon for also falls back to the swatch, so
    /// an item is never drawn as nothing.
    pub icon: Option<u32>,
}

/// What the renderer needs to draw a hotbar: colours and counts, and which slot
/// is held.
///
/// Deliberately **not** an inventory. This crate does not know what an item is,
/// what a stack is, or that slots 0..9 of a 36-slot array are special
/// (`ARCHITECTURE.md` Rule 3 -- the renderer's inputs are meshes, origins, a
/// camera, and now a strip of coloured boxes). The app reduces its `Inventory`
/// to this, which is also what keeps the hotbar drawable in a headless golden
/// test with no sim involved.
#[derive(Clone, Copy, Debug)]
pub struct HotbarView<'a> {
    pub slots: &'a [Option<HotbarSlot>],
    pub selected: u8,
}

/// What of a [`Lighting`] is a pipeline constant: the fog's range and the AO
/// floor. Everything else reaches the shaders in the frame's uniform, so an
/// hour that passes changes none of this.
fn pipeline_part(l: &Lighting) -> [f32; 3] {
    [l.fog_start, l.fog_end, l.ao_floor]
}

/// Whether `set_lighting(wanted)` must start a background rebuild: not when
/// the landed pipeline already has `wanted`'s constants ([`pipeline_part`]),
/// and not when a rebuild for them is already in flight. A different value
/// supersedes whatever is in flight.
fn rebuild_needed(landed: &Lighting, in_flight: Option<&Lighting>, wanted: &Lighting) -> bool {
    pipeline_part(wanted) != pipeline_part(landed)
        && in_flight.map(pipeline_part) != Some(pipeline_part(wanted))
}

/// What draws the nodes of a swap while it dissolves (issue #492).
struct Dissolve {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    pipelines: DissolvePipelines,
    /// The trees' ([`crate::render::build_tree_dissolve_pipeline`]): lit from
    /// the frame uniform, so a lighting rebuild leaves it.
    trees: wgpu::RenderPipeline,
}

/// The dissolve's two pipelines, always built together and with the mesh
/// pipeline's constants.
struct DissolvePipelines {
    /// `dissolve.wgsl`: a node where the pixel picks it, at its own depth.
    picked: wgpu::RenderPipeline,
    /// The same with the haze per fragment, for the eye in water
    /// ([`water::with_haze`]): a swap under water fades into the water's
    /// haze, not the per-vertex haze that a wide quad gets wrong.
    picked_uw: wgpu::RenderPipeline,
}

impl DissolvePipelines {
    /// `shader` and `layout` are the dissolve's; `constants` the mesh
    /// pipeline's.
    fn build(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        (shader, layout): (&wgpu::ShaderModule, &wgpu::PipelineLayout),
        constants: &[(&str, f64)],
    ) -> Self {
        let build = |constants: &[(&str, f64)]| {
            build_mesh_pipeline_from_module(device, format, shader, layout, constants)
        };
        Self {
            picked: build(constants),
            picked_uw: build(&water::with_haze(constants)),
        }
    }
}

/// The mesh and water pipelines of the eye in water, per fragment: the same
/// shaders with `uw_haze` set ([`water::with_haze`]).
fn build_uw_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    mesh: (&wgpu::ShaderModule, &wgpu::PipelineLayout),
    water: (&wgpu::ShaderModule, &wgpu::PipelineLayout),
    constants: &[(&'static str, f64)],
    paint: water::WaterPaint,
) -> (wgpu::RenderPipeline, [wgpu::RenderPipeline; 2]) {
    (
        build_mesh_pipeline_from_module(
            device,
            format,
            mesh.0,
            mesh.1,
            &water::with_haze(constants),
        ),
        water::build_water_pipelines(
            device,
            format,
            water.0,
            water.1,
            &water::with_haze(&water::pipeline_constants(constants, paint)),
            true,
        ),
    )
}

/// A lighting rebuild, landed: the lighting, the mesh pipeline and the
/// water's built with it, and the dissolve's two if there are any.
struct Rebuilt {
    lighting: Lighting,
    mesh: wgpu::RenderPipeline,
    /// The lamp's, built with the same constants.
    lamp: wgpu::RenderPipeline,
    water: [wgpu::RenderPipeline; 2],
    /// The pipelines of the eye in water, per fragment.
    mesh_uw: wgpu::RenderPipeline,
    water_uw: [wgpu::RenderPipeline; 2],
    dissolve: Option<DissolvePipelines>,
}

/// Owns everything a frame needs that is not the geometry or the camera pose:
/// the pipeline, the camera uniform, the depth buffer, and the debug-text overlay.
///
/// Construct one per target format/size; call [`set_camera`](Self::set_camera) then
/// [`encode_scene`](Self::encode_scene) per frame.
pub struct SceneRenderer {
    pipeline: wgpu::RenderPipeline,
    /// The `Lighting` `pipeline` was actually built with -- compared against
    /// on every [`set_lighting`](Self::set_lighting) call so an unchanged
    /// value (the common case: most frames pass the same `Lighting` as last
    /// frame) never spawns a rebuild.
    pipeline_lighting: Lighting,
    /// `mesh.wgsl`'s shader module and pipeline layout, kept around so a
    /// rebuild only re-specializes the pipeline rather than re-parsing WGSL
    /// or rebuilding the layout -- both fixed by lighting-independent things
    /// (the WGSL source; the bind group layouts).
    mesh_shader: wgpu::ShaderModule,
    mesh_layout: wgpu::PipelineLayout,
    /// The lamp's shader and pipeline (`docs/LIGHT.md` §6.4; `lamp.wgsl`):
    /// `pipeline` with the light of lamps added to a corner's own, for the
    /// nodes a lamp lights
    /// ([`ChunkArena::encode_lamps`]). Built always, since a lamp is lit in
    /// the middle of play and a pipeline is not made in a frame; bound by
    /// no frame without a lamp in view, so those pay nothing. Rebuilt
    /// wherever `pipeline` is, with the same constants.
    lamp_shader: wgpu::ShaderModule,
    lamp: wgpu::RenderPipeline,
    /// The dissolve's shader, layout and pipeline (issue #492;
    /// `dissolve.wgsl`): `None` until [`enable_dissolve`](Self::enable_dissolve)
    /// -- only a renderer asked to dissolve its swaps builds them. The
    /// pipeline is `pipeline` with another shader, so it is rebuilt wherever
    /// that one is, with the same constants.
    dissolve: Option<Dissolve>,
    /// The voxel water's pipelines (issue #341; `water.wgsl`), of what
    /// stands and of what runs, their shader and layout: lit by the mesh
    /// pipeline's constants, so rebuilt wherever that one is, and swapped in
    /// with it.
    water_pipelines: [wgpu::RenderPipeline; 2],
    /// The mesh and water pipelines of the eye in water, per fragment
    /// (`mesh_uw`, `water_uw`): built always, chosen once a frame by whether
    /// the eye is in water ([`water::with_haze`]) and used by no frame whose
    /// eye is in the air, so those pay nothing. `mesh_uw` is built from the
    /// lamp's shader and draws every node, lit by a lamp or not: no frame
    /// that is measured has its eye in water, and one pipeline is less to
    /// build than two.
    mesh_uw: wgpu::RenderPipeline,
    water_uw: [wgpu::RenderPipeline; 2],
    /// The drops over water that falls (`drops.wgsl`).
    drops_pipeline: wgpu::RenderPipeline,
    water_shader: wgpu::ShaderModule,
    water_layout: wgpu::PipelineLayout,
    /// The water's texture layers and how it looks where it runs: constants
    /// of the water pipelines.
    water_paint: water::WaterPaint,
    /// The under-water tint's pipeline (`tint.wgsl`): built once.
    tint_pipeline: wgpu::RenderPipeline,
    /// The mean colour of the water's texture, linear: what its share of the
    /// light is worked out for ([`crate::sky::water_share`]).
    water_mean: glam::Vec3,
    /// The sun, the moon and the stars (`sky_pass.rs`).
    sky: crate::sky_pass::SkyPass,
    format: wgpu::TextureFormat,
    /// A lighting rebuild in flight on a background thread, if
    /// [`set_lighting`](Self::set_lighting) has kicked one off since the
    /// last time it landed. `encode_scene` polls this every frame so a
    /// finished rebuild swaps in without the caller doing anything; `resize`
    /// and [`wait_for_lighting_rebuild`](Self::wait_for_lighting_rebuild)
    /// both also drain it directly, for the callers that can't tolerate a
    /// frame or two of stale lighting (a resized pipeline must match the new
    /// viewport immediately; a one-shot screenshot has only one frame to be
    /// right in).
    ///
    /// Stored with the `Lighting` it is building, so `set_lighting` can tell
    /// "already on its way" from "needs a (new) rebuild" -- see
    /// [`rebuild_needed`].
    lighting_rebuild: Option<(Lighting, std::sync::mpsc::Receiver<Rebuilt>)>,
    /// The light the last [`set_camera`](Self::set_camera) wrote into the
    /// uniform: what the hour does to the water's haze is worked out from it.
    frame_lighting: Lighting,
    /// How many sets of lit pipelines have been built since `new`: a test's
    /// way to see that an hour passing builds none.
    pipeline_builds: u32,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    /// `@group(2)` in `mesh.wgsl`: the block texture array + sampler.
    texture_bind_group: wgpu::BindGroup,
    /// The selected-block wireframe (issue #52): a dedicated line-list
    /// pipeline sharing `camera_bind_group` (`@group(0)`), plus its own tiny
    /// uniform for the highlighted voxel's world position and a static
    /// vertex buffer of unit-cube edges uploaded once here.
    figure_pipeline: wgpu::RenderPipeline,
    /// The far terrain's (`far.wgsl`), drawn after the voxels.
    far_pipeline: wgpu::RenderPipeline,
    /// The trees on the far terrain (`far_trees.wgsl`, issue #433 item 1):
    /// their faces with corners of their own, and shared
    /// ([`crate::far_trees::Drawn::corners`]).
    far_tree_pipelines: [wgpu::RenderPipeline; 2],
    /// Trees beyond the first ring (`trees.wgsl`, issue #332 R2): one
    /// instanced pipeline, shared by both static models -- and beside it
    /// the one that sweeps a late node's trees (issue #423), which draws
    /// them only while some node stands late
    /// ([`crate::render::TreePipelines`]).
    tree_pipelines: crate::render::TreePipelines,
    /// The cover pass (`cover.wgsl`, issue #423): the top faces of nodes
    /// drawn late, raised to their envelope and walled -- one pipeline per
    /// face of a top's box ([`crate::render::build_cover_pipelines`]). Drawn
    /// only while the arena has a late node ([`ChunkArena::late_covers`]).
    cover_pipelines: [wgpu::RenderPipeline; 3],
    /// The two static tree models' own GPU buffers, built once at startup
    /// ([`crate::render::load_tree_models`]) and never rewritten -- only the
    /// *instances* (where each one stands) change, which is
    /// [`crate::trees::TreeArena`]'s job, not this struct's.
    tree_models: TreeModels,
    /// What the ways of drawing the trees that are held beside the game's need
    /// ([`draw_trees_as`](Self::draw_trees_as)): none in the game.
    trees_tried: Option<TreesTried>,
    /// Rebuilt every frame from the players in sight, and grown when it has to
    /// be. A figure is 216 vertices, so this stays small enough that reusing
    /// one buffer beats managing per-player ones.
    figure_vertex_buffer: wgpu::Buffer,
    figure_capacity: usize,
    /// The plants in sight (`SEASONS.md` §8.2): block positions, each with the
    /// name of the tile it is drawn from. Set by the caller before a frame, drawn
    /// with the figures ([`crate::props`]).
    props: Vec<([i32; 3], &'static str)>,
    /// What lies on the floor ([`crate::floor`]).
    floor: crate::floor::FloorRenderer,
    /// The eye of this frame's camera, relative to its anchor.
    eye: glam::Vec3,
    /// Where it looks.
    look: glam::Vec3,
    /// The pictures of the plants seen so far, one for each name.
    prop_tiles: Vec<(&'static str, Vec<u8>)>,
    outline_pipeline: wgpu::RenderPipeline,
    outline_vertex_buffer: wgpu::Buffer,
    outline_uniform_buffer: wgpu::Buffer,
    outline_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    /// The depth buffer as the water pass reads it, and its layout: remade
    /// wherever `depth_view` is ([`Self::rebind_depth`]).
    depth_bgl: wgpu::BindGroupLayout,
    depth_bind_group: wgpu::BindGroup,
    /// The tile water runs in, bound beside the depth.
    flow_tile: wgpu::TextureView,
    /// The depth buffer's texture, kept only once a measurement asked to
    /// read it back ([`make_depth_readable`](Self::make_depth_readable)).
    readable_depth: Option<wgpu::Texture>,
    text: TextRenderer,
    width: u32,
    height: u32,
    /// What a frame clears to where a measurement asked for a colour nothing
    /// else draws ([`set_clear_color`](Self::set_clear_color)); `None` is the
    /// frame's haze colour, which is the sky.
    clear: Option<wgpu::Color>,
}

impl SceneRenderer {
    /// `texture_view`/`texture_sampler` are the block texture array built by
    /// [`crate::render::load_mesh_assets`] — `SceneRenderer` only binds it,
    /// it doesn't know about the registry that produced it. `tree_models`
    /// is the same story (issue #332, R2): built by the caller
    /// ([`crate::render::load_tree_models`]), bound here. `water_paint` is
    /// the layers of that array the water is drawn with
    /// and how it looks where it runs ([`crate::MeshAssets::water_paint`]).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        texture_view: &wgpu::TextureView,
        texture_sampler: &wgpu::Sampler,
        tree_models: TreeModels,
        water_paint: water::WaterPaint,
    ) -> Self {
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera-uniform"),
            size: std::mem::size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bgl = camera_bind_group_layout(device);
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera-bind-group"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let origins_bgl = origins_bind_group_layout(device);
        let textures_bgl = materials::bind_group_layout(device);
        let texture_bind_group =
            materials::bind_group(device, &textures_bgl, texture_view, texture_sampler);

        let figure_pipeline = build_figure_pipeline(device, format, &camera_bgl);
        let far_pipeline =
            build_far_pipeline(device, format, &camera_bgl, &far_bind_group_layout(device));
        let far_trees_bgl = crate::render::far_trees_bind_group_layout(device);
        let far_tree_pipelines = [false, true].map(|corners| {
            build_far_tree_pipeline(device, format, &camera_bgl, &far_trees_bgl, corners)
        });
        // The mesh pipeline's three bind group layouts, in the same order:
        // the trees pipeline reads the same block texture array (decision
        // 4: "from the same uniforms") and, since issue #379 made its
        // instances node-relative, the same node origins at @group(1).
        let tree_pipelines =
            build_tree_pipelines(device, format, &camera_bgl, &origins_bgl, &textures_bgl);
        let cover_pipelines = crate::render::build_cover_pipelines(
            device,
            format,
            &camera_bgl,
            &origins_bgl,
            &textures_bgl,
        );
        let figure_capacity = crate::figure::VERTICES_PER_FIGURE * 8;
        let figure_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("figure-vertices"),
            size: (figure_capacity * 6 * std::mem::size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let outline_bgl = outline_bind_group_layout(device);
        let outline_pipeline = build_outline_pipeline(device, format, &camera_bgl, &outline_bgl);
        let outline_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline-vertices"),
            size: std::mem::size_of_val(&OUTLINE_CUBE_EDGES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &outline_vertex_buffer,
            0,
            bytemuck::cast_slice(&OUTLINE_CUBE_EDGES),
        );
        let outline_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline-uniform"),
            size: std::mem::size_of::<OutlineUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let outline_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("outline-bind-group"),
            layout: &outline_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: outline_uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_lighting = Lighting::default();
        let constants = mesh_pipeline_constants(&pipeline_lighting, width, height);
        let (mesh_shader, mesh_layout, pipeline) = build_pipeline(
            device,
            format,
            &camera_bgl,
            &origins_bgl,
            &textures_bgl,
            &constants,
        );
        let lamp_shader = crate::render::build_lamp_shader(device);
        let lamp =
            build_mesh_pipeline_from_module(device, format, &lamp_shader, &mesh_layout, &constants);
        let depth_bgl = water::depth_bind_group_layout(device);
        let depth_view = create_depth_view(device, width, height);
        let flow_tile = crate::flow_tile::upload(device, queue);
        let depth_bind_group = water::depth_bind_group(device, &depth_bgl, &depth_view, &flow_tile);
        let (water_shader, water_layout) = water::build_water_shader_and_layout(
            device,
            &camera_bgl,
            &origins_bgl,
            &textures_bgl,
            &depth_bgl,
        );
        let water_pipelines = water::build_water_pipelines(
            device,
            format,
            &water_shader,
            &water_layout,
            &water::pipeline_constants(&constants, water_paint),
            false,
        );
        let drops_pipeline = crate::drops::build_pipeline(
            device,
            format,
            &camera_bgl,
            &origins_bgl,
            &water_paint.look,
        );
        let tint_pipeline = water::build_tint_pipeline(device, format);
        let (mesh_uw, water_uw) = build_uw_pipelines(
            device,
            format,
            (&lamp_shader, &mesh_layout),
            (&water_shader, &water_layout),
            &constants,
            water_paint,
        );

        Self {
            mesh_uw,
            water_uw,
            pipeline,
            pipeline_lighting,
            mesh_shader,
            mesh_layout,
            lamp_shader,
            lamp,
            dissolve: None,
            water_pipelines,
            water_shader,
            water_layout,
            drops_pipeline,
            water_paint,
            tint_pipeline,
            water_mean: crate::materials::mean_color("water")
                .map_or(glam::Vec3::ZERO, glam::Vec3::from),
            sky: crate::sky_pass::SkyPass::new(device, format, &camera_bgl),
            format,
            lighting_rebuild: None,
            frame_lighting: pipeline_lighting,
            pipeline_builds: 0,
            camera_buffer,
            camera_bind_group,
            texture_bind_group,
            figure_pipeline,
            far_pipeline,
            far_tree_pipelines,
            tree_pipelines,
            cover_pipelines,
            tree_models,
            trees_tried: None,
            figure_vertex_buffer,
            figure_capacity,
            props: Vec::new(),
            floor: crate::floor::FloorRenderer::new(device, format, &camera_bgl),
            eye: glam::Vec3::ZERO,
            look: glam::Vec3::NEG_Z,
            prop_tiles: Vec::new(),
            outline_pipeline,
            outline_vertex_buffer,
            outline_uniform_buffer,
            outline_bind_group,
            depth_view,
            depth_bgl,
            flow_tile,
            depth_bind_group,
            readable_depth: None,
            text: TextRenderer::new(device, queue, format),
            width,
            height,
            clear: None,
        }
    }

    /// Build the dissolve's pipeline (issue #492): from now on
    /// [`encode_scene`](Self::encode_scene) draws the nodes the arena lists
    /// as dissolving through it. Once; a second call does nothing.
    /// **The pipeline this frame's trees are drawn with** (issue #423): the
    /// resting one unless some node of `arena` stood late at its last
    /// `prepare`, in view or not. At rest a tree vertex costs what it did
    /// before the cover pass existed (`crate::render::TreePipelines`).
    pub(crate) fn tree_pipeline(&self, arena: &ChunkArena) -> &wgpu::RenderPipeline {
        // Where swaps dissolve no tree is swept: a tree stretched on one
        // frame is a jump, and what the sweep hides is a tree's height of
        // sky (issue #492).
        let late = arena.any_late() && self.dissolve.is_none();
        match &self.trees_tried {
            Some(tried) if !tried.drawn.haze_at_corners && !late => &tried.hazed_by_pixel,
            _ => self.tree_pipelines.for_frame(late),
        }
    }

    /// **Draw the trees as `drawn` says** (#365), in every frame in which no node stands
    /// late: how `--bench gate` holds another way beside the game's. `whole` are the models
    /// with every face handed over ([`crate::render::load_whole_tree_models`]), asked for
    /// once.
    pub fn draw_trees_as(
        &mut self,
        device: &wgpu::Device,
        drawn: TreesDrawn,
        whole: impl FnOnce() -> TreeModels,
    ) {
        let format = self.format;
        let tried = self.trees_tried.get_or_insert_with(|| TreesTried {
            drawn,
            whole: whole(),
            hazed_by_pixel: crate::render::build_tried_tree_pipeline(device, format),
        });
        tried.drawn = drawn;
    }

    /// The models this frame's trees are drawn with.
    fn models_drawn(&self) -> &TreeModels {
        match &self.trees_tried {
            Some(tried) if !tried.drawn.toward_the_eye => &tried.whole,
            _ => &self.tree_models,
        }
    }

    /// Whether [`tree_pipeline`](Self::tree_pipeline) is the one that
    /// sweeps a late node's trees: what a test asks.
    #[cfg(test)]
    pub(crate) fn sweeps_trees(&self, arena: &ChunkArena) -> bool {
        std::ptr::eq(self.tree_pipeline(arena), &self.tree_pipelines.late)
    }

    pub fn enable_dissolve(&mut self, device: &wgpu::Device) {
        if self.dissolve.is_some() {
            return;
        }
        // Waited for, so the two pipelines are built with one lighting.
        self.wait_for_lighting_rebuild();
        let (shader, layout) = crate::render::build_dissolve_shader_and_layout(device);
        let constants = mesh_pipeline_constants(&self.pipeline_lighting, self.width, self.height);
        let pipelines =
            DissolvePipelines::build(device, self.format, (&shader, &layout), &constants);
        self.dissolve = Some(Dissolve {
            shader,
            layout,
            pipelines,
            trees: crate::render::build_tree_dissolve_pipeline(device, self.format),
        });
    }

    /// Clear frames to `color` instead of the sky. For measurement only: the
    /// fog fades the land into the frame's haze colour, so a frame cleared to a colour
    /// the land never takes shows exactly where nothing was drawn
    /// (`--bench flight`'s holes).
    pub fn set_clear_color(&mut self, color: wgpu::Color) {
        self.clear = Some(color);
    }

    /// Draw into a depth buffer that can be read back from now on
    /// ([`readable_depth`](Self::readable_depth)): a measurement's
    /// (`Renderer::read_depth`, issue #492). The same format and size; only
    /// the texture's usage differs, and the game never asks for it.
    pub fn make_depth_readable(&mut self, device: &wgpu::Device) {
        let texture = crate::render::create_depth_texture(device, self.width, self.height, true);
        self.depth_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.readable_depth = Some(texture);
        self.rebind_depth(device);
    }

    /// Bind the current depth view for the water pass.
    fn rebind_depth(&mut self, device: &wgpu::Device) {
        self.depth_bind_group =
            water::depth_bind_group(device, &self.depth_bgl, &self.depth_view, &self.flow_tile);
    }

    /// The depth buffer's texture, if it was made readable.
    pub fn readable_depth(&self) -> Option<&wgpu::Texture> {
        self.readable_depth.as_ref()
    }

    /// Replace the item icons [`HotbarSlot::icon`] indexes into: one 16x16
    /// RGBA tile per entry, `None` where an item has no art.
    /// The plants to draw from now on: the blocks of every sapling in sight.
    pub fn set_props(&mut self, props: Vec<([i32; 3], &'static str)>) {
        self.props = props;
    }

    /// The pictures of what can lie on the floor, once per set of assets.
    pub fn set_floor_looks(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        looks: &crate::floor::FloorLooks,
    ) {
        self.floor.set_looks(device, queue, looks);
    }

    /// What lies on the floor from now on, at `time` seconds.
    pub fn set_floor(&mut self, items: Vec<crate::floor::FloorItem>, time: f64) {
        self.floor.set_items(items, time);
    }

    /// What the one who looks holds from now on, as a kind of the floor's looks;
    /// a torch is drawn in the hand, and nothing else is yet.
    pub fn set_held(&mut self, kind: Option<u16>) {
        self.floor.set_held(kind);
    }

    /// How many draws the last frame made of what lies on the floor, the torches
    /// that stand in the land and the one in the hand.
    pub fn floor_draws(&self) -> usize {
        self.floor.draws()
    }

    pub fn set_icons(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        icons: &[Option<Vec<u8>>],
    ) {
        self.text.set_icons(device, queue, icons);
    }

    /// Rebuild the depth buffer, and the mesh pipeline, for a new target
    /// size. The pipeline rebuild is synchronous (unlike
    /// [`set_lighting`](Self::set_lighting)'s background one): resizing
    /// already recreates the depth buffer on the spot, is a rare, deliberate
    /// action rather than a per-frame occurrence, and radial fog's ray
    /// direction depends on the viewport size (`viewport_width`/`height`/
    /// `aspect` in `mesh.wgsl`) -- drawing even one frame at the old size's
    /// constants against the new depth buffer would be a visible mismatch,
    /// not just stale lighting. Drops any in-flight *lighting* rebuild: it
    /// targeted the old viewport size and would stomp this one when it
    /// landed.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.width = width;
            self.height = height;
            self.depth_view = create_depth_view(device, width, height);
            if self.readable_depth.is_some() {
                self.make_depth_readable(device);
            } else {
                self.rebind_depth(device);
            }
            let constants = mesh_pipeline_constants(&self.pipeline_lighting, width, height);
            self.pipeline = build_mesh_pipeline_from_module(
                device,
                self.format,
                &self.mesh_shader,
                &self.mesh_layout,
                &constants,
            );
            self.lamp = build_mesh_pipeline_from_module(
                device,
                self.format,
                &self.lamp_shader,
                &self.mesh_layout,
                &constants,
            );
            if let Some(d) = &mut self.dissolve {
                d.pipelines = DissolvePipelines::build(
                    device,
                    self.format,
                    (&d.shader, &d.layout),
                    &constants,
                );
            }
            self.water_pipelines = water::build_water_pipelines(
                device,
                self.format,
                &self.water_shader,
                &self.water_layout,
                &water::pipeline_constants(&constants, self.water_paint),
                false,
            );
            self.rebuild_uw_pipelines(device, &constants);
            self.lighting_rebuild = None;
            self.pipeline_builds += 1;
        }
    }

    fn rebuild_uw_pipelines(&mut self, device: &wgpu::Device, constants: &[(&'static str, f64)]) {
        let (mesh_uw, water_uw) = build_uw_pipelines(
            device,
            self.format,
            (&self.lamp_shader, &self.mesh_layout),
            (&self.water_shader, &self.water_layout),
            constants,
            self.water_paint,
        );
        self.mesh_uw = mesh_uw;
        self.water_uw = water_uw;
    }

    /// Draw moving water with `look` from now on. The water's pipelines are
    /// built anew here and now, for milliseconds: for `--water-look` before
    /// the first frame, not for a frame in play.
    pub fn set_water_look(&mut self, device: &wgpu::Device, look: cubara_voxel::WaterLook) {
        if self.water_paint.look == look {
            return;
        }
        // Waited for: what is being built in the background has the old look
        // in it, and would land over the new.
        self.wait_for_lighting_rebuild();
        self.water_paint.look = look;
        let constants = mesh_pipeline_constants(&self.pipeline_lighting, self.width, self.height);
        self.water_pipelines = water::build_water_pipelines(
            device,
            self.format,
            &self.water_shader,
            &self.water_layout,
            &water::pipeline_constants(&constants, self.water_paint),
            false,
        );
        self.rebuild_uw_pipelines(device, &constants);
        self.drops_pipeline = crate::drops::build_pipeline(
            device,
            self.format,
            &camera_bind_group_layout(device),
            &origins_bind_group_layout(device),
            &look,
        );
    }

    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height as f32
    }

    /// Rebuild `mesh.wgsl`'s pipeline with `lighting`'s values, on a
    /// background thread, if they actually differ from what the current
    /// pipeline already has (the common per-frame case: [`set_camera`]
    /// calls this every frame with whatever `Lighting` the caller has, and
    /// most frames it hasn't changed since the last one -- the equality
    /// check makes that free rather than a rebuild).
    ///
    /// Lighting lives in `mesh.wgsl` as pipeline `override` constants, not a
    /// per-frame uniform read (`render.rs`'s `mesh_pipeline_constants`
    /// doc comment has the measurement this is built on), so changing it
    /// costs a pipeline rebuild rather than a buffer write. A rebuild is
    /// ~0.2-0.4 ms once Metal has compiled that exact override permutation
    /// before, but the *first* time a given permutation is ever used it is
    /// closer to 40 ms -- too slow to do on the frame that wants it,
    /// especially at the >1000 FPS this engine targets. Doing it on a
    /// background thread and swapping in once
    /// [`poll_lighting_rebuild`](Self::poll_lighting_rebuild) (called every
    /// frame from [`encode_scene`](Self::encode_scene)) finds it ready means
    /// the current frame, and every frame until the new one lands, keeps
    /// rendering with the old lighting rather than stalling for it --
    /// exactly the "spread over frames, smooth on-the-go updates" the
    /// project owner asked for instead of pre-building every value up front.
    ///
    /// A rebuild already in flight for the *same* value is left alone (the
    /// caller passes the value every frame; spawning a thread per frame
    /// would pile up dozens of identical compiles and keep dropping the one
    /// about to land). A rebuild in flight for a value that's since changed
    /// to a *different* one is superseded: replacing `lighting_rebuild`
    /// drops the old receiver, so that thread's eventual `send` finds no one
    /// listening and is silently discarded.
    pub fn set_lighting(&mut self, device: &wgpu::Device, lighting: Lighting) {
        let in_flight = self.lighting_rebuild.as_ref().map(|(l, _)| l);
        if !rebuild_needed(&self.pipeline_lighting, in_flight, &lighting) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.lighting_rebuild = Some((lighting, rx));
        self.pipeline_builds += 1;
        let device = device.clone();
        let format = self.format;
        let shader = self.mesh_shader.clone();
        let layout = self.mesh_layout.clone();
        let lamp_shader = self.lamp_shader.clone();
        let dissolve = self
            .dissolve
            .as_ref()
            .map(|d| (d.shader.clone(), d.layout.clone()));
        let (width, height) = (self.width, self.height);
        let water_shader = self.water_shader.clone();
        let water_layout = self.water_layout.clone();
        let water_paint = self.water_paint;
        std::thread::spawn(move || {
            let constants = mesh_pipeline_constants(&lighting, width, height);
            let mesh =
                build_mesh_pipeline_from_module(&device, format, &shader, &layout, &constants);
            let lamp =
                build_mesh_pipeline_from_module(&device, format, &lamp_shader, &layout, &constants);
            let water = water::build_water_pipelines(
                &device,
                format,
                &water_shader,
                &water_layout,
                &water::pipeline_constants(&constants, water_paint),
                false,
            );
            let (mesh_uw, water_uw) = build_uw_pipelines(
                &device,
                format,
                (&lamp_shader, &layout),
                (&water_shader, &water_layout),
                &constants,
                water_paint,
            );
            let dissolve = dissolve
                .map(|d| DissolvePipelines::build(&device, format, (&d.0, &d.1), &constants));
            let _ = tx.send(Rebuilt {
                lighting,
                mesh,
                lamp,
                water,
                mesh_uw,
                water_uw,
                dissolve,
            });
        });
    }

    /// Pick up a background [`set_lighting`](Self::set_lighting) rebuild if
    /// one has finished since the last call -- a non-blocking channel check,
    /// cheap enough to call every frame regardless of whether a rebuild is
    /// actually in flight. Called from [`encode_scene`](Self::encode_scene)
    /// so no caller needs to remember to do this themselves.
    fn poll_lighting_rebuild(&mut self) {
        let Some((_, rx)) = &self.lighting_rebuild else {
            return;
        };
        match rx.try_recv() {
            Ok(rebuilt) => {
                self.land(rebuilt);
                self.lighting_rebuild = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.lighting_rebuild = None;
            }
        }
    }

    /// Whether the mesh pipeline drawing now is the one the last
    /// [`set_lighting`](Self::set_lighting) asked for: no rebuild is still
    /// being built in the background.
    pub fn lighting_landed(&self) -> bool {
        self.lighting_rebuild.is_none()
    }

    /// How many sets of lit pipelines this renderer has built, or started to
    /// build, since it was made.
    pub fn pipeline_builds(&self) -> u32 {
        self.pipeline_builds
    }

    /// Block until an in-flight [`set_lighting`](Self::set_lighting) rebuild
    /// lands, for a caller that draws exactly one measured/captured frame
    /// and cannot tolerate the window's usual "stale lighting for a frame or
    /// two while the rebuild finishes in the background" -- `--bench` and
    /// `--screenshot` both call this right after `set_camera` and before
    /// their one draw. A no-op when nothing is in flight (the pipeline
    /// already matches, the overwhelmingly common case once a scene's first
    /// frame has built its real pipeline).
    pub fn wait_for_lighting_rebuild(&mut self) {
        let Some((_, rx)) = self.lighting_rebuild.take() else {
            return;
        };
        if let Ok(rebuilt) = rx.recv() {
            self.land(rebuilt);
        }
    }

    /// Draw the clouds the next frame shows at once and at exactly its moment:
    /// for a picture that stands alone. A window draws them a little every
    /// frame.
    pub fn finish_clouds(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.sky.finish(device, queue);
    }

    /// The finished sky's map that shows stays for a frame at `hour`.
    #[cfg(test)]
    pub(crate) fn hold_the_sky(&mut self, hour: f32) {
        self.sky.hold(hour);
    }

    /// Swap a finished lighting rebuild in: every pipeline at once, so the
    /// nodes of a dissolving swap are never lit by another lighting than
    /// their neighbours, nor the water by another than its shore.
    fn land(&mut self, rebuilt: Rebuilt) {
        self.pipeline = rebuilt.mesh;
        self.lamp = rebuilt.lamp;
        self.water_pipelines = rebuilt.water;
        self.mesh_uw = rebuilt.mesh_uw;
        self.water_uw = rebuilt.water_uw;
        self.pipeline_lighting = rebuilt.lighting;
        if let (Some(d), Some(pipelines)) = (&mut self.dissolve, rebuilt.dissolve) {
            d.pipelines = pipelines;
        }
    }

    /// Upload the view-projection matrix, the eye position, and the figure/
    /// outline lighting this frame draws with (`figure.wgsl`'s own uniform
    /// read -- unaffected by `mesh.wgsl`'s move to overrides), and kick off
    /// a mesh pipeline rebuild via [`set_lighting`](Self::set_lighting) if
    /// `lighting` has actually changed. `eye` is a separate parameter rather
    /// than derived from `view_proj` (which is possible but a needless round
    /// trip through a matrix inverse) since every caller already knows where
    /// its camera is.
    ///
    /// Both are relative to `anchor`, the render anchor (issue #379,
    /// [`crate::anchor`]): `view_proj` built from `eye - anchor`
    /// ([`crate::CameraPose::view_proj`]) and `eye` that same difference
    /// ([`crate::anchor::relative_eye`]). The anchor goes into the uniform
    /// for the height haze; nothing is cached here -- the frame hands the
    /// anchor it draws against to [`encode_scene`](Self::encode_scene)
    /// explicitly ([`SceneFrame::anchor`]).
    #[allow(clippy::too_many_arguments)]
    pub fn set_camera(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view_proj: Mat4,
        eye: glam::Vec3,
        anchor: Anchor,
        lighting: Lighting,
        bands: Option<(crate::late::LateBands, [glam::Vec3; 4])>,
    ) {
        let mut uniform = FrameUniform::new(view_proj, eye, anchor, lighting)
            .with_water_share(crate::sky::water_share(&lighting, self.water_mean));
        if let Some((bands, eyes)) = bands {
            uniform = uniform.with_morph(&bands, eyes);
        }
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        self.frame_lighting = lighting;
        self.eye = eye;
        // A view that draws in perspective has it in its last row: how far a
        // thing is before the eye, which is what `w` is there.
        self.look = view_proj.row(3).truncate().normalize_or(self.look);
        let height = eye.y + anchor[1] as f32;
        self.sky.set(height, lighting.fog_end, lighting.heavens);
        self.set_lighting(device, lighting);
    }

    /// After [`set_camera`](Self::set_camera), for a frame whose edge fog is
    /// moving (issue #491, [`crate::render::FogReach`]): fog this frame from
    /// `range` (start, end) instead of `lighting`'s own, which stays what
    /// the mesh pipeline is built for. Only the uniform's fog is written --
    /// no pipeline is rebuilt, so the range can change every frame -- and it
    /// is flagged, so `mesh.wgsl`'s vertex stage carries this fog where its
    /// fragment stage has the pipeline's.
    pub fn set_moving_fog(&mut self, queue: &wgpu::Queue, range: (f32, f32)) {
        queue.write_buffer(
            &self.camera_buffer,
            FrameUniform::FOG_OFFSET,
            bytemuck::bytes_of(&FrameUniform::moving_fog(range)),
        );
        self.sky.set_fog_end(range.1);
    }

    /// The colour of the water's haze for an eye `depth` blocks under the
    /// surface, at this frame's hour: the daylight colour, taken down as the
    /// hour takes down a face that looks up, or the sea would glow at night.
    fn water_colour(&self, depth: f32) -> glam::Vec3 {
        water::haze_colour(depth) * crate::sky::Sky::over_daylight(&self.frame_lighting)
    }

    /// Every late node's cover (`cover.wgsl`), or nothing -- not even the
    /// state changes -- at rest.
    fn encode_late_covers(&self, pass: &mut wgpu::RenderPass<'_>, arena: &ChunkArena) {
        if arena.late_covers() == 0 {
            return;
        }
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        pass.set_bind_group(1, arena.origins_bind_group(), &[]);
        pass.set_bind_group(2, &self.texture_bind_group, &[]);
        // The same draws three times over: the raised faces, then the walls
        // across x, then those across z.
        for pipeline in &self.cover_pipelines {
            pass.set_pipeline(pipeline);
            arena.encode_late_covers(pass);
        }
    }

    /// Encode one frame: the world, then an optional screen-space text overlay.
    ///
    /// **This is the only place a scene render pass is begun.** A caller that wants
    /// something drawn in the world adds it here, where every caller gets it — that
    /// is the whole point of the rule.
    pub fn encode_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        frame: SceneFrame<'_>,
    ) -> Encoded {
        let mut encoded = Encoded::default();
        // Non-blocking: picks up a set_lighting rebuild if one finished
        // since last frame, otherwise costs one channel check and returns.
        self.poll_lighting_rebuild();
        // An eye in water has the water's colour in the frame's uniform, and
        // sees no sky.
        let in_water = frame.water.as_ref().is_some_and(|w| w.view.under_water);
        // The frame's time begins with the first of its passes: what is drawn of
        // the sky's maps if any is, else the main one.
        let mut begin = frame
            .gpu_timestamps
            .as_ref()
            .map(|ts| wgpu::ComputePassTimestampWrites {
                query_set: ts.query_set,
                beginning_of_pass_write_index: Some(ts.begin),
                end_of_pass_write_index: None,
            });
        (encoded.cloud_tiles, encoded.sky_strips) = self.sky.prepare(
            device,
            queue,
            encoder,
            &self.camera_bind_group,
            !in_water,
            &mut begin,
        );
        let begun = begin.is_none();

        let SceneFrame {
            arena,
            draw_count,
            anchor,
            selected_block,
            cracking,
            players,
            far,
            far_trees,
            trees,
            overlay,
            hotbar,
            panel,
            health,
            breath,
            water,
            crosshair,
            gpu_timestamps,
        } = frame;
        // Everything this pass draws is relative to one anchor (issue #379):
        // the arena's origins, the far terrain's records, the tree boxes and
        // what is built below. The arena is the one the vertices index, so
        // it had better be the frame's.
        debug_assert_eq!(
            arena.anchor(),
            anchor,
            "the arena was rebased to a different anchor than the frame draws with"
        );
        if let Some(far) = far {
            debug_assert_eq!(
                far.anchor(),
                anchor,
                "the far terrain was rebased to a different anchor than the frame draws with"
            );
        }

        // Build this frame's figures and upload them. Done before the pass so
        // the write is ordered against the draw that reads it. Placed
        // against the frame's anchor (issue #379), like every other position
        // this pass draws.
        let mut figure_vertices: Vec<crate::figure::FigureVertex> =
            Vec::with_capacity(players.len() * crate::figure::VERTICES_PER_FIGURE);
        for &view in players {
            crate::figure::figure_vertices(view, anchor, &mut figure_vertices);
        }
        // Cracks share the figures' buffer and draw: both are coloured,
        // depth-tested triangles built on the CPU. The block is handed over
        // already anchor-relative (an exact integer subtraction), so the
        // crack builder stays a pure function of a block.
        if let Some((block, progress)) = cracking {
            crate::crack::crack_vertices(
                anchor::block_offset(block, anchor),
                progress,
                &mut figure_vertices,
            );
        }
        // Plants stand in the same buffer.
        for &(block, picture) in &self.props {
            // Each kind's picture is read once, when the first of it is seen.
            let tiles = &mut self.prop_tiles;
            let kind = tiles.iter().position(|&(name, _)| name == picture);
            let kind = kind.unwrap_or_else(|| {
                let tile = crate::materials::load_icon(picture).unwrap_or_default();
                tiles.push((picture, tile));
                tiles.len() - 1
            });
            let tile = &tiles[kind].1;
            if tile.len() == 16 * 16 * 4 {
                crate::props::prop_vertices(
                    tile,
                    anchor::block_offset(block, anchor),
                    &mut figure_vertices,
                );
            }
        }
        if figure_vertices.len() > self.figure_capacity {
            // More people came into view than the buffer holds. Grown rather
            // than clamped: silently dropping the last player to arrive is a
            // bug that only shows up in a crowd, which is the worst place to
            // find one.
            self.figure_capacity = figure_vertices.len().next_power_of_two();
            self.figure_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("figure-vertices"),
                size: (self.figure_capacity * 6 * std::mem::size_of::<f32>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let figure_vertices_count = figure_vertices.len();
        if figure_vertices_count > 0 {
            queue.write_buffer(
                &self.figure_vertex_buffer,
                0,
                bytemuck::cast_slice(&figure_vertices),
            );
        }

        let from = (self.eye, self.look);
        let torches = arena.torches_in_sight();
        self.floor.prepare(device, queue, anchor, from, torches);

        if let Some(block) = selected_block {
            let whole = [[0.0; 3], [1.0; 3]];
            queue.write_buffer(
                &self.outline_uniform_buffer,
                0,
                bytemuck::bytes_of(&OutlineUniform::new(
                    block,
                    arena.torch_box(block).unwrap_or(whole),
                    anchor,
                    crate::sky::outline_colour(&self.frame_lighting),
                )),
            );
        }
        // What the frame's water asks of the uniform (issue #341), over what
        // `set_camera` wrote: where the water turns opaque toward the far
        // terrain, how far the water that runs has run, and, with the eye in
        // water, the haze of water in place of the air's. Fields the vertex
        // stages read, so the eye can cross the surface on any frame with no
        // pipeline rebuilt (decision 5).
        if let Some(w) = &water {
            debug_assert_eq!(
                w.arena.anchor(),
                anchor,
                "the water was rebased to a different anchor than the frame draws with"
            );
            queue.write_buffer(
                &self.camera_buffer,
                FrameUniform::WATER_OFFSET,
                bytemuck::bytes_of(&water::frame_uniform(&w.view)),
            );
            if w.view.under_water {
                queue.write_buffer(
                    &self.camera_buffer,
                    FrameUniform::HAZE_OFFSET,
                    bytemuck::bytes_of(&water::under_water_uniform()),
                );
                // The colour everything fades into, read from the uniform by
                // every pass (the sky is the clear colour, below).
                let [r, g, b] = self.water_colour(w.view.depth).to_array();
                queue.write_buffer(
                    &self.camera_buffer,
                    FrameUniform::FOG_COLOR_OFFSET,
                    bytemuck::bytes_of(&[r, g, b, 0.0f32]),
                );
            }
        }
        // Whether the eye is in water, decided once here: it picks the
        // pipelines of the whole frame (the per-fragment haze, `mesh_uw`
        // and its kin), the colour the frame clears to, and the tint. No
        // draw asks it again, and a frame with the eye in air takes the
        // pipelines it always did.
        let in_water = water.is_some_and(|w| w.view.under_water);
        let clear = match &water {
            Some(w) if in_water => {
                let [r, g, b] = self.water_colour(w.view.depth).to_array();
                wgpu::Color {
                    r: r as f64,
                    g: g as f64,
                    b: b as f64,
                    a: 1.0,
                }
            }
            _ => self.clear.unwrap_or_else(|| {
                let [r, g, b] = self.frame_lighting.fog_color.to_array();
                wgpu::Color {
                    r: r as f64,
                    g: g as f64,
                    b: b as f64,
                    a: 1.0,
                }
            }),
        };
        encoded.under_water_pipelines = in_water;
        {
            // Pass-scoped, not the encoder-level `write_timestamp` pair this
            // used before: on Metal, wgpu-hal's encoder-level timestamps both
            // sample "at stage boundaries" through a shared blit encoder and
            // come back identical, reading as a permanent 0ms GPU pass. The
            // pass-scoped form is what wgpu-hal actually maps to each
            // backend's real per-pass timing primitive (Metal's
            // `sample_buffer_attachments`, Vulkan/DX12's pass timestamps),
            // and it is also a more honest description of what's being
            // measured -- the pass, not whatever the encoder happened to be
            // doing around it. Needs only the base `TIMESTAMP_QUERY` --
            // setting this descriptor field is a different wgpu-core path
            // than the encoder-level form's `_INSIDE_ENCODERS` tier, or the
            // imperative in-pass `RenderPass::write_timestamp`'s
            // `_INSIDE_PASSES` tier (neither of which this uses).
            //
            // A frame with water in view ends in a second pass (below), so
            // the end write moves to it, as the begin write has moved to the
            // sky's own passes if there were any: the span covers the frame.
            let water_pass = in_water || water.is_some_and(|w| w.arena.drawn_indices() > 0);
            let timestamp_writes = gpu_timestamps
                .as_ref()
                .map(|ts| wgpu::RenderPassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: (!begun).then_some(ts.begin),
                    end_of_pass_write_index: (!water_pass).then_some(ts.end),
                })
                // With both elsewhere this pass has no write of its own to ask.
                .filter(|_| !(begun && water_pass));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(crate::render::DEPTH_CLEAR as f32),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // The voxel nodes, when the frame draws any: with none (the
            // gate's flight eye draws only the far terrain) the pipeline and
            // its three bind groups would be state changes for no draw, which
            // the trees' block below measured as CPU/frame (#477). Every
            // block after this binds its own pipeline and groups.
            //
            // "Any" counts the nodes a swap is dissolving (issue #492), which
            // `draw_count` does not: `prepare` lists them after the others,
            // and their pipeline reads these three groups too -- so a frame
            // whose only nodes in view are dissolving binds them all the
            // same.
            let dissolving = arena.dissolving_draws();
            let lamps = arena.lamp_draws();
            if draw_count > 0 || dissolving > 0 || lamps > 0 {
                pass.set_pipeline(if in_water {
                    &self.mesh_uw
                } else {
                    &self.pipeline
                });
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_bind_group(1, arena.origins_bind_group(), &[]);
                pass.set_bind_group(2, &self.texture_bind_group, &[]);
                arena.encode(&mut pass, draw_count);
                encoded.voxels = true;
                // The nodes a lamp lights (`docs/LIGHT.md` §6.4), through
                // the lamp's pipeline: the same vertices and the same three
                // groups, with the lamp's light in each corner's. No
                // state change, and no draw, on a frame with no lamp in
                // view. Under water the pipeline bound already is the
                // lamp's (`mesh_uw`).
                if lamps > 0 {
                    if !in_water {
                        pass.set_pipeline(&self.lamp);
                    }
                    arena.encode_lamps(&mut pass);
                    encoded.lamps = lamps;
                }
                // The nodes of a swap that dissolves (issue #492), after
                // every other node: the same vertices through
                // `dissolve.wgsl`, which draws a fragment where the pixel
                // picks its node. No state change, and no draw, on a frame
                // in which nothing dissolves.
                if dissolving > 0 {
                    // Without the pipeline (nobody asked this renderer to
                    // dissolve) they are drawn as every other node is: whole.
                    debug_assert!(self.dissolve.is_some(), "a cover with no dissolve pipeline");
                    if let Some(d) = &self.dissolve {
                        pass.set_pipeline(if in_water {
                            &d.pipelines.picked_uw
                        } else {
                            &d.pipelines.picked
                        });
                        pass.set_bind_group(3, arena.covers_bind_group(), &[]);
                    }
                    arena.encode_dissolving(&mut pass);
                    encoded.dissolving = dissolving;
                }
            }

            // The cover pass (issue #423): the top faces of every node drawn
            // late, raised toward the highest column under each and walled,
            // so a late split never shows sky where the finished frame has
            // land. Under the dissolve it comes after everything opaque,
            // below.
            let dissolves = self.dissolve.is_some();
            if !dissolves {
                self.encode_late_covers(&mut pass, arena);
            }

            // Trees beyond the first ring (issue #332, R2): the same
            // camera/texture bind groups, one instanced draw per model with
            // something to draw -- "one draw per model" (decision 2), so an
            // empty model draws zero times rather than once with zero
            // instances.
            //
            // The pipeline/bind-group *state changes* themselves are gated
            // the same way: with nothing in frustum to draw (the common case
            // away from any coarse node, e.g. the flight eye, which has no
            // voxel nodes and so no trees), this must cost nothing beyond
            // the `is_some()` checks below -- not a pipeline bind and two
            // bind-group binds for zero draws. Measured: the state changes
            // alone cost CPU/frame even with zero instances, which is
            // exactly the fixed cost this skips.
            if let Some(trees) =
                trees.filter(|t| t.oak.is_some() || t.silhouette.is_some() || t.standin.is_some())
            {
                // An instance is relative to its node and indexes the
                // arena's origins (issue #379 decision 2), so the tree
                // arena's culling boxes must be against the same anchor as
                // the origins it draws through.
                debug_assert_eq!(
                    trees.anchor, anchor,
                    "the tree arena was rebased to a different anchor than the frame draws with"
                );
                // At rest the pipeline that reads nothing of lateness; the
                // one that sweeps a late node's trees only while some node
                // stands late (issue #423), in view or not.
                // While a swap dissolves, the one that draws a tree at the
                // pixels that pick its node (issue #492).
                match self.dissolve.as_ref().filter(|_| dissolving > 0) {
                    Some(d) => {
                        pass.set_pipeline(&d.trees);
                        pass.set_bind_group(3, arena.covers_bind_group(), &[]);
                    }
                    None => pass.set_pipeline(self.tree_pipeline(arena)),
                }
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                // The arena's origins: this is where an instance's node is.
                pass.set_bind_group(1, arena.origins_bind_group(), &[]);
                pass.set_bind_group(2, &self.texture_bind_group, &[]);
                // The stand-in's last, through its own origins
                // (`TreeArena::set_standin`): the same models and shader,
                // so the same pixels as the nodes' own trees (#459).
                let standin = trees
                    .standin
                    .map(|s| (s.model, Some(s.instances), s.origins));
                for (kind, drawn, origins) in [
                    (TreeModel::Oak, trees.oak, None::<&wgpu::BindGroup>),
                    (TreeModel::Silhouette, trees.silhouette, None),
                ]
                .into_iter()
                .chain(standin.map(|(kind, drawn, origins)| (kind, drawn, Some(origins))))
                {
                    let Some((instances, ranges)) = drawn else {
                        continue;
                    };
                    if let Some(origins) = origins {
                        // The stand-in has no slot in the arena, so no cover.
                        if dissolves {
                            pass.set_pipeline(self.tree_pipeline(arena));
                        }
                        pass.set_bind_group(1, origins, &[]);
                    }
                    let models = self.models_drawn().of(kind);
                    debug_assert_eq!(
                        ranges.len(),
                        models.len(),
                        "the tree arena's heights are not the models' heights"
                    );
                    let stride = std::mem::size_of::<crate::trees::TreeInstance>() as u64;
                    for (model, range) in models.iter().zip(ranges) {
                        if range.is_empty() {
                            continue;
                        }
                        pass.set_vertex_buffer(0, model.vertex_buffer.slice(..));
                        // This height's instances, as a slice of the
                        // buffer rather than a first instance: a base
                        // instance is not on every backend's direct draw.
                        pass.set_vertex_buffer(
                            1,
                            instances.slice(range.start as u64 * stride..range.end as u64 * stride),
                        );
                        pass.set_index_buffer(
                            model.index_buffer.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.draw_indexed(0..model.index_count, 0, 0..range.len() as u32);
                        encoded.tree_triangles += model.index_count / 3 * range.len() as u32;
                    }
                }
            }

            // The trees on the far terrain (issue #433 item 1), before the
            // far terrain they stand on: a tree's pixels are then the far
            // terrain's that need not be shaded.
            if let Some(far_trees) = far_trees.filter(|t| t.handed() > 0) {
                debug_assert_eq!(
                    far_trees.anchor(),
                    anchor,
                    "the far trees were made relative to another anchor than the frame draws with"
                );
                let corners = usize::from(far_trees.drawn().corners);
                pass.set_pipeline(&self.far_tree_pipelines[corners]);
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                far_trees.encode(&mut pass);
                encoded.far_trees = far_trees.handed() as u32;
            }

            // The far terrain, after the voxels: where both could draw, the
            // depth test and the hole leave it to them.
            if let Some(far) = far.filter(|f| f.drawn() > 0) {
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_pipeline(&self.far_pipeline);
                far.encode(&mut pass);
            }

            // The cover pass where swaps dissolve (issue #492): behind
            // everything drawn at its own depth, so it shows against the
            // sky alone. Raised ground in front of land would be the one
            // thing left that jumps.
            if dissolves && arena.late_covers() > 0 {
                let (w, h) = (self.width as f32, self.height as f32);
                pass.set_viewport(0.0, 0.0, w, h, 0.0, crate::dissolve::PUSH_BACK);
                self.encode_late_covers(&mut pass, arena);
                pass.set_viewport(0.0, 0.0, w, h, 0.0, 1.0);
            }

            // Other players, same pass so a figure behind a hill is behind it.
            if figure_vertices_count > 0 {
                pass.set_pipeline(&self.figure_pipeline);
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_vertex_buffer(0, self.figure_vertex_buffer.slice(..));
                pass.draw(0..figure_vertices_count as u32, 0..1);
            }

            // What lies on the floor, depth-tested like the figures.
            self.floor.encode(&mut pass, &self.camera_bind_group);

            // The drops that jump up where water falls, before the water, like
            // all that is opaque.
            if let Some(w) = water.filter(|w| w.view.drops) {
                let with = (&self.drops_pipeline, &self.camera_bind_group);
                let each = self.water_paint.look.drops;
                encoded.splashes = w.arena.encode_drops(&mut pass, with, self.eye, each);
            }

            // What stands in the sky, after everything opaque: only pixels
            // nothing was drawn in are shaded. None for an eye in water,
            // whose sky is the water's haze, nor for a measurement that asked
            // for a colour nothing else draws.
            if !in_water && self.clear.is_none() {
                encoded.sky = self.sky.encode(&mut pass, &self.camera_bind_group);
            }

            // The selected-block outline, same pass so it's depth-tested
            // against the geometry just drawn (issue #52).
            if selected_block.is_some() {
                pass.set_pipeline(&self.outline_pipeline);
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_bind_group(1, &self.outline_bind_group, &[]);
                pass.set_vertex_buffer(0, self.outline_vertex_buffer.slice(..));
                pass.draw(0..OUTLINE_CUBE_EDGES.len() as u32, 0..1);
            }

            drop(pass);
            // The voxel water (issue #341), after everything that writes
            // depth, in a pass of its own: it reads the scene's depth to
            // know how far the view runs through the water (`water.wgsl`),
            // so the depth is attached read-only and bound as a texture.
            // Every node's water in one direct draw, and the sides of what
            // runs in another after it (`water.rs`), blended over what is
            // behind them and hidden by what is in front. They write no
            // depth themselves and are not sorted by distance (decision 3).
            // A frame with no water in view has no such pass: nothing is
            // bound, loaded or stored for it.
            if water_pass {
                let timestamp_writes =
                    gpu_timestamps
                        .as_ref()
                        .map(|ts| wgpu::RenderPassTimestampWrites {
                            query_set: ts.query_set,
                            beginning_of_pass_write_index: None,
                            end_of_pass_write_index: Some(ts.end),
                        });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("water-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    timestamp_writes,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if let Some(w) = water.filter(|w| w.arena.drawn_indices() > 0) {
                    pass.set_bind_group(0, &self.camera_bind_group, &[]);
                    pass.set_bind_group(1, w.arena.origins_bind_group(), &[]);
                    pass.set_bind_group(2, &self.texture_bind_group, &[]);
                    pass.set_bind_group(3, &self.depth_bind_group, &[]);
                    let pipelines = if in_water {
                        &self.water_uw
                    } else {
                        &self.water_pipelines
                    };
                    w.arena.encode(&mut pass, pipelines.each_ref());
                    encoded.water = true;
                }
                // The tint of water over everything, last, while the eye is
                // in it (decision 5): one draw, and none on any other frame.
                if in_water {
                    pass.set_pipeline(&self.tint_pipeline);
                    // The tint takes the hour as the haze under it does, or
                    // the sea glows at night. In the default light this is
                    // `UNDER_WATER_TINT` to the bit.
                    let over = crate::sky::Sky::over_daylight(&self.frame_lighting);
                    pass.set_blend_constant(water::tint_blend_constant(over));
                    pass.draw(0..3, 0..1);
                    encoded.tint = true;
                }
            }
        }

        // Overlay: a second pass over the same colour target (loaded, no depth).
        // Text and hotbar share it -- both are screen-space quads out of the
        // same vertex buffer, so drawing the HUD costs no extra pass.
        if overlay.is_none()
            && hotbar.is_none()
            && panel.is_none()
            && health.is_none()
            && breath.is_none()
            && !crosshair
        {
            return encoded;
        }
        if crosshair {
            self.queue_crosshair();
        }
        if let Some(text) = overlay {
            // At the HUD's scale on this screen (issue #394): today's size
            // wherever the HUD fits.
            let ui = self.hud(crate::ui::HOTBAR_SLOTS).scale;
            let scale = ui.text(crate::ui::design::OVERLAY_TEXT);
            let (at, shadow) = (
                ui.px(crate::ui::design::OVERLAY_AT),
                ui.px(crate::ui::design::SHADOW).max(1.0),
            );
            // Shadow first (dark, offset), then the white text on top.
            self.text
                .queue(text, at + shadow, at + shadow, scale, [0.0, 0.0, 0.0]);
            self.text.queue(text, at, at, scale, [1.0, 1.0, 1.0]);
        }
        if let Some(health) = health {
            self.queue_hearts(health);
        }
        if let Some(breath) = breath {
            self.queue_bubbles(breath);
        }
        if let Some(hotbar) = hotbar {
            self.queue_hotbar(hotbar);
        }
        // After the hotbar: the screen covers it, and the overlay pass has no
        // depth to sort with, so order is the only thing deciding what is on top.
        if let Some(panel) = panel {
            self.queue_panel(panel);
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.text
            .flush(queue, &mut pass, self.width as f32, self.height as f32);
        encoded
    }

    /// Draw the inventory screen from the same layout `hit` tests against.
    fn queue_panel(&mut self, view: PanelView<'_>) {
        const DIM: [f32; 3] = [0.02, 0.02, 0.03];
        const BACK: [f32; 3] = [0.13, 0.13, 0.16];
        const WELL: [f32; 3] = [0.24, 0.24, 0.27];
        const RESULT: [f32; 3] = [0.32, 0.29, 0.20];
        const PAD: f32 = 6.0;

        // A dimmed sheet over the world, so the screen reads as modal even
        // though the sim keeps running behind it. Alpha, not an opaque
        // rectangle: hiding the world entirely reads as a scene change rather
        // than a menu, and you lose the sense of where you were standing.
        self.text
            .queue_rect_alpha(0.0, 0.0, self.width as f32, self.height as f32, DIM, 0.72);
        let p = view.panel;
        self.text.queue_rect(p.x, p.y, p.width, p.height, BACK);

        for (slot, content) in p.slots().iter().zip(view.contents) {
            let well = if slot.kind == PanelSlotKind::Result {
                RESULT
            } else {
                WELL
            };
            self.text
                .queue_rect(slot.x, slot.y, slot.size, slot.size, well);
            if let Some(item) = content {
                // At the panel's own scale (`crate::panel::InventoryPanel`:
                // today's wherever it fits).
                self.queue_item(slot.x, slot.y, slot.size, p.scale.px(PAD), *item, p.scale);
            }
        }

        // The cursor's stack last, so it is above everything -- it is the thing
        // being moved, and it has to be visible over whatever it is moved onto.
        if let Some(held) = view.held {
            let (cx, cy) = view.cursor;
            let s = p.slot_size();
            self.queue_item(
                cx - s * 0.5,
                cy - s * 0.5,
                s,
                p.scale.px(PAD),
                held,
                p.scale,
            );
        }

        if let Some(gauges) = view.gauges {
            self.queue_gauges(p, gauges);
        }

        if let Some(label) = view.tooltip {
            self.queue_tooltip(p, label, view.cursor);
        }
    }

    /// A flame meter beside the fuel slot and an arrow from the input to the
    /// output that fills as the item smelts.
    ///
    /// Without them a furnace that is working looks exactly like one that is
    /// not until an ingot appears -- which in play read as "the furnace does not
    /// work". Placed by the layout, from its own slots at its scale
    /// ([`InventoryPanel::furnace_gauges`]), so they move and shrink with it.
    fn queue_gauges(&mut self, p: &InventoryPanel, g: FurnaceGauges) {
        const TRACK: [f32; 3] = [0.08, 0.08, 0.10];
        const FLAME: [f32; 3] = [0.98, 0.55, 0.12];
        const ARROW: [f32; 3] = [0.92, 0.92, 0.92];
        let Some(r) = p.furnace_gauges() else {
            return;
        };

        // Flame: a vertical bar left of the fuel slot, draining downward.
        let [fx, fy, fw, fh] = r.flame;
        self.text.queue_rect(fx, fy, fw, fh, TRACK);
        let lit = fh * g.burn.clamp(0.0, 1.0);
        self.text.queue_rect(fx, fy + fh - lit, fw, lit, FLAME);

        // Arrow: a horizontal bar from the input column to the output slot.
        let [ax, ay, aw, ah] = r.arrow;
        self.text.queue_rect(ax, ay, aw, ah, TRACK);
        self.text
            .queue_rect(ax, ay, aw * g.progress.clamp(0.0, 1.0), ah, ARROW);
    }

    /// An item's name in a dark box just above and right of the cursor, kept
    /// on screen at the edges: placed by the layout, at its scale
    /// ([`InventoryPanel::tooltip`]).
    fn queue_tooltip(&mut self, p: &InventoryPanel, label: &str, cursor: (f32, f32)) {
        const BACK: [f32; 3] = [0.05, 0.04, 0.08];
        const EDGE: [f32; 3] = [0.30, 0.20, 0.50];
        let t = p.tooltip(label, cursor, self.width, font::GLYPH as f32);
        let [x, y, w, h] = t.rect;
        self.text
            .queue_rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, EDGE);
        self.text.queue_rect_alpha(x, y, w, h, BACK, 0.94);
        self.text.queue(
            label,
            t.text_at.0,
            t.text_at.1,
            t.text_scale,
            [1.0, 1.0, 1.0],
        );
    }

    /// A small plus at the centre of the screen: where a click lands.
    ///
    /// White with a dark rim, so it reads against sky and against snow-pale
    /// stone alike; the overlay pass has no blend mode that would invert what
    /// is behind it, and adding one for four rectangles is not worth a second
    /// 2D path.
    fn queue_crosshair(&mut self) {
        const RIM: [f32; 3] = [0.05, 0.05, 0.06];
        const MARK: [f32; 3] = [0.95, 0.95, 0.95];
        // Whole pixels, so a 2 px line is 2 px and not a blurred 3.
        let hud = self.hud(crate::ui::HOTBAR_SLOTS);
        let ((cx, cy), arm, thick) = (hud.centre, hud.arm, hud.thick);
        // An odd line (one pixel, at the smallest scale) starts on a pixel
        // too, not half way into one.
        let (lx, ly) = ((cx - thick * 0.5).round(), (cy - thick * 0.5).round());
        for (color, grow) in [(RIM, 1.0), (MARK, 0.0)] {
            self.text.queue_rect(
                cx - arm - grow,
                ly - grow,
                arm * 2.0 + grow * 2.0,
                thick + grow * 2.0,
                color,
            );
            self.text.queue_rect(
                lx - grow,
                cy - arm - grow,
                thick + grow * 2.0,
                arm * 2.0 + grow * 2.0,
                color,
            );
        }
    }

    /// The HUD on this target with a hotbar of `slots`
    /// ([`crate::ui::HudLayout::of`]): today's sizes wherever they fit,
    /// smaller on a screen too small for them (issue #394).
    fn hud(&self, slots: usize) -> crate::ui::HudLayout {
        crate::ui::HudLayout::of(self.width, self.height, slots)
    }

    /// One item swatch plus its count, inside a slot of `size` at (`x`, `y`).
    /// Shared by the hotbar and the screen so the two cannot drift apart.
    fn queue_item(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        pad: f32,
        item: HotbarSlot,
        ui: crate::ui::UiScale,
    ) {
        let inner = size - pad * 2.0;
        let drawn = item
            .icon
            .is_some_and(|i| self.text.queue_icon(i, x + pad, y + pad, inner, inner));
        if !drawn {
            self.text
                .queue_rect(x + pad, y + pad, inner, inner, item.color);
        }
        // Counts of 1 are noise -- a slot with one thing in it is already
        // visibly a slot with something in it.
        if item.count > 1 {
            let scale = ui.text(crate::ui::design::COUNT_TEXT);
            let inset = ui.px(crate::ui::design::COUNT_INSET);
            let label = item.count.to_string();
            let w = label.len() as f32 * font::GLYPH as f32 * scale;
            let tx = x + size - w - inset;
            let ty = y + size - font::GLYPH as f32 * scale - inset;
            self.text
                .queue(&label, tx + 1.0, ty + 1.0, scale, [0.0, 0.0, 0.0]);
            self.text.queue(&label, tx, ty, scale, [1.0, 1.0, 1.0]);
        }
    }

    /// Hearts, in a row just above the hotbar.
    ///
    /// **Two points per heart**, so odd health draws a half. The half is drawn
    /// as a narrower filled quad over the empty one rather than as its own
    /// shape: the font/quad overlay has no sprites, and half a heart is exactly
    /// half a heart's width of fill.
    ///
    /// Left-aligned with the hotbar rather than centred, because a row that
    /// grows and shrinks from its centre makes it hard to read at a glance how
    /// many are missing.
    fn queue_hearts(&mut self, view: HealthView) {
        const EMPTY: [f32; 3] = [0.18, 0.06, 0.08];
        const FULL: [f32; 3] = [0.86, 0.16, 0.22];
        const BORDER: [f32; 3] = [0.06, 0.02, 0.03];
        const PER_HEART: u8 = 2;

        if view.max_points == 0 {
            return;
        }
        let hearts = view.max_points.div_ceil(PER_HEART) as usize;
        // Aligned with the hotbar's left edge, and sitting above it: one
        // layout for both (`crate::ui::HudLayout`), where the hearts kept a
        // copy of the hotbar's width before.
        let hud = self.hud(crate::ui::HOTBAR_SLOTS);
        let (x0, y, heart, gap) = (hud.hearts_x, hud.hearts_y, hud.heart, hud.heart_gap);

        for i in 0..hearts {
            let x = x0 + i as f32 * (heart + gap);
            self.text
                .queue_rect(x - 1.0, y - 1.0, heart + 2.0, heart + 2.0, BORDER);
            self.text.queue_rect(x, y, heart, heart, EMPTY);

            // How much of *this* heart is filled: 2 points full, 1 half, 0 none.
            let filled = view
                .points
                .saturating_sub(i as u8 * PER_HEART)
                .min(PER_HEART);
            if filled > 0 {
                let w = heart * (filled as f32 / PER_HEART as f32);
                self.text.queue_rect(x, y, w, heart, FULL);
            }
        }
    }

    /// The breath's bubbles (issue #343), in a row over the hotbar's right
    /// end, level with the hearts over its left: the side the classic voxel
    /// game has them on.
    ///
    /// **Ten bubbles for a full breath**, counted from the hotbar's edge
    /// inward, so the row empties toward that edge as the breath goes. A
    /// bubble that is gone leaves its dark socket, as an empty heart does,
    /// so the row reads the same way the hearts do and a player out of
    /// breath still sees what is hurting them.
    ///
    /// Drawn from quads, like the hearts -- the overlay has no sprites: a
    /// bubble is a square with its corners cut and a highlight in it.
    ///
    /// The colours, and where the row sits, are chosen, not derived, and not
    /// the owner's yet (issue #343 says "a breath indicator", no more).
    fn queue_bubbles(&mut self, view: BreathView) {
        const EMPTY: [f32; 3] = [0.07, 0.13, 0.22];
        const FULL: [f32; 3] = [0.42, 0.74, 0.96];
        const SHINE: [f32; 3] = [0.93, 0.98, 1.0];
        const BORDER: [f32; 3] = [0.02, 0.05, 0.10];

        let hud = self.hud(crate::ui::HOTBAR_SLOTS);
        let (right, y, side, gap) = (hud.bubbles_right, hud.bubbles_y, hud.heart, hud.heart_gap);
        // How much of each corner is cut, and the highlight's side: a sixth
        // of the bubble, whole pixels, at least one.
        let cut = (side / 6.0).floor().max(1.0);
        let left = view.bubbles(crate::ui::BUBBLES as u32) as usize;

        for i in 0..crate::ui::BUBBLES {
            let x = right - side - i as f32 * (side + gap);
            // A square with its corners cut: a tall quad and a wide one.
            let mut blob = |grow: f32, colour: [f32; 3]| {
                self.text.queue_rect(
                    x + cut - grow,
                    y - grow,
                    side - 2.0 * cut + 2.0 * grow,
                    side + 2.0 * grow,
                    colour,
                );
                self.text.queue_rect(
                    x - grow,
                    y + cut - grow,
                    side + 2.0 * grow,
                    side - 2.0 * cut + 2.0 * grow,
                    colour,
                );
            };
            blob(1.0, BORDER);
            if i < left {
                blob(0.0, FULL);
                self.text.queue_rect(x + cut, y + cut, cut, cut, SHINE);
            } else {
                blob(0.0, EMPTY);
            }
        }
    }

    /// Lay the hotbar out along the bottom centre and queue its quads.
    ///
    /// Pixel sizes rather than fractions of the window
    /// (`crate::ui::HudLayout`): the same size on every screen it fits on,
    /// and smaller only on a screen too small for it (issue #394).
    fn queue_hotbar(&mut self, view: HotbarView<'_>) {
        const FRAME: [f32; 3] = [0.10, 0.10, 0.12];
        const EMPTY: [f32; 3] = [0.24, 0.24, 0.27];
        const HELD: [f32; 3] = [1.0, 1.0, 1.0];

        if view.slots.is_empty() {
            return;
        }
        let hud = self.hud(view.slots.len());
        let (y, slot_side, border, pad) = (hud.hotbar_y, hud.slot, hud.border, hud.item_pad);

        for (i, slot) in view.slots.iter().enumerate() {
            let x = hud.slot_x(i);
            let held = i as u8 == view.selected;

            // Border, then the well, then the item -- painted back to front,
            // since the overlay pass has no depth to sort with.
            self.text.queue_rect(
                x - border,
                y - border,
                slot_side + border * 2.0,
                slot_side + border * 2.0,
                if held { HELD } else { FRAME },
            );
            self.text.queue_rect(x, y, slot_side, slot_side, EMPTY);

            let Some(item) = slot else { continue };
            self.queue_item(x, y, slot_side, pad, *item, hud.scale);
        }
    }
}

#[cfg(test)]
mod breath_tests {
    use super::BreathView;

    /// A part of a bubble is a bubble: all ten until a tenth of the breath
    /// is gone, the last one until the breath is, and never more than ten.
    #[test]
    fn a_breath_shows_as_many_bubbles_as_it_has_begun() {
        let bubbles = |left: u16| BreathView { left, full: 900 }.bubbles(10);
        assert_eq!(bubbles(900), 10);
        assert_eq!(bubbles(899), 10);
        assert_eq!(bubbles(811), 10);
        assert_eq!(bubbles(810), 9);
        assert_eq!(bubbles(450), 5);
        assert_eq!(bubbles(91), 2);
        assert_eq!(bubbles(90), 1);
        assert_eq!(bubbles(1), 1);
        assert_eq!(bubbles(0), 0);
        assert_eq!(bubbles(60_000), 10, "more than full is full");
        assert_eq!(BreathView { left: 5, full: 0 }.bubbles(10), 0);
    }
}

#[cfg(test)]
mod rebuild_tests {
    use super::*;

    fn lit(fog_end: f32) -> Lighting {
        Lighting {
            fog_end,
            ..Lighting::default()
        }
    }

    #[test]
    fn same_value_as_in_flight_does_not_rebuild() {
        assert!(!rebuild_needed(&lit(0.0), Some(&lit(100.0)), &lit(100.0)));
    }

    #[test]
    fn same_value_as_landed_does_not_rebuild() {
        assert!(!rebuild_needed(&lit(100.0), None, &lit(100.0)));
    }

    #[test]
    fn new_value_while_another_is_in_flight_rebuilds() {
        assert!(rebuild_needed(&lit(0.0), Some(&lit(100.0)), &lit(200.0)));
    }

    #[test]
    fn new_value_after_landing_rebuilds() {
        assert!(rebuild_needed(&lit(100.0), None, &lit(200.0)));
    }
}
