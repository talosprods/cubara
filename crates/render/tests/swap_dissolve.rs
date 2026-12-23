//! **A detail swap dissolves** (issue #492's A/B, `--transition dither`),
//! through the window's own renderer with no window: one synthetic swap,
//! each frame handed a fixed 1/60 s.
//!
//! - `a_dissolving_swap_shows_no_sky_where_either_level_has_land`: the
//!   owner's see-through rule on the GPU. A node replaced by one whose top
//!   is higher in places and lower in others, against the sky: on no frame
//!   of the fade does a pixel show nothing where the frame before the swap
//!   *or* the finished frame has land -- and the change is spread over the
//!   fade instead of landing on one frame.
//! - `the_gpu_picks_the_pixels_the_cpu_twin_picks`: `dissolve.wgsl`'s mask
//!   against `cubara_render::dissolve`. Stone replaced by planks at one
//!   height, seen from above: on every frame of the fade each pixel shows
//!   the planks exactly where the CPU's matrix picks the incoming node at
//!   the cover the frame was drawn with, and the stone everywhere else --
//!   so the two masks are complementary on the GPU, pixel for pixel. In
//!   fog, set after the dissolve's pipeline was built: a dissolving node is
//!   lit and fogged as the frame's own pipeline does it.
//! - `a_node_picked_nowhere_still_covers_what_is_behind_it_only_against_the_sky`:
//!   the push back. A node all the way out but still held shows in front of
//!   the sky and behind land.
//! - `the_outline_is_drawn_at_its_own_depth_while_a_swap_dissolves`: the
//!   backstop's viewport is put back. What the pass draws after it -- the
//!   selected block's outline, other players -- is in front of the land it
//!   is in front of.

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

use std::time::Duration;

use cubara_render::dissolve::{picked, threshold};
use cubara_render::{
    ArenaCapacity, CameraPose, Hud, Leaving, MeshedNode, NodeId, Renderer, Transition, TreeModel,
    DITHER_FADE,
};
use cubara_voxel::{build_mesh_bounded_occluded, BlockId, Chunk, MeshContext};

/// 1/60 s, the flights' display rate.
const FRAME: Duration = Duration::from_nanos(16_666_667);
const SIZE: (u32, u32) = (512, 384);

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

/// A 16 x 16 column node of `block` at `origin` whose column `(x, z)` is
/// `top(x, z)` blocks high, standing in ground `ground` blocks high around
/// it (solid beside it below that, and under it).
fn hill(
    assets: &cubara_render::MeshAssets,
    n: i32,
    origin: [i32; 3],
    block: BlockId,
    top: impl Fn(usize, usize) -> usize,
    ground: i32,
    rise: f32,
) -> MeshedNode {
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let ctx = MeshContext {
        registry: &assets.registry,
        layer_of: &layer_of,
    };
    let chunk = Chunk::from_fn(|x, y, z| if y < top(x, z) { block } else { BlockId::AIR });
    let (mesh, local_aabb) =
        build_mesh_bounded_occluded(&chunk, &ctx, 1.0, |_, y, _| y < ground, |_, _, _| true)
            .expect("a hill has a top");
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
fn dump(name: &str, frames: &[Vec<u8>]) {
    let Ok(dir) = std::env::var("CUBARA_SWAP_FRAMES") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).expect("the frames' directory");
    for (i, f) in frames.iter().enumerate() {
        image::save_buffer(
            dir.join(format!("{name}-{i:02}.png")),
            f,
            SIZE.0,
            SIZE.1,
            image::ExtendedColorType::Rgba8,
        )
        .expect("a frame written");
    }
}

fn draw(renderer: &mut Renderer, camera: CameraPose) -> Vec<u8> {
    draw_within(renderer, camera, 0.0)
}

/// A frame with the fog of a render radius of `radius` blocks (0: none).
fn draw_within(renderer: &mut Renderer, camera: CameraPose, radius: f32) -> Vec<u8> {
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
        radius,
    );
    renderer
        .read_frame()
        .expect("an offscreen renderer reads its frame back")
        .pixels
}

/// A renderer that dissolves its swaps over `fade`, or -- `None` -- swaps
/// them at once, as the game does with its slide off.
fn offscreen(
    camera: CameraPose,
    fade: Option<Duration>,
    test: &str,
) -> Option<(Renderer, cubara_render::MeshAssets)> {
    let made = Renderer::offscreen(SIZE.0, SIZE.1, camera, ArenaCapacity::FLOOR);
    if made.is_none() {
        cubara_render::headless::skip_or_require_gpu(test);
    }
    let (mut renderer, assets) = made?;
    renderer.set_clear_color(NOTHING);
    if let Some(fade) = fade {
        renderer.set_transition(Transition::Dither);
        renderer.set_swap_fade(fade);
    }
    Some((renderer, assets))
}

fn pixels(frame: &[u8]) -> &[[u8; 4]] {
    frame.as_chunks::<4>().0
}

/// Pixels that differ between `a` and `b` by more than a rounding step.
fn changed(a: &[u8], b: &[u8]) -> usize {
    pixels(a)
        .iter()
        .zip(pixels(b))
        .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 2))
        .count()
}

/// One swap of `old` for `new`, each frame [`FRAME`] on, until nothing is
/// queued or dissolving: every frame drawn, the first before the swap and
/// the last settled after it; with each frame, how many of its draws were
/// dissolving nodes'.
fn swap_frames(
    renderer: &mut Renderer,
    camera: CameraPose,
    old: NodeId,
    new: MeshedNode,
) -> (Vec<Vec<u8>>, Vec<u32>) {
    let mut frames = vec![draw(renderer, camera)];
    let mut dissolving = vec![renderer.dissolving_draws()];
    renderer.apply_node_updates([Leaving { id: old, sink: 1.0 }], [new]);
    for _ in 0..120 {
        frames.push(draw(renderer, camera));
        dissolving.push(renderer.dissolving_draws());
        if renderer.uploads_pending() == 0 && renderer.fades_pending() == 0 {
            frames.push(draw(renderer, camera));
            dissolving.push(renderer.dissolving_draws());
            return (frames, dissolving);
        }
    }
    panic!("the swap never settled");
}

/// The old level: flat, 10 high. The new: 9 to 11 high in 2 x 2 steps, so
/// its skyline is above the old one's in places and below it in others.
fn old_top(_: usize, _: usize) -> usize {
    10
}

fn new_top(x: usize, z: usize) -> usize {
    9 + (x / 2 + z / 2) % 3
}

#[test]
fn a_dissolving_swap_shows_no_sky_where_either_level_has_land() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "a_dissolving_swap_shows_no_sky_where_either_level_has_land";
    // Low over the ground toward the node, so its far edge is a skyline.
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 14.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.2, 0.05),
    };
    let mut worst_frame = Vec::new();
    for fade in [None, Some(DITHER_FADE)] {
        let Some((mut renderer, assets)) = offscreen(camera, fade, TEST) else {
            return;
        };
        renderer.apply_node_updates(
            [],
            [
                // The ground in front, which is not swapped; beyond the
                // swapped node, the sky.
                hill(&assets, 7, [-16, 0, 0], BlockId::STONE, |_, _| 8, 8, 0.0),
                hill(&assets, 0, [0, 0, 0], BlockId::STONE, old_top, 8, 0.0),
            ],
        );
        draw(&mut renderer, camera);
        let (frames, dissolving) = swap_frames(
            &mut renderer,
            camera,
            id(0),
            hill(&assets, 1, [0, 0, 0], BlockId::STONE, new_top, 8, 1.0),
        );
        dump(&format!("dissolve-{}", fade.is_some()), &frames);
        let (before, after) = (&frames[0], frames.last().unwrap());
        let land = |f: &[u8]| pixels(f).iter().filter(|p| !shows_nothing(&p[..])).count();
        let only_old = pixels(before)
            .iter()
            .zip(pixels(after))
            .filter(|(b, a)| !shows_nothing(&b[..]) && shows_nothing(&a[..]))
            .count();
        let only_new = pixels(before)
            .iter()
            .zip(pixels(after))
            .filter(|(b, a)| shows_nothing(&b[..]) && !shows_nothing(&a[..]))
            .count();
        assert!(
            only_old > 50 && only_new > 50,
            "the two skylines do not differ both ways: {only_old} px only the old level's, \
             {only_new} px only the new one's"
        );
        // The rule, on every frame from the swap on: land wherever either
        // level has land.
        for (i, f) in frames.iter().enumerate().skip(1) {
            let sky = pixels(f)
                .iter()
                .zip(pixels(before).iter().zip(pixels(after)))
                .filter(|(p, (b, a))| {
                    shows_nothing(&p[..]) && (!shows_nothing(&b[..]) || !shows_nothing(&a[..]))
                })
                .count();
            // The last two frames are the finished one: the old level's
            // own skyline has left with it.
            let finished = i + 2 >= frames.len();
            assert_eq!(
                sky,
                if finished { only_old } else { 0 },
                "fade {fade:?}, frame {i} of {}: {sky} px show the sky where the old or the \
                 new level has land",
                frames.len()
            );
        }
        let total = changed(before, after);
        let worst = frames
            .windows(2)
            .map(|p| changed(&p[0], &p[1]))
            .max()
            .unwrap();
        println!(
            "fade {fade:?}: {} frames, {total} px change in all, at most {worst} in one frame; \
             land {} -> {} px ({only_old} only the old level's, {only_new} only the new one's)",
            frames.len(),
            land(before),
            land(after),
        );
        assert!(total > 5000, "the swap is too small to measure: {total} px");
        match fade {
            None => {
                assert!(dissolving.iter().all(|&d| d == 0), "{dissolving:?}");
                assert!(frames.len() <= 4, "a swap at once took {}", frames.len());
            }
            Some(fade) => {
                // Held and drawn, both nodes, for the whole fade...
                let held = dissolving.iter().filter(|&&d| d > 0).count();
                let whole = (fade.as_secs_f64() / FRAME.as_secs_f64()) as usize;
                assert!(
                    (whole - 1..=whole + 1).contains(&held),
                    "both nodes were drawn dissolving on {held} frames, the fade is {whole}"
                );
                // ...and through the frame's own pipeline before and after.
                assert_eq!(dissolving[0], 0);
                assert_eq!(*dissolving.last().unwrap(), 0);
            }
        }
        worst_frame.push(worst);
    }
    let (at_once, dissolved) = (worst_frame[0], worst_frame[1]);
    assert!(
        dissolved * 4 <= at_once,
        "the dissolve changed {dissolved} px in one frame, the swap at once {at_once}: not 4x less"
    );
}

#[test]
fn the_gpu_picks_the_pixels_the_cpu_twin_picks() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "the_gpu_picks_the_pixels_the_cpu_twin_picks";
    // From above, onto the top both levels share.
    let camera = CameraPose {
        eye: glam::DVec3::new(8.0, 30.0, 8.0),
        look_dir: glam::Vec3::new(0.02, -1.0, 0.01),
    };
    let Some((mut renderer, assets)) = offscreen(camera, Some(DITHER_FADE), TEST) else {
        return;
    };
    let planks = assets
        .registry
        .id_of("cubara:plank")
        .expect("the registry has planks");
    renderer.apply_node_updates(
        [],
        [hill(
            &assets,
            0,
            [0, 0, 0],
            BlockId::STONE,
            |_, _| 10,
            10,
            0.0,
        )],
    );
    // Fog from 18 blocks to 30, the top 20 below the eye: both pipelines
    // are rebuilt for it, and the frame's corners are deep in it.
    let draw = |renderer: &mut Renderer, camera| draw_within(renderer, camera, 94.0);
    let before = draw(&mut renderer, camera);
    renderer.apply_node_updates(
        [Leaving {
            id: id(0),
            sink: 1.0,
        }],
        [hill(&assets, 1, [0, 0, 0], planks, |_, _| 10, 10, 1.0)],
    );
    // Every frame of the fade, with the covers it was drawn with.
    let mut fade = Vec::new();
    loop {
        let frame = draw(&mut renderer, camera);
        if renderer.fades_pending() == 0 {
            break;
        }
        fade.push((frame, renderer.cover_of(id(1)), renderer.cover_of(id(0))));
        assert!(fade.len() < 60, "the swap never settled");
    }
    let after = draw(&mut renderer, camera);
    dump(
        "mask",
        &fade.iter().map(|(f, ..)| f.clone()).collect::<Vec<_>>(),
    );
    // The pixels that tell the two levels apart: stone before, planks
    // after, and far from each other in colour.
    let apart = |i: usize| {
        let (b, a) = (pixels(&before)[i], pixels(&after)[i]);
        (0..3).map(|c| b[c].abs_diff(a[c]) as u32).sum::<u32>() > 60
    };
    let told: Vec<usize> = (0..pixels(&before).len()).filter(|&i| apart(i)).collect();
    assert!(
        told.len() > 20_000,
        "only {} px tell stone from planks",
        told.len()
    );
    assert!(fade.len() >= 20, "the fade took {} frames", fade.len());
    let mut shares = Vec::new();
    for (n, (frame, new, old)) in fade.iter().enumerate() {
        assert_eq!(new[1], 0.0);
        assert_eq!(
            (new[0], old[0]),
            (old[1], 1.0),
            "frame {n}: the covers are out of step"
        );
        let (mut wrong, mut planks_px) = (0, 0);
        for &i in &told {
            let (x, y) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
            let expect_new = picked(*new, threshold(x, y));
            assert_ne!(expect_new, picked(*old, threshold(x, y)));
            let p = pixels(frame)[i];
            let near = |q: [u8; 4]| (0..3).map(|c| p[c].abs_diff(q[c]) as u32).sum::<u32>();
            let shows_new = near(pixels(&after)[i]) < near(pixels(&before)[i]);
            // And it is one of the two, within a rounding step (0 on the
            // machine this was written on): the dissolve's pipeline lights
            // and fogs as the frame's own does.
            let exact = near(pixels(&after)[i]).min(near(pixels(&before)[i])) <= 3;
            wrong += usize::from(shows_new != expect_new || !exact);
            planks_px += usize::from(shows_new);
        }
        assert_eq!(
            wrong,
            0,
            "frame {n}, cover {new:?}: {wrong} of {} px do not show the level the CPU's \
             matrix picks",
            told.len()
        );
        shares.push(planks_px as f32 / told.len() as f32);
    }
    println!("the planks' share of the pixels, frame by frame: {shares:.2?}");
    assert!(
        shares.windows(2).all(|w| w[1] >= w[0]),
        "the new level's share fell"
    );
    assert!(shares[0] < 0.1 && *shares.last().unwrap() > 0.9);
}

#[test]
fn a_node_picked_nowhere_still_covers_what_is_behind_it_only_against_the_sky() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "a_node_picked_nowhere_still_covers_what_is_behind_it_only_against_the_sky";
    // In fog, so that the backstop's own depth constants are read.
    const FOG: f32 = 94.0;
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 14.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.2, 0.05),
    };
    // A fade so long that the first frame of the swap has the new node
    // picked at no pixel (its cover is under the lowest threshold).
    let Some((mut renderer, assets)) = offscreen(camera, Some(Duration::from_secs(60)), TEST)
    else {
        return;
    };
    let planks = assets
        .registry
        .id_of("cubara:plank")
        .expect("the registry has planks");
    // Stone ground in front and a stone node; planks will replace it,
    // higher: against the sky above the stone, and in front of it below.
    renderer.apply_node_updates(
        [],
        [
            hill(&assets, 7, [-16, 0, 0], BlockId::STONE, |_, _| 8, 8, 0.0),
            hill(&assets, 0, [0, 0, 0], BlockId::STONE, |_, _| 10, 8, 0.0),
        ],
    );
    let before = draw_within(&mut renderer, camera, FOG);
    renderer.apply_node_updates(
        [Leaving {
            id: id(0),
            sink: 1.0,
        }],
        [hill(&assets, 1, [0, 0, 0], planks, |_, _| 12, 8, 1.0)],
    );
    draw_within(&mut renderer, camera, FOG);
    let first = draw_within(&mut renderer, camera, FOG);
    let cover = renderer.cover_of(id(1));
    assert!(
        cover[0] > 0.0 && cover[0] < threshold(0, 0),
        "the new node is not coming in, or is picked somewhere: {cover:?}"
    );
    // Where the stone stood, the stone still: the planks, nearer the eye,
    // are behind it. Where the sky was and the planks will be, the planks.
    let (mut hidden, mut over_sky) = (0, 0);
    for (p, b) in pixels(&first).iter().zip(pixels(&before)) {
        if shows_nothing(&b[..]) {
            over_sky += usize::from(!shows_nothing(&p[..]));
        } else {
            assert!(
                (0..3).all(|c| p[c].abs_diff(b[c]) <= 2),
                "a node picked nowhere shows in front of land: {p:?} over {b:?}"
            );
            hidden += 1;
        }
    }
    println!("{hidden} px of land unchanged, {over_sky} px of the new node over the sky");
    assert!(
        over_sky > 500,
        "the new node does not show against the sky: {over_sky} px"
    );
    // And it is fogged there as where it stands, not as where it is drawn:
    // the swap let finish, the same pixels are the same planks.
    renderer.set_swap_fade(FRAME);
    let mut settled = draw_within(&mut renderer, camera, FOG);
    for _ in 0..8 {
        settled = draw_within(&mut renderer, camera, FOG);
    }
    assert_eq!(renderer.fades_pending(), 0, "the swap did not finish");
    assert_eq!(
        renderer.dissolving_draws(),
        0,
        "the settled frame is still drawn through the backstop"
    );
    for ((p, b), s) in pixels(&first)
        .iter()
        .zip(pixels(&before))
        .zip(pixels(&settled))
    {
        if shows_nothing(&b[..]) && !shows_nothing(&p[..]) {
            assert!(
                (0..3).all(|c| p[c].abs_diff(s[c]) <= 2),
                "the backstop's planks are not the settled frame's: {p:?}, settled {s:?}"
            );
        }
    }
}

#[test]
fn the_outline_is_drawn_at_its_own_depth_while_a_swap_dissolves() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "the_outline_is_drawn_at_its_own_depth_while_a_swap_dissolves";
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 14.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.2, 0.05),
    };
    let Some((mut renderer, assets)) = offscreen(camera, Some(Duration::from_secs(60)), TEST)
    else {
        return;
    };
    let planks = assets
        .registry
        .id_of("cubara:plank")
        .expect("the registry has planks");
    renderer.apply_node_updates(
        [],
        [hill(
            &assets,
            0,
            [0, 0, 0],
            BlockId::STONE,
            |_, _| 10,
            8,
            0.0,
        )],
    );
    draw(&mut renderer, camera);
    renderer.apply_node_updates(
        [Leaving {
            id: id(0),
            sink: 1.0,
        }],
        [hill(&assets, 1, [0, 0, 0], planks, |_, _| 10, 8, 1.0)],
    );
    draw(&mut renderer, camera);
    // The same moment of the fade twice: without and with a block of the
    // node's top selected.
    let mut frame = |selected: Option<[i32; 3]>| {
        renderer.render(
            camera,
            selected,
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
        let pixels = renderer
            .read_frame()
            .expect("an offscreen renderer reads its frame back")
            .pixels;
        (pixels, renderer.dissolving_draws())
    };
    let (plain, dissolving) = frame(None);
    assert!(
        dissolving > 0,
        "nothing is dissolving: the test tests nothing"
    );
    let (outlined, _) = frame(Some([2, 9, 8]));
    let outline = changed(&plain, &outlined);
    println!("{outline} px of outline over dissolving land");
    assert!(
        outline > 15,
        "the outline of a block on top of dissolving land is behind it: {outline} px"
    );
}
