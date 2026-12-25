//! Integration between `cubara_world::mesh` (node meshing) and
//! `cubara_render::arena` (GPU upload) -- the seam issue #110 put between two
//! crates. Lives here, not as a unit test in either crate, because it needs
//! both: `cubara-world` must never depend on `wgpu`
//! (`ARCHITECTURE.md` §1/§4), so `cubara-render`'s own test suite (which has
//! `cubara-world` as a dev-dependency, see `Cargo.toml`) is the only place
//! that can exercise the real pipeline end to end.

use cubara_render::ChunkArena;
use cubara_voxel::{BlockRegistry, ChunkCoord, DropRule, Faces, Interact, Material, Shape};
use cubara_world::mesh::{sort_batch, BuiltNode};
use cubara_world::node::desired_nodes;
use cubara_world::{TerrainBlocks, World};

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[path = "common/pool.rs"]
mod pool;
use pool::*;

/// A registry with the three real material *names* -- `mesh_node` resolves
/// `TerrainBlocks::from_registry` by name (block 1.4c), so a fixture missing
/// any of them panics. All three are plain `All` materials with an empty
/// texture-layer map (`|_: &str| 0`), since this test is about arena layout
/// mechanics, not texturing.
fn test_registry() -> BlockRegistry {
    let material = |name: &str| {
        (
            std::path::PathBuf::from("test-fixture.ron"),
            Material {
                pass: Default::default(),
                name: name.to_string(),
                solid: true,
                faces: Faces::All(name.to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )
    };
    BlockRegistry::from_materials(vec![
        material("cubara:grass"),
        material("cubara:soil"),
        material("cubara:stone"),
        // Water: the one block that is not solid (issue #340).
        {
            let mut water = material("cubara:water");
            water.1.solid = false;
            water.1.pass = cubara_voxel::RenderPass::Water;
            water
        },
    ])
    .expect("fixture registry is valid")
}

/// A headless device, or `None` on a CI runner with no GPU adapter -- the same
/// convention `cubara_render::headless::render` uses, so this test skips loudly
/// instead of failing where there is nothing to test against.
fn test_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = cubara_render::new_instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cubara-test-device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .ok()
}

#[test]
fn sorted_batch_gives_the_same_arena_layout_regardless_of_arrival_order() {
    // Issue #83: ChunkArena::insert is first-fit, so whichever order a batch
    // of finished mesh jobs is *applied* in decides which node gets which
    // slab offset. Worker completion order is not the same every run. A unit
    // test over the allocator alone would not catch this -- the allocator is
    // already deterministic given its input order, the bug is the pipeline
    // feeding it that order -- so this drives the real pipeline pieces
    // (BuiltNode, mesh_node, ChunkArena::insert) through several different
    // arrival orders of the *same* batch and asserts sort_batch makes all of
    // them land on the identical layout.
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "sorted_batch_gives_the_same_arena_layout_regardless_of_arrival_order",
        );
        return;
    };

    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let registry = test_registry();
    let layer_of = |_: &str| 0;
    let schedule = [(0u32, 3i32)];
    let nodes = desired_nodes(ChunkCoord::new(0, 0, 0), 0..=2, &schedule);

    // Several stand-ins for different worker-scheduling outcomes: request
    // order, fully reversed, and a couple of arbitrary shuffles.
    let mut reversed = nodes.clone();
    reversed.reverse();
    let mut shuffled_a = nodes.clone();
    shuffled_a.sort_by_key(|n| (n.pos[0] * 7 + n.pos[2] * 13 + n.pos[1] * 31).rem_euclid(97));
    let mut shuffled_b = nodes.clone();
    shuffled_b.sort_by_key(|n| -(n.pos[0] * 5 + n.pos[2] * 11 + n.pos[1] * 17));
    let orderings = [nodes.clone(), reversed, shuffled_a, shuffled_b];

    let mut layouts = Vec::new();
    for order in &orderings {
        let batch: Vec<BuiltNode> = order
            .iter()
            .map(|&node| {
                cubara_world::mesh::build_node(
                    &world,
                    &registry,
                    &layer_of,
                    node,
                    TerrainBlocks::from_registry(&registry),
                )
            })
            .collect();

        let mut arena = ChunkArena::new(
            &device,
            false,
            cubara_render::anchor::ORIGIN,
            cubara_render::ArenaCapacity::FLOOR,
        );
        for built in sort_batch(batch) {
            if let Some(geometry) = built.geometry {
                let id = cubara_render::NodeId {
                    level: built.node.level,
                    pos: built.node.pos,
                };
                arena.insert(
                    &queue,
                    id,
                    geometry.origin,
                    geometry.scale,
                    &geometry.mesh,
                    geometry.local_aabb,
                );
            }
        }
        layouts.push(arena.slot_offsets());
    }

    let reference = &layouts[0];
    assert!(
        reference.len() > 1,
        "the test region must produce more than one node of geometry to be meaningful"
    );
    for (i, layout) in layouts.iter().enumerate().skip(1) {
        assert_eq!(
            layout, reference,
            "arrival order {i} produced a different arena layout than sorted order 0 -- \
             sort_batch did not make the layout arrival-order-independent"
        );
    }
}

/// `ChunkArena::prepare` emits one draw per run of face directions that can
/// face the camera, in `Face::DRAW_ORDER` -- at most two runs from outside a
/// node. Pin that against the real pipeline rather than trusting the comment.
///
/// The corner is chosen. From the (+x, +y, +z) corner the three directions in
/// view are adjacent in `DRAW_ORDER` and every node is one draw, which could
/// not tell a regression that collapsed `prepare` back to one draw per node
/// (dropping the face-direction split entirely) from correct behaviour. From
/// (+x, +y, -z) they are two runs, so a node with faces in both needs two
/// draws -- which is what `draw_count > visible_nodes` below pins.
///
/// Not "at least one draw per visible node": a node in the frustum whose
/// faces all point away from the camera rightly gets none.
#[test]
fn prepare_emits_at_most_two_draws_per_visible_node_from_outside() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "prepare_emits_at_most_two_draws_per_visible_node_from_outside",
        );
        return;
    };

    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let registry = test_registry();
    let layer_of = |_: &str| 0;
    let schedule = [(0u32, 3i32)];
    let nodes = desired_nodes(ChunkCoord::new(0, 0, 0), 0..=1, &schedule);

    let mut arena = ChunkArena::new(
        &device,
        false,
        cubara_render::anchor::ORIGIN,
        cubara_render::ArenaCapacity::FLOOR,
    );
    for node in nodes {
        let built = cubara_world::mesh::build_node(
            &world,
            &registry,
            &layer_of,
            node,
            TerrainBlocks::from_registry(&registry),
        );
        if let Some(geometry) = built.geometry {
            let id = cubara_render::NodeId {
                level: built.node.level,
                pos: built.node.pos,
            };
            arena.insert(
                &queue,
                id,
                geometry.origin,
                geometry.scale,
                &geometry.mesh,
                geometry.local_aabb,
            );
        }
    }

    let (min, max) = arena.bounds().expect("test region produced no geometry");
    let center = glam::vec3(
        (min[0] + max[0]) * 0.5,
        (min[1] + max[1]) * 0.5,
        (min[2] + max[2]) * 0.5,
    );
    let extent = (max[0] - min[0])
        .max(max[1] - min[1])
        .max(max[2] - min[2])
        .max(1.0);
    let eye = center + glam::vec3(extent, extent, -extent);
    let vp = cubara_render::CameraUniform::look_view_proj(1.0, eye, center - eye);
    let frustum = cubara_render::Frustum::from_view_proj(vp);

    let draw_count = arena.prepare(&queue, &frustum);
    let visible_nodes = arena.visible_nodes();

    assert!(
        visible_nodes > 0,
        "the corner camera must see some of the test region"
    );
    assert!(
        draw_count <= visible_nodes * 2,
        "from outside every node, prepare must issue at most two draws per visible node \
         (Face::DRAW_ORDER), got {draw_count} draws for {visible_nodes} nodes"
    );
    assert!(
        draw_count > visible_nodes,
        "a corner view must see more than one face direction on at least one node; \
         draw_count == visible_nodes ({visible_nodes}) means prepare stopped splitting \
         by face direction"
    );
}

/// Issue #434: an arena built for a whole scene (`from_meshed`, what the
/// bench and the golden scenes use) is as big as the scene, over the floor,
/// and not so exactly full that it reads as `exhausted` -- a scene this large
/// used to be refused by a constant. One unit of room is the whole margin:
/// `+ 1` against `+ 2` is not a difference worth a test.
#[test]
fn a_scene_arena_is_as_big_as_its_scene() {
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu("a_scene_arena_is_as_big_as_its_scene");
        return;
    };
    let node = |pos: i32, vertices: usize| {
        let v = cubara_voxel::Vertex::new(0, 0, 0, 0, cubara_voxel::Face::DRAW_ORDER[0], 0);
        cubara_render::MeshedNode {
            id: cubara_render::NodeId {
                level: 0,
                pos: [pos, 0, 0],
            },
            origin: [pos * 16, 0, 0],
            scale: 1.0,
            mesh: cubara_voxel::Mesh {
                vertices: vec![v; vertices],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..Default::default()
            },
            late_cover: cubara_voxel::LateCover::default(),
            local_aabb: cubara_render::culling::Aabb::new(
                glam::Vec3::ZERO,
                glam::Vec3::splat(16.0),
            ),
            trees: Vec::new(),
            tree_model: cubara_render::TreeModel::Oak,
            rise: 0.0,
            water: None,
        }
    };
    // More vertices than the floor holds, in two nodes.
    let big = cubara_render::ArenaCapacity::FLOOR.vertices as usize + 5;
    let arena = ChunkArena::from_meshed(
        &device,
        &queue,
        false,
        cubara_render::anchor::ORIGIN,
        [node(0, big), node(1, 100)],
    );
    let usage = arena.usage();
    assert_eq!(arena.len(), 2, "a scene arena took its whole scene");
    assert_eq!(usage.refused_inserts, 0);
    assert!(usage.vertices_capacity as usize > big + 100);
    assert!(
        usage.exhausted().is_empty(),
        "a scene that fits to the unit reads as exhausted: {:?}",
        usage.exhausted()
    );
}

/// Looking down on three nodes of sea side by side along x.
const SEA_CAMERA: cubara_render::CameraPose = cubara_render::CameraPose {
    eye: glam::DVec3::new(24.0, 48.0, 8.0),
    look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
};

/// Issue #341, decision 3: the water is one direct draw over the used range
/// of the arena's indices, so a freed allocation inside that range is still
/// drawn -- as zeros, triangles with no area. The middle one of three seas
/// is freed, the range drawn stays as long as it was, and the frame is the
/// one two seas make that never had a third between them.
#[test]
fn a_freed_water_allocation_draws_no_pixels() {
    let _gpu = gpu_lifecycle::lock();
    let Some((mut renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, SEA_CAMERA, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("a_freed_water_allocation_draws_no_pixels");
        return;
    };
    let id = |x: i32| cubara_render::NodeId {
        level: 0,
        pos: [x, 0, 0],
    };
    let sea = |x: i32| sea_node(id(x), [x * 16, 0, 0], sea_quad(Vec::new()));

    let sky = sea_frame(&mut renderer, SEA_CAMERA);
    assert!(
        !renderer.last_work().encoded.water,
        "a frame with no water bound the water's pipeline"
    );
    renderer.apply_node_updates([], [sea(0), sea(1), sea(2)]);
    let three = sea_frame(&mut renderer, SEA_CAMERA);
    assert!(renderer.last_work().encoded.water);
    let water = renderer.water_usage();
    assert_eq!((water.nodes, water.drawn_indices), (3, 18));
    assert_eq!(
        renderer.arena_usage().resident_nodes,
        0,
        "a node of nothing but water took a slot among the blocks"
    );
    let wet = differing(&three, &sky);
    assert!(wet > 300, "three seas cover {wet} pixels of 3,072");

    renderer.apply_node_updates([id(1).into()], []);
    let two = sea_frame(&mut renderer, SEA_CAMERA);
    let water = renderer.water_usage();
    assert_eq!(
        (water.nodes, water.drawn_indices),
        (2, 18),
        "the freed allocation is no longer inside the range the frame draws: \
         this would not be testing what a freed one draws"
    );
    let gone = differing(&two, &three);
    assert!(gone > 100, "freeing the middle sea changed {gone} pixels");

    // The same two seas in an arena that never held the third.
    renderer.clear_nodes();
    renderer.apply_node_updates([], [sea(0), sea(2)]);
    let never = sea_frame(&mut renderer, SEA_CAMERA);
    assert_eq!(renderer.water_usage().drawn_indices, 12);
    assert_eq!(
        differing(&two, &never),
        0,
        "a freed water allocation still draws pixels"
    );
    // And with every node gone, nothing of the water is left in the frame.
    renderer.clear_nodes();
    assert_eq!(differing(&sea_frame(&mut renderer, SEA_CAMERA), &sky), 0);
    assert!(!renderer.last_work().encoded.water);
}

/// Issue #341: while a node and the coarser node it replaces (or that
/// replaces it) are both resident, their water is over the same ground --
/// and translucent water drawn twice is water twice as thick. The frame
/// with both resident is the frame with one, byte for byte, whichever of
/// the two is the one drawn.
#[test]
fn the_sea_is_drawn_once_while_a_node_and_a_coarser_one_are_both_resident() {
    let _gpu = gpu_lifecycle::lock();
    let Some((mut renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, SEA_CAMERA, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "the_sea_is_drawn_once_while_a_node_and_a_coarser_one_are_both_resident",
        );
        return;
    };
    let fine = cubara_render::NodeId {
        level: 0,
        pos: [1, 0, 0],
    };
    let coarse = cubara_render::NodeId {
        level: 1,
        pos: [0, 0, 0],
    };
    // The same quad of sea from both: where the fine node's is, the coarse
    // node's is too.
    let origin = [16, 0, 0];
    let sky = sea_frame(&mut renderer, SEA_CAMERA);

    renderer.apply_node_updates([], [sea_node(coarse, origin, sea_quad(Vec::new()))]);
    let once = sea_frame(&mut renderer, SEA_CAMERA);
    assert!(differing(&once, &sky) > 100, "the sea is not in the frame");

    // The finer node arrives while the coarse one is held.
    renderer.apply_node_updates([], [sea_node(fine, origin, sea_quad(vec![coarse]))]);
    let both = sea_frame(&mut renderer, SEA_CAMERA);
    assert_eq!(renderer.water_usage().nodes, 2);
    assert_eq!(
        differing(&both, &once),
        0,
        "the sea is drawn twice while both nodes are resident"
    );

    // The coarse node leaves: the finer water shows, and it is the same sea.
    renderer.apply_node_updates([coarse.into()], []);
    let after = sea_frame(&mut renderer, SEA_CAMERA);
    assert_eq!(renderer.water_usage().nodes, 1);
    assert_eq!(
        differing(&after, &once),
        0,
        "the sea changed when the coarser node left"
    );
}

/// `docs/WATER_FLOW.md` T32: water writes no depth, so of two water faces
/// over one pixel the later draw is on top, and deep water is opaque. Water
/// that runs is drawn over the sea behind it whichever of their nodes came
/// first -- a step's side, and a river's top where it comes over the lip of a
/// fall: with one index range the sea erased either when it came later. And a
/// river's top is drawn over the river it falls into.
#[test]
fn running_water_is_drawn_over_the_sea_behind_it_whichever_came_first() {
    let _gpu = gpu_lifecycle::lock();
    // Level with the wall's upper edge and down on the sea behind it.
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, 20.0, -12.0),
        look_dir: glam::Vec3::new(0.0, -0.4, 1.0),
    };
    let Some((mut renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "running_water_is_drawn_over_the_sea_behind_it_whichever_came_first",
        );
        return;
    };
    let id = |x: i32| cubara_render::NodeId {
        level: 0,
        pos: [x, 0, 0],
    };
    // Neither falls: a fall has an opacity of its own and would show the sea.
    let running = |mut water: cubara_render::WaterMesh, foam| {
        for v in &mut water.mesh.vertices {
            *v = v.with_flow(7, 0).with_foam(foam);
        }
        water
    };
    // The nodes in the arena in this order: each is there before the next.
    let mut frame = |nodes: Vec<cubara_render::MeshedNode>| {
        renderer.clear_nodes();
        let mut pixels = sea_frame(&mut renderer, camera);
        for node in nodes {
            renderer.apply_node_updates([], [node]);
            pixels = sea_frame(&mut renderer, camera);
        }
        pixels
    };
    let sky = frame(vec![]);
    type Water = fn() -> cubara_render::WaterMesh;
    let still: Water = || sea_quad(Vec::new());
    let wall: Water = || water_wall(16, 0);
    let top: Water = || sea_quad_at(9, Vec::new());
    for (what, water, sea_runs) in [
        ("a side", wall, false),
        ("a top", top, false),
        ("a top, of a river below it", top, true),
    ] {
        let river = || sea_node(id(0), [0, 0, 0], running(water(), 10));
        let sea = || {
            let water = if sea_runs {
                running(still(), 0)
            } else {
                still()
            };
            sea_node(id(1), [0, 0, 0], water)
        };
        let (alone, sea_alone) = (frame(vec![river()]), frame(vec![sea()]));
        let orders = [vec![river(), sea()], vec![sea(), river()]].map(&mut frame);

        let pixels = |frame: &[u8]| frame.as_chunks::<4>().0.to_vec();
        let [sky, sea_alone, alone] = [&sky, &sea_alone, &alone].map(|f| pixels(f));
        let orders = orders.each_ref().map(|f| pixels(f));
        let mut shared = 0;
        for i in (0..sky.len()).filter(|&i| alone[i] != sky[i]) {
            // Nothing stands behind either, so both are whole: the pixel is
            // the colour of the one drawn last.
            let seen = orders.each_ref().map(|order| order[i]);
            assert_eq!(seen, [alone[i]; 2], "{what}, pixel {i}: the sea is over it");
            shared += usize::from(sea_alone[i] != sky[i] && sea_alone[i] != alone[i]);
        }
        assert!(
            shared > 300,
            "{what} is in front of the sea in {shared} pixels of 3,072: this \
             would not be testing which is on top"
        );
    }
}

/// `docs/WATER_FLOW.md` T45, of the arena itself: water that does not fit
/// leaves the node with the water it had, in the arena and drawn, and is
/// counted; water that is empty takes it away.
#[test]
fn a_refused_insert_leaves_the_node_the_water_it_had() {
    let _gpu = gpu_lifecycle::lock();
    let Some((renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, SEA_CAMERA, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "a_refused_insert_leaves_the_node_the_water_it_had",
        );
        return;
    };
    let (device, queue) = (renderer.device(), renderer.queue());
    let anchor = cubara_render::anchor::anchor_for(SEA_CAMERA.eye);
    let mut arena = cubara_render::WaterArena::with_capacity(device, anchor, 4, [6, 0]);
    let id = cubara_render::NodeId {
        level: 0,
        pos: [0, 0, 0],
    };
    assert!(arena.insert(queue, id, [0; 3], &sea_quad(Vec::new())));
    let one = arena.usage();
    let mut flooded = sea_quad(Vec::new());
    let more = sea_quad_at(9, Vec::new()).mesh;
    flooded.mesh.vertices.extend(more.vertices);
    flooded
        .mesh
        .indices
        .extend(more.indices.iter().map(|i| i + 4));
    for refused in 1..=2 {
        assert!(!arena.insert(queue, id, [0; 3], &flooded));
        assert!(
            arena.is_drawn(id),
            "the sea went when its new mesh did not fit"
        );
        assert_eq!(arena.usage(), cubara_render::WaterUsage { refused, ..one });
    }
    // The same size again fits: in the place of the one it replaces.
    assert!(arena.insert(queue, id, [0; 3], &sea_quad(Vec::new())));
    assert!(!arena.insert(queue, id, [0; 3], &cubara_render::WaterMesh::default()));
    assert!(
        !arena.contains(id),
        "a node drained is a node without water"
    );
}

/// A node's water is placed with its blocks and replaced with them: a node
/// that has both shows both, and when it is meshed again with no water (an
/// edit drained it) the water it had is gone and its blocks are as they
/// were. Through the upload queue's own sink, which the scenes built whole
/// (`from_meshed`) do not go through.
#[test]
fn a_nodes_water_comes_and_goes_with_its_blocks() {
    let _gpu = gpu_lifecycle::lock();
    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let surface = world.surface_height(8, 8);
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, surface as f64 + 24.0, 8.0),
        look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
    };
    let Some((mut renderer, assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "a_nodes_water_comes_and_goes_with_its_blocks",
        );
        return;
    };
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let blocks = TerrainBlocks::from_registry(&assets.registry);
    let key = cubara_world::node::NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 1);
    let id = cubara_render::NodeId {
        level: key.level,
        pos: key.pos,
    };
    // The ground under the eye, and a sheet of water four blocks over it.
    let node = |water: bool| {
        let g = cubara_world::mesh::mesh_node(&world, &assets.registry, &layer_of, key, blocks)
            .expect("the ground under spawn has something to draw");
        let over = (surface - g.origin[1] + 4) as u32;
        cubara_render::MeshedNode {
            id,
            origin: g.origin,
            scale: g.scale,
            mesh: g.mesh,
            late_cover: g.late_cover,
            local_aabb: g.local_aabb,
            trees: Vec::new(),
            tree_model: cubara_render::TreeModel::Oak,
            rise: 0.0,
            water: water.then(|| sea_quad_at(over, Vec::new())),
        }
    };

    renderer.apply_node_updates([], [node(false)]);
    let dry = sea_frame(&mut renderer, camera);
    assert_eq!(renderer.water_usage().nodes, 0);

    renderer.apply_node_updates([], [node(true)]);
    let wet = sea_frame(&mut renderer, camera);
    assert_eq!(renderer.water_usage().nodes, 1);
    assert_eq!(renderer.arena_usage().resident_nodes, 1);
    let changed = differing(&wet, &dry);
    assert!(
        changed > 100,
        "the node's water changed {changed} pixels of its blocks' frame"
    );

    renderer.apply_node_updates([], [node(false)]);
    assert_eq!(
        differing(&sea_frame(&mut renderer, camera), &dry),
        0,
        "a node meshed again without water still shows the water it had"
    );
    assert_eq!(renderer.water_usage().nodes, 0);
}

/// Issue #341, decision 4: the water pass tests depth, so water behind the
/// ground is hidden by it -- the pass comes last and writes no depth, and
/// without the test a sea would be drawn over every hill in front of it. A
/// sheet of water over the ground changes its frame; the same sheet under
/// the ground changes not one pixel of it.
#[test]
fn the_ground_hides_the_water_behind_it() {
    let _gpu = gpu_lifecycle::lock();
    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let surface = world.surface_height(8, 8);
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, surface as f64 + 24.0, 8.0),
        look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
    };
    let Some((mut renderer, assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("the_ground_hides_the_water_behind_it");
        return;
    };
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let blocks = TerrainBlocks::from_registry(&assets.registry);
    let key = cubara_world::node::NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 1);
    let id = cubara_render::NodeId {
        level: key.level,
        pos: key.pos,
    };
    let ground = || {
        cubara_world::mesh::mesh_node(&world, &assets.registry, &layer_of, key, blocks)
            .expect("the ground under spawn has something to draw")
    };
    let origin = ground().origin;
    // The lowest ground the sky sees over the sheet's 16 x 16 columns: the
    // sheet goes well under that, so every ray to it meets the ground first.
    let lowest = (0..16)
        .flat_map(|x| (0..16).map(move |z| (x, z)))
        .map(|(x, z)| world.column(origin[0] + x, origin[2] + z).top)
        .min()
        .expect("sixteen by sixteen columns");
    let under = lowest - origin[1] - 4;
    assert!(
        under > 0,
        "the ground at spawn leaves no room in its node for water under it"
    );
    let over = surface - origin[1] + 4;
    let node = |row: Option<i32>| {
        let g = ground();
        cubara_render::MeshedNode {
            id,
            origin: g.origin,
            scale: g.scale,
            mesh: g.mesh,
            late_cover: g.late_cover,
            local_aabb: g.local_aabb,
            trees: Vec::new(),
            tree_model: cubara_render::TreeModel::Oak,
            rise: 0.0,
            water: row.map(|y| sea_quad_at(y as u32, Vec::new())),
        }
    };

    renderer.apply_node_updates([], [node(None)]);
    let dry = sea_frame(&mut renderer, camera);

    // In front of the ground the sheet is in the frame ...
    renderer.apply_node_updates([], [node(Some(over))]);
    let above = sea_frame(&mut renderer, camera);
    let seen = differing(&above, &dry);
    assert!(
        seen > 100,
        "the sheet over the ground changed {seen} pixels"
    );

    // ... and behind it, it is drawn and nothing of it shows.
    renderer.apply_node_updates([], [node(Some(under))]);
    let behind = sea_frame(&mut renderer, camera);
    assert_eq!(
        renderer.water_usage().drawn_indices,
        6,
        "the sheet under the ground is not drawn at all: this would not be \
         testing what hides it"
    );
    assert_eq!(
        differing(&behind, &dry),
        0,
        "water behind the ground is drawn over it"
    );
}

/// Issue #341, decision 2: the shader lowers a water vertex by the drop it
/// carries, a sixteenth of a block for each. A wall of water seen from the
/// side, its upper edge across the middle of the frame: with the surface's
/// drop on its upper corners that edge is lower, and the wall covers less
/// of the frame.
#[test]
fn the_water_is_drawn_lower_by_its_drop() {
    let _gpu = gpu_lifecycle::lock();
    // Two blocks from the wall, level with its upper edge: an eighth of a
    // block is between two and three rows of this frame there.
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, 8.0, -2.0),
        look_dir: glam::Vec3::new(0.0, 0.0, 1.0),
    };
    let Some((mut renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("the_water_is_drawn_lower_by_its_drop");
        return;
    };
    let id = cubara_render::NodeId {
        level: 0,
        pos: [0, 0, 0],
    };
    // The water's side toward -z: sixteen blocks wide, eight high.
    let wall = |drop: u32| water_wall(8, drop);

    let sky = sea_frame(&mut renderer, camera);
    renderer.apply_node_updates([], [sea_node(id, [0, 0, 0], wall(0))]);
    let full = sea_frame(&mut renderer, camera);
    renderer.apply_node_updates(
        [],
        [sea_node(
            id,
            [0, 0, 0],
            wall(cubara_voxel::WATER_SURFACE_DROP_16THS),
        )],
    );
    let lowered = sea_frame(&mut renderer, camera);
    assert_eq!(renderer.water_usage().nodes, 1);

    let (wet_full, wet_lowered) = (differing(&full, &sky), differing(&lowered, &sky));
    assert!(
        wet_full > 1_000,
        "the wall covers {wet_full} pixels of 3,072: about the lower half"
    );
    // 64 pixels across, and 0.125 blocks at 20.8 pixels a block: 2.6 rows.
    let rows = (wet_full as f64 - wet_lowered as f64) / 64.0;
    assert!(
        (1.5..=3.5).contains(&rows),
        "the lowered wall covers {rows:.2} rows less than the full one \
         ({wet_lowered} pixels against {wet_full}): its drop is 2.6"
    );
}

/// Issue #342, decision 3: **where the voxels end, their water and the far
/// terrain's are one sheet in one colour.** On screen, from past the join
/// (where the voxels' water is opaque, #341 decision 4): a node's sheet of
/// water and, beside it at the same water top, a far quad of water. Each
/// drawn alone covers its own half; their colours are the same to within
/// [`JOIN_COLOUR`] of a level of the image; and drawn together they leave
/// no pixel of the sky between them, which a surface drawn at another
/// height would (the far water is drawn 14/16 over where it stands, the
/// voxels' two sixteenths under the top of their block: one plane).
#[test]
fn the_far_water_is_the_voxels_water_where_they_meet() {
    let _gpu = gpu_lifecycle::lock();
    // Over the line the two meet on, looking down it a little from the
    // side, so that a step between the two planes would open a gap.
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(16.0, 48.0, 8.0),
        look_dir: glam::Vec3::new(0.3, -1.0, 0.03),
    };
    let Some((mut renderer, _assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "the_far_water_is_the_voxels_water_where_they_meet",
        );
        return;
    };
    let id = cubara_render::NodeId {
        level: 0,
        pos: [0, 0, 0],
    };
    // The voxels' sheet over x 0..16: the top of the block row 7, dropped.
    let voxels = || sea_node(id, [0, 0, 0], sea_quad_at(8, Vec::new()));
    // The far terrain's over x 16..32: one quad of water standing at 7.
    let quad = [cubara_render::FarFace {
        dir: cubara_render::FarDir::Top,
        i0: 0,
        j0: 0,
        i1: 1,
        j1: 1,
        top: 7,
        rise: 0,
        border: false,
        mix: [0, 0],
        open: 255,
        trees: 0,
        water: true,
        surface: 0,
        rock: 0,
        mean: 0,
    }];
    let far = cubara_render::far::FarPatch {
        origin: [16, 0],
        quad: 16.0,
        faces: &quad,
        skirt: 0.0,
    };
    renderer.set_far_params(cubara_render::far::FarParams {
        hole: None,
        materials: cubara_render::far::ground_materials(cubara_world::SOIL_DEPTH as f32),
        grounds: Default::default(),
    });
    // Past the join: the eye is 40 blocks over the water.
    renderer.set_water_view(cubara_render::WaterView {
        under_water: false,
        depth: 0.0,
        join: Some(8.0),
        clock: 0.0,
        drops: false,
    });

    let sky = sea_frame(&mut renderer, camera);
    renderer.apply_node_updates([], [voxels()]);
    let near_alone = sea_frame(&mut renderer, camera);
    renderer.clear_nodes();
    let slot = renderer.far_insert(far).expect("a far slot");
    let far_alone = sea_frame(&mut renderer, camera);
    renderer.apply_node_updates([], [voxels()]);
    let both = sea_frame(&mut renderer, camera);
    renderer.far_remove(slot);

    let pixels = |frame: &[u8]| -> Vec<[u8; 4]> { frame.as_chunks::<4>().0.to_vec() };
    let (sky, near_alone, far_alone, both) = (
        pixels(&sky),
        pixels(&near_alone),
        pixels(&far_alone),
        pixels(&both),
    );
    let wet =
        |frame: &[[u8; 4]]| -> Vec<bool> { frame.iter().zip(&sky).map(|(a, b)| a != b).collect() };
    let (near, beyond) = (wet(&near_alone), wet(&far_alone));
    let count = |m: &[bool]| m.iter().filter(|w| **w).count();
    assert!(
        count(&near) > 150 && count(&beyond) > 150,
        "the voxels' water covers {} pixels, the far terrain's {}",
        count(&near),
        count(&beyond)
    );
    let mean = |frame: &[[u8; 4]], mask: &[bool]| -> [f64; 3] {
        let mut sum = [0.0; 3];
        for (p, _) in frame.iter().zip(mask).filter(|(_, m)| **m) {
            for c in 0..3 {
                sum[c] += p[c] as f64;
            }
        }
        sum.map(|v| v / count(mask) as f64)
    };
    let (a, b) = (mean(&near_alone, &near), mean(&far_alone, &beyond));
    let step = (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f64::max);
    // The water is water-coloured, not the sky's and not the ground's.
    assert!(b[2] > b[0] + 20.0, "the far water is not blue: {b:.1?}");
    // One sheet: wherever either alone is water, the two together are, and
    // no pixel between them is the sky's.
    let open = (0..sky.len())
        .filter(|&i| (near[i] || beyond[i]) && both[i] == sky[i])
        .count();
    let rows = 48;
    let seam = (0..sky.len())
        .filter(|&i| {
            // A pixel of sky with water on either side of it in its row.
            let (x, row) = (i % 64, i / 64);
            both[i] == sky[i]
                && row < rows
                && (0..x).any(|k| both[row * 64 + k] != sky[row * 64 + k])
                && (x + 1..64).any(|k| both[row * 64 + k] != sky[row * 64 + k])
        })
        .count();
    eprintln!(
        "the join on screen: the voxels' water {a:.2?} over {} pixels, the far terrain's \
         {b:.2?} over {}; the largest step {step:.2}; {open} pixels of either open in both, \
         {seam} of sky between the two",
        count(&near),
        count(&beyond)
    );
    assert!(
        step <= JOIN_COLOUR,
        "the water changes colour by {step:.2} where the voxels end: {a:.2?} against {b:.2?}"
    );
    assert_eq!(open, 0, "water drawn alone is not drawn beside the other");
    assert_eq!(
        seam, 0,
        "the sky shows between the voxels' water and the far terrain's"
    );
}

/// The most the water's mean colour may differ across the join, on the
/// image's 0-255 scale, in [`the_far_water_is_the_voxels_water_where_they_meet`].
/// **Chosen, not derived**: the voxels' water is its texture, sampled, and
/// the far terrain's the mean of that texture, so the two differ by what a
/// mip level's rounding leaves. Measured on an Apple M3: 1.00, one level on
/// each channel; the second level is another rasteriser's rounding.
const JOIN_COLOUR: f64 = 2.0;

/// Issue #341, decision 4: the water is translucent up to half the distance
/// the far terrain takes over at and opaque by that distance, so that the
/// far terrain -- which draws no sea bed under a sea it does not draw
/// either -- never shows through the last of the voxels' water. On screen:
/// a sheet of water over the ground, and the same sheet over nothing. Seen
/// from nearer than half the join the ground shows through it; seen from
/// past the join the sheet's pixels are the same with the ground under it
/// as with the sky under it.
#[test]
fn the_water_is_opaque_by_the_join_on_screen() {
    let _gpu = gpu_lifecycle::lock();
    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let surface = world.surface_height(8, 8);
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, surface as f64 + 24.0, 8.0),
        look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
    };
    let Some((mut renderer, assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu("the_water_is_opaque_by_the_join_on_screen");
        return;
    };
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let blocks = TerrainBlocks::from_registry(&assets.registry);
    let key = cubara_world::node::NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 1);
    let id = cubara_render::NodeId {
        level: key.level,
        pos: key.pos,
    };
    let g = cubara_world::mesh::mesh_node(&world, &assets.registry, &layer_of, key, blocks)
        .expect("the ground under spawn has something to draw");
    let origin = g.origin;
    // The sheet clears the highest ground under it, so that every pixel of
    // it has the ground behind it and none has the ground in front.
    let highest = (0..16)
        .flat_map(|x| (0..16).map(move |z| (x, z)))
        .map(|(x, z)| world.column(origin[0] + x, origin[2] + z).top)
        .max()
        .expect("sixteen by sixteen columns");
    let row = highest - origin[1] + 3;
    let under_eye = surface + 24 - (origin[1] + row);
    assert!(
        (10..=22).contains(&under_eye),
        "the sheet is {under_eye} blocks under the eye: the joins below \
         are chosen for one between 10 and 22"
    );
    let sheet = || sea_quad_at(row as u32, Vec::new());
    let over_ground = cubara_render::MeshedNode {
        id,
        origin,
        scale: g.scale,
        mesh: g.mesh,
        late_cover: g.late_cover,
        local_aabb: g.local_aabb,
        trees: Vec::new(),
        tree_model: cubara_render::TreeModel::Oak,
        rise: 0.0,
        water: Some(sheet()),
    };
    let view = |join: Option<f32>| cubara_render::WaterView {
        under_water: false,
        depth: 0.0,
        join,
        clock: 0.0,
        drops: false,
    };
    // Every corner of the sheet is under 26 blocks from the eye and over
    // 10: nearer than half of 64, and past a join of 8.
    let (near, past) = (view(Some(64.0)), view(Some(8.0)));

    let sky = sea_frame(&mut renderer, camera);
    // The sheet with nothing under it, at both distances.
    renderer.apply_node_updates([], [sea_node(id, origin, sheet())]);
    renderer.set_water_view(near);
    let alone_near = sea_frame(&mut renderer, camera);
    renderer.set_water_view(past);
    let alone_past = sea_frame(&mut renderer, camera);
    // The sheet's pixels: where it changed the empty frame.
    let wet: Vec<bool> = alone_past
        .as_chunks::<4>()
        .0
        .iter()
        .zip(sky.as_chunks::<4>().0)
        .map(|(a, b)| a != b)
        .collect();
    let sheet_pixels = wet.iter().filter(|w| **w).count();
    assert!(sheet_pixels > 300, "the sheet covers {sheet_pixels} pixels");
    // Of the sheet's pixels, how many `a` and `b` draw differently.
    let differing_in_sheet = |a: &[u8], b: &[u8]| {
        let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        (0..wet.len()).filter(|&i| wet[i] && a[i] != b[i]).count()
    };

    // The same sheet with the ground under it.
    renderer.clear_nodes();
    renderer.apply_node_updates([], [over_ground]);
    renderer.set_water_view(near);
    let ground_near = sea_frame(&mut renderer, camera);
    renderer.set_water_view(past);
    let ground_past = sea_frame(&mut renderer, camera);

    let through = differing_in_sheet(&ground_near, &alone_near);
    assert!(
        through * 2 > sheet_pixels,
        "nearer than half the join the ground shows through {through} of \
         the sheet's {sheet_pixels} pixels"
    );
    assert_eq!(
        differing_in_sheet(&ground_past, &alone_past),
        0,
        "past the join the ground shows through the water"
    );
    // And with no far terrain there is no join: the water is as it is near.
    renderer.set_water_view(view(None));
    assert_eq!(
        differing(&sea_frame(&mut renderer, camera), &ground_near),
        0,
        "with no join the water is not as translucent as it is near the eye"
    );
}

/// Issue #341, decision 5: the view from under water is the frame's own
/// affair -- its haze is written over the air's for that frame and the tint
/// is one more draw in it -- so the eye can cross the surface on any frame.
/// The ground at spawn, three frames: in the air, told it is under water,
/// and in the air again. The middle one is tinted all over and draws the
/// tint; the last is the first, byte for byte, and draws none.
#[test]
fn the_view_is_the_airs_again_once_the_eye_is_out_of_the_water() {
    let _gpu = gpu_lifecycle::lock();
    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let surface = world.surface_height(8, 8);
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, surface as f64 + 24.0, 8.0),
        look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
    };
    let Some((mut renderer, assets)) =
        cubara_render::Renderer::offscreen(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "the_view_is_the_airs_again_once_the_eye_is_out_of_the_water",
        );
        return;
    };
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let blocks = TerrainBlocks::from_registry(&assets.registry);
    let key = cubara_world::node::NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 1);
    let g = cubara_world::mesh::mesh_node(&world, &assets.registry, &layer_of, key, blocks)
        .expect("the ground under spawn has something to draw");
    renderer.apply_node_updates(
        [],
        [cubara_render::MeshedNode {
            id: cubara_render::NodeId {
                level: key.level,
                pos: key.pos,
            },
            origin: g.origin,
            scale: g.scale,
            mesh: g.mesh,
            late_cover: g.late_cover,
            local_aabb: g.local_aabb,
            trees: Vec::new(),
            tree_model: cubara_render::TreeModel::Oak,
            rise: 0.0,
            water: None,
        }],
    );
    let view = |under_water: bool| cubara_render::WaterView {
        under_water,
        depth: 0.0,
        join: None,
        clock: 0.0,
        drops: false,
    };

    let air = sea_frame(&mut renderer, camera);
    let work = renderer.last_work().encoded;
    assert!(
        !work.tint && !work.water,
        "the air's frame drew the water's"
    );
    // The eye in air pays nothing for the view under water: the pipelines
    // it draws with are the ones it always had.
    assert!(
        !work.under_water_pipelines,
        "the air's frame drew with the under-water pipelines"
    );

    renderer.set_water_view(view(true));
    let under = sea_frame(&mut renderer, camera);
    assert!(renderer.last_work().encoded.tint, "under water, no tint");
    assert!(
        renderer.last_work().encoded.under_water_pipelines,
        "under water, the per-fragment haze pipelines were not used"
    );
    assert_eq!(
        differing(&under, &air),
        air.len() / 4,
        "under water, some pixel of the frame is as it is in the air"
    );

    renderer.set_water_view(view(false));
    let again = sea_frame(&mut renderer, camera);
    assert!(
        !renderer.last_work().encoded.tint,
        "out of the water, a tint"
    );
    assert!(
        !renderer.last_work().encoded.under_water_pipelines,
        "out of the water, the under-water pipelines"
    );
    assert_eq!(
        differing(&again, &air),
        0,
        "out of the water the frame is not the air's again"
    );
}

// ---------------------------------------------------------------------------
// Issue #341: the water's opacity grows with the way the view runs through it.
// (the pool fixture is `common/pool.rs`)
// ---------------------------------------------------------------------------

/// The rendered colour of an sRGB byte in linear light, and back: the
/// offscreen target is sRGB, so the blend happens in linear light.
fn lin(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(l: f32) -> f32 {
    let c = if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    c * 255.0
}

/// The sheet's pixels: where it changes the frame of nothing.
fn wet_pixels(with: &[u8], without: &[u8]) -> Vec<usize> {
    let (a, b) = (with.as_chunks::<4>().0, without.as_chunks::<4>().0);
    (0..a.len()).filter(|&i| a[i] != b[i]).collect()
}

fn channel_error(got: &[u8; 4], want: [f32; 3]) -> f32 {
    (0..3)
        .map(|c| (got[c] as f32 - want[c]).abs())
        .fold(0.0, f32::max)
}

/// Issue #341: how opaque a pixel of water is follows the way the view runs
/// through it. For a pool 1, 10, 48 and 200 blocks deep, from above and at
/// a low angle, every pixel of the sheet is what `water::path_alpha` of
/// that pixel's way through makes of the water's colour and the floor's --
/// within 2/255 where the path is short and the blend is read off the
/// frames, and within 1/255 of the far water's (the sheet drawn whole)
/// wherever the way is 48 blocks or more, whatever stands behind it: a
/// stone floor, a soil one, or the sky.
#[test]
fn the_water_closes_with_the_way_through_it() {
    let _gpu = gpu_lifecycle::lock();
    for low in [false, true] {
        let Some(mut pool) =
            Pool::new(pool_camera(low), "the_water_closes_with_the_way_through_it")
        else {
            return;
        };
        for depth in [1u32, 10, 48, 200] {
            // The sheet drawn whole is the far water's colour; the floor
            // with no water is what lies behind.
            let empty = pool.frame(depth, None, false, NO_JOIN);
            let water = pool.frame(depth, Some(0), true, whole(1.0));
            let wet = wet_pixels(&water, &pool.frame(depth, Some(0), false, NO_JOIN));
            assert!(wet.len() > 150, "the sheet covers {} pixels", wet.len());
            let mut checked_closed = 0;
            for floor in [Some(0usize), Some(1), Some(2), None] {
                let behind = pool.frame(depth, floor, false, NO_JOIN);
                // (At a low angle over a deep pool the ray lands past the
                // floor's 500 blocks: the sky is behind it, which is a way
                // of infinity, as deep as it gets.)
                if floor.is_some() && !(low && depth > 48) {
                    // The floor is in the frame under the sheet: without
                    // it every blend below would be of the sky and the
                    // test could not tell the way through from none.
                    let seen = wet
                        .iter()
                        .filter(|&&i| behind.as_chunks::<4>().0[i] != empty.as_chunks::<4>().0[i])
                        .count();
                    assert!(
                        seen * 10 > wet.len() * 9,
                        "low {low} depth {depth} floor {floor:?}: the floor is behind {seen} of the sheet's {} pixels", wet.len()
                    );
                }
                let got = pool.frame(depth, floor, true, NO_JOIN);
                let whole = pool.frame(depth, floor, true, whole(1.0));
                for &i in &wet {
                    let (px, py) = ((i as u32) % POOL_W, (i as u32) / POOL_W);
                    let path = if floor.is_some() {
                        pool.path(px, py, depth)
                    } else {
                        f32::INFINITY
                    };
                    let a = cubara_render::water::path_alpha(path);
                    let pix = |f: &[u8]| -> [u8; 4] { f.as_chunks::<4>().0[i] };
                    let (g, w, b) = (pix(&got), pix(&whole), pix(&behind));
                    let want: [f32; 3] =
                        std::array::from_fn(|c| srgb(a * lin(w[c]) + (1.0 - a) * lin(b[c])));
                    let err = channel_error(&g, want);
                    assert!(
                        err <= 2.0,
                        "low {low} depth {depth} floor {floor:?} pixel ({px},{py}): \
                         path {path:.1}, alpha {a:.3}, drawn {g:?}, worked out {want:?}"
                    );
                    if a >= 1.0 {
                        checked_closed += 1;
                        assert!(
                            channel_error(&g, [w[0] as f32, w[1] as f32, w[2] as f32]) <= 1.0,
                            "low {low} depth {depth} floor {floor:?} pixel ({px},{py}): a way of \
                             {path:.1} blocks is not the far water's colour {w:?}: {g:?}"
                        );
                    }
                }
            }
            if depth >= 200 || (depth >= 48 && !low) {
                assert!(
                    checked_closed > 0,
                    "depth {depth}: nothing was checked closed"
                );
            }
        }
    }
}

/// Issue #341, "seen from under water nothing changes": with the eye one
/// block under the surface looking up, what is behind the sheet is air (the
/// frame's clear), a way through of infinity to the pass -- and the surface
/// keeps `WATER_ALPHA`, as the view under water always had it.
#[test]
fn seen_from_under_the_water_the_surface_keeps_its_opacity() {
    let _gpu = gpu_lifecycle::lock();
    let camera = cubara_render::CameraPose {
        eye: glam::DVec3::new(8.0, POOL_TOP as f64 - 1.0, 8.0),
        look_dir: glam::Vec3::new(0.05, 1.0, 0.03),
    };
    let Some(mut pool) = Pool::new(
        camera,
        "seen_from_under_the_water_the_surface_keeps_its_opacity",
    ) else {
        return;
    };
    let under = |join| cubara_render::WaterView {
        under_water: true,
        depth: 1.0,
        join,
        clock: 0.0,
        drops: false,
    };
    let none = pool.frame(8, None, false, under(None));
    let alone = pool.frame(8, None, true, under(None));
    // The sheet drawn whole: a join at one block makes every pixel of it so.
    let whole = pool.frame(8, None, true, under(Some(0.5)));
    let wet = wet_pixels(&alone, &none);
    assert!(wet.len() > 300, "the sheet covers {} pixels", wet.len());
    for &i in &wet {
        let pix = |f: &[u8]| -> [u8; 4] { f.as_chunks::<4>().0[i] };
        let (g, w, b) = (pix(&alone), pix(&whole), pix(&none));
        let a = cubara_render::water::alpha_through(1.0, None, None);
        let want: [f32; 3] = std::array::from_fn(|c| srgb(a * lin(w[c]) + (1.0 - a) * lin(b[c])));
        assert!(
            channel_error(&g, want) <= 2.0,
            "pixel {i}: under water the surface is drawn {g:?}, not {want:?} (alpha {a})"
        );
    }
}
