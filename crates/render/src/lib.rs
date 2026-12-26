//! GPU renderer.
//!
//! Owns the wgpu device/surface, the render pipeline, and per-frame draw submission,
//! plus view-frustum [`culling`] and optional CPU [`profiling`]. Consumes meshes from
//! [`cubara_voxel`] -- nothing else; this crate never depends on `cubara_world`
//! (`ARCHITECTURE.md` §1). What to stream in is entirely the caller's decision
//! ([`ChunkArena::from_meshed`] for a one-shot scene, [`Renderer::apply_node_updates`]
//! for the live, incremental case); the shared building blocks (pipeline, depth
//! view, camera uniform, the [`ChunkArena`]) are public so headless paths
//! (benchmark, screenshot) render exactly what the window does. Receives a
//! [`CameraPose`] to render from -- it owns no camera state of its own, no input, no
//! movement (`ARCHITECTURE.md` Rule 3; camera movement is `cubara-sim`'s job as of
//! block 1.6).

pub mod aggregate;
mod air;
pub mod anchor;
mod arena;
pub mod clouds;
pub mod crack;
pub mod crowns;
pub mod culling;
pub mod dissolve;
pub mod drops;
mod fade;
pub mod far;
pub mod far_trees;
pub mod figure;
pub mod floor;
mod flow_tile;
/// One lock around every GPU test's device, from creation to teardown: the
/// integration tests' own file, the one copy (issues #265, #412, #475).
/// Cargo runs the unit tests on several threads too, and the Vulkan loader's
/// instance and device bookkeeping is not thread-safe.
#[cfg(test)]
#[path = "../tests/common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
mod gpu_timer;
pub mod haze;
pub mod headless;
pub mod instance;
pub mod late;
pub mod materials;
pub mod panel;
pub mod profiling;
pub mod props;
mod render;
mod scene;
pub mod sky;
mod sky_pass;
mod text;
pub mod torch;
mod trees;
pub mod ui;
mod uploads;
mod veil;
pub mod water;

pub use air::Air;
pub use anchor::Anchor;
pub use arena::{
    faces_facing, node_floor, node_lifted, ArenaCapacity, ArenaUsage, ChunkArena, LiftFlush,
    MeshedNode, NodeId,
};
pub use clouds::Clouds;
pub use culling::{Aabb, Frustum};
pub use dissolve::{Transition, DITHER_FADE};
pub use fade::{FADE, HOLD_BIAS, MAX_LIFT};
pub use far::{
    FarCulling, FarDir, FarFace, FarGround, FarGrounds, FarParams, FarPatch, FarRole, FarSlot,
    FarTerrain, FarVertex, PreparedPatch, FAR_GROUNDS, FAR_MAX_RISE, FAR_QUADS, FAR_TOP_RANGE,
};
pub use far_trees::{FarTreePlacement, FarTreeTint, FarTrees, StandIn};
pub use figure::{figure_vertices, FigureVertex, PlayerView};
pub use floor::{FloorItem, FloorLook, FloorLooks};
pub use gpu_timer::{
    classify_sample, timestamp_indices, timing_proven, GpuSample, GpuTimer, TimestampRing,
};
pub use headless::{Frame, PanelLayout, Shot};
pub use instance::new_instance;
pub use materials::{load_icon, swatch_color, MeshAssets};
pub use panel::{InventoryPanel, PanelSlot, PanelSlotKind};
pub use profiling::Profiler;
pub use render::{
    camera_bind_group_layout, create_depth_view, gpu_driven_features, grab_cursor, load_far_trees,
    load_mesh_assets, load_mesh_assets_in, load_registry, load_structures, load_tree_models,
    load_whole_tree_models, view_depth, CameraPose, CameraUniform, FogReach, FrameUniform,
    Lighting, MorphParams, Presented, RebaseReport, RenderWork, Renderer, Shade, FOV_Y_DEGREES,
};
pub use scene::{BreathView, HealthView};
pub use scene::{
    Encoded, FurnaceGauges, GpuTimestamps, HotbarSlot, HotbarView, Hud, PanelView, SceneFrame,
    SceneRenderer, TreeDraw, WaterFrame,
};
pub use sky::{Heavens, Sky};
pub use text::TextRenderer;
pub use trees::{
    build_oak_mesh, build_silhouette_mesh, face_slots, oak_shades, tree_model_meshes, StandInDraw,
    TreeArena, TreeInstance, TreeModel, TreeModelMesh, TreePlacement, TreeShapes, TreeSlots,
    TreeVertex, TreeWork, TreesDrawn,
};
pub use uploads::Leaving;
pub use veil::Veil;
pub use water::{WaterArena, WaterMesh, WaterUsage, WaterView};
