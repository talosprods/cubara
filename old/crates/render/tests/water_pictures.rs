//! Pictures of deep water (issue #341) and of water that runs
//! (`docs/WATER_FLOW.md`), for looking at: with `CUBARA_WATER_FRAMES=<dir>`
//! set, each test writes the frames it renders as PNGs there. They assert
//! nothing (`mesh_arena_integration.rs` and `running_water.rs` assert the
//! pixels).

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

/// How many blocks a cell of the hand-made ground here is: a vertex holds a
/// place up to 255 (`cubara_voxel::Vertex`), so 1,000 blocks are 250 cells.
const CELL: u32 = 4;

/// A top face of `size` blocks at node row 0, in the texture `layer`.
fn slab(id: [i32; 3], origin: [i32; 3], size: [u32; 2], layer: u32) -> cubara_render::MeshedNode {
    let corner = |x: u32, z: u32| {
        cubara_voxel::Vertex::new(x / CELL, 0, z / CELL, 3, cubara_voxel::Face::PosY, layer)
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
        scale: CELL as f32,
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

/// A sea 1,000 x 1,000 at the top of the world's water, in sixteen nodes:
/// water is in blocks from its node's corner whatever the node's scale, and
/// a vertex holds a place up to 255.
fn sea(origin: [i32; 3]) -> impl Iterator<Item = cubara_render::MeshedNode> {
    const SIDE: u32 = 250;
    let corner = |x: u32, z: u32| {
        cubara_voxel::Vertex::new(x, 8, z, 3, cubara_voxel::Face::PosY, 0)
            .with_drop(cubara_voxel::WATER_SURFACE_DROP_16THS)
    };
    (0..16).map(move |i| {
        let (x, z) = (i % 4 * SIDE as i32, i / 4 * SIDE as i32);
        sea_node(
            cubara_render::NodeId {
                level: 0,
                pos: [3 + i, 0, 0],
            },
            [origin[0] + x, origin[1] - 8, origin[2] + z],
            cubara_render::WaterMesh {
                mesh: cubara_voxel::Mesh {
                    vertices: vec![
                        corner(0, 0),
                        corner(SIDE, 0),
                        corner(SIDE, SIDE),
                        corner(0, SIDE),
                    ],
                    indices: vec![0, 1, 2, 2, 3, 0],
                    ..Default::default()
                },
                coarser: Vec::new(),
            },
        )
    })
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
            ]
            .into_iter()
            .chain(sea([-500, TOP, -500])),
        );
        for (name, camera) in [("bank", from_bank), ("down", from_above)] {
            renderer.set_water_view(cubara_render::WaterView {
                under_water: false,
                depth: 0.0,
                join: None,
                clock: 0.0,
                drops: false,
            });
            let frame = sea_frame(&mut renderer, camera);
            save(&format!("{name}-{}", depth.min(300)), &frame);
        }
    }
}

/// The hand-built river (`common/river.rs`) from the eye called `eye` at the
/// `hour`, `clock` seconds after its water began to run.
fn river_frame(
    eye: &str,
    hour: f32,
    look: cubara_voxel::WaterLook,
    clock: f64,
    [width, height]: [u32; 2],
) -> Vec<u8> {
    let shot = cubara_render::Shot {
        width,
        height,
        camera: river::camera(eye),
        lighting: cubara_render::Sky::at(hour / 24.0).with_sky_gradient(true),
        water: cubara_render::WaterView { clock, ..NO_JOIN },
        ..Default::default()
    };
    let _gpu = gpu_lifecycle::lock();
    let frame = cubara_render::headless::render_with_far_trees_in(
        river::valley(&cubara_render::load_registry()),
        &[],
        None,
        cubara_render::headless::FarTreesShot::NONE,
        shot,
        &Default::default(),
        look,
    );
    frame.expect("pictures asked for, so a GPU").pixels
}

/// The looks asked for: `CUBARA_WATER_LOOKS` is `name:fields` for each, with
/// a `;` between them and the fields as `--water-look` takes them. The game's
/// own without it.
fn looks() -> Vec<(String, cubara_voxel::WaterLook)> {
    let asked = std::env::var("CUBARA_WATER_LOOKS").unwrap_or_default();
    let named = asked.split(';').filter(|look| !look.is_empty());
    let mut looks: Vec<_> = named
        .map(|look| {
            let (name, fields) = look.split_once(':').expect("name:fields");
            let look = cubara_voxel::WaterLook::parse(fields).expect("a look");
            (name.to_owned(), look)
        })
        .collect();
    if looks.is_empty() {
        looks.push(("game".to_owned(), cubara_voxel::WaterLook::GAME));
    }
    looks
}

/// Where a player sees the river from, and when: on its bank, at the pool's
/// edge, at the top looking down, and at the pool again at half past seven in
/// the evening.
const SEEN: [(&str, &str, f32); 4] = [
    ("bank", "bank", 10.0),
    ("pool", "pool", 10.0),
    ("top", "top", 10.0),
    ("dusk", "pool", 19.5),
];

/// The river from a player's eyes in every look asked for, at one clock.
#[test]
fn river_pictures() {
    if std::env::var_os("CUBARA_WATER_FRAMES").is_none() {
        return;
    }
    let size = [1280, 720];
    for (look_name, look) in looks() {
        for (name, eye, hour) in SEEN {
            let frame = river_frame(eye, hour, look, 1.3, size);
            save_sized(&format!("{name}-{look_name}"), &frame, size);
        }
        let frame = river_frame("valley", 10.0, look, 1.3, size);
        save_sized(&format!("valley-{look_name}"), &frame, size);
    }
}

/// The same running, six seconds in 120 frames each, with
/// `CUBARA_WATER_CLIPS` set. Each frame but the first is saved as its
/// difference from the one before it, byte for byte and round at 256, since
/// all but the water stands still, and to a quarter of a colour's steps,
/// which no video keeps: a tenth of what whole frames would be.
#[test]
fn river_clips() {
    if std::env::var_os("CUBARA_WATER_CLIPS").is_none() {
        return;
    }
    let size = [960, 540];
    for (look_name, look) in looks() {
        for (name, eye, hour) in SEEN {
            let mut before = vec![0; (size[0] * size[1] * 4) as usize];
            for i in 0..120 {
                let mut frame = river_frame(eye, hour, look, f64::from(i) / 20.0, size);
                frame.iter_mut().for_each(|b| *b &= 0xFC);
                let mut step: Vec<u8> = std::iter::zip(&frame, &before)
                    .map(|(now, then)| now.wrapping_sub(*then))
                    .collect();
                // Its alpha says nothing and must not hide the rest.
                step.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                save_sized(&format!("clip-{name}-{look_name}-{i:03}"), &step, size);
                before = frame;
            }
        }
    }
}
