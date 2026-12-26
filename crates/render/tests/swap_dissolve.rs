//! **A detail swap dissolves** (issue #492's A/B, `--transition dither`),
//! through the window's own renderer with no window: one synthetic swap,
//! each frame handed a fixed 1/60 s.
//!
//! - `every_pixel_of_a_dissolve_is_the_old_picture_or_the_new_one`: a node
//!   replaced by one whose top is higher in places and lower in others,
//!   against the sky, in fog, with a tree on each. On no frame does a pixel
//!   show anything but what it showed before the swap or shows after it: so
//!   nothing moves, no pixel shows sky that neither has, and the skyline and
//!   the trees dissolve with the ground.
//! - `the_gpu_picks_the_pixels_the_cpu_twin_picks`: `dither.wgsl`'s mask
//!   against `cubara_render::dissolve`. Stone replaced by planks at one
//!   height, seen from above: on every frame of the fade each pixel shows
//!   the planks exactly where the CPU's matrix picks the incoming node at
//!   the cover the frame was drawn with, and the stone everywhere else.
//! - `the_trees_of_what_does_not_dissolve_stay_whole`: while a swap
//!   dissolves, the trees of a node that stands still show every pixel they
//!   had: in a slot no node had before, in the slot of a node that dissolved
//!   out, and those of the far terrain's stand-in.
//! - `what_replaces_an_unseen_node_behind_the_veil_is_whole_at_once`: the
//!   veil lifted, ground that replaces a node which was never drawn is there
//!   in that frame, with nothing seen through it.
//! - `a_swap_that_is_not_complete_changes_no_pixel`: half of what replaces a
//!   node has landed, and the frame is the frame before, bit for bit.
//! - `a_dissolving_pair_is_lit_alike_on_both_sides`: the shade that only the
//!   finest level has is gone before its swap, and what is dark at rest is as
//!   dark while it dissolves (`docs/LIGHT.md` §6.2).
//! - `a_relit_node_is_in_its_new_light_at_once`: a drawn node handed over
//!   again in other light is no swap.

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

use std::time::Duration;

use cubara_render::dissolve::{picked, threshold};
use cubara_render::TreePlacement;
use cubara_render::{
    ArenaCapacity, CameraPose, Hud, Leaving, MeshedNode, MorphParams, NodeId, Renderer, Transition,
    TreeModel, DITHER_FADE,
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

/// The coarse node 0, the finer one 1 over the same ground, and others
/// beside them.
fn id(n: i32) -> NodeId {
    NodeId {
        level: u32::from(n != 1),
        pos: [if n == 1 { 0 } else { n }, 0, 0],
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

fn planks(assets: &cubara_render::MeshAssets) -> BlockId {
    assets
        .registry
        .id_of("cubara:plank")
        .expect("the registry has planks")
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

/// `node` with a tree standing on it at `(x, y, z)`.
fn with_tree(mut node: MeshedNode, base: [i32; 3]) -> MeshedNode {
    node.trees = vec![TreePlacement {
        base,
        height: 5,
        morph: 0,
        rise: 0,
        drop: 0,
        boxes: false,
        look: Default::default(),
    }];
    node
}

#[test]
fn every_pixel_of_a_dissolve_is_the_old_picture_or_the_new_one() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "every_pixel_of_a_dissolve_is_the_old_picture_or_the_new_one";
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
        let ground = hill(&assets, 7, [-16, 0, 0], BlockId::STONE, |_, _| 8, 8, 0.0);
        let old = hill(&assets, 0, [0, 0, 0], BlockId::STONE, old_top, 8, 0.0);
        let new = hill(&assets, 1, [0, 0, 0], BlockId::STONE, new_top, 8, 1.0);
        // The ground in front is not swapped; beyond the swapped node, the
        // sky.
        renderer.apply_node_updates([], [ground, with_tree(old, [6, 10, 5])]);
        draw(&mut renderer, camera);
        let new = with_tree(new, [9, 11, 12]);
        let (frames, dissolving) = swap_frames(&mut renderer, camera, id(0), new);
        dump(&format!("dissolve-{}", fade.is_some()), &frames);
        let (before, after) = (&frames[0], frames.last().unwrap());
        let sky_in = |a: &[u8], b: &[u8]| {
            pixels(a)
                .iter()
                .zip(pixels(b))
                .filter(|(a, b)| shows_nothing(&a[..]) && !shows_nothing(&b[..]))
                .count()
        };
        let (only_old, only_new) = (sky_in(after, before), sky_in(before, after));
        assert!(
            only_old > 500 && only_new > 500,
            "the two skylines do not differ both ways: {only_old} px only the old level's, \
             {only_new} px only the new one's"
        );
        let mut skyline_worst = 0;
        for (i, f) in frames.iter().enumerate() {
            let near = |p: &[u8; 4], q: &[u8; 4]| (0..3).all(|c| p[c].abs_diff(q[c]) <= 2);
            let other = pixels(f)
                .iter()
                .zip(pixels(before).iter().zip(pixels(after)))
                .filter(|(p, (b, a))| !near(p, b) && !near(p, a))
                .count();
            assert_eq!(
                other,
                0,
                "fade {fade:?}, frame {i} of {}: {other} px show neither the picture before \
                 the swap nor the one after it",
                frames.len()
            );
            if i > 0 {
                let was = &frames[i - 1];
                skyline_worst = skyline_worst.max(sky_in(was, f) + sky_in(f, was));
            }
        }
        let total = changed(before, after);
        let worst = frames
            .windows(2)
            .map(|p| changed(&p[0], &p[1]))
            .max()
            .unwrap();
        println!(
            "fade {fade:?}: {} frames, {total} px change in all, at most {worst} in one frame; \
             skyline {} px, at most {skyline_worst} in one frame",
            frames.len(),
            only_old + only_new,
        );
        assert!(total > 5000, "the swap is too small to measure: {total} px");
        match fade {
            None => {
                assert!(dissolving.iter().all(|&d| d == 0), "{dissolving:?}");
                assert!(frames.len() <= 4, "a swap at once took {}", frames.len());
            }
            Some(fade) => {
                // The skyline and the trees go with the rest, not on one
                // frame.
                assert!(
                    skyline_worst * 8 <= only_old + only_new,
                    "{skyline_worst} px of skyline changed in one frame"
                );
                // Both nodes are drawn for the whole fade...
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
        dissolved * 8 <= at_once,
        "the dissolve changed {dissolved} px in one frame, the swap at once {at_once}: not 8x less"
    );
}

#[test]
fn a_swap_that_is_not_complete_changes_no_pixel() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "a_swap_that_is_not_complete_changes_no_pixel";
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 14.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.2, 0.05),
    };
    let Some((mut renderer, assets)) = offscreen(camera, Some(DITHER_FADE), TEST) else {
        return;
    };
    let old = hill(&assets, 0, [0, 0, 0], BlockId::STONE, old_top, 8, 0.0);
    renderer.apply_node_updates([], [with_tree(old, [6, 10, 5])]);
    let before = draw(&mut renderer, camera);
    let new = hill(&assets, 1, [0, 0, 0], BlockId::STONE, new_top, 8, 1.0);
    renderer.apply_node_updates([], [with_tree(new, [9, 11, 12])]);
    for frame in 0..60 {
        let now = draw(&mut renderer, camera);
        assert!(now == before, "frame {frame} shows part of the swap");
    }
    assert_eq!(renderer.uploads_pending(), 0, "the node never landed");
    assert_eq!(renderer.fades_pending(), 1);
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
    let planks = planks(&assets);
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

/// `node` with every face in daylight of level `sky`, where the level above
/// shows `parent` (`docs/LIGHT.md` §6.2).
fn lit(mut node: MeshedNode, (sky, parent): (u32, u32)) -> MeshedNode {
    for v in &mut node.mesh.vertices {
        *v = v.with_sky(sky, parent);
    }
    node
}

/// From beside node 0 and over it, down on its top: all of it 10 to 27
/// blocks away along the ground, in the rows the eye is in.
const OVER_IT: CameraPose = CameraPose {
    eye: glam::DVec3::new(-10.0, 30.0, 8.0),
    look_dir: glam::Vec3::new(1.0, -0.9, 0.02),
};

/// **A dissolving pair is lit alike on both sides.** One ground is swapped
/// for itself, so whatever changes is its light:
///
/// - the shade under a wood is the finest level's alone. Past that level's
///   band it has turned into the daylight the level above shows, although
///   nothing is drawn morphed, so no frame of its swap shows a change, going
///   out or coming in;
/// - short of the band it is there to be seen, or that says nothing;
/// - two dark meshes are as dark while they dissolve as they are at rest: the
///   dissolve has a pipeline of its own, with the light in it.
#[test]
fn a_dissolving_pair_is_lit_alike_on_both_sides() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "a_dissolving_pair_is_lit_alike_on_both_sides";
    // Every frame of the finest level's mesh going out for the level above's
    // and coming in again, with the finest ring's band at `band`.
    let swaps = |fine: (u32, u32), coarse: (u32, u32), band: (f32, f32)| {
        let (mut renderer, assets) = offscreen(OVER_IT, Some(DITHER_FADE), TEST)?;
        renderer.set_late_bands(MorphParams {
            bands: [Some(band), None, None, None],
            ..MorphParams::OFF
        });
        assert_eq!(renderer.morph(), MorphParams::OFF, "a height moves");
        let ground = |n, light, rise| {
            let node = hill(&assets, n, [0, 0, 0], BlockId::STONE, old_top, 8, rise);
            lit(node, light)
        };
        renderer.apply_node_updates([], [ground(1, fine, 0.0)]);
        draw(&mut renderer, OVER_IT);
        let mut frames = Vec::new();
        for (old, new) in [(1, ground(0, coarse, 1.0)), (0, ground(1, fine, 1.0))] {
            let (drawn, dissolving) = swap_frames(&mut renderer, OVER_IT, id(old), new);
            assert!(dissolving.iter().any(|&d| d > 0), "nothing dissolved");
            frames.extend(drawn);
        }
        Some(frames)
    };
    let (day, shade, dark) = ((15, 15), (4, 15), (4, 4));
    let (passed, ahead) = ((4.0, 8.0), (100.0, 200.0));
    let Some(gone) = swaps(shade, day, passed) else {
        return;
    };
    let Some(there) = swaps(shade, day, ahead) else {
        return;
    };
    let Some(cave) = swaps(dark, dark, passed) else {
        return;
    };
    for (what, frames) in [("a shade past its band", &gone), ("a cave", &cave)] {
        for (i, frame) in frames.iter().enumerate() {
            let px = changed(&frames[0], frame);
            assert_eq!(
                px,
                0,
                "{what}, frame {i} of {}: another light",
                frames.len()
            );
        }
    }
    let (shaded, darkened) = (changed(&gone[0], &there[0]), changed(&gone[0], &cave[0]));
    println!("{shaded} px in the shade short of the band, {darkened} px in the cave");
    assert!(shaded > 5000, "the shade is not seen: {shaded} px");
    assert!(darkened > 5000, "the cave is not dark: {darkened} px");
}

/// **A relit node is not a swap.** Light that changes -- an edit's, or that
/// of an edit beside it -- hands a drawn node over again (`docs/LIGHT.md`
/// §5.5). It is in its new light, whole, on the frame it lands, and nothing
/// dissolves: also where the node is said to `rise`, as one is while what it
/// replaced is still held.
#[test]
fn a_relit_node_is_in_its_new_light_at_once() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "a_relit_node_is_in_its_new_light_at_once";
    let Some((mut renderer, assets)) = offscreen(OVER_IT, Some(DITHER_FADE), TEST) else {
        return;
    };
    let ground = |sky, rise| {
        let node = hill(&assets, 1, [0, 0, 0], BlockId::STONE, old_top, 8, rise);
        lit(node, (sky, sky))
    };
    renderer.apply_node_updates([], [ground(15, 0.0)]);
    draw(&mut renderer, OVER_IT);
    let mut was = draw(&mut renderer, OVER_IT);
    for (sky, rise) in [(4, 0.0), (15, 1.0), (4, 1.0)] {
        renderer.apply_node_updates([], [ground(sky, rise)]);
        let mut frames = Vec::new();
        while frames.is_empty() || renderer.uploads_pending() > 0 {
            assert!(frames.len() < 120, "the relit node never landed");
            frames.push(draw(&mut renderer, OVER_IT));
            assert_eq!(
                (renderer.dissolving_draws(), renderer.fades_pending()),
                (0, 0),
                "relit to {sky}, rise {rise}: it dissolves"
            );
        }
        let now = draw(&mut renderer, OVER_IT);
        let px = changed(&was, &now);
        assert!(px > 5000, "relit to {sky}, rise {rise}: {px} px changed");
        for (i, frame) in frames.iter().enumerate() {
            assert!(
                changed(&was, frame) == 0 || changed(&now, frame) == 0,
                "relit to {sky}, rise {rise}: frame {i} is in neither light"
            );
        }
        was = now;
    }
}

/// Frames until nothing is queued or dissolving.
fn settle(renderer: &mut Renderer, camera: CameraPose) -> Vec<u8> {
    for _ in 0..120 {
        let frame = draw(renderer, camera);
        if renderer.uploads_pending() == 0 && renderer.fades_pending() == 0 {
            return frame;
        }
    }
    panic!("it never settled");
}

/// **While anything dissolves, every tree in the frame goes through the
/// dissolve's pipeline** and reads its node's cover, also the trees of nodes
/// that stand still. (The review of #612: a node took the cover the last node
/// of its slot had left, and its trees showed on some 4% of their pixels, or
/// nowhere, for as long as any swap in the frame lasted.)
#[test]
fn the_trees_of_what_does_not_dissolve_stay_whole() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "the_trees_of_what_does_not_dissolve_stay_whole";
    // Looking along z, so x runs to the left: the swap is in the right half of
    // the picture, the still node in the left, both against the sky.
    let camera = CameraPose {
        eye: glam::DVec3::new(16.0, 14.0, -26.0),
        look_dir: glam::Vec3::new(0.0, -0.05, 1.0),
    };
    for case in ["a slot never used", "a slot used before", "the stand-in"] {
        let Some((mut renderer, assets)) = offscreen(camera, Some(DITHER_FADE), TEST) else {
            return;
        };
        let still = |rise| {
            with_tree(
                hill(&assets, 9, [18, 0, 0], BlockId::STONE, old_top, 8, rise),
                [24, 10, 5],
            )
        };
        let old = |n, x| hill(&assets, n, [x, 0, 0], BlockId::STONE, old_top, 8, 0.0);
        let new = |n, x| hill(&assets, n, [x, 0, 0], planks(&assets), old_top, 8, 1.0);
        match case {
            "a slot used before" => {
                // Node 0 dissolves out from under node 1 and leaves its slot
                // with the cover it ended on; the still node takes it.
                renderer.apply_node_updates([], [old(0, 0)]);
                draw(&mut renderer, camera);
                renderer.apply_node_updates(
                    [Leaving {
                        id: id(0),
                        sink: 1.0,
                    }],
                    [new(1, 0)],
                );
                settle(&mut renderer, camera);
                renderer.apply_node_updates([], [still(0.0)]);
                settle(&mut renderer, camera);
                renderer.apply_node_updates(
                    [Leaving {
                        id: id(1),
                        sink: 1.0,
                    }],
                    [new(0, 0)],
                );
            }
            _ => {
                if case == "the stand-in" {
                    renderer.set_standin_trees(0, TreeModel::Oak, still(0.0).trees);
                    renderer.apply_node_updates([], [old(0, 0)]);
                } else {
                    // In a slot before the swap's two: covers are uploaded
                    // as the range that changed, and one between them would
                    // be written along with theirs.
                    renderer.apply_node_updates([], [still(0.0)]);
                    settle(&mut renderer, camera);
                    renderer.apply_node_updates([], [old(0, 0)]);
                }
                settle(&mut renderer, camera);
                renderer.apply_node_updates(
                    [Leaving {
                        id: id(0),
                        sink: 1.0,
                    }],
                    [new(1, 0)],
                );
            }
        }
        // The left half of the picture holds the still node and its tree only.
        let left = |frame: &[u8]| -> Vec<[u8; 4]> {
            pixels(frame)
                .chunks(SIZE.0 as usize)
                .flat_map(|row| row[..SIZE.0 as usize / 2 - 20].iter().copied())
                .collect()
        };
        let mut dissolving = 0;
        let mut seen: Vec<Vec<[u8; 4]>> = Vec::new();
        for _ in 0..60 {
            let frame = draw(&mut renderer, camera);
            if renderer.dissolving_draws() > 0 {
                dissolving += 1;
            }
            seen.push(left(&frame));
        }
        let whole = seen.last().expect("sixty frames");
        assert!(dissolving > 10, "{case}: nothing dissolved beside it");
        // The tree stands over the skyline: without it there is sky there.
        let standing = whole
            .chunks(SIZE.0 as usize / 2 - 20)
            .take(SIZE.1 as usize / 2 - 20)
            .flatten()
            .filter(|p| !shows_nothing(&p[..]))
            .count();
        assert!(
            standing > 200,
            "{case}: {standing} px of tree in the picture"
        );
        for (i, frame) in seen.iter().enumerate() {
            let off = frame
                .iter()
                .zip(whole)
                .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 2))
                .count();
            assert_eq!(
                off, 0,
                "{case}: {off} px of what stands still changed on frame {i}"
            );
        }
    }
}

/// **Behind the veil nothing dissolves** (the review of #612): what a veiled
/// node replaces was never drawn, so the frame the veil is lifted it has to be
/// there whole. Dissolving in, it would let the sky through.
#[test]
fn what_replaces_an_unseen_node_behind_the_veil_is_whole_at_once() {
    let _gpu = gpu_lifecycle::lock();
    const TEST: &str = "what_replaces_an_unseen_node_behind_the_veil_is_whole_at_once";
    let camera = CameraPose {
        eye: glam::DVec3::new(-10.0, 14.0, 8.0),
        look_dir: glam::Vec3::new(1.0, -0.2, 0.05),
    };
    let Some((mut renderer, assets)) = offscreen(camera, Some(DITHER_FADE), TEST) else {
        return;
    };
    let old = hill(&assets, 0, [0, 0, 0], BlockId::STONE, old_top, 8, 0.0);
    let new = hill(&assets, 1, [0, 0, 0], planks(&assets), old_top, 8, 1.0);
    renderer.apply_node_updates_veiled([], [old], |_| true);
    draw(&mut renderer, camera);
    renderer.apply_node_updates_veiled(
        [Leaving {
            id: id(0),
            sink: 1.0,
        }],
        [new],
        |_| true,
    );
    draw(&mut renderer, camera);
    // The caller let go of the old one: it lifts the veil of the new one only.
    renderer.unveil_nodes([id(1)]);
    let first = draw(&mut renderer, camera);
    let last = settle(&mut renderer, camera);
    let ground = pixels(&last)
        .iter()
        .filter(|p| !shows_nothing(&p[..]))
        .count();
    assert!(
        ground > 2000,
        "{ground} px of ground: nothing to see through"
    );
    let through = pixels(&first)
        .iter()
        .zip(pixels(&last))
        .filter(|(p, q)| shows_nothing(&p[..]) && !shows_nothing(&q[..]))
        .count();
    assert_eq!(through, 0, "{through} px of sky through the ground");
}
