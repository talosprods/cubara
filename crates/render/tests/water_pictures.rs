//! Pictures of deep water (issue #341), for looking at: with
//! `CUBARA_WATER_FRAMES=<dir>` set, each test writes the frame it renders
//! as a PNG there; without it they render and write nothing. They assert
//! nothing (`mesh_arena_integration.rs` asserts the pixels) and use only
//! what the renderer offered before the water pass read the depth, so the
//! same file draws a "before" from an older tree.

#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[path = "common/pool.rs"]
mod pool;
use pool::*;
#[path = "common/river.rs"]
mod river;

const W: u32 = 640;
const H: u32 = 360;
const TOP: i32 = 300;

/// A 1,000 x 1,000 top face at node row 0, in the texture `layer`.
fn slab(id: [i32; 3], origin: [i32; 3], size: [u32; 2], layer: u32) -> cubara_render::MeshedNode {
    let corner = |x: u32, z: u32| {
        cubara_voxel::Vertex::new(x, 0, z, 3, cubara_voxel::Face::PosY, layer, 0, 0)
    };
    let mut mesh = cubara_voxel::Mesh {
        vertices: vec![
            corner(0, 0),
            corner(size[0], 0),
            corner(size[0], size[1]),
            corner(0, size[1]),
        ],
        indices: vec![0, 2, 1, 2, 0, 3],
        ..Default::default()
    };
    mesh.group_by_face();
    cubara_render::MeshedNode {
        id: cubara_render::NodeId { level: 0, pos: id },
        origin,
        scale: 1.0,
        mesh,
        late_cover: Default::default(),
        local_aabb: cubara_render::culling::Aabb::new(
            glam::Vec3::ZERO,
            glam::Vec3::new(size[0] as f32, 1.0, size[1] as f32),
        ),
        trees: Vec::new(),
        tree_model: cubara_render::TreeModel::Oak,
        rise: 0.0,
        water: None,
    }
}

/// A sea 1,000 x 1,000 at the top of the world's water.
fn sea(id: [i32; 3], origin: [i32; 3]) -> cubara_render::MeshedNode {
    let corner = |x: u32, z: u32| {
        cubara_voxel::Vertex::new(x, 8, z, 3, cubara_voxel::Face::PosY, 0, 0, 0)
            .with_drop(cubara_voxel::WATER_SURFACE_DROP_16THS)
    };
    sea_node(
        cubara_render::NodeId { level: 0, pos: id },
        [origin[0], origin[1] - 8, origin[2]],
        cubara_render::WaterMesh {
            mesh: cubara_voxel::Mesh {
                vertices: vec![
                    corner(0, 0),
                    corner(1000, 0),
                    corner(1000, 1000),
                    corner(0, 1000),
                ],
                indices: vec![0, 1, 2, 2, 3, 0],
                ..Default::default()
            },
            coarser: Vec::new(),
        },
    )
}

fn save(name: &str, pixels: &[u8]) {
    save_sized(name, pixels, [W, H]);
}

fn save_sized(name: &str, pixels: &[u8], [w, h]: [u32; 2]) {
    let Some(dir) = std::env::var_os("CUBARA_WATER_FRAMES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("CUBARA_WATER_FRAMES names a directory");
    image::save_buffer(
        dir.join(format!("{name}.png")),
        pixels,
        w,
        h,
        image::ExtendedColorType::Rgba8,
    )
    .expect("write the frame");
}

/// A deep sea (floor `depth` blocks down) and a bank of grass standing at
/// the water's top over x < 0: seen from the bank at a player's height, and
/// from above looking straight down into the sea.
#[test]
fn deep_water_pictures() {
    let _gpu = gpu_lifecycle::lock();
    let from_bank = cubara_render::CameraPose {
        eye: glam::DVec3::new(-2.0, TOP as f64 + 1.7, 0.0),
        look_dir: glam::Vec3::new(0.6, -0.25, 1.0),
    };
    let from_above = cubara_render::CameraPose {
        eye: glam::DVec3::new(250.0, TOP as f64 + 60.0, 0.0),
        look_dir: glam::Vec3::new(0.0, -1.0, 0.02),
    };
    let Some((mut renderer, assets)) =
        cubara_render::Renderer::offscreen(W, H, from_bank, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("deep_water_pictures");
        return;
    };
    let layer = |n: &str| assets.layers.layer_of(n);
    for depth in [4i32, 1000] {
        renderer.clear_nodes();
        renderer.apply_node_updates(
            [],
            [
                // the bed of the sea, the bank, and the sea
                slab(
                    [1, 0, 0],
                    [-500, TOP - depth.min(300), -500],
                    [1000, 1000],
                    layer("stone"),
                ),
                slab(
                    [2, 0, 0],
                    [-500, TOP, -500],
                    [500, 1000],
                    layer("grass_top"),
                ),
                sea([3, 0, 0], [-500, TOP, -500]),
            ],
        );
        for (name, camera) in [("bank", from_bank), ("down", from_above)] {
            renderer.set_water_view(cubara_render::WaterView {
                under_water: false,
                depth: 0.0,
                join: None,
                clock: 0.0,
            });
            let frame = sea_frame(&mut renderer, camera);
            save(&format!("{name}-{}", depth.min(300)), &frame);
        }
    }
}

/// The hand-built river (`common/river.rs`) from each of its eyes, in the
/// game's look and in the variants of `docs/WATER_FLOW.md` section 12.1 a
/// river shows: `<eye>-<variant>`, all at one clock. And the game's look a
/// quarter second at a time, `<eye>-at-<clock>`, to see it run.
#[test]
fn river_pictures() {
    if std::env::var_os("CUBARA_WATER_FRAMES").is_none() {
        return;
    }
    let look = |text: &str| cubara_voxel::WaterLook::parse(text).expect("a look");
    let game = cubara_voxel::WaterLook::GAME;
    let registry = cubara_render::load_registry();
    let draw = |eye: &str, name: &str, water_look, clock: f64| {
        let shot = cubara_render::Shot {
            camera: river::camera(eye),
            lighting: cubara_render::Sky::at(0.42).with_sky_gradient(true),
            water: cubara_render::WaterView { clock, ..NO_JOIN },
            ..Default::default()
        };
        let size = [shot.width, shot.height];
        let _gpu = gpu_lifecycle::lock();
        let frame = cubara_render::headless::render_with_far_trees_in(
            river::valley(&registry),
            &[],
            None,
            cubara_render::headless::FarTreesShot::NONE,
            shot,
            &Default::default(),
            water_look,
        );
        let pixels = frame.expect("pictures asked for, so a GPU").pixels;
        save_sized(&format!("{eye}-{name}"), &pixels, size);
    };
    for (eye, ..) in river::EYES {
        for (name, look) in [
            ("game", game),
            ("streaks-strong", look("tile=strong")),
            ("streaks-none", look("tile=still")),
            ("foam-bluer", look("foam_mix=0.6")),
            ("foam-solid", look("foam_mix=1,foam_alpha=1")),
            ("fall-thicker", look("fall_alpha=0.65")),
            ("fall-as-the-sea", look("fall_alpha=sea")),
        ] {
            draw(eye, name, look, 0.5);
        }
        for quarter in 0..4 {
            draw(
                eye,
                &format!("at-{}", quarter * 25),
                game,
                f64::from(quarter) * 0.25,
            );
        }
    }
}
