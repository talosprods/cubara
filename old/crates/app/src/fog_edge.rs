//! **The drawn world never ends in a hard line against the sky** (issue
//! #491): the game's own frames at the start of a fresh world -- its two
//! streamers and its renderer, as `--bench flight` drives them
//! ([`Streamed`]) -- read back and checked.
//!
//! The owner, 2026-12-05, on a fresh world: the voxels' box ended in a
//! straight line against the sky about a kilometre out until the far
//! terrain had loaded. The edge fog was set for the far terrain's reach
//! (F3 read `Fog 157248-262080`) whether or not any of it was drawn. It now
//! ends where the drawn land ends (`crate::streaming::drawn_reach`), and
//! the two tests here are that seen in a frame: one with the far terrain
//! absent, one with it drawn. Each also holds one image of the golden pair
//! the issue asks for, `tests/golden/fresh_world_*.png`.
//!
//! **Both are `#[ignore]`d, as every test that loads the whole world is**:
//! the voxels' kilometre takes a minute to mesh in a debug build on a fast
//! machine, and far longer on a CI runner. What runs in CI is the decision
//! itself (`streaming::tests`, `far_streaming::tests`) and the shader path
//! a moving fog takes (`crates/render/tests/moving_fog.rs`); these two are
//! run by hand, before a change to any of that is merged:
//!
//! ```text
//! cargo test -p cubara --bin cubara fog_edge -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Tests only: nothing here is compiled into the game.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cubara_render::{FogReach, Frame, Lighting};

use crate::far_streaming::{FarQuality, FAR_QUAD_SCALE, FAR_VIEW_RADIUS};
use crate::flight::{Flight, Streamed};

/// The frames' size: a quarter of 1080p each way, so the far terrain a
/// frame selects is generated in seconds in a debug build.
const SIZE: (u32, u32) = (480, 270);

/// A frame of the game's loop: 60 a second.
const FRAME: Duration = Duration::from_millis(16);

/// The start of a fresh world: an eye a little above the ground at the
/// world's origin, looking out level over it -- far enough up that the
/// voxels' edge, a kilometre out, is in sight over the nearest rise.
fn fresh_world(quality: FarQuality) -> Flight {
    let gen = cubara_world::WorldGen::new(cubara_world::World::new().seed());
    let [x, ground, z] = crate::screenshot::standing_eye(&gen, 8, 8);
    Flight {
        hour: None,
        start: [x, ground + 24.0, z],
        look: [1.0, -0.06, 0.3],
        speed: 0.0,
        seconds: 0.0,
        fps: 60,
        every: 0.25,
        size: SIZE,
        quality,
        far_quad_scale: FAR_QUAD_SCALE,
        far_trees: true,
        morph: true,
        transition: cubara_render::Transition::default(),
        swap_fade: cubara_render::DITHER_FADE,
        rings: crate::ring_schedule::Rings::GAME,
    }
}

/// How far the voxels reach, in blocks: the game's rings.
fn voxel_edge() -> f32 {
    (crate::streaming::render_radius_chunks() * 16) as f32
}

/// Every pixel's distance from the eye, in blocks, from a frame's depths
/// (`Renderer::read_depth`: along the camera's forward axis); infinite
/// where nothing was drawn. The renderer's own projection: a 60-degree
/// vertical field of view.
fn distances(depth: &[f32], (width, height): (u32, u32)) -> Vec<f32> {
    let t = 30f32.to_radians().tan();
    let aspect = width as f32 / height as f32;
    depth
        .iter()
        .enumerate()
        .map(|(i, &d)| {
            let (x, y) = (i as u32 % width, i as u32 / width);
            let ox = ((x as f32 + 0.5) / width as f32 * 2.0 - 1.0) * t * aspect;
            let oy = (1.0 - (y as f32 + 0.5) / height as f32 * 2.0) * t;
            d * (1.0 + ox * ox + oy * oy).sqrt()
        })
        .collect()
}

/// The land a frame draws at least `from` blocks from the eye: how many
/// pixels of it there are, and how many of those are not the sky's colour
/// to within `tolerance` a channel -- land that stands out against the sky
/// behind it. The sky's colour is read off a pixel nothing was drawn on.
fn land_beyond(frame: &Frame, distance: &[f32], from: f32, tolerance: u8) -> (usize, usize) {
    let sky = distance
        .iter()
        .position(|d| d.is_infinite())
        .expect("a frame with no sky in it");
    let sky: [u8; 4] = frame.pixels[sky * 4..sky * 4 + 4].try_into().unwrap();
    let mut land = 0;
    let mut standing_out = 0;
    for (pixel, &d) in frame.pixels.as_chunks::<4>().0.iter().zip(distance) {
        if d.is_finite() && d >= from {
            land += 1;
            if (0..3).any(|c| pixel[c].abs_diff(sky[c]) > tolerance) {
                standing_out += 1;
            }
        }
    }
    (land, standing_out)
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Compare `frame` against `tests/golden/<name>.png`, as
/// `crates/render/tests/golden.rs` does its own -- the same tolerance, the
/// same share of pixels allowed over it, the same `CUBARA_BLESS=1` to write
/// the reference deliberately (`CONTRIBUTING.md`).
fn assert_golden(name: &str, frame: &Frame) {
    /// `crates/render/tests/golden.rs`'s `TOLERANCE` and `MAX_DIFFERING`.
    const TOLERANCE: u8 = 12;
    const MAX_DIFFERING: f64 = 0.005;
    let path = golden_dir().join(format!("{name}.png"));
    if std::env::var_os("CUBARA_BLESS").is_some() {
        std::fs::create_dir_all(golden_dir()).expect("create golden dir");
        crate::flight::save(&path, frame);
        eprintln!("BLESSED {}", path.display());
        return;
    }
    assert!(
        path.exists(),
        "no golden image at {}. If this is a new test, create it with:\n    \
         CUBARA_BLESS=1 cargo test -p cubara --bin cubara fog_edge -- --ignored --test-threads=1",
        path.display()
    );
    let expected = image::open(&path)
        .unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()))
        .to_rgba8();
    assert_eq!(
        (expected.width(), expected.height()),
        (frame.width, frame.height),
        "golden {name} is another size"
    );
    let diff = cubara_render::headless::compare(&frame.pixels, expected.as_raw(), TOLERANCE);
    eprintln!(
        "golden {name}: {:.4}% differ (tolerance {TOLERANCE}, max delta {}), threshold {:.4}%",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta,
        MAX_DIFFERING * 100.0
    );
    if diff.differing_fraction > MAX_DIFFERING {
        let actual = golden_dir().join(format!("{name}.actual.png"));
        crate::flight::save(&actual, frame);
        panic!(
            "golden {name} differs: {:.2}% of pixels exceed tolerance {TOLERANCE} (max channel \
             delta {}), allowed {:.2}%.\n  expected: {}\n  actual:   {}\nIf the change is \
             intended: CUBARA_BLESS=1 cargo test -p cubara --bin cubara fog_edge -- --ignored \n             --test-threads=1",
            diff.differing_fraction * 100.0,
            diff.max_channel_delta,
            MAX_DIFFERING * 100.0,
            path.display(),
            actual.display(),
        );
    }
}

/// The game's frames at the fresh world's start, one after the other from
/// nothing, until everything has loaded and the fog is at rest -- then one
/// more, so what arrived last is drawn. `each` sees the streamers after
/// every frame. Ten minutes at most: a busy machine is not a stuck one,
/// and `Streamed::settle` gives up after one.
fn load(s: &mut Streamed, flight: &Flight, mut each: impl FnMut(&Streamed)) {
    let waiting = Instant::now();
    loop {
        s.frame(flight, flight.start, FRAME);
        each(s);
        if s.settled() {
            break;
        }
        assert!(
            waiting.elapsed() < Duration::from_secs(600),
            "the fresh world never finished loading"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    s.frame(flight, flight.start, FRAME);
}

/// The frame last drawn and every pixel's distance from the eye.
fn read(s: &Streamed) -> (Frame, Vec<f32>) {
    let frame = s.renderer.read_frame().expect("an offscreen frame");
    let depth = s.renderer.read_depth().expect("depths asked for");
    (frame, distances(&depth, SIZE))
}

/// **With the far terrain absent, no land at the voxels' edge stands out
/// against the sky** (issue #491's test): a fresh world with every voxel
/// node loaded and no far terrain behind them -- the far terrain off, which
/// draws what a far terrain not loaded yet draws: nothing. Every pixel of
/// land from where the fog of the voxels' own reach ends is the sky's
/// colour, so the box has no edge to see.
///
/// **Red on main** (`da604d2`, with this test dropped into it and its one
/// line that reads the streamer's fog taken out -- main has no such thing
/// to read): the fog was set for the far
/// terrain's reach, 157 to 262 km, whatever was drawn, and the land at the
/// edge stood there in full colour -- the straight line the owner saw.
///
/// The frame is the first image of the golden pair,
/// `fresh_world_before_the_far_terrain.png`.
#[test]
#[ignore = "GPU, loads a fresh world from nothing, a minute or more: cargo test -p cubara --bin cubara fog_edge -- --ignored --test-threads=1 --nocapture"]
fn no_land_at_the_voxels_edge_stands_out_while_no_far_terrain_is_drawn() {
    // First, so it drops last -- after the device it protects (#475).
    let _gpu = crate::gpu_lifecycle::lock();
    let flight = fresh_world(FarQuality::Off);
    let Some(mut s) = Streamed::new(&flight, true) else {
        cubara_render::headless::skip_or_require_gpu(
            "no_land_at_the_voxels_edge_stands_out_while_no_far_terrain_is_drawn",
        );
        return;
    };
    s.renderer.enable_depth_readback();
    let edge = voxel_edge();
    load(&mut s, &flight, |s| {
        assert_eq!(s.nodes.fog(), FogReach::from(edge), "no far terrain");
    });
    let (frame, distance) = read(&s);
    // The fog of the voxels' reach is whole from its end on.
    let (_, fog_end) = Lighting::fog_range(edge);
    let (land, standing_out) = land_beyond(&frame, &distance, fog_end + 1.0, 2);
    assert!(
        land > 200,
        "only {land} pixels of land at the voxels' edge: the eye does not see it"
    );
    assert_eq!(
        standing_out, 0,
        "{standing_out} of {land} pixels of land at the voxels' edge stand out against the sky"
    );
    assert_golden("fresh_world_before_the_far_terrain", &frame);
}

/// **With the far terrain drawn, the fog is where it was** (issue #491:
/// "the gate eyes stay unchanged"), and on the way there it never moves in
/// one frame. The same fresh world, far terrain on, frame by frame from
/// nothing:
///
/// - while none of the far terrain is drawn beyond the voxels, the fog is
///   at the voxels' edge -- the cold start begins there;
/// - as the far terrain arrives the fog moves out, by a little a frame;
/// - once everything has loaded it rests at the far terrain's reach, and
///   the frame is, pixel for pixel, the one drawn with that reach handed
///   to the renderer as a plain number -- which is what every frame was
///   handed before, so a loaded world looks exactly as it did;
/// - land a kilometre out and beyond is then in full colour: the fog of
///   the voxels' edge is gone.
///
/// Then the fog on its way, which `mesh.wgsl`'s vertex stage carries
/// (`cubara_render::FogReach`): the same frame drawn with the fog *now* at
/// the voxels' edge and the pipeline still the far reach's hides the land
/// beyond the edge as the pipeline's own fog does.
///
/// The settled frame is the second image of the golden pair,
/// `fresh_world_with_the_far_terrain.png`.
#[test]
#[ignore = "GPU, loads a fresh world from nothing, a minute or more: cargo test -p cubara --bin cubara fog_edge -- --ignored --test-threads=1 --nocapture"]
fn the_fog_moves_out_with_the_far_terrain_and_rests_where_it_was() {
    // First, so it drops last -- after the device it protects (#475).
    let _gpu = crate::gpu_lifecycle::lock();
    let flight = fresh_world(FarQuality::High);
    let Some(mut s) = Streamed::new(&flight, true) else {
        cubara_render::headless::skip_or_require_gpu(
            "the_fog_moves_out_with_the_far_terrain_and_rests_where_it_was",
        );
        return;
    };
    s.renderer.enable_depth_readback();
    let edge = voxel_edge();
    let far = FAR_VIEW_RADIUS as f32;
    let mut last = edge;
    let (mut at_the_edge, mut on_the_way) = (0, 0);
    load(&mut s, &flight, |s| {
        let fog = s.nodes.fog();
        if s.far.drawn_to() <= f64::from(edge) {
            assert_eq!(
                fog.now, edge,
                "no far terrain drawn beyond the voxels, and the fog is not at their edge"
            );
            at_the_edge += 1;
        }
        assert!(
            fog.now >= last && fog.now / last < 1.2,
            "the fog went from {last} to {} in one frame",
            fog.now
        );
        if fog.now != fog.steady {
            assert_eq!(
                fog.steady, far,
                "on its way the pipeline is the far reach's"
            );
            on_the_way += 1;
        }
        last = fog.now;
    });
    assert!(
        at_the_edge > 0,
        "the cold start never had the fog at the edge"
    );
    assert!(on_the_way > 30, "the fog was there in {on_the_way} frames");
    assert_eq!(s.far.drawn_to(), FAR_VIEW_RADIUS);
    assert_eq!(s.nodes.fog(), FogReach::from(far), "at rest, the far reach");

    let (settled, distance) = read(&s);
    let draw = |s: &mut Streamed, fog: FogReach| {
        s.renderer.render(
            crate::flight::pose(&flight, flight.start),
            None,
            None,
            &[],
            cubara_render::Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            },
            fog,
        );
        read(s).0
    };
    // What main handed the renderer on every frame: the far reach.
    let as_before = draw(&mut s, FogReach::from(far));
    assert!(
        settled.pixels == as_before.pixels,
        "a loaded world is not fogged as it was before the fog followed what is drawn"
    );
    let (_, fog_end) = Lighting::fog_range(edge);
    let (land, standing_out) = land_beyond(&settled, &distance, fog_end + 1.0, 12);
    assert!(
        land > 200 && standing_out * 2 > land,
        "with the far terrain drawn, only {standing_out} of {land} pixels of land past the \
         voxels' edge are in colour"
    );

    // The fog on its way, at its nearest: the vertex stage's against the
    // pipeline's own at the same radius.
    let moving = draw(
        &mut s,
        FogReach {
            now: edge,
            steady: far,
        },
    );
    let (land, standing_out) = land_beyond(&moving, &distance, edge, 12);
    assert!(
        land > 200,
        "only {land} pixels of land past the voxels' edge"
    );
    assert_eq!(
        standing_out, 0,
        "{standing_out} of {land} pixels of land past the voxels' edge stand out through the \
         moving fog"
    );
    let at_rest = draw(&mut s, FogReach::from(edge));
    let diff = cubara_render::headless::compare(&moving.pixels, &at_rest.pixels, 12);
    assert!(
        diff.differing_fraction < 0.01,
        "the moving fog at the voxels' edge is not the resting one's: {:.2}% of the frame \
         differs (max delta {})",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta
    );
    // And it is a fog: the frame is not the one at rest at the far reach.
    let diff = cubara_render::headless::compare(&moving.pixels, &settled.pixels, 12);
    assert!(
        diff.differing_fraction > 0.02,
        "the moving fog changed {:.2}% of the frame",
        diff.differing_fraction * 100.0
    );

    assert_golden("fresh_world_with_the_far_terrain", &settled);
}
