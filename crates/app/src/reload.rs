//! `--bench reload`: in what order the picture comes back after a jump.
//!
//! The owner, 2026-11-22, after flying far away in Spectator and pressing F4
//! to return to his body: "een verdere laag van het terrein eerder ingeladen
//! was dan een laag die dichterbij was, waardoor je de lagen los van elkaar
//! zag inladen". Leaving Spectator re-centres streaming on the body, which is
//! a jump like `/tp`: everything around the body was unloaded while the
//! camera was away, and has to come back.
//!
//! `--bench flight` cannot see this: it flies a line, and its "loading" share
//! is one number for the whole screen. This measures the order. It loads an
//! eye completely and keeps that frame, jumps the streaming eye
//! [`Reload::away`] blocks off and lets that settle (what the body's
//! surroundings look like to the streamers after a long Spectator flight),
//! jumps back, and then reads every frame until nothing is left to load.
//!
//! Each pixel of the finished frame belongs to one **band**: the voxel level
//! (0 to 3) whose ring draws the ground it shows once loaded, or the far
//! terrain ([`bands`]). Per frame and band, a pixel is a **hole** (nothing
//! drawn where the finished frame shows land), a **stand-in** (something
//! drawn that is not the finished picture: a coarser level, the far terrain
//! over voxel ground) or finished ([`band_shares`]).
//!
//! The owner's symptom is then a frame in which a nearer band still has
//! holes while a farther band is mostly drawn ([`outside_in`]): the horizon
//! standing there with nothing between it and the camera. Loading order
//! done right never shows one -- whatever is drawn far away, something is
//! drawn in front of it.
//!
//! **And whether a frame stalled** (issue #466: a jump of 1,000 to 1,500
//! blocks and back once took one frame of 17 s). Every frame after the jump
//! back is timed phase by phase as `--bench flight`'s are
//! ([`crate::frame_work`]), and the `STALL` line counts the frames over
//! [`STALL`] of work and breaks the longest down
//! ([`ReloadReport::stall_line`]).
//!
//! **And whether the far terrain stood in front of drawn voxels** (issue
//! #465's done-when 4), with `--overlap`: after each frame the same nodes
//! are drawn twice more, the trees left out -- once with the far terrain
//! and once without -- and a pixel whose voxels lie in the voxels' box
//! with the far terrain nearer than them is the far terrain drawn where
//! the voxels are ([`far_in_front`]). The same flag counts the pixels each
//! frame changed, which sizes the opening's last step
//! ([`ReloadReport::last_step`]). Two more draws and two depth read-backs
//! a frame, so it is asked for: without the flag the bench does what it
//! did, and its times compare with earlier runs.
//!
//! The game's own streamers and renderer ([`crate::flight::Streamed`]), paced
//! like a display, in real time: the mesh workers get exactly the time a
//! player's would.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use cubara_render::Frame;
use cubara_voxel::ChunkCoord;
use cubara_world::node::{self, NodeKey};

use crate::flight::{pixel_ray, save, shows_nothing, surface_hit, Flight, Streamed, TOLERANCE};
use crate::frame_work::FrameWork;
#[cfg(test)]
use crate::streaming::BlockBox;
use crate::streaming::VERTICAL_LOD_SQUASH;

/// The bands a finished frame's land is split into: voxel levels 0 to 3,
/// nearest first, then the far terrain.
pub const BANDS: usize = 5;

/// The far terrain's band: everything outside the voxel rings.
pub const FAR: usize = 4;

/// What the bands are called in a report.
pub const BAND_NAMES: [&str; BANDS] = ["L0", "L1", "L2", "L3", "far"];

/// A pixel of the finished frame that shows no land: sky. In no band.
pub const SKY: u8 = u8::MAX;

/// A band with fewer pixels than this is not judged: a sliver of a ring
/// behind a hill says nothing about the order the rings loaded in.
pub const MIN_BAND_PIXELS: u32 = 200;

/// The share of a nearer band's pixels showing nothing from which it counts
/// as having a hole: more than a mesh seam, less than one missing node at
/// the ring's near edge.
pub const HOLE_SHARE: f64 = 0.02;

/// The share of a farther band's pixels showing something from which it
/// counts as drawn.
pub const DRAWN_SHARE: f64 = 0.5;

/// The share of a band's pixels showing the finished picture from which the
/// band counts as finished.
pub const DONE_SHARE: f64 = 0.98;

/// How fine the ray march that places a pixel in the world steps, in blocks.
const BAND_RAY_STEP: f32 = 2.0;

/// How long the jump back may take to settle before the measurement gives up.
const RELOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// The band the ground at `point` is drawn by once loaded: the level of the
/// node of `desired` (the ring schedule's nodes around the eye) holding it,
/// or [`FAR`] when none does.
pub fn band_of(point: [f32; 3], desired: &HashSet<NodeKey>) -> usize {
    let chunk = ChunkCoord::from_world_pos(point);
    (0..FAR as u32)
        .find(|&level| desired.contains(&NodeKey::containing(chunk, level)))
        .map_or(FAR, |level| level as usize)
}

/// What a pixel of a finished frame shows, placed in the world ([`hits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// Nothing: sky.
    Sky,
    /// Land, where the pixel's ray first meets the ground.
    Ground([f32; 3]),
    /// Land, and no ground within the march's reach.
    Beyond,
}

/// Every pixel of `finished`, the frame an eye at `eye` looking along `look`
/// shows once loaded, placed in the world: [`Hit::Sky`] where it shows
/// nothing, else the ground the pixel's ray first meets ([`surface_hit`] on
/// the generator's `height` field, out to `reach` blocks), else -- land in
/// the frame, none within `reach` -- [`Hit::Beyond`].
///
/// The height field has no trees and no caves, so a pixel showing a crown in
/// front of a ring edge is placed with the ground behind it. Those are a few
/// pixels at an edge, not a band.
pub fn hits(
    finished: &Frame,
    eye: [f32; 3],
    look: [f32; 3],
    reach: f32,
    height: impl Fn(i32, i32) -> i32 + Sync,
) -> Vec<Hit> {
    let (width, rows) = (finished.width, finished.height);
    let mut out = vec![Hit::Sky; (width * rows) as usize];
    // A measurement's own threads, while the streamers are settled: the
    // machine's, from the one place that reads them.
    let threads = crate::threads::hardware_threads();
    let per = (rows as usize).div_ceil(threads).max(1) * width as usize;
    let height = &height;
    std::thread::scope(|scope| {
        for (part, chunk) in out.chunks_mut(per.max(1)).enumerate() {
            scope.spawn(move || {
                for (i, hit) in chunk.iter_mut().enumerate() {
                    let index = part * per + i;
                    if shows_nothing(&finished.pixels[index * 4..index * 4 + 4]) {
                        continue;
                    }
                    let (x, y) = (index as u32 % width, index as u32 / width);
                    let dir = pixel_ray(look, width, rows, x, y);
                    *hit = match surface_hit(height, eye, dir, reach, BAND_RAY_STEP) {
                        Some(d) => Hit::Ground([0, 1, 2].map(|a| eye[a] + dir[a] * d)),
                        None => Hit::Beyond,
                    };
                }
            });
        }
    });
    out
}

/// The band of every pixel ([`hits`]): [`SKY`] where it shows nothing, the
/// band of the ground it shows ([`band_of`]), or [`FAR`] beyond the reach.
pub fn bands(hits: &[Hit], desired: &HashSet<NodeKey>) -> Vec<u8> {
    hits.iter()
        .map(|hit| match *hit {
            Hit::Sky => SKY,
            Hit::Ground(p) => band_of(p, desired) as u8,
            Hit::Beyond => FAR as u8,
        })
        .collect()
}

/// **The ground a jump leaves behind** (#466): the pixels ([`hits`]) whose
/// ground lies, across the ground, in the voxels' box `old` and not in the
/// box `new` (both in chunks, `node::covered_box_3d`) -- what the old box's
/// nodes drew before the jump and the far terrain draws after it. Ground
/// beyond the march's reach is not placed, and not counted.
pub fn left_behind(
    hits: &[Hit],
    old: ([i32; 3], [i32; 3]),
    new: ([i32; 3], [i32; 3]),
) -> Vec<bool> {
    let inside = |(min, max): ([i32; 3], [i32; 3]), c: ChunkCoord| {
        min[0] <= c.x && c.x < max[0] && min[2] <= c.z && c.z < max[2]
    };
    hits.iter()
        .map(|hit| match *hit {
            Hit::Ground(p) => {
                let c = ChunkCoord::from_world_pos(p);
                inside(old, c) && !inside(new, c)
            }
            Hit::Sky | Hit::Beyond => false,
        })
        .collect()
}

/// How much nearer than the voxels the far terrain must be drawn to count
/// as in front of them ([`far_in_front`]): a thousandth of the distance and
/// a twentieth of a block. The two draws compared draw the same voxels
/// bit for bit, so this is not for noise; it leaves out a far top lying in
/// the plane of the voxels' own (flat ground: the same ground, drawn
/// twice, with nothing of one in front of the other).
const IN_FRONT: (f32, f32) = (1.0e-3, 0.05);

/// **The pixels in which the far terrain is drawn in front of drawn
/// voxels of the voxels' box** (issue #465's done-when 4): `with_far` and
/// `voxels` are one frame's depths (`Renderer::read_depth`: blocks along
/// the camera's forward axis, infinite where nothing is drawn), drawn with
/// the far terrain and without it, the same nodes both times and no trees;
/// `in_box(pixel, depth)` says whether what `voxels` shows at that pixel
/// lies in the box the voxels draw once loaded.
///
/// With the eye in that box, a voxel inside it has only the box between it
/// and the eye, where a finished frame draws no far terrain. So far
/// terrain nearer than such a voxel is far terrain drawn on the voxels'
/// own ground: the overlap of a box still opening. Voxels outside the box
/// -- ground a jump left behind, waiting for the far terrain
/// (`NodeStreaming::hand_over`) -- may have far terrain in front of them
/// that is simply nearer, and are not counted.
pub fn far_in_front(with_far: &[f32], voxels: &[f32], in_box: impl Fn(usize, f32) -> bool) -> u32 {
    with_far
        .iter()
        .zip(voxels)
        .enumerate()
        .filter(|&(i, (&far, &voxel))| {
            voxel.is_finite() && far < voxel * (1.0 - IN_FRONT.0) - IN_FRONT.1 && in_box(i, voxel)
        })
        .count() as u32
}

/// Whether the point `depth` blocks in front of the camera (along its
/// forward axis, `Renderer::read_depth`) in pixel `index` of a `size`
/// frame, seen from `eye` along `look`, lies in the box `(min, max)` in
/// blocks: [`far_in_front`]'s `in_box` for the voxels' box.
pub fn point_in_box(
    (eye, look, size): ([f32; 3], [f32; 3], (u32, u32)),
    (min, max): ([f32; 3], [f32; 3]),
    index: usize,
    depth: f32,
) -> bool {
    let (x, y) = (index as u32 % size.0, index as u32 / size.0);
    let dir = glam::Vec3::from(pixel_ray(look, size.0, size.1, x, y));
    let forward = glam::Vec3::from(look).normalize_or(glam::Vec3::X);
    let p = glam::Vec3::from(eye) + dir * (depth / dir.dot(forward));
    (0..3).all(|a| min[a] <= p[a] && p[a] <= max[a])
}

/// The pixels `now` shows otherwise than `before`: more than [`TOLERANCE`]
/// off in a channel. What one frame changed on screen.
pub fn changed_pixels(before: &[u8], now: &[u8]) -> u32 {
    before
        .as_chunks::<4>()
        .0
        .iter()
        .zip(now.as_chunks::<4>().0)
        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > TOLERANCE))
        .count() as u32
}

/// One band of one frame, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BandShare {
    /// The band's pixels in the finished frame.
    pub pixels: u32,
    /// Of those, the ones showing nothing.
    pub hole: u32,
    /// Of those, the ones showing something more than [`TOLERANCE`] off the
    /// finished frame: a coarser level, or the far terrain, in its place.
    pub stand_in: u32,
}

impl BandShare {
    fn share(self, n: u32) -> f64 {
        n as f64 / self.pixels.max(1) as f64
    }

    pub fn hole_share(self) -> f64 {
        self.share(self.hole)
    }

    pub fn stand_in_share(self) -> f64 {
        self.share(self.stand_in)
    }

    /// The share showing anything at all.
    pub fn drawn_share(self) -> f64 {
        1.0 - self.hole_share()
    }

    /// The share showing the finished picture.
    pub fn done_share(self) -> f64 {
        1.0 - self.hole_share() - self.stand_in_share()
    }

    /// Enough pixels to say anything about ([`MIN_BAND_PIXELS`]).
    pub fn judged(self) -> bool {
        self.pixels >= MIN_BAND_PIXELS
    }
}

/// What each band of `live` shows against `finished`, the same eye loaded
/// completely; `bands` is [`bands`] of `finished`.
pub fn band_shares(live: &Frame, finished: &Frame, bands: &[u8]) -> [BandShare; BANDS] {
    let mut out = [BandShare::default(); BANDS];
    let pixels = live
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(finished.pixels.as_chunks::<4>().0);
    for ((now, then), &band) in pixels.zip(bands) {
        let Some(share) = out.get_mut(band as usize) else {
            continue;
        };
        share.pixels += 1;
        if shows_nothing(now) {
            share.hole += 1;
        } else if (0..3).any(|c| now[c].abs_diff(then[c]) > TOLERANCE) {
            share.stand_in += 1;
        }
    }
    out
}

/// The owner's symptom in one frame: the nearest band that still has a hole
/// (more than [`HOLE_SHARE`] of it shows nothing) while a band farther away
/// is drawn (at least [`DRAWN_SHARE`] of it shows something), with that
/// farther band. `None` when no frame of land stands behind a hole.
pub fn outside_in(shares: &[BandShare; BANDS]) -> Option<(usize, usize)> {
    (0..BANDS).find_map(|near| {
        let n = shares[near];
        if !n.judged() || n.hole_share() <= HOLE_SHARE {
            return None;
        }
        (near + 1..BANDS)
            .find(|&far| shares[far].judged() && shares[far].drawn_share() >= DRAWN_SHARE)
            .map(|far| (near, far))
    })
}

/// A frame in which a farther band is finished ([`DONE_SHARE`]) while a
/// nearer one is not: detail arriving outside-in. Not a defect by itself --
/// a coarse stand-in near the camera under a finished horizon is what
/// progressive refinement looks like -- so it is reported, not judged.
pub fn refined_outside_in(shares: &[BandShare; BANDS]) -> bool {
    (0..BANDS).any(|near| {
        shares[near].judged()
            && shares[near].done_share() < DONE_SHARE
            && (near + 1..BANDS)
                .any(|far| shares[far].judged() && shares[far].done_share() >= DONE_SHARE)
    })
}

/// How near the eye, in chunks, a veiled node counts as under the player
/// ([`Row::near_veiled`]): chosen, not derived -- the level-0 ring is 10
/// chunks, and a node of level 1 is two wide.
pub const NEAR_CHUNKS: i32 = 8;

/// One frame after the jump back.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// Seconds since the jump back.
    pub t: f32,
    pub shares: [BandShare; BANDS],
    /// Nodes drawn, per voxel level.
    pub drawn: [usize; 4],
    /// Nodes being meshed.
    pub meshing: usize,
    /// Nodes the last search saw.
    pub visible: usize,
    /// Steps waiting in the renderer's upload queue.
    pub uploads: usize,
    /// The far terrain still drew part of the voxels' box: their part of
    /// it was not all of it yet (`NodeStreaming::far_strip`) -- the box
    /// opening behind their frontier after a jump (#465), or a strip.
    pub box_opening: bool,
    /// Drawn nodes out of the render distance still waiting for the far
    /// terrain to draw their ground (`NodeStreaming::hand_over`, #465).
    pub waiting: usize,
    /// The ground the jump left behind ([`left_behind`]): its pixels, and
    /// those showing nothing in this frame (`stand_in` is not counted).
    pub left: BandShare,
    /// Nodes uploaded and not drawn: meshed beyond the frontier of the box
    /// still opening (`NodeStreaming::veiled`, #465's clip).
    pub veiled: usize,
    /// Of those, the nodes within [`NEAR_CHUNKS`] chunks of the eye: ground
    /// the player stands on, hidden because the hole is not where he is
    /// (#465: a camera that walks on while the box opens).
    pub near_veiled: usize,
    /// The pixels in which the far terrain was drawn in front of drawn
    /// voxels of the voxels' box ([`far_in_front`]); `None` when not
    /// probed ([`Reload::overlap`]).
    pub overlap: Option<u32>,
    /// The pixels this frame changed from the one before
    /// ([`changed_pixels`]); `None` for the first frame, and when not
    /// probed.
    pub changed: Option<u32>,
    /// The far terrain's hole and the box the voxels want, in blocks
    /// (`NodeStreaming::far_boxes`): what `ReloadReport::hole_fell_back`
    /// holds from frame to frame.
    #[cfg(test)]
    pub boxes: (BlockBox, BlockBox),
    /// The eye of the frame, in blocks: a hole that starts over is a fault only while
    /// the eye is inside what the hole kept (`ReloadReport::hole_fell_back`).
    #[cfg(test)]
    pub eye: [f32; 3],
}

/// What to measure: [`Flight`]'s eye, look, size, pace and quality, and how
/// far away the streaming eye goes before it jumps back.
#[derive(Clone, Debug)]
pub struct Reload {
    pub flight: Flight,
    /// How far off the eye jumps, in blocks, level along the look.
    pub away: f32,
    /// Also probe every frame for the far terrain drawn in front of drawn
    /// voxels ([`far_in_front`]) and count the pixels it changed
    /// (`--overlap`): two more draws and two depth read-backs a frame.
    pub overlap: bool,
}

/// What a jump back showed.
#[derive(Clone, Debug)]
pub struct ReloadReport {
    pub away: f32,
    /// Every frame from the jump back until nothing was left to load.
    pub rows: Vec<Row>,
    /// Whether it settled inside [`RELOAD_TIMEOUT`].
    pub settled: bool,
    /// The share of the last frame's land pixels still off the frame the
    /// same eye showed before it left: what the bands were measured against
    /// is what came back. `None` when the eye was not loaded before it left
    /// (`reload_from_afar`, the tests'): the bands are the last frame's own.
    pub end_differs: Option<f64>,
    /// Every frame's work after the jump back, phase by phase
    /// ([`crate::frame_work`]), a frame per row: the streamers and the
    /// renderer, without this measurement's own reading of the frame.
    pub frame_work: Vec<FrameWork>,
}

/// A frame whose work is over this is a stall (issue #466): a tenth of a
/// second is a freeze a player sees.
pub const STALL: Duration = Duration::from_millis(100);

/// Whether the box `hole` holds all of `before` that lies in `want` (boxes
/// in blocks, `max` exclusive): none of the ground `before` held is let go
/// of but what the box itself moved off.
#[cfg(test)]
fn holds(hole: BlockBox, before: BlockBox, want: BlockBox) -> bool {
    let lo = [0, 1, 2].map(|a| before.0[a].max(want.0[a]));
    let hi = [0, 1, 2].map(|a| before.1[a].min(want.1[a]));
    (0..3).any(|a| lo[a] >= hi[a]) || (0..3).all(|a| hole.0[a] <= lo[a] && hi[a] <= hole.1[a])
}

impl ReloadReport {
    /// **The frames whose far hole let go of ground the frame before held**
    /// but for ground the box moved off (#465, §9.30 rule 5: the hole is
    /// never smaller than it was, and never starts over but on a jump):
    /// each row's hole against the one before it, cut to the row's own box.
    /// A run's rows begin after its jump, so in none may it. Their times, in
    /// seconds after the jump.
    ///
    /// **A frame is left out when the eye was outside what the hole kept**
    /// (the frame before's hole cut to this frame's box): a camera that has left
    /// the hole is no jump, and the streaming opens the hole round it again on
    /// purpose (`NodeStreaming::voxel_box_after`, `far_outrun`). A slow machine
    /// moves the eye by the clock, 27 blocks a frame at 0.28 s, and outruns the hole
    /// so (#576). With the eye still inside, starting over is a fault.
    #[cfg(test)]
    pub fn hole_fell_back(&self) -> Vec<f32> {
        self.judged_frames()
            .into_iter()
            .filter_map(|(t, judged, held)| (judged && !held).then_some(t))
            .collect()
    }

    /// Every frame after the first as `(t, judged, held)`: `judged` is whether the eye
    /// of the frame was inside what the hole kept (else the frame is skipped, see
    /// [`hole_fell_back`](Self::hole_fell_back)), `held` whether the hole kept all of
    /// the ground the frame before held.
    #[cfg(test)]
    pub fn judged_frames(&self) -> Vec<(f32, bool, bool)> {
        self.rows
            .windows(2)
            .map(|w| {
                let (before, now) = (w[0].boxes.0, w[1].boxes.1);
                let kept = (
                    [0, 1, 2].map(|a| before.0[a].max(now.0[a])),
                    [0, 1, 2].map(|a| before.1[a].min(now.1[a])),
                );
                // By chunk, as `contains(kept, here)` does: the boxes are whole chunks.
                let eye = w[1].eye.map(|v| (v / 16.0).floor() * 16.0);
                let eye_in_kept = (0..3).all(|a| kept.0[a] <= eye[a] && eye[a] + 16.0 <= kept.1[a]);
                (
                    w[1].t,
                    eye_in_kept,
                    holds(w[1].boxes.0, w[0].boxes.0, w[1].boxes.1),
                )
            })
            .collect()
    }

    /// The frames showing the owner's symptom ([`outside_in`]).
    pub fn outside_in_frames(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| outside_in(&r.shares).is_some())
            .count()
    }

    /// When the last such frame was drawn, in seconds after the jump back:
    /// how long the layers were seen loading apart.
    pub fn outside_in_until(&self) -> Option<f32> {
        self.rows
            .iter()
            .rfind(|r| outside_in(&r.shares).is_some())
            .map(|r| r.t)
    }

    /// The frames in which detail was finished outside-in
    /// ([`refined_outside_in`]).
    pub fn refined_outside_in_frames(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| refined_outside_in(&r.shares))
            .count()
    }

    /// The first moment from which `judge` holds for `band` in every later
    /// frame; `None` when the band is not judged or never got there.
    fn since(&self, band: usize, judge: impl Fn(BandShare) -> bool) -> Option<f32> {
        if !self.rows.last()?.shares[band].judged() {
            return None;
        }
        let bad = self.rows.iter().rposition(|r| !judge(r.shares[band]));
        match bad {
            None => self.rows.first().map(|r| r.t),
            Some(i) => self.rows.get(i + 1).map(|r| r.t),
        }
    }

    /// When `band` stopped showing holes ([`HOLE_SHARE`]) for good.
    pub fn covered_at(&self, band: usize) -> Option<f32> {
        self.since(band, |s| s.hole_share() <= HOLE_SHARE)
    }

    /// When `band` showed the finished picture ([`DONE_SHARE`]) for good.
    pub fn done_at(&self, band: usize) -> Option<f32> {
        self.since(band, |s| s.done_share() >= DONE_SHARE)
    }

    /// How many times the visible set changed: the search answers that
    /// moved the frontier.
    pub fn frontier_moves(&self) -> usize {
        self.rows
            .windows(2)
            .filter(|w| w[0].visible != w[1].visible)
            .count()
    }

    /// The frames in which the far terrain still drew part of the voxels'
    /// box ([`Row::box_opening`]), and when the last of them was drawn.
    pub fn opening_frames(&self) -> (usize, Option<f32>) {
        let opening = |r: &&Row| r.box_opening;
        let count = self.rows.iter().filter(opening).count();
        (count, self.rows.iter().rfind(opening).map(|r| r.t))
    }

    /// The ground the jump left behind ([`Row::left`]): its pixels, the
    /// frames in which any of it showed nothing, the most pixels of it that
    /// showed nothing in one frame, and when the last such frame was drawn.
    pub fn left_holes(&self) -> (u32, usize, u32, Option<f32>) {
        let pixels = self.rows.last().map_or(0, |r| r.left.pixels);
        let holed = |r: &&Row| r.left.hole > 0;
        let frames = self.rows.iter().filter(holed).count();
        let most = self.rows.iter().map(|r| r.left.hole).max().unwrap_or(0);
        (
            pixels,
            frames,
            most,
            self.rows.iter().rfind(holed).map(|r| r.t),
        )
    }

    /// The frames in which drawn nodes out of the render distance waited
    /// for the far terrain to draw their ground (`NodeStreaming::hand_over`,
    /// #465), and when the last of them was drawn.
    pub fn waiting_frames(&self) -> (usize, Option<f32>) {
        let waiting = |r: &&Row| r.waiting > 0;
        let count = self.rows.iter().filter(waiting).count();
        (count, self.rows.iter().rfind(waiting).map(|r| r.t))
    }

    /// **The frames in which the far terrain stood in front of drawn
    /// voxels** ([`Row::overlap`], issue #465's done-when 4): how many, how
    /// many of them after the box had opened (the hand-over), the most
    /// pixels in one frame, and when the last was drawn. `None` when the
    /// run did not probe.
    pub fn overlap_frames(&self) -> Option<(usize, usize, u32, Option<f32>)> {
        self.rows.iter().any(|r| r.overlap.is_some()).then(|| {
            let over = |r: &&Row| r.overlap.is_some_and(|px| px > 0);
            (
                self.rows.iter().filter(over).count(),
                self.rows
                    .iter()
                    .filter(|r| over(r) && !r.box_opening)
                    .count(),
                self.rows
                    .iter()
                    .filter_map(|r| r.overlap)
                    .max()
                    .unwrap_or(0),
                self.rows.iter().rfind(over).map(|r| r.t),
            )
        })
    }

    /// The most nodes that waited behind the veil in one frame
    /// ([`Row::veiled`]).
    pub fn most_veiled(&self) -> usize {
        self.rows.iter().map(|r| r.veiled).max().unwrap_or(0)
    }

    /// **The opening's last step** (#465): the frame in which the rest of
    /// the box is handed to the voxels at once -- the first after the far
    /// terrain last drew in their box -- when it was drawn, the pixels it
    /// changed ([`Row::changed`]), and the most any frame before it
    /// changed, the first left out (it draws the far terrain from nothing).
    /// `None` when the box never opened that way or the run did not count.
    pub fn last_step(&self) -> Option<(f32, u32, u32)> {
        let last = self.rows.iter().rposition(|r| r.box_opening)? + 1;
        let step = self.rows.get(last)?;
        let before = self.rows[..last].iter().filter_map(|r| r.changed).max();
        Some((step.t, step.changed?, before.unwrap_or(0)))
    }

    /// The `OVERLAP` line (issue #465's done-when 4), for a run that probed
    /// ([`Reload::overlap`]): the frames with the far terrain in front of
    /// drawn voxels, and the opening's last step in pixels.
    pub fn overlap_line(&self) -> Option<String> {
        let (frames, after, most, last) = self.overlap_frames()?;
        let land: u32 = self
            .rows
            .last()
            .map_or(0, |r| r.shares.iter().map(|s| s.pixels).sum());
        let step = match self.last_step() {
            Some((t, px, before)) => format!(
                "the opening's last step, at {t:.2} s, changed {px} pixels ({:.2}% of the \
                 {land} of land), the most in a frame before it {before}",
                px as f64 * 100.0 / land.max(1) as f64
            ),
            None => "no last step of an opening".to_string(),
        };
        Some(format!(
            "OVERLAP: away {:.0} blocks: the far terrain in front of drawn voxels of their box \
             in {frames} of {} frames ({after} after the box had opened), at most {most} pixels, \
             the last at {} s; at most {} nodes waited behind the veil; {step}",
            self.away,
            self.rows.len(),
            last.map_or("-".to_string(), |t| format!("{t:.2}")),
            self.most_veiled(),
        ))
    }

    /// The frames, of those before the last voxel band was finished, in
    /// which no node was being meshed and none waited to upload: the mesh
    /// workers idle with the picture unfinished, waiting for a search to
    /// say what is seen next. Of how many.
    pub fn idle_frames(&self) -> (usize, usize) {
        let unfinished = |r: &&Row| {
            r.shares[..FAR]
                .iter()
                .any(|s| s.judged() && s.done_share() < DONE_SHARE)
        };
        let loading = self
            .rows
            .iter()
            .rposition(|r| unfinished(&r))
            .map_or(0, |i| i + 1);
        let idle = self.rows[..loading]
            .iter()
            .filter(|r| r.meshing == 0 && r.uploads == 0)
            .count();
        (idle, loading)
    }

    /// The frames whose work was over [`STALL`], and the longest frame's work.
    pub fn stalls(&self) -> (usize, Duration) {
        let over = self.frame_work.iter().filter(|f| f.total() > STALL).count();
        let longest = self.frame_work.iter().map(FrameWork::total).max();
        (over, longest.unwrap_or_default())
    }

    /// The longest time from one frame's start to the next, in seconds: the
    /// frame's work, this measurement's own reading and judging of the
    /// frame, and the wait for the next display interval. What a stall
    /// outside the timed phases would show in.
    pub fn longest_interval(&self) -> f32 {
        self.rows
            .windows(2)
            .map(|w| w[1].t - w[0].t)
            .fold(0.0, f32::max)
    }

    /// The `STALL` line (issue #466): how many frames after the jump back
    /// were a stall and how long the longest was, the longest time from one
    /// frame to the next, then where the frames' work went, phase by phase
    /// ([`crate::frame_work::worst_line`]).
    pub fn stall_line(&self) -> String {
        let (over, longest) = self.stalls();
        format!(
            "STALL: away {:.0} blocks: {over} of {} frames over {} ms, the longest {:.2} ms, \
             the longest frame to frame (the reading of the frame and the display interval \
             included) {:.0} ms | {}",
            self.away,
            self.frame_work.len(),
            STALL.as_millis(),
            longest.as_secs_f64() * 1000.0,
            self.longest_interval() * 1000.0,
            crate::frame_work::worst_line(&self.frame_work),
        )
    }

    /// The result on one line, `RELOAD:` first, for a script to read.
    pub fn line(&self) -> String {
        let at = |t: Option<f32>| t.map_or("    -".to_string(), |t| format!("{t:5.2}"));
        let per_band = |f: &dyn Fn(usize) -> Option<f32>| {
            (0..BANDS)
                .map(|b| format!("{} {}", BAND_NAMES[b], at(f(b))))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let last = self.rows.last().map_or(0.0, |r| r.t);
        format!(
            "RELOAD: away {:.0} blocks: {} of {} frames outside-in (a nearer band over {:.0}% \
             hole behind a farther band over {:.0}% drawn), the last at {} s; {} frames with \
             detail finished outside-in; no holes from [s]: {}; finished from [s]: {}; {} in \
             {:.2} s ({} frontier moves, the mesh workers idle in {} of the {} frames before \
             the voxels were finished); the far terrain drew in the voxels' box in {} frames, \
             the last at {} s; nodes out of the render distance waited for the far terrain in {} \
             frames, the last at {} s; the ground the old box left behind ({} pixels) showed \
             nothing in {} frames, at most {} pixels, the last at {} s; {} of the last frame off \
             the frame before the jump",
            self.away,
            self.outside_in_frames(),
            self.rows.len(),
            HOLE_SHARE * 100.0,
            DRAWN_SHARE * 100.0,
            at(self.outside_in_until()),
            self.refined_outside_in_frames(),
            per_band(&|b| self.covered_at(b)),
            per_band(&|b| self.done_at(b)),
            if self.settled {
                "settled"
            } else {
                "NOT settled"
            },
            last,
            self.frontier_moves(),
            self.idle_frames().0,
            self.idle_frames().1,
            self.opening_frames().0,
            at(self.opening_frames().1),
            self.waiting_frames().0,
            at(self.waiting_frames().1),
            self.left_holes().0,
            self.left_holes().1,
            self.left_holes().2,
            at(self.left_holes().3),
            self.end_differs
                .map_or("-".to_string(), |d| format!("{:.2}%", d * 100.0)),
        )
    }

    /// One line of the timeline: the row nearest after `t`.
    fn timeline_row(row: &Row) -> String {
        let bands = (0..BANDS)
            .map(|b| {
                let s = row.shares[b];
                if s.judged() {
                    format!(
                        "{} {:3.0}/{:3.0}",
                        BAND_NAMES[b],
                        s.hole_share() * 100.0,
                        s.stand_in_share() * 100.0
                    )
                } else {
                    format!("{}   -/  -", BAND_NAMES[b])
                }
            })
            .collect::<Vec<_>>()
            .join(" | ");
        format!(
            "reload: t {:5.2} s  hole%/stand-in%: {bands}  drawn {:?}, {} meshing, {} seen, \
             {} uploads{}{}{}{}",
            row.t,
            row.drawn,
            row.meshing,
            row.visible,
            row.uploads,
            match row.waiting {
                0 => String::new(),
                n => format!(", {n} waiting for the far terrain"),
            },
            match row.veiled {
                0 => String::new(),
                n => format!(", {n} veiled ({} near the eye)", row.near_veiled),
            },
            match row.overlap {
                None | Some(0) => String::new(),
                Some(px) => format!(", far in front of voxels in {px} px"),
            },
            match outside_in(&row.shares) {
                Some((near, far)) => format!(
                    "  OUTSIDE-IN ({} behind {})",
                    BAND_NAMES[far], BAND_NAMES[near]
                ),
                None => String::new(),
            }
        )
    }

    /// The timeline, a row every `every` seconds.
    pub fn timeline(&self, every: f32) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = 0.0;
        for row in &self.rows {
            if row.t >= next {
                out.push(Self::timeline_row(row));
                next = row.t + every;
            }
        }
        if let Some(last) = self.rows.last() {
            out.push(Self::timeline_row(last));
        }
        out
    }
}

/// The moments after the jump back a frame is written at with `--frames`.
const DUMP_AT: [f32; 8] = [0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0];

/// How long a settle or a jump back may take before the measurement gives
/// up, `release` being a release build's: a debug build loads the same
/// world, only slower (#465), so it gets ten times as long -- and a slow
/// machine's streamers as many times again as their jobs are worked out
/// (`reload_from_afar`). A deadline only a streamer that never settles
/// should meet.
pub(crate) fn patience(release: Duration) -> Duration {
    if cfg!(debug_assertions) {
        release * 10
    } else {
        release
    }
}

/// Where the eye goes when it jumps `away` blocks off `home`: level along
/// `look`, and above the ground there.
fn away_eye(gen: &cubara_world::WorldGen, home: [f32; 3], look: [f32; 3], away: f32) -> [f32; 3] {
    let along = glam::vec3(look[0], 0.0, look[2]).normalize_or(glam::Vec3::X);
    let off = glam::Vec3::from(home) + along * away;
    let ground = gen.surface_height(off.x.floor() as i32, off.z.floor() as i32) as f32;
    [off.x, off.y.max(ground + 10.0), off.z]
}

/// What the jump back's loop hands each frame to its measurement: when it
/// was drawn, the frame, and the streamers that drew it.
type EachFrame<'a> = dyn FnMut(f32, &Frame, &mut Streamed) + 'a;

/// **The jump back**: draw `home` frame by frame, paced like a display, in
/// real time -- the mesh workers get exactly the time a player's would --
/// until nothing is left to load and the eye stands where it ends
/// (`eye_at(f32::MAX)`), or `patience` has gone by, and hand every frame to
/// `each`. Returns whether it settled, and every frame's work.
/// `None` if a frame could not be read back.
fn follow_jump(
    s: &mut Streamed,
    flight: &Flight,
    eye_at: &dyn Fn(f32) -> [f32; 3],
    patience: Duration,
    each: &mut EachFrame<'_>,
) -> Option<(bool, Vec<FrameWork>)> {
    let budget = Duration::from_secs_f64(1.0 / flight.fps.max(1) as f64);
    let start = Instant::now();
    let mut next_frame = start;
    let mut frame_work = Vec::new();
    let mut settled = false;
    let end = eye_at(f32::MAX);
    // The real-time clock, as in the flight's live pass: a detail swap
    // slides by the time each frame really took (#380 decision 4).
    let mut last_t = 0.0f32;
    loop {
        let t = start.elapsed().as_secs_f32();
        let step = Duration::from_secs_f32((t - last_t).max(0.0));
        last_t = t;
        let mut work = s.frame(flight, eye_at(t), step);
        work.t = t;
        frame_work.push(work);
        let shown = s.renderer.read_frame()?;
        each(t, &shown, s);
        // The frame just drawn was drawn settled: it is the last one.
        if settled {
            break;
        }
        // An eye still on its way is not at rest, however little is left to
        // load: the near blocks go in so early that a walk outlasts the
        // loading, and a run that ended on it has no frame of its end.
        settled = s.settled() && eye_at(t) == end;
        if start.elapsed() > patience {
            log::warn!("reload: nothing settled in {patience:?}");
            break;
        }
        next_frame += budget;
        let now = Instant::now();
        match next_frame.checked_duration_since(now) {
            Some(rest) => std::thread::sleep(rest),
            None => next_frame = now,
        }
    }
    Some((settled, frame_work))
}

/// A row's streamer counts, read after its frame.
fn row_of(t: f32, shares: [BandShare; BANDS], left: BandShare, s: &Streamed, eye: [f32; 3]) -> Row {
    let (_, _, meshing, visible) = s.nodes.counts();
    Row {
        t,
        shares,
        left,
        drawn: s.nodes.drawn_per_level(),
        meshing,
        visible,
        uploads: s.renderer.uploads_pending(),
        box_opening: s.nodes.far_strip().is_some(),
        waiting: s.nodes.waiting_for_far(),
        veiled: s.nodes.veiled(),
        near_veiled: s.nodes.veiled_near(eye, NEAR_CHUNKS),
        overlap: None,
        changed: None,
        #[cfg(test)]
        boxes: s.nodes.far_boxes(),
        #[cfg(test)]
        eye,
    }
}

/// **The frame just drawn, probed for the far terrain in front of drawn
/// voxels** ([`far_in_front`]): the same nodes drawn twice more from
/// `home` -- the renderer holding its uploads and slides, so they are the
/// frame's own -- without trees, with the far terrain and without it, and
/// the two depths compared inside the voxels' box. `None` if a depth could
/// not be read (`Renderer::enable_depth_readback` not asked).
///
/// The trees are left out because a far tree's crown at the box's side may
/// hang over voxels just inside it, which is a tree in front of ground and
/// not ground drawn twice. Leaves the renderer showing what it showed,
/// but its colour target holds the probe's last draw: a caller that reads
/// the frame afterwards draws it again ([`redraw`]).
fn probe_overlap(s: &mut Streamed, flight: &Flight, home: [f32; 3]) -> Option<u32> {
    s.renderer.hold_streaming(true);
    s.renderer.set_trees_shown(false);
    s.draw(flight, home);
    let with_far = s.renderer.read_depth();
    s.renderer.set_far_shown(false);
    s.draw(flight, home);
    let voxels = s.renderer.read_depth();
    s.renderer.set_far_shown(s.nodes.far_in_sight(home));
    s.renderer.set_trees_shown(true);
    s.renderer.hold_streaming(false);
    // The box of the rings this run streams with (`--ring-schedule`), as
    // the streamer's own is (`NodeStreaming::voxel_box`).
    let (min, max) =
        node::covered_box_3d(ChunkCoord::from_world_pos(home), flight.rings.schedule());
    let blocks = (min.map(|c| (c * 16) as f32), max.map(|c| (c * 16) as f32));
    let view = (home, flight.look, s.renderer.size());
    Some(far_in_front(&with_far?, &voxels?, |i, depth| {
        point_in_box(view, blocks, i, depth)
    }))
}

/// Draw the last frame again as it was, the renderer holding its uploads
/// and slides: after [`probe_overlap`], whose draws are what the colour
/// target holds.
#[cfg(test)]
fn redraw(s: &mut Streamed, flight: &Flight, home: [f32; 3]) {
    s.renderer.hold_streaming(true);
    s.draw(flight, home);
    s.renderer.hold_streaming(false);
}

/// The nodes the voxels draw round `home` once loaded, by the rings a run
/// streams with ([`Flight::rings`], `--ring-schedule`): what a pixel's band
/// is read from ([`band_of`]). The run's own rings and not the game's --
/// with level 0 out to 16 chunks, ground 13 chunks off is level 0's band,
/// and judged as level 1's it was a band the run never drew (the review of
/// #510).
fn desired_round(home: [f32; 3], rings: &crate::ring_schedule::Rings) -> HashSet<NodeKey> {
    let center = ChunkCoord::from_world_pos(home);
    node::desired_nodes_3d(center, VERTICAL_LOD_SQUASH, rings.schedule())
        .into_iter()
        .collect()
}

/// The bands of the frame `finished` drawn from `home` ([`bands`]), and its
/// pixels whose ground the voxels' box round `away` drew and the box round
/// `home` does not ([`left_behind`]) -- both by the rings `flight` streams
/// with.
fn measure_at(
    finished: &Frame,
    s: &Streamed,
    flight: &Flight,
    away: [f32; 3],
) -> (Vec<u8>, Vec<bool>) {
    let (home, look, rings) = (flight.start, flight.look, flight.rings.schedule());
    let gen = cubara_world::WorldGen::new(s.world.seed());
    let center = ChunkCoord::from_world_pos(home);
    let desired = desired_round(home, &flight.rings);
    // Far enough to leave the rings' box by any corner.
    let (min, max) = node::covered_box_3d(center, rings);
    let reach = (0..3)
        .map(|a| ((max[a] - min[a]) * 16) as f32)
        .fold(0.0f32, |sum, side| sum + side * side)
        .sqrt();
    let hits = hits(finished, home, look, reach, |x, z| gen.surface_height(x, z));
    let old = node::covered_box_3d(ChunkCoord::from_world_pos(away), rings);
    (bands(&hits, &desired), left_behind(&hits, old, (min, max)))
}

/// The pixels of `mask` ([`left_behind`]) and how many of them a frame
/// showed nothing in, from its runs of nothing ([`nothing_runs`]).
fn mask_holes(nothing: &[(u32, u32)], mask: &[bool]) -> BandShare {
    let hole = nothing
        .iter()
        .flat_map(|&(first, count)| &mask[first as usize..(first + count) as usize])
        .filter(|&&m| m)
        .count() as u32;
    BandShare {
        pixels: mask.iter().filter(|&&m| m).count() as u32,
        hole,
        stand_in: 0,
    }
}

/// Load `reload.flight.start` completely, jump [`Reload::away`] blocks off
/// and let that settle, jump back, and measure every frame until nothing is
/// left to load. With `frames`, the finished frame and the frames at
/// [`DUMP_AT`] seconds are written there. `None` without a GPU.
pub fn reload(reload: &Reload, frames: Option<&Path>) -> Option<ReloadReport> {
    let flight = &reload.flight;
    let home = flight.start;
    let mut s = Streamed::new(flight, false)?;
    s.settle(flight, home);
    let finished = s.renderer.read_frame()?;
    let gen = cubara_world::WorldGen::new(s.world.seed());
    let off = away_eye(&gen, home, flight.look, reload.away);
    let (bands, left) = measure_at(&finished, &s, flight, off);
    if let Some(dir) = frames {
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::error!("reload: could not create {}: {e}", dir.display());
        }
        save(&dir.join("reload-finished.png"), &finished);
    }

    s.far.reselect();
    s.settle(flight, off);
    let drawn_away = s.nodes.drawn_per_level();
    log::info!(
        "reload: away at {off:.0?}, settled with {drawn_away:?} nodes drawn per level; jumping \
         back to {home:.0?}"
    );

    if reload.overlap {
        s.renderer.enable_depth_readback();
    }
    let mut rows = Vec::new();
    let mut dumps = DUMP_AT.iter().copied().peekable();
    let wait = patience(RELOAD_TIMEOUT);
    let mut before: Option<Vec<u8>> = None;
    let (settled, frame_work) =
        follow_jump(&mut s, flight, &|_| home, wait, &mut |t, shown, s| {
            let left = mask_holes(&nothing_runs(shown), &left);
            let mut row = row_of(t, band_shares(shown, &finished, &bands), left, s, home);
            if reload.overlap {
                row.overlap = probe_overlap(s, flight, home);
                row.changed = before.as_ref().map(|b| changed_pixels(b, &shown.pixels));
                before = Some(shown.pixels.clone());
            }
            rows.push(row);
            if let (Some(dir), Some(&at)) = (frames, dumps.peek()) {
                if t >= at {
                    dumps.next();
                    save(&dir.join(format!("reload-t{at:05.2}.png")), shown);
                }
            }
        })?;
    let end = rows.last()?.shares;
    let land: u32 = end.iter().map(|s| s.pixels).sum();
    let off_end: u32 = end.iter().map(|s| s.hole + s.stand_in).sum();
    Some(ReloadReport {
        away: reload.away,
        rows,
        settled,
        end_differs: Some(off_end as f64 / land.max(1) as f64),
        frame_work,
    })
}

/// One frame of [`reload_from_afar`]: which pixels showed nothing
/// ([`nothing_runs`]), and the row's counts.
#[cfg(test)]
struct Shown {
    nothing: Vec<(u32, u32)>,
    row: Row,
}

/// The pixels of `frame` that show nothing ([`shows_nothing`]), as runs
/// `(first, count)` in pixel order: a few hundred a frame -- the sky is a
/// run a row -- where a bit a pixel is 16 KB at 480 x 270, and a slow
/// machine's jump back is minutes of frames.
fn nothing_runs(frame: &Frame) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (i, px) in frame.pixels.as_chunks::<4>().0.iter().enumerate() {
        if !shows_nothing(px) {
            continue;
        }
        let i = i as u32;
        match runs.last_mut() {
            Some((first, count)) if *first + *count == i => *count += 1,
            _ => runs.push((i, 1)),
        }
    }
    runs
}

/// Each band's pixels and holes, from the runs of pixels a frame showed
/// nothing in ([`nothing_runs`]) and `bands` ([`bands`] of the finished
/// frame): what [`band_shares`] counts of them, without the frame itself.
/// `stand_in` stays 0: telling it needs the finished frame's colours.
#[cfg(test)]
fn hole_shares(nothing: &[(u32, u32)], bands: &[u8]) -> [BandShare; BANDS] {
    let mut out = [BandShare::default(); BANDS];
    for &band in bands {
        if let Some(share) = out.get_mut(band as usize) {
            share.pixels += 1;
        }
    }
    for &(first, count) in nothing {
        for &band in &bands[first as usize..(first + count) as usize] {
            if let Some(share) = out.get_mut(band as usize) {
                share.hole += 1;
            }
        }
    }
    out
}

/// **The jump back, from afar**: the streamers settled `reload.away` blocks
/// off -- what the body's surroundings are to them after a long Spectator
/// flight -- then the jump back to `reload.flight.start`, measured frame by
/// frame against **the last frame**, the one drawn settled. The game's
/// streamers with `threads` (a slow machine's, for #454's harness).
///
/// [`reload`] loads the eye first to have its finished frame before it
/// leaves; that is a third load, and a debug build's settle took minutes
/// over it (#465). Here a frame keeps only what showed nothing
/// ([`nothing_runs`]), and the bands are worked out once the last frame is
/// drawn ([`hole_shares`]): what [`outside_in`] and the holes need, not the
/// stand-in shares (each row's `stand_in` is 0, and `end_differs` is
/// `None`). Both waits are [`patience`]'s, times `threads.slow`. `None`
/// without a GPU. The tests' measurement: the bench is [`reload`].
///
/// With [`Reload::overlap`], also **the probe's control**: the settled
/// frame probed once more with the far terrain's hole taken away, so the
/// far terrain is drawn in the voxels' box over drawn voxels -- the pixels
/// [`far_in_front`] then counts. A probe that could not see would count
/// none, there as in every frame of the jump.
#[cfg(test)]
pub(crate) fn reload_from_afar(
    reload: &Reload,
    threads: crate::threads::ThreadBudget,
) -> Option<(ReloadReport, Option<u32>)> {
    reload_walking_on(reload, threads, &|_| reload.flight.start)
}

/// [`reload_from_afar`] with the eye moving on after the jump: `eye_at(t)`
/// is where it stands `t` seconds after it (#465: a player who walks on
/// while the box opens). The frame it settles to, and what is measured
/// against, is the eye's last place (`eye_at(f32::MAX)`).
#[cfg(test)]
pub(crate) fn reload_walking_on(
    reload: &Reload,
    threads: crate::threads::ThreadBudget,
    eye_at: &dyn Fn(f32) -> [f32; 3],
) -> Option<(ReloadReport, Option<u32>)> {
    let flight = &reload.flight;
    let end = eye_at(f32::MAX);
    // What the bands, the probe and the last frame are read from.
    let at_end = Flight {
        start: end,
        ..flight.clone()
    };
    let (flight, home) = (&at_end, end);
    let mut s = Streamed::with_threads(flight, false, threads)?;
    let gen = cubara_world::WorldGen::new(s.world.seed());
    let off = away_eye(&gen, reload.flight.start, flight.look, reload.away);
    let slow = threads.slow.max(1);
    s.settle_within(flight, off, patience(Duration::from_secs(60)) * slow);
    if reload.overlap {
        s.renderer.enable_depth_readback();
    }
    let mut shown = Vec::new();
    let wait = patience(RELOAD_TIMEOUT) * slow;
    let mut before: Option<Vec<u8>> = None;
    let (settled, frame_work) = follow_jump(&mut s, flight, eye_at, wait, &mut |t, frame, s| {
        let eye = eye_at(t);
        let mut row = row_of(
            t,
            [BandShare::default(); BANDS],
            BandShare::default(),
            s,
            eye,
        );
        if reload.overlap {
            row.overlap = probe_overlap(s, flight, eye);
            row.changed = before.as_ref().map(|b| changed_pixels(b, &frame.pixels));
            before = Some(frame.pixels.clone());
        }
        shown.push(Shown {
            nothing: nothing_runs(frame),
            row,
        });
    })?;
    if reload.overlap {
        // The probe's draws are what the target holds: the last frame again.
        redraw(&mut s, flight, home);
    }
    let finished = s.renderer.read_frame()?;
    let (bands, left) = measure_at(&finished, &s, flight, off);
    let rows = shown
        .into_iter()
        .map(|Shown { nothing, row }| Row {
            shares: hole_shares(&nothing, &bands),
            left: mask_holes(&nothing, &left),
            ..row
        })
        .collect();
    let control = reload.overlap.then(|| {
        s.renderer.set_far_params(cubara_render::FarParams {
            hole: None,
            materials: crate::far_streaming::far_materials(),
            grounds: Default::default(),
        });
        probe_overlap(&mut s, flight, home)
    });
    let report = ReloadReport {
        away: reload.away,
        rows,
        settled,
        end_differs: None,
        frame_work,
    };
    Some((report, control.flatten()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::far_streaming::FarQuality;

    const LAND: [u8; 4] = [60, 140, 60, 255];
    const OTHER: [u8; 4] = [160, 140, 60, 255];
    const NOTHING: [u8; 4] = [255, 0, 255, 255];

    fn frame(pixels: &[[u8; 4]]) -> Frame {
        Frame {
            width: pixels.len() as u32,
            height: 1,
            pixels: pixels.concat(),
        }
    }

    fn share(pixels: u32, hole: u32, stand_in: u32) -> BandShare {
        BandShare {
            pixels,
            hole,
            stand_in,
        }
    }

    #[test]
    fn a_point_is_in_the_band_of_the_ring_node_holding_it() {
        let center = ChunkCoord::new(0, 0, 0);
        let desired: HashSet<NodeKey> =
            node::desired_nodes_3d(center, VERTICAL_LOD_SQUASH, node::DEFAULT_RING_SCHEDULE)
                .into_iter()
                .collect();
        // The schedule: level 0 to 10 chunks, 1 to 18, 2 to 32, 3 to 64.
        assert_eq!(band_of([8.0, 8.0, 8.0], &desired), 0);
        assert_eq!(band_of([14.5 * 16.0, 8.0, 8.0], &desired), 1);
        assert_eq!(band_of([26.0 * 16.0, 8.0, 8.0], &desired), 2);
        assert_eq!(band_of([50.0 * 16.0, 8.0, 8.0], &desired), 3);
        assert_eq!(band_of([200.0 * 16.0, 8.0, 8.0], &desired), FAR);
    }

    /// **The bands are the run's own rings** (`--ring-schedule`; the review
    /// of #510): with level 0 out to 16 chunks, ground 13 chunks from the
    /// eye is level 0's and 20 chunks is level 1's, where the game's rings
    /// make them level 1's and level 2's.
    #[test]
    fn a_runs_bands_are_read_from_the_rings_it_streams_with() {
        use crate::ring_schedule::Rings;
        let home = [8.0, 8.0, 8.0];
        let at = |chunks: f32| [chunks * 16.0 + 8.0, 8.0, 8.0];
        let game = desired_round(home, &Rings::GAME);
        assert_eq!(band_of(at(13.0), &game), 1);
        assert_eq!(band_of(at(20.0), &game), 2);
        let wide = Rings::parse("0:16,1:24,2:38,3:64").expect("a schedule the flag accepts");
        let wide = desired_round(home, &wide);
        assert_eq!(band_of(at(13.0), &wide), 0, "judged by the game's rings");
        assert_eq!(band_of(at(20.0), &wide), 1, "judged by the game's rings");
        assert_eq!(band_of(at(200.0), &wide), FAR);
    }

    #[test]
    fn a_pixel_is_a_hole_a_stand_in_or_finished_in_its_own_band() {
        // Bands: 0, 0, 1, 1, far, sky.
        let bands = [0, 0, 1, 1, FAR as u8, SKY];
        let finished = frame(&[LAND, LAND, LAND, LAND, LAND, NOTHING]);
        let live = frame(&[NOTHING, LAND, OTHER, LAND, LAND, NOTHING]);
        let shares = band_shares(&live, &finished, &bands);
        assert_eq!(shares[0], share(2, 1, 0), "one hole in band 0");
        assert_eq!(shares[1], share(2, 0, 1), "one stand-in in band 1");
        assert_eq!(shares[FAR], share(1, 0, 0), "the far band is finished");
        assert_eq!(shares[2], share(0, 0, 0));
        assert_eq!(shares[3], share(0, 0, 0), "sky is in no band");
        assert!((shares[0].hole_share() - 0.5).abs() < 1e-9);
        assert!((shares[1].done_share() - 0.5).abs() < 1e-9);
        assert!((shares[0].drawn_share() - 0.5).abs() < 1e-9);
    }

    /// What a jump from afar keeps of a frame ([`nothing_runs`]) counts
    /// each band's holes as [`band_shares`] counts them from the frame.
    #[test]
    fn the_runs_of_nothing_count_the_holes_band_shares_counts() {
        // Bands: 0, 0, 1, 1, far, sky, far, 0.
        let bands = [0, 0, 1, 1, FAR as u8, SKY, FAR as u8, 0];
        let finished = frame(&[LAND, LAND, LAND, LAND, LAND, NOTHING, LAND, LAND]);
        let live = frame(&[
            NOTHING, NOTHING, OTHER, NOTHING, NOTHING, NOTHING, LAND, NOTHING,
        ]);
        let runs = nothing_runs(&live);
        assert_eq!(runs, vec![(0, 2), (3, 3), (7, 1)]);
        assert_eq!(nothing_runs(&finished), vec![(5, 1)]);
        let from_runs = hole_shares(&runs, &bands);
        let from_frame = band_shares(&live, &finished, &bands);
        for b in 0..BANDS {
            let (r, f) = (from_runs[b], from_frame[b]);
            assert_eq!((r.pixels, r.hole), (f.pixels, f.hole), "band {b}");
            assert_eq!(r.stand_in, 0, "band {b}: no colours, no stand-in");
        }
        assert_eq!(from_runs[0], share(3, 3, 0));
        assert_eq!(from_runs[1], share(2, 1, 0));
        assert_eq!(
            from_runs[FAR],
            share(2, 1, 0),
            "the sky between is in no band"
        );
    }

    #[test]
    fn a_colour_within_the_tolerance_is_finished() {
        let near = [LAND[0] + TOLERANCE, LAND[1], LAND[2], 255];
        let off = [LAND[0] + TOLERANCE + 1, LAND[1], LAND[2], 255];
        let shares = band_shares(&frame(&[near, off]), &frame(&[LAND, LAND]), &[0, 0]);
        assert_eq!(shares[0], share(2, 0, 1));
    }

    #[test]
    fn a_hole_in_front_of_drawn_land_is_outside_in() {
        let mut shares = [share(1000, 0, 0); BANDS];
        assert_eq!(outside_in(&shares), None, "everything drawn");
        // Level 1 half missing, the far terrain standing behind it.
        shares[1] = share(1000, 500, 0);
        shares[2] = share(1000, 1000, 0);
        shares[3] = share(1000, 1000, 0);
        assert_eq!(outside_in(&shares), Some((1, FAR)));
        // Nothing drawn behind the hole: loading inside-out, not a symptom.
        shares[FAR] = share(1000, 1000, 0);
        assert_eq!(outside_in(&shares), None);
        // A stand-in is not a hole.
        shares[1] = share(1000, 0, 1000);
        shares[FAR] = share(1000, 0, 0);
        shares[2] = share(1000, 0, 1000);
        shares[3] = share(1000, 0, 1000);
        assert_eq!(outside_in(&shares), None);
    }

    #[test]
    fn the_thresholds_are_where_they_say() {
        let mut shares = [share(1000, 0, 0); BANDS];
        // Exactly the hole share is not yet a hole; one pixel more is.
        shares[0] = share(1000, 20, 0);
        assert_eq!(outside_in(&shares), None);
        shares[0] = share(1000, 21, 0);
        assert_eq!(outside_in(&shares), Some((0, 1)));
        // The band behind counts as drawn from half of it, and is passed
        // over below that for the next one out.
        shares[1] = share(1000, 501, 0);
        assert_eq!(outside_in(&shares), Some((0, 2)));
        shares[1] = share(1000, 500, 0);
        assert_eq!(outside_in(&shares), Some((0, 1)));
        // A sliver of a band is not judged, in front or behind.
        shares[0] = share(MIN_BAND_PIXELS - 1, MIN_BAND_PIXELS - 1, 0);
        shares[1] = share(1000, 0, 0);
        assert_eq!(outside_in(&shares), None);
        shares[0] = share(MIN_BAND_PIXELS, MIN_BAND_PIXELS, 0);
        assert_eq!(outside_in(&shares), Some((0, 1)));
        for band in shares.iter_mut().skip(1) {
            *band = share(MIN_BAND_PIXELS - 1, 0, 0);
        }
        assert_eq!(outside_in(&shares), None);
    }

    #[test]
    fn detail_finished_behind_a_stand_in_is_refined_outside_in() {
        let mut shares = [share(1000, 0, 0); BANDS];
        assert!(!refined_outside_in(&shares));
        shares[0] = share(1000, 0, 21);
        assert!(refined_outside_in(&shares));
        // Not when everything behind it is unfinished too.
        for band in shares.iter_mut().skip(1) {
            *band = share(1000, 0, 21);
        }
        assert!(!refined_outside_in(&shares));
    }

    fn row(t: f32, shares: [BandShare; BANDS], visible: usize) -> Row {
        Row {
            t,
            shares,
            drawn: [0; 4],
            meshing: 0,
            visible,
            uploads: 0,
            box_opening: false,
            waiting: 0,
            left: BandShare::default(),
            veiled: 0,
            near_veiled: 0,
            overlap: None,
            changed: None,
            boxes: (([0.0; 3], [0.0; 3]), ([0.0; 3], [0.0; 3])),
            eye: [0.0; 3],
        }
    }

    /// **The probe counts far terrain nearer than a voxel of the voxels'
    /// box, and nothing else** ([`far_in_front`], #465's done-when 4): not
    /// a pixel with no voxel, not far terrain behind the voxel or in its
    /// plane, not a voxel outside the box.
    #[test]
    fn the_probe_counts_the_far_terrain_in_front_of_a_voxel_of_the_box() {
        let none = f32::INFINITY;
        // Pixel by pixel: the voxels alone, and with the far terrain.
        let voxels = [none, 100.0, 100.0, 100.0, 100.0, 100.0, 900.0];
        let with_far = [50.0, 100.0, 60.0, 99.96, 99.5, 60.0, 400.0];
        // Every voxel in the box: pixels 2, 4, 5 and 6 have the far terrain
        // well in front. 0 has no voxel, 1 none in front, 3 is the same
        // plane (a thousandth of the way and a twentieth of a block).
        assert_eq!(far_in_front(&with_far, &voxels, |_, _| true), 4);
        // Pixel 6's voxel is outside the box (ground a jump left behind),
        // and is asked with its own depth.
        let in_box = |i: usize, depth: f32| {
            assert_eq!(depth, voxels[i]);
            i != 6
        };
        assert_eq!(far_in_front(&with_far, &voxels, in_box), 3);
        assert_eq!(far_in_front(&voxels, &voxels, |_, _| true), 0);
    }

    /// A pixel's depth is placed in the world as the renderer draws it
    /// ([`point_in_box`]): along the pixel's ray, as far as puts it `depth`
    /// blocks in front of the camera.
    #[test]
    fn a_pixels_depth_is_placed_in_the_world() {
        let view = ([8.0, 120.0, 8.0], [1.0, 0.0, 0.0], (101, 101));
        // The middle pixel looks straight along +x.
        let middle = 50 * 101 + 50;
        let slab = |x0: f32, x1: f32| ([x0, 0.0, -500.0], [x1, 500.0, 500.0]);
        assert!(point_in_box(view, slab(100.0, 110.0), middle, 100.0));
        assert!(!point_in_box(view, slab(100.0, 110.0), middle, 80.0));
        assert!(!point_in_box(view, slab(100.0, 110.0), middle, 110.0));
        // A corner pixel at the same depth is as far along +x, and off to
        // the side and up or down by the field of view: 30 degrees up at
        // the top row, so about 57 blocks at 100.
        let top = 50;
        let high = ([100.0, 170.0, -500.0], [110.0, 185.0, 500.0]);
        assert!(point_in_box(view, slab(100.0, 110.0), top, 100.0));
        assert!(point_in_box(view, high, top, 100.0));
        assert!(!point_in_box(view, high, middle, 100.0));
    }

    /// The pixels a frame changed are those more than the tolerance off in
    /// a channel ([`changed_pixels`]).
    #[test]
    fn a_changed_pixel_is_one_off_by_more_than_the_tolerance() {
        let before = [LAND, LAND, NOTHING, LAND].concat();
        let mut near = LAND;
        near[1] += TOLERANCE;
        let mut off = LAND;
        off[2] += TOLERANCE + 1;
        let now = [LAND, near, LAND, off].concat();
        assert_eq!(changed_pixels(&before, &now), 2);
        assert_eq!(changed_pixels(&before, &before), 0);
    }

    /// **A hole that starts over without a jump is found, and nothing
    /// else is** ([`ReloadReport::hole_fell_back`], §9.30 rule 5): a hole
    /// that grows, and one cut back with a box that moved on, let go of
    /// nothing; a hole that starts over round a camera that walked out of
    /// it -- the rule §9.30 measured and turned down -- does, in that frame.
    #[test]
    fn a_hole_that_starts_over_without_a_jump_is_found() {
        let frame = |t: f32, hole: BlockBox, want: BlockBox| Row {
            boxes: (hole, want),
            ..row(t, [BandShare::default(); BANDS], 0)
        };
        let report = |rows: Vec<Row>| ReloadReport {
            away: 1500.0,
            rows,
            settled: true,
            end_differs: None,
            frame_work: Vec::new(),
        };
        let want = ([-1024.0, -1024.0, -1024.0], [1024.0, 1024.0, 1024.0]);
        // The box moves on by a coarsest node along x.
        let moved = ([-896.0, -1024.0, -1024.0], [1152.0, 1024.0, 1024.0]);
        let first = ([-32.0, -16.0, -32.0], [32.0, 16.0, 32.0]);
        let grown = ([-96.0, -32.0, -64.0], [96.0, 48.0, 64.0]);
        // Grown out to the box's side, then cut back with the box.
        let wide = ([-1024.0, -32.0, -64.0], [96.0, 48.0, 64.0]);
        let cut = ([-896.0, -32.0, -64.0], [96.0, 48.0, 64.0]);
        let kept = report(vec![
            frame(0.0, first, want),
            frame(0.1, first, want),
            frame(0.2, grown, want),
            frame(0.3, wide, want),
            frame(0.4, cut, moved),
            frame(0.5, moved, moved),
        ]);
        assert_eq!(kept.hole_fell_back(), Vec::<f32>::new());
        // Started over round the camera, 96 blocks on along x.
        let over = ([64.0, -16.0, -32.0], [128.0, 16.0, 32.0]);
        let restarted = report(vec![
            frame(0.0, first, want),
            frame(0.1, grown, want),
            frame(0.2, over, want),
            frame(0.3, over, want),
        ]);
        assert_eq!(restarted.hole_fell_back(), vec![0.2]);
        // The same start over, but the camera had walked out of what the hole kept
        // (200 blocks on along x, the hole ends at 96): the rule for a camera that
        // has left the hole, no fault. With the eye still inside it stays one.
        let outrun = |eye: [f32; 3]| {
            let at = |t: f32, hole: BlockBox| Row {
                eye,
                ..frame(t, hole, want)
            };
            report(vec![
                at(0.0, first),
                at(0.1, grown),
                at(0.2, over),
                at(0.3, over),
            ])
        };
        assert_eq!(
            outrun([200.0, 0.0, 0.0]).hole_fell_back(),
            Vec::<f32>::new()
        );
        assert_eq!(outrun([50.0, 0.0, 0.0]).hole_fell_back(), vec![0.2]);
    }

    /// **The report's overlap and last step** ([`ReloadReport::overlap_frames`],
    /// [`ReloadReport::last_step`]): the frames with any pixel of overlap,
    /// those of them after the box had opened, the most pixels and the
    /// last such frame; the last step is the first frame after the box
    /// last opened, against the most any frame before it changed -- and a
    /// run that did not probe says nothing.
    #[test]
    fn the_report_counts_the_overlap_and_sizes_the_last_step() {
        let frame = |t: f32, opening: bool, overlap: u32, changed: Option<u32>, veiled| Row {
            box_opening: opening,
            overlap: Some(overlap),
            changed,
            veiled,
            ..row(t, [BandShare::default(); BANDS], 0)
        };
        let mut report = ReloadReport {
            away: 5000.0,
            rows: vec![
                frame(0.0, true, 0, None, 0),
                frame(0.1, true, 7, Some(4000), 30),
                frame(0.2, true, 0, Some(90), 55),
                frame(0.3, true, 12, Some(250), 20),
                frame(0.4, false, 0, Some(610), 0),
                frame(0.5, false, 3, Some(5), 0),
                frame(0.6, false, 0, Some(0), 0),
            ],
            settled: true,
            end_differs: None,
            frame_work: Vec::new(),
        };
        assert_eq!(report.overlap_frames(), Some((3, 1, 12, Some(0.5))));
        assert_eq!(report.most_veiled(), 55);
        assert_eq!(report.last_step(), Some((0.4, 610, 4000)));
        let line = report.overlap_line().expect("a run that probed");
        assert!(line.starts_with("OVERLAP: away 5000 blocks"), "{line}");
        assert!(line.contains("in 3 of 7 frames (1 after the box had opened)"));
        assert!(line.contains("at most 12 pixels, the last at 0.50 s"));
        assert!(line.contains("at 0.40 s, changed 610 pixels"), "{line}");
        // Not probed: no overlap to report, and no step sized.
        for r in &mut report.rows {
            r.overlap = None;
            r.changed = None;
        }
        assert_eq!(report.overlap_frames(), None);
        assert_eq!(report.last_step(), None);
        assert_eq!(report.overlap_line(), None);
        // A box that never opened has no last step.
        report.rows.iter_mut().for_each(|r| r.box_opening = false);
        assert_eq!(report.last_step(), None);
    }

    #[test]
    fn the_report_counts_the_frames_and_says_when_each_band_was_there() {
        let done = [share(1000, 0, 0); BANDS];
        let mut holed = done;
        holed[0] = share(1000, 900, 0);
        let mut coarse = done;
        coarse[0] = share(1000, 0, 900);
        let report = ReloadReport {
            away: 5000.0,
            rows: vec![
                row(0.0, holed, 1),
                row(0.1, holed, 5),
                row(0.2, coarse, 5),
                row(0.3, done, 9),
            ],
            settled: true,
            end_differs: Some(0.0),
            frame_work: Vec::new(),
        };
        assert_eq!(report.outside_in_frames(), 2);
        assert_eq!(report.outside_in_until(), Some(0.1));
        assert_eq!(report.refined_outside_in_frames(), 3);
        assert_eq!(report.covered_at(0), Some(0.2));
        assert_eq!(report.done_at(0), Some(0.3));
        assert_eq!(report.covered_at(FAR), Some(0.0));
        assert_eq!(report.frontier_moves(), 2);
        assert_eq!(report.idle_frames(), (3, 3), "the last frame is finished");
        let line = report.line();
        assert!(
            line.starts_with("RELOAD: away 5000 blocks: 2 of 4 frames outside-in"),
            "{line}"
        );
        assert!(line.contains("the last at  0.10 s"), "{line}");
        assert_eq!(report.timeline(0.15).len(), 3, "t 0, t 0.2 and the last");
    }

    /// A frame is a stall from [`STALL`] of work; the line counts them,
    /// names the longest, and the longest frame-to-frame time beside it.
    #[test]
    fn the_stall_line_counts_the_frames_over_a_tenth_of_a_second() {
        use crate::frame_work::Phase;
        let done = [share(1000, 0, 0); BANDS];
        let work = |ms: u64| {
            let mut f = FrameWork::default();
            f.add(Phase::Held, Duration::from_millis(ms));
            f
        };
        let report = ReloadReport {
            away: 1000.0,
            rows: vec![row(0.0, done, 1), row(0.5, done, 1), row(0.52, done, 1)],
            settled: true,
            end_differs: Some(0.0),
            frame_work: vec![work(450), work(100), work(3)],
        };
        assert_eq!(report.stalls(), (1, Duration::from_millis(450)));
        assert_eq!(report.longest_interval(), 0.5);
        let line = report.stall_line();
        assert!(
            line.starts_with(
                "STALL: away 1000 blocks: 1 of 3 frames over 100 ms, the longest 450.00 ms, \
                 the longest frame to frame (the reading of the frame and the display interval \
                 included) 500 ms | WORST FRAMES: 3 frames"
            ),
            "{line}"
        );
    }

    #[test]
    fn a_band_that_never_got_there_has_no_time() {
        let mut holed = [share(1000, 0, 0); BANDS];
        holed[2] = share(1000, 900, 0);
        holed[3] = share(10, 10, 0);
        let report = ReloadReport {
            away: 1.0,
            rows: vec![row(0.0, holed, 0), row(0.1, holed, 0)],
            settled: false,
            end_differs: Some(0.0),
            frame_work: Vec::new(),
        };
        assert_eq!(report.covered_at(2), None, "still holed in the last frame");
        assert_eq!(report.covered_at(3), None, "a sliver is not judged");
        assert!(report.line().contains("NOT settled"));
    }

    /// [`reload_from_afar`] for [`jump_back`]. The jump tests load the world
    /// twice each, and run one at a time -- so that on a small machine, a CI
    /// runner or a debug build, they do not starve each other or the
    /// deadlines of the other GPU tests: each holds `gpu_lifecycle::lock()`
    /// from its first statement, as every test that makes a device does
    /// (#497), and that lock is the binary's one. (This had a lock of its
    /// own before #497 made that one the rule.)
    fn jump_from_afar(
        away: f32,
        threads: crate::threads::ThreadBudget,
    ) -> Option<(ReloadReport, Option<u32>)> {
        reload_from_afar(&jump_back(away), threads)
    }

    /// The jump back the owner made: 5 km away and back, the game's own eye
    /// and look, at a small frame so it takes seconds.
    ///
    /// Every frame is probed for the far terrain in front of drawn voxels
    /// ([`far_in_front`], #465).
    fn jump_back(away: f32) -> Reload {
        Reload {
            overlap: true,
            flight: Flight {
                hour: None,
                // 90 over the ground there, as it was over the land the
                // flight was made for (#350: a fixed 120 is in rock now).
                start: [
                    8.0,
                    cubara_world::World::new().surface_height(8, 8) as f32 + 90.0,
                    8.0,
                ],
                look: [1.0, -0.15, 0.3],
                speed: crate::flight::FLY_SPEED,
                seconds: 0.0,
                fps: 60,
                every: 0.25,
                size: (480, 270),
                quality: FarQuality::High,
                far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
                far_trees: true,
                morph: true,
                transition: cubara_render::Transition::default(),
                swap_fade: cubara_render::DITHER_FADE,
                rings: crate::ring_schedule::Rings::GAME,
            },
            away,
        }
    }

    /// The owner's observation of 2026-11-22, as a number: after a jump back
    /// from far away no frame may show a farther band drawn behind a hole in
    /// a nearer one. On main at `9ec668a` this failed: the far terrain was
    /// drawn from the first frame, around a hole the size of the voxel
    /// rings, which the voxels then filled from the camera outward over
    /// seconds. Now the far hole opens behind the voxels' frontier (#465,
    /// `streaming::opening_far_hole`).
    ///
    /// From afar ([`reload_from_afar`]): two loads, not three, so a debug
    /// build runs it too. Needs a GPU; skipped loudly without one.
    #[test]
    fn a_jump_back_never_shows_a_farther_band_behind_a_hole() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_jump_back_never_shows_a_farther_band_behind_a_hole";
        let threads = crate::threads::ThreadBudget::of_this_machine();
        let Some((report, control)) = jump_from_afar(5000.0, threads) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        assert_no_band_behind_a_hole(&report, control);
    }

    /// [`a_jump_back_never_shows_a_farther_band_behind_a_hole`] **on a slow
    /// machine** (#454's harness, `ThreadBudget::slow_machine`: one mesh
    /// worker, one far worker, every job of the pools and the search worked
    /// out ten times): the far hole opens behind what is drawn, however long
    /// that takes -- no rule may hold only because the workers keep up (the
    /// owner, 2026-11-29). Minutes.
    #[test]
    #[ignore = "a slow machine's jump back, minutes: cargo test --release -p cubara a_slow_machine_jumping_back -- --ignored --nocapture"]
    fn a_slow_machine_jumping_back_never_shows_a_farther_band_behind_a_hole() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_slow_machine_jumping_back_never_shows_a_farther_band_behind_a_hole";
        let threads = crate::threads::ThreadBudget::slow_machine(10);
        let Some((report, control)) = jump_from_afar(5000.0, threads) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        assert_no_band_behind_a_hole(&report, control);
    }

    fn assert_no_band_behind_a_hole(report: &ReloadReport, control: Option<u32>) {
        println!("{}", report.line());
        if let Some(line) = report.overlap_line() {
            println!("{line}");
        }
        for line in report.timeline(0.25) {
            println!("{line}");
        }
        assert!(report.settled, "the jump back never settled");
        assert_eq!(
            report.outside_in_frames(),
            0,
            "{} frames showed a farther band drawn behind a hole in a nearer one, the last \
             {:.2} s after the jump back",
            report.outside_in_frames(),
            report.outside_in_until().unwrap_or(0.0)
        );
        // Not vacuous: the voxels' box loaded after the jump, for frames,
        // and their bands are in the frame.
        let opening = report.rows.iter().filter(|r| r.box_opening).count();
        assert!(opening >= 10, "the box loaded in {opening} frames");
        let last = report.rows.last().expect("a frame");
        let judged = (0..FAR).filter(|&b| last.shares[b].judged()).count();
        assert!(judged >= 3, "only {judged} voxel bands in the frame");
        // **And the far terrain is not drawn in front of drawn voxels once
        // the box has opened** (#465's done-when 4, §9.26), and while it
        // opens nodes do wait behind the veil, meshed beyond the frontier.
        // Not vacuous: every frame was probed.
        //
        // **How much of it is in front while the box opens is printed, not
        // bounded.** The voxels are drawn inside the hole only -- and over
        // the rows of far quads a side of the hole runs through
        // (`streaming::cut_quads`), where the far terrain gives up the
        // ground outside the hole. A jump leaves the far terrain with the
        // quads it drew for an eye kilometres away until finer ones are
        // generated, so how wide those rows are and how long they last is
        // the far workers' timing: on the M3, 2026-12-14, the most pixels
        // in a frame were 331 in a debug run and 1,705, 1,705, 7,893,
        // 14,650 and 14,650 in five release runs, where nothing veiled
        // gave 17,656 (debug). Before the rows were drawn the most seen was 143 and
        // this held a bound of 1,000; no bound under what nothing veiled
        // gives holds with them, because a row can be all of the box.
        let (frames, after, most, at) = report
            .overlap_frames()
            .expect("the jump from afar is probed");
        assert!(report.rows.iter().all(|r| r.overlap.is_some()));
        println!(
            "while the box opened: the far terrain in front of drawn voxels in {frames} \
             frames, at most {most} pixels"
        );
        assert!(
            after == 0,
            "{after} frames drew the far terrain in front of drawn voxels of their box after \
             it had opened ({frames} in all, at most {most} pixels), the last {:.2} s after \
             the jump back",
            at.unwrap_or(0.0)
        );
        assert!(
            report.most_veiled() >= 10,
            "only {} nodes were ever meshed beyond the frontier",
            report.most_veiled()
        );
        // The opening's last step was a frame of the run, and is sized.
        let (t, step, _) = report
            .last_step()
            .expect("the box opened, and its end is sized");
        assert!(t > 0.0 && step as usize <= last.shares.len() * 480 * 270);
        // And the probe can see: with the far terrain's hole taken away
        // from the settled frame, it is drawn in the voxels' box and stands
        // in front of them somewhere.
        let control = control.expect("the jump from afar is probed");
        println!("the probe's control: the far terrain without its hole in front of drawn voxels in {control} pixels");
        assert!(
            control >= 100,
            "the probe saw the far terrain in front of the voxels in {control} pixels of a \
             frame that draws it all over their box"
        );
    }

    /// **A short jump back leaves no hole in the far band** (#465, #466): at
    /// 1,500 blocks the old box's ground lies just past the new one, where
    /// the far terrain draws; the voxels drew it, and let go of it at once
    /// while the far terrain had nothing generated there -- about 6% of the
    /// far band's pixels showed nothing for 4 to 8 s on main (the Windows
    /// laptop, #473), and for as long as the far worker took on any machine.
    /// Now the far terrain asks for ground nothing drawn covers first
    /// (`far_streaming::ask_order`), and a node out of the render distance
    /// stays until the far terrain draws its ground
    /// (`NodeStreaming::hand_over`). Needs a GPU.
    #[test]
    fn a_short_jump_back_leaves_no_hole_in_the_far_band() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_short_jump_back_leaves_no_hole_in_the_far_band";
        let threads = crate::threads::ThreadBudget::of_this_machine();
        let Some((report, _)) = jump_from_afar(1500.0, threads) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        assert_no_hole_in_the_far_band(&report);
        assert_opened_from_the_camera(&report);
        assert_overlap_no_worse_than_5km(&report);
    }

    /// **A jump the length of a respawn opens like any other** (#465): at
    /// 2 km the old box and the new still share a sliver 900 blocks off, and
    /// the far hole stayed that sliver until all of the new box was drawn --
    /// the far terrain in front of drawn voxels in 384 of 386 frames on the
    /// M3, up to a fifth of the land. Needs a GPU.
    #[test]
    fn a_jump_back_that_keeps_a_sliver_of_the_box_opens_from_the_camera() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_jump_back_that_keeps_a_sliver_of_the_box_opens_from_the_camera";
        let threads = crate::threads::ThreadBudget::of_this_machine();
        let Some((report, _)) = jump_from_afar(2000.0, threads) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        assert_no_hole_in_the_far_band(&report);
        assert_opened_from_the_camera(&report);
        assert_overlap_no_worse_than_5km(&report);
    }

    /// **A player who walks on while the box opens keeps the hole he has**
    /// (#465): the jump back at 1,500 blocks, then the eye goes on along
    /// the look at twice the flight's speed for six seconds (chosen, not
    /// derived: 288 blocks, far past where the hole of a fresh opening
    /// reaches). The hole is not moved to a camera that moves on: a rule
    /// that did so (restarting it once the frontier's box showed more of
    /// the ground round the camera) left nodes veiled within
    /// [`NEAR_CHUNKS`] chunks of the eye for 8 to 9.6 s, to the end of the
    /// opening (section 9.30).
    ///
    /// **Held to the rule, not to a time**: in no frame does the hole let
    /// go of ground the frame before held but what the box moved off
    /// ([`ReloadReport::hole_fell_back`]). Until 2026-12-21 this test held
    /// the last frame with a node veiled near the eye to a second before
    /// the opening ended. When they are drawn is a matter of which nodes
    /// the search reaches last, on any rule and at any speed -- on the M3
    /// the last veiled near the eye were drawn 0.28 s before the opening
    /// ended without a restart, and 0.23 s with one -- so the times are
    /// printed only. Needs a GPU.
    #[test]
    fn a_camera_that_walks_on_after_a_jump_keeps_the_hole_it_has() {
        // Seconds of walking: chosen, not derived.
        const WALK: f32 = 6.0;
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_camera_that_walks_on_after_a_jump_keeps_the_hole_it_has";
        let threads = crate::threads::ThreadBudget::of_this_machine();
        let reload = jump_back(1500.0);
        let (home, look) = (reload.flight.start, reload.flight.look);
        let along = glam::vec3(look[0], 0.0, look[2]).normalize();
        let pace = crate::flight::FLY_SPEED * 2.0;
        // 170 over the ground it walks over, as it was over the land the
        // test was made for (200 over about 30): a fixed height is in the
        // rock where the new land rises (#350).
        let world = cubara_world::World::new();
        let eye_at = |t: f32| {
            let p = glam::Vec3::from(home) + along * (pace * t.min(WALK));
            [
                p.x,
                world.surface_height(p.x as i32, p.z as i32) as f32 + 170.0,
                p.z,
            ]
        };
        let Some((report, _)) = reload_walking_on(&reload, threads, &eye_at) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        // Bands and the ground left behind are read from the frame the eye
        // ends in (`reload_walking_on`): they say nothing of a frame drawn
        // from where it was while it walked, 480 blocks off at first. Only
        // the frames after the walk are held to them.
        let after_the_walk = ReloadReport {
            rows: report
                .rows
                .iter()
                .filter(|r| r.t >= WALK)
                .copied()
                .collect(),
            ..report.clone()
        };
        assert_no_hole_in_the_far_band(&after_the_walk);
        assert_opened_from_the_camera(&report);
        let last_near = report.rows.iter().rfind(|r| r.near_veiled > 0).map(|r| r.t);
        let opened = report
            .rows
            .iter()
            .rev()
            .find(|r| r.box_opening)
            .map(|r| r.t);
        let most = report.rows.iter().map(|r| r.near_veiled).max();
        println!(
            "nodes veiled within {NEAR_CHUNKS} chunks of the eye: at most {most:?}, the last \
             frame at {last_near:?} s, the box opening until {opened:?} s"
        );
        let fell_back = report.hole_fell_back();
        // The frames judged (the eye inside what the hole kept) and the frames left out
        // (it had left: the rule for a camera that outran the hole, #576), counted from
        // the frame the eye left its first chunk, and only while the eye moves (`t < WALK`:
        // at rest the hole is round the eye and every frame is judged and held).
        let first = report.rows[0].eye.map(|v| (v / 16.0).floor());
        let after: Vec<_> = report
            .rows
            .windows(2)
            .zip(report.judged_frames())
            .filter(|(w, _)| w[1].eye.map(|v| (v / 16.0).floor()) != first && w[1].t < WALK)
            .map(|(_, f)| f)
            .collect();
        let judged = after.iter().filter(|f| f.1).count();
        println!(
            "far hole: {judged} frames judged, {} left out (eye outside what the hole kept), \
             of {} while the eye walked after it left its first chunk",
            after.len() - judged,
            after.len()
        );
        assert!(
            judged > 0,
            "no frame was judged after the eye left its first chunk"
        );
        assert!(
            fell_back.is_empty(),
            "the far hole let go of ground it held in {} frames, the first at {:.2} s, with the \
             eye inside what it kept: it started over without a jump",
            fell_back.len(),
            fell_back.first().copied().unwrap_or_default()
        );
    }

    /// [`a_short_jump_back_leaves_no_hole_in_the_far_band`] **on a slow
    /// machine** (#454's harness, as
    /// [`a_slow_machine_jumping_back_never_shows_a_farther_band_behind_a_hole`]).
    /// At this machine's own speed the far terrain has the old box's ground
    /// drawn before the voxels' first answer lets its nodes go, so only a
    /// slow far worker shows that the nodes must wait for it
    /// (`NodeStreaming::hand_over`).
    ///
    /// Bounded in how often the far terrain stands in front of drawn voxels
    /// as at normal speed: without that bound it passed with 2,012 of 3,488
    /// frames wrong, the last 33.5 s after the jump, for the late covers of
    /// veiled nodes (#465, 2026-12-21). Minutes.
    #[test]
    #[ignore = "a slow machine's short jump back, minutes: cargo test --release -p cubara a_slow_machine_short_jump -- --ignored --nocapture"]
    fn a_slow_machine_short_jump_back_leaves_no_hole_in_the_far_band() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let name = "a_slow_machine_short_jump_back_leaves_no_hole_in_the_far_band";
        let threads = crate::threads::ThreadBudget::slow_machine(10);
        let Some((report, _)) = jump_from_afar(1500.0, threads) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return;
        };
        assert_no_hole_in_the_far_band(&report);
        assert_opened_from_the_camera(&report);
        assert_overlap_no_worse_than_5km(&report);
    }

    /// **No worse than the 5 km jump's** (#465): the share of the frames
    /// with the far terrain in front of drawn voxels and the most pixels in
    /// one, while the box opens. Both bounds are the 5 km jump's own, chosen
    /// from runs and not derived: 154 of 351 frames in the run of
    /// 2026-12-16, and 14,650 pixels, the most of the M3's five release runs
    /// (§9.26). A share and not a count: a slow machine draws fewer frames
    /// in all than that count, and would pass with every one of them wrong.
    /// The short jumps at 1.5 and 2 km showed 31 of 339 frames and 3,713
    /// pixels, and 3 of 349 and 436; a strip's hand-over showed 373 of 375.
    fn assert_overlap_no_worse_than_5km(report: &ReloadReport) {
        let (frames, _, most, _) = report.overlap_frames().expect("probed");
        let all = report.rows.len();
        assert!(
            frames * 351 <= 154 * all,
            "{frames} of {all} frames had the far terrain in front"
        );
        assert!(most <= 14_650, "{most} pixels in one frame");
    }

    /// **The box opened from the camera after a short jump** (#465): nodes
    /// waited behind the veil for the hole to reach them -- none did while
    /// the jump was a strip's hand-over -- and once it was open the far
    /// terrain stood in front of no drawn voxel. How much of it did before
    /// is printed, as for the 5 km jump.
    fn assert_opened_from_the_camera(report: &ReloadReport) {
        println!("{}", report.overlap_line().expect("every jump is probed"));
        let (frames, after, most, at) = report.overlap_frames().expect("probed");
        assert!(
            report.most_veiled() >= 10,
            "only {} nodes waited for the hole: the box did not open from the camera",
            report.most_veiled()
        );
        assert_eq!(
            after, 0,
            "the far terrain in front of drawn voxels after the box had opened ({frames} \
             frames in all, at most {most} pixels, the last at {at:?} s)"
        );
        let nothing = |r: &Row| r.shares.iter().map(|s| s.hole).sum::<u32>();
        let mut holed = report.rows.iter().filter(|r| nothing(r) > 0);
        let (count, last) = (holed.clone().count(), holed.next_back().map(|r| r.t));
        let most = report.rows.iter().map(nothing).max().unwrap_or(0);
        println!(
            "pixels of land showing nothing: at most {most} in a frame, in {count} frames, the \
             last at {last:?} s"
        );
    }

    /// The share of the ground a short jump leaves behind that may show
    /// nothing in one frame ([`ReloadReport::left_holes`]). On the M3 at
    /// 1.5 km, with the hold (#465), at most 4 of its 8,356 pixels did, and
    /// only while nodes still waited: ground the old box's nodes had not
    /// drawn themselves -- most likely hidden from the old eye, so first
    /// load -- and the far terrain not yet either. With the hold off, 100
    /// did, for 1.5 s: 1.3% of the far band, under its 2%. Chosen, not
    /// derived.
    const LEFT_HOLES: f64 = 0.0025;

    fn assert_no_hole_in_the_far_band(report: &ReloadReport) {
        println!("{}", report.line());
        for line in report.timeline(0.25) {
            println!("{line}");
        }
        assert!(report.settled, "the jump back never settled");
        assert!(
            report.rows.iter().all(|r| r.shares[FAR].judged()),
            "the far band is not in the frame"
        );
        let worst = report
            .rows
            .iter()
            .max_by_key(|r| r.shares[FAR].hole)
            .expect("a frame");
        let far = worst.shares[FAR];
        println!(
            "the far band's worst frame: t {:.2} s, {} of its {} pixels ({:.3}%) showed nothing",
            worst.t,
            far.hole,
            far.pixels,
            far.hole_share() * 100.0
        );
        assert!(
            far.hole_share() <= HOLE_SHARE,
            "{:.2}% of the far band showed nothing at t {:.2} s",
            far.hole_share() * 100.0,
            worst.t
        );
        assert_eq!(report.outside_in_frames(), 0);
        // #466 itself: the ground the old box left behind -- what its
        // nodes drew past the new box -- does not go to nothing while the
        // far terrain has none of it ([`LEFT_HOLES`]).
        let (pixels, frames, most, last) = report.left_holes();
        println!(
            "the ground left behind: {pixels} pixels, showed nothing in {frames} frames, at most \
             {most} pixels, the last at {last:?} s"
        );
        assert!(
            pixels >= MIN_BAND_PIXELS,
            "only {pixels} pixels of ground the old box left behind are in the frame"
        );
        assert!(
            f64::from(most) <= LEFT_HOLES * f64::from(pixels),
            "{most} of the {pixels} pixels of ground the old box left behind showed nothing \
             in one frame, the last at {last:?} s"
        );
    }
}
