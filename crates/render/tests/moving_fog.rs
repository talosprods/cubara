//! **The edge fog on its way from one radius to another** (issue #491,
//! [`cubara_render::FogReach`]), through the window's own renderer with no
//! window.
//!
//! `mesh.wgsl` has its fog as pipeline constants, which cannot follow a
//! radius that moves every frame; a frame whose fog is moving carries it in
//! the vertex stage instead. This is that path on the GPU: a strip of
//! ground running away from the eye, drawn with the fog at rest far out
//! (none on it), at rest close by (the pipeline's own), and on its way
//! through that same close radius with the pipeline still the far one's.

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

use cubara_render::{
    ArenaCapacity, CameraPose, FogReach, Hud, MeshedNode, NodeId, Renderer, TreeModel,
};
use cubara_voxel::{build_mesh_bounded_occluded, BlockId, Chunk, MeshContext};

/// How many 16-block slabs the strip of ground is long, 320 blocks, and
/// wide, 112.
const SLABS: i32 = 20;
const ACROSS: i32 = 7;

/// The fog's radius close by: it ends 64 blocks inside, at 192, and the
/// strip runs on to 320.
const NEAR: f32 = 256.0;

/// A radius the strip is nowhere near: the game's far terrain's.
const FAR: f32 = 262_144.0;

/// A slab of stone 16 blocks square and 8 high at `origin`, its top drawn.
fn slab(assets: &cubara_render::MeshAssets, n: i32, origin: [i32; 3]) -> MeshedNode {
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let ctx = MeshContext {
        registry: &assets.registry,
        layer_of: &layer_of,
    };
    let chunk = Chunk::from_fn(|_, y, _| if y < 8 { BlockId::STONE } else { BlockId::AIR });
    let (mesh, local_aabb) =
        build_mesh_bounded_occluded(&chunk, &ctx, 1.0, |_, y, _| y < 8, |_, _, _| true)
            .expect("a slab has a top");
    MeshedNode {
        id: NodeId {
            level: 0,
            pos: [n, 0, origin[2] / 16],
        },
        origin,
        scale: 1.0,
        mesh,
        late_cover: cubara_voxel::LateCover::default(),
        local_aabb,
        trees: Vec::new(),
        tree_model: TreeModel::Oak,
        rise: 0.0,
        water: None,
    }
}

fn draw(renderer: &mut Renderer, camera: CameraPose, fog: impl Into<FogReach>) -> Vec<u8> {
    renderer.render(
        camera,
        None,
        None,
        &[],
        Hud {
            hotbar: None,
            panel: None,
            health: None,
            breath: None,
            crosshair: false,
            menu: None,
        },
        fog,
    );
    renderer
        .read_frame()
        .expect("an offscreen renderer reads its frame back")
        .pixels
}

/// The share of pixels more than `tolerance` a channel apart.
fn differing(a: &[u8], b: &[u8], tolerance: u8) -> f64 {
    cubara_render::headless::compare(a, b, tolerance).differing_fraction
}

/// **A fog on its way fogs the ground as the same fog at rest does, and
/// leaves nothing behind when it has arrived.**
///
/// - At rest far out, the strip is in full colour to its end.
/// - At rest close by, its far end is the sky's colour: the pipeline's fog.
/// - On its way through the close radius -- the pipeline still the far
///   one's, the fog carried per vertex -- the frame is the close one's, to
///   within what a fog evaluated at a 16-block quad's corners is off by.
/// - At rest far out again, the frame is the first one exactly: the flag
///   that moved the fog into the vertex stage is a frame's, not a state.
#[test]
fn a_moving_fog_is_the_resting_fog_of_its_radius() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let camera = CameraPose {
        eye: glam::DVec3::new(0.5, 60.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.25, 0.0),
    };
    let Some((mut renderer, assets)) = Renderer::offscreen(480, 270, camera, ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "a_moving_fog_is_the_resting_fog_of_its_radius",
        );
        return;
    };
    renderer.apply_node_updates(
        [],
        (0..SLABS).flat_map(|n| {
            let assets = &assets;
            (0..ACROSS).map(move |k| slab(assets, n, [16 * n, 0, 16 * (k - ACROSS / 2)]))
        }),
    );
    for _ in 0..200 {
        draw(&mut renderer, camera, FAR);
        if renderer.uploads_pending() == 0 {
            break;
        }
    }
    assert_eq!(renderer.uploads_pending(), 0, "the strip never uploaded");

    let far = draw(&mut renderer, camera, FAR);
    let near = draw(&mut renderer, camera, NEAR);
    let moving = draw(
        &mut renderer,
        camera,
        FogReach {
            now: NEAR,
            steady: FAR,
        },
    );
    let far_again = draw(&mut renderer, camera, FAR);

    let fogged = differing(&near, &far, 12);
    assert!(
        fogged > 0.02,
        "the fog close by changed only {:.2}% of the frame: the strip does not reach into it",
        fogged * 100.0
    );
    let off = differing(&moving, &near, 12);
    assert!(
        off < 0.002,
        "{:.2}% of the frame differs between the fog on its way through {NEAR} blocks and \
         the fog at rest there ({:.2}% is what that fog changes)",
        off * 100.0,
        fogged * 100.0
    );
    assert!(
        far_again == far,
        "a frame after a moving fog is not the frame before it"
    );
}

/// **While the fog moves the sky goes down to where it ends**, as at rest. The
/// land ends at the fog of the frame; the pipeline's is the far terrain's then,
/// and a sky drawn for that one stopped two degrees under the horizon. From there
/// down to the land stood a strip of the one colour a frame is cleared to: at
/// every start, and whenever the far terrain came or went.
#[test]
fn a_moving_fog_has_sky_down_to_its_end() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    // Over no land at all, toward the evening's sun: there the sky is furthest
    // from the colour of the clear.
    let camera = CameraPose {
        eye: glam::DVec3::new(0.5, 60.0, 8.0),
        look_dir: glam::Vec3::new(-1.0, -0.25, 0.0),
    };
    let Some((mut renderer, _assets)) = Renderer::offscreen(480, 270, camera, ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("a_moving_fog_has_sky_down_to_its_end");
        return;
    };
    renderer.set_hour(19.5 / 24.0);
    let near = draw(&mut renderer, camera, NEAR);
    let far = draw(&mut renderer, camera, FAR);
    let moving = draw(
        &mut renderer,
        camera,
        FogReach {
            now: NEAR,
            steady: FAR,
        },
    );
    let strip = differing(&near, &far, 12);
    assert!(
        strip > 0.3,
        "only {:.1}% of the frame tells a sky that stops from one that goes on",
        strip * 100.0
    );
    let off = differing(&moving, &near, 0);
    assert!(
        off == 0.0,
        "{:.1}% of the frame differs between the sky over a fog on its way through {NEAR} \
         blocks and over the fog at rest there",
        off * 100.0
    );
}
