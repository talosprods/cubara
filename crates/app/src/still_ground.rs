//! **No block shifts and none jumps when the detail changes** (issue #492,
//! the owner on 2026-12-05: "iets van overgang goed is, maar verschuivende en
//! springende blokken valt gewoon heel erg op").
//!
//! The game's own streaming, flown while **the camera stands still**: only the
//! eye the levels of detail are picked by moves. Nothing on screen has a reason
//! to change then but a change of detail, so every pixel whose depth changes
//! from one frame to the next was changed by one, and two questions say how:
//!
//! - **Did it shift?** A pixel of a dissolve goes from the old ground to the
//!   new one once and stands there. A block that slides or morphs changes the
//!   pixels it covers frame after frame.
//! - **Did it jump?** A dissolve takes the pixels of a swap a few at a time; a
//!   cut takes them all on one frame.

use std::time::{Duration, Instant};

use cubara_render::Transition;

use crate::far_streaming::{FarQuality, FAR_QUAD_SCALE};
use crate::flight::{Flight, Streamed};
use crate::ring_schedule::Rings;

/// A frame of the game's loop: 60 a second.
const FRAME: Duration = Duration::from_nanos(16_666_667);

/// How far the eye the detail is picked by comes from behind the camera, in
/// blocks, and how fast, in blocks a second: the ground from 60 to 250 blocks
/// ahead goes one level finer on the way. Chosen, not derived.
const BEHIND: f32 = 96.0;
const SPEED: f32 = 64.0;

/// How near the ground is that must not change at once, in blocks: the
/// owner's "te dichtbij", the narrow rings' level 0.
const NEAR: f32 = 160.0;

/// What the pixels did over one run.
#[derive(Debug, Default)]
struct Seen {
    /// Changes of a pixel, and those that came one frame after another change
    /// of the same pixel.
    changes: usize,
    on_and_on: usize,
    /// Per frame, the pixels that changed with ground nearer than [`NEAR`] on
    /// them, before or after.
    near: Vec<usize>,
}

impl Seen {
    /// The share of the changes that went on from the frame before.
    fn shifting(&self) -> f64 {
        self.on_and_on as f64 / self.changes.max(1) as f64
    }

    /// The most near pixels one frame changed, against what the fade round it
    /// changed: 1 for a cut. Frames that change next to nothing do not say
    /// anything.
    fn jumping(&self, fade: usize) -> f64 {
        let round = |i: usize| {
            let window = i.saturating_sub(fade)..(i + fade + 1).min(self.near.len());
            self.near[window].iter().sum::<usize>()
        };
        (0..self.near.len())
            .filter(|&i| round(i) >= LEAST)
            .map(|i| self.near[i] as f64 / round(i) as f64)
            .fold(0.0, f64::max)
    }
}

/// The least pixels a swap must change to be judged, of the 57,600 of a frame.
const LEAST: usize = 200;

/// Fly the detail's eye up to the camera, every frame waiting for all it asks
/// for -- so this says nothing about late nodes, which a slow runner would
/// have more of -- and see what every pixel does.
fn watch(transition: Transition, fade: Duration) -> Option<Seen> {
    let (_, start, look, _) = crate::flight::gate_flight_named("low").expect("a gate flight");
    let flight = Flight {
        hour: None,
        start,
        look,
        speed: SPEED,
        seconds: BEHIND / SPEED,
        fps: 60,
        every: 1.0,
        size: (320, 180),
        quality: FarQuality::Off,
        far_quad_scale: FAR_QUAD_SCALE,
        far_trees: false,
        morph: true,
        transition,
        swap_fade: fade,
        rings: Rings::GAME,
    };
    let mut s = Streamed::new(&flight, true)?;
    s.renderer.enable_depth_readback();
    let ahead = glam::Vec3::from(look).normalize();
    let detail_eye = |t: f32| {
        let back = (BEHIND - SPEED * t).max(0.0);
        (glam::Vec3::from(start) - ahead * back).to_array()
    };
    let eyes = |eye: [f32; 3]| Some([glam::Vec3::from(eye).as_dvec3(); 4]);
    s.renderer.set_morph_eyes(eyes(detail_eye(0.0)));
    s.settle(&flight, detail_eye(0.0));
    let frame = |s: &mut Streamed, eye: [f32; 3], step: Duration| {
        s.renderer.set_morph_eyes(eyes(eye));
        s.frame_at(&flight, eye, start, step);
        s.finish_frame();
    };
    frame(&mut s, detail_eye(0.0), Duration::ZERO);

    let mut seen = Seen::default();
    let mut before = s.renderer.read_depth()?;
    let mut moved = vec![false; before.len()];
    // The flight, and the last swap's fade after it.
    let frames = (flight.seconds * 60.0) as u32 + 40;
    for i in 1..=frames {
        let eye = detail_eye(i as f32 / 60.0);
        frame(&mut s, eye, FRAME);
        let waiting = Instant::now();
        while !s.streamed() && waiting.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(1));
            // The same frame again: only what has loaded since is new in it.
            frame(&mut s, eye, Duration::ZERO);
        }
        let after = s.renderer.read_depth()?;
        let mut near = 0;
        for (k, moved) in moved.iter_mut().enumerate() {
            let changed = before[k] != after[k];
            seen.changes += usize::from(changed);
            seen.on_and_on += usize::from(changed && *moved);
            near += usize::from(changed && before[k].min(after[k]) < NEAR);
            *moved = changed;
        }
        seen.near.push(near);
        before = after;
    }
    let fade_frames = (fade.as_secs_f64() * 60.0).ceil() as usize;
    println!(
        "{transition:?} over {} ms: {} changes of a pixel, {:.1}% went on from the frame before; \
         near the eye {} changes, at most {:.1}% of a swap on one frame",
        fade.as_millis(),
        seen.changes,
        100.0 * seen.shifting(),
        seen.near.iter().sum::<usize>(),
        100.0 * seen.jumping(fade_frames),
    );
    Some(seen)
}

/// The most of a swap one frame may change: at 400 ms and 60 frames a second a
/// dissolve takes a twenty-fourth of its pixels a frame. Chosen between the
/// 4.5% it was measured at and the 35% of the morph's slide; a cut is 100%.
const MOST_AT_ONCE: f64 = 0.15;

/// The most of the changes that may go on from the frame before: where two
/// swaps lie behind one another a pixel is changed by each. Chosen between the
/// 0.0% the dissolve was measured at and the morph's 87%.
const MOST_SHIFTING: f64 = 0.05;

/// **The proof of #492**: as the game draws, no ground shifts and none within
/// 160 blocks changes at once. **Red on main**, whose way of showing a swap is
/// `--transition morph`: [`the_measure_sees_the_morph_shift_and_the_cut_jump`]
/// runs it, and the cut before it, through the same measure.
#[test]
fn no_ground_shifts_or_jumps_when_the_detail_changes() {
    // First, so it drops last -- after the device it protects (#475).
    let _gpu = crate::gpu_lifecycle::lock();
    let transition = Transition::default();
    let Some(seen) = watch(transition, transition.fade()) else {
        cubara_render::headless::skip_or_require_gpu(
            "no_ground_shifts_or_jumps_when_the_detail_changes",
        );
        return;
    };
    assert!(
        seen.near.iter().sum::<usize>() > 1_000,
        "hardly any ground near the eye changed its detail: {seen:?}"
    );
    assert!(seen.shifting() < MOST_SHIFTING, "ground shifts: {seen:?}");
    assert!(
        seen.jumping(24) < MOST_AT_ONCE,
        "ground near the eye jumps: {seen:?}"
    );
}

/// The two ways the game had before fail the test above, each for its own
/// reason: the morph and its slide shift, the plain cut jumps.
#[test]
#[ignore = "GPU, two more flights: cargo test --release -p cubara the_measure_sees -- --ignored --nocapture"]
fn the_measure_sees_the_morph_shift_and_the_cut_jump() {
    let _gpu = crate::gpu_lifecycle::lock();
    let Some(morph) = watch(Transition::Morph, Transition::Morph.fade()) else {
        cubara_render::headless::skip_or_require_gpu(
            "the_measure_sees_the_morph_shift_and_the_cut_jump",
        );
        return;
    };
    let cut = watch(Transition::Dither, Duration::ZERO).expect("a GPU, as just now");
    assert!(morph.shifting() > 2.0 * MOST_SHIFTING, "{morph:?}");
    assert!(cut.jumping(24) > 2.0 * MOST_AT_ONCE, "{cut:?}");
}
