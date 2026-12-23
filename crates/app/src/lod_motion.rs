//! `--bench flight --lod-motion`: how much the land moves on screen because
//! its level of detail changed, not because the camera moved (issue #492).
//!
//! The owner, 2026-12-05, flying toward terrain: "blokken langzaam wisselen
//! tussen deze niveaus ... verschuivende en springende blokken valt gewoon
//! heel erg op". With the distance morph the blocks *shift*; without it
//! they *jump*. Nothing in `--bench flight` saw either: its holes, pops and
//! stale pixels are all about land that is missing, and this land is all
//! there -- it is in a different place than a frame ago.
//!
//! # What is measured
//!
//! **Each frame is drawn twice from the same camera**: once with the level
//! of detail the frame before had, once with its own. Whatever differs
//! between the two is what the level of detail did during that frame; the
//! camera's own motion is in neither difference, by construction rather
//! than by subtraction.
//!
//! - *The frame before's level of detail* is the nodes that frame drew --
//!   the renderer applies no upload, drop or slide while it is held
//!   (`Renderer::hold_streaming`) -- with the distance morph measured from
//!   that frame's eye (`Renderer::set_morph_eyes`).
//! - *From the same camera* means this frame's, for both.
//! - *What differs* is read from the **depth buffer**, not the colours: a
//!   pixel's depth is where the surface is, so two depths along one ray
//!   give a distance in blocks, where two colours give only "different".
//!
//! Per pixel whose depth changed ([`moved_at`]), the surface's displacement
//! in blocks is the smaller of
//!
//! 1. the **height between the two surface points** on the pixel's ray --
//!    exact for a top face that rose or sank (the morph, a slide, a swap to
//!    another level's height), and for a wall that moved along the ray;
//! 2. the **drop**: how far the nearer point falls, straight down, before
//!    it meets the other frame's surface. A ridge that got one block lower
//!    uncovers ground hundreds of blocks behind it, so (1) is as large as
//!    the gap behind the ridge; the drop is the one block.
//!
//! and its size on screen is that many blocks at the nearer depth
//! ([`View::px_per_block`]). The smaller of the two never overstates: it
//! is a lower bound where the two disagree.
//!
//! A pixel that moved [`jump_blocks`] or more in one frame is a **jump** --
//! a swap, or its quarter-second slide (`cubara_render::FADE`: 8 blocks a
//! second). Less is a **shift**: the distance morph, which at the flying
//! speed moves a vertex its whole way in a second or more.
//!
//! # What a run of it is
//!
//! The flight's line at the flight's speed, a frame every `1 / fps`
//! seconds of it, **streamed until nothing is left to load at every
//! frame** ([`measure`]). So the swaps land on the frame the selection
//! asks for them, as on a machine that is never late, and the numbers are
//! the same on a busy machine as on an idle one. What a slow machine adds
//! -- swaps arriving late -- is `--bench flight`'s `SWAP LAG`.
//!
//! # What is not in it
//!
//! - A displacement along the ray's own direction moves nothing on that
//!   pixel; and a wall seen from below that got shorter is counted by the
//!   height between the points, which is less than what its top edge moved.
//! - What the renderer selects from the camera itself, with no streaming
//!   state behind it, is the same in both drawings and so not counted: the
//!   far trees' reach, the seal pushes. Neither is at the rings.
//! - Colour. A swap that changes a block's colour and not its place reads
//!   zero here (`POPS` counts those).
//! - Pixels are judged one by one, so a dithered cross-fade between two
//!   levels would read as each pixel jumping once, on the frame its mask
//!   flips: the same jump sizes as a hard cut, spread over the fade.

use std::path::Path;
use std::time::{Duration, Instant};

use cubara_render::Frame;

use crate::flight::{eye_at, save, Flight, Streamed};

/// The speed, in blocks a second, from which a pixel's motion is a jump.
/// **Chosen**: half the slide's speed (one block in half of
/// `cubara_render::FADE`, 8 blocks a second), so a slide is a jump whatever
/// the frame rate; the distance morph moves a vertex one block over its
/// band (32 blocks or more of flight: 0.75 blocks a second at the flying
/// speed), so it takes a step of five blocks or more between two levels
/// for a morph to count as one.
pub const JUMP_BLOCKS_PER_SECOND: f32 = 4.0;

/// The least a pixel must move in one frame to count at all, in pixels: a
/// thousandth, 0.06 pixels a second at 60 frames. Not for noise -- two
/// drawings of the same nodes from the same camera have the same depths,
/// bit for bit -- but so a change nobody could see is not "land moving".
pub const MIN_PX: f32 = 1.0 / 1024.0;

/// How far the drop looks, in blocks: a pixel whose surface is nowhere
/// within this under the nearer point (a node gone, sky where land was)
/// moved this much.
pub const MAX_DROP: f32 = 16.0;

/// The drop's step, in blocks.
const DROP_STEP: f32 = 0.25;

/// The height between the two points from which the drop is worked out at
/// all, in blocks: under it the height is taken as it is, and at most this
/// much too large -- a quarter of the least jump at 60 frames a second, so
/// it cannot make one of a shift. A morph's shift in one frame is under it.
const DROP_FROM: f32 = 1.0 / 64.0;

/// How much the heights of two pixels, one above the other, may differ and
/// still be one top face, in blocks.
const FLAT: f32 = 0.02;

/// How much nearer than the other frame's surface a dropping point may be
/// and still have met it, as a share of that surface's depth: a pixel's
/// depth is its centre's, and the point lands anywhere in it.
const DROP_SLACK: f32 = 2.0e-3;

/// The outer edges of the distance bands the motion is split over, in
/// blocks of depth; the last band is everything beyond.
pub const BAND_EDGES: [f32; 5] = [96.0, 192.0, 384.0, 768.0, 1536.0];

/// A pixel moves this many blocks or more in one frame at `fps`: a jump.
pub fn jump_blocks(fps: u32) -> f32 {
    JUMP_BLOCKS_PER_SECOND / fps.max(1) as f32
}

/// The camera both depth frames were drawn from: the renderer's own
/// projection (`look_at_rh` with `Y` up, `cubara_render::FOV_Y_DEGREES`),
/// as [`crate::flight::pixel_ray`] has it. Points are relative to the eye.
#[derive(Clone, Copy, Debug)]
pub struct View {
    forward: glam::Vec3,
    right: glam::Vec3,
    up: glam::Vec3,
    width: u32,
    height: u32,
    /// The tangent of half the field of view, across and up.
    tan: (f32, f32),
}

impl View {
    pub fn new(look: [f32; 3], width: u32, height: u32) -> Self {
        let forward = glam::Vec3::from(look).normalize_or(glam::Vec3::X);
        let right = forward.cross(glam::Vec3::Y).normalize_or(glam::Vec3::Z);
        let up = right.cross(forward);
        let tan_y = (cubara_render::FOV_Y_DEGREES / 2.0).to_radians().tan();
        let aspect = width as f32 / height.max(1) as f32;
        Self {
            forward,
            right,
            up,
            width,
            height,
            tan: (tan_y * aspect, tan_y),
        }
    }

    /// The ray through the centre of pixel `(x, y)`, one block long along
    /// the camera's forward axis: times a depth, the point at that depth.
    pub fn ray(&self, x: u32, y: u32) -> glam::Vec3 {
        let ndc_x = (x as f32 + 0.5) / self.width as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (y as f32 + 0.5) / self.height as f32 * 2.0;
        self.forward + self.right * (ndc_x * self.tan.0) + self.up * (ndc_y * self.tan.1)
    }

    /// The pixel `point` (relative to the eye) is drawn on, and its depth;
    /// `None` behind the camera or off the screen.
    pub fn project(&self, point: glam::Vec3) -> Option<(u32, u32, f32)> {
        let depth = point.dot(self.forward);
        if depth <= 0.0 {
            return None;
        }
        let ndc_x = point.dot(self.right) / (depth * self.tan.0);
        let ndc_y = point.dot(self.up) / (depth * self.tan.1);
        let x = ((ndc_x + 1.0) * 0.5 * self.width as f32).floor();
        let y = ((1.0 - ndc_y) * 0.5 * self.height as f32).floor();
        let on = x >= 0.0 && y >= 0.0 && x < self.width as f32 && y < self.height as f32;
        on.then_some((x as u32, y as u32, depth))
    }

    /// How many pixels one block is, seen side on at `depth`.
    pub fn px_per_block(&self, depth: f32) -> f32 {
        self.height as f32 / (2.0 * self.tan.1 * depth)
    }
}

/// What one pixel's surface did between two frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    /// How far the surface moved, in blocks.
    pub blocks: f32,
    /// The same on screen, in pixels: `blocks` at the nearer depth.
    pub px: f32,
    /// The nearer of the two depths, in blocks.
    pub depth: f32,
}

/// What pixel `(x, y)`'s surface did between the depth frames `before` and
/// `after` of one `view` (depths in blocks along the camera's forward axis,
/// infinite where nothing was drawn -- `Renderer::read_depth`); `None`
/// where it did not move [`MIN_PX`]. The module's doc has the rule.
pub fn moved_at(view: &View, before: &[f32], after: &[f32], x: u32, y: u32) -> Option<Moved> {
    let i = (y * view.width + x) as usize;
    let (a, b) = (before[i], after[i]);
    if a == b {
        return None;
    }
    // The nearer point hangs in front of the other frame's surface.
    let (near, far, other) = if a < b { (a, b, after) } else { (b, a, before) };
    let ray = view.ray(x, y);
    // The height between the two points on this ray; infinite against sky.
    let height = if far.is_finite() {
        (far - near) * ray.y.abs()
    } else {
        f32::INFINITY
    };
    let blocks = if height > DROP_FROM {
        height.min(drop_onto(view, other, ray * near).unwrap_or(MAX_DROP))
    } else {
        height
    };
    let px = blocks * view.px_per_block(near);
    (px >= MIN_PX).then_some(Moved {
        blocks,
        px,
        depth: near,
    })
}

/// How far `point` (relative to the eye) falls, straight down, before it
/// is on or under the surface `depths` shows, a [`DROP_STEP`] at a time.
/// `None` when it leaves the screen first, or has met nothing after
/// [`MAX_DROP`].
///
/// **As exactly as the frame can say.** A pixel's depth is its centre's,
/// and the point lands anywhere in the pixel.
///
/// - Where it lands on a **top face** ([`on_a_top`]) that does not matter:
///   the face's height is the same all over the pixel. The point has met
///   it when it is no higher (and no nearer than the face reaches inside
///   that pixel, [`top_reach`] -- a plateau far behind it is not under
///   it), and it fell the height down to it: a ridge the morph lowered a
///   hundredth of a block moved a hundredth, though its edge crossed a
///   whole pixel.
/// - Where it lands on a **wall**, it has met it when it is no nearer than
///   the pixel's depth, less [`DROP_SLACK`]; a depth says nothing finer
///   than the step there, and the fall is the step before -- the least it
///   can have been, so a wall's edge is never counted as moving further
///   than it did.
fn drop_onto(view: &View, depths: &[f32], point: glam::Vec3) -> Option<f32> {
    let steps = (MAX_DROP / DROP_STEP) as u32;
    for k in 1..=steps {
        let fall = k as f32 * DROP_STEP;
        let fallen = point - glam::Vec3::Y * fall;
        let (x, y, depth) = view.project(fallen)?;
        let there = depths[(y * view.width + x) as usize];
        let least = fall - DROP_STEP;
        match on_a_top(view, depths, x, y) {
            Some(top) => {
                let reach = top_reach(view, x, y, there) + there * DROP_SLACK;
                if fallen.y <= top + ON_TOP && depth >= there - reach {
                    return Some((point.y - top).abs().clamp(least, fall));
                }
            }
            None if depth >= there * (1.0 - DROP_SLACK) => return Some(least),
            None => {}
        }
    }
    None
}

/// How much a dropping point may be above a top face and be on it, in
/// blocks: the arithmetic's own error at a few hundred blocks.
const ON_TOP: f32 = 1.0e-3;

/// How far either side of its centre's depth a top face reaches inside
/// pixel `(x, y)`, whose centre shows it at depth `there`: half of what
/// one pixel more of slope adds. Seen at a grazing angle, a pixel holds
/// blocks of it.
fn top_reach(view: &View, x: u32, y: u32, there: f32) -> f32 {
    let slope = view.ray(x, y).y.abs().max(1.0e-3);
    0.5 * there / (slope * view.px_per_block(1.0))
}

/// The height (relative to the eye) of the top face pixel `(x, y)` of
/// `depths` shows, if it shows one: the pixel above or below it is at the
/// same height, within [`FLAT`]. A wall's pixels are each at their own.
fn on_a_top(view: &View, depths: &[f32], x: u32, y: u32) -> Option<f32> {
    let height_at = |y: u32| view.ray(x, y).y * depths[(y * view.width + x) as usize];
    let here = height_at(y);
    let level = |other: u32| (height_at(other) - here).abs() < FLAT;
    let above = y > 0 && level(y - 1);
    let below = y + 1 < view.height && level(y + 1);
    (above || below).then_some(here)
}

/// One class of motion -- the shifts, or the jumps -- over a frame or a
/// run: how many pixels, and how far they moved together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Class {
    /// Pixels that moved (over a run: pixel-frames).
    pub pixels: u64,
    /// The pixels they moved, summed.
    pub px: f64,
}

impl Class {
    fn add(&mut self, px: f32) {
        self.pixels += 1;
        self.px += f64::from(px);
    }

    fn merge(&mut self, other: Class) {
        self.pixels += other.pixels;
        self.px += other.px;
    }
}

/// What the land did in one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameMotion {
    /// Pixels showing land in either drawing.
    pub land: u32,
    pub shifts: Class,
    pub jumps: Class,
    /// The furthest one pixel moved, in pixels.
    pub max_px: f32,
}

impl FrameMotion {
    pub fn moved(&self) -> u64 {
        self.shifts.pixels + self.jumps.pixels
    }
}

/// Eighths of an octave: a histogram bin is 9% wide.
const BINS_PER_OCTAVE: f32 = 8.0;
/// The histogram's first bin starts at `2^-10` pixels ([`MIN_PX`]) ...
const FIRST_OCTAVE: f32 = -10.0;
/// ... and its last ends at `2^12`: more pixels than a screen is tall.
const BINS: usize = 22 * 8;

/// How far pixels moved, counted in bins of an eighth of an octave: the
/// percentiles of hundreds of millions of pixel-frames without keeping
/// them. A percentile is its bin's middle, so within 5%.
#[derive(Clone, Debug, PartialEq)]
pub struct PxHistogram {
    bins: Vec<u64>,
    total: u64,
    max: f32,
}

impl Default for PxHistogram {
    fn default() -> Self {
        Self {
            bins: vec![0; BINS],
            total: 0,
            max: 0.0,
        }
    }
}

impl PxHistogram {
    pub fn add(&mut self, px: f32) {
        let at = ((px.max(MIN_PX).log2() - FIRST_OCTAVE) * BINS_PER_OCTAVE).floor();
        self.bins[(at.max(0.0) as usize).min(BINS - 1)] += 1;
        self.total += 1;
        self.max = self.max.max(px);
    }

    #[cfg(test)]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The furthest, exactly.
    pub fn max(&self) -> f32 {
        self.max
    }

    /// The value `share` of the way up (0.5: the median), to its bin's
    /// middle -- never more than the largest seen. 0 for no values.
    pub fn percentile(&self, share: f64) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        let rank = (self.total as f64 * share).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (i, &n) in self.bins.iter().enumerate() {
            seen += n;
            if seen >= rank {
                let middle = FIRST_OCTAVE + (i as f32 + 0.5) / BINS_PER_OCTAVE;
                return 2f32.powf(middle).min(self.max);
            }
        }
        self.max
    }
}

/// Everything a run adds up: per frame, per class, per distance band.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub frames: Vec<FrameMotion>,
    /// Every moving pixel-frame's pixels, and each class's.
    pub all: PxHistogram,
    pub shifts: PxHistogram,
    pub jumps: PxHistogram,
    /// Jumping pixel-frames that moved a whole pixel or more.
    pub jumps_over_a_pixel: u64,
    /// Per distance band ([`BAND_EDGES`], then beyond): its shifts and
    /// its jumps.
    pub bands: [(Class, Class); BAND_EDGES.len() + 1],
}

/// The distance band a depth is in ([`BAND_EDGES`]).
pub fn band_of(depth: f32) -> usize {
    BAND_EDGES
        .iter()
        .position(|&edge| depth < edge)
        .unwrap_or(BAND_EDGES.len())
}

impl Tally {
    /// Add one frame: the two drawings' depths from `view`, a pixel moving
    /// `jump` blocks or more a jump ([`jump_blocks`]).
    pub fn push(&mut self, view: &View, before: &[f32], after: &[f32], jump: f32) -> FrameMotion {
        let mut frame = FrameMotion::default();
        for y in 0..view.height {
            for x in 0..view.width {
                let i = (y * view.width + x) as usize;
                if before[i].is_finite() || after[i].is_finite() {
                    frame.land += 1;
                }
                let Some(m) = moved_at(view, before, after, x, y) else {
                    continue;
                };
                let band = &mut self.bands[band_of(m.depth)];
                self.all.add(m.px);
                if m.blocks >= jump {
                    frame.jumps.add(m.px);
                    band.1.add(m.px);
                    self.jumps.add(m.px);
                    self.jumps_over_a_pixel += u64::from(m.px >= 1.0);
                } else {
                    frame.shifts.add(m.px);
                    band.0.add(m.px);
                    self.shifts.add(m.px);
                }
                frame.max_px = frame.max_px.max(m.px);
            }
        }
        self.frames.push(frame);
        frame
    }
}

/// What [`picture`] paints a pixel that shows nothing, land that stood
/// still, a jump of under a pixel and a jump of a pixel or more; a shift is
/// green, brighter the further it moved ([`shift_colour`]).
const SKY: [u8; 4] = [0, 0, 0, 255];
const STILL: [u8; 4] = [48, 48, 48, 255];
const SMALL_JUMP: [u8; 4] = [255, 160, 0, 255];
const JUMP: [u8; 4] = [255, 0, 0, 255];

/// A shift of `px` pixels in one frame: dark green for the least, full
/// green from a quarter of a pixel.
fn shift_colour(px: f32) -> [u8; 4] {
    [0, 96 + (159.0 * (px * 4.0).min(1.0)) as u8, 0, 255]
}

/// One frame's motion as a picture, for looking at what was counted: which
/// pixels shifted, which jumped, which stood still.
pub fn picture(view: &View, before: &[f32], after: &[f32], jump: f32) -> Frame {
    let mut pixels = Vec::with_capacity(before.len() * 4);
    for y in 0..view.height {
        for x in 0..view.width {
            let i = (y * view.width + x) as usize;
            let colour = match moved_at(view, before, after, x, y) {
                Some(m) if m.blocks >= jump && m.px >= 1.0 => JUMP,
                Some(m) if m.blocks >= jump => SMALL_JUMP,
                Some(m) => shift_colour(m.px),
                None if before[i].is_finite() || after[i].is_finite() => STILL,
                None => SKY,
            };
            pixels.extend_from_slice(&colour);
        }
    }
    Frame {
        width: view.width,
        height: view.height,
        pixels,
    }
}

/// What a run of the measure found.
#[derive(Clone, Debug)]
pub struct MotionReport {
    pub tally: Tally,
    pub size: (u32, u32),
    pub fps: u32,
    /// The run's own words for what was flown: the rings, the morph, the
    /// slide, whether the level of detail was frozen.
    pub flown: String,
    /// Frames whose streaming had not settled when [`measure`] gave up
    /// waiting for it: 0, or the run is not what it says.
    pub unsettled: u32,
}

impl MotionReport {
    /// The `LOD MOTION` line.
    pub fn line(&self) -> String {
        let t = &self.tally;
        let frames = t.frames.len().max(1) as f64;
        let seconds = frames / f64::from(self.fps.max(1));
        let per_second = |n: u64| n as f64 / seconds;
        let (mut shifts, mut jumps) = (Class::default(), Class::default());
        let mut land = 0u64;
        for f in &t.frames {
            shifts.merge(f.shifts);
            jumps.merge(f.jumps);
            land += u64::from(f.land);
        }
        let moved = shifts.pixels + jumps.pixels;
        let moving_frames = t.frames.iter().filter(|f| f.moved() > 0).count();
        let jump_frames = t.frames.iter().filter(|f| f.jumps.pixels > 0).count();
        let bands = |pick: fn(&(Class, Class)) -> Class| {
            t.bands
                .iter()
                .map(|b| format!("{:.0}", per_second(pick(b).pixels)))
                .collect::<Vec<_>>()
                .join("/")
        };
        let edges = BAND_EDGES
            .iter()
            .map(|e| format!("<{e:.0}"))
            .collect::<Vec<_>>()
            .join(" ");
        let unsettled = if self.unsettled > 0 {
            format!(", {} FRAMES NOT SETTLED", self.unsettled)
        } else {
            String::new()
        };
        format!(
            "LOD MOTION: {} frames at {} fps, {}x{}, {}{unsettled} | \
             moved px/frame p50/p99/max {:.3}/{:.3}/{:.3} | \
             moving land {:.0} pixel-frames/s ({:.3}% of the land a frame, on {:.0}% of \
             frames) | \
             SHIFTS (under {:.3} blocks a frame): {:.0} pixel-frames/s, px/frame p50/p99 \
             {:.3}/{:.3}, travel {:.0} px/s | \
             JUMPS (that or more): {:.0} pixel-frames/s on {} frames, px p50/p99/max \
             {:.3}/{:.3}/{:.3}, a pixel or more {:.0} pixel-frames/s, travel {:.0} px/s | \
             BY DEPTH (blocks) {edges} beyond: shifts {} jumps {} pixel-frames/s",
            t.frames.len(),
            self.fps,
            self.size.0,
            self.size.1,
            self.flown,
            t.all.percentile(0.5),
            t.all.percentile(0.99),
            t.all.max(),
            per_second(moved),
            moved as f64 * 100.0 / land.max(1) as f64,
            moving_frames as f64 * 100.0 / frames,
            jump_blocks(self.fps),
            per_second(shifts.pixels),
            t.shifts.percentile(0.5),
            t.shifts.percentile(0.99),
            shifts.px / seconds,
            per_second(jumps.pixels),
            jump_frames,
            t.jumps.percentile(0.5),
            t.jumps.percentile(0.99),
            t.jumps.max(),
            per_second(t.jumps_over_a_pixel),
            jumps.px / seconds,
            bands(|b| b.0),
            bands(|b| b.1),
        )
    }
}

/// How long one frame of [`measure`] may wait for its streaming to settle.
const PATIENCE: Duration = Duration::from_secs(60);

/// Fly `flight`'s line a frame every `1 / fps` seconds of it, each frame
/// streamed until nothing is left to load, and measure what the level of
/// detail moved on each (the module's doc). With `frozen`, the level of
/// detail stays the start's -- streaming centre and morph eye both --
/// while the camera flies: the measure's zero, since then nothing but the
/// camera moves. `None` without a GPU.
///
/// With `frames`, the frame with the most jumping pixels and the frame
/// with the most moving ones are written there as [`picture`]s
/// (`motion-most-jumps-tNN.NN.png`, `motion-most-moving-tNN.NN.png`).
pub fn measure(flight: &Flight, frozen: bool, frames: Option<&Path>) -> Option<MotionReport> {
    let mut s = Streamed::new(flight, false)?;
    s.renderer.enable_depth_readback();
    s.settle(flight, flight.start);
    let (width, height) = flight.size;
    let view = View::new(flight.look, width, height);
    let fps = flight.fps.max(1);
    let step = Duration::from_secs_f64(1.0 / f64::from(fps));
    let jump = jump_blocks(fps);
    let lod_eyes = |eye: [f32; 3]| Some([glam::Vec3::from(eye).as_dvec3(); 4]);
    let mut tally = Tally::default();
    let mut unsettled = 0u32;
    // The two frames kept for their pictures: the count that won, when, and
    // the depths.
    type Kept = Option<(u64, f32, Vec<f32>, Vec<f32>)>;
    let (mut most_jumps, mut most_moving): (Kept, Kept) = (None, None);
    // The eye the frame before took its level of detail from.
    let mut last = flight.start;
    for n in 1..=(flight.seconds * fps as f32).floor() as u32 {
        let t = n as f32 / fps as f32;
        let camera = eye_at(flight, t);
        let lod_eye = if frozen { flight.start } else { camera };
        // The frame before's level of detail, from this frame's camera.
        s.renderer.hold_streaming(true);
        s.renderer.set_morph_eyes(lod_eyes(last));
        s.draw(flight, camera);
        let before = s.renderer.read_depth()?;
        s.renderer.hold_streaming(false);
        // This frame's own. Frozen, its morph is still the start's.
        s.renderer
            .set_morph_eyes(frozen.then(|| lod_eyes(lod_eye)).flatten());
        s.frame_at(flight, lod_eye, camera, step);
        let waiting = Instant::now();
        while !s.streamed() {
            if waiting.elapsed() > PATIENCE {
                unsettled += 1;
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
            // The same frame again, no time passed: only what has loaded
            // since is new in it.
            s.frame_at(flight, lod_eye, camera, Duration::ZERO);
        }
        let after = s.renderer.read_depth()?;
        let frame = tally.push(&view, &before, &after, jump);
        if frame.moved() > 0 {
            log::debug!(
                "lod motion: t {t:5.2} s: {} shifting, {} jumping of {} land px, max {:.2} px",
                frame.shifts.pixels,
                frame.jumps.pixels,
                frame.land,
                frame.max_px
            );
        }
        if frames.is_some() {
            let beats = |kept: &Kept, n: u64| n > kept.as_ref().map_or(0, |k| k.0);
            if beats(&most_jumps, frame.jumps.pixels) {
                most_jumps = Some((frame.jumps.pixels, t, before.clone(), after.clone()));
            }
            if beats(&most_moving, frame.moved()) {
                most_moving = Some((frame.moved(), t, before, after));
            }
        }
        last = lod_eye;
    }
    if let Some(dir) = frames {
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::error!("lod motion: could not create {}: {e}", dir.display());
        }
        for (name, kept) in [("jumps", most_jumps), ("moving", most_moving)] {
            if let Some((_, t, before, after)) = kept {
                let path = dir.join(format!("motion-most-{name}-t{t:05.2}.png"));
                save(&path, &picture(&view, &before, &after, jump));
            }
        }
    }
    let flown = format!(
        "rings {}, morph {}, slide {} ms{}",
        flight.rings,
        if flight.morph { "on" } else { "off" },
        flight.swap_fade.as_millis(),
        if frozen {
            ", LEVEL OF DETAIL FROZEN at the start's"
        } else {
            ""
        }
    );
    Some(MotionReport {
        tally,
        size: flight.size,
        fps,
        flown,
        unsettled,
    })
}

/// `--lod-motion [only|frozen]`, as `--bench flight` takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// No flag: the flight alone, as ever.
    No,
    /// `--lod-motion`: the flight, then the measure.
    Also,
    /// `--lod-motion only`: the measure alone.
    Only,
    /// `--lod-motion frozen`: the measure alone, the level of detail kept
    /// at the start's while the camera flies -- its zero.
    Frozen,
}

impl Ask {
    /// What `args` ask for; an error for a value that is not one of the
    /// two words (another flag after it is no value).
    pub fn of_args(args: &[String]) -> Result<Self, String> {
        let Some(i) = args.iter().position(|a| a == "--lod-motion") else {
            return Ok(Self::No);
        };
        match args.get(i + 1).map(String::as_str) {
            None => Ok(Self::Also),
            Some(flag) if flag.starts_with("--") => Ok(Self::Also),
            Some("only") => Ok(Self::Only),
            Some("frozen") => Ok(Self::Frozen),
            Some(other) => Err(format!(
                "--lod-motion takes nothing, `only` or `frozen`, not `{other}`"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 96;
    const H: u32 = 54;

    /// A world of steps running across the view: `(from_x, top)` says the
    /// ground from `from_x` on (until the next step) has its top at `top`;
    /// before the first step there is no ground. Its depth frame from
    /// `eye`, for a `view` looking along +x: per pixel, where the ray
    /// first meets a step's wall or top.
    fn depths(view: &View, eye: glam::Vec3, steps: &[(f32, f32)]) -> Vec<f32> {
        let mut out = Vec::with_capacity((view.width * view.height) as usize);
        for y in 0..view.height {
            for x in 0..view.width {
                let ray = view.ray(x, y);
                assert!(ray.x > 0.0, "the test world is seen looking along +x");
                let mut hit = f32::INFINITY;
                for (k, &(from, top)) in steps.iter().enumerate() {
                    let to = steps.get(k + 1).map_or(f32::INFINITY, |s| s.0);
                    // Where the ray enters this step's span, and its height there.
                    let enter = ((from - eye.x) / ray.x).max(0.0);
                    let at = eye.y + ray.y * enter;
                    if at <= top {
                        // Its wall (or, for the span the eye is over, in it).
                        hit = enter;
                        break;
                    }
                    if ray.y < 0.0 {
                        let down = (top - eye.y) / ray.y;
                        if eye.x + ray.x * down < to {
                            hit = down;
                            break;
                        }
                    }
                }
                out.push(hit);
            }
        }
        out
    }

    fn view() -> View {
        View::new([1.0, 0.0, 0.0], W, H)
    }

    const EYE: glam::Vec3 = glam::vec3(0.0, 20.0, 0.0);

    fn close(a: f32, b: f32, within: f32) -> bool {
        (a - b).abs() <= within
    }

    /// Every pixel that moved between `before` and `after`.
    fn all_moved(v: &View, before: &[f32], after: &[f32]) -> Vec<Moved> {
        let mut out = Vec::new();
        for y in 0..v.height {
            for x in 0..v.width {
                out.extend(moved_at(v, before, after, x, y));
            }
        }
        out
    }

    /// The view's rays are the flight's own pixel rays, and projecting a
    /// point on one gives the pixel and the depth back.
    #[test]
    fn a_ray_and_its_projection_invert_each_other() {
        let look = [1.0, -0.15, 0.3];
        let v = View::new(look, 320, 180);
        for (x, y) in [(0, 0), (319, 179), (160, 90), (17, 133)] {
            let ray = v.ray(x, y);
            let theirs = glam::Vec3::from(crate::flight::pixel_ray(look, 320, 180, x, y));
            assert!(ray.normalize().distance(theirs) < 1e-5, "({x}, {y})");
            assert!(close(ray.dot(v.forward), 1.0, 1e-5));
            assert_eq!(v.project(ray * 37.5).map(|p| (p.0, p.1)), Some((x, y)));
            assert!(close(v.project(ray * 37.5).unwrap().2, 37.5, 1e-3));
        }
        assert_eq!(v.project(-v.forward), None, "behind the camera");
        assert_eq!(v.project(v.forward + v.up * 10.0), None, "off the screen");
        // One block side on at 100 blocks, on a 180-row screen of 60
        // degrees: 90 / tan 30 / 100 pixels.
        assert!(close(v.px_per_block(100.0), 1.5588, 1e-3));
    }

    /// **The measure's zero**: two drawings of the same ground from the
    /// same camera move nothing -- flat ground, steps, a ridge against
    /// the sky.
    #[test]
    fn the_same_surface_twice_moves_nothing() {
        let v = view();
        for steps in [
            vec![(-1000.0, 0.0)],
            vec![(-1000.0, 0.0), (60.0, 3.0), (90.0, 1.0), (140.0, 12.0)],
            vec![(-1000.0, 0.0), (100.0, 25.0), (104.0, -50.0)],
        ] {
            let d = depths(&v, EYE, &steps);
            let mut tally = Tally::default();
            let frame = tally.push(&v, &d, &d, jump_blocks(60));
            assert!(frame.land > 0);
            assert_eq!(frame.moved(), 0);
            assert_eq!(tally.all.total(), 0);
        }
    }

    /// Flat ground that rises: every pixel of it moved by the rise, in
    /// blocks, and by that many blocks at its depth in pixels -- a morph's
    /// hundredth of a block as exactly as a swap's whole one.
    #[test]
    fn ground_that_rises_moved_by_the_rise_at_every_pixel() {
        let v = view();
        let before = depths(&v, EYE, &[(-1000.0, 0.0)]);
        for rise in [0.01, 0.4, 1.0, 3.0] {
            let after = depths(&v, EYE, &[(-1000.0, rise)]);
            let moved = all_moved(&v, &before, &after);
            // The lower half of the screen is ground; a hundredth of a
            // block is under `MIN_PX` on its last rows before the horizon
            // (past 0.01 * 46.8 / MIN_PX = 479 blocks), and nowhere else.
            let ground = (W * H / 2) as usize;
            if rise > 0.01 {
                assert_eq!(moved.len(), ground, "rise {rise}");
            } else {
                assert!(moved.len() > ground * 9 / 10 && moved.len() < ground);
                assert!(moved.iter().all(|m| m.depth < 480.0));
            }
            let back_too = moved.len();
            for m in moved {
                assert!(
                    close(m.blocks, rise, 0.02 * rise + 1e-4),
                    "rise {rise}: {m:?}"
                );
                assert!(close(m.px, m.blocks * v.px_per_block(m.depth), 1e-4));
            }
            // And sinking back is the same motion.
            let back = all_moved(&v, &after, &before);
            assert_eq!(back.len(), back_too);
            assert!(back
                .iter()
                .all(|m| close(m.blocks, rise, 0.02 * rise + 1e-4)));
        }
    }

    /// **A ridge one block lower moved one block**, not the hundreds of
    /// blocks to the ground its top uncovers: the drop, not the gap.
    #[test]
    fn a_ridge_that_sinks_moved_by_its_own_height_not_the_gap_behind_it() {
        let v = view();
        // A ridge 60 blocks ahead, its top ten under the eye; ground far
        // below behind it, so its top's pixels show ground ~500 blocks on.
        let ridge = |top: f32| vec![(-1000.0, -40.0), (60.0, top), (100.0, -40.0)];
        let before = depths(&v, EYE, &ridge(10.0));
        let after = depths(&v, EYE, &ridge(8.0));
        let moved = all_moved(&v, &before, &after);
        assert!(!moved.is_empty());
        // The gap behind the ridge is far more than its two blocks ...
        let i = moved_pixel(&v, &before, &after);
        assert!((after[i] - before[i]) > 100.0, "{}", after[i] - before[i]);
        // ... and no pixel moved further than them: the pixels that are its
        // top in both, and those that were its top and show the ground
        // behind now, by exactly them; the strip of its front wall that
        // shows its top now, by less.
        let most = moved.iter().map(|m| m.blocks).fold(0.0, f32::max);
        assert!(close(most, 2.0, 1e-3), "{most}");
        let by_all = moved.iter().filter(|m| close(m.blocks, 2.0, 1e-3)).count();
        assert!(by_all * 3 > moved.len(), "{by_all} of {}", moved.len());
        let uncovered = (0..before.len())
            .filter(|&i| after[i] - before[i] > 100.0)
            .map(|i| (i as u32 % W, i as u32 / W));
        for (x, y) in uncovered {
            let m = moved_at(&v, &before, &after, x, y).expect("it moved");
            assert!(close(m.blocks, 2.0, 1e-3), "({x}, {y}): {m:?}");
        }
    }

    /// **A ridge the morph lowers a hundredth of a block shifts a
    /// hundredth**, though the pixels its edge crosses change to ground
    /// hundreds of blocks away: the drop is exact on a top face, not the
    /// step it is searched in. A quarter of a block would have made a
    /// jump of every such pixel, on every frame of a morph.
    #[test]
    fn a_ridge_that_sinks_a_hundredth_shifts_a_hundredth() {
        let v = View::new([1.0, 0.0, 0.0], 480, 270);
        let ridge = |top: f32| vec![(-1000.0, -40.0), (60.0, top), (100.0, -40.0)];
        // The ridge's far edge 0.005 blocks above where row 155's rays pass
        // it, so that row sees its top before and the ground behind after.
        let top = EYE.y + v.ray(0, 155).y * 100.0 + 0.005;
        let before = depths(&v, EYE, &ridge(top));
        let after = depths(&v, EYE, &ridge(top - 0.01));
        let moved = all_moved(&v, &before, &after);
        assert!(!moved.is_empty());
        let i = moved_pixel(&v, &before, &after);
        assert_eq!(i as u32 / 480, 155);
        assert!((after[i] - before[i]) > 100.0, "an edge pixel changed");
        // That pixel is among them: it moved the hundredth, at the ridge's
        // depth, not the ground's behind it.
        let edge = moved_at(&v, &before, &after, i as u32 % 480, 155).expect("it moved");
        assert!(close(edge.blocks, 0.01, 1e-3), "{edge:?}");
        assert_eq!(edge.depth, before[i]);
        for m in &moved {
            assert!(close(m.blocks, 0.01, 1e-3), "{m:?}");
            assert!(m.blocks < jump_blocks(60));
        }
    }

    /// The first pixel that moved between two frames.
    fn moved_pixel(v: &View, before: &[f32], after: &[f32]) -> usize {
        (0..(v.width * v.height) as usize)
            .filter(|&i| before[i] != after[i])
            .max_by(|&a, &b| {
                (after[a] - before[a])
                    .abs()
                    .total_cmp(&(after[b] - before[b]).abs())
            })
            .expect("something moved")
    }

    /// Land that is gone -- sky where a wall was, with nothing under it --
    /// moved the most the drop looks for, and no more.
    #[test]
    fn land_that_vanished_moved_the_most_the_drop_looks_for() {
        let v = view();
        let before = depths(&v, EYE, &[(80.0, 1000.0)]);
        let after = vec![f32::INFINITY; before.len()];
        let moved = all_moved(&v, &before, &after);
        assert_eq!(moved.len(), (W * H) as usize);
        assert!(moved.iter().all(|m| m.blocks == MAX_DROP));
        assert!(moved.iter().all(|m| close(m.depth, 80.0, 1e-3)));
    }

    /// **A wall that got lower, under an overhang far behind it**: its top
    /// edge moved by what it lost, to within the step the drop is searched
    /// in and never more than it.
    ///
    /// - The pixels it uncovered show the overhang's underside, which is
    ///   level like a top face and higher than the dropping point -- but
    ///   tens of blocks behind it, so the point has not met it.
    /// - Where the point meets the wall it is a wall it meets: the fall is
    ///   the step before, the least it can have been.
    #[test]
    fn a_wall_that_sinks_under_a_far_overhang_moved_by_what_it_lost() {
        let v = View::new([1.0, 0.0, 0.0], 480, 270);
        // Relative to the eye: a wall 10 blocks ahead up to `top`, and an
        // underside 12 blocks up everywhere behind it.
        let frame = |top: f32| -> Vec<f32> {
            (0..v.width * v.height)
                .map(|i| {
                    let ray = v.ray(i % v.width, i / v.width);
                    let wall = 10.0 / ray.x;
                    if ray.y * wall <= top {
                        wall
                    } else {
                        12.0 / ray.y
                    }
                })
                .collect()
        };
        let (before, after) = (frame(4.0), frame(2.0));
        let mut uncovered = 0;
        for y in 0..v.height {
            for x in 0..v.width {
                let i = (y * v.width + x) as usize;
                if before[i] == after[i] {
                    continue;
                }
                // The wall's point on this pixel, and how far above the
                // lowered wall it hangs.
                let lost = v.ray(x, y).y * before[i] - 2.0;
                assert!(after[i] - before[i] > 15.0, "the underside is far behind");
                // A pixel is 0.03 blocks high at the wall.
                let Some(m) = moved_at(&v, &before, &after, x, y) else {
                    // Within a step of the new top: the least is nothing.
                    assert!(lost <= DROP_STEP + 0.03, "({x}, {y}): lost {lost}");
                    continue;
                };
                assert!(m.blocks <= lost + 0.03, "({x}, {y}): {m:?}, lost {lost}");
                assert!(
                    m.blocks >= lost - DROP_STEP - 0.03,
                    "({x}, {y}): {m:?}, lost {lost}"
                );
                uncovered += 1;
            }
        }
        assert!(uncovered > 10_000, "{uncovered}");
    }

    /// A wall that did not move is not moved by the ground at its foot
    /// rising: only the ground's pixels, and the strip of wall it covers.
    #[test]
    fn a_wall_that_stands_still_does_not_move() {
        let v = view();
        let before = depths(&v, EYE, &[(-1000.0, 0.0), (80.0, 1000.0)]);
        let after = depths(&v, EYE, &[(-1000.0, 1.0), (80.0, 1000.0)]);
        let mut wall = 0;
        for y in 0..H {
            for x in 0..W {
                let i = (y * W + x) as usize;
                let on_wall = close(before[i], 80.0, 1e-3) && close(after[i], 80.0, 1e-3);
                if on_wall {
                    wall += 1;
                    assert_eq!(moved_at(&v, &before, &after, x, y), None);
                }
            }
        }
        assert!(wall > (W * H / 2) as usize);
        assert!(all_moved(&v, &before, &after)
            .iter()
            .all(|m| m.blocks <= 1.0 + 1e-3));
    }

    /// A pixel that moves [`jump_blocks`] or more in a frame is a jump,
    /// less is a shift; each lands in its own class, histogram and band,
    /// with its pixels.
    #[test]
    fn a_frame_is_split_into_shifts_and_jumps_by_how_far_a_pixel_moved() {
        let v = view();
        let jump = jump_blocks(60);
        assert!(close(jump, 4.0 / 60.0, 1e-6));
        let before = depths(&v, EYE, &[(-1000.0, 0.0)]);
        let ground = u64::from(W * H / 2);

        let mut shifted = Tally::default();
        let just_under = depths(&v, EYE, &[(-1000.0, jump * 0.9)]);
        let f = shifted.push(&v, &before, &just_under, jump);
        assert_eq!((f.shifts.pixels, f.jumps.pixels), (ground, 0));
        assert_eq!(f.land, (W * H / 2));
        assert_eq!(shifted.shifts.total(), ground);
        assert_eq!(shifted.jumps.total(), 0);

        let mut jumped = Tally::default();
        let just_over = depths(&v, EYE, &[(-1000.0, jump * 1.1)]);
        let f = jumped.push(&v, &before, &just_over, jump);
        assert_eq!((f.shifts.pixels, f.jumps.pixels), (0, ground));
        assert_eq!(jumped.jumps.total(), ground);
        assert_eq!(jumped.all.total(), ground);
        // Its pixels are the sum of each pixel's, and the furthest is the
        // nearest ground's.
        let each: f64 = all_moved(&v, &before, &just_over)
            .iter()
            .map(|m| f64::from(m.px))
            .sum();
        assert!((f.jumps.px - each).abs() < 1e-6 * each);
        assert!(close(f.max_px, jumped.jumps.max(), 0.0));
        // Flat ground 20 blocks under the eye fills every band out to the
        // horizon; the pixel-frames of the bands are the frame's.
        let by_band: u64 = jumped.bands.iter().map(|b| b.1.pixels).sum();
        assert_eq!(by_band, ground);
        assert!(jumped.bands.iter().all(|b| b.0.pixels == 0));
        assert!(jumped.bands[0].1.pixels > 0 && jumped.bands[1].1.pixels > 0);
        // None of it a whole pixel: 0.07 blocks, 20 blocks or more away.
        assert_eq!(jumped.jumps_over_a_pixel, 0);

        let mut cut = Tally::default();
        let a_block_up = depths(&v, EYE, &[(-1000.0, 1.0)]);
        cut.push(&v, &before, &a_block_up, jump);
        // A block is a pixel or more out to H / (2 tan 30) = 46.8 blocks.
        let near = all_moved(&v, &before, &a_block_up)
            .iter()
            .filter(|m| m.px >= 1.0)
            .count() as u64;
        assert!(near > 0 && near < ground);
        assert_eq!(cut.jumps_over_a_pixel, near);
    }

    /// The picture paints each pixel by what it did: nothing drawn, still,
    /// shifted, jumped under a pixel, jumped a pixel or more.
    #[test]
    fn the_picture_paints_each_pixel_by_what_it_did() {
        let v = view();
        let jump = jump_blocks(60);
        let before = depths(&v, EYE, &[(-1000.0, 0.0)]);
        let pixel = |f: &Frame, x: u32, y: u32| -> [u8; 4] {
            let i = ((y * W + x) * 4) as usize;
            f.pixels[i..i + 4].try_into().unwrap()
        };
        // Nothing moved: sky above the horizon, still land below it.
        let still = picture(&v, &before, &before, jump);
        assert_eq!((still.width, still.height), (W, H));
        assert_eq!(pixel(&still, 5, 0), SKY);
        assert_eq!(pixel(&still, 5, H - 1), STILL);
        // A hundredth of a block: shifts, brighter nearer the eye.
        let shifted = picture(&v, &before, &depths(&v, EYE, &[(-1000.0, 0.01)]), jump);
        let (near, far) = (pixel(&shifted, 5, H - 1), pixel(&shifted, 5, H * 3 / 4));
        assert_eq!((near[0], near[2]), (0, 0));
        assert!(near[1] > far[1] && far[1] >= 96, "{near:?} {far:?}");
        assert_eq!(pixel(&shifted, 5, 0), SKY);
        // On the last row before the horizon it is under `MIN_PX`: still.
        assert_eq!(pixel(&shifted, 5, H / 2), STILL);
        // A whole block: a jump everywhere, a pixel or more only near by.
        let cut = picture(&v, &before, &depths(&v, EYE, &[(-1000.0, 1.0)]), jump);
        assert_eq!(pixel(&cut, 5, H - 1), JUMP);
        assert_eq!(pixel(&cut, 5, H / 2 + 1), SMALL_JUMP);
    }

    #[test]
    fn a_depth_is_in_the_band_its_edges_say() {
        assert_eq!(band_of(0.0), 0);
        assert_eq!(band_of(95.9), 0);
        assert_eq!(band_of(96.0), 1);
        assert_eq!(band_of(400.0), 3);
        assert_eq!(band_of(1536.0), 5);
        assert_eq!(band_of(f32::INFINITY), 5);
    }

    /// The histogram's percentiles are the values' own to within a bin
    /// (5%), its largest exactly, and nothing of nothing.
    #[test]
    fn the_histograms_percentiles_are_the_values_to_within_a_bin() {
        let mut h = PxHistogram::default();
        assert_eq!((h.percentile(0.5), h.max(), h.total()), (0.0, 0.0, 0));
        // 1,000 values from 0.01 to 10 pixels, evenly.
        for k in 1..=1000 {
            h.add(k as f32 * 0.01);
        }
        assert_eq!(h.total(), 1000);
        assert_eq!(h.max(), 10.0);
        for (share, value) in [(0.01, 0.1), (0.5, 5.0), (0.9, 9.0), (0.99, 9.9)] {
            let got = h.percentile(share);
            assert!(close(got, value, 0.05 * value), "{share}: {got}");
        }
        // The last bin's middle, and never past the largest.
        assert!(close(h.percentile(1.0), 10.0, 0.5) && h.percentile(1.0) <= 10.0);
        // 1.0 is the low edge of its bin, whose middle is 1.044.
        let mut one = PxHistogram::default();
        one.add(1.0);
        assert_eq!(one.percentile(0.5), 1.0, "never past the largest");
        // Values off either end are counted in the end bins.
        h.add(1e-9);
        h.add(1e9);
        assert_eq!(h.total(), 1002);
        assert_eq!(h.max(), 1e9);
    }

    /// The line says what a run found, in the terms the PR's table reads.
    #[test]
    fn the_line_reports_shifts_and_jumps_per_second() {
        let v = view();
        let jump = jump_blocks(60);
        let flat = depths(&v, EYE, &[(-1000.0, 0.0)]);
        let mut tally = Tally::default();
        // 60 frames, a second: 58 still, one shifting, one jumping.
        for _ in 0..58 {
            tally.push(&v, &flat, &flat, jump);
        }
        tally.push(&v, &flat, &depths(&v, EYE, &[(-1000.0, 0.06)]), jump);
        tally.push(&v, &flat, &depths(&v, EYE, &[(-1000.0, 1.0)]), jump);
        let report = MotionReport {
            tally,
            size: (W, H),
            fps: 60,
            flown: "rings 0:10,1:18,2:32,3:64, morph on, slide 250 ms".into(),
            unsettled: 0,
        };
        let line = report.line();
        let ground = W * H / 2;
        for part in [
            "LOD MOTION: 60 frames at 60 fps, 96x54, rings 0:10,1:18,2:32,3:64, morph on, slide 250 ms |"
                .to_string(),
            format!("moving land {} pixel-frames/s", 2 * ground),
            "on 3% of frames".to_string(),
            format!("SHIFTS (under 0.067 blocks a frame): {ground} pixel-frames/s"),
            format!("JUMPS (that or more): {ground} pixel-frames/s on 1 frames"),
            "BY DEPTH (blocks) <96 <192 <384 <768 <1536 beyond: shifts ".to_string(),
        ] {
            assert!(line.contains(&part), "`{part}` is not in:\n{line}");
        }
        assert!(!line.contains("NOT SETTLED"));
        let late = MotionReport {
            unsettled: 2,
            ..report
        };
        assert!(late.line().contains(", 2 FRAMES NOT SETTLED |"));
    }

    /// **The measure on the real renderer**: the owner's low flight for two
    /// seconds -- three chunks, so swaps happen -- three ways.
    ///
    /// - *Frozen* (the camera flies, the level of detail stays the
    ///   start's): nothing moves on any frame. The camera's own motion is
    ///   not in the measure.
    /// - *The game's morph*: land shifts on every frame.
    /// - *`--no-morph`*: the same swaps arrive as jumps -- more of them,
    ///   further -- and next to nothing shifts between them.
    ///
    /// GPU-backed and it settles three worlds:
    /// `cargo test --release -p cubara the_measure_reads -- --ignored --nocapture`.
    #[test]
    #[ignore = "GPU, settles the low flight's start three times: cargo test --release -p cubara the_measure_reads -- --ignored --nocapture"]
    fn the_measure_reads_nothing_frozen_shifts_with_the_morph_and_jumps_without() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let (_, start, look, _) = crate::flight::gate_flight_named("low").expect("a gate flight");
        let flight = |morph: bool| Flight {
            hour: None,
            start,
            look,
            speed: crate::flight::FLY_SPEED,
            seconds: 2.0,
            fps: 60,
            every: 0.25,
            size: (640, 360),
            quality: crate::far_streaming::FarQuality::High,
            far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
            far_trees: true,
            morph,
            transition: cubara_render::Transition::Morph,
            swap_fade: cubara_render::FADE,
            rings: crate::ring_schedule::Rings::GAME,
        };
        let Some(frozen) = measure(&flight(true), true, None) else {
            cubara_render::headless::skip_or_require_gpu(
                "the_measure_reads_nothing_frozen_shifts_with_the_morph_and_jumps_without",
            );
            return;
        };
        println!("{}", frozen.line());
        assert_eq!(frozen.tally.frames.len(), 120);
        assert_eq!(frozen.unsettled, 0);
        assert!(frozen.tally.frames.iter().all(|f| f.land > 10_000));
        assert!(
            frozen.tally.frames.iter().all(|f| f.moved() == 0),
            "the camera's own motion was counted"
        );

        let total = |r: &MotionReport| {
            r.tally
                .frames
                .iter()
                .fold((0u64, 0u64, 0.0), |(s, j, px), f| {
                    (s + f.shifts.pixels, j + f.jumps.pixels, px + f.jumps.px)
                })
        };
        let morph = measure(&flight(true), false, None).expect("a GPU a moment ago");
        println!("{}", morph.line());
        let (morph_shifts, morph_jumps, morph_jump_px) = total(&morph);
        assert_eq!(morph.unsettled, 0);
        let shifting = morph.tally.frames.iter().filter(|f| f.shifts.pixels > 0);
        assert!(
            shifting.count() >= 115,
            "the morph moves land on every frame"
        );
        assert!(morph_shifts > 10 * morph_jumps.max(1_000));

        let cut = measure(&flight(false), false, None).expect("a GPU a moment ago");
        println!("{}", cut.line());
        let (cut_shifts, cut_jumps, cut_jump_px) = total(&cut);
        assert_eq!(cut.unsettled, 0);
        assert!(
            cut_jumps > 2 * morph_jumps,
            "{cut_jumps} against {morph_jumps}"
        );
        assert!(cut_jump_px > 2.0 * morph_jump_px);
        assert!(
            cut_shifts * 5 < morph_shifts,
            "{cut_shifts} against {morph_shifts}"
        );
        let still = cut.tally.frames.iter().filter(|f| f.moved() == 0).count();
        assert!(still > 30, "a hard cut moves nothing between its swaps");
    }

    #[test]
    fn the_flag_takes_nothing_or_one_of_two_words() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(Ask::of_args(&args(&["--bench", "flight"])), Ok(Ask::No));
        assert_eq!(Ask::of_args(&args(&["--lod-motion"])), Ok(Ask::Also));
        assert_eq!(
            Ask::of_args(&args(&["--lod-motion", "--no-morph"])),
            Ok(Ask::Also)
        );
        assert_eq!(
            Ask::of_args(&args(&["--lod-motion", "only"])),
            Ok(Ask::Only)
        );
        assert_eq!(
            Ask::of_args(&args(&["--lod-motion", "frozen"])),
            Ok(Ask::Frozen)
        );
        assert!(Ask::of_args(&args(&["--lod-motion", "onyl"])).is_err());
    }
}
