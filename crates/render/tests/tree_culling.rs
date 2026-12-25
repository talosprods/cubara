//! Issue #332 decision 2: "only drawn (frustum-visible) nodes contribute".
//!
//! `TreeArena::prepare` must drop a resident node's trees exactly the way
//! `ChunkArena::prepare` drops its geometry -- the same `Frustum::
//! intersects_aabb` test, against the same per-node AABB
//! (`ARCHITECTURE.md` Rule 5: one culling path, not two). An integration
//! test rather than a `trees.rs` unit test because it needs a real device:
//! the thing being proven is what ends up in the uploaded instance buffer,
//! which `trees.rs`'s own (GPU-free) unit tests cannot read back.

use cubara_render::{
    Aabb, CameraUniform, Frustum, NodeId, TreeArena, TreeInstance, TreeModel, TreePlacement,
    TreeShapes,
};

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

/// A headless device, or `None` on a CI runner with no GPU adapter -- the
/// same convention `mesh_arena_integration.rs`'s `test_device` uses.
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
        label: Some("cubara-test-tree-culling-device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .ok()
}

/// A camera at the origin looking down `+x`, far enough out to frame nodes a
/// few hundred blocks ahead.
fn forward_frustum() -> Frustum {
    let vp = CameraUniform::look_view_proj(16.0 / 9.0, glam::Vec3::ZERO, glam::Vec3::X);
    Frustum::from_view_proj(vp)
}

/// The oak's shapes -- for tests that only care about the frustum re-test
/// itself, not the AABB union (issue #332 decision 2's follow-up, its own
/// test below): a tree's few blocks of reach are nothing against the
/// hundred-block margins these nodes stand in or out of the frustum by.
fn oak_shapes() -> TreeShapes {
    TreeShapes {
        heights: 4..=6,
        canopy_radius: 2,
        crowns: None,
    }
}

/// A tree of the oak's middle height standing at `base`, unmorphed.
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

/// How many instances a kind draws, over every height; `None` with none.
fn drawn(instances: Option<(&wgpu::Buffer, &[std::ops::Range<u32>])>) -> Option<u32> {
    instances.map(|(_, ranges)| ranges.iter().map(|r| r.len() as u32).sum())
}

#[test]
fn only_nodes_in_the_frustum_contribute_instances() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "only_nodes_in_the_frustum_contribute_instances",
        );
        return;
    };
    let frustum = forward_frustum();

    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    let ahead = NodeId {
        level: 1,
        pos: [0, 0, 0],
    };
    let behind = NodeId {
        level: 1,
        pos: [1, 0, 0],
    };
    // Ahead of the camera, inside the frustum.
    arena.insert(
        ahead,
        0,
        [0; 3],
        TreeModel::Oak,
        vec![tree([100, 0, 0])],
        Aabb::new(glam::vec3(90.0, -5.0, -5.0), glam::vec3(110.0, 5.0, 5.0)),
    );
    // Directly behind the camera -- resident, but nothing the camera can see.
    arena.insert(
        behind,
        1,
        [0; 3],
        TreeModel::Oak,
        vec![tree([-100, 0, 0])],
        Aabb::new(glam::vec3(-110.0, -5.0, -5.0), glam::vec3(-90.0, 5.0, 5.0)),
    );

    arena.prepare(&device, &queue, &frustum, &[]);
    let count = drawn(arena.oak_instances())
        .expect("the node ahead of the camera must contribute an instance");
    assert_eq!(
        count, 1,
        "a resident node behind the camera must not contribute an instance -- \
         only drawn (frustum-visible) nodes may (issue #332 decision 2)"
    );
}

#[test]
fn a_node_leaving_the_frustum_stops_contributing_without_being_removed() {
    // The same resident node, never touched by `insert`/`remove` again,
    // simply stops drawing once the camera turns away from it -- proof this
    // is a per-frame re-test against the frustum, not a one-time filter
    // baked in at `insert` time.
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "a_node_leaving_the_frustum_stops_contributing_without_being_removed",
        );
        return;
    };
    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    let node = NodeId {
        level: 1,
        pos: [0, 0, 0],
    };
    arena.insert(
        node,
        0,
        [0; 3],
        TreeModel::Silhouette,
        vec![tree([100, 0, 0])],
        Aabb::new(glam::vec3(90.0, -5.0, -5.0), glam::vec3(110.0, 5.0, 5.0)),
    );

    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(drawn(arena.silhouette_instances()), Some(1));

    // Look the other way: the same node, same AABB, same `by_node` entry --
    // only the frustum changed.
    let away = Frustum::from_view_proj(CameraUniform::look_view_proj(
        16.0 / 9.0,
        glam::Vec3::ZERO,
        -glam::Vec3::X,
    ));
    arena.prepare(&device, &queue, &away, &[]);
    assert_eq!(
        drawn(arena.silhouette_instances()),
        None,
        "turning away must stop drawing the node's trees, with no insert/remove call"
    );
}

/// Issue #332 decision 2's follow-up: the culling box must enclose the
/// trees, not just the node's own (terrain) AABB. A node whose ground sits
/// well below the frustum, but whose one tree's canopy reaches far enough
/// up to be inside it, must still contribute -- `TreeArena::insert` grows
/// the stored AABB by `local_bounds` around every tree for exactly this
/// case (a canopy rising above a node's own drawn top near the screen's top
/// edge, where the node's terrain AABB alone can already have left the
/// frustum while the leaves have not).
#[test]
fn a_canopy_above_the_frustum_line_still_contributes_even_though_the_ground_does_not() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "a_canopy_above_the_frustum_line_still_contributes_even_though_the_ground_does_not",
        );
        return;
    };
    // Level camera at the origin looking down +x: at depth x the visible
    // vertical half-extent is x * tan(30 deg) (half of the fixed 60 deg
    // vertical FOV) -- about 58 at x = 100.
    let frustum = forward_frustum();

    // The node's own ground: a thin slab far below that line (top y = -100,
    // against a ~58 boundary at this depth -- a wide, deliberate margin, not
    // a near-miss that floating point could flip).
    let node_aabb = Aabb::new(
        glam::vec3(95.0, -110.0, -5.0),
        glam::vec3(105.0, -100.0, 5.0),
    );
    // One tree standing right at the top of that ground, tall enough (a
    // trunk of 199 blocks, whose canopy's apex is the block at 199 and its
    // top face at 200: `TreeShapes::local_bounds`' upper bound) that its canopy's top
    // lands at y = -100 + 200 = 100 -- comfortably inside the frustum
    // vertically, against the same ~58 boundary.
    let shapes = TreeShapes {
        heights: 199..=199,
        canopy_radius: 3,
        crowns: None,
    };
    assert_eq!(shapes.local_bounds().1.y, 200.0);
    let tree_position = TreePlacement {
        base: [100, -100, 0],
        height: 199,
        morph: 0,
        rise: 0,
        drop: 0,
        boxes: false,
        look: Default::default(),
    };

    let mut arena = TreeArena::new(shapes, cubara_render::anchor::ORIGIN);
    let node = NodeId {
        level: 1,
        pos: [0, 0, 0],
    };
    arena.insert(
        node,
        0,
        [0; 3],
        TreeModel::Oak,
        vec![tree_position],
        node_aabb,
    );

    arena.prepare(&device, &queue, &frustum, &[]);
    assert_eq!(
        drawn(arena.oak_instances()),
        Some(1),
        "the canopy reaches into the frustum even though the node's own \
         ground is well below it -- the culling box must cover both"
    );
}

/// #392's test (a): the same, at the frustum's **side** -- where a turning
/// camera brings a node on screen. The node's own ground lies wholly
/// outside the right-hand plane; a tree standing on it reaches across the
/// plane with its canopy. The box the cull tests must be the node's grown
/// to its trees, or the tree would pop in only once its ground arrives.
#[test]
fn a_canopy_across_the_frustums_side_contributes_though_its_ground_is_outside() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "a_canopy_across_the_frustums_side_contributes_though_its_ground_is_outside",
        );
        return;
    };
    // Level camera at the origin looking down +x, 16:9 with a 60 deg
    // vertical FOV: at depth x the view reaches |z| = x * tan(30 deg) * 16/9,
    // about 103 at x = 100 and 108 at x = 105.
    let frustum = forward_frustum();
    // The ground: z from 130, well past 108 at its deepest.
    let node_aabb = Aabb::new(glam::vec3(95.0, -5.0, 130.0), glam::vec3(105.0, 5.0, 140.0));
    assert!(
        !frustum.intersects_aabb(&node_aabb),
        "the node's own ground must be outside the frustum for this to prove anything"
    );
    // A tree at its near edge whose canopy reaches 40 blocks to every side:
    // to z = 90, well inside 103.
    let shapes = TreeShapes {
        heights: 5..=5,
        canopy_radius: 40,
        crowns: None,
    };
    assert_eq!(shapes.local_bounds().0.z, -40.0);
    let mut arena = TreeArena::new(shapes, cubara_render::anchor::ORIGIN);
    arena.insert(
        NodeId {
            level: 1,
            pos: [0, 0, 0],
        },
        0,
        [0; 3],
        TreeModel::Oak,
        vec![tree([100, 0, 130])],
        node_aabb,
    );
    arena.prepare(&device, &queue, &frustum, &[]);
    assert_eq!(
        drawn(arena.oak_instances()),
        Some(1),
        "the canopy crosses the frustum's side though the node's ground is \
         outside it -- the cull must test the box grown to the trees"
    );
}

/// A row of nodes ahead of the camera at `x = 100 + 20 i`, node `i` with
/// `i + 1` trees of mixed heights: their instance counts are all different,
/// so a list missing any one node has a count no other set has. Returns how
/// many trees that is.
fn a_row(arena: &mut TreeArena, nodes: i32, model: TreeModel) -> u32 {
    let mut trees = 0;
    for i in 0..nodes {
        let x = 100 + 20 * i;
        arena.insert(
            NodeId {
                level: 1,
                pos: [i, 0, 0],
            },
            i as u32,
            [x, 0, 0],
            model,
            (0..=i)
                .map(|t| TreePlacement {
                    base: [x + t, 0, 0],
                    height: 4 + t % 3,
                    morph: 0,
                    rise: 0,
                    drop: 0,
                    boxes: false,
                    look: Default::default(),
                })
                .collect(),
            Aabb::new(glam::vec3(0.0, -5.0, -5.0), glam::vec3(10.0, 5.0, 5.0)),
        );
        trees += i as u32 + 1;
    }
    trees
}

/// What the last `prepare` did, as counts: nodes tested, contributing,
/// lists written, instances written.
fn counts(arena: &TreeArena) -> (u32, u32, u32, u32) {
    let w = arena.last_work();
    (w.tested, w.contributing, w.rebuilt, w.instances)
}

/// #392's test (c): **every contributing node's instances are in the list**
/// -- the count over all heights is the sum of the nodes' in view, and each
/// height's range holds that height's. A list written from all but one of
/// the nodes (a node dropped in the cull, in the layout or in the copy) has
/// a different count.
#[test]
fn every_contributing_nodes_instances_are_listed_per_height() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "every_contributing_nodes_instances_are_listed_per_height",
        );
        return;
    };
    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    let trees = a_row(&mut arena, 7, TreeModel::Oak);
    assert_eq!(trees, 28);
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    let (_, ranges) = arena.oak_instances().expect("seven nodes ahead");
    // Node i has trees t = 0..=i of height 4 + t % 3: 12 of the first
    // height, 9 of the second and 7 of the third.
    assert_eq!(
        ranges,
        [0..12, 12..21, 21..28],
        "each height's model draws its own instances, one height after the other"
    );
    assert_eq!(counts(&arena), (7, 7, 1, 28));
}

/// **A frame whose contributing nodes did not change writes nothing**
/// (#392: the work behind the CPU budget, asserted as a count and not as a
/// time). The frustum test still runs over every node -- the camera can
/// move -- but no list is laid out and no instance copied, also when the
/// camera moved and still sees the same nodes. A changed set writes the
/// one model's list that changed, once.
#[test]
fn a_frame_with_the_same_contributing_nodes_writes_no_instances() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "a_frame_with_the_same_contributing_nodes_writes_no_instances",
        );
        return;
    };
    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    a_row(&mut arena, 7, TreeModel::Oak);
    assert_eq!(counts(&arena), (0, 0, 0, 0), "before the first prepare");
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        counts(&arena),
        (7, 7, 1, 28),
        "the first frame writes the list"
    );
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        counts(&arena),
        (7, 7, 0, 0),
        "the same frame again writes nothing"
    );
    // A camera that turned a little and still sees all seven.
    let turned = Frustum::from_view_proj(CameraUniform::look_view_proj(
        16.0 / 9.0,
        glam::Vec3::ZERO,
        glam::vec3(1.0, 0.0, 0.05),
    ));
    arena.prepare(&device, &queue, &turned, &[]);
    assert_eq!(
        counts(&arena),
        (7, 7, 0, 0),
        "the same nodes from a turned camera"
    );
    assert_eq!(drawn(arena.oak_instances()), Some(28));
    // A node the camera does not see changes nothing either.
    arena.insert(
        NodeId {
            level: 1,
            pos: [-9, 0, 0],
        },
        9,
        [-500, 0, 0],
        TreeModel::Oak,
        vec![tree([-500, 0, 0])],
        Aabb::new(glam::vec3(0.0, -5.0, -5.0), glam::vec3(10.0, 5.0, 5.0)),
    );
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        counts(&arena),
        (8, 7, 0, 0),
        "a node behind the camera arrived"
    );
    // One node of the seven leaves: the list is written again, once.
    arena.remove(NodeId {
        level: 1,
        pos: [6, 0, 0],
    });
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        counts(&arena),
        (7, 6, 1, 21),
        "the node with seven trees left"
    );
    assert_eq!(drawn(arena.oak_instances()), Some(21));
}

/// **A contributing node replaced under the same id is listed as it is
/// now.** The list is skipped when the contributing *ids* are last
/// frame's; a node meshed again keeps its id, with other trees or -- after
/// a remove and an insert -- another slot in the origins buffer, which
/// every one of its instances carries. Comparing ids alone would go on
/// drawing what it was.
#[test]
fn a_contributing_node_replaced_under_its_id_is_listed_again() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "a_contributing_node_replaced_under_its_id_is_listed_again",
        );
        return;
    };
    // Both models: each has its own list and its own `touch`.
    for model in [TreeModel::Oak, TreeModel::Silhouette] {
        let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
        let of = |arena: &TreeArena| match model {
            TreeModel::Oak => drawn(arena.oak_instances()),
            TreeModel::Silhouette => drawn(arena.silhouette_instances()),
        };
        let node = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        let aabb = Aabb::new(glam::vec3(90.0, -5.0, -5.0), glam::vec3(110.0, 5.0, 5.0));
        arena.insert(node, 0, [0; 3], model, vec![tree([100, 0, 0])], aabb);
        arena.prepare(&device, &queue, &forward_frustum(), &[]);
        assert_eq!(of(&arena), Some(1), "{model:?}");

        // Replaced in place, with a second tree.
        arena.insert(
            node,
            0,
            [0; 3],
            model,
            vec![tree([100, 0, 0]), tree([104, 0, 0])],
            aabb,
        );
        arena.prepare(&device, &queue, &forward_frustum(), &[]);
        assert_eq!(
            of(&arena),
            Some(2),
            "{model:?}: the node was replaced under its id: its new trees are what is drawn"
        );
        // The write cleared the mark: nothing changed since, nothing written.
        arena.prepare(&device, &queue, &forward_frustum(), &[]);
        assert_eq!(
            counts(&arena),
            (1, 1, 0, 0),
            "{model:?}: a list written once is not written again while nothing changes"
        );

        // Removed and inserted again between two frames, in another slot:
        // the same count, so it is the work that shows the list was written.
        arena.remove(node);
        arena.insert(
            node,
            5,
            [0; 3],
            model,
            vec![tree([100, 0, 0]), tree([104, 0, 0])],
            aabb,
        );
        arena.prepare(&device, &queue, &forward_frustum(), &[]);
        assert_eq!(
            counts(&arena),
            (1, 1, 1, 2),
            "{model:?}: its instances carry another slot now: the list must be written again"
        );
        arena.prepare(&device, &queue, &forward_frustum(), &[]);
        assert_eq!(counts(&arena), (1, 1, 0, 0), "{model:?}: and only once");
    }
}

/// **A cleared arena draws nothing**, on the very next frame: the world was
/// replaced (`Renderer::clear_nodes`) and the buffers hold the old one's
/// trees, relative to slots that are another node's now. An empty list
/// compared with an emptied memory must not read as "nothing changed".
#[test]
fn a_cleared_arena_draws_no_trees() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu("a_cleared_arena_draws_no_trees");
        return;
    };
    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    a_row(&mut arena, 3, TreeModel::Silhouette);
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(drawn(arena.silhouette_instances()), Some(6));
    arena.clear();
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        drawn(arena.silhouette_instances()),
        None,
        "the old world's trees are still drawn after the arena was cleared"
    );
    // The stale mark went with that write: a further frame writes nothing.
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    assert_eq!(
        counts(&arena),
        (0, 0, 0, 0),
        "a cleared arena is written again on every frame"
    );
}

/// The first `count` instances of `buffer`, read back from the GPU.
fn read_back(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    count: u32,
) -> Vec<TreeInstance> {
    let size = count as u64 * std::mem::size_of::<TreeInstance>() as u64;
    let back = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tree-instances-readback"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("tree-instances-readback"),
    });
    encoder.copy_buffer_to_buffer(buffer, 0, &back, 0, size);
    queue.submit(std::iter::once(encoder.finish()));
    let slice = back.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let data = slice.get_mapped_range().expect("read back mapped range");
    let out = bytemuck::pod_collect_to_vec(&data);
    drop(data);
    back.unmap();
    out
}

/// **The buffer the models draw from holds the list, instance for
/// instance** -- the half `trees.rs`'s own pinning test cannot see: it
/// reads the list through the same layout and copy, into a `Vec`; this
/// reads what `prepare` handed the queue, back from the GPU. Per trunk
/// height, the nodes in view in `NodeId` order, each node's trees of that
/// height in the order given, relative to their node and carrying its slot
/// -- and again after the list shrinks, where a write that left the old
/// tail in place would still read right up to the new count.
#[test]
fn the_buffer_holds_every_instance_of_the_list_in_order() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu(
            "the_buffer_holds_every_instance_of_the_list_in_order",
        );
        return;
    };
    let mut arena = TreeArena::new(oak_shapes(), cubara_render::anchor::ORIGIN);
    a_row(&mut arena, 7, TreeModel::Oak);
    // What `a_row` gave it, laid out by the rule: node i stands at
    // x = 100 + 20 i in slot i, its tree t at x + t with height 4 + t % 3.
    let expected = |nodes: &[i32]| -> Vec<TreeInstance> {
        let mut out = Vec::new();
        for h in 0..3 {
            for &i in nodes {
                for t in (0..=i).filter(|t| t % 3 == h) {
                    out.push(TreeInstance::new([t as f32, 0.0, 0.0], i as u32, 1, 0));
                }
            }
        }
        out
    };
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    let (buffer, _) = arena.oak_instances().expect("seven nodes ahead");
    assert_eq!(
        read_back(&device, &queue, buffer, 28),
        expected(&[0, 1, 2, 3, 4, 5, 6])
    );

    // A node from the middle leaves: every instance behind it moves up.
    arena.remove(NodeId {
        level: 1,
        pos: [3, 0, 0],
    });
    arena.prepare(&device, &queue, &forward_frustum(), &[]);
    let (buffer, ranges) = arena.oak_instances().expect("six nodes ahead");
    assert_eq!(ranges, [0..10, 10..18, 18..24]);
    assert_eq!(
        read_back(&device, &queue, buffer, 24),
        expected(&[0, 1, 2, 4, 5, 6])
    );
}
