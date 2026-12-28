//! GPU bring-up and per-frame rendering.
//!
//! Owns the wgpu surface/device/queue and the render pipeline. All resident
//! node geometry lives in a shared [`ChunkArena`], drawn with a single
//! indirect submit. The renderer does not decide what to stream in --
//! `ARCHITECTURE.md` §1: its inputs are meshes, origins and a camera, nothing
//! that knows what a chunk or a `World` is. The caller (`cubara-app`) works
//! out which nodes are wanted (via `cubara_world`), meshes them, and hands
//! the results to [`Renderer::apply_node_updates`]. The shared building
//! blocks (pipeline, depth view, camera) are public so the headless
//! bench/screenshot paths build the same scene.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use winit::window::{CursorGrabMode, Window};

use cubara_voxel::{BlockRegistry, ChunkCoord, Face, Vertex};

use crate::aggregate::{face_light, water_light};
use crate::anchor::{self, Anchor};
use crate::arena::{ArenaCapacity, ChunkArena, MeshedNode, NodeId};
use crate::culling::{Aabb, Frustum};
use crate::fade::{FadeStep, Fades};
use crate::materials::{self, MeshAssets};
use crate::scene::{SceneFrame, SceneRenderer};
use crate::uploads::{Leaving, Sink, Uploads};

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Camera near/far planes. See `FAR_PLANE` for why the far one is so large.
pub(crate) const NEAR_PLANE: f32 = 0.1;
// Far enough for the far terrain (`docs/PROPOSAL_FAR_VIEW.md`), which reaches
// hundreds of kilometres. Free with reversed-Z: depth precision is spent near
// the camera, where the near plane is, not out here.
const FAR_PLANE: f32 = 1.0e7;

/// Far-terrain patches the window holds at once. The measured selection at
/// 262 km is about 1,800 (`crates/world/src/far.rs`'s measurement), plus the
/// ones kept drawn while their replacements generate: room for twice that.
const FAR_PATCH_CAPACITY: u32 = 4096;

/// Far-terrain faces the window holds at once, eight bytes each
/// (`far::FarFace::pack`): 32 MiB. Drawn as blocks (issue #422) a patch is
/// about 2,700 faces wherever the land is not level, and High holds about
/// 1,100 patches at the gate eyes: 3 million faces, with a third as much
/// again for the ones kept drawn while their replacements generate. Chosen
/// from that measurement, not derived; a patch that does not fit is not
/// drawn, and `far_streaming` says so once.
const FAR_FACE_CAPACITY: u32 = 4_000_000;

/// What an offscreen [`Renderer`] draws into: the format the headless
/// screenshots and golden images use, so its pixels read back the same way.
const OFFSCREEN_FORMAT: wgpu::TextureFormat = crate::headless::COLOR_FORMAT;

fn offscreen_color(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen-color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Depth cleared at the *far* plane, since [`reverse_z`] puts it at 0.
pub const DEPTH_CLEAR: f64 = 0.0;

/// Flip a projection's depth so it runs 1 at the near plane down to 0 at the
/// far plane -- "reversed-Z".
///
/// Paired with a float depth buffer (`DEPTH_FORMAT` is `Depth32Float`) this is
/// close to the best depth precision available, and it is nearly free. A
/// float's precision is concentrated near zero. The conventional mapping
/// spends that precision on the *near* plane, where it is least needed --
/// everything there is close and large -- and leaves almost none for the
/// distance. Reversing it puts the far plane at zero instead.
///
/// That matters here specifically because the near/far ratio is
/// 0.1 : 2,000, i.e. 20,000:1, and block 1.10 made the far end of that range
/// somewhere the player actually looks.
///
/// Built by flipping a standard projection's depth (`z' = w - z`) rather than
/// by swapping the near and far arguments to `perspective_rh`, which produces
/// the same matrix far less obviously.
pub fn reverse_z(proj: glam::Mat4) -> glam::Mat4 {
    let flip = glam::Mat4::from_cols(
        glam::vec4(1.0, 0.0, 0.0, 0.0),
        glam::vec4(0.0, 1.0, 0.0, 0.0),
        glam::vec4(0.0, 0.0, -1.0, 0.0),
        glam::vec4(0.0, 0.0, 1.0, 1.0),
    );
    flip * proj
}

/// The `(A, B)` such that `view_depth = A / (ndc_z + B)` inverts
/// [`reverse_z`]'s depth -- i.e. `@builtin(position).z` in the fragment
/// stage, which is exactly `ndc_z` (`perspective_rh`'s clip space is already
/// wgpu's 0..1 range, no further remap). `mesh.wgsl`'s fog reads this pair
/// straight from `FrameUniform` instead of carrying its own view-depth
/// varying: derivation below (`reverse_z` only touches the z output row, so
/// start from the un-reversed projection's standard NDC z):
///
/// - Un-reversed `perspective_rh` gives `ndc_z = C - A/d` where `d` is view
///   depth, `C = far/(far-near)`, `A = near*far/(far-near)`.
/// - `reverse_z`'s flip computes `new_clip.z = old_clip.w - old_clip.z` with
///   `new_clip.w` unchanged, so `new_ndc_z = 1 - ndc_z = (1-C) + A/d`.
/// - `1 - C = -near/(far-near) = -B`, so `new_ndc_z = A/d - B` with
///   `B = near/(far-near)` -- solving for `d` gives the `A/(ndc_z+B)` above.
///
/// Computed once from the same [`NEAR_PLANE`]/[`FAR_PLANE`] the projection
/// itself uses, so there is no second place these can drift apart from it;
/// `reverse_z_depth_constants_invert_the_projection_at_several_depths` pins
/// the pair against the actual matrix rather than trusting the algebra above
/// unchecked.
fn reverse_z_depth_constants() -> (f32, f32) {
    let a = NEAR_PLANE * FAR_PLANE / (FAR_PLANE - NEAR_PLANE);
    let b = NEAR_PLANE / (FAR_PLANE - NEAR_PLANE);
    (a, b)
}

/// Load the real `assets/blocks/*.ron` registry, validated against
/// `assets/textures/` -- the GPU-free half of [`load_mesh_assets`], for a
/// caller that needs to mesh nodes (`cubara_world::mesh`, resolving
/// `tex_layer` via `materials::TextureLayers::from_registry`) before, or
/// entirely without, ever building the actual texture array -- e.g.
/// `cubara-app`'s `--screenshot` mode, or a headless test meshing ahead of a
/// separate call that builds the array later. `CARGO_MANIFEST_DIR` is
/// `crates/render`, so `../..` reaches the repo root regardless of the
/// caller's working directory.
pub fn load_registry() -> BlockRegistry {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry =
        BlockRegistry::load(&repo_root.join("assets/blocks")).expect("assets/blocks must load");
    registry
        .validate_textures(&repo_root.join("assets/textures"))
        .expect("assets/textures must cover every material's faces");
    registry
}

/// [`load_registry`] plus the GPU texture array built from it -- the same
/// materials every entry point (window, `--bench`, `--screenshot`, golden
/// tests) meshes and renders against.
///
/// Returns the CPU-side [`MeshAssets`] (what meshing needs -- ready to `Arc`
/// and share with worker threads) plus the texture array's view and sampler
/// (what [`SceneRenderer`] needs to bind it); these travel separately because
/// they're consumed in different places, not because they're built
/// separately -- `materials::build` does both in one pass.
pub fn load_mesh_assets(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (MeshAssets, wgpu::TextureView, wgpu::Sampler) {
    load_mesh_assets_in(device, queue, &materials::Palette::default())
}

/// [`load_mesh_assets`] with the ground recoloured by `palette` -- the
/// diagnostic `--dirt-color` of issue #493; the default palette is the game.
pub fn load_mesh_assets_in(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    palette: &materials::Palette,
) -> (MeshAssets, wgpu::TextureView, wgpu::Sampler) {
    let mut registry = load_registry();
    let mut structures = load_structures();
    if palette.wood {
        structures = structures.in_a_wood();
        // The mesher's own: a chunk of a wood has its leaves in several shades.
        registry = registry.with_the_leaves_of(&structures);
    }
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let textures_dir = repo_root.join("assets/textures");
    let (view, sampler, layers) =
        materials::build(device, queue, &registry, &textures_dir, palette);
    let assets = MeshAssets {
        registry,
        layers,
        structures,
    };
    (assets, view, sampler)
}

/// `assets/structures/*.ron`, loaded independently of `cubara-server`'s own
/// copy (`cubara_server::assets::load_structure_registry`) -- this crate
/// cannot depend on that one (`ARCHITECTURE.md` Rule 3), so it reads the
/// same data file itself, the same way [`load_registry`] reads
/// `assets/blocks` itself rather than sharing `cubara-world`'s copy.
pub fn load_structures() -> cubara_voxel::StructureRegistry {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    cubara_voxel::StructureRegistry::load(&repo_root.join("assets/structures"))
        .expect("assets/structures must load")
}

/// The static tree models (issue #332, R2 decision 3; one per trunk height
/// of each kind since #433), built from
/// [`load_structures`] and the mesh assets [`load_mesh_assets`] already
/// built -- everything [`SceneRenderer::new`] needs to bind them, uploaded
/// once here alongside the block texture array rather than inside
/// `SceneRenderer` itself, which has no filesystem access of its own (same
/// reasoning as `tex_view`/`tex_sampler`: built by the caller, bound by
/// `SceneRenderer`).
pub fn load_tree_models(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: &MeshAssets,
) -> crate::trees::TreeModels {
    tree_models_of(device, queue, assets, false)
}

/// [`load_tree_models`] with every face of a model handed over, those that look away from
/// the eye too: for `--bench gate` to hold beside it
/// ([`TreesDrawn`](crate::trees::TreesDrawn), #365).
pub fn load_whole_tree_models(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: &MeshAssets,
) -> crate::trees::TreeModels {
    tree_models_of(device, queue, assets, true)
}

fn tree_models_of(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: &MeshAssets,
    each_its_own: bool,
) -> crate::trees::TreeModels {
    let layer_of = |name: &str| assets.layers.layer_of(name);
    crate::trees::build_tree_models(
        device,
        queue,
        &assets.registry,
        &assets.structures,
        &layer_of,
        each_its_own,
    )
}

/// The trees on the far terrain (issue #433 item 1), empty, against
/// `anchor`: their stand-ins built from the same registry and structures
/// the tree models are ([`load_tree_models`]).
pub fn load_far_trees(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: &MeshAssets,
    anchor: Anchor,
) -> crate::far_trees::FarTrees {
    let structures = &assets.structures;
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let stand_ins = crate::far_trees::stand_ins(&assets.registry, structures, &layer_of);
    crate::far_trees::FarTrees::new(
        device,
        queue,
        &crate::trees::TreeShapes::of(structures),
        stand_ins,
        anchor,
    )
}

const VERTEX_ATTRS: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Uint32, 1 => Uint32, 2 => Uint32, 3 => Uint32];

/// The GPU vertex layout for [`Vertex`], which is plain data in `cubara-voxel` and
/// knows nothing about the GPU (`ARCHITECTURE.md` Rule 3/4). The layout lives here,
/// with the code that owns pipelines. Four `u32` words, unpacked in the shader --
/// see `docs/PHASE1_ARCHITECTURE.md` §5.2 for the bit layout.
///
/// It must stay in step with the field order of [`Vertex`]; `vertex_layout_matches_vertex`
/// below pins the stride so adding a field there fails here instead of silently
/// mis-reading the buffer on the GPU.
pub const fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRS,
    }
}

/// Node geometry uploads every frame makes, however little time
/// [`crate::uploads::upload_budget`] leaves: what the cap used to be, so a
/// frame never uploads less than it did. A streaming update can hand over a
/// whole ring's worth of newly-meshed nodes at once; spreading the GPU
/// uploads over a few frames avoids the resulting frame-time spike. *What* to
/// stream is the caller's decision (`ARCHITECTURE.md` §1); this is purely
/// about not spiking the frame while applying it, which is why it stays here
/// rather than moving out with the streaming policy.
const MIN_UPLOADS_PER_FRAME: usize = 32;

/// The camera's vertical field of view, in degrees: every view the game
/// draws is projected with it ([`CameraUniform::look_view_proj`]), and what
/// a thing's size on screen is worked out from (`far_trees::px_per_block`).
pub const FOV_Y_DEGREES: f32 = 60.0;

/// Uniform block shared with `mesh.wgsl`: one column-major view*projection matrix.
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CameraUniform {
    view_proj: [[f32; 4]; 4],
}

impl CameraUniform {
    /// Orbit `center` at `radius`, framerate-independent via virtual time `t`.
    pub fn new(aspect: f32, t: f32, center: [f32; 3], radius: f32) -> Self {
        Self::from_matrix(Self::view_proj_matrix(aspect, t, center, radius))
    }

    /// The raw orbit view*projection matrix, exposed so callers can also build a
    /// [`Frustum`] from the exact same camera used for the uniform.
    pub fn view_proj_matrix(aspect: f32, t: f32, center: [f32; 3], radius: f32) -> glam::Mat4 {
        let eye = glam::Vec3::from(Self::orbit_eye(t, center, radius));
        Self::look_view_proj(aspect, eye, glam::Vec3::from(center) - eye)
    }

    /// Where the orbit camera [`view_proj_matrix`](Self::view_proj_matrix)
    /// looks from at time `t` -- one definition, for anything that needs to
    /// know where that camera is.
    pub fn orbit_eye(t: f32, center: [f32; 3], radius: f32) -> [f32; 3] {
        let center = glam::Vec3::from(center);
        let angle = t * 0.15;
        (center + glam::vec3(radius * angle.cos(), radius * 0.45, radius * angle.sin())).to_array()
    }

    /// View*projection for a camera at `eye` looking along `look_dir`, with
    /// reversed-Z depth (see [`reverse_z`]).
    pub fn look_view_proj(aspect: f32, eye: glam::Vec3, look_dir: glam::Vec3) -> glam::Mat4 {
        let proj = reverse_z(glam::Mat4::perspective_rh(
            FOV_Y_DEGREES.to_radians(),
            aspect,
            NEAR_PLANE,
            FAR_PLANE,
        ));
        let view = glam::Mat4::look_at_rh(eye, eye + look_dir, glam::Vec3::Y);
        proj * view
    }

    pub fn from_matrix(m: glam::Mat4) -> Self {
        Self {
            view_proj: m.to_cols_array_2d(),
        }
    }
}

/// Everything about a frame that is not the camera or the geometry: the sun,
/// the ambient floor, the AO floor, and (from block 2 of this package on) the
/// distance fog. One place these live, read by both `mesh.wgsl` and
/// `figure.wgsl`, rather than each shader hard-coding its own sun (they used
/// to disagree: `mesh.wgsl` had `(0.4, 1.0, 0.3)`, `figure.wgsl` had
/// `(0.4, 0.9, 0.25)`).
///
/// `Default` encodes exactly the literals `mesh.wgsl` hard-coded before this
/// existed, and `fog_end <= fog_start` (both `0.0`) is deliberately "fog
/// off" -- the shader treats that pair as a special case rather than relying
/// on distances happening to fall outside some very large range, so a
/// caller that never sets fog gets pixel-identical output to before this
/// type existed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    /// Normalized on the CPU; the shader does not renormalize it.
    pub sun_dir: glam::Vec3,
    pub sun_color: glam::Vec3,
    /// How much the sun's `max(dot(n, sun_dir), 0)` term contributes,
    /// separate from `sun_color` so a coloured sun and a dim sun are two
    /// different knobs.
    pub diffuse_weight: f32,
    pub shade: Shade,
    /// Baked ambient occlusion never darkens a surface past this.
    pub ao_floor: f32,
    pub fog_color: glam::Vec3,
    /// Distance at which fog starts blending in, and finishes (fully
    /// `fog_color`). `fog_end <= fog_start` means "no fog", not "fog
    /// starting behind the camera" -- see the type's doc comment.
    pub fog_start: f32,
    pub fog_end: f32,
    /// The height haze (`haze.rs`); the edge fog above stays as its floor.
    pub haze: crate::haze::Haze,
    /// The sun, the moon and the stars of the hour ([`crate::sky::Sky::at`]);
    /// `None`, the default, is a sky with nothing in it.
    pub heavens: Option<crate::sky::Heavens>,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            sun_dir: glam::vec3(0.4, 1.0, 0.3).normalize(),
            sun_color: glam::Vec3::ONE,
            diffuse_weight: 0.75,
            shade: Shade::DAY,
            ao_floor: 0.4,
            // The sky: a frame clears to it (`scene.rs`) -- fog fading into
            // anything else would draw a visible ring where geometry gives
            // way to sky instead of the two disappearing into each other.
            fog_color: glam::vec3(0.45, 0.62, 0.80),
            fog_start: 0.0,
            fog_end: 0.0,
            haze: crate::haze::Haze::default(),
            heavens: None,
        }
    }
}

/// **The light of the sky alone on a face**, by what the face looks at. By day
/// it is white and nearly the same on every side. Under a low sun the sky is
/// gold on one side and blue on the other, and so are the walls that look
/// there: the land answers the sky by this (light design §7.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shade {
    pub up: glam::Vec3,
    pub down: glam::Vec3,
    /// A wall that looks to the sun's side of the sky, and one to the other.
    pub walls: [glam::Vec3; 2],
    /// The top of water. `up` is that of the land: grass and soil are rough
    /// and stand up into a low sun, so they turn golden with it. Water is
    /// smooth, and shows the sky of all sides alike; gilded as the land it
    /// would be mud.
    pub water: glam::Vec3,
}

impl Shade {
    /// How much more light a side of a block gets by day than 0.35: at 0.35 the
    /// side of a step was a dark line across every slope. Chosen, not derived.
    pub const WALL_LIFT: f32 = 0.50 / 0.35;
    pub const DAY: Self = Self {
        up: glam::Vec3::splat(0.42),
        down: glam::Vec3::splat(0.28),
        walls: [glam::Vec3::splat(0.35 * Self::WALL_LIFT); 2],
        water: glam::Vec3::splat(0.42),
    };
    pub const NONE: Self = Self {
        up: glam::Vec3::ZERO,
        down: glam::Vec3::ZERO,
        walls: [glam::Vec3::ZERO; 2],
        water: glam::Vec3::ZERO,
    };
}

impl Lighting {
    /// The level direction toward the sun's side of the sky, as x and z; zero
    /// without an hour, when no side differs.
    pub fn sun_side(&self) -> glam::Vec2 {
        self.heavens.map_or(glam::Vec2::ZERO, |sky| {
            glam::Vec2::new(sky.sun.x, sky.sun.z).normalize_or_zero()
        })
    }

    /// This light with the sky's colour gradient on or off.
    pub fn with_sky_gradient(mut self, on: bool) -> Self {
        if let Some(heavens) = &mut self.heavens {
            heavens.gradient = on;
        }
        self
    }

    /// This light with these clouds in its sky, or with none.
    pub fn with_clouds(mut self, clouds: Option<crate::Clouds>) -> Self {
        if let Some(heavens) = &mut self.heavens {
            heavens.clouds = clouds;
        }
        self
    }

    /// `(fog_start, fog_end)` for a render radius of `radius_blocks`, so fog
    /// dissolves the render-distance ring instead of drawing a hard edge --
    /// `end` a little inside the edge (`- 64.0`, one chunk), `start` at 60%
    /// of the way to it, so the fade has room instead of snapping on in the
    /// last few blocks. Clamped at `0.0`: a radius smaller than 64 blocks
    /// (a bench region tinier than one chunk, say) collapses to
    /// `(0.0, 0.0)`, which is exactly [`Lighting::default`]'s "fog off"
    /// rather than fog starting behind the camera.
    pub fn fog_range(radius_blocks: f32) -> (f32, f32) {
        let end = (radius_blocks - 64.0).max(0.0);
        (0.6 * end, end)
    }
}

/// How far out the edge fog ends this frame, as a render radius in blocks
/// ([`Lighting::fog_range`] turns one into the fog's start and end).
///
/// Two radii, because `mesh.wgsl` has its fog as pipeline constants
/// ([`mesh_pipeline_constants`]): a radius that moved every frame would
/// build a pipeline every frame, and none would land before the next was
/// asked for. So the pipeline is built for `steady`, which a caller changes
/// only where a fade begins or ends, and `now` goes into the frame's
/// uniform, which every other shader reads its fog from. While the two
/// differ, the mesh's vertex stage carries the fog of `now` itself
/// (`FrameUniform::fog`'s `.w`), so the caller keeps `steady` the *farther*
/// of a fade's two ends: the fragment stage takes the thicker of the two
/// fogs, and the pipeline's must be the thinner.
///
/// A plain `f32` is a radius that is not moving: both of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogReach {
    /// The radius this frame is fogged for.
    pub now: f32,
    /// The radius the mesh pipeline's constants are for: `now` at rest.
    pub steady: f32,
}

impl FogReach {
    /// A radius that is not moving.
    pub const fn at_rest(radius_blocks: f32) -> Self {
        Self {
            now: radius_blocks,
            steady: radius_blocks,
        }
    }
}

impl FogReach {
    /// The range the mesh pipeline is built for: `steady`'s, whatever
    /// `now` is.
    pub(crate) fn pipeline_range(self) -> (f32, f32) {
        Lighting::fog_range(self.steady)
    }

    /// The range the mesh's vertex stage must carry this frame
    /// ([`FrameUniform::moving_fog`]), if any: the range the fog is at now,
    /// while it is moving -- and also while the pipeline for `steady` has
    /// not `landed` yet (the window builds it in the background, a few
    /// frames): the fog has arrived, and the pipeline drawing is still the
    /// last one's. Without that, a fog that has come in to the voxels'
    /// edge is gone for those frames. At rest on a landed pipeline, none:
    /// the uniform is the pipeline's and the vertex stage adds nothing.
    pub(crate) fn vertex_range(self, landed: bool) -> Option<(f32, f32)> {
        (self.now != self.steady || !landed).then(|| Lighting::fog_range(self.now))
    }
}

impl From<f32> for FogReach {
    fn from(radius_blocks: f32) -> Self {
        Self::at_rest(radius_blocks)
    }
}

/// The uniform actually bound at `@group(0) @binding(0)`: the camera plus
/// [`Lighting`], std140-safe (every field a full `vec4`, so nothing needs
/// manual padding to hit 16-byte alignment). `frame.wgsl` declares the
/// matching `Frame` struct, once, in front of every scene shader;
/// `outline.wgsl` declares only the leading `view_proj` it actually uses --
/// WGSL doesn't require a shader to describe a whole bound buffer, only the
/// prefix it reads, so a smaller struct there stays correct as long as
/// `view_proj` stays first. The hour reaches every shader through this
/// buffer, read in the vertex stage (`mesh.wgsl` and `water.wgsl` read it
/// there only, and hand the light on in flat words); what stays a pipeline
/// constant does not move with time ([`mesh_pipeline_constants`]).
///
/// Every position in here is relative to the render anchor (issue #379,
/// [`crate::anchor`]): `view_proj` is built from `eye - anchor`, `eye` *is*
/// `eye - anchor`, and `anchor` is carried so the height haze can get the
/// eye's absolute height back (decision 4).
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    /// The eye relative to the anchor.
    eye: [f32; 4],
    sun_dir: [f32; 4],
    /// `.w` is [`Lighting::diffuse_weight`].
    sun_color: [f32; 4],
    /// `.xy` [`Lighting::sun_side`], `.z` `ao_floor`.
    ambient: [f32; 4],
    fog_color: [f32; 4],
    /// `.x` [`Lighting::fog_start`], `.y` `fog_end`.
    /// `.w` is `1.0` while the edge fog is moving ([`FogReach`]): `.xy` are
    /// then not the range `mesh.wgsl`'s pipeline was built for, and its
    /// vertex stage carries this one ([`moving_fog`](Self::moving_fog)).
    fog: [f32; 4],
    /// [`crate::haze::Haze::uniform`].
    haze: [f32; 4],
    /// [`crate::anchor::anchor_f32`]: the render anchor, `.w` unused.
    /// Appended after the lighting so every shader's prefix struct stays
    /// valid.
    anchor: [f32; 4],
    /// The distance morph's bands ([`MorphParams`]): `(start, end)` of
    /// levels 0 and 1 in the first, 2 and 3 in the second. Only `mesh.wgsl`
    /// reads past `anchor`.
    morph_band: [[f32; 4]; 2],
    /// The eye each level's morph metric is measured from, relative to the
    /// anchor -- the camera's, except in a measurement that moves one
    /// level's morph on its own. `[0].w` is the metric's vertical squash,
    /// `[1].w` its vertical shift ([`MorphParams::shift`]); `[2].w` and
    /// `[3].w` the start and the end of the band the daylight turns over
    /// ([`LateBands::light`](crate::late::LateBands::light)).
    morph_eye: [[f32; 4]; 4],
    /// [`crate::water::frame_uniform`]: the distances between which the
    /// voxel water turns opaque toward the far terrain (issue #341), and the
    /// clock of the water that runs. Only `water.wgsl` reads it; all zero,
    /// "no join" and the clock at its start, until a frame with water writes
    /// it ([`crate::scene::WaterFrame`]).
    water: [f32; 4],
    /// [`Lighting::shade`]: up, down, the walls on the sun's side and on the
    /// other.
    shade: [[f32; 4]; 4],
    /// The light on each face of a block (`aggregate::face_light`), then on
    /// each of water's, of which it keeps a share
    /// ([`with_water_share`](Self::with_water_share)); in
    /// [`cubara_voxel::Face`]'s order.
    faces: [[f32; 4]; 12],
    /// The sky straight up. This and what follows is what `sky_colour.wgsl`
    /// reads ([`crate::air::Air`]), last, so no offset before it moves.
    zenith: [f32; 4],
    /// Toward the sun; `.w` the glow's strength.
    sky_sun: [f32; 4],
    glow: [f32; 4],
    /// At the horizon and some way up: on the sun's side, on the other.
    sky_low: [[f32; 4]; 2],
    sky_middle: [[f32; 4]; 2],
    /// What is seen of a face that no daylight reaches ([`crate::sky::dark`]):
    /// `light.wgsl`'s.
    dark: [f32; 4],
}

/// A morph band no metric reaches: the level does not morph.
const MORPH_NEVER: f32 = 1.0e30;

/// The distance morph's parameters (issue #380's study; CDLOD geomorphing,
/// `cubara_world::morph`): per level, the band of the morph metric over which
/// that level's vertices move to their parent's height, and the metric's
/// vertical squash. The caller works these out from its own ring schedule
/// (Rule 3: this crate has none); [`MorphParams::OFF`] moves nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphParams {
    /// `(start, end)` per level, in blocks of the metric; `None` for a
    /// level that does not morph.
    pub bands: [Option<(f32, f32)>; 4],
    /// How many times vertical distance counts in the metric, beyond the
    /// near field.
    pub squash: f32,
    /// How far, in blocks, the squash moves every ring's vertical reach
    /// from the eye: the metric's vertical part is
    /// `max(v, squash * (v - shift))`, `v` the distance to the vertex's
    /// slab (`cubara_world::morph::slab_gap`), so height counts once near
    /// the eye (`cubara_world::morph::squashed_height`, whose
    /// `vertical_shift_blocks` gives the selection's own value).
    pub shift: f32,
}

impl MorphParams {
    /// Nothing morphs: every vertex is drawn where it was meshed.
    pub const OFF: Self = Self {
        bands: [None; 4],
        squash: 1.0,
        shift: 0.0,
    };

    fn band_uniform(&self) -> [[f32; 4]; 2] {
        let b = |level: usize| self.bands[level].unwrap_or((MORPH_NEVER, MORPH_NEVER));
        [
            [b(0).0, b(0).1, b(1).0, b(1).1],
            [b(2).0, b(2).1, b(3).0, b(3).1],
        ]
    }
}

/// A block's faces, each at its own number ([`Face`]): the order in which a
/// frame hands over their light, and `vertex_decode.wgsl`'s.
pub(crate) const BLOCK_FACES: [Face; 6] = [
    Face::PosX,
    Face::NegX,
    Face::PosY,
    Face::NegY,
    Face::PosZ,
    Face::NegZ,
];

impl FrameUniform {
    /// `eye` is already relative to `anchor` ([`crate::anchor::relative_eye`]).
    pub fn new(view_proj: glam::Mat4, eye: glam::Vec3, anchor: Anchor, lighting: Lighting) -> Self {
        let sky = lighting.heavens;
        let (shade, side) = (lighting.shade, lighting.sun_side());
        let of_air = |colour: &dyn Fn(&crate::air::Air) -> glam::Vec3| {
            sky.map_or(glam::Vec3::ZERO, |h| colour(&h.air))
                .extend(0.0)
                .to_array()
        };
        Self {
            view_proj: view_proj.to_cols_array_2d(),
            eye: [eye.x, eye.y, eye.z, 0.0],
            sun_dir: [
                lighting.sun_dir.x,
                lighting.sun_dir.y,
                lighting.sun_dir.z,
                0.0,
            ],
            sun_color: [
                lighting.sun_color.x,
                lighting.sun_color.y,
                lighting.sun_color.z,
                lighting.diffuse_weight,
            ],
            ambient: [
                side.x,
                side.y,
                lighting.ao_floor,
                // How much of the night it is, as the stars show it.
                lighting.heavens.map_or(0.0, |sky| sky.stars),
            ],
            fog_color: [
                lighting.fog_color.x,
                lighting.fog_color.y,
                lighting.fog_color.z,
                f32::from(sky.is_some_and(|h| h.gradient)),
            ],
            fog: [lighting.fog_start, lighting.fog_end, 0.0, 0.0],
            haze: lighting.haze.uniform(),
            anchor: anchor::anchor_f32(anchor),
            morph_band: MorphParams::OFF.band_uniform(),
            morph_eye: [1.0, 0.0, MORPH_NEVER, MORPH_NEVER].map(|w| [eye.x, eye.y, eye.z, w]),
            water: [0.0; 4],
            shade: [shade.up, shade.down, shade.walls[0], shade.walls[1]]
                .map(|c| c.extend(1.0).to_array()),
            faces: std::array::from_fn(|i| {
                let n = BLOCK_FACES[i % 6].normal().into();
                let light = if i < 6 { face_light } else { water_light };
                light(n, &lighting).extend(1.0).to_array()
            }),
            zenith: sky
                .map_or(lighting.fog_color, |h| h.air.zenith)
                .extend(0.0)
                .to_array(),
            sky_sun: sky
                .map_or(glam::Vec4::ZERO, |h| h.sun.extend(h.air.glow_share))
                .to_array(),
            glow: of_air(&|air| air.glow),
            sky_low: [0, 1].map(|side| {
                let [r, g, b, _] = of_air(&|air| air.low[side]);
                let level = sky.map_or(glam::Vec2::ZERO, |h| crate::air::level(h.sun));
                [r, g, b, level[side]]
            }),
            sky_middle: [0, 1].map(|side| of_air(&|air| air.middle[side])),
            dark: crate::sky::dark(&lighting).extend(0.0).to_array(),
        }
    }

    /// Water keeps `share` of its light ([`crate::sky::water_share`]).
    pub(crate) fn with_water_share(mut self, share: f32) -> Self {
        for light in &mut self.faces[6..] {
            light[..3].iter_mut().for_each(|c| *c *= share);
        }
        self
    }

    /// Where `haze` lies in the buffer, for a write of it alone: a frame
    /// whose eye is in water is hazed as water hazes (issue #341).
    pub(crate) const HAZE_OFFSET: u64 = std::mem::offset_of!(FrameUniform, haze) as u64;

    /// Where `water` lies in the buffer, for a write of it alone.
    pub(crate) const WATER_OFFSET: u64 = std::mem::offset_of!(FrameUniform, water) as u64;

    /// Where the colour the far passes, trees and figures fade into is
    /// (`fog_color`): the frame's water replaces it with the water's haze.
    pub(crate) const FOG_COLOR_OFFSET: u64 = std::mem::offset_of!(FrameUniform, fog_color) as u64;

    /// Where `fog` lies in the buffer, for a write of it alone.
    pub(crate) const FOG_OFFSET: u64 = std::mem::offset_of!(FrameUniform, fog) as u64;

    /// The `fog` field of a frame whose edge fog is moving ([`FogReach`]):
    /// the range it is at now, flagged for `mesh.wgsl`'s vertex stage.
    pub(crate) fn moving_fog((start, end): (f32, f32)) -> [f32; 4] {
        [start, end, 0.0, 1.0]
    }

    /// This frame with the distance morph `bands.drawn` on, each level's
    /// metric measured from `eyes` (relative to the anchor), and the finest
    /// level's daylight turning into the level above's over
    /// [`LateBands::light`](crate::late::LateBands::light). One squash and
    /// one shift for both: they are the band's the light turns over, and
    /// where that is not the drawn morph's no height reads them.
    pub fn with_morph(mut self, bands: &crate::late::LateBands, eyes: [glam::Vec3; 4]) -> Self {
        self.morph_band = bands.drawn.band_uniform();
        let ((start, end), by) = bands
            .light()
            .unwrap_or(((MORPH_NEVER, MORPH_NEVER), &bands.drawn));
        let w = [by.squash, by.shift, start, end];
        self.morph_eye = std::array::from_fn(|i| [eyes[i].x, eyes[i].y, eyes[i].z, w[i]]);
        self
    }
}

/// A camera position and facing to render from -- the renderer's *entire*
/// idea of "the camera": no input, no movement, no keys held
/// (`ARCHITECTURE.md` Rule 3 -- if the renderer could move the player, the
/// boundary would be wrong). `cubara-app` computes one of these each frame
/// by interpolating the sim's previous and current tick
/// (`docs/PHASE1_ARCHITECTURE.md` §9) and hands it in; headless callers
/// (bench, screenshot, golden tests) build one directly.
///
/// The eye is `f64` (issue #379 decision 3): it comes from a `FixedVec3`,
/// which `f64` holds exactly, and the renderer subtracts its anchor from it
/// before anything becomes `f32` -- an `f32` eye a million blocks out would
/// already have lost the fraction of a block that subtraction preserves.
/// The look direction is a unit vector and stays `f32`.
#[derive(Clone, Copy, Debug)]
pub struct CameraPose {
    pub eye: glam::DVec3,
    pub look_dir: glam::Vec3,
}

impl CameraPose {
    /// The view-projection for this pose against the render anchor
    /// `anchor`: built from `eye - anchor`, the only form the GPU ever sees.
    pub fn view_proj(&self, aspect: f32, anchor: Anchor) -> glam::Mat4 {
        CameraUniform::look_view_proj(aspect, self.relative_eye(anchor), self.look_dir)
    }

    /// `eye - anchor`, as the `f32` the frame draws with.
    pub fn relative_eye(&self, anchor: Anchor) -> glam::Vec3 {
        anchor::relative_eye(anchor, self.eye)
    }
}

/// Uniform block shared with `outline.wgsl`: the highlighted voxel's min
/// corner relative to the render anchor (issue #379). `origin` is `[f32; 4]`,
/// not `[f32; 3]` -- WGSL's uniform address space requires 16-byte alignment
/// for a `vec3<f32>` member, so a plain `vec3` here would need hand-rolled
/// padding to match; a `vec4` with `.w` unused sidesteps that entirely.
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct OutlineUniform {
    origin: [f32; 4],
    size: [f32; 4],
    /// [`crate::sky::outline_colour`].
    color: [f32; 4],
}

impl OutlineUniform {
    /// Round the part `[low, high]` of the block at `block`, against `anchor`:
    /// an exact integer subtraction ([`crate::anchor::offset`]).
    pub fn new(
        block: [i32; 3],
        [low, high]: [[f32; 3]; 2],
        anchor: Anchor,
        color: glam::Vec3,
    ) -> Self {
        let [low, high] = [low, high].map(glam::Vec3::from_array);
        Self {
            origin: (anchor::offset(block, anchor) + low).extend(0.0).to_array(),
            size: (high - low).extend(0.0).to_array(),
            color: color.extend(1.0).to_array(),
        }
    }
}

const OUTLINE_VERTEX_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];

pub const fn outline_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &OUTLINE_VERTEX_ATTRS,
    }
}

/// The 12 edges of a unit cube (`0.0..1.0` on each axis, matching one
/// voxel's extent), as 24 line-list vertex positions local to the targeted
/// block. Uploaded once ([`SceneRenderer::new`](crate::scene::SceneRenderer::new));
/// only [`OutlineUniform`] varies per frame.
pub const OUTLINE_CUBE_EDGES: [[f32; 3]; 24] = [
    // Bottom face (y = 0).
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 0.0, 1.0],
    [1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, 0.0],
    // Top face (y = 1).
    [0.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
    [1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 0.0],
    // The four vertical edges connecting them.
    [0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [1.0, 0.0, 1.0],
    [1.0, 1.0, 1.0],
    [0.0, 0.0, 1.0],
    [0.0, 1.0, 1.0],
];

/// The wgpu features the GPU-driven path wants, intersected with what `adapter`
/// actually offers — pass the result as `required_features` when requesting the
/// device. Also returns whether `MULTI_DRAW_INDIRECT` made the cut, which selects
/// the arena's fast indirect draw path over the `draw_indexed` fallback (see the
/// #26 spike: both target backends support it, but not all do).
///
/// Deliberately does **not** request `INDIRECT_FIRST_INSTANCE`: block 1.4a
/// tried building per-node origin lookup on `first_instance` +
/// `@builtin(instance_index)` and found it unreliable in *both* directions
/// across real CI backends -- broken with `multi_draw_indexed_indirect` on one
/// software DX12 adapter, broken in the plain `draw_indexed` fallback on
/// another virtualized Metal adapter, with no combination that was safe
/// everywhere. `node_index` is a plain vertex attribute instead (§5.3), so
/// this feature is unused now; see the design doc for the full story.
pub fn gpu_driven_features(adapter: &wgpu::Adapter) -> (wgpu::Features, bool) {
    // wgpu 27 removed the `MULTI_DRAW_INDIRECT` feature flag: plain
    // `multi_draw_indexed_indirect` (not the GPU-decided-count variant,
    // `MULTI_DRAW_INDIRECT_COUNT`, which is a separate feature and still
    // unused here) moved to a downlevel capability instead of an opt-in
    // feature -- the WebGPU spec's baseline apparently grew to expect it,
    // where wgpu 24 didn't.
    let multi_draw = adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION);
    // The GPU-timing feature `bench.rs` wants for GPU/frame -- requested here
    // (window, bench, headless all call this) so the feature set is the same
    // everywhere rather than bench alone having a device the others don't.
    //
    // Just the base `TIMESTAMP_QUERY`. Two narrower tiers exist --
    // `TIMESTAMP_QUERY_INSIDE_ENCODERS` (`CommandEncoder::write_timestamp`
    // outside a pass: this used it at first, and it reads back a silent,
    // permanent 0ms on Metal, since wgpu-hal's encoder-level writes there
    // both sample the same "stage boundary") and `TIMESTAMP_QUERY_INSIDE_PASSES`
    // -- but both gate `RenderPass`/`ComputePass::write_timestamp`, the
    // imperative *in-pass* call for writing more than one timestamp per pass
    // (`wgpu-core`'s `command/render.rs`/`compute.rs`, function
    // `write_timestamp`, `require_features(TIMESTAMP_QUERY_INSIDE_PASSES)`).
    // What's actually used here -- `RenderPassDescriptor`/
    // `ComputePassDescriptor`'s own `timestamp_writes` field, set once when
    // the pass begins (`scene.rs`) -- is a different code path in wgpu-core
    // with no extra `require_features` check beyond the base feature.
    // Requesting `INSIDE_PASSES` anyway (an earlier version of this comment
    // did, having misread which function the check belonged to) meant the
    // bench read `n/a` on the M3, which supports base `TIMESTAMP_QUERY` and
    // `INSIDE_ENCODERS` but not `INSIDE_PASSES` -- exactly the machine this
    // number needs to work on.
    let timestamps = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
    (timestamps, multi_draw)
}

/// Where a [`Renderer`]'s frames go.
enum Target {
    /// A window's surface, presented every frame -- the game.
    Window {
        window: Arc<Window>,
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        /// The present modes this surface offers, for a later
        /// [`Renderer::choose_present_mode`].
        present_modes: Vec<wgpu::PresentMode>,
    },
    /// A texture nobody sees until it is read back
    /// ([`Renderer::read_frame`]) -- the game's own frame, with no window, for
    /// a measurement that must see exactly what a player would (`--bench
    /// flight`).
    Offscreen {
        color: wgpu::Texture,
        width: u32,
        height: u32,
    },
}

/// What one render-anchor rebase (issue #379 decision 2) cost the frame it
/// happened on: the anchor moved to, how much was resident to rewrite, and
/// the wall time of [`crate::anchor::rebase_if_needed`] -- the CPU work plus
/// the `write_buffer` calls it issues, not the GPU copy they become. The
/// decision bounds this at 1 ms; [`Renderer::last_rebase`] is how a
/// measurement reads it.
#[derive(Clone, Copy, Debug)]
pub struct RebaseReport {
    pub anchor: Anchor,
    /// Resident nodes, each one `vec4` rewritten.
    pub nodes: usize,
    /// Resident far patches; the whole capacity's records are rewritten.
    pub far_patches: usize,
    pub took: std::time::Duration,
}

/// What the last [`Renderer::render`] spent its time on, phase by phase, and
/// what its uploads came to -- what `--bench flight` splits a long frame's
/// render by (issue #454). Wall time between `Instant`s read around each
/// phase, nine a frame; nothing here changes what a frame does. The phases
/// lie inside the frame, so they never sum to more than it; what lies
/// between them is the caller's to name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderWork {
    /// The anchor rebase ([`RebaseReport::took`]), on the rare frame that
    /// moves it.
    pub rebase: std::time::Duration,
    /// Applying queued node uploads and drops ([`Renderer::apply_node_updates`]).
    pub uploads: std::time::Duration,
    /// Nodes placed in the arena, their vertices and indices in bytes, and
    /// drops applied.
    pub uploaded_nodes: u32,
    pub uploaded_bytes: u64,
    pub dropped_nodes: u32,
    /// The detail swaps' slides this frame (issue #380, R6): nodes whose
    /// rise ended (their trees went in) and nodes whose hold ended (their
    /// trees went out, and they began to sink). With `uploaded_nodes` and
    /// `dropped_nodes`, the frame's place in a swap's slide -- what #380's
    /// pop measure prints for its largest frame (amendment H).
    pub rises_ended: u32,
    pub holds_ended: u32,

    /// What the slides' origins came to ([`ChunkArena::flush_lifts`], #477).
    pub lifts: crate::arena::LiftFlush,
    /// What the frame's main pass encoded ([`crate::scene::Encoded`]).
    pub encoded: crate::scene::Encoded,
    /// Waiting for a lighting pipeline rebuild: an offscreen frame draws
    /// with the lighting it was asked for.
    pub lighting_wait: std::time::Duration,
    /// The voxel nodes' CPU frustum cull and draw list ([`ChunkArena::prepare`]).
    pub cull: std::time::Duration,
    /// The far terrain's cull.
    pub far_cull: std::time::Duration,
    /// The trees' instance lists: the voxel nodes' trees and the far
    /// trees in reach (issue #433 item 1).
    pub trees: std::time::Duration,
    /// Recording the frame's commands.
    pub encode: std::time::Duration,
    /// `Queue::submit`: the frame's commands and every buffer written for it.
    pub submit: std::time::Duration,
    /// Voxel nodes in the arena when the frame was drawn, and those of them
    /// in view. A swap's old node is among them until its slide or its
    /// dissolve is over.
    pub resident_nodes: u32,
    pub drawn_nodes: u32,
    /// Nodes sliding or dissolving (`Renderer::fades_pending`), and the
    /// draws of the dissolving ones in view (issue #492): what a fade's
    /// second level costs the frame.
    pub fading_nodes: u32,
    pub dissolving_draws: u32,
}

/// All GPU + window state. Created once the event loop has `resumed`.
///
/// Owns no `World`, no streaming policy, no mesh-generation pool -- what to
/// stream in is decided entirely by the caller (`cubara-app`, via
/// `cubara_world`), which hands finished node geometry to
/// [`apply_node_updates`](Self::apply_node_updates). This is what makes the
/// renderer rebuildable on its own: its whole vocabulary is meshes, origins,
/// and a camera (`ARCHITECTURE.md` §1).
pub struct Renderer {
    target: Target,
    device: wgpu::Device,
    queue: wgpu::Queue,

    /// The one scene-render path, shared with `--bench` and `--screenshot`.
    scene: SceneRenderer,
    frustum: Frustum,
    /// The render anchor (issue #379, [`crate::anchor`]): every position
    /// `arena`, `far` and `trees` hold, and the frame uniform, is relative
    /// to it. Moved by [`update`](Self::update) when the eye strays far
    /// enough; the same value is held by each of the three, which this is
    /// the one source of (and `SceneRenderer::encode_scene` checks).
    anchor: Anchor,
    /// What the last rebase cost, for [`last_rebase`](Self::last_rebase).
    last_rebase: Option<RebaseReport>,

    /// The GPU this window renders on, by name -- what a benchmarked setting is
    /// recorded against, so a different GPU is noticed.
    adapter_name: String,
    /// All resident node geometry in shared buffers, drawn with one indirect submit.
    arena: ChunkArena,
    /// Every resident node's water (issue #341), drawn with one direct
    /// draw after everything opaque; fed by the same uploads as `arena`.
    water: crate::water::WaterArena,
    /// What the caller last said of the frame's view of the water
    /// ([`set_water_view`](Self::set_water_view)): whether the eye is in
    /// it, and how far off the far terrain joins.
    water_view: crate::water::WaterView,
    /// The far terrain beyond the voxels (`docs/PROPOSAL_FAR_VIEW.md`): its
    /// patches are the caller's to choose ([`far_insert`](Self::far_insert),
    /// [`far_remove`](Self::far_remove)); this only culls and draws them.
    far: crate::far::FarTerrain,
    /// The trees on the far terrain (issue #433 item 1): the caller hands
    /// over each patch's ([`far_trees_insert`](Self::far_trees_insert));
    /// they go with the patch ([`far_remove`](Self::far_remove)).
    far_trees: crate::far_trees::FarTrees,
    /// How densely far trees stand, per trunk height, where every column
    /// may grow one ([`set_far_tree_density`](Self::set_far_tree_density)):
    /// what the far terrain's tint is worked out from, again for each
    /// screen height. Empty: no tint.
    far_tree_density: Vec<f32>,
    /// Trees beyond the first ring (issue #332, R2): which resident node
    /// contributed which instances, flattened into the two models' GPU
    /// instance buffers only when that set actually changes.
    trees: crate::trees::TreeArena,
    /// Whether the trees' instances are drawn: always, but for a
    /// measurement that asks what the ground alone shows
    /// ([`set_trees_shown`](Self::set_trees_shown)).
    trees_shown: bool,
    /// Streamed geometry waiting for its turn, drops included
    /// ([`crate::uploads`]): drained a share of each frame's time at a time
    /// ([`crate::uploads::upload_budget`]) to avoid upload spikes.
    uploads: Uploads<MeshedNode>,
    /// The bounds of the nodes the last [`drain_uploads`](Self::drain_uploads)
    /// stopped drawing -- the swaps that frame applied. Read by a measurement
    /// (`--bench flight`'s pops, issue #384); the renderer itself never looks.
    swapped_out: Vec<Aabb>,

    last_frame: Instant,
    visible_chunks: usize,
    frames: u32,
    last_report: Instant,

    /// Whether the F3 debug overlay is shown.
    show_debug: bool,
    /// Smoothed frame time in ms, for a stable on-screen FPS reading.
    frame_ms: f32,
    /// How long the frame in progress has been blocked getting a drawable and
    /// presenting -- under vsync, the wait for the display. Taken out of the
    /// frame time by the next [`update`](Self::update) ([`work_time`]).
    waited: std::time::Duration,
    /// A test's window that has no texture to give.
    #[cfg(test)]
    no_texture: bool,
    /// Smoothed CPU work per frame in ms: the frame time without `waited`.
    work_ms: f32,
    /// The window's GPU timing around the scene pass, where the backend has
    /// shown it works; `None` offscreen, without `TIMESTAMP_QUERY`, or once
    /// dropped (Metal, #267).
    gpu_timing: Option<WindowGpuTiming>,
    /// How far out geometry actually streams in, in blocks -- the caller's
    /// (`cubara-app`'s) idea of its own render radius, handed in each
    /// [`render`](Self::render) call rather than this crate guessing at one
    /// (`ARCHITECTURE.md` Rule 3: this crate knows nothing about
    /// `cubara_world`'s streaming schedule). Used to fade distance fog out
    /// at the actual edge of what is drawn -- `FAR_PLANE` alone would put
    /// the fog past where anything is, leaving the old hard edge exactly as
    /// visible as before this existed. Two radii while it moves
    /// ([`FogReach`], issue #491).
    fog_reach: FogReach,
    /// The light of the hour ([`Self::set_hour`]); `None` is
    /// [`Lighting::default`].
    hour: Option<Lighting>,
    sky_gradient: bool,
    /// The sky's clouds ([`Self::set_clouds`]).
    clouds: Option<crate::Clouds>,
    /// The distance morph's bands (issue #380's study), the caller's
    /// ([`set_morph`](Self::set_morph)); off until it says otherwise.
    morph: MorphParams,
    /// The ring schedule's bands, for which nodes stand late
    /// ([`set_late_bands`](Self::set_late_bands), issue #423): the caller's,
    /// whatever morph the frame draws; off until it says otherwise.
    late_bands: MorphParams,
    /// Where each level's morph is measured from instead of the camera --
    /// a measurement's ([`set_morph_eyes`](Self::set_morph_eyes)).
    morph_eyes: Option<[glam::DVec3; 4]>,
    /// A measurement's ([`hold_streaming`](Self::hold_streaming)): while
    /// set, a frame applies no upload, no drop and no slide.
    streaming_held: bool,
    /// What the last [`render`](Self::render) spent its time on
    /// ([`last_work`](Self::last_work)).
    last_work: RenderWork,
    /// The detail swaps sliding now (issue #380, R6; [`crate::fade`]): off
    /// until the caller sets a fade ([`set_swap_fade`](Self::set_swap_fade)).
    fades: Fades,
    /// The step the next frame moves every slide on by, handed in by the
    /// caller ([`advance_fades`](Self::advance_fades)): decision 4, time is
    /// passed in, not read.
    fade_step: std::time::Duration,
    /// What the last step of the slides asked for, reused frame to frame.
    fade_events: FadeStep,
    /// The trees of nodes still rising: they go in when the rise is complete
    /// (#380 amendment C).
    rising_trees: BTreeMap<NodeId, RisingTrees>,
    /// The nodes uploaded and not drawn
    /// ([`apply_node_updates_veiled`](Self::apply_node_updates_veiled),
    /// issue #465): empty in every frame but those of a box opening after a
    /// jump.
    veil: crate::veil::Veil,
}

/// A rising node's trees, kept until its rise is complete (#380 amendment
/// C): what [`crate::trees::TreeArena::insert`] takes, but the slot.
struct RisingTrees {
    origin: [i32; 3],
    model: crate::trees::TreeModel,
    trees: Vec<crate::trees::TreePlacement>,
    local_aabb: Aabb,
}

impl Renderer {
    /// Bring up the window's GPU surface/device/pipelines and return the
    /// renderer alongside the [`MeshAssets`] its texture array was built
    /// from -- the caller needs those to mesh nodes against the same
    /// registry/texture-layer mapping (`cubara_world::mesh`'s `registry`/
    /// `layer_of` parameters), and building the texture array twice would
    /// waste a real upload, so this is the one place it happens.
    ///
    /// Starts with nothing resident -- no `World`, no priming region. The
    /// caller streams the initial view in via
    /// [`apply_node_updates`](Self::apply_node_updates) exactly like every
    /// later frame.
    ///
    /// `choose_present` picks the present mode from the ones the surface
    /// offers. The policy is the caller's (`cubara-app`'s `present.rs`, from
    /// the frame-cap setting); this crate only guarantees the surface is never
    /// configured with a mode it did not list ([`offered_or_fifo`]).
    ///
    /// `time_gpu` asks for the GPU work reading ([`gpu_work_ms`](Self::gpu_work_ms))
    /// where the adapter has timestamps: pass-scoped timestamp writes on the
    /// scene pass, so a window that is itself a measurement says `false`.
    ///
    /// `palette` is what the world is made of ([`load_mesh_assets_in`]).
    pub fn new(
        window: Arc<Window>,
        camera: CameraPose,
        choose_present: impl FnOnce(&[wgpu::PresentMode]) -> wgpu::PresentMode,
        time_gpu: bool,
        arena_capacity: ArenaCapacity,
        palette: &materials::Palette,
    ) -> (Self, MeshAssets) {
        let size = window.inner_size();

        let instance = crate::new_instance();

        let surface = instance
            .create_surface(window.clone())
            .expect("create surface");

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .expect("no suitable GPU adapter");

        log::info!("GPU: {:?}", adapter.get_info());
        let adapter_name = adapter.get_info().name;

        let (features, multi_draw) = gpu_driven_features(&adapter);
        log::info!("multi_draw_indirect: {multi_draw}");

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cubara-device"),
            required_features: features,
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .expect("request device");

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            // **Named explicitly** rather than asked for. `AutoVsync` and
            // `AutoNoVsync` are *requests*: the backend resolves them to a
            // concrete mode and never says which, and reading
            // `config.present_mode` back gives you the request again, so a log
            // line there prints your own question. On this project's Mac the
            // window sat at exactly 60 while `--bench` reached 1,100 -- and
            // `--bench` never presents at all (`bench.rs` asks for an adapter
            // with `compatible_surface: None`), so the two were never measuring
            // the same thing.
            //
            // Choosing from what the surface actually offers means the answer is
            // in `present_mode` instead of hidden behind a word.
            present_mode: offered_or_fifo(choose_present(&caps.present_modes), &caps.present_modes),
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            // `Auto` reproduces wgpu's pre-30 behaviour exactly (srgb, or
            // ExtendedSrgbLinear for an fp16 surface) -- no HDR/wide-gamut
            // opt-in here.
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        log::info!(
            "surface present modes offered: {:?}; chose {:?}",
            caps.present_modes,
            config.present_mode
        );
        surface.configure(&device, &config);

        let (width, height) = (config.width, config.height);
        let target = Target::Window {
            window,
            surface,
            config,
            present_modes: caps.present_modes,
        };
        Self::with_target(
            target,
            (device, queue, multi_draw),
            adapter_name,
            (format, width, height),
            camera,
            time_gpu,
            (arena_capacity, palette),
        )
    }

    /// The same renderer with no window: every frame goes to a `width` x
    /// `height` texture, read back with [`read_frame`](Self::read_frame).
    /// `None` when there is no GPU to render on.
    ///
    /// **The game's renderer, not a copy of it.** A measurement of what a
    /// player sees while the world streams in (`--bench flight`) has to go
    /// through the upload pacing, the far terrain's hole and the fog exactly
    /// as the window does; a second renderer built for the purpose would
    /// measure itself.
    pub fn offscreen(
        width: u32,
        height: u32,
        camera: CameraPose,
        arena_capacity: ArenaCapacity,
    ) -> Option<(Self, MeshAssets)> {
        let palette = materials::Palette::default();
        Self::offscreen_in(width, height, camera, arena_capacity, &palette)
    }

    /// [`offscreen`](Self::offscreen) for the game's own world, in what the window draws
    /// it in ([`Palette::GAME`](materials::Palette::GAME)).
    pub fn offscreen_of_the_game(
        width: u32,
        height: u32,
        camera: CameraPose,
        arena_capacity: ArenaCapacity,
    ) -> Option<(Self, MeshAssets)> {
        let palette = materials::Palette::GAME;
        Self::offscreen_in(width, height, camera, arena_capacity, &palette)
    }

    /// [`offscreen`](Self::offscreen) in a world made of `palette`.
    fn offscreen_in(
        width: u32,
        height: u32,
        camera: CameraPose,
        arena_capacity: ArenaCapacity,
        palette: &materials::Palette,
    ) -> Option<(Self, MeshAssets)> {
        let instance = crate::new_instance();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let adapter_name = adapter.get_info().name;
        let (features, multi_draw) = gpu_driven_features(&adapter);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cubara-offscreen-device"),
            required_features: features,
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .ok()?;
        let color = offscreen_color(&device, width, height);
        Some(Self::with_target(
            Target::Offscreen {
                color,
                width,
                height,
            },
            (device, queue, multi_draw),
            adapter_name,
            (OFFSCREEN_FORMAT, width, height),
            camera,
            // A measurement's renderer is left exactly as it was.
            false,
            (arena_capacity, palette),
        ))
    }

    /// Everything past the target: the scene, the arena, the far terrain.
    fn with_target(
        target: Target,
        (device, queue, multi_draw): (wgpu::Device, wgpu::Queue, bool),
        adapter_name: String,
        (format, width, height): (wgpu::TextureFormat, u32, u32),
        camera: CameraPose,
        time_gpu: bool,
        (arena_capacity, palette): (ArenaCapacity, &materials::Palette),
    ) -> (Self, MeshAssets) {
        let (mesh_assets, tex_view, tex_sampler) = load_mesh_assets_in(&device, &queue, palette);
        let tree_models = load_tree_models(&device, &queue, &mesh_assets);
        // Same `assets/structures` read `load_tree_models` already did
        // internally (it has no way to hand the registry back out) -- cheap,
        // and the one place the tree arena learns which heights there are
        // models of, and how far a tree instance reaches from its own
        // position (issue #332's culling box).
        let tree_shapes = crate::trees::TreeShapes::of(&mesh_assets.structures);
        let scene = SceneRenderer::new(
            &device,
            &queue,
            format,
            width,
            height,
            &tex_view,
            &tex_sampler,
            tree_models,
            mesh_assets.water_paint(cubara_voxel::WaterLook::GAME),
        );

        let aspect = width as f32 / height as f32;
        // The anchor for the first eye; `update` moves it as the eye does.
        let anchor = anchor::anchor_for(camera.eye);
        let frustum = Frustum::from_view_proj(camera.view_proj(aspect, anchor));

        let arena = ChunkArena::new(&device, multi_draw, anchor, arena_capacity);
        let water = crate::water::WaterArena::new(&device, anchor);
        let far = crate::far::FarTerrain::new(
            &device,
            &queue,
            (FAR_PATCH_CAPACITY, FAR_FACE_CAPACITY),
            anchor,
        );
        let far_trees = load_far_trees(&device, &queue, &mesh_assets, anchor);

        // GPU work for F3, only where it was asked for (the game's window).
        let gpu_timing = wants_gpu_timing(
            time_gpu,
            device.features().contains(wgpu::Features::TIMESTAMP_QUERY),
        )
        .then(|| WindowGpuTiming {
            timer: crate::gpu_timer::GpuTimer::new(&device, &queue, WINDOW_GPU_SLOTS),
            frame: 0,
            valid: 0,
            invalid: 0,
            smoothed_ms: 0.0,
            ms: None,
        });

        let renderer = Self {
            target,
            device,
            queue,
            scene,
            frustum,
            anchor,
            last_rebase: None,
            adapter_name,
            arena,
            water,
            water_view: crate::water::WaterView::default(),
            far,
            far_trees,
            far_tree_density: Vec::new(),
            trees: crate::trees::TreeArena::new(tree_shapes, anchor),
            trees_shown: true,
            uploads: Uploads::new(),
            swapped_out: Vec::new(),
            last_frame: Instant::now(),
            visible_chunks: 0,
            frames: 0,
            last_report: Instant::now(),
            // Off by default (F3 to show it, `toggle_debug`) -- the overlay
            // is a debug HUD, not something every player should see on
            // launch, and `--bench`'s new `--overlay` flag (default off, for
            // the same reason) is what actually exercises this text draw
            // path off the GPU-bound-vs-submit-bound question it was added
            // for.
            show_debug: false,
            frame_ms: 0.0,
            waited: std::time::Duration::ZERO,
            #[cfg(test)]
            no_texture: false,
            work_ms: 0.0,
            gpu_timing,
            // `0.0`, not a guessed distance: `Lighting::fog_range(0.0)` is
            // `(0.0, 0.0)`, i.e. fog off, which is the honest state before
            // the first `render()` call tells this how far streaming
            // actually reaches.
            fog_reach: FogReach::at_rest(0.0),
            hour: None,
            sky_gradient: crate::sky::GRADIENT,
            clouds: None,
            morph: MorphParams::OFF,
            late_bands: MorphParams::OFF,
            morph_eyes: None,
            streaming_held: false,
            last_work: RenderWork::default(),
            fades: Fades::new(),
            fade_step: std::time::Duration::ZERO,
            fade_events: FadeStep::default(),
            rising_trees: BTreeMap::new(),
            veil: crate::veil::Veil::default(),
        };
        (renderer, mesh_assets)
    }

    /// The device and queue backing this renderer -- what a caller needs to
    /// mesh nodes against the same GPU context (e.g. resolving texture
    /// layers via the [`MeshAssets`] returned alongside this renderer by
    /// [`new`](Self::new)), without this crate needing to know why.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The GPU this window renders on.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// The render anchor the last [`render`](Self::render) drew against
    /// ([`crate::anchor`]).
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// What the most recent anchor rebase cost, or `None` if this renderer
    /// has never rebased. How issue #379 decision 2's bound ("the rebase
    /// frame's own work is <= 1 ms") is measured: `tests/offscreen.rs`'s
    /// ignored `rebase_cost_report` fills the arena and the far terrain,
    /// teleports across a grid line and prints this.
    pub fn last_rebase(&self) -> Option<RebaseReport> {
        self.last_rebase
    }

    /// What the last [`render`](Self::render) spent its time on, phase by
    /// phase (issue #454): how `--bench flight` tells which part of a long
    /// frame's render took the time.
    pub fn last_work(&self) -> RenderWork {
        self.last_work
    }

    /// Upload a far-terrain patch; `None` when every slot is taken.
    pub fn far_insert(&mut self, patch: crate::far::FarPatch<'_>) -> Option<crate::far::FarSlot> {
        self.far.insert(&self.queue, patch)
    }

    /// Upload a patch drawn as `role` ([`crate::far::FarRole`]): a
    /// stand-in for voxel nodes not drawn yet is drawn inside the voxels'
    /// box, behind anything drawn there; `None` when every slot is taken.
    pub fn far_insert_as(
        &mut self,
        patch: crate::far::FarPatch<'_>,
        role: crate::far::FarRole,
    ) -> Option<crate::far::FarSlot> {
        self.far.insert_as(&self.queue, patch, role)
    }

    /// Upload a patch made ready off the main thread
    /// ([`crate::far::PreparedPatch::of`]), drawn as `role`: only the write
    /// is left here (#454); `None` when every slot is taken.
    pub fn far_insert_prepared(
        &mut self,
        prepared: &crate::far::PreparedPatch,
        role: crate::far::FarRole,
    ) -> Option<crate::far::FarSlot> {
        self.far.insert_prepared(&self.queue, prepared, role)
    }

    /// Stop drawing a far-terrain patch -- and its trees -- and free its
    /// slot.
    pub fn far_remove(&mut self, slot: crate::far::FarSlot) {
        self.far.remove(slot);
        self.far_trees.remove(slot.id());
    }

    /// The trees standing on the far patch in `slot` (issue #433 item 1),
    /// replacing any it had: drawn while the patch is, and removed with it
    /// ([`far_remove`](Self::far_remove)).
    pub fn far_trees_insert(
        &mut self,
        slot: crate::far::FarSlot,
        trees: Vec<crate::far_trees::FarTreePlacement>,
    ) {
        self.far_trees.insert(slot.id(), trees);
    }

    /// How densely trees stand, per trunk height (in the order of the oak's
    /// heights), in trees a square block where every column may grow one
    /// (`cubara_world::far_trees::density`): what the far terrain's tops
    /// show of the trees no longer drawn one by one. Empty: bare ground.
    pub fn set_far_tree_density(&mut self, density: &[f32]) {
        self.far_tree_density = density.to_vec();
        self.apply_far_tree_tint();
    }

    /// The far terrain's tint, for the density given and this screen.
    fn apply_far_tree_tint(&mut self) {
        let tint = (!self.far_tree_density.is_empty()).then(|| {
            crate::far_trees::FarTreeTint::new(&self.far_tree_density, self.far_trees.stand_ins())
        });
        let px = crate::far_trees::px_per_block(self.size().1);
        self.far.set_tree_tint(&self.queue, tint.as_ref(), px);
    }

    /// Far trees handed to the GPU in the last frame (those in reach on the
    /// squares in view, [`crate::far_trees::FarTrees::handed`]), and held.
    pub fn far_trees_counts(&self) -> (usize, usize) {
        (self.far_trees.handed(), self.far_trees.len())
    }

    /// Draw `trees` as the trees of the far terrain's stand-in for a strip
    /// still loading, in place of any it drew (#459,
    /// [`crate::TreeArena::set_standin`]): the trees the strip's nodes of
    /// `level` will draw with `model`. Empty: none.
    pub fn set_standin_trees(
        &mut self,
        level: u32,
        model: crate::trees::TreeModel,
        trees: Vec<crate::trees::TreePlacement>,
    ) {
        self.trees.set_standin(level, model, trees);
    }

    /// How many trees the far terrain's stand-in draws
    /// ([`set_standin_trees`](Self::set_standin_trees)).
    pub fn standin_trees(&self) -> usize {
        self.trees.standin_trees()
    }

    /// The far terrain's hole and colour; a tree whose ground is in the hole
    /// is the voxels' to draw.
    pub fn set_far_params(&mut self, params: crate::far::FarParams) {
        self.far.set_params(&self.queue, params);
        self.far_trees.set_hole(params.hole);
    }

    /// Whether any of the far terrain can be seen from where the eye is
    /// ([`crate::far::FarTerrain::set_shown`]): while it cannot, none of it
    /// is culled or drawn.
    pub fn set_far_shown(&mut self, shown: bool) {
        self.far.set_shown(shown);
    }

    /// Clear frames to `color` instead of the sky -- see
    /// [`SceneRenderer::set_clear_color`]. For measurement only.
    pub fn set_clear_color(&mut self, color: wgpu::Color) {
        self.scene.set_clear_color(color);
    }

    /// Whether the trees' instances (levels 1 to 3, and the far terrain's
    /// trees, issue #433 item 1; level 0's trees are blocks in its meshes
    /// and stay) are drawn: the ground alone, with `false`. For measurement
    /// only -- the settled-frame check tells a hole in the ground from sky
    /// under a canopy by it (issue #461).
    pub fn set_trees_shown(&mut self, shown: bool) {
        self.trees_shown = shown;
    }

    /// Meshes handed over and not yet uploaded: still to appear on screen.
    pub fn uploads_pending(&self) -> usize {
        self.uploads.len()
    }

    /// The nodes whose mesh is among [`uploads_pending`]
    /// (Self::uploads_pending): drawn by nothing of their own yet -- what they
    /// replace is drawn until they are in. In the order they go up.
    pub fn uploading(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.uploads.inserting()
    }

    /// Every node in the arena, and whether it is on its way out: a detail
    /// swap that slides or dissolves draws what it replaces until it is over.
    /// For a measurement (issue #492).
    pub fn resident_nodes(&self) -> impl Iterator<Item = (NodeId, bool)> + '_ {
        self.arena.ids().map(|id| (id, self.fades.leaving(id)))
    }

    /// The world-space bounds of every node the last frame stopped drawing:
    /// the swaps it applied, the point where the outgoing nodes leave
    /// ([`crate::uploads`]). What `--bench flight` measures a pop against
    /// (issue #384). Empty on a frame that dropped nothing.
    pub fn swapped_out(&self) -> &[Aabb] {
        &self.swapped_out
    }

    /// Far-terrain patches drawn in the last frame.
    pub fn far_drawn(&self) -> u32 {
        self.far.drawn()
    }

    /// Apply a batch of streaming updates the caller has already decided on:
    /// queue `meshed`'s geometry for upload (paced by
    /// [`drain_uploads`](Self::drain_uploads), called every
    /// [`render`](Self::render)), and drop `to_unload`'s once those have gone
    /// up -- never before, so a node and what replaces it never leave the
    /// screen empty between them ([`crate::uploads`]). This is the entire
    /// streaming surface the renderer exposes -- *which* nodes to load/unload
    /// is the caller's decision (`ARCHITECTURE.md` §1); an edit is no
    /// different from ordinary streaming from here, just a single-node update.
    ///
    /// **A swap slides** once a fade is set ([`set_swap_fade`](Self::set_swap_fade);
    /// issue #380, R6): a mesh with a [`rise`](MeshedNode::rise) comes in
    /// that far below its place and rises, and a [`Leaving`] with a `sink`
    /// holds and then sinks that far before it goes ([`crate::fade`]). One
    /// made from a bare [`NodeId`] leaves at once, as every drop did before.
    ///
    /// Every mesh handed over this way is to be drawn:
    /// [`apply_node_updates_veiled`](Self::apply_node_updates_veiled) with
    /// nothing veiled.
    pub fn apply_node_updates(
        &mut self,
        to_unload: impl IntoIterator<Item = Leaving>,
        meshed: impl IntoIterator<Item = MeshedNode>,
    ) {
        self.apply_node_updates_veiled(to_unload, meshed, |_| false);
    }

    /// [`apply_node_updates`](Self::apply_node_updates), **each mesh saying
    /// whether its node is uploaded without being drawn** (issue #465,
    /// [`crate::veil`]): a node `veiled` names is left out of every frame,
    /// its trees too, from now -- before it is placed, so it is never drawn
    /// in between -- until [`unveil_nodes`](Self::unveil_nodes) names it, or
    /// a later mesh of it is handed over to be drawn. A veiled node that
    /// leaves is forgotten when it is gone from the arena -- after its
    /// slide, if it has one.
    ///
    /// **And every other mesh is out from behind the veil**, whatever an
    /// earlier one of its id was: a node can be handed over again before
    /// its drop has applied, or while it slides out, and that drop then
    /// never comes ([`crate::veil`]). The veil of a node is what its latest
    /// mesh said, so the caller's set of veiled nodes and this one cannot
    /// part ways.
    ///
    /// For ground something else still draws: after a jump the far terrain
    /// stands in the voxels' box until the voxels round the camera are
    /// complete, and a node meshed beyond them waits behind the veil. The
    /// caller decides which nodes and for how long; drawn once, a node is
    /// the caller's to keep drawn.
    pub fn apply_node_updates_veiled(
        &mut self,
        to_unload: impl IntoIterator<Item = Leaving>,
        meshed: impl IntoIterator<Item = MeshedNode>,
        veiled: impl Fn(NodeId) -> bool,
    ) {
        let veil = &mut self.veil;
        self.uploads.push(
            to_unload,
            meshed.into_iter().map(|node| {
                veil.arrive(node.id, veiled(node.id));
                (node.id, node)
            }),
        );
    }

    /// Draw these nodes from the next frame on, veiled when they were
    /// handed over
    /// ([`apply_node_updates_veiled`](Self::apply_node_updates_veiled)):
    /// the ones already uploaded all in that one frame, whatever order they
    /// arrived in.
    pub fn unveil_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        for id in ids {
            self.veil.unveil(id);
            self.water.set_veiled(&self.queue, id, false);
        }
    }

    /// Leave these nodes, drawn so far, out of every frame from the next one
    /// on, all in that one frame: [`unveil_nodes`](Self::unveil_nodes) the
    /// other way. For ground something else takes over for a while: a short
    /// jump gives what it keeps of the voxels' old box back to the far
    /// terrain in the frame that draws there (issue #465). What a *mesh* of
    /// such a node says when it is handed over later still goes before this
    /// ([`apply_node_updates_veiled`](Self::apply_node_updates_veiled)).
    pub fn veil_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        for id in ids {
            self.veil.veil(id);
            self.water.set_veiled(&self.queue, id, true);
        }
    }

    /// How many nodes are veiled
    /// ([`apply_node_updates_veiled`](Self::apply_node_updates_veiled)).
    pub fn veiled_nodes(&self) -> usize {
        self.veil.len()
    }

    /// Slide every detail swap from now on over `fade`, both halves (issue
    /// #380, R6; [`crate::fade::FADE`] is the game's); zero, the default,
    /// swaps at once. A caller that sets one hands every frame's step in
    /// with [`advance_fades`](Self::advance_fades), or nothing that slides
    /// ever settles.
    pub fn set_swap_fade(&mut self, fade: std::time::Duration) {
        self.fades.set_fade(fade);
    }

    /// Dissolve the detail swaps, as the game does, or slide them, as a new
    /// renderer does until it is told (issue #492; [`crate::dissolve`]). With
    /// [`Transition::Dither`] a swap's old and new nodes are both drawn for
    /// the fade ([`set_swap_fade`](Self::set_swap_fade)), each pixel showing
    /// one of them by an ordered-dither mask, and nothing is lowered or raised.
    /// Set before any node is handed over. The distance morph is the
    /// caller's to leave off ([`set_morph`](Self::set_morph)): dissolving,
    /// every level is drawn at its own heights.
    pub fn set_transition(&mut self, transition: crate::Transition) {
        self.fades.set_transition(transition);
        if transition == crate::Transition::Dither {
            self.scene.enable_dissolve(&self.device);
        }
    }

    /// Where `id` shows now ([`crate::dissolve`]): `[1, 0]` for a node not
    /// dissolving. What a test of the mask reads.
    #[doc(hidden)]
    pub fn cover_of(&self, id: NodeId) -> [f32; 2] {
        self.arena.cover(id)
    }

    /// Draws of dissolving nodes in the last frame (issue #492): what the
    /// doubled draw of a fade costs is these.
    pub fn dissolving_draws(&self) -> u32 {
        self.arena.dissolving_draws()
    }

    /// The wall-clock step of the frame about to be drawn, for the slides
    /// (decision 4 of #380: time is passed in, not read). The game hands in
    /// its frame's `dt`, a measurement a fixed step. Added up until the
    /// next [`render`](Self::render) takes it.
    pub fn advance_fades(&mut self, step: std::time::Duration) {
        self.fade_step += step;
    }

    /// Nodes sliding now (#380): what a settled frame waits for, besides
    /// the uploads.
    pub fn fades_pending(&self) -> usize {
        self.fades.len()
    }

    /// Leaving nodes still in their hold (#380): drawn at full height
    /// beside what replaces them -- where a measurement looks for the two
    /// coplanar.
    pub fn fades_holding(&self) -> usize {
        self.fades.holding()
    }

    /// Hold leaving nodes `bias` blocks below full height instead of
    /// [`crate::HOLD_BIAS`]: #380 decision 2's 0.01, which the lead's
    /// amendment of 2026-12-01 set to 0 because it opens a see-through slit.
    /// Only for the test that shows that slit; never the game.
    #[doc(hidden)]
    pub fn set_hold_bias(&mut self, bias: f32) {
        self.fades.set_bias(bias);
    }

    /// Drop every node at once and forget everything still queued: the
    /// streamed world is gone (New World), so neither what is drawn nor what
    /// is waiting to be drawn may outlive it. **Not** a swap
    /// ([`apply_node_updates`](Self::apply_node_updates)): the replacement is
    /// of different terrain, and the new world's nodes reuse the old ones'
    /// ids, so a queued drop would land on the new geometry.
    pub fn clear_nodes(&mut self) {
        self.uploads.clear();
        self.arena.clear();
        self.water.clear(&self.queue);
        self.trees.clear();
        self.fades.clear();
        self.rising_trees.clear();
        self.veil.clear();
    }

    /// The arena's size now: what the selection it has to hold needs
    /// (issue #434), and how often it was too small.
    pub fn arena_usage(&self) -> crate::ArenaUsage {
        self.arena.usage()
    }

    /// How much water is resident, and how often the water arena was too
    /// small for a node's (issue #341).
    pub fn water_usage(&self) -> crate::water::WaterUsage {
        self.water.usage()
    }

    /// Draw from now on with the light of the hour `t`, the share of a day
    /// (0 = midnight, [`crate::sky::Sky::at`]). It goes into the frame's
    /// uniform: no pipeline is built. Never called, the light is
    /// [`Lighting::default`].
    pub fn set_hour(&mut self, t: f32) {
        self.hour = Some(
            crate::sky::Sky::at(t)
                .with_sky_gradient(self.sky_gradient)
                .with_clouds(self.clouds),
        );
    }

    /// Whether the hours set from now on have the sky's colour gradient
    /// ([`crate::sky::GRADIENT`] unless told).
    pub fn set_sky_gradient(&mut self, on: bool) {
        self.sky_gradient = on;
    }

    /// The clouds of the hours set from now on; none unless told.
    pub fn set_clouds(&mut self, clouds: Option<crate::Clouds>) {
        self.clouds = clouds;
    }

    /// What the frames from now on are told of their view of the water
    /// (issue #341): whether the eye is in water -- the world's to say, and
    /// the caller asks it -- and how far from the eye the far terrain takes
    /// over from the voxels, which is the caller's ring schedule's to say
    /// (Rule 3).
    pub fn set_water_view(&mut self, view: crate::water::WaterView) {
        self.water_view = view;
    }

    /// Draw moving water with `look` from the next frame on, instead of the
    /// game's: `--water-look`'s, or a picture's to compare. Builds pipelines,
    /// so not for a frame in play.
    pub fn set_water_look(&mut self, look: cubara_voxel::WaterLook) {
        self.scene.set_water_look(&self.device, look);
    }

    /// Make the arena over for a selection that needs `capacity` -- the
    /// settings changed. Empties the world as [`clear_nodes`](Self::clear_nodes)
    /// does (what was resident, queued, or drawn as trees is gone), so the
    /// caller streams the selection in again, as for a new world.
    pub fn set_arena_capacity(&mut self, capacity: ArenaCapacity) {
        self.uploads.clear();
        self.trees.clear();
        self.fades.clear();
        self.rising_trees.clear();
        self.veil.clear();
        self.arena.reset_with_capacity(&self.device, capacity);
        self.water.clear(&self.queue);
    }

    /// The window this renders to. Only the game asks, and the game always
    /// has one: an [`offscreen`](Self::offscreen) renderer is a measurement's.
    pub fn window(&self) -> &Window {
        match &self.target {
            Target::Window { window, .. } => window,
            Target::Offscreen { .. } => panic!("an offscreen renderer has no window"),
        }
    }

    /// The surface's current size in pixels -- what screen-space layout needs.
    pub fn size(&self) -> (u32, u32) {
        match &self.target {
            Target::Window { config, .. } => (config.width, config.height),
            Target::Offscreen { width, height, .. } => (*width, *height),
        }
    }

    /// The present mode a window surface was configured with; `None` offscreen.
    pub fn present_mode(&self) -> Option<wgpu::PresentMode> {
        match &self.target {
            Target::Window { config, .. } => Some(config.present_mode),
            Target::Offscreen { .. } => None,
        }
    }

    /// Choose the window's present mode again -- the frame cap was toggled --
    /// and reconfigure the surface when the answer changed. Nothing offscreen.
    pub fn choose_present_mode(
        &mut self,
        choose: impl FnOnce(&[wgpu::PresentMode]) -> wgpu::PresentMode,
    ) {
        let Target::Window {
            surface,
            config,
            present_modes,
            ..
        } = &mut self.target
        else {
            return;
        };
        let mode = offered_or_fifo(choose(present_modes), present_modes);
        if mode != config.present_mode {
            config.present_mode = mode;
            surface.configure(&self.device, config);
            log::info!("present mode now {mode:?}");
        }
    }

    /// Ask the window's surface to queue at most `frames` frames ahead of the
    /// display (`desired_maximum_frame_latency`, 2 unless asked) and
    /// reconfigure it when that changed; nothing offscreen. One of #501's
    /// levers, measured by `--bench walk --window --frame-latency N`. The
    /// backend treats it as a hint and may clamp it.
    pub fn set_frame_latency(&mut self, frames: u32) {
        let Target::Window {
            surface, config, ..
        } = &mut self.target
        else {
            return;
        };
        let frames = frames.max(1);
        if frames != config.desired_maximum_frame_latency {
            config.desired_maximum_frame_latency = frames;
            surface.configure(&self.device, config);
            log::info!("surface frame latency now {frames}");
        }
    }

    /// Smoothed CPU work per frame in ms: the frame time without the wait for
    /// the display ([`work_time`]).
    pub fn work_ms(&self) -> f32 {
        self.work_ms
    }

    /// Smoothed GPU time of the scene pass in ms, once the backend's timing
    /// has been shown to work; `None` before that and where it does not.
    pub fn gpu_work_ms(&self) -> Option<f32> {
        self.gpu_timing.as_ref().and_then(|g| g.ms)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        match &mut self.target {
            // Already this size: winit may say so twice (a direct resize, then
            // its `Resized`), and a pipeline rebuild is not free.
            Target::Window { config, .. } if (config.width, config.height) == (width, height) => {
                return;
            }
            Target::Window {
                surface, config, ..
            } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
            }
            Target::Offscreen {
                color,
                width: w,
                height: h,
            } => {
                *color = offscreen_color(&self.device, width, height);
                (*w, *h) = (width, height);
            }
        }
        let rebuilding = std::time::Instant::now();
        self.scene.resize(&self.device, width, height);
        // A tree's size on screen is the screen's: the tint fades by it.
        self.apply_far_tree_tint();
        log::info!(
            "resize to {width}x{height}: depth and mesh pipeline rebuilt in {:.2} ms",
            rebuilding.elapsed().as_secs_f64() * 1e3
        );
    }

    /// The last frame an [`offscreen`](Self::offscreen) renderer drew, as
    /// pixels; `None` for a window's, which is on the screen instead.
    pub fn read_frame(&self) -> Option<crate::headless::Frame> {
        let Target::Offscreen {
            color,
            width,
            height,
        } = &self.target
        else {
            return None;
        };
        Some(crate::headless::read_texture(
            &self.device,
            &self.queue,
            color,
            *width,
            *height,
        ))
    }

    /// Upload queued nodes from [`apply_node_updates`](Self::apply_node_updates)
    /// for as long as [`crate::uploads::upload_budget`] allows after a frame
    /// of `last_frame` (and at least [`MIN_UPLOADS_PER_FRAME`]), so a caller
    /// handing over a whole ring's worth of newly-streamed nodes at once
    /// doesn't spike the frame time -- and drop the ones whose turn has come. Called every
    /// [`render`](Self::render); a node's old geometry (if any) stays drawn
    /// until its queued replacement's turn comes up.
    ///
    /// The ordering/dependency logic (what may apply when, and what happens
    /// when the arena is full -- #390) lives in [`Uploads::drain`]; this is
    /// just the GPU-touching half of it, through the local `ArenaSink`
    /// below.
    fn drain_uploads(&mut self, last_frame: std::time::Duration, work: &mut RenderWork) {
        puffin::profile_function!();
        let started = Instant::now();
        let budget = crate::uploads::upload_budget(last_frame);
        let mut sink = ArenaSink {
            arena: &mut self.arena,
            water: &mut self.water,
            trees: &mut self.trees,
            queue: &self.queue,
            swapped_out: &mut self.swapped_out,
            fades: &mut self.fades,
            rising_trees: &mut self.rising_trees,
            veil: &mut self.veil,
            room: true,
            placed: 0,
            placed_bytes: 0,
            removed: 0,
        };
        self.uploads.drain(
            MIN_UPLOADS_PER_FRAME,
            || started.elapsed() >= budget,
            &mut sink,
        );
        work.uploaded_nodes = sink.placed;
        work.uploaded_bytes = sink.placed_bytes;
        work.dropped_nodes += sink.removed;
        // What the slides and the uploads lowered or raised this frame, in
        // one write (#380's cost).
        work.lifts = self.arena.flush_lifts(&self.queue);
        self.arena.flush_covers(&self.queue);
        work.uploads = started.elapsed();
        // Not re-filtered by the frustum here -- `self.trees.prepare` does
        // that once per frame, alongside `self.arena.prepare` (issue #332
        // decision 2), since only *drawn* (frustum-visible) nodes may
        // contribute, and residency alone (what this function tracks) says
        // nothing about that.
    }

    /// The texture this frame is drawn into, with how long the window took to
    /// give it, or `None` when the window has none: covered, minimised, in the
    /// middle of a resize.
    fn acquire(
        &mut self,
        work: &mut RenderWork,
    ) -> Option<(
        Option<(wgpu::SurfaceTexture, std::time::Duration)>,
        wgpu::TextureView,
    )> {
        #[cfg(test)]
        if self.no_texture {
            return None;
        }
        match &self.target {
            Target::Window {
                surface, config, ..
            } => {
                let acquiring = std::time::Instant::now();
                let frame = match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                    // Covered: the surface is as good as it was.
                    wgpu::CurrentSurfaceTexture::Occluded => return None,
                    // Lost, outdated or timed out (e.g. during resize):
                    // reconfigure and skip.
                    wgpu::CurrentSurfaceTexture::Timeout
                    | wgpu::CurrentSurfaceTexture::Outdated
                    | wgpu::CurrentSurfaceTexture::Lost
                    | wgpu::CurrentSurfaceTexture::Validation => {
                        surface.configure(&self.device, config);
                        return None;
                    }
                };
                let acquire = acquiring.elapsed();
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                Some((Some((frame, acquire)), view))
            }
            Target::Offscreen { color, .. } => {
                // A measurement reads every frame back, so each must be drawn
                // with the lighting it was asked for -- the window lets the
                // pipeline catch up a frame or two late instead.
                let waiting = Instant::now();
                self.scene.wait_for_lighting_rebuild();
                work.lighting_wait = waiting.elapsed();
                Some((
                    None,
                    color.create_view(&wgpu::TextureViewDescriptor::default()),
                ))
            }
        }
    }

    /// `hud` is plain data the caller reduces its state to -- this crate never
    /// learns what an item is, or what hurt the player (Rule 3). `fog_reach`
    /// is how far the caller's own streaming actually reaches (`ARCHITECTURE.md`
    /// Rule 3 again: this crate has no schedule of its own to derive it from) --
    /// used only to fade distance fog out at that real edge. A plain `f32`
    /// is a reach that is not moving; one that is, is a [`FogReach`].
    ///
    /// Returns when `present` returned and how long the acquire took, for a
    /// window frame that was presented; `None` offscreen or when the surface
    /// had no texture to give (the frame was skipped).
    pub fn render(
        &mut self,
        camera: CameraPose,
        selected_block: Option<[i32; 3]>,
        cracking: Option<([i32; 3], f32)>,
        players: &[crate::figure::PlayerView],
        hud: crate::scene::Hud<'_>,
        fog_reach: impl Into<FogReach>,
    ) -> Option<Presented> {
        let crate::scene::Hud {
            hotbar,
            panel,
            health,
            breath,
            crosshair,
            menu,
        } = hud;
        crate::profiling::Profiler::new_frame();
        puffin::profile_function!();
        let mut work = RenderWork::default();
        self.fog_reach = fog_reach.into();
        self.update(camera, &mut work);
        self.read_gpu_timing();

        let Some((frame, view)) = self.acquire(&mut work) else {
            // The game goes on while its window is covered: the streaming and
            // `update` have queued this frame's writes, and only a submit sends
            // them. Without it they pile up for as long as nobody looks:
            // 24 GB in six minutes took a Mac down (2026-12-16).
            self.queue.submit([]);
            return None;
        };

        // CPU frustum-cull + upload the indirect draw list before the pass begins.
        // The fog the mesh's vertex stage carries, if this frame's is not
        // the pipeline's ([`FogReach::vertex_range`]): asked here, after an
        // offscreen frame has waited for its pipeline, so a measurement's
        // frame at rest is never flagged.
        if let Some(range) = self.fog_reach.vertex_range(self.scene.lighting_landed()) {
            self.scene.set_moving_fog(&self.queue, range);
        }
        let culling = Instant::now();
        let draw_count = self
            .arena
            .prepare_veiled(&self.queue, &self.frustum, &self.veil);
        self.visible_chunks = self.arena.visible_nodes() as usize;
        work.resident_nodes = self.arena.len() as u32;
        work.drawn_nodes = self.arena.visible_nodes();
        work.fading_nodes = self.fades.len() as u32;
        work.dissolving_draws = self.arena.dissolving_draws();
        let far_culling = Instant::now();
        work.cull = far_culling - culling;
        self.far
            .prepare(&self.queue, &self.frustum, camera.relative_eye(self.anchor));
        let listing_trees = Instant::now();
        work.far_cull = listing_trees - far_culling;
        // The far trees in reach (issue #433 item 1), counted with the other
        // trees' instance lists: worked out and uploaded only when they can
        // have changed, so a standing eye picks the squares it sees alone.
        // Not while none of the far terrain can be seen (#424): the trees
        // stand on it, and are neither worked out nor drawn (#477).
        let screen_height = self.size().1;
        if self.far.shown() {
            self.far_trees.prepare(
                &self.device,
                &self.queue,
                (&self.frustum, camera.relative_eye(self.anchor)),
                self.anchor,
                screen_height,
            );
        }
        // Trees beyond the first ring (issue #332 decision 2): the same
        // frustum, re-filtering which resident node's trees actually draw
        // this frame. Its list is written again only when the nodes in view
        // changed, in one copy (#392; `TreeArena::last_work` says what a
        // frame's cost).
        self.trees.prepare_veiled(
            &self.device,
            &self.queue,
            &self.frustum,
            self.arena.late(),
            &self.veil,
        );
        let encoding = Instant::now();
        work.trees = encoding - listing_trees;

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });
        // This frame's timestamp slot, or none while every slot is still in
        // flight: skip the reading rather than wait for one.
        if let Some(g) = self.gpu_timing.as_mut() {
            g.frame += 1;
        }
        let gpu_slot = self
            .gpu_timing
            .as_ref()
            .and_then(|g| g.timer.write_slot(g.frame).map(|slot| (&g.timer, slot)));

        {
            puffin::profile_scope!("encode-pass");
            // The pause menu/console take priority over the F3 debug text --
            // both are "read this instead of the world", and there is
            // nothing useful about overlapping them.
            let overlay = match menu {
                Some(text) => Some(text.to_string()),
                None => self.show_debug.then(|| self.debug_text(camera)),
            };
            work.encoded = self.scene.encode_scene(
                &self.device,
                &self.queue,
                &mut encoder,
                &view,
                SceneFrame {
                    arena: &self.arena,
                    draw_count,
                    anchor: self.anchor,
                    selected_block,
                    cracking,
                    players,
                    far: Some(&self.far),
                    // The far terrain's trees are trees' instances too: a
                    // frame without them draws the ground alone (#461's
                    // settled check, issue #433 item 1). And they stand on
                    // the far terrain: none while none of it can be seen
                    // (#424, #477).
                    far_trees: (self.trees_shown && self.far.shown()).then_some(&self.far_trees),
                    trees: self.trees_shown.then(|| crate::scene::TreeDraw {
                        oak: self.trees.oak_instances(),
                        silhouette: self.trees.silhouette_instances(),
                        standin: self.trees.standin_draw(),
                        anchor: self.trees.anchor(),
                    }),
                    overlay: overlay.as_deref(),
                    hotbar,
                    panel,
                    health,
                    breath,
                    water: Some(crate::scene::WaterFrame {
                        arena: &self.water,
                        view: self.water_view,
                    }),
                    crosshair,
                    // The window's GPU work for F3 (issue #425): the same
                    // pass-scoped timestamps `--bench` reads.
                    gpu_timestamps: gpu_slot.map(|(timer, slot)| timer.timestamps(slot)),
                },
            );
        }
        if let Some((timer, slot)) = gpu_slot {
            timer.resolve(&mut encoder, slot);
        }

        let submitting = Instant::now();
        work.encode = submitting - encoding;
        self.queue.submit(std::iter::once(encoder.finish()));
        work.submit = submitting.elapsed();
        if let Some((timer, slot)) = gpu_slot {
            timer.begin_read(slot);
        }
        let presented = frame.map(|(frame, acquire)| {
            present_timed(frame, acquire, |frame| self.queue.present(frame))
        });
        // What this frame spent blocked rather than working: the next
        // `update` takes it out of the frame time.
        self.waited = presented.map_or(std::time::Duration::ZERO, |p| p.acquire + p.present);

        self.report_fps();
        self.last_work = work;
        presented
    }

    /// Give the HUD its item icons; see [`crate::SceneRenderer::set_icons`].
    /// The saplings in sight, to draw until the next call (`SEASONS.md` §8.2).
    pub fn set_props(&mut self, props: Vec<([i32; 3], &'static str)>) {
        self.scene.set_props(props);
    }

    /// See [`crate::SceneRenderer::set_floor_looks`].
    pub fn set_floor_looks(&mut self, looks: &crate::floor::FloorLooks) {
        self.scene.set_floor_looks(&self.device, &self.queue, looks);
    }

    /// See [`crate::SceneRenderer::set_floor`].
    pub fn set_floor(&mut self, items: Vec<crate::floor::FloorItem>, time: f64) {
        self.scene.set_floor(items, time);
    }

    /// See [`crate::SceneRenderer::set_held`].
    pub fn set_held(&mut self, kind: Option<u16>) {
        self.scene.set_held(kind);
    }

    /// See [`crate::SceneRenderer::floor_draws`].
    pub fn floor_draws(&self) -> usize {
        self.scene.floor_draws()
    }

    /// Give the HUD its item icons; see [`crate::SceneRenderer::set_icons`].
    pub fn set_icons(&mut self, icons: &[Option<Vec<u8>>]) {
        self.scene.set_icons(&self.device, &self.queue, icons);
    }

    /// Toggle the F3 debug overlay.
    pub fn toggle_debug(&mut self) {
        self.show_debug = !self.show_debug;
    }

    /// Build this frame's debug text. The overlay's drawing (including its drop
    /// shadow) belongs to the shared scene path, so this only produces the string.
    fn debug_text(&self, camera: CameraPose) -> String {
        let p = camera.eye;
        let a = self.anchor;
        let d = camera.look_dir;
        let facing = if d.x.abs() > d.z.abs() {
            if d.x > 0.0 {
                "east (+x)"
            } else {
                "west (-x)"
            }
        } else if d.z > 0.0 {
            "south (+z)"
        } else {
            "north (-z)"
        };
        let fps = if self.frame_ms > 0.0 {
            1000.0 / self.frame_ms
        } else {
            0.0
        };
        let c = ChunkCoord::from_world_pos(p.as_vec3().to_array());
        let (fog_start, fog_end) = Lighting::fog_range(self.fog_reach.now);
        format!(
            "Cubara  (F3)\n\
             {fps:.0} fps  ({ms:.2} ms)\n\
             {work}\n\
             xyz  {x:.1} / {y:.1} / {z:.1}\n\
             chunk  {cx} {cy} {cz}\n\
             anchor  {ax} {ay} {az}\n\
             facing  {facing}\n\
             nodes  {vis} drawn / {res} resident\n\
             fog  {fog_start:.0}-{fog_end:.0}",
            ms = self.frame_ms,
            work = work_text(self.work_ms, self.gpu_work_ms()),
            x = p.x,
            y = p.y,
            z = p.z,
            cx = c.x,
            cy = c.y,
            cz = c.z,
            ax = a[0],
            ay = a[1],
            az = a[2],
            vis = self.visible_chunks,
            res = self.arena.len(),
        )
    }

    /// Upload whatever's been queued since last frame and refresh the camera
    /// matrix + frustum. The camera's own motion doesn't happen here -- it's
    /// `cubara-sim`'s job (block 1.6); this just tracks frame time for the
    /// on-screen FPS reading and applies streaming the caller already decided
    /// on via [`apply_node_updates`](Self::apply_node_updates).
    fn update(&mut self, camera: CameraPose, spent: &mut RenderWork) {
        let now = Instant::now();
        let frame = now - self.last_frame;
        let dt = frame.as_secs_f32();
        self.last_frame = now;
        // Exponentially-smoothed frame time for a steady on-screen FPS reading.
        self.frame_ms = smoothed(self.frame_ms, dt * 1000.0);
        // The same frame without the time it sat waiting for the display:
        // what the frame cost, whatever the present mode (issue #425).
        let work = work_time(frame, std::mem::take(&mut self.waited));
        self.work_ms = smoothed(self.work_ms, work.as_secs_f32() * 1000.0);
        // The render anchor follows the eye (issue #379 decision 2): rarely
        // -- once per 4,096 blocks of travel, or on a jump -- and before
        // this frame's uploads, so a node arriving now is placed against
        // the anchor the frame draws with. Timed and kept because decision
        // 2 bounds this frame's own work at 1 ms ([`Self::last_rebase`]);
        // the per-frame cost of the check itself is three subtractions, and
        // the clock is only read on the frame that rebases.
        if anchor::needs_rebase(self.anchor, camera.eye) {
            let rebasing = Instant::now();
            let moved = anchor::rebase_if_needed(
                &mut self.anchor,
                camera.eye,
                &self.queue,
                &mut self.arena,
                &mut self.water,
                &mut self.trees,
                Some(&mut self.far),
            )
            .expect("needs_rebase and rebase_if_needed agree on when to move");
            let report = RebaseReport {
                anchor: moved,
                nodes: self.arena.len(),
                far_patches: self.far.len(),
                took: rebasing.elapsed(),
            };
            log::info!(
                "render anchor moved to {moved:?} ({} nodes, {} far patches) in {:.3} ms",
                report.nodes,
                report.far_patches,
                report.took.as_secs_f64() * 1000.0
            );
            spent.rebase = report.took;
            self.last_rebase = Some(report);
        }
        // The nodes the frame stops drawing: those the slides finish, then
        // those the uploads drop at once (`swapped_out`).
        // Unless a measurement holds them (`hold_streaming`): then this
        // frame draws exactly the nodes the last one drew.
        if !self.streaming_held {
            self.swapped_out.clear();
            self.advance_slides(spent);
            self.drain_uploads(std::time::Duration::from_secs_f32(dt), spent);
        }

        let vp = camera.view_proj(self.scene.aspect(), self.anchor);
        self.frustum = Frustum::from_view_proj(vp);
        // `self.fog_reach` came in with this frame's `render()` call --
        // `cubara-app`'s idea of how far streaming actually reaches (Rule 3:
        // this crate has no schedule to derive it from itself). The pipeline
        // is built for the radius it rests at; the one it is at now, while
        // the two differ, goes into the uniform in `render` ([`FogReach`]).
        let (fog_start, fog_end) = self.fog_reach.pipeline_range();
        let eyes = self
            .morph_eyes
            .unwrap_or([camera.eye; 4])
            .map(|eye| anchor::relative_eye(self.anchor, eye));
        // The arena culls for the morph the frame draws with: a top face
        // the morph tilts may face a camera below it (`morph_may_tilt`).
        self.arena.set_morph(&self.morph, eyes);
        // And picks the late nodes by the schedule's bands, whatever morph
        // that is (issue #423).
        self.arena.set_late_bands(&self.late_bands);
        self.scene.set_camera(
            &self.device,
            &self.queue,
            vp,
            camera.relative_eye(self.anchor),
            self.anchor,
            Lighting {
                fog_start,
                fog_end,
                ..self.hour.unwrap_or_default()
            },
            // The finest level's shade is gone by its ring's edge, whatever
            // the frame morphs: the swap there may dissolve (#492).
            Some((
                crate::late::LateBands {
                    drawn: self.morph,
                    schedule: self.late_bands,
                },
                eyes,
            )),
        );
    }

    /// Move every detail swap's slide on by the step the caller handed in
    /// ([`advance_fades`](Self::advance_fades); issue #380, R6), and do what
    /// it says: lower or raise the sliding nodes, put a risen node's trees in
    /// and a held node's out, and drop the nodes that have sunk -- before
    /// this frame's uploads, so a node that arrives now is drawn where its
    /// slide begins.
    fn advance_slides(&mut self, spent: &mut RenderWork) {
        let step = std::mem::take(&mut self.fade_step);
        if self.fades.is_empty() {
            return;
        }
        self.fades.advance(step, &mut self.fade_events);
        spent.rises_ended = self.fade_events.trees_in.len() as u32;
        spent.holds_ended = self.fade_events.trees_out.len() as u32;
        for &(id, lift) in &self.fade_events.lifts {
            self.arena.set_lift(id, lift);
        }
        for &(id, cover) in &self.fade_events.covers {
            self.arena.set_cover(id, cover);
        }
        for &id in &self.fade_events.trees_in {
            if let (Some(t), Some(slot)) =
                (self.rising_trees.remove(&id), self.arena.node_index(id))
            {
                self.trees
                    .insert(id, slot, t.origin, t.model, t.trees, t.local_aabb);
            }
        }
        for &id in &self.fade_events.trees_out {
            self.trees.remove(id);
        }
        for &id in &self.fade_events.gone {
            spent.dropped_nodes += 1;
            if let Some(aabb) = self.arena.remove(id) {
                self.swapped_out.push(aabb);
            }
            self.trees.remove(id);
            self.rising_trees.remove(&id);
            self.veil.forget(id);
        }
    }

    /// The distance morph's bands from now on (issue #380's study):
    /// worked out by the caller from its ring schedule.
    pub fn set_morph(&mut self, params: MorphParams) {
        self.morph = params;
    }

    /// The distance morph's bands as last set ([`set_morph`](Self::set_morph)).
    pub fn morph(&self) -> MorphParams {
        self.morph
    }

    /// **The ring schedule's bands, for which nodes stand late** (issue
    /// #423; `crate::late`): worked out by the caller from its ring
    /// schedule, like [`set_morph`](Self::set_morph)'s -- the same numbers
    /// -- and handed in **whatever the transition is**. Where a level's
    /// band ends is where the selection splits the next coarser node; a
    /// coarse node still drawn nearer than that is late, and the cover pass
    /// raises it over what should have replaced it. With the morph drawn
    /// that is read off the morph's own bands; under `--transition dither`
    /// and `--no-morph` no morph is drawn, and without this no node ever
    /// stood late there. It moves no vertex and turns no morph on.
    pub fn set_late_bands(&mut self, schedule: MorphParams) {
        self.late_bands = schedule;
    }

    /// The schedule's bands as last handed in
    /// ([`set_late_bands`](Self::set_late_bands)).
    pub fn late_bands(&self) -> MorphParams {
        self.late_bands
    }

    /// Measure each level's morph from these eyes instead of the camera's
    /// (`None`: the camera's, which is every frame of the game). For a
    /// measurement that moves one level's morph while the camera stands
    /// still, or the reverse.
    pub fn set_morph_eyes(&mut self, eyes: Option<[glam::DVec3; 4]>) {
        self.morph_eyes = eyes;
    }

    /// Hold the streaming where it is (`true`) or let it go on (`false`,
    /// every frame of the game): while held, a [`render`](Self::render)
    /// applies no queued upload, drops nothing and moves no slide on, so
    /// it draws the nodes the frame before drew, from whatever camera it
    /// is given. With [`set_morph_eyes`](Self::set_morph_eyes) that is the
    /// last frame's level of detail seen from the next frame's camera --
    /// what `--bench flight --lod-motion` compares the next frame with
    /// (issue #492). The step handed to
    /// [`advance_fades`](Self::advance_fades) meanwhile is kept for the
    /// first frame after.
    pub fn hold_streaming(&mut self, held: bool) {
        self.streaming_held = held;
    }

    /// Keep the depth buffer where it can be read back
    /// ([`read_depth`](Self::read_depth)): a measurement's, asked for once
    /// before the first frame it reads. The game never asks.
    pub fn enable_depth_readback(&mut self) {
        self.scene.make_depth_readable(&self.device);
    }

    /// The last frame's depth buffer as distances in front of the camera,
    /// in blocks along its forward axis ([`view_depth`]), row by row from
    /// the top like [`read_frame`](Self::read_frame)'s pixels; infinite
    /// where nothing was drawn. `None` unless
    /// [`enable_depth_readback`](Self::enable_depth_readback) was called.
    pub fn read_depth(&self) -> Option<Vec<f32>> {
        let depth = self.scene.readable_depth()?;
        let (width, height) = self.size();
        let bytes = crate::headless::read_texels(
            &self.device,
            &self.queue,
            depth,
            wgpu::TextureAspect::DepthOnly,
            width,
            height,
        );
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| view_depth(f32::from_le_bytes(*b)))
                .collect(),
        )
    }

    /// Take whatever GPU timestamps have come back, and judge the backend on
    /// the first of them ([`crate::gpu_timer::probation`]).
    fn read_gpu_timing(&mut self) {
        let Some(g) = self.gpu_timing.as_mut() else {
            return;
        };
        // Lets finished `map_async` callbacks run; it does not wait.
        let _ = self.device.poll(wgpu::PollType::Poll);
        for slot in 0..WINDOW_GPU_SLOTS {
            match g.timer.take_ms(slot) {
                Some(crate::gpu_timer::GpuSample::Ms(ms)) => {
                    g.valid += 1;
                    g.smoothed_ms = smoothed(g.smoothed_ms, ms as f32);
                }
                Some(crate::gpu_timer::GpuSample::Invalid) => g.invalid += 1,
                None => {}
            }
        }
        if g.ms.is_some() {
            // Proven once; a later bad pair is one skipped reading.
            g.ms = Some(g.smoothed_ms);
            return;
        }
        match crate::gpu_timer::probation(g.valid, g.invalid) {
            crate::gpu_timer::Probation::Undecided => {}
            crate::gpu_timer::Probation::Proven => g.ms = Some(g.smoothed_ms),
            crate::gpu_timer::Probation::Dropped => {
                log::info!(
                    "GPU work: timing dropped, {} of {} samples invalid on this backend",
                    g.invalid,
                    g.valid + g.invalid
                );
                self.gpu_timing = None;
            }
        }
    }

    /// Report frames-per-second roughly once per second.
    fn report_fps(&mut self) {
        self.frames += 1;
        let elapsed = self.last_report.elapsed();
        if elapsed.as_secs_f32() >= 1.0 {
            let fps = self.frames as f32 / elapsed.as_secs_f32();
            log::info!(
                "{fps:.0} FPS | {} | drawn {}/{} resident nodes",
                work_text(self.work_ms, self.gpu_work_ms()),
                self.visible_chunks,
                self.arena.len()
            );
            self.frames = 0;
            self.last_report = Instant::now();
        }
    }
}

/// Grab + hide the cursor for first-person look, or release it. Best-effort:
/// `Locked` isn't supported on every platform, so fall back to `Confined`, and
/// never panic if the platform refuses.
pub fn grab_cursor(window: &Window, grab: bool) {
    if grab {
        if window.set_cursor_grab(CursorGrabMode::Locked).is_err() {
            let _ = window.set_cursor_grab(CursorGrabMode::Confined);
        }
        window.set_cursor_visible(false);
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
    }
}

pub fn camera_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("camera-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            // Vertex-only until `Lighting`/`FrameUniform`: `mesh.wgsl` and
            // `figure.wgsl`'s fragment stages now read the sun/ambient/fog
            // fields too. `outline.wgsl`'s fragment stage still doesn't
            // touch this group at all, which is fine -- a pipeline is never
            // required to use every stage a layout makes visible. A compute
            // shader reads it too: the finished sky's (`sky.wgsl`, `cs_sky`).
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// One world-space origin per resident chunk ("node"), read in the vertex
/// shader (`@group(1)` in `mesh.wgsl`) by the `node_index` baked into each
/// [`Vertex`] -- what turns a node-local packed vertex into a world position
/// without a CPU-side translate. [`ChunkArena`] owns the actual buffer/bind
/// group (it's tied to chunk residency); this layout is shared between that
/// and the pipeline so the two stay structurally compatible.
pub fn origins_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("node-origins-bgl"),
        // 0: each node's origin; 1: how late each node stands (issue #423,
        // `crate::late`), which the cover pass and the trees read.
        entries: &[storage(0), storage(1)],
    })
}

/// The dissolve's covers, `@group(3)` in `dissolve.wgsl` (issue #492): one
/// read-only storage buffer the vertex stage reads. It was the origins'
/// layout while that had one binding; the origins group now carries how
/// late each node stands beside them (issue #423), so the covers have
/// their own.
pub fn covers_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("node-covers-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// The cover pass's vertex entry points in `cover.wgsl`, in the order its
/// pipelines are built and drawn: the raised face, the wall across x and
/// the wall across z.
pub const COVER_ENTRY_POINTS: [&str; 3] = ["vs_cover_top", "vs_cover_wall_x", "vs_cover_wall_z"];

/// The cover pass's pipelines (`cover.wgsl`, issue #423): the terrain's
/// vertex layout and bind groups, over the cover's own copy of each rising
/// top's corners (`cubara_voxel::LateCover`). **Three, differing only in
/// their vertex entry point** ([`COVER_ENTRY_POINTS`]): each draws one face
/// of every top's box -- the face raised, or a wall on the eye's side --
/// and only where it faces the eye, which the shader decides (a wall's
/// winding is not kept, so the rasterizer culls nothing). Which face is the
/// pipeline's, not an instance's: the shader reads no `instance_index`, so
/// the arena draws the cover indirectly like the terrain
/// (`ChunkArena::encode_late_covers`; §9.25 says what the instanced draw
/// did on macOS CI's adapter). Lit from the frame uniform like the trees
/// (no `override` constants), so a lighting change rebuilds nothing here.
/// How late each node stands is the origins group's second binding
/// ([`origins_bind_group_layout`]).
pub fn build_cover_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    textures_bgl: &wgpu::BindGroupLayout,
) -> [wgpu::RenderPipeline; 3] {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cover-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::COVER_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cover-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(origins_bgl), Some(textures_bgl)],
        immediate_size: 0,
    });
    COVER_ENTRY_POINTS
        .map(|entry_point| build_cover_pipeline(device, format, &shader, &layout, entry_point))
}

/// One of [`build_cover_pipelines`]' three: the face `entry_point` draws.
fn build_cover_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cover-pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry_point),
            buffers: &[Some(vertex_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_cover"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// `@group(1)` in `outline.wgsl`: the highlighted voxel's world-space
/// origin. A separate, tiny bind group rather than folding into the camera
/// one (`@group(0)`, reused unchanged) -- it varies with the selection, the
/// camera uniform doesn't, and the outline pipeline has no use for the mesh
/// pipeline's origins/texture groups at all.
pub fn outline_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("outline-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

pub fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    create_depth_texture(device, width, height, false)
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// The depth buffer's texture. `readable` adds `COPY_SRC`, for a
/// measurement that reads the depths back ([`Renderer::read_depth`]); the
/// game's own is a render attachment and nothing else.
pub(crate) fn create_depth_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    readable: bool,
) -> wgpu::Texture {
    // TEXTURE_BINDING always: the water pass reads the opaque pass's depth
    // (`water.wgsl`, how far the view runs through water). Costs no byte.
    let usage = if readable {
        wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
    } else {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
    };
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage,
        view_formats: &[],
    })
}

/// How far in front of the camera, in blocks along its forward axis, a
/// depth-buffer value lies ([`reverse_z`]'s inverse, the pair the fog
/// reads): infinite for `0.0`, the value a frame clears to -- a pixel
/// nothing was drawn on.
pub fn view_depth(ndc_z: f32) -> f32 {
    if ndc_z <= 0.0 {
        return f32::INFINITY;
    }
    let (a, b) = reverse_z_depth_constants();
    a / (ndc_z + b)
}

/// [`mesh.wgsl`]'s `override` pipeline constants, derived from a [`Lighting`]
/// and the current viewport size. mesh.wgsl's fragment stage reads *none* of
/// `FrameUniform`: the fog's range, the AO floor, the (A, B) depth-recovery
/// pair and the viewport/FOV terms radial fog needs are pipeline-compile-time
/// constants instead of per-frame uniform reads. **The sun, the ambient and
/// the haze colour are not here**: they move with the hour, so the vertex
/// stage reads them from the frame and hands them on in flat words. That
/// trade only makes sense because what is left changes rarely (a fog range,
/// a window resize), not every frame -- see the
/// occupancy-cliff research in `BENCHMARKS.md`'s package-4 footnote for the
/// measurements this is built on (touching this uniform buffer at all cost
/// the M3 ~400 FPS; going through overrides instead recovered nearly all of
/// it). A caller that changes `Lighting` calls [`crate::SceneRenderer::set_lighting`],
/// which rebuilds the pipeline with these in the background rather than every
/// frame.
pub fn mesh_pipeline_constants(
    lighting: &Lighting,
    width: u32,
    height: u32,
) -> Vec<(&'static str, f64)> {
    let (depth_a, depth_b) = reverse_z_depth_constants();
    vec![
        ("ao_floor", lighting.ao_floor as f64),
        ("fog_start", lighting.fog_start as f64),
        ("fog_end", lighting.fog_end as f64),
        ("depth_a", depth_a as f64),
        ("depth_b", depth_b as f64),
        ("viewport_width", width as f64),
        ("viewport_height", height as f64),
        ("aspect", width as f64 / height as f64),
    ]
}

/// `mesh.wgsl`'s shader module, parsed from WGSL once and reused for every
/// pipeline rebuild -- [`build_mesh_pipeline_from_module`] is the part that
/// actually changes when only the `override` constants change, so a rebuild
/// never needs this again. Split out from the old single `build_pipeline`
/// specifically so [`crate::SceneRenderer::set_lighting`]'s background
/// rebuilds reuse it, per the same measurement that showed re-parsing WGSL
/// on every rebuild cost ~10x more than it needed to.
pub fn build_mesh_shader(device: &wgpu::Device) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("mesh-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::MESH_WGSL.into()),
    })
}

/// The lamp's shader module (`docs/LIGHT.md` §6.4; `lamp.wgsl`,
/// [`crate::haze::lamp_wgsl`]): `mesh.wgsl` with the lamp's light added to a
/// corner's own. Its pipeline is [`build_mesh_pipeline_from_module`]'s with
/// `mesh.wgsl`'s own layout: the same vertices, groups, targets, depth test
/// and constants.
pub(crate) fn build_lamp_shader(device: &wgpu::Device) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("lamp-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::lamp_wgsl().into()),
    })
}

/// `mesh.wgsl`'s pipeline layout -- fixed by the bind group layouts, not by
/// lighting, so this is built once and reused the same way the shader module
/// is.
pub fn build_mesh_layout(
    device: &wgpu::Device,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    textures_bgl: &wgpu::BindGroupLayout,
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("mesh-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(origins_bgl), Some(textures_bgl)],
        immediate_size: 0,
    })
}

/// The dissolve's shader module and pipeline layout (issue #492;
/// `dissolve.wgsl`, [`crate::haze::dissolve_wgsl`]): `mesh.wgsl`'s three
/// groups and, as `@group(3)`, the nodes' covers -- a storage buffer the
/// vertex stage reads, like the origins. The pipeline itself is
/// [`build_mesh_pipeline_from_module`]'s: the same vertices, targets, depth
/// test and constants.
pub(crate) fn build_dissolve_shader_and_layout(
    device: &wgpu::Device,
) -> (wgpu::ShaderModule, wgpu::PipelineLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("dissolve-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::dissolve_wgsl().into()),
    });
    let camera_bgl = camera_bind_group_layout(device);
    let origins_bgl = origins_bind_group_layout(device);
    let covers_bgl = covers_bind_group_layout(device);
    let textures_bgl = crate::materials::bind_group_layout(device);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("dissolve-layout"),
        bind_group_layouts: &[
            Some(&camera_bgl),
            Some(&origins_bgl),
            Some(&textures_bgl),
            Some(&covers_bgl),
        ],
        immediate_size: 0,
    });
    (shader, layout)
}

/// The part of building the mesh pipeline that actually changes with
/// `constants`: specializing `shader`/`layout` (both fixed, built once) with
/// this particular set of `override` values. Called both for the initial
/// pipeline ([`build_pipeline`]) and for every background rebuild
/// ([`crate::SceneRenderer::set_lighting`]).
pub fn build_mesh_pipeline_from_module(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("mesh-pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(vertex_layout())],
            // The vertex stage reads `ao_floor` (R1c's AO, and the colour
            // morph's parent light), so it takes the constants too. Until the
            // colour morph it took none and lit every vertex with the
            // shader's own defaults -- the same as `Lighting::default()`'s,
            // which is why nothing showed (`the_ao_floor_reaches_the_vertex_stage`).
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            // Faces are wound CCW/outward, so cull the back faces.
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            // Reversed-Z: nearer fragments have *greater* depth.
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Build the mesh shader, layout and an initial pipeline together -- what
/// [`crate::SceneRenderer::new`] wants once, at construction. Every rebuild
/// after that goes through [`build_mesh_pipeline_from_module`] directly,
/// reusing the shader/layout this returns.
pub fn build_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    textures_bgl: &wgpu::BindGroupLayout,
    constants: &[(&str, f64)],
) -> (
    wgpu::ShaderModule,
    wgpu::PipelineLayout,
    wgpu::RenderPipeline,
) {
    let shader = build_mesh_shader(device);
    let layout = build_mesh_layout(device, camera_bgl, origins_bgl, textures_bgl);
    let pipeline = build_mesh_pipeline_from_module(device, format, &shader, &layout, constants);
    (shader, layout, pipeline)
}

/// The selected-block outline's pipeline: a line list, sharing the mesh
/// pipeline's depth buffer and format so it's correctly occluded by terrain
/// in front of it, but with a small negative depth bias so it wins the
/// exact tie against the *targeted* block's own coplanar face instead of
/// z-fighting it (issue #52's Design decisions). Doesn't write depth --
/// nothing needs to be occluded by a wireframe -- and doesn't cull (lines
/// have no winding).
const FIGURE_VERTEX_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];

/// One figure vertex: a world-space position and a colour.
pub const fn figure_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: (6 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &FIGURE_VERTEX_ATTRS,
    }
}

/// `mode` when the surface offers it, else `Fifo`, which every surface
/// supports. Never a mode the surface did not list: Metal's backend panics on
/// one. Which mode to *want* is the caller's policy, not this crate's.
pub fn offered_or_fifo(
    mode: wgpu::PresentMode,
    offered: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    if offered.contains(&mode) {
        mode
    } else {
        log::warn!("present mode {mode:?} is not offered here; using Fifo");
        wgpu::PresentMode::Fifo
    }
}

/// What a frame of `frame` cost when `waited` of it was spent blocked getting
/// a drawable and presenting: the work, without the wait for the display.
/// Under vsync the frame time is the refresh interval whatever the frame
/// cost, so this is the number that still says how fast the engine is
/// (issue #425 decision 3). Never negative: the two clocks are read apart.
pub fn work_time(frame: std::time::Duration, waited: std::time::Duration) -> std::time::Duration {
    frame.saturating_sub(waited)
}

/// The F3 and log wording for the work per frame; the GPU half reads `n/a`
/// where the backend has no working timestamps (Metal, #267).
pub fn work_text(cpu_ms: f32, gpu_ms: Option<f32>) -> String {
    match gpu_ms {
        Some(gpu) => format!("work {cpu_ms:.2} ms (cpu) / {gpu:.2} ms (gpu)"),
        None => format!("work {cpu_ms:.2} ms (cpu) / n/a (gpu)"),
    }
}

/// One more `sample` into an exponentially-smoothed reading; the first
/// sample is taken as it is.
fn smoothed(reading: f32, sample: f32) -> f32 {
    if reading == 0.0 {
        sample
    } else {
        reading * 0.9 + sample * 0.1
    }
}

/// Whether a renderer times its scene pass on the GPU: only when asked
/// (`time_gpu`: the game's window, never a measurement) and only where the
/// adapter has `TIMESTAMP_QUERY`.
fn wants_gpu_timing(time_gpu: bool, supported: bool) -> bool {
    time_gpu && supported
}

/// How many timestamp slots the window keeps in flight. Chosen, not derived:
/// a reading is back within a frame or two at the display's pace, and an
/// uncapped window that outruns eight slots skips readings, which costs
/// nothing ([`crate::gpu_timer::GpuTimer::write_slot`]).
const WINDOW_GPU_SLOTS: usize = 8;

/// The window's GPU timer and what it has read so far.
struct WindowGpuTiming {
    timer: crate::gpu_timer::GpuTimer,
    /// Frames drawn, for the round-robin slot.
    frame: u64,
    valid: u64,
    invalid: u64,
    smoothed_ms: f32,
    /// The reading to show; `None` until the probation is passed.
    ms: Option<f32>,
}

/// Run `present` on `frame` and stamp the instant it returned. The stamp is
/// taken *after* the call, never before: a present that blocks (vsync, a full
/// queue) is exactly the time the instrument exists to see.
fn present_timed<F>(frame: F, acquire: std::time::Duration, present: impl FnOnce(F)) -> Presented {
    let presenting = std::time::Instant::now();
    present(frame);
    let at = std::time::Instant::now();
    Presented {
        at,
        acquire,
        present: at - presenting,
    }
}

/// One window frame that reached `present`.
#[derive(Clone, Copy, Debug)]
pub struct Presented {
    /// When `present` returned, on the calling thread.
    pub at: std::time::Instant,
    /// How long `get_current_texture` took -- under vsync, the wait for the
    /// display to release a drawable.
    pub acquire: std::time::Duration,
    /// How long `present` took -- the other place a backend may block for the
    /// display.
    pub present: std::time::Duration,
}

/// The pipeline that draws other players.
///
/// Depth-tested and back-face culled like the terrain, so a figure behind a
/// hill is behind it. Camera bind group only: the vertices come in already
/// placed, so there is no per-figure uniform to bind or to keep in step.
pub fn build_figure_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("figure-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::FIGURE_WGSL.into()),
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("figure-layout"),
        bind_group_layouts: &[Some(camera_bgl)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("figure-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(figure_vertex_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            // Reversed-Z, like the terrain: greater is nearer.
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// What `trees.wgsl` reads of a corner of a tree model **at rest** (`vs_main`):
/// everything but [`TreeCorner::upper`](crate::trees::TreeCorner::upper),
/// which only a late node's sweep reads ([`TREE_LATE_VERTEX_ATTRS`]).
const TREE_VERTEX_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x3,  // the face that looks the positive way: position
    1 => Float32x4,  // uv, layer, open
    2 => Float32x3,  // color
    3 => Float32x3,  // the face that looks the other way: the same three
    4 => Float32x4,
    5 => Float32x3,
    10 => Float32x2, // the slot's axis, and where along it the eye goes over
];

/// [`TREE_VERTEX_ATTRS`] and `upper` behind them, for `vs_late` (issue
/// #423): the same offsets, one attribute more.
const TREE_LATE_VERTEX_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x4,
    2 => Float32x3,
    3 => Float32x3,
    4 => Float32x4,
    5 => Float32x3,
    10 => Float32x2,
    9 => Float32x2, // upper: which way each corner sweeps when its node is late
];

/// One corner of a slot of a tree model (`crate::trees::TreeCorner`): per face of the
/// slot its local position, its own tile coordinate, texture layer (or negative for
/// "use `color`") and how open it is (its baked AO), and a flat colour; and
/// between which places of the eye the one goes over into the other
/// -- and, with `late`, which way a late node's sweep moves it (`upper`).
/// One buffer for both: its stride is the whole corner's either way.
pub const fn tree_vertex_layout(late: bool) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<crate::trees::TreeCorner>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: if late {
            &TREE_LATE_VERTEX_ATTRS
        } else {
            &TREE_VERTEX_ATTRS
        },
    }
}

const TREE_INSTANCE_ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    6 => Float32x3, // position, relative to the node's origin
    7 => Uint32,    // node_index into `node_origins`, and the morph
];

/// [`TREE_INSTANCE_ATTRS`] and the sweep behind them, for `vs_late`.
const TREE_LATE_INSTANCE_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    6 => Float32x3, // position, relative to the node's origin
    7 => Uint32,    // node_index into `node_origins`, and the morph
    8 => Float32x2, // sweep: how far up and down when its node is late (#423)
];

/// One tree instance (`crate::trees::TreeInstance`): a node-relative
/// position and the word that finds its node and its morph -- and, with
/// `late`, how far a late node's tree sweeps up and down.
pub const fn tree_instance_layout(late: bool) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<crate::trees::TreeInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: if late {
            &TREE_LATE_INSTANCE_ATTRS
        } else {
            &TREE_INSTANCE_ATTRS
        },
    }
}

/// **The trees' two pipelines** (`trees.wgsl`), differing only in the
/// vertex entry point and the attributes it reads -- as the cover pass's
/// three do ([`build_cover_pipelines`]).
///
/// - [`rest`](Self::rest), `vs_main`: every frame in which no node stands
///   late. It reads what a tree vertex read before the cover pass existed
///   and nothing else: not `node_late`, not `upper`, not the sweep.
/// - [`late`](Self::late), `vs_late`: while some node stands late
///   (`ChunkArena::any_late`), every tree is drawn by it, and a late node's
///   is swept.
///
/// Why two: as first built the one pipeline read `node_late` at every tree
/// vertex of every frame to multiply the sweep by a 0, and at rest that
/// was the cover pass's whole GPU cost -- +2.2% at the gate's ground eye and
/// +2.4% in `--bench 64` on the Windows laptop (`BENCHMARKS.md` ¹²⁴), with
/// nothing late anywhere. What is left of it at rest is four bytes of
/// stride in each of the two vertex buffers.
pub struct TreePipelines {
    pub rest: wgpu::RenderPipeline,
    pub late: wgpu::RenderPipeline,
}

impl TreePipelines {
    /// The pipeline for a frame in which some node stands late (`true`) or
    /// none does.
    pub fn for_frame(&self, any_late: bool) -> &wgpu::RenderPipeline {
        if any_late {
            &self.late
        } else {
            &self.rest
        }
    }
}

/// The trees' vertex entry points in `trees.wgsl`: at rest, and while some
/// node stands late.
pub const TREE_ENTRY_POINTS: [&str; 2] = ["vs_main", "vs_late"];

/// The instanced pipeline trees beyond the first ring draw with (issue #332,
/// R2 decision 2): one model buffer (`tree_vertex_layout`) plus one instance
/// buffer (`tree_instance_layout`), and `camera_bgl`/`origins_bgl`/
/// `textures_bgl` shared with the mesh pipeline, in the same group order --
/// the same uniform, the same node origins (an instance is node-relative,
/// `crate::trees::TreeInstance`), the same block texture array, no new bind
/// group layout to keep in step with any of them.
///
/// Depth-tested and back-face culled exactly like the terrain and the
/// figures (decision 5: no discard, no alpha, so hidden-surface removal
/// stays on), `REPLACE` blending (opaque).
///
/// Two of them ([`TreePipelines`]): the one every resting frame draws with,
/// and the one that sweeps a late node's trees (issue #423).
pub fn build_tree_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    textures_bgl: &wgpu::BindGroupLayout,
) -> TreePipelines {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tree-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::TREES_WGSL.into()),
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tree-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(origins_bgl), Some(textures_bgl)],
        immediate_size: 0,
    });
    let [rest, late] =
        [false, true].map(|late| build_tree_pipeline(device, format, &shader, &layout, late));
    TreePipelines { rest, late }
}

/// The trees' pipeline while a swap dissolves (issue #492;
/// `tree_dissolve.wgsl`): the resting one's vertices, with the nodes' covers
/// as `@group(3)`.
pub(crate) fn build_tree_dissolve_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tree-dissolve-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::tree_dissolve_wgsl().into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tree-dissolve-layout"),
        bind_group_layouts: &[
            Some(&camera_bind_group_layout(device)),
            Some(&origins_bind_group_layout(device)),
            Some(&crate::materials::bind_group_layout(device)),
            Some(&covers_bind_group_layout(device)),
        ],
        immediate_size: 0,
    });
    let entry = ("vs_dissolve", "fs_dissolve");
    tree_pipeline_of(device, format, &shader, &layout, entry, false)
}

/// The resting trees' pipeline with the haze worked out at every pixel (#365;
/// `trees_tried.wgsl`), for `--bench gate` to hold beside the game's
/// ([`TreesDrawn`](crate::trees::TreesDrawn)).
pub(crate) fn build_tried_tree_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tree-tried-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::trees_tried_wgsl().into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tree-tried-layout"),
        bind_group_layouts: &[
            Some(&camera_bind_group_layout(device)),
            Some(&origins_bind_group_layout(device)),
            Some(&crate::materials::bind_group_layout(device)),
        ],
        immediate_size: 0,
    });
    let entry = ("vs_pixel", "fs_pixel");
    tree_pipeline_of(device, format, &shader, &layout, entry, false)
}

/// One of [`build_tree_pipelines`]' two: the resting one, or with `late`
/// the one that reads the sweep.
fn build_tree_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    late: bool,
) -> wgpu::RenderPipeline {
    let entry = (TREE_ENTRY_POINTS[late as usize], "fs_main");
    tree_pipeline_of(device, format, shader, layout, entry, late)
}

/// A tree pipeline through the entry points `vertex` and `fragment`; `late`:
/// with the attributes the sweep reads.
fn tree_pipeline_of(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    (vertex, fragment): (&str, &str),
    late: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            buffers: &[
                Some(tree_vertex_layout(late)),
                Some(tree_instance_layout(late)),
            ],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// `@group(1)` in `far_trees.wgsl`: the far trees' stand-ins and fade
/// (`crate::far_trees::FarTrees` owns it).
pub fn far_trees_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("far-trees-bind-group-layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// The far trees' pipeline (`far_trees.wgsl`, issue #433 item 1): one
/// instance a tree (`far_trees::FarTreeInstance`), no vertex buffer of its
/// own -- each vertex is a corner of a face of a box of the tree's stand-in,
/// made from the vertex index -- depth-tested like the trees and the far
/// terrain. With `corners`, a corner of a box, which its faces share
/// (`far_trees::Drawn::corners`).
pub fn build_far_tree_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    far_trees_bgl: &wgpu::BindGroupLayout,
    corners: bool,
) -> wgpu::RenderPipeline {
    let (vertex, fragment) = if corners {
        ("vs_corner", "fs_corner")
    } else {
        ("vs_main", "fs_main")
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("far-trees-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::FAR_TREES_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("far-trees-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(far_trees_bgl)],
        immediate_size: 0,
    });
    let instances = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<crate::far_trees::FarTreeInstance>()
            as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32],
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("far-trees-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(vertex),
            buffers: &[Some(instances)],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fragment),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // The faces drawn are the ones facing the eye; a face the eye is
            // behind the plane of (a top seen from below the box's middle)
            // winds the other way and is dropped here -- or, of a box whose
            // faces share its corners, lies behind the others.
            cull_mode: (!corners).then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// `@group(1)` in `far.wgsl`: the far terrain's patch records, its
/// parameters, its faces and the runs of them drawn this frame
/// (`crate::far::FarTerrain` owns all four).
pub fn far_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    // The runs (binding 3) are bound at each class's own offset
    // (`far::FarTerrain::encode`).
    let storage = |binding, has_dynamic_offset| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("far-bind-group-layout"),
        entries: &[
            storage(0, false),
            storage(2, false),
            storage(3, true),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// The far terrain's pipeline (`far.wgsl`): no vertex buffer, one instance
/// per run of faces, depth-tested against the voxels drawn before it.
pub fn build_far_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    far_bgl: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("far-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::FAR_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("far-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(far_bgl)],
        immediate_size: 0,
    });
    let build = |entry: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // Tops face up and walls face out (`far::FarFace::corners`
                // winds both counter-clockwise from outside), so what faces
                // away is the underside of the ground and the far side of a
                // step: measured on the M3 for the smooth surface this
                // replaced, +13-28% FPS at the gate eyes for nothing visible.
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                // Reversed-Z, like the terrain: greater is nearer.
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    build("fs_main")
}

pub fn build_outline_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    outline_bgl: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("outline-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/outline.wgsl").into()),
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("outline-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(outline_bgl)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("outline-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(outline_vertex_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            // Reversed-Z counterpart of LessEqual -- the outline must draw
            // at exactly the depth of the face it outlines, not be rejected by it.
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            // No bias: wgpu 29 rejects any depth bias on a non-triangle
            // topology (validation, `DepthBiasWithIncompatibleTopology`) --
            // this pipeline draws `LineList`. `GreaterEqual` above is what
            // actually makes the outline win the z-fight against the face
            // it outlines.
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// [`Uploads::drain`]'s [`Sink`] over this crate's real GPU arena --
/// one value borrowing `arena`/`trees`/`queue` together, rather than
/// two closures each wanting their own exclusive borrow of the same
/// fields at once.
struct ArenaSink<'a> {
    arena: &'a mut ChunkArena,
    /// Where a node's water goes (issue #341): placed with its blocks,
    /// and freed the moment the node is asked to leave -- water does not
    /// slide out, and what is drawn of it meanwhile is the water arena's
    /// own rule ([`crate::water`]).
    water: &'a mut crate::water::WaterArena,
    trees: &'a mut crate::trees::TreeArena,
    queue: &'a wgpu::Queue,
    /// The bounds of every node this drain stopped drawing
    /// ([`Renderer::swapped_out`]): a leaver is recorded when its
    /// Remove actually applies -- after its batch's Inserts, by
    /// [`Uploads::drain`]'s rules -- never when it is only queued.
    swapped_out: &'a mut Vec<Aabb>,
    /// The detail swaps sliding (issue #380, R6): what an Insert's `rise`
    /// and a Remove's `sink` start ([`crate::fade`]).
    fades: &'a mut Fades,
    /// A rising node's trees, until its rise is complete (amendment C).
    rising_trees: &'a mut BTreeMap<NodeId, RisingTrees>,
    /// The veil ([`crate::veil`], #465): a node gone from the arena is
    /// forgotten here, so the next node of its id starts shown.
    veil: &'a mut crate::veil::Veil,
    /// False once an Insert found the arena full this drain: a swap's
    /// Remove then applies at once, without its slide -- space beats
    /// smoothness (#380, cost).
    room: bool,
    /// Nodes placed, their vertices and indices in bytes, and Removes
    /// applied, for [`RenderWork`].
    placed: u32,
    placed_bytes: u64,
    removed: u32,
}

/// What a node's geometry writes to the arena: its vertices and indices,
/// and its late cover's (issue #423: 88 bytes per top that rises).
fn mesh_bytes(mesh: &cubara_voxel::Mesh, late_cover: &cubara_voxel::LateCover) -> u64 {
    (mesh.vertices.len() * std::mem::size_of::<Vertex>()
        + mesh.indices.len() * std::mem::size_of::<u32>()) as u64
        + late_cover.bytes()
}

impl ArenaSink<'_> {
    /// Put `node`'s water in the water arena in place of any it had there,
    /// or take what it had away if it has none now (an edit drained it).
    fn place_water(&mut self, id: NodeId, node: &MeshedNode) {
        match &node.water {
            Some(water) => {
                if self.water.insert(self.queue, id, node.origin, water) {
                    self.water.set_veiled(self.queue, id, self.veil.hides(id));
                    self.placed_bytes +=
                        mesh_bytes(&water.mesh, &cubara_voxel::LateCover::default());
                }
            }
            None => {
                self.water.remove(self.queue, id);
            }
        }
    }
}

impl Sink<MeshedNode> for ArenaSink<'_> {
    fn try_insert(&mut self, id: NodeId, node: MeshedNode) -> Result<(), MeshedNode> {
        // Free any prior slot first -- and the trees that pointed
        // at it, together. A tree instance carries its node's slot
        // in `node_origins` (`TreeInstance::node_index`); if the
        // insert below fails and another node takes the freed slot
        // before this one is retried, instances left behind here
        // would be drawn at that node's origin (#379 review finding
        // S1). Not through `remove`: an edit's replacement is not a
        // swap-out (`swapped_out`).
        let resident = self.arena.contains(id);
        self.arena.remove(id);
        self.trees.remove(id);
        self.rising_trees.remove(&id);
        // Cloned, not moved: `node` (the whole `MeshedNode`) is
        // still needed whole if this insert fails and has to be
        // requeued. Cheap either way -- a node's own tree list
        // is at most a handful of positions.
        let (trees, tree_model) = (node.trees.clone(), node.tree_model);
        // A node of nothing but water (issue #341) has nothing for this
        // arena: only its water is placed, below.
        if node.mesh.indices.is_empty() {
            self.arena
                .stand_torches(id, node.origin, &node.mesh.torches);
            self.fades.forget(id);
            self.placed += 1;
            self.place_water(id, &node);
            return Ok(());
        }
        let placed = self.arena.insert_covered(
            self.queue,
            id,
            node.origin,
            node.scale,
            &node.mesh,
            &node.late_cover,
            node.local_aabb,
        );
        if placed {
            self.placed += 1;
            self.placed_bytes += mesh_bytes(&node.mesh, &node.late_cover);
            self.place_water(id, &node);
            // Where its slide puts it: below its place if it replaces drawn
            // nodes and rises, where it was if it slid already (#380).
            // Behind the veil nothing it replaces is drawn: it stands whole, or it
            // would dissolve in over nothing the frame the veil is lifted.
            let rise = if self.veil.hides(id) { 0.0 } else { node.rise };
            let lift = self.fades.arrive(id, rise, resident);
            if lift != 0.0 {
                self.arena.set_lift(id, lift);
            }
            // Or where its dissolve shows it (#492): nowhere yet if it
            // replaces drawn nodes, where it showed if it was dissolving.
            let cover = self.fades.cover_of(id);
            if cover != crate::dissolve::FULL {
                self.arena.set_cover(id, cover);
            }
            if self.fades.trees_drawn(id) {
                // Just placed, so the slot exists; the instances are
                // stored relative to the node's origin and carry this
                // slot (`TreeInstance`).
                let node_index = self.arena.node_index(id).expect("just placed");
                self.trees.insert(
                    id,
                    node_index,
                    node.origin,
                    tree_model,
                    trees,
                    node.local_aabb,
                );
            } else {
                self.rising_trees.insert(
                    id,
                    RisingTrees {
                        origin: node.origin,
                        model: tree_model,
                        trees,
                        local_aabb: node.local_aabb,
                    },
                );
            }
            Ok(())
        } else {
            // Arena full: this node is not done. `Uploads::drain`
            // requeues it and keeps draining whatever else can land
            // this frame (the arena warns once per episode of being
            // full). Whatever slide it had is over: it is not drawn -- and
            // neither is the water it had.
            self.fades.forget(id);
            self.water.remove(self.queue, id);
            if self.room {
                // From here a swap's Remove applies at once (#380: space
                // beats smoothness), so nothing it covers may be left low.
                self.room = false;
                for risen in self.fades.stand_all() {
                    self.arena.set_lift(risen, 0.0);
                    self.arena.set_cover(risen, self.fades.cover_of(risen));
                }
            }
            Err(node)
        }
    }

    fn remove(&mut self, id: NodeId, sink: f32) {
        // The node's water leaves now, whether its blocks hold and sink
        // first or not: what replaces it is resident (`Uploads::drain`'s
        // rule), and its water shows the moment this one's is gone.
        self.water.remove(self.queue, id);
        if !self.arena.contains(id) {
            self.arena.remove(id);
            self.removed += 1;
            self.fades.forget(id);
            self.trees.remove(id);
            self.rising_trees.remove(&id);
            self.veil.forget(id);
            return;
        }
        // A swap's leaver holds and sinks first (#380): `Renderer::
        // advance_slides` drops it once it has.
        if !self.fades.leave(id, sink, self.room) {
            let lift = self.fades.lift_of(id);
            if lift != self.arena.lift(id) {
                self.arena.set_lift(id, lift);
            }
            // A dissolving leaver's cover changes at the next step
            // (`advance_slides`): asked to leave, it shows where it did.
            return;
        }
        self.removed += 1;
        if let Some(aabb) = self.arena.remove(id) {
            self.swapped_out.push(aabb);
        }
        self.trees.remove(id);
        self.rising_trees.remove(&id);
        self.veil.forget(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without a GPU: the stamp must come after the present call returned.
    #[test]
    fn the_present_instant_is_taken_after_present_returns() {
        let before = std::time::Instant::now();
        let p = present_timed(7u8, std::time::Duration::from_millis(3), |f| {
            assert_eq!(f, 7);
            std::thread::sleep(std::time::Duration::from_millis(20));
        });
        assert!(p.at - before >= std::time::Duration::from_millis(20));
        assert_eq!(p.acquire, std::time::Duration::from_millis(3));
    }

    #[test]
    fn the_time_inside_present_is_reported() {
        let p = present_timed((), std::time::Duration::ZERO, |()| {
            std::thread::sleep(std::time::Duration::from_millis(20));
        });
        assert!(p.present >= std::time::Duration::from_millis(20));
    }

    /// A surface is never configured with a mode it did not list.
    #[test]
    fn a_mode_the_surface_does_not_offer_becomes_fifo() {
        use wgpu::PresentMode::*;
        assert_eq!(offered_or_fifo(Mailbox, &[Fifo, Mailbox]), Mailbox);
        assert_eq!(offered_or_fifo(Mailbox, &[Fifo, Immediate]), Fifo);
    }

    /// Issue #425: a 60 Hz frame that waited 14 ms for the display did
    /// 2.67 ms of work, and a frame with no wait is all work.
    #[test]
    fn the_work_time_is_the_frame_without_the_wait() {
        use std::time::Duration;
        let frame = Duration::from_micros(16_667);
        assert_eq!(
            work_time(frame, Duration::from_micros(14_000)),
            Duration::from_micros(2_667)
        );
        assert_eq!(work_time(frame, Duration::ZERO), frame);
        // Two clocks read apart may disagree by a tick; never negative.
        assert_eq!(
            work_time(frame, Duration::from_micros(16_700)),
            Duration::ZERO
        );
    }

    /// A measuring window and an offscreen renderer ask for none, and get
    /// none whatever the adapter can do.
    #[test]
    fn gpu_timing_is_only_for_a_renderer_that_asked() {
        assert!(wants_gpu_timing(true, true));
        assert!(!wants_gpu_timing(false, true), "a measurement was timed");
        assert!(!wants_gpu_timing(true, false), "no TIMESTAMP_QUERY");
        assert!(!wants_gpu_timing(false, false));
    }

    #[test]
    fn the_work_line_names_cpu_and_gpu() {
        assert_eq!(
            work_text(1.234, Some(0.5)),
            "work 1.23 ms (cpu) / 0.50 ms (gpu)"
        );
        assert_eq!(work_text(1.234, None), "work 1.23 ms (cpu) / n/a (gpu)");
    }

    /// Review finding S1 (#379): a tree instance carries its node's slot in
    /// `node_origins`, so when a re-insert frees the slot and then fails
    /// (the arena is full on the frame an edit's re-mesh arrives), the trees
    /// must go with the slot -- or the next node to take it draws them at
    /// its own origin until the retry lands. GPU-backed because `ArenaSink`
    /// is the real sink over the real arena; without an adapter it skips.
    /// **A frame touches the far trees only when the trees in reach can
    /// change** (issue #433 item 1, `FarTrees::prepare` with the game's own
    /// stand-ins): worked out once for a standing eye however the camera
    /// turns, and again when a patch comes or goes within reach, the voxels'
    /// box moves or the eye moves past the margin -- not for a patch beyond
    /// reach or a box set to what it was. What is handed over is every tree
    /// in reach that the camera sees, and none while it looks away.
    #[test]
    fn the_far_trees_are_worked_out_again_only_when_they_can_change() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::{FarTreePlacement, REACH_MARGIN};
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::X,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "the_far_trees_are_worked_out_again_only_when_they_can_change",
            );
            return;
        };
        // A row of trees from 1.1 to 1.9 km east, and one 40 km out.
        let row = |z: i32| -> Vec<FarTreePlacement> {
            (0..20)
                .map(|k| FarTreePlacement {
                    base: [1100 + 40 * k, 40, z],
                    height: 5,
                    look: Default::default(),
                })
                .collect()
        };
        let far_away = vec![FarTreePlacement {
            base: [40_000, 40, 0],
            height: 5,
            look: Default::default(),
        }];
        let (device, queue) = (r.device.clone(), r.queue.clone());
        let trees = &mut r.far_trees;
        let eye = glam::Vec3::new(8.0, 300.0, 8.0);
        let looking = |trees: &mut crate::far_trees::FarTrees, eye: glam::Vec3, dir| {
            let view_proj = CameraUniform::look_view_proj(1.0, eye, dir);
            let frustum = Frustum::from_view_proj(view_proj);
            trees.prepare(&device, &queue, (&frustum, eye), [0; 3], 1080);
            (trees.workings_out(), trees.handed())
        };
        let frame = |trees: &mut crate::far_trees::FarTrees, eye: glam::Vec3| {
            looking(trees, eye, glam::Vec3::X)
        };
        trees.insert(1, row(0));
        assert_eq!(frame(trees, eye), (1, 20), "the first frame");
        assert_eq!(frame(trees, eye), (1, 20), "standing: nothing");
        let away = looking(trees, eye, glam::Vec3::NEG_X);
        assert_eq!((away, trees.in_reach()), ((1, 0), 20), "looking away");
        assert_eq!(
            frame(trees, eye + glam::Vec3::new(30.0, -20.0, 10.0)),
            (1, 20),
            "moved within the margin"
        );
        trees.insert(2, far_away);
        assert_eq!(frame(trees, eye), (1, 20), "a patch beyond reach");
        trees.insert(3, row(64));
        assert_eq!(frame(trees, eye), (2, 40), "a patch within reach");
        trees.remove(1);
        assert_eq!(frame(trees, eye), (3, 20), "a patch within reach left");
        trees.set_hole(None);
        assert_eq!(frame(trees, eye), (3, 20), "the box as it was");
        trees.set_hole(Some(([-1024, -64, -1024], [1300, 400, 1024])));
        assert_eq!(
            frame(trees, eye),
            (4, 15),
            "the box moved over five of them"
        );
        let moved = eye + glam::Vec3::new(REACH_MARGIN + 1.0, 0.0, 0.0);
        assert_eq!(frame(trees, moved).0, 5, "moved past the margin");
    }

    /// **The window's frame hands the far trees in reach to the GPU**
    /// (issue #433 item 1): `Renderer::render` works them out at its own
    /// height (`FarTrees::prepare`, timed with the trees' instance lists
    /// since #454's phases). A row of trees 1.1 to 1.9 km out is handed over
    /// whole at 1080 rows, and not at all at 16, where none of it is a
    /// pixel tall.
    #[test]
    fn a_frame_hands_the_far_trees_in_reach_to_the_gpu() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::FarTreePlacement;
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::X,
        };
        let row: Vec<FarTreePlacement> = (0..20)
            .map(|k| FarTreePlacement {
                base: [1100 + 40 * k, 40, 0],
                height: 5,
                look: Default::default(),
            })
            .collect();
        for (rows, handed) in [(1080, 20), (16, 0)] {
            let Some((mut r, _assets)) = Renderer::offscreen(16, rows, pose, ArenaCapacity::FLOOR)
            else {
                crate::headless::skip_or_require_gpu(
                    "a_frame_hands_the_far_trees_in_reach_to_the_gpu",
                );
                return;
            };
            r.far_trees.insert(1, row.clone());
            assert_eq!(
                r.far_trees_counts(),
                (0, 20),
                "nothing handed before a frame"
            );
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                1000.0,
            );
            assert_eq!(r.far_trees_counts(), (handed, 20), "at {rows} rows");
        }
    }

    /// **A frame without the trees' instances draws no far tree either**
    /// (`set_trees_shown(false)`: the ground alone, which #461's settled
    /// check tells a hole in the ground from a tree's outline by). A row of
    /// far trees in view changes the frame while trees are shown; hidden,
    /// the frame is the one drawn with no far trees at all.
    #[test]
    fn a_frame_without_the_trees_draws_no_far_tree_either() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::FarTreePlacement;
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::new(1.0, -0.2, 0.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 1080, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(
                "a_frame_without_the_trees_draws_no_far_tree_either",
            );
            return;
        };
        let frame = |r: &mut Renderer| {
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                // The fog's end out past the trees, as the game's far
                // terrain puts it (its reach): at 1,000 blocks they would
                // be fog-coloured, the same as the sky behind them.
                300_000.0,
            );
            r.read_frame().expect("an offscreen frame").pixels
        };
        frame(&mut r);
        let bare = frame(&mut r);
        let row: Vec<FarTreePlacement> = (0..20)
            .map(|k| FarTreePlacement {
                base: [1100 + 40 * k, 40, 8],
                height: 5,
                look: Default::default(),
            })
            .collect();
        r.far_trees.insert(1, row);
        let shown = frame(&mut r);
        let changed = shown
            .chunks(4)
            .zip(bare.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > 20,
            "only {changed} pixels of far trees in view: this pins little"
        );
        r.set_trees_shown(false);
        assert!(
            frame(&mut r) == bare,
            "far trees drawn with the trees' instances hidden"
        );
        r.set_trees_shown(true);
        assert!(frame(&mut r) == shown, "shown again, the same frame");
    }

    /// **However its far trees are drawn, a frame is the same picture** (#365,
    /// `far_trees::Drawn`): handing over the squares in view leaves out no pixel, and faces that
    /// share their boxes' corners are the same faces, their light and haze that of one corner
    /// where it was blended over four.
    #[test]
    fn a_frame_is_the_same_however_its_far_trees_are_drawn() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::{Drawn, FarTreePlacement};
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::new(1.0, -0.2, 0.1).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(900, 1080, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(
                "a_frame_is_the_same_however_its_far_trees_are_drawn",
            );
            return;
        };
        let field = (0..2_000).map(|k| FarTreePlacement {
            base: [900 + 24 * (k % 50), 40 + k % 7, 40 * (k / 50 - 20)],
            height: 4 + k % 3,
            look: Default::default(),
        });
        r.far_trees.insert(1, field.collect());
        let mut drawn = |in_view, corners| {
            r.far_trees.draw_as(Drawn { in_view, corners });
            // (The first frame after a start may still be without its own light.)
            bare_frame(&mut r, pose);
            bare_frame(&mut r, pose);
            let frame = r.read_frame().expect("an offscreen frame").pixels;
            (frame, r.far_trees.handed())
        };
        let (old, all_round) = drawn(false, false);
        let (seen, in_view) = drawn(true, false);
        assert!(in_view < all_round, "{in_view} of {all_round} handed over");
        assert_same_faces(&seen, &old, "only the squares in view");
        let (shared, _) = drawn(true, true);
        let (_, most) = apart(&shared, &old);
        assert!(most <= 2, "off by {most} of 255");
    }

    /// **However its near trees are drawn, a frame is the same picture** (#365,
    /// [`TreesDrawn`](crate::trees::TreesDrawn)): handing over only the faces on the eye's side
    /// changes no pixel -- of trees turned every way, over and under the eye -- and the haze
    /// worked out at a face's corners is that of every pixel of it, but for rounding.
    #[test]
    fn a_frame_is_the_same_however_its_near_trees_are_drawn() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::trees::{TreeModel, TreePlacement, TreesDrawn};
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 100.0, 8.0),
            look_dir: glam::Vec3::new(1.0, -0.1, 0.2).normalize(),
        };
        let Some((mut r, assets)) = Renderer::offscreen(960, 540, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(
                "a_frame_is_the_same_however_its_near_trees_are_drawn",
            );
            return;
        };
        // From close by to where the haze is thick, on both sides of the view.
        let field: Vec<TreePlacement> = (0..400)
            .map(|k: i32| {
                let away = 20 + 3 * k;
                TreePlacement {
                    base: [
                        8 + away,
                        100 - away / 4 + k * 7 % 40,
                        8 + (k * 13 % 17 - 6) * away / 12,
                    ],
                    height: 4 + k % 3,
                    // Some stand up to four blocks above or below where they were meshed.
                    morph: 2 * (k % 5 - 2),
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: cubara_voxel::TreeLook {
                        turn: (k % 4) as u8,
                        ..Default::default()
                    },
                }
            })
            .collect();
        let of = |toward_the_eye, haze_at_corners| TreesDrawn {
            toward_the_eye,
            haze_at_corners,
        };
        // Every tree of level 3 all the way there.
        r.set_morph(MorphParams {
            bands: [None, None, None, Some((0.0, 1.0))],
            ..MorphParams::OFF
        });
        for model in [TreeModel::Oak, TreeModel::Silhouette] {
            r.set_standin_trees(3, model, Vec::new());
            // (The first frame after a start may still be without its own light.)
            bare_frame(&mut r, pose);
            bare_frame(&mut r, pose);
            let bare = r.read_frame().expect("an offscreen frame").pixels;
            r.set_standin_trees(3, model, field.clone());
            let mut drawn = |way: TreesDrawn| {
                let (device, queue) = (r.device.clone(), r.queue.clone());
                r.scene.draw_trees_as(&device, way, || {
                    load_whole_tree_models(&device, &queue, &assets)
                });
                bare_frame(&mut r, pose);
                let frame = r.read_frame().expect("an offscreen frame").pixels;
                (frame, r.last_work().encoded.tree_triangles)
            };
            let (whole, all) = drawn(of(false, true));
            let (game, handed) = drawn(TreesDrawn::GAME);
            let trees = whole.chunks(4).zip(bare.chunks(4));
            let shown = trees.filter(|(a, b)| a != b).count();
            assert!(shown > 50_000, "{model:?}: only {shown} pixels of trees");
            assert!(
                10 * handed <= 6 * all && handed > 0,
                "{model:?}: {handed} of {all} triangles handed over"
            );
            let what = format!("{model:?}, only the faces on the eye's side");
            assert_same_faces(&game, &whole, &what);
            let (by_pixel, _) = drawn(of(true, false));
            let (changed, most) = apart(&game, &by_pixel);
            println!("{model:?}: {shown} pixels of trees, haze off by {most} in {changed} numbers");
            assert!(most <= 1, "{model:?}: the haze is off by {most} of 255");
            let (old, _) = drawn(of(false, false));
            let what = format!("{model:?}, the same with the haze of every pixel");
            assert_same_faces(&old, &by_pixel, &what);
            // An oak is the same from all four sides: one that is turned looks as it did, and is
            // lit as it was. (In flat colours: the leaves' texture does turn with it.)
            if model == TreeModel::Silhouette {
                let look = cubara_voxel::TreeLook::default();
                let straight = field.iter().map(|t| TreePlacement { look, ..*t });
                r.set_standin_trees(3, model, straight.collect());
                bare_frame(&mut r, pose);
                let straight = r.read_frame().expect("an offscreen frame").pixels;
                // Its faces are cut into other quads, so a pixel with an edge right through its
                // middle may show the face beside it: at most one in a thousand (chosen, not
                // derived; 1 of 77,626 measured).
                let pairs = old.chunks(4).zip(straight.chunks(4));
                let another =
                    |(a, b): &(&[u8], &[u8])| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1);
                let others = pairs.filter(another).count();
                println!("turned: {others} pixels of {shown} show another colour");
                assert!(
                    1_000 * others <= shown,
                    "{others} of {shown} pixels: a turned oak is lit as if it were not"
                );
            }
        }
    }

    /// Where the near trees stand in [`corner_haze_off`]: how far from the eye, and how far out
    /// land is drawn (the edge fog ends there).
    struct TreesAt {
        named: &'static str,
        away: &'static [i32],
        reach: f32,
        /// The bound: of a thousand pixels of trees at most this many are more than 3 of 255
        /// off, and none is off by more than `at_most`.
        of_a_thousand: usize,
        at_most: u8,
    }

    /// 20 and 100 blocks are nearer than any model stands in the game (level 1 begins at 160):
    /// there a face is widest, and what its corners cannot know is most.
    ///
    /// The bounds are chosen, not derived. The edge fog's is wider: it stands that near only
    /// while no far land is drawn yet, and there the haze is all of a tree's colour, so a
    /// face that crosses the horizon at sunset, where the sky's colour bends, shows it. Measured
    /// there, in the woods: 1.5 of a thousand pixels more than 3 off at 19:30 (the worst 5),
    /// 1.0 at 20:15, 0.9 at 18:45; every other place and hour had none.
    const TREES_AT: [TreesAt; 5] = [
        TreesAt {
            named: "20 blocks",
            away: &[20],
            reach: 262_144.0,
            of_a_thousand: 1,
            at_most: u8::MAX,
        },
        TreesAt {
            named: "100 blocks",
            away: &[100],
            reach: 262_144.0,
            of_a_thousand: 1,
            at_most: u8::MAX,
        },
        TreesAt {
            named: "250 blocks",
            away: &[250],
            reach: 262_144.0,
            of_a_thousand: 1,
            at_most: u8::MAX,
        },
        TreesAt {
            named: "500 to 1,000 blocks",
            away: &[500, 700, 1_000],
            reach: 262_144.0,
            of_a_thousand: 1,
            at_most: u8::MAX,
        },
        TreesAt {
            named: "in the edge fog, 576 to 960 blocks",
            away: &[590, 660, 730, 800, 870, 940],
            reach: 1_024.0,
            of_a_thousand: 2,
            at_most: 6,
        },
    ];

    /// What [`corner_haze_off`] finds: the pixels that show a tree, the numbers of theirs that
    /// are off at all and by more than 1 of 255, the pixels with one off by more than 3, and
    /// the most one is off.
    #[derive(Default)]
    struct HazeOff {
        shown: usize,
        off: usize,
        over_one: usize,
        over_three: usize,
        most: u8,
    }

    /// A tree of every model a world has beyond its first ring: of the lone oak's trunks the oak
    /// and its silhouette, of a wood's forms the near boxes and the wide.
    fn every_near_tree(
        structures: &cubara_voxel::StructureRegistry,
    ) -> Vec<(crate::trees::TreeModel, Vec<crate::trees::TreePlacement>)> {
        use crate::trees::{TreeModel, TreePlacement, TreeShapes};
        let tree = |height, look, boxes| TreePlacement {
            base: [0; 3],
            height,
            morph: 0,
            rise: 0,
            drop: 0,
            boxes,
            look,
        };
        let Some(crowns) = structures.woods() else {
            let heights = TreeShapes::of(structures).heights;
            let oaks: Vec<_> = heights
                .map(|h| tree(h, Default::default(), false))
                .collect();
            return vec![
                (TreeModel::Oak, oaks.clone()),
                (TreeModel::Silhouette, oaks),
            ];
        };
        let mut forms = std::collections::BTreeMap::new();
        for crown in 0..=u8::MAX {
            let look = cubara_voxel::TreeLook {
                crown,
                turn: crown % 4,
                ..Default::default()
            };
            forms.entry(crowns.form_of(look)).or_insert(look);
        }
        let of = |boxes| {
            let look = move |&look| tree(crowns.get(look).trunk().1, look, boxes);
            forms.values().map(look)
        };
        vec![(TreeModel::Oak, of(false).chain(of(true)).collect())]
    }

    /// **How far the haze at the corners of a near tree is from the haze at every pixel of it**
    /// (`trees_tried.wgsl`), at the share `hour` of a day: every model `assets` has, all round the
    /// eye, so before the sun, beside it and away from it.
    fn corner_haze_off(
        r: &mut Renderer,
        assets: &MeshAssets,
        at: &TreesAt,
        hour: f32,
        keep: Option<&str>,
    ) -> HazeOff {
        use crate::trees::TreesDrawn;
        let eye = glam::DVec3::new(8.5, 100.0, 8.5);
        let looks = [
            glam::Vec3::X,
            glam::Vec3::Z,
            glam::Vec3::NEG_X,
            glam::Vec3::NEG_Z,
        ];
        // Side by side, the widest crowns too.
        let spots: Vec<[i32; 3]> = at
            .away
            .iter()
            .flat_map(|&away| {
                let round = (std::f32::consts::TAU * away as f32 / 24.0) as i32;
                (0..round).map(move |k| {
                    let turned = k as f32 / round as f32 * std::f32::consts::TAU;
                    let out = |c: f32| 8 + (away as f32 * c).round() as i32;
                    [out(turned.cos()), 88 + k * 7 % 9, out(turned.sin())]
                })
            })
            .collect();
        let (device, queue) = (r.device.clone(), r.queue.clone());
        r.set_hour(hour);
        let frame = |r: &mut Renderer, look: glam::Vec3, haze_at_corners: bool| {
            let way = TreesDrawn {
                haze_at_corners,
                ..TreesDrawn::GAME
            };
            r.scene.draw_trees_as(&device, way, || {
                load_whole_tree_models(&device, &queue, assets)
            });
            bare_frame_to(
                r,
                CameraPose {
                    eye,
                    look_dir: look,
                },
                at.reach,
            );
            r.read_frame().expect("an offscreen frame").pixels
        };
        let mut found = HazeOff::default();
        for (model, trees) in every_near_tree(&assets.structures) {
            r.set_standin_trees(3, model, Vec::new());
            // (The first after a change of the fog may still be without it.)
            frame(r, looks[0], true);
            let bare = looks.map(|look| frame(r, look, true));
            for set in 0..trees.len().div_ceil(spots.len()) {
                let one = |(k, &base): (usize, &[i32; 3])| crate::trees::TreePlacement {
                    base,
                    ..trees[(set * spots.len() + k) % trees.len()]
                };
                r.set_standin_trees(3, model, spots.iter().enumerate().map(one).collect());
                for (look, bare) in looks.into_iter().zip(&bare) {
                    let (by_pixel, corners) = (frame(r, look, false), frame(r, look, true));
                    let trees = by_pixel
                        .chunks(4)
                        .zip(corners.chunks(4))
                        .zip(bare.chunks(4));
                    for ((a, b), _) in trees.filter(|((a, _), bare)| a != bare) {
                        found.shown += 1;
                        let far_off = a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 3);
                        found.over_three += usize::from(far_off);
                        for off in a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)) {
                            found.off += usize::from(off > 0);
                            found.over_one += usize::from(off > 1);
                            found.most = found.most.max(off);
                        }
                    }
                    // Toward the evening's sun, which goes down in the west.
                    let west = look == glam::Vec3::NEG_X && set == 0;
                    if let Some(name) = keep.filter(|_| west) {
                        for (which, pixels) in [("old", &by_pixel), ("new", &corners)] {
                            let mut ppm =
                                format!("P6 {HAZE_VIEW_W} {HAZE_VIEW_H} 255\n").into_bytes();
                            ppm.extend(pixels.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
                            std::fs::write(format!("{name}-{which}.ppm"), ppm).expect("a picture");
                        }
                    }
                }
            }
        }
        found
    }

    const HAZE_VIEW_W: u32 = 640;
    const HAZE_VIEW_H: u32 = 360;

    /// The lone oaks (`false`) or the woods of all lands: a renderer for [`corner_haze_off`].
    fn haze_view(wood: bool) -> Option<(Renderer, MeshAssets)> {
        let pose = CameraPose {
            eye: glam::DVec3::new(8.5, 100.0, 8.5),
            look_dir: glam::Vec3::X,
        };
        let palette = materials::Palette {
            wood,
            ..Default::default()
        };
        let (w, h) = (HAZE_VIEW_W, HAZE_VIEW_H);
        Renderer::offscreen_in(w, h, pose, ArenaCapacity::FLOOR, &palette)
    }

    /// **The haze at a near tree's corners is the haze at its pixels, at every hour and every
    /// distance** ([`TREES_AT`] has the bounds). Prints the table, and with `HAZE_KEEP=<folder>`
    /// keeps pictures of it.
    #[test]
    fn near_trees_haze_stays_within_its_bound_at_every_hour_and_distance() {
        let _gpu = crate::gpu_lifecycle::lock();
        let keep = std::env::var("HAZE_KEEP").ok();
        if let Some(to) = &keep {
            std::fs::create_dir_all(to).expect("a folder for the pictures");
        }
        let hours: [f32; 5] = [12.0, 18.75, 19.5, 20.25, 0.0];
        let heads = hours.map(|hour| hour.to_string()).join(" | ");
        println!("| most off (pixels over 3, numbers over 1, numbers off, pixels) | {heads} |");
        let mut over = Vec::new();
        for wood in [false, true] {
            let world = if wood { "woods" } else { "oaks" };
            let Some((mut r, assets)) = haze_view(wood) else {
                crate::headless::skip_or_require_gpu(
                    "near_trees_haze_stays_within_its_bound_at_every_hour_and_distance",
                );
                return;
            };
            for at in &TREES_AT {
                let row = hours.map(|hour| {
                    let kept = keep
                        .as_ref()
                        .filter(|_| wood && [12.0, 19.5, 0.0].contains(&hour));
                    let name = kept.map(|to| format!("{to}/{}-{hour}", at.away[0]));
                    let f = corner_haze_off(&mut r, &assets, at, hour / 24.0, name.as_deref());
                    if f.shown == 0
                        || 1_000 * f.over_three > at.of_a_thousand * f.shown
                        || f.most > at.at_most
                    {
                        over.push(format!(
                            "{world}, {}, at {hour}: {} of {} pixels more than 3 off, the worst {}",
                            at.named, f.over_three, f.shown, f.most
                        ));
                    }
                    format!(
                        "{} ({}, {}, {}, {})",
                        f.most, f.over_three, f.over_one, f.off, f.shown
                    )
                });
                println!("| {world}, {} | {} |", at.named, row.join(" | "));
            }
        }
        assert!(over.is_empty(), "{over:#?}");
    }

    #[test]
    fn a_failed_reinsert_takes_the_nodes_trees_with_its_freed_slot() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_failed_reinsert_takes_the_nodes_trees_with_its_freed_slot",
            );
            return;
        };
        let id = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        let quad = |vertices: usize| {
            let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
            cubara_voxel::Mesh {
                vertices: vec![v; vertices],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..Default::default()
            }
        };
        let node = |id: NodeId, mesh: cubara_voxel::Mesh, trees: Vec<[i32; 3]>| MeshedNode {
            trees: trees
                .into_iter()
                .map(|base| crate::trees::TreePlacement {
                    base,
                    height: 5,
                    morph: 0,
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: Default::default(),
                })
                .collect(),
            id,
            origin: [0, 0, 0],
            scale: 1.0,
            mesh,
            late_cover: cubara_voxel::LateCover::default(),
            local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(32.0)),
            tree_model: crate::trees::TreeModel::Oak,
            rise: 0.0,
            water: None,
        };
        let mut swapped_out = Vec::new();
        let mut sink = ArenaSink {
            arena: &mut r.arena,
            water: &mut r.water,
            trees: &mut r.trees,
            queue: &r.queue,
            swapped_out: &mut swapped_out,
            fades: &mut r.fades,
            rising_trees: &mut r.rising_trees,
            veil: &mut r.veil,
            room: true,
            placed: 0,
            placed_bytes: 0,
            removed: 0,
        };
        assert!(sink
            .try_insert(id, node(id, quad(4), vec![[5, 7, 9]]))
            .is_ok());
        assert_eq!(sink.trees.node_count(), 1);
        let slot = sink.arena.node_index(id).expect("just placed");

        // The same node again, re-meshed too big for the arena -- the
        // insert fails, after the old slot was freed for it.
        let too_big = quad(sink.arena.capacity().vertices as usize + 1);
        assert!(sink
            .try_insert(id, node(id, too_big, vec![[5, 7, 9]]))
            .is_err());
        assert!(
            !sink.arena.contains(id),
            "the failed insert left the old slot"
        );
        // Issue #434: a refusal for want of room is counted, not only logged.
        let usage = sink.arena.usage();
        assert_eq!(
            (usage.refused_inserts, usage.refused_nodes),
            (1, 1),
            "the full arena's refusal was not counted"
        );
        assert_eq!(
            sink.trees.node_count(),
            0,
            "the node's trees survived its slot {slot} being freed, and still index it"
        );
        assert!(
            sink.swapped_out.is_empty(),
            "an edit's re-insert is not a swap-out"
        );

        // Whoever takes that slot next must not inherit them either.
        let other = NodeId {
            level: 1,
            pos: [1, 0, 0],
        };
        assert!(sink
            .try_insert(other, node(other, quad(4), Vec::new()))
            .is_ok());
        assert_eq!(
            sink.arena.node_index(other),
            Some(slot),
            "the freed slot is reused"
        );
        assert_eq!(sink.trees.node_count(), 0);

        // Issue #434: a change of settings makes the arena over at the size
        // the new selection needs. Empty, the new size, and the count of
        // what the old one refused still there.
        let before = r.arena_usage();
        let bigger = ArenaCapacity::new(
            before.vertices_capacity as u64 + 1_000_000,
            before.indices_capacity as u64 + 1_500_000,
        );
        r.set_arena_capacity(bigger);
        let after = r.arena_usage();
        assert_eq!(
            (after.vertices_capacity, after.indices_capacity),
            (bigger.vertices, bigger.indices)
        );
        assert_eq!(after.resident_nodes, 0, "nothing survives the new arena");
        assert_eq!(after.refused_inserts, before.refused_inserts);
    }

    /// **A frame's [`RenderWork`] counts what its uploads did** (issue
    /// #454): the nodes placed and their bytes on the frame that placed
    /// them, the drops on the frame that dropped them, nothing on a frame
    /// that did neither -- and its phases lie inside the frame. Distinct
    /// sizes, so a count of the wrong thing is seen. GPU-backed because the
    /// renderer's frame is the real one; without an adapter it skips.
    /// **A sliding node's lift lives in its slot** (#380; §7's S2): it
    /// lowers the origin the shaders read and the box the arena culls by,
    /// and a rebase keeps it -- the rebase rewrites every origin from the
    /// slots, so a lift kept anywhere else would be undone by the next one.
    #[test]
    fn a_lift_lowers_the_origin_and_the_culling_box_and_survives_a_rebase() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_lift_lowers_the_origin_and_the_culling_box_and_survives_a_rebase",
            );
            return;
        };
        let id = NodeId {
            level: 0,
            pos: [1, 2, 0],
        };
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        let mesh = cubara_voxel::Mesh {
            vertices: vec![v; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0));
        assert!(r.arena.insert(&r.queue, id, [16, 32, 0], 1.0, &mesh, local));
        let at = |r: &Renderer| r.arena.origin_and_box(id).expect("resident");
        assert_eq!(at(&r).0[1], 32.0);
        r.arena.set_lift(id, -2.5);
        let (origin, aabb) = at(&r);
        assert_eq!(origin[1], 29.5, "the origin the shaders read");
        assert_eq!(aabb.min.y, 29.5, "the box the arena culls by");
        assert_eq!(aabb.max.y, 48.0, "the box's top moved");
        assert_eq!(r.arena.lift(id), -2.5);
        r.arena.rebase(&r.queue, [4096, 4096, 0]);
        let (origin, aabb) = at(&r);
        assert_eq!(origin[1], 32.0 - 4096.0 - 2.5, "a rebase undid the lift");
        assert_eq!(aabb.min.y, 32.0 - 4096.0 - 2.5);
        r.arena.set_lift(id, 0.0);
        let (origin, aabb) = at(&r);
        assert_eq!((origin[1], aabb.min.y), (32.0 - 4096.0, 32.0 - 4096.0));
    }

    /// **A node stands late only while it is late, and its slot goes back
    /// to rest** (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): how late
    /// a node stands is kept by its origin slot (`node_late`, which the
    /// cover pass and the trees read), set on every frame it stands late and
    /// put back to 0 on the first frame it does not -- when the eye moves
    /// off, and when the node goes and another takes its slot. A slot left
    /// late would sweep the next node's trees up at rest. And the cover's
    /// own copy of the rising tops' corners comes and goes with its node:
    /// in the arena's usage while it is resident, given back whole when it
    /// leaves.
    /// A renderer over one level-3 node with a late cover of one top, seen
    /// from above, the node standing late.
    fn late_cover_renderer(pose: CameraPose) -> Option<Renderer> {
        let (mut r, _assets) = Renderer::offscreen(64, 64, pose, ArenaCapacity::FLOOR)?;
        let top = |x: u32, z: u32, u_max, v_max| {
            cubara_voxel::Vertex::new(x, 10, z, 3, cubara_voxel::Face::PosY, 0)
                .with_corner(u_max, v_max)
        };
        let mut mesh = cubara_voxel::Mesh {
            vertices: vec![
                top(0, 0, false, false),
                top(0, 8, true, false),
                top(8, 8, true, true),
                top(8, 0, false, true),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        mesh.group_by_face();
        let envelope = cubara_voxel::Envelope {
            n: 16,
            cell: 8,
            rows: vec![40; 256],
            tops: vec![10; 256],
            floors: vec![10; 256],
        };
        let cover = cubara_voxel::LateCover::of(&mesh, &envelope, &Default::default());
        let id = NodeId {
            level: 3,
            pos: [0, 0, 0],
        };
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(128.0));
        assert!(r
            .arena
            .insert_covered(&r.queue, id, [0, 0, 0], 1.0, &mesh, &cover, local));
        r.set_morph(MorphParams {
            bands: [None, None, Some((416.0, 480.0)), None],
            squash: 2.0,
            shift: 48.0,
        });
        Some(r)
    }

    /// One frame with nothing but the world in it, read back.
    fn hour_frame(r: &mut Renderer, pose: CameraPose) -> crate::headless::Frame {
        r.render(
            pose,
            None,
            None,
            &[],
            crate::scene::Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            },
            0.0,
        );
        r.read_frame().expect("an offscreen frame")
    }

    const OVER_THE_COVER: CameraPose = CameraPose {
        eye: glam::DVec3::new(4.0, 70.0, 4.0),
        look_dir: glam::Vec3::new(0.0, -1.0, 0.001),
    };

    /// **The late cover is lit by the hour**, as every other scene shader is
    /// (`tests/golden.rs`, `every_scene_shader_shows_one_hour`): its top is
    /// its daylight self times the hour's light on an up face.
    #[test]
    fn the_late_cover_shows_the_hour() {
        let up = |light: &Lighting| crate::aggregate::face_light(glam::Vec3::Y, light);
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = OVER_THE_COVER;
        let Some(mut r) = late_cover_renderer(pose) else {
            crate::headless::skip_or_require_gpu("the_late_cover_shows_the_hour");
            return;
        };
        let day = hour_frame(&mut r, pose);
        assert_eq!(r.arena.late_covers(), 1, "no cover drawn");
        let centre = ((32 * 64 + 32) * 4) as usize;
        let linear = |c: u8| {
            let v = f32::from(c) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let srgb = |v: f32| {
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            v.clamp(0.0, 1.0) * 255.0
        };
        for t in [0.5, 0.8125, 0.0] {
            r.set_hour(t);
            let frame = hour_frame(&mut r, pose);
            let over = up(&crate::sky::Sky::at(t)) / up(&Lighting::default());
            for c in 0..3 {
                let want = srgb(linear(day.pixels[centre + c]) * over[c]);
                let got = f32::from(frame.pixels[centre + c]);
                assert!(
                    (got - want).abs() <= 3.0,
                    "the cover at {t}, channel {c}: {got} against {want}"
                );
            }
        }
    }

    /// **A new hour builds no pipeline** (design §7.2): a whole day in a
    /// hundred frames, and nothing is compiled -- the hour is in the frame's
    /// uniform, and no pipeline constant moves with it.
    #[test]
    fn a_new_hour_builds_no_pipeline() {
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = OVER_THE_COVER;
        let Some(mut r) = late_cover_renderer(pose) else {
            crate::headless::skip_or_require_gpu("a_new_hour_builds_no_pipeline");
            return;
        };
        r.set_hour(0.0);
        hour_frame(&mut r, pose);
        let built = r.scene.pipeline_builds();
        let constants = |t: f32| mesh_pipeline_constants(&crate::sky::Sky::at(t), 64, 64);
        for i in 0..100 {
            let t = i as f32 / 100.0;
            r.set_hour(t);
            hour_frame(&mut r, pose);
            assert_eq!(
                constants(t),
                constants(0.0),
                "a constant moves with the hour"
            );
        }
        assert_eq!(
            r.scene.pipeline_builds(),
            built,
            "a new hour built a pipeline"
        );
        // The count does see a pipeline being built: another AO floor is one.
        r.scene.set_lighting(
            &r.device,
            Lighting {
                ao_floor: 0.9,
                ..Lighting::default()
            },
        );
        assert!(r.scene.pipeline_builds() > built, "the count sees nothing");
    }

    /// **A frame draws a few tiles of the clouds at most, and most frames
    /// none** (design §7.4). First the noise and one whole map, at the most a
    /// frame may do; then a map every 4 s; with the clock standing still,
    /// nothing; and without clouds nothing ever. Of the finished sky a quarter
    /// at a time is drawn, a map in 0.3 s, and all of it when the first clouds
    /// are there. What the frames made of the last moment is the picture that
    /// is drawn of it at once.
    #[test]
    fn a_frame_draws_little_of_the_clouds() {
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(-0.93, 0.36, 0.25).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 48, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("a_frame_draws_little_of_the_clouds");
            return;
        };
        let mut frame = |clouds: Option<crate::Clouds>| {
            r.set_clouds(clouds);
            r.set_hour(clouds.map_or(0.5, |c| c.days.rem_euclid(1.0) as f32));
            let picture = hour_frame(&mut r, pose);
            let work = r.last_work().encoded;
            ((work.cloud_tiles, work.sky_strips), picture)
        };
        let at = |days| Some(crate::Clouds { seed: 7, days });
        let clear: Vec<_> = (0..3).map(|_| frame(None).0).collect();
        assert_eq!(clear, [(0, 4), (0, 0), (0, 0)], "without clouds");
        // 96 layers of noise, 4 a frame; 1,024 tiles, 16 a frame.
        let first: Vec<_> = (0..88).map(|_| frame(at(4.5)).0).collect();
        assert_eq!(first[..24], [(0, 0); 24]);
        assert_eq!(first[24..87], [(16, 0); 63]);
        assert_eq!(first[87], (16, 4), "the first map of the clouds is there");
        let (work, whole) = frame(at(4.5));
        assert_eq!(work, (0, 0), "a clock that stands still");
        let alone = crate::headless::render(
            Vec::<crate::MeshedNode>::new(),
            crate::Shot {
                width: 64,
                height: 48,
                camera: Some((pose.eye, pose.look_dir)),
                lighting: crate::Sky::at(0.5).with_clouds(at(4.5)),
                ..crate::Shot::default()
            },
        )
        .expect("a GPU");
        let off = whole.pixels.iter().zip(&alone.pixels);
        let off = off.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(off <= 1, "{off} of 255 off the picture drawn at once");
        // Half a second at 60 frames a second of the game's day.
        let mut clock = 4.5;
        let running: Vec<_> = (0..30)
            .map(|_| {
                clock += 1.0 / 60.0 / 3000.0;
                frame(at(clock)).0
            })
            .collect();
        // 128 tiles in it, 16 to a frame that draws any, and 6.7 quarters.
        assert!(
            running
                .iter()
                .all(|(tiles, strips)| [0, 16].contains(tiles) && *strips <= 1),
            "{running:?}"
        );
        let tiles: u32 = running.iter().map(|w| w.0).sum();
        let strips: u32 = running.iter().map(|w| w.1).sum();
        assert!((96..=128).contains(&tiles), "{running:?}");
        assert!((5..=7).contains(&strips), "{running:?}");
    }

    /// **Switching the clouds on does not move the sky**: until their first map
    /// is there it is the clear one, to the bit, however old the world is. A
    /// picture without clouds has nothing for the wind to carry on. It was
    /// carried the wind's whole way since the world began, and what is overhead
    /// stood on the horizon until the next picture was drawn.
    #[test]
    fn switching_the_clouds_on_leaves_the_sky_as_it_is() {
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(0.4, 0.9, -0.2).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 48, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("switching_the_clouds_on_leaves_the_sky_as_it_is");
            return;
        };
        let mut frame = |days: f64, clouds: bool| {
            r.set_clouds(clouds.then_some(crate::Clouds { seed: 7, days }));
            r.set_hour(days.rem_euclid(1.0) as f32);
            hour_frame(&mut r, pose).pixels
        };
        // The first morning of a world, its fourth noon, and years later.
        for days in [0.25, 3.5, 1000.75] {
            let clear = frame(days, false);
            for i in 0..3 {
                assert!(
                    frame(days, true) == clear,
                    "day {days}: another sky in frame {i} after the switch"
                );
            }
        }
    }

    /// **The first clouds come up out of the clear sky** (design §7.4), in as
    /// long as one map of them takes over from another. They stood there from
    /// one frame to the next.
    #[test]
    fn the_first_clouds_come_up_out_of_the_clear_sky() {
        let _gpu = crate::gpu_lifecycle::lock();
        // Up, and away from the noon's sun.
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(0.25, 0.9, -0.35).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 48, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("the_first_clouds_come_up_out_of_the_clear_sky");
            return;
        };
        // A noon with many clouds, at 15 frames a second of the game's day. That
        // is too few for a map in 4 s: one takes 5.3 s, which is 80 frames.
        let mut days = 5.5;
        let mut frame = |clouds: bool| {
            days += 1.0 / 15.0 / 3000.0;
            r.set_clouds(clouds.then_some(crate::Clouds {
                seed: 0x005E_ED00_00C0_FFEE,
                days,
            }));
            r.set_hour(days.rem_euclid(1.0) as f32);
            hour_frame(&mut r, pose).pixels
        };
        let clear = frame(false);
        // 24 frames of noise, 64 of the first map, and 80 in which it comes up.
        let seen: Vec<u32> = (0..24 + 64 + 80)
            .map(|_| {
                let shown = frame(true);
                let off = shown.iter().zip(&clear);
                off.map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>()
            })
            .collect();
        let all = seen[seen.len() - 1];
        let step = seen.windows(2).map(|w| w[0].abs_diff(w[1])).max().unwrap();
        eprintln!("{all} off the clear sky, in steps of {step} at most: {seen:?}");
        assert!(all > 64 * 48 * 15, "hardly a cloud: {all}");
        assert!(seen[87] * 20 < all, "{} of {all} at once", seen[87]);
        assert!(step * 12 < all, "{step} of {all} in one frame");
    }

    /// **After a jump of the clock the old clouds stay where they are**, and go
    /// over into the new time's as one map does into the next (design §7.4). The
    /// wind of the time in between carried them on, and after some days of it a
    /// few texels of the map covered the whole sky.
    #[test]
    fn a_jump_of_the_clock_leaves_the_old_clouds_where_they_are() {
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(0.25, 0.9, -0.35).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 48, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_jump_of_the_clock_leaves_the_old_clouds_where_they_are",
            );
            return;
        };
        let mut frame = |clouds: bool, days: f64| {
            r.set_clouds(clouds.then_some(crate::Clouds {
                seed: 0x005E_ED00_00C0_FFEE,
                days,
            }));
            r.set_hour(days.rem_euclid(1.0) as f32);
            hour_frame(&mut r, pose).pixels
        };
        let off = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let clear = frame(false, 5.5);
        // Four frames a second of the game's day, until the first clouds have
        // come up three parts of four: 24 frames of noise, 64 of their map, 60
        // of 80.
        let (mut days, mut before) = (5.5, Vec::new());
        for _ in 0..24 + 64 + 60 {
            days += 0.25 / 3000.0;
            before = frame(true, days);
        }
        let clouds = off(&before, &clear);
        assert!(clouds > 40, "hardly a cloud to look at: {clouds}");
        // Three days on, and back to the day before. It is the same hour there:
        // the air has the same colours, and nothing but the day tells that the
        // finished sky is of another time.
        for on in [3.0, -1.0] {
            let after = off(&frame(true, days + on), &before);
            assert!(after <= 1, "{on} days on: {after} of 255 off");
        }
    }

    /// **The wind carries the clouds on between two maps**: a picture made with
    /// a map of a while ago is the picture of now, and not of then. Seen with a
    /// clock of a quarter of a second a frame, at which the first map is 42 s
    /// old when it has come up: the wind moves the clouds straight up 7 degrees
    /// in that. That map is the second of the two that show until then, and the
    /// first of them from the next frame on: a picture of each. Without the wind
    /// the clouds would stand still, and jump at every new map. Not all of the
    /// difference goes: in that time they have grown as well, and the veils and
    /// the heaps' tops stand higher than the base the wind is for. Two pictures
    /// of a moment each, the first moved by hand, leave 0.65 to 0.71 of it.
    #[test]
    fn the_wind_carries_the_clouds_on_between_two_maps() {
        const SECOND: f64 = 1.0 / 3000.0;
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(-0.6, 0.8, -0.2).normalize(),
        };
        let (width, height) = (200, 150);
        let Some((mut r, _assets)) = Renderer::offscreen(width, height, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu("the_wind_carries_the_clouds_on_between_two_maps");
            return;
        };
        // A noon with many clouds.
        let start = 5.5;
        let at = |days: f64| crate::Clouds {
            seed: 0x005E_ED00_00C0_FFEE,
            days,
        };
        let exact = |days: f64| {
            let shot = crate::Shot {
                width,
                height,
                camera: Some((pose.eye, pose.look_dir)),
                lighting: crate::Sky::at(days.rem_euclid(1.0) as f32).with_clouds(Some(at(days))),
                ..crate::Shot::default()
            };
            crate::headless::render(Vec::<crate::MeshedNode>::new(), shot).expect("a GPU")
        };
        let mut clock = start;
        let mut run = |frames: u32| {
            let mut last = None;
            for _ in 0..frames {
                clock += 0.25 * SECOND;
                r.set_clouds(Some(at(clock)));
                r.set_hour(clock.rem_euclid(1.0) as f32);
                last = Some(hour_frame(&mut r, pose));
            }
            (clock, last.expect("a frame"))
        };
        let off = |a: &crate::Frame, b: &crate::Frame| -> u32 {
            let bytes = a.pixels.iter().zip(&b.pixels);
            bytes.map(|(a, b)| u32::from(a.abs_diff(*b))).sum()
        };
        // The first map is of the first frame's moment, and there after 88: 24
        // frames of noise, 64 of the map. It comes up in 80 more, and then the
        // second begins to take over.
        let then = exact(start + 0.25 * SECOND);
        for frames in [167, 3] {
            let (days, shown) = run(frames);
            let now = exact(days);
            let (from_now, still) = (off(&shown, &now), off(&then, &now));
            eprintln!(
                "{:.0} s on: {from_now} off the picture of now, which is {still} off the map's",
                (days - start) / SECOND
            );
            assert!(still > 500_000, "nothing moves: {still}");
            assert!(from_now * 5 < still * 4, "{from_now} of {still} off");
        }
    }

    /// **The wind carries the finished sky on between two maps of it**: one kept
    /// for 20 s shows every cloud where the wind has it by then.
    #[test]
    fn the_wind_carries_the_finished_sky_on() {
        let _gpu = crate::gpu_lifecycle::lock();
        // Up, and away from the noon's sun.
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(0.25, 0.9, -0.35).normalize(),
        };
        let (width, height) = (200u32, 150u32);
        let Some((mut r, _assets)) = Renderer::offscreen(width, height, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu("the_wind_carries_the_finished_sky_on");
            return;
        };
        let at = |days: f64| crate::Clouds {
            seed: 0x005E_ED00_00C0_FFEE,
            days,
        };
        let hour = |days: f64| days.rem_euclid(1.0) as f32;
        let frame = |r: &mut Renderer, days: f64| {
            r.set_clouds(Some(at(days)));
            r.set_hour(hour(days));
            hour_frame(r, pose)
        };
        let (then, now) = (5.5, 5.5 + 20.0 / 3000.0);
        // The noise and the first map of the clouds.
        (0..88).for_each(|_| drop(frame(&mut r, then)));
        let before = frame(&mut r, then);
        r.scene.hold_the_sky(hour(now));
        let after = frame(&mut r, now);
        assert_eq!(r.last_work().encoded.sky_strips, 0, "it was drawn anew");

        let vp = pose.view_proj(
            width as f32 / height as f32,
            crate::anchor::Anchor::default(),
        );
        let size = glam::vec2(width as f32, height as f32);
        let back = vp.inverse();
        let way = (at(now).way() - at(then).way()).as_vec2();
        let near = |a: &crate::Frame, x: u32, y: u32| {
            let i = (y * width + x) as usize * 4;
            glam::Vec3::from_array([0, 1, 2].map(|c| f32::from(a.pixels[i + c])))
        };
        let between = |a: &crate::Frame, p: glam::Vec2| {
            let (low, k) = (p.floor(), p - p.floor());
            let (x, y) = (low.x as u32, low.y as u32);
            let row = |y| near(a, x, y).lerp(near(a, x + 1, y), k.x);
            row(y).lerp(row(y + 1), k.y)
        };
        let (mut moved, mut still, mut pixels) = (0.0, 0.0, 0);
        for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
            let middle = (glam::vec2(x as f32, y as f32) + 0.5) / size * 2.0 - 1.0;
            let ends =
                [0.1f32, 0.9].map(|z| back.project_point3(glam::vec3(middle.x, -middle.y, z)));
            let dir = (ends[0] - ends[1]).normalize();
            // Where the wind has carried it from.
            let from = dir + glam::vec3(way.x, 0.0, way.y) * dir.y;
            let clip = vp * from.extend(0.0);
            let there = clip.truncate().truncate() / clip.w;
            let there = (glam::vec2(there.x, -there.y) + 1.0) / 2.0 * size - 0.5;
            if there.min_element() < 0.0 || (size - there).min_element() < 2.0 {
                continue;
            }
            pixels += 1;
            let seen = near(&after, x, y);
            moved += (seen - between(&before, there)).abs().element_sum();
            still += (seen - near(&before, x, y)).abs().element_sum();
        }
        eprintln!(
            "{pixels} pixels: {moved:.0} off where the wind has it, {still:.0} off where it was"
        );
        assert!(pixels > 20_000, "{pixels} pixels");
        assert!(still > 3.0 * pixels as f32, "nothing moves: {still}");
        assert!(moved * 6.0 < still, "{moved} of {still} off");
    }

    /// **After a jump of the clock the sky is the new moment's, all of it**: the
    /// frame is the picture that is made of that moment alone. With the colours
    /// of a noon, or the stars of one, a night that is slept through would begin
    /// under an empty sky.
    #[test]
    fn a_jump_of_the_clock_shows_the_picture_of_the_new_moment() {
        let _gpu = crate::gpu_lifecycle::lock();
        // The evening's sun, the midnight's moon and stars stand in it by turns.
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 8.0),
            look_dir: glam::Vec3::new(-0.9, 0.4, 0.3).normalize(),
        };
        let (width, height) = (320, 240);
        let Some((mut r, _assets)) = Renderer::offscreen(width, height, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(
                "a_jump_of_the_clock_shows_the_picture_of_the_new_moment",
            );
            return;
        };
        for hour in [12.0, 0.0, 19.0, 3.0] {
            let hour = hour / 24.0;
            r.set_hour(hour);
            let shown = hour_frame(&mut r, pose);
            let shot = crate::Shot {
                width,
                height,
                camera: Some((pose.eye, pose.look_dir)),
                lighting: crate::Sky::at(hour),
                ..crate::Shot::default()
            };
            let alone = crate::headless::render(Vec::<crate::MeshedNode>::new(), shot);
            let alone = alone.expect("a GPU");
            let off = shown.pixels.iter().zip(&alone.pixels);
            let off = off.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 1, "at {hour}: {off} of 255 off");
        }
    }

    #[test]
    fn a_node_stands_late_only_while_it_is_late_and_its_slot_goes_back_to_rest() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        // Over a level-3 node at the origin, looking down into it.
        let pose = CameraPose {
            eye: glam::DVec3::new(64.0, 150.0, 64.0),
            look_dir: glam::Vec3::new(0.3, -1.0, 0.2).normalize(),
        };
        let name = "a_node_stands_late_only_while_it_is_late_and_its_slot_goes_back_to_rest";
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(name);
            return;
        };
        // One top face over the node's first cell at row 10, and an envelope
        // 30 blocks over it: a cover of one top.
        let top = |x: u32, z: u32, u_max, v_max| {
            cubara_voxel::Vertex::new(x, 10, z, 3, cubara_voxel::Face::PosY, 0)
                .with_corner(u_max, v_max)
        };
        let mut mesh = cubara_voxel::Mesh {
            vertices: vec![
                top(0, 0, false, false),
                top(0, 8, true, false),
                top(8, 8, true, true),
                top(8, 0, false, true),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        mesh.group_by_face();
        // The face at row 10 is its column's own top, 30 blocks under the
        // cell's highest column.
        let envelope = cubara_voxel::Envelope {
            n: 16,
            cell: 8,
            rows: vec![40; 256],
            tops: vec![10; 256],
            floors: vec![10; 256],
        };
        let cover = cubara_voxel::LateCover::of(&mesh, &envelope, &Default::default());
        assert_eq!((cover.tops(), cover.max_rise()), (1, 30));
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(128.0));
        let covered = NodeId {
            level: 3,
            pos: [0, 0, 0],
        };
        // Beside it, the same mesh with no cover: a node that never rises.
        let flat = NodeId {
            level: 3,
            pos: [1, 0, 0],
        };
        let empty = r.arena.usage();
        assert!(r
            .arena
            .insert_covered(&r.queue, covered, [0, 0, 0], 1.0, &mesh, &cover, local));
        assert!(r
            .arena
            .insert(&r.queue, flat, [128, 0, 0], 1.0, &mesh, local));
        let slot = |r: &Renderer, id| r.arena.node_index(id).expect("resident");
        let (covered_slot, flat_slot) = (slot(&r, covered), slot(&r, flat));
        // The cover's four vertices and six indices beside the two meshes'.
        assert_eq!(r.arena.late_cover_usage(), (4, 6));
        let usage = r.arena.usage();
        assert_eq!(
            (
                usage.vertices_used - empty.vertices_used,
                usage.indices_used - empty.indices_used
            ),
            (4 + 4 + 4, 6 + 6 + 6),
            "two meshes and one cover"
        );
        let offsets = r.arena.slot_offsets();

        // The game's level-2 band alone: a level-3 node this near stands
        // wholly late.
        let late = MorphParams {
            bands: [None, None, Some((416.0, 480.0)), None],
            squash: 2.0,
            shift: 48.0,
        };
        let frame = |r: &mut Renderer, morph: MorphParams| {
            r.set_morph(morph);
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
        };
        let at_rest = |r: &Renderer, when: &str| {
            assert_eq!(r.arena.late_covers(), 0, "{when}: a cover drawn at rest");
            let late: Vec<u32> = (0..crate::arena::MAX_NODES)
                .filter(|&i| r.arena.late_at(i) != 0.0)
                .collect();
            assert!(late.is_empty(), "{when}: slots {late:?} left late");
            // And what reads the slots reads nothing: the trees are drawn
            // by the pipeline that does not look (`TreePipelines::rest`).
            assert!(
                !r.arena.any_late() && r.arena.late().is_empty() && !r.scene.sweeps_trees(&r.arena),
                "{when}: the trees would be drawn by the late pipeline at rest"
            );
        };

        frame(&mut r, MorphParams::OFF);
        at_rest(&r, "before anything stood late");

        frame(&mut r, late);
        assert_eq!(r.arena.late_at(covered_slot), 1.0, "the covered node");
        assert_eq!(
            r.arena.late_at(flat_slot),
            1.0,
            "a node with nothing to raise stands late too: its trees are swept"
        );
        assert_eq!(
            r.arena.late_covers(),
            1,
            "one late node with a cover in view, one draw"
        );
        assert!(
            r.arena.any_late()
                && r.arena.late().len() == crate::arena::MAX_NODES as usize
                && r.scene.sweeps_trees(&r.arena),
            "the trees are drawn swept while a node stands late"
        );
        // A second late frame keeps it late, once.
        frame(&mut r, late);
        assert_eq!(r.arena.late_at(covered_slot), 1.0);
        assert_eq!(r.arena.late_covers(), 1);

        // The eye's band moves off: back at rest, the slot back to 0.
        frame(&mut r, MorphParams::OFF);
        at_rest(&r, "after standing late");

        // **Whatever the transition** (the review of 2026-12-09): with no
        // morph drawn -- `--transition dither`, `--no-morph` -- and the
        // schedule's bands handed in for lateness, the node stands late all
        // the same, and wholly: the finer level stands at its own heights.
        // As first written lateness was read off the drawn bands alone,
        // and this frame was at rest.
        r.set_late_bands(late);
        frame(&mut r, MorphParams::OFF);
        assert_eq!(
            r.arena.late_at(covered_slot),
            1.0,
            "no morph drawn, the schedule's bands handed in"
        );
        assert_eq!(r.arena.late_covers(), 1);
        // A node going out in a dissolve stands late until it has gone; one
        // staged, or coming in, does not (#492).
        r.scene.enable_dissolve(&r.device);
        for (cover, late) in [
            ([1.0, 0.25], 1),
            (crate::dissolve::HIDDEN, 0),
            ([0.25, 0.0], 0),
        ] {
            r.arena.set_cover(covered, cover);
            frame(&mut r, MorphParams::OFF);
            assert_eq!(
                (r.arena.late_at(covered_slot), r.arena.late_covers()),
                (late as f32, late),
                "with cover {cover:?}"
            );
        }
        assert_eq!(r.arena.late_at(flat_slot), 1.0, "the node beside it, whole");
        r.arena.set_cover(covered, crate::dissolve::FULL);
        frame(&mut r, MorphParams::OFF);
        assert_eq!(
            r.arena.late_at(covered_slot),
            1.0,
            "whole again, late again"
        );
        // Nor does a node behind the veil (#465): nothing of it is drawn,
        // and that is its cover too.
        r.veil_nodes([covered]);
        frame(&mut r, MorphParams::OFF);
        assert_eq!(
            (r.arena.late_at(covered_slot), r.arena.late_covers()),
            (0.0, 0),
            "while the late node is veiled"
        );
        assert_eq!(r.arena.late_at(flat_slot), 1.0, "the node beside it, drawn");
        r.unveil_nodes([covered]);
        frame(&mut r, MorphParams::OFF);
        assert_eq!(
            (r.arena.late_at(covered_slot), r.arena.late_covers()),
            (1.0, 1),
            "drawn again, late again, with its cover"
        );
        // And handing the bands in turned no morph on.
        assert_eq!(r.morph(), MorphParams::OFF);
        r.set_late_bands(MorphParams::OFF);
        frame(&mut r, MorphParams::OFF);
        at_rest(&r, "after the schedule's bands were taken away");

        // Late again, and then the node goes while it stands late: the node
        // that takes its slot (the free list hands the last one back first)
        // does not inherit how late it stood.
        frame(&mut r, late);
        assert_eq!(r.arena.late_at(covered_slot), 1.0);
        r.arena.remove(covered);
        let heir = NodeId {
            level: 3,
            pos: [0, 0, 1],
        };
        assert!(r
            .arena
            .insert(&r.queue, heir, [0, 0, 128], 1.0, &mesh, local));
        assert_eq!(slot(&r, heir), covered_slot, "the freed slot, taken again");
        assert_eq!(
            r.arena.late_cover_usage(),
            (0, 0),
            "the cover left with its node"
        );
        frame(&mut r, MorphParams::OFF);
        at_rest(&r, "after a late node's slot was taken by another node");

        // And the cover's room was given back whole: the same nodes put
        // back land where they were.
        r.arena.remove(heir);
        r.arena.remove(flat);
        assert!(r
            .arena
            .insert_covered(&r.queue, covered, [0, 0, 0], 1.0, &mesh, &cover, local));
        assert!(r
            .arena
            .insert(&r.queue, flat, [128, 0, 0], 1.0, &mesh, local));
        assert_eq!(r.arena.slot_offsets(), offsets, "the cover's room leaked");
    }

    /// **A late node's tree is swept both ways on the GPU, and a resting
    /// node's stands as it is** (issue #423; `trees.wgsl`'s `vs_late` and
    /// `vs_main`, [`TreePipelines`]): one oak 60 blocks up in a level-3
    /// node, seen side-on against nothing. Standing late, the node's tree
    /// reaches higher by its rise and lower by its drop than at rest; back
    /// at rest it is drawn where it was. Goes red with the drop left out of
    /// `vs_late` (the finer tree that stands lower, uncovered: the review
    /// of 2026-12-09), with the rise left out, with the scene drawing a
    /// late frame's trees by the resting pipeline, and with a slot left
    /// late.
    #[test]
    fn a_late_nodes_tree_is_swept_up_and_down_and_a_resting_ones_stands_still() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_late_nodes_tree_is_swept_up_and_down_and_a_resting_ones_stands_still";
        // Level with the tree, 40 blocks off, looking along x.
        let pose = CameraPose {
            eye: glam::DVec3::new(-36.0, 64.0, 4.5),
            look_dir: glam::Vec3::X,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(96, 160, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(name);
            return;
        };
        r.set_clear_color(wgpu::Color {
            r: 1.0,
            g: 0.0,
            b: 1.0,
            a: 1.0,
        });
        // The node's ground: one top face far under the view.
        let top = |x: u32, z: u32, u_max, v_max| {
            cubara_voxel::Vertex::new(x, 10, z, 3, cubara_voxel::Face::PosY, 0)
                .with_corner(u_max, v_max)
        };
        let mut mesh = cubara_voxel::Mesh {
            vertices: vec![
                top(0, 0, false, false),
                top(0, 8, true, false),
                top(8, 8, true, true),
                top(8, 0, false, true),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        mesh.group_by_face();
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(128.0));
        let id = NodeId {
            level: 3,
            pos: [0, 0, 0],
        };
        assert!(r.arena.insert(&r.queue, id, [0, 0, 0], 1.0, &mesh, local));
        let slot = r.arena.node_index(id).expect("resident");
        r.trees.insert(
            id,
            slot,
            [0, 0, 0],
            crate::trees::TreeModel::Oak,
            vec![crate::trees::TreePlacement {
                base: [4, 60, 4],
                height: 5,
                morph: 0,
                rise: 5,
                drop: 7,
                boxes: false,
                look: Default::default(),
            }],
            local,
        );
        let late = MorphParams {
            bands: [None, None, Some((416.0, 480.0)), None],
            squash: 2.0,
            shift: 48.0,
        };
        // The first and the last row of the frame that show the tree.
        let rows = |r: &mut Renderer, morph: MorphParams| -> (usize, usize) {
            r.set_morph(morph);
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            let frame = r.read_frame().expect("an offscreen frame");
            let shown: Vec<usize> = frame
                .pixels
                .chunks(4 * frame.width as usize)
                .enumerate()
                .filter(|(_, row)| {
                    row.chunks(4)
                        .any(|p| !(p[0] >= 250 && p[1] <= 5 && p[2] >= 250))
                })
                .map(|(y, _)| y)
                .collect();
            (
                *shown.first().expect("the tree is in view"),
                *shown.last().expect("the tree is in view"),
            )
        };
        let rest = rows(&mut r, MorphParams::OFF);
        assert!(
            rest.0 > 20 && rest.1 < 140 && rest.1 - rest.0 >= 10,
            "the tree at rest, rows {rest:?}: whole in view, nothing else"
        );
        let swept = rows(&mut r, late);
        assert!(r.scene.sweeps_trees(&r.arena));
        // Rows count down the frame: higher is a smaller row.
        assert!(
            swept.0 + 5 <= rest.0,
            "late, the tree reaches no higher: rows {swept:?}, at rest {rest:?}"
        );
        assert!(
            swept.1 >= rest.1 + 5,
            "late, the tree reaches no lower: rows {swept:?}, at rest {rest:?}"
        );
        assert_eq!(rows(&mut r, MorphParams::OFF), rest, "back at rest");
        assert!(!r.scene.sweeps_trees(&r.arena));
    }

    /// **A flush writes the sliding nodes' origins, and of the slots between
    /// them only the gaps it may close** (#477). Slots come from a
    /// last-in-first-out free list, so after some streaming the sliding
    /// nodes' slots are scattered. A write costs more than
    /// [`LIFT_MERGE_GAP`](crate::arena::LIFT_MERGE_GAP) slots' bytes
    /// (`lift_flush_cost_report`), so runs of sliding slots at most that far
    /// apart go up in one write, the unchanged slots between them written
    /// again from the arena's own copy; runs further apart are written
    /// apart, never the range between them, which is what one write of the
    /// range (#470) did. The bytes counted are those handed to the writes.
    #[test]
    fn a_flush_writes_the_sliding_nodes_origins_and_only_the_gaps_it_may() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::arena::{LiftFlush, LIFT_MERGE_GAP};
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_flush_writes_the_sliding_nodes_origins_and_only_the_gaps_it_may",
            );
            return;
        };
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        let mesh = cubara_voxel::Mesh {
            vertices: vec![v; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0));
        let id = |x: i32| NodeId {
            level: 0,
            pos: [x, 0, 0],
        };
        let insert = |r: &mut Renderer, x: i32| {
            assert!(r
                .arena
                .insert(&r.queue, id(x), [16 * x, 0, 0], 1.0, &mesh, local));
        };
        for x in 0..10 {
            insert(&mut r, x);
        }
        // Slots 1, 4 and 7 freed and taken again: 7, 4, 1.
        for x in [1, 4, 7] {
            r.arena.remove(id(x));
        }
        for x in [11, 14, 17] {
            insert(&mut r, x);
        }
        assert_eq!(
            [11, 14, 17, 2].map(|x| r.arena.node_index(id(x))),
            [Some(7), Some(4), Some(1), Some(2)]
        );
        assert_eq!(
            r.arena.flush_lifts(&r.queue),
            LiftFlush::default(),
            "nothing slides"
        );
        // Three nodes slide, one of them lowered twice: slots 7, 1 and 2.
        let slide = |r: &mut Renderer| {
            for (x, lift) in [(11, -1.0), (17, -2.0), (2, -0.5), (11, -1.5)] {
                r.arena.set_lift(id(x), lift);
            }
        };
        slide(&mut r);
        let exact = r.arena.flush_lifts_merging(&r.queue, 0);
        assert_eq!(
            exact,
            LiftFlush {
                changed: 3,
                written: 3,
                writes: 2,
                span: 7
            },
            "each run alone: slots 1 and 2, then 7"
        );
        assert_eq!((exact.bytes(), exact.span_bytes()), (48, 112));
        assert_eq!(
            r.arena.flush_lifts(&r.queue),
            LiftFlush::default(),
            "flushed once"
        );
        // The game's: the gap of four slots closed, one write.
        slide(&mut r);
        assert_eq!(
            r.arena.flush_lifts(&r.queue),
            LiftFlush {
                changed: 3,
                written: 7,
                writes: 1,
                span: 7
            }
        );
        // A slot further from these than the gap: two writes, of the
        // sliding slots alone.
        let far = LIFT_MERGE_GAP as i32 + 9;
        for x in 10..=far {
            if !r.arena.contains(id(x)) {
                insert(&mut r, x);
            }
        }
        let far_slot = r.arena.node_index(id(far)).expect("resident");
        assert!(
            far_slot - 3 > LIFT_MERGE_GAP,
            "{} unchanged slots from slot 2: no wider than the game closes",
            far_slot - 3
        );
        r.arena.set_lift(id(2), -0.5);
        r.arena.set_lift(id(far), -0.5);
        let apart = r.arena.flush_lifts(&r.queue);
        assert_eq!(
            apart,
            LiftFlush {
                changed: 2,
                written: 2,
                writes: 2,
                span: far_slot - 1
            },
            "the slots between written, though the gap is wider than the game closes"
        );
        assert_eq!(apart.bytes(), 32);
    }

    /// A covered window has no texture to give, and the game's loop goes on:
    /// what the streaming and the frame queued has to reach the GPU all the
    /// same, or it stays in memory for as long as the window is covered. A
    /// skipped frame sent nothing, and the game grew by 24 GB in six minutes
    /// behind another window, until the Mac it ran on gave up (2026-12-16).
    #[test]
    fn a_frame_with_no_texture_sends_what_it_queued() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("a_frame_with_no_texture_sends_what_it_queued");
            return;
        };
        // Stands for the streaming, which writes between the frames.
        let upload = r.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4096,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frames = |r: &mut Renderer, count: u32| {
            for _ in 0..count {
                r.queue.write_buffer(&upload, 0, &[7; 4096]);
                let hud = crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                };
                r.render(pose, None, None, &[], hud, 1000.0);
            }
            let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
            r.device.get_internal_counters().hal.buffers.read()
        };
        r.no_texture = true;
        let before = frames(&mut r, 20);
        assert!(before > 0, "nothing is counted: the test could not fail");
        let after = frames(&mut r, 500);
        assert!(
            after <= before + 8,
            "{before} buffers alive after 20 frames without a texture, {after} after 500 more"
        );
    }

    /// MEASUREMENT (#477): what a flush of the slides' origins costs on the
    /// CPU, by how many unchanged slots it may write to save a write
    /// (`flush_lifts_merging`'s gap: 0 writes each run of changed slots
    /// alone, `u32::MAX` the whole range in one, as #470 built it). wgpu
    /// makes a staging buffer for every `write_buffer`, so a write has a
    /// cost of its own besides its bytes. The slots are the low flight's
    /// shape (its `LIFTS` line: 31 changed slots in 26 runs over 1,400 at
    /// p50, 115 in 101 over 1,788 at p99) and #380's budget case, 2,000
    /// sliding nodes over every slot. Printed: the flush, the submit that
    /// hands its writes to the GPU, and the wait until the GPU has done
    /// them, median and p90 over 400 frames.
    ///
    /// ```text
    /// cargo test -p cubara-render --release --lib -- --ignored --nocapture lift_flush_cost_report
    /// ```
    #[test]
    #[ignore = "a measurement, not a check: prints what a flush of the slides' origins costs"]
    fn lift_flush_cost_report() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("lift_flush_cost_report");
            return;
        };
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        let mesh = cubara_voxel::Mesh {
            vertices: vec![v; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let local = crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0));
        let id = |k: u32| NodeId {
            level: 0,
            pos: [(k % 128) as i32, 0, (k / 128) as i32],
        };
        let slots = crate::arena::MAX_NODES;
        for k in 0..slots {
            let [x, _, z] = id(k).pos;
            assert!(r
                .arena
                .insert(&r.queue, id(k), [16 * x, 0, 16 * z], 1.0, &mesh, local));
        }
        r.queue.submit([]);
        let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
        // A fixed scatter: `count` distinct slots below `span`.
        let scatter = |count: u32, span: u32| -> Vec<u32> {
            let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
            let mut chosen = std::collections::BTreeSet::new();
            while chosen.len() < count as usize {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                chosen.insert(((seed >> 33) % u64::from(span)) as u32);
            }
            chosen.into_iter().collect()
        };
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        for (name, count, span) in [
            ("low flight p50", 31, 1_400),
            ("low flight p99", 115, 1_790),
            ("2,000 sliding", 2_000, slots),
        ] {
            let chosen = scatter(count, span);
            for gap in [0, 4, 16, 64, 256, 1_024, u32::MAX] {
                let (mut flush, mut submit, mut wait) = (Vec::new(), Vec::new(), Vec::new());
                let mut last = crate::arena::LiftFlush::default();
                for frame in 0..400u32 {
                    let lift = -0.25 * (1 + frame % 20) as f32;
                    for &k in &chosen {
                        r.arena.set_lift(id(k), lift);
                    }
                    let t0 = std::time::Instant::now();
                    last = r.arena.flush_lifts_merging(&r.queue, gap);
                    let t1 = std::time::Instant::now();
                    r.queue.submit([]);
                    let t2 = std::time::Instant::now();
                    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
                    flush.push(t1 - t0);
                    submit.push(t2 - t1);
                    wait.push(t2.elapsed());
                }
                flush.sort_unstable();
                submit.sort_unstable();
                wait.sort_unstable();
                let at = |v: &[std::time::Duration], q: usize| ms(v[v.len() * q / 100]);
                eprintln!(
                    "MEASURE #477 {name}, gap {gap}: {} changed slots, {} written in {} \
                     writes; flush median {:.4} ms p90 {:.4}, submit median {:.4} ms p90 {:.4}, \
                     the GPU done after median {:.4} ms p90 {:.4}",
                    last.changed,
                    last.written,
                    last.writes,
                    at(&flush, 50),
                    at(&flush, 90),
                    at(&submit, 50),
                    at(&submit, 90),
                    at(&wait, 50),
                    at(&wait, 90),
                );
            }
        }
    }

    /// **The far trees follow the far terrain's `set_far_shown`** (#424,
    /// #477): they stand on it, so while none of it can be seen they are
    /// not drawn -- the frame is the one with no far trees at all -- and
    /// shown again, the same frame as before.
    #[test]
    fn the_far_trees_are_not_drawn_while_the_far_terrain_is_not() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::FarTreePlacement;
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::new(1.0, -0.2, 0.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 1080, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu(
                "the_far_trees_are_not_drawn_while_the_far_terrain_is_not",
            );
            return;
        };
        let frame = |r: &mut Renderer| {
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                300_000.0,
            );
            (
                r.read_frame().expect("an offscreen frame").pixels,
                r.last_work().encoded.far_trees,
            )
        };
        frame(&mut r);
        let (bare, none) = frame(&mut r);
        assert_eq!(none, 0);
        let row: Vec<FarTreePlacement> = (0..20)
            .map(|k| FarTreePlacement {
                base: [1100 + 40 * k, 40, 8],
                height: 5,
                look: Default::default(),
            })
            .collect();
        r.far_trees.insert(1, row.clone());
        let (shown, drawn) = frame(&mut r);
        assert_eq!(drawn, 20, "every tree in view handed over and drawn");
        let worked = r.far_trees.workings_out();
        let changed = shown
            .chunks(4)
            .zip(bare.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > 20,
            "only {changed} pixels of far trees in view: this pins little"
        );
        r.set_far_shown(false);
        let (hidden, drawn) = frame(&mut r);
        assert_eq!(drawn, 0, "far trees drawn while the far terrain is not");
        assert!(
            hidden == bare,
            "far trees on screen while the far terrain is not"
        );
        // Their patch goes and comes back while hidden: the trees in reach
        // are stale, and still not worked out while none can be seen.
        r.far_trees.remove(1);
        r.far_trees.insert(1, row);
        frame(&mut r);
        assert_eq!(
            r.far_trees.workings_out(),
            worked,
            "far trees worked out while the far terrain is not shown"
        );
        r.set_far_shown(true);
        let (again, drawn) = frame(&mut r);
        assert_eq!(drawn, 20);
        assert_eq!(
            r.far_trees.workings_out(),
            worked + 1,
            "shown again, worked out again"
        );
        assert!(again == shown, "shown again, the same frame");
    }

    /// **A frame that draws no voxel node binds nothing of theirs** (#477):
    /// not the nodes' pipeline nor its three bind groups -- the only voxel
    /// work left at the gate's flight eye, which draws the far terrain
    /// alone -- and with a node in view, it does.
    #[test]
    fn a_frame_with_no_voxel_node_binds_no_voxel_pipeline() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 40.0),
            look_dir: glam::Vec3::new(0.0, -32.0, -32.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_frame_with_no_voxel_node_binds_no_voxel_pipeline",
            );
            return;
        };
        let frame = |r: &mut Renderer| {
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            r.last_work().encoded.voxels
        };
        assert!(!frame(&mut r), "bound with no voxel node resident");
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        r.apply_node_updates(
            Vec::new(),
            [MeshedNode {
                id: NodeId {
                    level: 0,
                    pos: [0, 0, 0],
                },
                origin: [0, 0, 0],
                scale: 1.0,
                mesh: cubara_voxel::Mesh {
                    vertices: vec![v; 4],
                    indices: vec![0, 1, 2, 0, 2, 3],
                    ..Default::default()
                },
                late_cover: cubara_voxel::LateCover::default(),
                local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
                trees: Vec::new(),
                tree_model: crate::trees::TreeModel::Oak,
                rise: 0.0,
                water: None,
            }],
        );
        assert!(frame(&mut r), "a node in view, and its pipeline not bound");
        r.render(
            CameraPose {
                eye: pose.eye,
                look_dir: -pose.look_dir,
            },
            None,
            None,
            &[],
            crate::scene::Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            },
            0.0,
        );
        assert!(
            !r.last_work().encoded.voxels,
            "bound with the only node behind the eye"
        );
    }

    /// **No lamp, no second draw** (`docs/LIGHT.md` §6.4, §11.1): a frame
    /// with no node a lamp lights lists none for the lamp's pipeline and
    /// binds it for none, so it costs what it did. One lit corner puts its
    /// node, and only its node, on the lamp's list, and the frame draws
    /// that list; a frame whose only node in view is lit by a lamp still
    /// binds what the voxel block reads. A lit node that dissolves is drawn
    /// by the dissolve, and with the lamp gone the list is empty again.
    #[test]
    fn no_lamp_no_second_draw() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 40.0),
            look_dir: glam::Vec3::new(0.0, -32.0, -32.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("no_lamp_no_second_draw");
            return;
        };
        r.set_transition(crate::Transition::Dither);
        let frame = |r: &mut Renderer| {
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            r.last_work()
        };
        // Two nodes side by side, a quad each: `lit` blocks of lamp light on
        // one corner of it.
        let node = |x: i32, lit: u32| {
            let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
            let mut vertices = vec![v; 4];
            vertices[2] = v.with_block_light(lit, false);
            MeshedNode {
                id: NodeId {
                    level: 0,
                    pos: [x, 0, 0],
                },
                origin: [16 * x, 0, 0],
                scale: 1.0,
                mesh: cubara_voxel::Mesh {
                    vertices,
                    indices: vec![0, 1, 2, 0, 2, 3],
                    ..Default::default()
                },
                late_cover: cubara_voxel::LateCover::default(),
                local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
                trees: Vec::new(),
                tree_model: crate::trees::TreeModel::Oak,
                rise: 0.0,
                water: None,
            }
        };
        let (plain, lamp) = (node(0, 0), node(-1, 9));
        let (plain_id, lamp_id) = (plain.id, lamp.id);

        // No lamp: nothing listed, nothing drawn by the lamp's pipeline.
        r.apply_node_updates(Vec::new(), [plain]);
        let work = frame(&mut r);
        let alone = r.arena.usage().visible_draws;
        assert_eq!((work.drawn_nodes, r.arena.lamp_draws()), (1, 0));
        assert_eq!(work.encoded.lamps, 0, "a lamp's draw with no lamp");
        assert!(work.encoded.voxels && alone > 0);

        // A lamp lights the node beside it: that node's draws, and no other,
        // go through the lamp's pipeline. The plain node's stay what they were.
        r.apply_node_updates(Vec::new(), [lamp]);
        let work = frame(&mut r);
        let listed = r.arena.lamp_draws();
        assert_eq!(work.drawn_nodes, 2);
        assert!(listed > 0, "a node a lamp lights is not listed for it");
        assert_eq!(work.encoded.lamps, listed, "listed and not drawn");
        assert_eq!(
            r.arena.usage().visible_draws,
            alone + listed,
            "the plain node's draws moved"
        );

        // Dissolving, it is the dissolve's to draw.
        r.arena.set_cover(lamp_id, [0.5, 0.0]);
        let work = frame(&mut r);
        assert_eq!((r.arena.lamp_draws(), work.encoded.lamps), (0, 0));
        assert_eq!(work.encoded.dissolving, listed);
        r.arena.set_cover(lamp_id, crate::dissolve::FULL);

        // The only node in view is lit by a lamp: the block still binds.
        r.apply_node_updates([Leaving::from(plain_id)], Vec::new());
        let work = frame(&mut r);
        assert_eq!(work.drawn_nodes, 1);
        assert!(
            work.encoded.voxels,
            "nothing bound for a frame of lit nodes"
        );
        assert_eq!(
            (work.encoded.lamps, r.arena.usage().visible_draws),
            (listed, listed)
        );

        // And with the lamp gone the list is empty again.
        r.apply_node_updates([Leaving::from(lamp_id)], [node(0, 0)]);
        let work = frame(&mut r);
        assert_eq!((r.arena.lamp_draws(), work.encoded.lamps), (0, 0));
        assert_eq!(r.arena.usage().visible_draws, alone);
    }

    /// **No torch in sight, no draw** (`docs/LIGHT.md` §9.6): a frame in which
    /// none stands, or in which they all stand behind the eye or in a node that is
    /// not shown yet, draws nothing of what lies on the floor. The ones in view
    /// are one draw together, whichever nodes they stand in, and so are they in a
    /// node that has nothing else; and with the node goes its torch.
    #[test]
    fn no_torch_in_sight_no_draw() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let at = |look: glam::Vec3| CameraPose {
            eye: glam::DVec3::new(8.0, 8.0, 40.0),
            look_dir: look,
        };
        let (ahead, away) = (at(glam::Vec3::NEG_Z), at(glam::Vec3::Z));
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, ahead, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu("no_torch_in_sight_no_draw");
            return;
        };
        r.set_floor_looks(&crate::floor::FloorLooks {
            tiles: vec![vec![255; 16 * 16 * 4]; 3],
            looks: vec![Some(crate::floor::FloorLook::Torch([0, 1, 2]))],
        });
        let draws = |r: &mut Renderer, pose: CameraPose| {
            let hud = crate::scene::Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            };
            r.render(pose, None, None, &[], hud, 0.0);
            r.floor_draws()
        };
        // A node of air with so many torches in a row, and nothing else.
        let node = |x: i32, torches: u8| MeshedNode {
            id: NodeId {
                level: 0,
                pos: [x, 0, 0],
            },
            origin: [16 * x, 0, 0],
            scale: 1.0,
            mesh: cubara_voxel::Mesh {
                torches: (0..torches)
                    .map(|k| cubara_voxel::Torch {
                        at: [k, 8, 0],
                        on: cubara_voxel::Face::PosZ,
                        sky: 0,
                    })
                    .collect(),
                ..Default::default()
            },
            late_cover: cubara_voxel::LateCover::default(),
            local_aabb: crate::culling::Aabb::NOTHING,
            trees: Vec::new(),
            tree_model: crate::trees::TreeModel::Oak,
            rise: 0.0,
            water: None,
        };
        let id = |x: i32| node(x, 0).id;

        r.apply_node_updates(Vec::new(), [node(0, 0)]);
        assert_eq!(draws(&mut r, ahead), 0, "with none anywhere");
        r.apply_node_updates(Vec::new(), [node(0, 3), node(1, 2)]);
        assert_eq!(draws(&mut r, ahead), 1, "all five in one");
        assert_eq!(draws(&mut r, away), 0, "behind the eye");
        r.apply_node_updates([Leaving::from(id(0)), Leaving::from(id(1))], Vec::new());
        assert_eq!(draws(&mut r, ahead), 0, "gone with their nodes");
        r.apply_node_updates_veiled(Vec::new(), [node(0, 3)], |_| true);
        assert_eq!(draws(&mut r, ahead), 0, "in a node not shown yet");
        r.unveil_nodes([id(0)]);
        assert_eq!(draws(&mut r, ahead), 1, "in a node that is");
        r.clear_nodes();
        assert_eq!(draws(&mut r, ahead), 0, "in a world left behind");

        // In the hand, though none stands anywhere; and nothing else is.
        r.set_held(Some(0));
        assert_eq!(draws(&mut r, away), 1, "in the hand");
        r.set_held(Some(1));
        assert_eq!(draws(&mut r, away), 0, "something else in the hand");
    }

    /// **A frame whose only nodes in view are dissolving still draws them**
    /// (#477 on #492): `prepare` counts a dissolving node's draws apart from
    /// the others', so the gate of the voxel block is on both counts -- the
    /// dissolve's pipeline reads the three groups that block binds. On a
    /// held frame too (`hold_streaming`), which draws what the last drew.
    #[test]
    fn a_frame_whose_only_nodes_dissolve_still_draws_them() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 40.0, 40.0),
            look_dir: glam::Vec3::new(0.0, -32.0, -32.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu(
                "a_frame_whose_only_nodes_dissolve_still_draws_them",
            );
            return;
        };
        r.set_transition(crate::Transition::Dither);
        let frame = |r: &mut Renderer| {
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            r.last_work()
        };
        let id = NodeId {
            level: 0,
            pos: [0, 0, 0],
        };
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        r.apply_node_updates(
            Vec::new(),
            [MeshedNode {
                id,
                origin: [0, 0, 0],
                scale: 1.0,
                mesh: cubara_voxel::Mesh {
                    vertices: vec![v; 4],
                    indices: vec![0, 1, 2, 0, 2, 3],
                    ..Default::default()
                },
                late_cover: cubara_voxel::LateCover::default(),
                local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
                trees: Vec::new(),
                tree_model: crate::trees::TreeModel::Oak,
                rise: 0.0,
                water: None,
            }],
        );
        frame(&mut r);
        assert!(r.arena.contains(id));
        // Half shown: the only node resident is dissolving.
        r.arena.set_cover(id, [0.5, 0.0]);
        for held in [false, true] {
            r.hold_streaming(held);
            let work = frame(&mut r);
            assert_eq!(r.cover_of(id), [0.5, 0.0], "held {held}");
            assert_eq!(
                (work.resident_nodes, work.drawn_nodes),
                (1, 1),
                "held {held}: one node, in view"
            );
            assert!(
                work.dissolving_draws > 0,
                "held {held}: the node is not dissolving, so this pins nothing"
            );
            assert!(
                work.encoded.voxels,
                "held {held}: nothing bound for a frame whose only node dissolves"
            );
            assert_eq!(
                work.encoded.dissolving, work.dissolving_draws,
                "held {held}: dissolving draws listed and not drawn"
            );
        }
        // Whole again: drawn by the nodes' own pipeline alone.
        r.hold_streaming(false);
        r.arena.set_cover(id, crate::dissolve::FULL);
        let work = frame(&mut r);
        assert_eq!((work.dissolving_draws, work.encoded.dissolving), (0, 0));
        assert!(work.encoded.voxels);
    }

    #[test]
    fn a_frames_work_counts_its_uploads_and_drops() {
        // First, so it drops last -- after the device it protects.
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("a_frames_work_counts_its_uploads_and_drops");
            return;
        };
        let node = |x: i32, vertices: usize, quads: usize| {
            let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
            let id = NodeId {
                level: 0,
                pos: [x, 0, 0],
            };
            MeshedNode {
                id,
                origin: [x * 16, 0, 0],
                scale: 1.0,
                mesh: cubara_voxel::Mesh {
                    vertices: vec![v; vertices],
                    indices: [0, 1, 2, 0, 2, 3].repeat(quads),
                    ..Default::default()
                },
                late_cover: cubara_voxel::LateCover::default(),
                local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
                trees: Vec::new(),
                tree_model: crate::trees::TreeModel::Oak,
                rise: 0.0,
                water: None,
            }
        };
        let frame = |r: &mut Renderer| {
            let began = Instant::now();
            r.render(
                pose,
                None,
                None,
                &[],
                crate::scene::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            let took = began.elapsed();
            let w = r.last_work();
            let phases = w.rebase
                + w.uploads
                + w.lighting_wait
                + w.cull
                + w.far_cull
                + w.trees
                + w.encode
                + w.submit;
            assert!(
                phases <= took,
                "the phases ({phases:?}) are longer than the frame ({took:?})"
            );
            w
        };
        r.apply_node_updates(Vec::new(), [node(0, 4, 1), node(1, 8, 3)]);
        let w = frame(&mut r);
        assert_eq!(w.uploaded_nodes, 2);
        // 12 vertices of 16 bytes, 24 indices of 4.
        assert_eq!(w.uploaded_bytes, 12 * 16 + 24 * 4);
        assert_eq!(w.dropped_nodes, 0);
        let nothing = frame(&mut r);
        assert_eq!(
            (
                nothing.uploaded_nodes,
                nothing.uploaded_bytes,
                nothing.dropped_nodes
            ),
            (0, 0, 0)
        );
        r.apply_node_updates(
            [NodeId {
                level: 0,
                pos: [1, 0, 0],
            }
            .into()],
            std::iter::empty(),
        );
        let dropped = frame(&mut r);
        assert_eq!(
            (
                dropped.uploaded_nodes,
                dropped.uploaded_bytes,
                dropped.dropped_nodes
            ),
            (0, 0, 1)
        );
    }

    #[test]
    fn vertex_layout_matches_vertex() {
        // `Vertex` is plain data in cubara-voxel; its GPU layout lives here. Nothing
        // in the type system ties the two together, so pin it: a field added to
        // Vertex changes the stride and fails here, rather than silently making the
        // GPU read every vertex at the wrong offset.
        let layout = vertex_layout();
        assert_eq!(
            layout.array_stride,
            std::mem::size_of::<Vertex>() as wgpu::BufferAddress
        );
        assert_eq!(layout.array_stride, 16, "four packed u32 words");
        assert_eq!(
            layout.attributes.len(),
            4,
            "packed0, packed1, packed2, packed3"
        );

        // Offsets must land on the real field boundaries.
        let offsets: Vec<u64> = layout.attributes.iter().map(|a| a.offset).collect();
        assert_eq!(offsets, vec![0, 4, 8, 12]);
    }

    /// A copy of a plane vertex the morph parts (issue #469) is sealed
    /// toward its rest corner only in a node at rest -- every vertex of it
    /// at factor 0, its farthest corner from its level's eye short of the
    /// band (`morph.wgsl`'s `node_at_rest`, the level the vertex's morph
    /// level, which the pass gives every copy it turns) -- and toward its
    /// own corner in any other: `mesh.wgsl` reads the rest corner as word
    /// 2's corner bits XOR word 3's bits 30-31, where
    /// `Vertex::with_rest_corner` packs it. Pinned here, since nothing ties
    /// the shader's shifts to the packing; `node_at_rest`'s arithmetic is
    /// held to its CPU twin by `tests/morph_parity.rs`.
    #[test]
    fn mesh_wgsl_seals_toward_the_rest_corner_only_in_a_node_at_rest() {
        let wgsl = crate::haze::MESH_WGSL;
        assert!(wgsl.contains("let corner = (in.packed2 >> 16u) & 3u;"));
        assert!(wgsl.contains("let morph_level = (in.packed2 >> 20u) & 3u;"));
        assert!(wgsl.contains("let rest_corner = corner ^ ((in.packed3 >> 30u) & 3u);"));
        assert!(wgsl.contains(
            "let sealed = select(corner, rest_corner, node_at_rest(node_origin.xyz, morph_level));"
        ));
        assert!(wgsl.contains("let su = select(-1.0, 1.0, (sealed & 1u) != 0u);"));
        assert!(wgsl.contains("let sv = select(-1.0, 1.0, (sealed & 2u) != 0u);"));
        let words = |v: Vertex| bytemuck::cast::<Vertex, [u32; 4]>(v);
        let bits = |(u, v): (bool, bool)| u32::from(u) | (u32::from(v) << 1);
        let corners = [(false, false), (true, false), (false, true), (true, true)];
        let base = Vertex::new(1, 2, 3, 1, cubara_voxel::Face::PosZ, 7)
            .with_morph(2, 1.5)
            .with_parent(9, 0.5);
        for corner in corners {
            for rest in corners {
                let v = base
                    .with_corner(corner.0, corner.1)
                    .with_rest_corner(rest.0, rest.1);
                let [_, _, w2, w3] = words(v);
                let shader_corner = (w2 >> 16) & 3;
                assert_eq!(shader_corner, bits(corner));
                assert_eq!(shader_corner ^ ((w3 >> 30) & 3), bits(rest));
            }
        }
    }

    /// A vertex the watertight pass put on a quad's edge (issue #469) is lit
    /// by the openness it carries, and `mesh.wgsl` reads it from the bits
    /// `Vertex::with_own_openness` packs: word 3's bit 29 says it is one,
    /// bits 21-28 are the openness in 255ths. Pinned here, since nothing
    /// ties the shader's shifts to the packing; a corner's word 3 has no
    /// such bit, and keeps the AO bits' light.
    #[test]
    fn mesh_wgsl_reads_a_vertexs_own_openness_where_the_cpu_packs_it() {
        let wgsl = crate::haze::MESH_WGSL;
        assert!(wgsl.contains("let own_open = (in.packed3 & (1u << 29u)) != 0u;"));
        assert!(wgsl.contains("f32((in.packed3 >> 21u) & 0xFFu) / 255.0"));
        let corner = Vertex::new(1, 2, 3, 1, cubara_voxel::Face::PosZ, 7).with_parent(9, 0.5);
        let word3 = |v: Vertex| bytemuck::cast::<Vertex, [u32; 4]>(v)[3];
        assert_eq!(
            word3(corner) & (1 << 29),
            0,
            "a corner is lit by its AO bits"
        );
        for open in [0.0f32, 0.2, 2.0 / 3.0, 1.0] {
            let v = corner.with_own_openness(open);
            assert_ne!(word3(v) & (1 << 29), 0);
            let read = ((word3(v) >> 21) & 0xFF) as f32 / 255.0;
            assert!(
                (read - open).abs() <= 0.5 / 255.0 + 1e-6,
                "{read} for {open}"
            );
            assert_eq!(v.own_openness(), Some(read));
        }
    }

    /// **Every shader unpacks what the CPU packs** (`docs/LIGHT.md` §6.2):
    /// the position in eight bits an axis, the face, the latent bit and the
    /// shade where `Vertex` puts them, read by the shader's own shifts; no
    /// scene shader still reads a bit of the layout before it; and the tile
    /// the shaders work out from the position is `Vertex::tile`, for every
    /// face, a latent riser's rows included; and the daylight and the level
    /// above's, turned into brightness by one curve (step 7, §6.3). Pinned
    /// here, since nothing ties a shader's shifts to the packing. The cover pass keeps a layout of
    /// its own, which `cubara_voxel::late_cover` pins beside its packer.
    #[test]
    fn every_shader_unpacks_what_the_cpu_packs() {
        use cubara_voxel::Face;
        let decode = include_str!("shaders/vertex_decode.wgsl");
        let (mesh, water) = (crate::haze::MESH_WGSL, crate::haze::WATER_WGSL);
        for line in [
            "let x = f32(in.packed0 & 0xFFu);",
            "let y = f32((in.packed0 >> 8u) & 0xFFu);",
            "let z = f32((in.packed0 >> 16u) & 0xFFu);",
            "return (in.packed1 >> 12u) & 0x7u;",
            "return vec2<f32>(dot(local_pos, TILE_U[face]), dot(local_pos, TILE_V[face]));",
        ] {
            assert_eq!(
                decode.matches(line).count(),
                1,
                "vertex_decode.wgsl: {line}"
            );
        }
        for line in [
            "let tex_layer = in.packed1 & 0xFFFu;",
            "let latent = ((in.packed1 >> 15u) & 1u) == 1u;",
            "let ao_raw = (in.packed1 >> 16u) & 0x3u;",
            "local_pos + vec3<f32>(0.0, select(0.0, morph_delta, latent), 0.0),",
        ] {
            assert_eq!(mesh.matches(line).count(), 1, "mesh.wgsl: {line}");
        }
        // The daylight and the level above's, where a vertex holds them: the
        // land's and the water's alike, and each goes from the one to the
        // other, so a pond fades at a swap as its bank does.
        for (name, wgsl) in [("mesh.wgsl", mesh), ("water.wgsl", water)] {
            for line in [
                "let own_sky = sky_curve(f32((in.packed0 >> 24u) & 0xFu));",
                "let parent_sky = sky_curve(f32(in.packed0 >> 28u));",
                "let sky = own_sky + (parent_sky - own_sky) * light_turned(metric);",
            ] {
                assert_eq!(wgsl.matches(line).count(), 1, "{name}: {line}");
            }
        }
        // The lamp's light and the bit that says a face gives it (word 1,
        // `Vertex::with_block_light`), read by the lamp's shader and by the
        // water's, once each; `mesh.wgsl` itself reads neither.
        let lamp = crate::haze::lamp_wgsl();
        for (name, wgsl) in [("the lamp's shader", lamp.as_str()), ("water.wgsl", water)] {
            for line in [
                "let block = f32((packed1 >> 18u) & 0xFu);",
                "let glow = ((packed1 >> 22u) & 1u) == 1u;",
            ] {
                assert_eq!(wgsl.matches(line).count(), 1, "{name}: {line}");
            }
        }
        for read in ["packed1 >> 18u", "packed1 >> 22u"] {
            assert!(!mesh.contains(read), "mesh.wgsl reads {read}");
        }
        // One curve for both, and it is the mesher's: 0.8 of the brightness
        // on screen a level, which is 0.8^2.2 in linear light
        // (`cubara_voxel`'s `face_light::seen` cuts a quad by the same).
        for (name, wgsl) in [("mesh.wgsl", mesh), ("water.wgsl", water)] {
            assert_eq!(wgsl.matches("fn sky_curve(").count(), 1, "{name}");
            assert_eq!(
                wgsl.matches("exp2(-0.70823 * (15.0 - level))").count(),
                1,
                "{name}"
            );
        }
        assert!(
            (2.2 * 0.8f64.log2() + 0.70823).abs() < 1e-4,
            "0.8^2.2 a level"
        );
        assert_eq!(
            water
                .matches("out.uv = vertex_tile(local_pos, face);")
                .count(),
            1,
            "water.wgsl takes its tile from where the corner stands"
        );
        // What the layout before this one read: ten bits an axis, the shade
        // on top of word 0, a stored tile, the latent bit on top of word 1.
        for (name, wgsl) in [("mesh.wgsl", mesh), ("water.wgsl", water)] {
            for old in [
                "0x3FFu",
                "packed0 >> 30u",
                "packed1 >> 23u",
                "packed1 >> 31u",
            ] {
                assert!(!wgsl.contains(old), "{name} still reads {old}");
            }
        }

        // The shader's shifts, applied to what `Vertex` packs.
        let words = |v: Vertex| bytemuck::cast::<Vertex, [u32; 4]>(v);
        for (at, ao, face, layer, latent) in [
            ([200u32, 128, 77], 2u32, Face::NegZ, 0xABCu32, true),
            ([0, 255, 1], 0, Face::PosY, 0, false),
            ([255, 0, 128], 3, Face::PosX, 0xFFF, false),
        ] {
            let v = Vertex::new(at[0], at[1], at[2], ao, face, layer)
                .with_latent(latent)
                .with_sky(5, 9)
                .with_block_light(11, true)
                .with_node_index(0xBEEF);
            let [w0, w1, _, _] = words(v);
            assert_eq!(
                [w0 & 0xFF, (w0 >> 8) & 0xFF, (w0 >> 16) & 0xFF],
                at,
                "the position"
            );
            assert_eq!(w1 & 0xFFF, layer, "the layer");
            assert_eq!((w1 >> 12) & 0x7, face as u32, "the face");
            assert_eq!((w1 >> 15) & 1, u32::from(latent), "the latent bit");
            assert_eq!((w1 >> 16) & 0x3, ao, "the shade");
            assert_eq!((w0 >> 24) & 0xF, 5, "the daylight");
            assert_eq!(w0 >> 28, 9, "the daylight of the level above");
            assert_eq!((w1 >> 18) & 0xF, 11, "the lamp's light");
            assert_eq!((w1 >> 22) & 1, 1, "that the face gives it");
            let [_, lit, _, _] = words(v.with_block_light(4, false));
            assert_eq!(
                ((lit >> 18) & 0xF, (lit >> 22) & 1),
                (4, 0),
                "lit, not giving"
            );
            assert_eq!(
                lit & 0x3FFFF,
                w1 & 0x3FFFF,
                "the lamp's light moved another field"
            );
        }

        // The two tables the tile is the dot product with, read out of the
        // shader's text: six rows each, by the packed face.
        let table = |name: &str| -> Vec<[i32; 3]> {
            let from = decode
                .find(&format!("const {name} = array<vec3<f32>, 6>("))
                .unwrap_or_else(|| panic!("no {name} in vertex_decode.wgsl"));
            let body = &decode[from..from + decode[from..].find(");").expect("its end")];
            body.lines()
                .filter_map(|l| l.trim().strip_prefix("vec3<f32>("))
                .map(|l| {
                    let row: Vec<i32> = l
                        .trim_end_matches("),")
                        .split(',')
                        .map(|n| n.trim().parse::<f32>().expect("a number") as i32)
                        .collect();
                    [row[0], row[1], row[2]]
                })
                .collect()
        };
        let (tile_u, tile_v) = (table("TILE_U"), table("TILE_V"));
        assert_eq!((tile_u.len(), tile_v.len()), (6, 6));
        let dot = |a: [i32; 3], b: [i32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for face in Face::DRAW_ORDER {
            for (latent, delta) in [(false, 0.0f32), (false, 6.0), (true, 6.0), (true, -2.0)] {
                let v = Vertex::new(3, 5, 9, 3, face, 0)
                    .with_morph(1, delta)
                    .with_latent(latent);
                // `mesh.wgsl`: the position, and a latent riser's rows.
                let at = [3, 5 + if latent { delta as i32 } else { 0 }, 9];
                assert_eq!(
                    (
                        dot(at, tile_u[face as usize]),
                        dot(at, tile_v[face as usize])
                    ),
                    v.tile(),
                    "{face:?}, latent {latent}, moving {delta}"
                );
            }
        }
    }

    /// **The daylight turns over the rings' band whatever is morphed**
    /// (`LateBands::light`, `docs/LIGHT.md` §6.2): where a swap dissolves the
    /// heights have no band, and the light has the schedule's, with the
    /// metric it is measured by. Told of no rings, a vertex keeps its own.
    #[test]
    fn the_light_has_the_rings_band_also_where_nothing_morphs() {
        use crate::late::LateBands;
        let rings = MorphParams {
            bands: [Some((96.0, 128.0)), Some((192.0, 240.0)), None, None],
            squash: 2.0,
            shift: 48.0,
        };
        let eyes = [1.0, 2.0, 3.0, 4.0].map(|x| glam::vec3(x, 5.0, 6.0));
        let plain = FrameUniform::new(
            glam::Mat4::IDENTITY,
            glam::Vec3::ZERO,
            anchor::ORIGIN,
            Lighting::default(),
        );
        let w = |f: &FrameUniform| f.morph_eye.map(|e| e[3]);
        let off = MorphParams::OFF.band_uniform();
        let dissolving = plain.with_morph(
            &LateBands {
                drawn: MorphParams::OFF,
                schedule: rings,
            },
            eyes,
        );
        assert_eq!(dissolving.morph_band, off, "a height moves");
        assert_eq!(w(&dissolving), [2.0, 48.0, 96.0, 128.0]);
        assert_eq!(dissolving.morph_eye.map(|e| e[0]), [1.0, 2.0, 3.0, 4.0]);
        // The band that is drawn is the light's too, with or without a
        // schedule beside it.
        for schedule in [MorphParams::OFF, rings] {
            let drawn = plain.with_morph(
                &LateBands {
                    drawn: rings,
                    schedule,
                },
                eyes,
            );
            assert_eq!(drawn.morph_band, rings.band_uniform());
            assert_eq!(w(&drawn), w(&dissolving));
        }
        for none in [plain, plain.with_morph(&LateBands::OFF, eyes)] {
            assert_eq!(none.morph_band, off);
            assert_eq!(w(&none), [1.0, 0.0, MORPH_NEVER, MORPH_NEVER]);
        }
    }

    #[test]
    fn lighting_default_matches_mesh_wgsls_original_literals() {
        // `mesh.wgsl` hard-coded these before `Lighting`/`FrameUniform`
        // existed (`vec3<f32>(0.4, 1.0, 0.3)`, `mix(0.28, 0.42, ...)`,
        // `mix(0.4, 1.0, in.ao)`, `diffuse * 0.75`). Pinned here so nobody
        // can "clean up" a default and silently shift every terrain pixel.
        let l = Lighting::default();
        assert_eq!(l.sun_dir, glam::vec3(0.4, 1.0, 0.3).normalize());
        assert_eq!(l.sun_color, glam::Vec3::ONE);
        assert_eq!(l.diffuse_weight, 0.75);
        assert_eq!(l.shade.down, glam::Vec3::splat(0.28));
        assert_eq!(l.shade.up, glam::Vec3::splat(0.42));
        assert_eq!(l.shade.walls, [glam::Vec3::splat(0.5); 2]);
        assert_eq!(l.sun_side(), glam::Vec2::ZERO, "no side differs");
        assert_eq!(l.ao_floor, 0.4);
        // The colour a frame clears to: the sky.
        assert_eq!(l.fog_color, glam::vec3(0.45, 0.62, 0.80));
        assert!(
            l.fog_end <= l.fog_start,
            "the default must have fog off, not merely far away"
        );
    }

    #[test]
    fn frame_uniform_packs_lighting_at_the_offsets_the_shader_expects() {
        let f = FrameUniform::new(
            glam::Mat4::IDENTITY,
            glam::Vec3::new(1.0, 2.0, 3.0),
            [4096, -8192, 1_048_576],
            Lighting::default(),
        );
        assert_eq!(f.eye, [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(f.sun_color[3], 0.75, "diffuse weight lives in sun_color.w");
        assert_eq!(f.ambient, [0.0, 0.0, 0.4, 0.0]);
        assert_eq!(f.fog[0], 0.0, "fog_start");
        assert_eq!(f.fog[1], 0.0, "fog_end");
        assert_eq!(f.haze, Lighting::default().haze.uniform());
        assert_eq!(f.anchor, [4096.0, -8192.0, 1_048_576.0, 0.0]);
        // Eight vec4-sized fields after the matrix, then the morph's six, the
        // water's one (issue #341), the shade's four, the faces' twelve and the
        // sky's seven: what `frame.wgsl` declares, in this order.
        assert_eq!(std::mem::size_of::<FrameUniform>(), 64 + 39 * 16);
        assert_eq!(
            f.shade.map(|side| side[0]),
            [0.42, 0.28, 0.5, 0.5],
            "up, down, the walls"
        );
        assert_eq!(std::mem::offset_of!(FrameUniform, shade), 64 + 15 * 16);
        assert_eq!(std::mem::offset_of!(FrameUniform, faces), 64 + 19 * 16);
        // A share of its light is taken from water alone, and from all of it.
        let dim = f.with_water_share(0.25);
        assert_eq!(dim.faces[..6], f.faces[..6]);
        for (dim, light) in dim.faces[6..].iter().zip(&f.faces[6..]) {
            assert_eq!(dim[..3], [0, 1, 2].map(|c| light[c] * 0.25));
        }
        assert_eq!(f.water, [0.0; 4], "no join until a frame with water says");
        // The two fields a frame with water writes alone are where
        // `water.wgsl`'s `Frame` reads them: the seventh vec4 after the
        // matrix, and the fifteenth.
        assert_eq!(FrameUniform::HAZE_OFFSET, 64 + 6 * 16);
        assert_eq!(FrameUniform::WATER_OFFSET, 64 + 14 * 16);
    }

    /// Issue #379: the view-projection a pose yields against its anchor is
    /// the one a pose at the origin yields against the origin, bit for bit
    /// -- the eye's `f64` subtraction is exact and the matrix never sees the
    /// large number.
    #[test]
    fn a_pose_a_million_blocks_out_gives_the_matrix_of_the_pose_at_the_origin() {
        let look = glam::vec3(0.3, -0.2, 1.0);
        let here = CameraPose {
            eye: glam::DVec3::new(8.3, 120.0, 8.3),
            look_dir: look,
        };
        let there = CameraPose {
            eye: glam::DVec3::new(1_048_576.0 + 8.3, 120.0, -1_048_576.0 + 8.3),
            look_dir: look,
        };
        let anchor = anchor::anchor_for(there.eye);
        assert_eq!(anchor, [1_048_576, 0, -1_048_576]);
        assert_eq!(
            here.view_proj(16.0 / 9.0, anchor::ORIGIN),
            there.view_proj(16.0 / 9.0, anchor)
        );
        assert_eq!(
            here.relative_eye(anchor::ORIGIN),
            there.relative_eye(anchor)
        );
    }

    #[test]
    fn mesh_pipeline_constants_carry_lightings_values_and_the_viewport() {
        // Pinned so a future edit to either `Lighting::default` or this
        // function's key names can't silently drift from what `mesh.wgsl`'s
        // `override` declarations actually expect -- a typo'd key here would
        // just fall back to the shader's own default silently, not error.
        let lighting = Lighting {
            fog_start: 100.0,
            fog_end: 200.0,
            ..Lighting::default()
        };
        let c = mesh_pipeline_constants(&lighting, 1920, 1080);
        // `PipelineCompilationOptions::constants` is `&[(&str, f64)]`, not a
        // map -- a plain lookup rather than indexing keeps this test honest
        // about the same shape the real caller uses.
        let get = |key: &str| {
            c.iter()
                .find(|(k, _)| *k == key)
                .unwrap_or_else(|| panic!("no constant named {key}"))
                .1
        };
        assert_eq!(get("ao_floor"), lighting.ao_floor as f64);
        for gone in ["sun_dir_x", "sun_color_r", "shade_up_r", "fog_color_b"] {
            assert!(
                c.iter().all(|(k, _)| *k != gone),
                "{gone} moves with the hour"
            );
        }
        assert_eq!(get("fog_start"), 100.0);
        assert_eq!(get("fog_end"), 200.0);
        assert_eq!(get("viewport_width"), 1920.0);
        assert_eq!(get("viewport_height"), 1080.0);
        assert_eq!(get("aspect"), 1920.0 / 1080.0);
        let (depth_a, depth_b) = reverse_z_depth_constants();
        assert_eq!(get("depth_a"), depth_a as f64);
        assert_eq!(get("depth_b"), depth_b as f64);
    }

    #[test]
    fn reverse_z_depth_constants_invert_the_projection_at_several_depths() {
        // Pins `reverse_z_depth_constants`'s closed form against the actual
        // matrix `mesh.wgsl`'s fog now depends on, rather than trusting its
        // derivation comment unchecked -- if the projection ever changes
        // (a different FOV, a different NEAR_PLANE/FAR_PLANE), this fails
        // instead of the fog silently drifting.
        let (a, b) = reverse_z_depth_constants();
        let aspect = 16.0 / 9.0;
        let eye = glam::Vec3::ZERO;
        let look_dir = glam::vec3(0.0, 0.0, -1.0);
        let vp = CameraUniform::look_view_proj(aspect, eye, look_dir);
        for depth in [1.0f32, 10.0, 100.0, 960.0, 1999.0] {
            let world = eye + look_dir * depth;
            let clip = vp * glam::vec4(world.x, world.y, world.z, 1.0);
            let ndc_z = clip.z / clip.w;
            let recovered = a / (ndc_z + b);
            let relative_error = ((recovered - depth) / depth).abs();
            // 2e-3, not 1e-3: reversed-Z spends its precision near the *near*
            // plane by design (the type's own doc comment), so recovering
            // depth from `ndc_z` right at the far edge (1999 of 2000) is
            // dividing by a value close to `f32`'s noise floor -- this is
            // that tradeoff showing up, not an error in the closed form.
            assert!(
                relative_error < 2e-3,
                "depth {depth}: recovered {recovered} ({relative_error:e} relative error)"
            );
        }
    }

    #[test]
    fn fog_range_starts_before_it_ends_and_ends_inside_the_render_radius() {
        let (start, end) = Lighting::fog_range(1024.0);
        assert!(start < end, "smoothstep(start, end, ..) needs start < end");
        assert_eq!(end, 1024.0 - 64.0);
        assert_eq!(start, 0.6 * end);
    }

    #[test]
    fn fog_range_below_one_chunk_collapses_to_off_not_negative() {
        // A radius smaller than the `- 64.0` margin must not produce
        // `end < 0.0` (which would make `start > end`, inverting the
        // smoothstep and lighting up everything behind the camera instead
        // of nothing) -- it collapses to the same `(0.0, 0.0)` `Default`
        // already uses for "no fog".
        assert_eq!(Lighting::fog_range(0.0), (0.0, 0.0));
        assert_eq!(Lighting::fog_range(32.0), (0.0, 0.0));
    }

    /// **A fog at rest is one fog; a fog on its way is two** (issue #491,
    /// [`FogReach`]): the mesh pipeline's constants are the range of the
    /// radius it rests at whatever it is at now -- a pipeline built for the
    /// moving radius would be asked for every frame and never land -- and
    /// the range it is at now goes into the uniform, flagged for the mesh's
    /// vertex stage, only while the two differ or the pipeline has not
    /// landed. An unflagged frame is byte for byte the uniform it always
    /// was.
    #[test]
    fn a_moving_fog_keeps_the_pipelines_range_and_flags_the_uniforms() {
        let far = Lighting::fog_range(262_144.0);
        let near = Lighting::fog_range(1024.0);
        let ranges = |fog: FogReach, landed| (fog.pipeline_range(), fog.vertex_range(landed));
        assert_eq!(ranges(FogReach::from(262_144.0), true), (far, None));
        assert_eq!(ranges(FogReach::at_rest(1024.0), true), (near, None));
        let moving = FogReach {
            now: 1024.0,
            steady: 262_144.0,
        };
        assert_eq!(ranges(moving, true), (far, Some(near)));
        assert_eq!(ranges(moving, false), (far, Some(near)));
        // Arrived, the pipeline for where it rests still being built: the
        // vertex stage carries the fog until it lands.
        assert_eq!(ranges(FogReach::at_rest(1024.0), false), (near, Some(near)));

        let lighting = Lighting {
            fog_start: far.0,
            fog_end: far.1,
            ..Lighting::default()
        };
        let at_rest = FrameUniform::new(
            glam::Mat4::IDENTITY,
            glam::Vec3::ZERO,
            Anchor::default(),
            lighting,
        );
        assert_eq!(at_rest.fog, [far.0, far.1, 0.0, 0.0], "unflagged at rest");
        assert_eq!(FrameUniform::moving_fog(near), [near.0, near.1, 0.0, 1.0]);
        // Where the one field is written, in the buffer every shader binds.
        let bytes = bytemuck::bytes_of(&at_rest);
        let at = FrameUniform::FOG_OFFSET as usize;
        assert_eq!(&bytes[at..at + 16], bytemuck::bytes_of(&at_rest.fog));
        assert_eq!(
            at, 144,
            "after view_proj and five vec4s, as every shader declares it"
        );
    }

    /// [`view_depth`] is the projection's own depth read backwards: a point
    /// that far along the look comes back that far, and the value a frame
    /// clears to is nothing at any distance.
    #[test]
    fn view_depth_inverts_the_projection_and_a_cleared_pixel_is_nowhere() {
        let look_dir = glam::vec3(0.6, -0.2, 0.3).normalize();
        let vp = CameraUniform::look_view_proj(16.0 / 9.0, glam::Vec3::ZERO, look_dir);
        for depth in [0.5f32, 10.0, 160.0, 960.0, 5000.0] {
            let clip = vp * (look_dir * depth).extend(1.0);
            let recovered = view_depth(clip.z / clip.w);
            assert!(
                ((recovered - depth) / depth).abs() < 2e-3,
                "depth {depth}: recovered {recovered}"
            );
        }
        assert_eq!(view_depth(0.0), f32::INFINITY);
    }

    /// How many numbers of two frames are apart, and by how much of 255 at most.
    fn apart(a: &[u8], b: &[u8]) -> (usize, u8) {
        assert_eq!(a.len(), b.len(), "two frames of one size");
        let far = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
        far.filter(|&d| d > 0)
            .fold((0, 0), |(n, most), d| (n + 1, most.max(d)))
    }

    /// **Two frames show the same faces**, handed over in two ways. A face or a tree that is
    /// missing is off by much and over many pixels; a number that a graphics card rounds the
    /// other way because its face came from another list is not. One Mac at GitHub did so (one
    /// number of 2,073,600, by 1 of 255) where another drew the same commit without a
    /// difference. At most 16 such numbers: chosen, not derived.
    fn assert_same_faces(a: &[u8], b: &[u8], what: &str) {
        let (changed, most) = apart(a, b);
        println!("{what}: {changed} numbers apart, by {most} of 255 at most");
        assert!(
            most <= 1 && changed <= 16,
            "{what}: {changed} numbers apart, by {most} of 255 at most"
        );
    }

    /// One frame of `r` from `pose`, nothing else on it.
    fn bare_frame(r: &mut Renderer, pose: CameraPose) {
        bare_frame_to(r, pose, 300_000.0);
    }

    /// [`bare_frame`] with land drawn out to `reach` blocks: the edge fog ends there.
    fn bare_frame_to(r: &mut Renderer, pose: CameraPose, reach: f32) {
        r.render(
            pose,
            None,
            None,
            &[],
            crate::scene::Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            },
            reach,
        );
    }

    /// **A held frame applies nothing that is queued** (issue #492's
    /// measure draws the last frame's nodes again from the next camera): an
    /// upload waits, a drop waits, and the first frame after the hold does
    /// both -- so what `swapped_out` reports is not lost to a held frame.
    #[test]
    fn a_held_frame_applies_no_upload_and_no_drop() {
        let _gpu = crate::gpu_lifecycle::lock();
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 80.0, 8.0),
            look_dir: glam::Vec3::NEG_Z,
        };
        let Some((mut r, _assets)) = Renderer::offscreen(16, 16, pose, ArenaCapacity::FLOOR) else {
            crate::headless::skip_or_require_gpu("a_held_frame_applies_no_upload_and_no_drop");
            return;
        };
        let id = NodeId {
            level: 0,
            pos: [0, 0, 0],
        };
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        let node = MeshedNode {
            trees: Vec::new(),
            id,
            origin: [0, 0, 0],
            scale: 1.0,
            mesh: cubara_voxel::Mesh {
                vertices: vec![v; 4],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..Default::default()
            },
            late_cover: cubara_voxel::LateCover::default(),
            local_aabb: crate::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
            tree_model: crate::trees::TreeModel::Oak,
            rise: 0.0,
            water: None,
        };
        r.apply_node_updates(std::iter::empty::<Leaving>(), [node]);
        r.hold_streaming(true);
        bare_frame(&mut r, pose);
        bare_frame(&mut r, pose);
        assert_eq!(r.uploads_pending(), 1, "a held frame uploaded");
        assert!(!r.arena.contains(id));
        r.hold_streaming(false);
        bare_frame(&mut r, pose);
        assert_eq!(r.uploads_pending(), 0, "the frame after the hold did not");
        assert!(r.arena.contains(id));

        r.apply_node_updates([Leaving::from(id)], std::iter::empty());
        r.hold_streaming(true);
        bare_frame(&mut r, pose);
        assert!(r.arena.contains(id), "a held frame dropped a node");
        assert!(r.swapped_out().is_empty());
        r.hold_streaming(false);
        bare_frame(&mut r, pose);
        assert!(!r.arena.contains(id));
        assert_eq!(r.swapped_out().len(), 1, "the drop was not reported");
    }

    /// **The depth read back is where the frame drew** (issue #492): not
    /// readable until asked for; then infinite where nothing was drawn and,
    /// on a row of far trees 1,100 to 1,900 blocks ahead, that far -- the
    /// same on a second frame, bit for bit, which is what lets two drawings
    /// from one camera be compared pixel by pixel.
    #[test]
    fn the_depth_read_back_is_where_the_frame_drew() {
        let _gpu = crate::gpu_lifecycle::lock();
        use crate::far_trees::FarTreePlacement;
        let pose = CameraPose {
            eye: glam::DVec3::new(8.0, 300.0, 8.0),
            look_dir: glam::Vec3::new(1.0, -0.2, 0.0).normalize(),
        };
        let Some((mut r, _assets)) = Renderer::offscreen(64, 1080, pose, ArenaCapacity::FLOOR)
        else {
            crate::headless::skip_or_require_gpu("the_depth_read_back_is_where_the_frame_drew");
            return;
        };
        bare_frame(&mut r, pose);
        assert!(r.read_depth().is_none(), "readable without being asked");
        r.enable_depth_readback();
        bare_frame(&mut r, pose);
        let empty = r.read_depth().expect("readable once asked");
        assert_eq!(empty.len(), 64 * 1080);
        assert!(empty.iter().all(|d| *d == f32::INFINITY), "an empty frame");

        let row: Vec<FarTreePlacement> = (0..20)
            .map(|k| FarTreePlacement {
                base: [1100 + 40 * k, 40, 8],
                height: 5,
                look: Default::default(),
            })
            .collect();
        r.far_trees.insert(1, row);
        bare_frame(&mut r, pose);
        let trees = r.read_depth().expect("readable");
        let drawn: Vec<f32> = trees.iter().copied().filter(|d| d.is_finite()).collect();
        assert!(drawn.len() > 20, "only {} pixels of trees", drawn.len());
        // Along the look, a tree `x` blocks east and 255 below is
        // `(x - 8) * 0.98 + 255 * 0.196` in front: 1,120 to 1,870 blocks
        // for the row (its last trees are under a pixel wide on 64
        // columns, and not all of them land on one).
        let (near, far) = drawn
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &d| (lo.min(d), hi.max(d)));
        assert!(near > 1100.0 && near < 1140.0, "the nearest at {near}");
        assert!(far > 1500.0 && far < 1900.0, "the farthest at {far}");
        // The pixels drawn are the ones the colours show changed.
        let shown = r.read_frame().expect("an offscreen frame").pixels;
        r.set_trees_shown(false);
        bare_frame(&mut r, pose);
        let bare = r.read_frame().expect("an offscreen frame").pixels;
        let changed = shown.chunks(4).zip(bare.chunks(4)).filter(|(a, b)| a != b);
        assert!(changed.count() <= drawn.len());
        r.set_trees_shown(true);
        bare_frame(&mut r, pose);
        assert!(
            r.read_depth().expect("readable") == trees,
            "not the same twice"
        );
    }
}
