//! **A detail swap slides** (issue #380, R6), through the window's own
//! renderer with no window: one synthetic swap, each frame handed a fixed
//! 1/60 s (#380 amendment D: "the same fixed 1/60 s", never shorter, never
//! changed to pass).
//!
//! - `a_one_block_step_slides_instead_of_popping`: the CI test of the
//!   mechanism. A slab replaced by one a block higher, against the sky: at
//!   once, its new edge flips a band of pixels from sky to land on one
//!   frame; sliding, no frame flips more than a quarter of that -- and no
//!   frame shows nothing where the frame before the swap and the frame after
//!   it both show land (decision 5: no hole on any frame).
//! - `a_held_node_below_full_height_shows_the_sky_through_its_seam`: the
//!   lead's amendment of 2026-12-01 to decision 2, on the GPU. A swap beside
//!   a node that does not slide, seen along the ground from close by: held
//!   0.01 below full height (the issue's bias), the old node opens a slit at
//!   the seam and the sky shows through it; held at full height
//!   ([`cubara_render::HOLD_BIAS`], 0), nothing does.
//! - `an_on_time_swap_shows_nothing_while_it_slides`: #380 amendment H. A
//!   swap that happens where the morph puts it trades two copies of one
//!   ground; sliding, it draws them together with one of them lifted, their
//!   walls in one plane and their textures a lift apart. A node below its
//!   place loses every depth tie (`mesh.wgsl`), so no frame of the slide
//!   differs from the settled one by a single byte.

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

use std::time::Duration;

use cubara_render::{
    ArenaCapacity, CameraPose, Hud, Leaving, MeshedNode, NodeId, RenderWork, Renderer, TreeModel,
};
use cubara_voxel::{build_mesh_bounded_occluded, BlockId, Chunk, MeshContext};

/// 1/60 s, the flights' display rate.
const FRAME: Duration = Duration::from_nanos(16_666_667);

const NOTHING: wgpu::Color = wgpu::Color {
    r: 1.0,
    g: 0.0,
    b: 1.0,
    a: 1.0,
};

fn shows_nothing(p: &[u8]) -> bool {
    p[0] >= 250 && p[1] <= 5 && p[2] >= 250
}

fn id(n: i32) -> NodeId {
    NodeId {
        level: 1,
        pos: [n, 0, 0],
    }
}

/// A 16-block slab of stone whose top block is row `top - 1`, at `origin`,
/// standing in ground that is `ground` blocks high around it: beside it,
/// solid below `ground` and air from there up; under it, solid. So it
/// draws its top, and walls only where it stands above the ground beside
/// it -- two slabs of one height side by side draw no wall between them, as
/// two nodes over the same ground do.
fn slab(
    assets: &cubara_render::MeshAssets,
    n: i32,
    origin: [i32; 3],
    (top, ground): (usize, usize),
    rise: f32,
) -> MeshedNode {
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let ctx = MeshContext {
        registry: &assets.registry,
        layer_of: &layer_of,
    };
    let chunk = Chunk::from_fn(|_, y, _| {
        if y < top {
            BlockId::STONE
        } else {
            BlockId::AIR
        }
    });
    let (mesh, local_aabb) = build_mesh_bounded_occluded(
        &chunk,
        &ctx,
        1.0,
        |_, y, _| y < 0 || y < ground as i32,
        |_, _, _| true,
    )
    .expect("a slab has a top");
    MeshedNode {
        id: id(n),
        origin,
        scale: 1.0,
        mesh,
        late_cover: cubara_voxel::LateCover::default(),
        local_aabb,
        trees: Vec::new(),
        tree_model: TreeModel::Oak,
        rise,
        water: None,
    }
}

/// Every frame of `frames` as a PNG in `CUBARA_SWAP_FRAMES`, if set.
fn dump(name: &str, frames: &[Vec<u8>], (w, h): (u32, u32)) {
    let Ok(dir) = std::env::var("CUBARA_SWAP_FRAMES") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).expect("the frames' directory");
    for (i, f) in frames.iter().enumerate() {
        image::save_buffer(
            dir.join(format!("{name}-{i:02}.png")),
            f,
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )
        .expect("a frame written");
    }
}

fn draw(renderer: &mut Renderer, camera: CameraPose) -> Vec<u8> {
    renderer.advance_fades(FRAME);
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
        0.0,
    );
    renderer
        .read_frame()
        .expect("an offscreen renderer reads its frame back")
        .pixels
}

fn offscreen(
    width: u32,
    height: u32,
    camera: CameraPose,
    test: &str,
) -> Option<(Renderer, cubara_render::MeshAssets)> {
    let made = Renderer::offscreen(width, height, camera, ArenaCapacity::FLOOR);
    if made.is_none() {
        cubara_render::headless::skip_or_require_gpu(test);
    }
    let (mut renderer, assets) = made?;
    renderer.set_clear_color(NOTHING);
    Some((renderer, assets))
}

/// Pixels that go between land and nothing from `a` to `b`.
fn flips(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| shows_nothing(&p[..]) != shows_nothing(&q[..]))
        .count()
}

/// Pixels of `frame` that show nothing where `before` and `after` both
/// show land: what the swap let through.
fn see_through(frame: &[u8], before: &[u8], after: &[u8]) -> usize {
    let px = |f: &[u8]| f.as_chunks::<4>().0.to_vec();
    let (f, b, a) = (px(frame), px(before), px(after));
    (0..f.len())
        .filter(|&i| {
            shows_nothing(&f[i][..]) && !shows_nothing(&b[i][..]) && !shows_nothing(&a[i][..])
        })
        .count()
}

/// One swap of `old` for `new`, each frame [`FRAME`] on, until nothing is
/// queued or sliding: every frame drawn, the first before the swap and the
/// last settled after it.
fn swap_frames(
    renderer: &mut Renderer,
    camera: CameraPose,
    old: NodeId,
    sink: f32,
    new: MeshedNode,
) -> Vec<Vec<u8>> {
    let mut frames = vec![draw(renderer, camera)];
    renderer.apply_node_updates([Leaving { id: old, sink }], [new]);
    for _ in 0..120 {
        frames.push(draw(renderer, camera));
        if renderer.uploads_pending() == 0 && renderer.fades_pending() == 0 {
            frames.push(draw(renderer, camera));
            return frames;
        }
    }
    panic!("the swap never settled");
}

#[test]
fn a_one_block_step_slides_instead_of_popping() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 12.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.12, 0.0),
    };
    let mut most = Vec::new();
    for fade in [Duration::ZERO, cubara_render::FADE] {
        let Some((mut renderer, assets)) = offscreen(
            512,
            384,
            camera,
            "a_one_block_step_slides_instead_of_popping",
        ) else {
            return;
        };
        renderer.set_swap_fade(fade);
        // The ground in front, which does not slide, and the node the
        // swap replaces; beyond it, the sky.
        renderer.apply_node_updates(
            [],
            [
                slab(&assets, 7, [-16, 0, 0], (8, 8), 0.0),
                slab(&assets, 0, [0, 0, 0], (8, 8), 0.0),
            ],
        );
        draw(&mut renderer, camera);
        let frames = swap_frames(
            &mut renderer,
            camera,
            id(0),
            1.0,
            slab(&assets, 1, [0, 0, 0], (9, 8), 1.0),
        );
        dump(&format!("step-{}ms", fade.as_millis()), &frames, (512, 384));
        let (before, after) = (&frames[0], frames.last().unwrap());
        let worst = frames
            .windows(2)
            .map(|p| flips(&p[0], &p[1]))
            .max()
            .unwrap();
        let total = flips(before, after);
        for (i, f) in frames.iter().enumerate() {
            assert_eq!(
                see_through(f, before, after),
                0,
                "fade {fade:?}, frame {i}: the swap showed nothing where land was before and after"
            );
        }
        println!(
            "fade {fade:?}: {total} pixels flip in all, at most {worst} in one frame, {} frames",
            frames.len()
        );
        assert!(
            total > 1000,
            "the step is too small to measure: {total} pixels"
        );
        most.push(worst);
    }
    let (at_once, sliding) = (most[0], most[1]);
    assert!(
        sliding * 4 <= at_once,
        "the slide moved {sliding} pixels in one frame, the swap at once {at_once}: not 4x less"
    );
}

#[test]
fn a_held_node_below_full_height_shows_the_sky_through_its_seam() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    // Along the ground toward the seam at x = 16, a block from it and two
    // hundredths of a block over it: the slit is a hundredth of a block
    // tall, about four pixel rows here, and the view's middle row meets the
    // seam inside it.
    let camera = CameraPose {
        eye: glam::DVec3::new(15.0, 8.02, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.025, 0.0),
    };
    let mut worst = Vec::new();
    for bias in [0.01, cubara_render::HOLD_BIAS] {
        let Some((mut renderer, assets)) = offscreen(
            512,
            384,
            camera,
            "a_held_node_below_full_height_shows_the_sky_through_its_seam",
        ) else {
            return;
        };
        renderer.set_swap_fade(cubara_render::FADE);
        renderer.set_hold_bias(bias);
        // The neighbour that does not slide, and the node the swap replaces.
        renderer.apply_node_updates(
            [],
            [
                slab(&assets, 9, [16, 0, 0], (8, 8), 0.0),
                slab(&assets, 0, [0, 0, 0], (8, 8), 0.0),
            ],
        );
        draw(&mut renderer, camera);
        // The same ground again, a level finer: coplanar once risen.
        let frames = swap_frames(
            &mut renderer,
            camera,
            id(0),
            1.0,
            slab(&assets, 1, [0, 0, 0], (8, 8), 1.0),
        );
        dump(&format!("seam-bias{bias}"), &frames, (512, 384));
        let (before, after) = (&frames[0], frames.last().unwrap());
        assert_eq!(
            flips(before, after),
            0,
            "the swap changed the settled frame"
        );
        let most = frames
            .iter()
            .map(|f| see_through(f, before, after))
            .max()
            .unwrap();
        println!("hold bias {bias}: at most {most} pixels of sky through the seam in a frame");
        worst.push(most);
    }
    assert!(
        worst[0] > 0,
        "the issue's 0.01 opened no slit here: the camera does not see the seam"
    );
    assert_eq!(
        worst[1], 0,
        "a node held at full height let the sky through"
    );
}

/// `node`, its id moved to `level`: the arena draws in `NodeId` order,
/// level first (#81).
fn at_level(node: MeshedNode, level: u32) -> MeshedNode {
    MeshedNode {
        id: NodeId { level, ..node.id },
        ..node
    }
}

#[test]
fn an_on_time_swap_shows_nothing_while_it_slides() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    // A slab standing a block above the ground in front of it, its wall
    // toward the camera about ten blocks off: a block of wall is some 30
    // pixel rows here, two to a texel, so a texture moved by any part of a
    // block changes pixels.
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 11.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.25, 0.0),
    };
    let Some((mut renderer, assets)) = offscreen(
        512,
        384,
        camera,
        "an_on_time_swap_shows_nothing_while_it_slides",
    ) else {
        return;
    };
    renderer.set_swap_fade(cubara_render::FADE);
    // The ground in front, which does not slide, and the node the swap
    // replaces.
    renderer.apply_node_updates(
        [],
        [
            slab(&assets, 7, [-16, 0, 0], (8, 8), 0.0),
            slab(&assets, 0, [0, 0, 0], (9, 8), 0.0),
        ],
    );
    draw(&mut renderer, camera);
    // The same ground again, as an on-time swap trades it: the morph has
    // made the two levels draw one surface. The arrival is a level finer
    // and so drawn first, as a split's children are -- `Greater` keeps the
    // first of two equal depths, so a cover drawn first would hide a
    // flicker this test is here to see.
    let arrival = at_level(slab(&assets, 0, [0, 0, 0], (9, 8), 1.0), 0);
    assert!(
        arrival.id < id(0),
        "the arrival must be drawn before the node it replaces"
    );
    // It lands three frames before the node it replaces is let go, as a
    // split's first child lands before its last: its rise ends while the
    // old node still holds, and the two stand coplanar at their places
    // until the hold ends.
    let mut frames = vec![draw(&mut renderer, camera)];
    let mut work = Vec::new();
    renderer.apply_node_updates([], [arrival]);
    for i in 0..120 {
        if i == 3 {
            renderer.apply_node_updates(
                [Leaving {
                    id: id(0),
                    sink: 1.0,
                }],
                [],
            );
        }
        frames.push(draw(&mut renderer, camera));
        work.push(renderer.last_work());
        if i >= 3 && renderer.uploads_pending() == 0 && renderer.fades_pending() == 0 {
            break;
        }
    }
    frames.push(draw(&mut renderer, camera));
    dump("on-time", &frames, (512, 384));
    // It slid: one node in, its rise ended, the old node's hold ended, and
    // the old node left -- once each, on four frames in that order.
    let count = |f: fn(&RenderWork) -> u32| work.iter().map(f).sum::<u32>();
    let when = |f: fn(&RenderWork) -> u32| work.iter().position(|w| f(w) > 0);
    assert_eq!(
        (
            count(|w| w.uploaded_nodes),
            count(|w| w.rises_ended),
            count(|w| w.holds_ended),
            count(|w| w.dropped_nodes),
        ),
        (1, 1, 1, 1),
        "one arrival, one rise ended, one hold ended, one node gone"
    );
    let order = [
        when(|w| w.uploaded_nodes),
        when(|w| w.rises_ended),
        when(|w| w.holds_ended),
        when(|w| w.dropped_nodes),
    ];
    assert!(
        order.windows(2).all(|p| p[0] < p[1]),
        "arrival, rise ended, hold ended, gone: frames {order:?}"
    );
    let settled = frames.last().unwrap();
    let differing: Vec<(usize, usize)> = frames
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let px = f
                .as_chunks::<4>()
                .0
                .iter()
                .zip(settled.as_chunks::<4>().0)
                .filter(|(p, q)| p != q)
                .count();
            (i, px)
        })
        .filter(|&(_, px)| px > 0)
        .collect();
    assert!(
        differing.is_empty(),
        "frames of the slide that differ from the settled one (frame, pixels): {differing:?}"
    );
}
