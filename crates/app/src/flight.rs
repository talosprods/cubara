//! `--bench flight`: how much of what a player sees while flying is still
//! loading.
//!
//! The owner, 2026-09-27, after flying around: "veel inladen ... zou fijn zijn
//! als dat consistenter goed is". A frame rate says nothing about that, and
//! neither does a golden image of a world loaded up front. So this flies the
//! game's own streaming ([`NodeStreaming`], [`FarStreaming`]) and the game's
//! own renderer, pointed at a texture instead of a window
//! ([`Renderer::offscreen`]), along a straight line at flying speed in real
//! time -- and then flies the same line again, stopping at every sampled
//! point until nothing is left to load. The fraction of pixels that differ
//! between the two at the same eye is what was still loading.
//!
//! Two passes rather than one: settling a second world at each point while
//! the first flies would hand the first's mesh workers free time, and it
//! would look better than a player's.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cubara_render::{CameraPose, Frame, Renderer};
use cubara_world::World;

use crate::far_streaming::{FarQuality, FarStreaming, FAR_VIEW_RADIUS};
use crate::frame_work::{FrameWork, Laps, Phase, Stopwatch};
use crate::streaming::{BlockBox, NodeStreaming};

/// Blocks per second: `cubara_sim::player`'s free-fly speed.
pub const FLY_SPEED: f32 = 24.0;

/// What frames clear to while measuring: magenta, a colour the land never
/// takes (the fog fades it into the sky's own colour), so a pixel showing it
/// is a pixel nothing was drawn on.
const NOTHING: wgpu::Color = wgpu::Color {
    r: 1.0,
    g: 0.0,
    b: 1.0,
    a: 1.0,
};

/// Whether an RGBA pixel shows [`NOTHING`].
pub(crate) fn shows_nothing(p: &[u8]) -> bool {
    p[0] >= 250 && p[1] <= 5 && p[2] >= 250
}

/// Per pixel of `frame`, whether it shows land: anything but [`NOTHING`].
pub(crate) fn land_of(frame: &Frame) -> Vec<bool> {
    frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| !shows_nothing(&p[..]))
        .collect()
}

/// Whether pixel `i` of a frame `width` pixels wide lies **inside land**:
/// `land` on it and on all four sides of it. The screen's border has a side
/// off screen, so it never does.
///
/// **The one rule for "not on a skyline"** (`BENCHMARKS.md` ⁸⁰): a stepped
/// ridge slides across pixel boundaries as the eye moves, and the pixels on
/// its edge go land, sky, land with nothing missing. A hole candidate is
/// judged by it on the frame before ([`HoleTracker`]), and a hole and a
/// stale pixel on the finished frame ([`confirm_holes`], [`stale_pixels`]).
pub(crate) fn inside_land(land: &[bool], width: usize, i: usize) -> bool {
    land[i] && land_on_four_sides(land, width, i)
}

/// Whether pixel `i` of a frame `width` pixels wide has `land` on all four
/// sides of it, whatever it shows itself: [`inside_land`]'s neighbourhood.
fn land_on_four_sides(land: &[bool], width: usize, i: usize) -> bool {
    let w = width.max(1);
    let (x, y) = (i % w, i / w);
    let rows = land.len() / w;
    x > 0
        && x + 1 < w
        && y > 0
        && y + 1 < rows
        && land[i - 1]
        && land[i + 1]
        && land[i - w]
        && land[i + w]
}

/// **The see-through pixels of a settled frame** (issues #460, #474): each
/// shows [`NOTHING`] and is **enclosed** ([`enclosed_nothing`]) -- land
/// closes it off from the screen's border, so it is not sky a skyline
/// shows. The flight's counters cannot see one: they hold each frame
/// against the finished frame at its eye, and a crack the finished frame has
/// too is no difference. In order.
///
/// Until #474 it counted a pixel only with land on all four sides
/// ([`inside_land`]'s neighbourhood): a hole whose pixels are each alone --
/// one pixel, a diagonal line -- but not one two pixels wide or tall, so a
/// crack seen face-on, a missing patch or a missing node read 0.
#[cfg(test)]
pub(crate) fn see_through_pixels(frame: &Frame) -> Vec<u32> {
    enclosed_nothing(&land_of(frame), frame.width as usize)
}

/// **The pixels showing nothing that land encloses** (issue #474): those
/// not 4-connected to the border of a screen `width` pixels wide through
/// pixels showing nothing -- a flood fill from the border, through
/// everything that is not `land`. A hole of any size or shape counts: one
/// pixel, a crack, a missing patch, a ring round an island of land. Sky over
/// a skyline does not: it reaches the border. Neither does a hole that opens
/// onto that sky, or onto the border; only a reference frame can see those.
/// In order.
#[cfg(test)]
pub(crate) fn enclosed_nothing(land: &[bool], width: usize) -> Vec<u32> {
    let w = width.max(1);
    let rows = land.len() / w;
    let on_border = |i: usize| {
        let (x, y) = (i % w, i / w);
        x == 0 || x + 1 == w || y == 0 || y + 1 >= rows
    };
    // Reached from the border through nothing.
    let mut open = vec![false; land.len()];
    let mut stack: Vec<usize> = (0..land.len())
        .filter(|&i| !land[i] && on_border(i))
        .collect();
    for &i in &stack {
        open[i] = true;
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        for (on_screen, j) in [
            (x > 0, i.wrapping_sub(1)),
            (x + 1 < w, i + 1),
            (y > 0, i.wrapping_sub(w)),
            (y + 1 < rows, i + w),
        ] {
            if on_screen && !land[j] && !open[j] {
                open[j] = true;
                stack.push(j);
            }
        }
    }
    (0..land.len())
        .filter(|&i| !land[i] && !open[i])
        .map(|i| i as u32)
        .collect()
}

/// **Whether the ray through a see-through pixel meets level 0's ground**
/// (issue #474): from `eye` along `dir` (a [`pixel_ray`]), through the
/// blocks `solid` says are ground, out to `reach` blocks across the ground
/// -- the distance it meets it at, or `None` if it rises clear of `ceiling`
/// or leaves `reach` first. What tells **enclosed sky the world really
/// has** -- seen through an arch, under an overhang -- from a hole in what
/// is drawn: through a hole the world's own ground is behind the pixel;
/// through an arch it is not. Never a size: a missing patch and an arch's
/// window can be the same size on screen.
///
/// `ceiling`: no ground stands above it, so a ray rising past it meets
/// none again.
#[cfg(test)]
pub(crate) fn meets_ground(
    eye: [f32; 3],
    dir: [f32; 3],
    reach: f32,
    ceiling: f32,
    solid: impl Fn([i32; 3]) -> bool,
) -> Option<f32> {
    let d = glam::Vec3::from(dir).normalize_or_zero();
    let across = d.x.hypot(d.z);
    // Along the ray: out to `reach` across the ground (straight up or down,
    // `reach` itself), and no further than the ceiling when it rises.
    let mut max = if across > 1e-6 { reach / across } else { reach };
    if d.y > 0.0 {
        max = max.min((ceiling - eye[1]) / d.y);
    }
    cubara_world::raycast(eye, d.to_array(), max, solid).map(|hit| hit.distance)
}

/// **Of a settled frame's see-through `candidates`
/// ([`see_through_pixels`]), the holes in the ground** (issue #461): those
/// `bare` still encloses -- the same frame drawn without the trees'
/// instances (`Renderer::set_trees_shown`), by the same rule;
/// and, second, the rest -- sky enclosed only with the trees drawn, under a
/// canopy or beside a trunk: a tree's outline, which is #433's measure
/// (one tree at every distance), not a hole. A hole in the ground is
/// enclosed whatever stands on it. Both in order.
#[cfg(test)]
pub(crate) fn holes_in_the_ground(candidates: &[u32], bare: &Frame) -> (Vec<u32>, Vec<u32>) {
    let enclosed = see_through_pixels(bare);
    candidates
        .iter()
        .copied()
        .partition(|i| enclosed.binary_search(i).is_ok())
}

/// The longest run of frames, at the flight's 60 Hz, that a pixel may show
/// nothing between two frames of land and still count as a hole rather than
/// sky it really looks at: half a second. Longer gaps are caught by the kept
/// frames' comparison with the finished frame.
const HOLE_MAX_FRAMES: u32 = 30;

/// Finds hole **candidates** in a sequence of frames: pixels **inside** land
/// -- land on all four sides -- that show nothing for at most
/// [`HOLE_MAX_FRAMES`], then land again. The owner's "laag detail niveau, dan
/// is het weg, heel kort daarna laadt het op een hoger niveau".
///
/// Inside, because a silhouette is not a hole: a stepped ridge against the sky
/// slides across pixel boundaries as the eye moves, and a pixel on its edge
/// goes land, sky, land within a few frames without anything missing (seen in
/// the first measurement: every such pixel was on a skyline). Sky that is
/// really there is not counted either -- it does not go back to land within
/// half a second on a straight flight -- nor is a run still open when the
/// flight ends. Pure, so the rule is tested without a GPU.
///
/// A candidate, not a hole (issue #384 decision 1): "inside" is judged on the
/// *previous* frame, so a ridge whose silhouette drops two pixels at a detail
/// swap flips a row of pixels whose upper neighbour was land a frame ago --
/// a pop, with nothing missing. A candidate counts as a hole only when the
/// finished frame at that frame's eye shows the pixel inside land
/// ([`confirm_holes`]).
pub struct HoleTracker {
    width: usize,
    /// Per pixel: whether it showed land in the last frame.
    land: Vec<bool>,
    /// Per pixel: the frame its current run of nothing began after land, or
    /// `u32::MAX`.
    run_start: Vec<u32>,
    frame: u32,
    /// Per frame: the pixels (indices into the frame) that were candidates
    /// in it.
    pub candidates: Vec<Vec<u32>>,
}

impl HoleTracker {
    /// For frames `width` pixels wide and `pixels` in all.
    pub fn new(width: usize, pixels: usize) -> Self {
        Self {
            width: width.max(1),
            land: vec![false; pixels],
            run_start: vec![u32::MAX; pixels],
            frame: 0,
            candidates: Vec::new(),
        }
    }

    /// Take the next frame: per pixel, whether it shows nothing. Returns the
    /// frames that got their first candidate from this one -- a run closes
    /// when land returns, so they are earlier frames, at most
    /// [`HOLE_MAX_FRAMES`] back -- in order, so the caller can keep those
    /// frames for the finished-frame check.
    pub fn push(&mut self, nothing: impl IntoIterator<Item = bool>) -> Vec<u32> {
        self.candidates.push(Vec::new());
        let before = self.land.clone();
        let mut newly = Vec::new();
        for (i, empty) in nothing.into_iter().enumerate() {
            if empty {
                // Inside land last frame, not on its edge ([`inside_land`]).
                if inside_land(&before, self.width, i) {
                    self.run_start[i] = self.frame;
                }
                self.land[i] = false;
            } else {
                let start = self.run_start[i];
                if start != u32::MAX && self.frame - start <= HOLE_MAX_FRAMES {
                    for f in start..self.frame {
                        let in_frame = &mut self.candidates[f as usize];
                        if in_frame.is_empty() {
                            newly.push(f);
                        }
                        in_frame.push(i as u32);
                    }
                }
                self.run_start[i] = u32::MAX;
                self.land[i] = true;
            }
        }
        self.frame += 1;
        newly.sort_unstable();
        newly.dedup();
        newly
    }

    /// Per frame, how many candidates it had.
    pub fn counts(&self) -> Vec<u32> {
        self.candidates.iter().map(|c| c.len() as u32).collect()
    }

    /// **The pixels showing land that was drawn, and is missing now**: each
    /// shows nothing, and has since a frame in which it was inside land
    /// ([`inside_land`]) -- however long ago. In order. What a stale pixel
    /// of the last frame pushed is split by ([`split_stale`]): the owner's
    /// flicker, where it is in this list, and first load where it is not.
    ///
    /// Judged per pixel -- per line of sight -- because that is what the
    /// owner sees flicker: a pixel that showed land, then sky, then land.
    /// Ground can go missing from a pixel while every patch and node that
    /// was drawn stays drawn: on the low flight at t 11.29 s the voxels'
    /// strip took over from the far terrain in front of a far patch, and
    /// that patch, a level coarser than the finished frame's for two
    /// frames, did not reach up to the pixel the strip had covered. No
    /// column, patch or node was "drawn, then missing" there, and the
    /// pixel blinked. A line of sight moves with the eye, so a long run
    /// may end on other ground than it began on; the finished frame's
    /// inside-land test is what keeps a moving skyline out.
    pub fn drawn_and_missing(&self) -> Vec<u32> {
        self.run_start
            .iter()
            .enumerate()
            .filter(|(_, &start)| start != u32::MAX)
            .map(|(i, _)| i as u32)
            .collect()
    }
}

/// A frame's stale pixels ([`stale_pixels`]), split by the owner's rule of
/// 2026-11-25 (#398): "het mag bij het orginele inladen 1 keer doorschijnend
/// zijn ... als het eenmaal ingeladen is, blijft het wel consistent".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaleSplit {
    /// Land that was drawn and is missing now -- **flicker**, which must
    /// never happen.
    pub flicker: Vec<u32>,
    /// Land not drawn yet -- **first load**, which may show through once
    /// while it loads.
    pub first_load: Vec<u32>,
}

/// Split `stale` by whether each pixel is in `drawn_and_missing`
/// ([`HoleTracker::drawn_and_missing`] of the same frame). Both in order.
pub fn split_stale(stale: &[u32], drawn_and_missing: &[u32]) -> StaleSplit {
    let (flicker, first_load) = stale
        .iter()
        .partition(|i| drawn_and_missing.binary_search(i).is_ok());
    StaleSplit {
        flicker,
        first_load,
    }
}

/// Of `candidates` (pixel indices of one frame, [`HoleTracker`]), the ones
/// that are holes: the finished frame at that frame's eye shows the pixel
/// **inside land** -- land on it and on all four sides ([`inside_land`]).
/// Issue #384 decision 1, whose goal is that a silhouette change is never
/// counted as a hole: a hole is geometry missing. A candidate the finished
/// frame shows sky at was a silhouette moving -- a pop -- not geometry
/// missing.
///
/// **So is one on the finished frame's own silhouette edge**: a pop (what
/// `POPS:` measures), not a hole -- the rule the stale pixels were already
/// judged by (`BENCHMARKS.md` ⁸⁰). Found on the low flight (frame 326 of a
/// run of PR #441): while the far terrain stands in for a strip of ground
/// the voxels are taking over (`NodeStreaming::voxel_box`), a frame shows
/// that strip's skyline as the far terrain draws it, and a sliver of sky a
/// fifth of a pixel wide between two ridges there slid across a pixel the
/// voxels' skyline covers in the finished frame -- with sky directly above
/// it. Nothing was missing; the frame drew the same ground at another level
/// of detail (the test `a_sliver_on_the_finished_frames_skyline_is_not_a_hole`).
pub fn confirm_holes(candidates: &[u32], finished: &Frame) -> Vec<u32> {
    let land = land_of(finished);
    let width = finished.width as usize;
    candidates
        .iter()
        .copied()
        .filter(|&i| inside_land(&land, width, i as usize))
        .collect()
}

/// A box of pixels on the screen, `x1`/`y1` exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenBox {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl ScreenBox {
    pub fn contains(&self, x: u32, y: u32) -> bool {
        (self.x0..self.x1).contains(&x) && (self.y0..self.y1).contains(&y)
    }
}

/// How far in front of the eye, in clip-space `w` (blocks along the look),
/// a point must be to project: the near plane [`screen_box`] cuts a box's
/// edges at.
const SCREEN_BOX_NEAR: f32 = 1e-3;

/// Where the world-space box `min..max` lands on a `width` x `height` screen
/// seen through `view_proj`: the screen box around its projected corners,
/// cut to the screen. The part behind the eye projects to nowhere sensible,
/// so the box's edges are first cut at the near plane
/// ([`SCREEN_BOX_NEAR`]) and the cut points projected too: a box around the
/// eye takes the whole screen, one beside the eye only the part in front.
/// `None` when nothing of it is on screen.
pub fn screen_box(
    min: [f32; 3],
    max: [f32; 3],
    view_proj: glam::Mat4,
    width: u32,
    height: u32,
) -> Option<ScreenBox> {
    let (w, h) = (width as f32, height as f32);
    let corners: Vec<glam::Vec4> = (0..8)
        .map(|corner: usize| {
            let pick = |axis: usize| {
                if corner & (1 << axis) == 0 {
                    min[axis]
                } else {
                    max[axis]
                }
            };
            view_proj * glam::vec4(pick(0), pick(1), pick(2), 1.0)
        })
        .collect();
    let in_front = |p: &glam::Vec4| p.w > SCREEN_BOX_NEAR;
    let mut points: Vec<glam::Vec4> = corners.iter().copied().filter(in_front).collect();
    // Each edge joins two corners that differ in one axis' bit; where an
    // edge crosses the near plane, the crossing (linear in clip space)
    // stands in for the corner behind.
    for a in 0..8 {
        for axis in 0..3 {
            let b = a | (1 << axis);
            if b == a || in_front(&corners[a]) == in_front(&corners[b]) {
                continue;
            }
            let (pa, pb) = (corners[a], corners[b]);
            let s = (pa.w - SCREEN_BOX_NEAR) / (pa.w - pb.w);
            points.push(pa + (pb - pa) * s);
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &points {
        let sx = (p.x / p.w + 1.0) * 0.5 * w;
        let sy = (1.0 - p.y / p.w) * 0.5 * h;
        x0 = x0.min(sx);
        y0 = y0.min(sy);
        x1 = x1.max(sx);
        y1 = y1.max(sy);
    }
    let b = ScreenBox {
        x0: x0.floor().clamp(0.0, w) as u32,
        y0: y0.floor().clamp(0.0, h) as u32,
        x1: x1.ceil().clamp(0.0, w) as u32,
        y1: y1.ceil().clamp(0.0, h) as u32,
    };
    (!points.is_empty() && b.x0 < b.x1 && b.y0 < b.y1).then_some(b)
}

/// Per pixel of a `width` x `height` frame, whether it lies inside any of
/// `boxes` -- so a pixel under two boxes is visited once.
fn coverage(boxes: &[ScreenBox], width: u32, height: u32) -> Vec<bool> {
    let mut mask = vec![false; (width * height) as usize];
    for b in boxes {
        for y in b.y0.min(height)..b.y1.min(height) {
            let row = (y * width) as usize;
            mask[row + b.x0.min(width) as usize..row + b.x1.min(width) as usize].fill(true);
        }
    }
    mask
}

/// An RGBA pixel's luminance (Rec. 601), 0..=255.
fn luminance(p: &[u8]) -> u8 {
    ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32) / 1000) as u8
}

/// The goldens' per-pixel tolerance (`crates/render/tests/golden.rs`): a
/// luminance change up to this between two frames is noise, not a pop.
pub const POP_TOLERANCE: u8 = 12;

/// Pixels inside any of `boxes` whose luminance changes by more than
/// `tolerance` from `before` to `after`, or that go between land and
/// nothing -- the first half of a pop (issue #384 decision 2). Pure: two
/// frames and the boxes.
///
/// The land/nothing flip is counted on its own because the flight clears to
/// magenta ([`NOTHING`]), whose luminance (105) is that of mid-green grass:
/// a ridge giving way to the clear colour would otherwise be invisible to a
/// luminance test, and that is the pop the owner sees.
pub fn changed_pixels(before: &Frame, after: &Frame, boxes: &[ScreenBox], tolerance: u8) -> u32 {
    let (b, a) = (
        before.pixels.as_chunks::<4>().0,
        after.pixels.as_chunks::<4>().0,
    );
    let inside = coverage(boxes, after.width, after.height);
    a.iter()
        .zip(b)
        .zip(inside)
        .filter(|((pa, pb), inside)| *inside && pixel_changed(&pa[..], &pb[..], tolerance))
        .count() as u32
}

/// Whether one pixel changed from `before` to `after`, as [`changed_pixels`]
/// counts it: its luminance moved by more than `tolerance`, or it went
/// between land and nothing. The one definition, for every count of it.
fn pixel_changed(after: &[u8], before: &[u8], tolerance: u8) -> bool {
    shows_nothing(after) != shows_nothing(before)
        || luminance(after).abs_diff(luminance(before)) > tolerance
}

/// The largest vertical shift, in pixels, of the land/sky boundary -- the
/// topmost row showing land in a column -- inside any of `boxes`, from
/// `before` to `after`: the second half of a pop (issue #384 decision 2), a
/// ridge's silhouette dropping or rising at a detail swap. A column with no
/// land in one of the two frames inside the box has no boundary there and
/// is left to [`changed_pixels`].
pub fn silhouette_shift(before: &Frame, after: &Frame, boxes: &[ScreenBox]) -> u32 {
    silhouette_shift_by(nothing_at(before), nothing_at(after), boxes)
}

/// Whether `frame` shows [`NOTHING`] at `(x, y)`.
fn nothing_at(frame: &Frame) -> impl Fn(u32, u32) -> bool + '_ {
    let w = frame.width as usize;
    let px = frame.pixels.as_chunks::<4>().0;
    move |x, y| shows_nothing(&px[y as usize * w + x as usize][..])
}

/// [`silhouette_shift`] over any two frames that can say whether a pixel
/// shows nothing (`(x, y)`): the one definition of the silhouette's shift,
/// for whole frames and for #380's pop measure, which keeps only that much
/// of each frame ([`NothingMap`]).
fn silhouette_shift_by(
    before: impl Fn(u32, u32) -> bool,
    after: impl Fn(u32, u32) -> bool,
    boxes: &[ScreenBox],
) -> u32 {
    let skyline = |nothing: &dyn Fn(u32, u32) -> bool, x: u32, bx: &ScreenBox| {
        (bx.y0..bx.y1).find(|&y| !nothing(x, y))
    };
    let (before, after, skyline) = (&before, &after, &skyline);
    boxes
        .iter()
        .flat_map(|bx| {
            (bx.x0..bx.x1)
                .filter_map(move |x| Some(skyline(before, x, bx)?.abs_diff(skyline(after, x, bx)?)))
        })
        .max()
        .unwrap_or(0)
}

/// Pixels inside any of `boxes` that flip between showing [`NOTHING`] and
/// showing land, from `before` to `after` -- #380's pop-measure diagnostic
/// (decision 7/D), printed beside the deciding `changed_pixels` number,
/// never in place of it (#380's plan §4.1: "diagnostics, never deciding").
/// A subset of what `changed_pixels` counts.
///
/// `#[cfg(test)]`: PR 1 of #380 is measurement only (nothing it builds is
/// wired into `fly()` yet), so this is reachable only from
/// `print_swap_pop`. PR 2b wires it into the real measurement and drops the
/// gate.
#[cfg(test)]
pub fn land_nothing_flips(before: &Frame, after: &Frame, boxes: &[ScreenBox]) -> u32 {
    let (b, a) = (
        before.pixels.as_chunks::<4>().0,
        after.pixels.as_chunks::<4>().0,
    );
    let inside = coverage(boxes, after.width, after.height);
    a.iter()
        .zip(b)
        .zip(inside)
        .filter(|((pa, pb), inside)| *inside && shows_nothing(&pa[..]) != shows_nothing(&pb[..]))
        .count() as u32
}

/// Of the pixels [`changed_pixels`] would count inside `boxes` between
/// `before` and `after`, the share that are land in *both* frames -- #380's
/// other pop-measure diagnostic (decision 7/D). This is the part a height
/// slide cannot spread: where the fine and coarse tops coincide, the
/// hand-over is a one-frame texture-tile and AO switch over land that was
/// already there (the review's B1/§0.3 finding), not a silhouette moving.
/// `0.0` when nothing inside `boxes` changed.
///
/// `#[cfg(test)]`: see [`land_nothing_flips`]'s doc comment.
#[cfg(test)]
pub fn land_to_land_share(
    before: &Frame,
    after: &Frame,
    boxes: &[ScreenBox],
    tolerance: u8,
) -> f64 {
    let (b, a) = (
        before.pixels.as_chunks::<4>().0,
        after.pixels.as_chunks::<4>().0,
    );
    let inside = coverage(boxes, after.width, after.height);
    let (mut changed, mut land_land) = (0u32, 0u32);
    for ((pa, pb), is_inside) in a.iter().zip(b).zip(inside) {
        if !is_inside {
            continue;
        }
        let (a_nothing, b_nothing) = (shows_nothing(&pa[..]), shows_nothing(&pb[..]));
        if pixel_changed(&pa[..], &pb[..], tolerance) {
            changed += 1;
            if !a_nothing && !b_nothing {
                land_land += 1;
            }
        }
    }
    if changed == 0 {
        0.0
    } else {
        land_land as f64 / changed as f64
    }
}

/// One swap's pop: what changed on screen inside the swapped nodes' boxes
/// between the frame before and the frame of the swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pop {
    /// The frame of the real-time pass the swap was applied in.
    pub frame: u32,
    /// Nodes that left in it.
    pub nodes: usize,
    /// [`changed_pixels`].
    pub pixels: u32,
    /// [`silhouette_shift`].
    pub silhouette: u32,
}

/// The pops of one flight, summarised.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PopStats {
    pub count: usize,
    pub pixels_p50: u32,
    pub pixels_p99: u32,
    pub pixels_max: u32,
    pub silhouette_p50: u32,
    pub silhouette_p99: u32,
    pub silhouette_max: u32,
}

impl PopStats {
    pub fn of(pops: &[Pop]) -> Self {
        if pops.is_empty() {
            return Self::default();
        }
        let dist = |pick: fn(&Pop) -> u32| {
            let mut sorted: Vec<u32> = pops.iter().map(pick).collect();
            sorted.sort_unstable();
            let at = |per_mille: usize| sorted[(sorted.len() - 1) * per_mille / 1000];
            (at(500), at(990), *sorted.last().unwrap())
        };
        let (pixels_p50, pixels_p99, pixels_max) = dist(|p| p.pixels);
        let (silhouette_p50, silhouette_p99, silhouette_max) = dist(|p| p.silhouette);
        Self {
            count: pops.len(),
            pixels_p50,
            pixels_p99,
            pixels_max,
            silhouette_p50,
            silhouette_p99,
            silhouette_max,
        }
    }
}

/// A pixel counts as still loading when a channel is off by more than this
/// from the finished frame. Far above what a far patch one level coarser or
/// a node one level off moves a pixel by on open ground, far below ground
/// against sky.
pub(crate) const TOLERANCE: u8 = 40;

/// What to fly.
#[derive(Clone, Debug)]
pub struct Flight {
    pub start: [f32; 3],
    /// The direction flown, which is also the one looked in.
    pub look: [f32; 3],
    pub speed: f32,
    pub seconds: f32,
    /// Frames per second the flight is paced at: a monitor's refresh rate,
    /// since the renderer uploads a fixed number of meshes per frame.
    pub fps: u32,
    /// How often a frame is kept to compare, in seconds of flight.
    pub every: f32,
    pub size: (u32, u32),
    pub quality: FarQuality,
    /// The far terrain's quads this many times as wide on screen as
    /// `quality` names them: the game's
    /// ([`FAR_QUAD_SCALE`](crate::far_streaming::FAR_QUAD_SCALE)) unless
    /// `--far-quad-scale` asked for another.
    pub far_quad_scale: f64,
    /// Whether the far terrain draws the world's trees (issue #433 item
    /// 1): `--far-trees off` flies the same commit over bare far ground.
    pub far_trees: bool,
    /// Whether the levels of detail morph into each other over distance
    /// (issue #380's study, the game's default) or swap as before
    /// (`--no-morph`), so one binary flies both.
    pub morph: bool,
    /// How a detail swap is shown (issue #492's A/B): the morph and the
    /// slide, the game's, or `--transition dither`, a dithered cross-fade
    /// with every level at its own heights -- [`morph`](Self::morph) is
    /// then not read.
    pub transition: cubara_render::Transition,
    /// How long a detail swap slides (issue #380, R6) or dissolves (#492):
    /// the game's `cubara_render::FADE` (`DITHER_FADE` dissolving), or
    /// `--swap-fade-ms N` (0: at once, as before R6), so one binary flies
    /// all of them.
    pub swap_fade: Duration,
    /// The voxel rings flown with: the game's
    /// ([`Rings::GAME`](crate::ring_schedule::Rings::GAME)), or
    /// `--ring-schedule`'s (issue #492), so one binary flies both.
    pub rings: crate::ring_schedule::Rings,
}

/// Where the eye is `t` seconds into `flight`.
pub fn eye_at(flight: &Flight, t: f32) -> [f32; 3] {
    if let Some(p) = crate::tour::path() {
        return p.eye(f64::from(t));
    }
    let dir = glam::Vec3::from(flight.look).normalize_or_zero();
    (glam::Vec3::from(flight.start) + dir * flight.speed * t).to_array()
}

/// How far from spawn [`toward_peak`] looks for a mountain, in blocks.
const PEAK_SEARCH: i32 = 4096;

/// How far before the peak the flight toward it starts, in blocks: inside the
/// far terrain, so the flight crosses the voxel rings' edges on the way in.
const PEAK_APPROACH: f32 = 900.0;

/// The owner's flight toward a mountain: the tallest surface within
/// [`PEAK_SEARCH`] of spawn, approached level at its summit's height from
/// [`PEAK_APPROACH`] away on the side facing spawn. Returns the start and the
/// direction. Deterministic for a seed: a 32-block grid, ties to the first.
pub fn toward_peak(gen: &cubara_world::WorldGen) -> ([f32; 3], [f32; 3]) {
    let mut best = (i32::MIN, 0, 0);
    for x in (-PEAK_SEARCH..=PEAK_SEARCH).step_by(32) {
        for z in (-PEAK_SEARCH..=PEAK_SEARCH).step_by(32) {
            let h = gen.surface_height(x, z);
            if h > best.0 {
                best = (h, x, z);
            }
        }
    }
    let (h, px, pz) = best;
    let peak = glam::vec2(px as f32, pz as f32);
    let away = (-peak).normalize_or(glam::Vec2::X);
    let start = peak + away * PEAK_APPROACH;
    let y = h as f32 + 3.0;
    let look = glam::vec3(peak.x - start.x, 0.0, peak.y - start.y).normalize();
    log::info!("flight: toward the peak at ({px}, {h}, {pz}), from {start:.0}");
    ([start.x, y, start.y], look.to_array())
}

/// The fraction of `live`'s pixels more than [`TOLERANCE`] off `settled`'s.
pub fn loading_fraction(live: &Frame, settled: &Frame) -> f64 {
    cubara_render::headless::compare(&live.pixels, &settled.pixels, TOLERANCE).differing_fraction
}

/// One kept frame: when, where, and how much of it was still loading.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Its frame of the real-time pass.
    pub frame: u32,
    pub t: f32,
    pub eye: [f32; 3],
    pub loading: f64,
    /// The share of its pixels that showed nothing where the finished frame
    /// shows land: stale terrain ([`stale_pixels`]).
    pub stale: f64,
    /// The share of its pixels that are stale *and* lie inside the screen box
    /// of a node whose swap lag was open on that frame ([`attribute_stale`],
    /// share (a)).
    pub stale_late: f64,
    /// The share of its pixels that are stale, under no open swap, and inside
    /// the screen box of a node the search could see that was not resident
    /// yet ([`attribute_stale`], share (b)): land still loading, with the far
    /// terrain or a coarser node standing in.
    pub stale_loading: f64,
    /// The share of its pixels that are stale and showed land drawn before
    /// ([`split_stale`]'s flicker); the rest of `stale` is first load.
    pub flicker: f64,
}

/// Where a kept frame's stale pixels fall (issue #398 decision 1): under a
/// node whose swap lag is open (`late`, share (a)); else under a node the
/// search could see that is not resident yet (`loading`, share (b)); else
/// nowhere this measurement can name (`other`, share (c)) -- the far
/// terrain's own error at the join, for one. Counts of pixels; the three sum
/// to the stale pixels given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaleShares {
    pub late: usize,
    pub loading: usize,
    pub other: usize,
}

/// Attribute `pixels` (indices into a frame `width` wide, [`stale_pixels`])
/// to the three shares of [`StaleShares`], when `late` are the screen boxes
/// of the nodes whose swap lag was open and `loading` those of the visible
/// nodes not yet resident. A pixel under both counts as late: a held node
/// and the children replacing it cover the same ground, so every late pixel
/// is under a loading box too, and the swap is the lever that moves it.
///
/// A pixel under neither box is asked of `in_strip`: whether what it looks
/// at lies where the voxel nodes should draw but do not yet
/// ([`in_voxel_strip`], the far terrain standing in) -- loading too, by a
/// node no list names yet because the search for the eye's chunk has not
/// answered. Only those pixels are asked, so the caller can afford a ray
/// march per answer.
pub fn attribute_stale(
    pixels: &[u32],
    width: u32,
    late: &[ScreenBox],
    loading: &[ScreenBox],
    mut in_strip: impl FnMut(u32) -> bool,
) -> StaleShares {
    let mut shares = StaleShares::default();
    for &i in pixels {
        let (x, y) = (i % width, i / width);
        let under = |boxes: &[ScreenBox]| boxes.iter().any(|b| b.contains(x, y));
        if under(late) {
            shares.late += 1;
        } else if under(loading) || in_strip(i) {
            shares.loading += 1;
        } else {
            shares.other += 1;
        }
    }
    shares
}

/// Whether the point `p` (blocks) lies inside the box `want` the voxel nodes
/// should draw and outside the box `hole` they draw now
/// (`NodeStreaming::far_strip`): the strip the far terrain stands in for
/// until the nodes there are drawn. Boxes are `max` exclusive.
pub fn in_voxel_strip(p: [f32; 3], hole: BlockBox, want: BlockBox) -> bool {
    in_box(p, want) && !in_box(p, hole)
}

/// Whether `p` lies in the box, `max` exclusive.
fn in_box(p: [f32; 3], (min, max): BlockBox) -> bool {
    (0..3).all(|a| min[a] <= p[a] && p[a] < max[a])
}

/// Where a stale pixel's ray met the ground: how far along it, and the
/// point, in blocks.
pub type Hit = (f32, [f32; 3]);

/// Where share (c)'s pixels look, from their rays' hits ([`surface_hit`]):
/// how many meet ground beyond `reach`, the box the voxel nodes cover (the
/// far terrain's), how many meet nothing (sky), and the nearest and farthest
/// hit. What says whether (c) is the far terrain's (issue #398 decision 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarLook {
    pub far: usize,
    pub sky: usize,
    pub nearest: f32,
    pub farthest: f32,
}

impl FarLook {
    pub fn of(hits: impl IntoIterator<Item = Option<Hit>>, reach: BlockBox) -> Self {
        let mut look = Self {
            far: 0,
            sky: 0,
            nearest: f32::MAX,
            farthest: 0.0,
        };
        for hit in hits {
            match hit {
                Some((d, p)) => {
                    look.nearest = look.nearest.min(d);
                    look.farthest = look.farthest.max(d);
                    if !in_box(p, reach) {
                        look.far += 1;
                    }
                }
                None => look.sky += 1,
            }
        }
        look
    }
}

/// What was still loading when a kept frame was drawn (issue #398).
#[derive(Clone, Debug, Default)]
struct Loading {
    /// `NodeStreaming::loading_nodes`: boxes in blocks.
    nodes: Vec<BlockBox>,
    /// `NodeStreaming::far_strip`: the hole the far terrain leaves and the
    /// box the voxels want, while they differ.
    strip: Option<(BlockBox, BlockBox)>,
    /// `NodeStreaming::search_behind`.
    search_behind: bool,
}

/// The pixels (indices) where `live` shows nothing and `settled` shows land
/// on the pixel and on all four sides of it: **stale terrain** (issue #384
/// decision 3) -- a coarse node still drawn where the finished frame has the
/// finer one's land, its lower silhouette showing sky. Inside land, so a
/// skyline drawn a pixel differently (the live pass's far terrain was
/// selected a little behind the eye) is not counted. See [`HoleTracker`].
pub fn stale_pixels(live: &Frame, settled: &Frame) -> Vec<u32> {
    let land = land_of(settled);
    let width = settled.width as usize;
    live.pixels
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, l)| shows_nothing(&l[..]) && inside_land(&land, width, *i))
        .map(|(i, _)| i as u32)
        .collect()
}

/// How many of `pixels` (indices into a frame `width` wide) lie inside any
/// of `boxes`: the stale pixels under a late swap (issue #384 decision 3),
/// when `boxes` are the screen boxes of the nodes whose swap lag was open.
pub fn under_boxes(pixels: &[u32], width: u32, boxes: &[ScreenBox]) -> usize {
    pixels
        .iter()
        .filter(|&&i| {
            let (x, y) = (i % width, i / width);
            boxes.iter().any(|b| b.contains(x, y))
        })
        .count()
}

/// The direction through the centre of pixel `(x, y)` of a `width` x
/// `height` screen seen from a camera looking along `look` -- the renderer's
/// own projection: a 60-degree vertical field of view, `Y` up. Normalised.
pub fn pixel_ray(look: [f32; 3], width: u32, height: u32, x: u32, y: u32) -> [f32; 3] {
    let forward = glam::Vec3::from(look).normalize_or(glam::Vec3::X);
    let right = forward.cross(glam::Vec3::Y).normalize_or(glam::Vec3::Z);
    let up = right.cross(forward);
    let aspect = width as f32 / height.max(1) as f32;
    let t = 30f32.to_radians().tan();
    let ndc_x = (x as f32 + 0.5) / width.max(1) as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / height.max(1) as f32 * 2.0;
    (forward + right * (ndc_x * t * aspect) + up * (ndc_y * t))
        .normalize()
        .to_array()
}

/// How far along `dir` from `eye` the terrain surface is first met, marching
/// `step` blocks at a time out to `max`: the first sample at or below the
/// surface (`height(x, z)` is the surface block's top, so a sample under
/// `height + 1` is in the ground). `None` when the ray leaves `max` without
/// touching ground -- sky. For placing a stale pixel in the world (issue
/// #398): the generator's height field, so no GPU and no streaming state.
pub fn surface_hit(
    height: impl Fn(i32, i32) -> i32,
    eye: [f32; 3],
    dir: [f32; 3],
    max: f32,
    step: f32,
) -> Option<f32> {
    let (eye, dir) = (glam::Vec3::from(eye), glam::Vec3::from(dir));
    let step = step.max(1e-3);
    let mut d = 0.0;
    while d <= max {
        let p = eye + dir * d;
        let h = height(p.x.floor() as i32, p.z.floor() as i32);
        if p.y < h as f32 + 1.0 {
            return Some(d);
        }
        d += step;
    }
    None
}

/// Draw a red ring, two pixels thick, around the pixels at `indices` (into
/// a frame `frame.width` wide) -- 4 to 5 pixels outside their bounding box
/// -- so a frame dump shows where the counted pixels are without covering
/// them, or each other.
pub fn mark_pixels(frame: &mut Frame, indices: &[u32]) {
    let (w, h) = (frame.width as i64, frame.height as i64);
    let Some(&first) = indices.first() else {
        return;
    };
    let at = |i: u32| (i as i64 % w, i as i64 / w);
    let (mut x0, mut y0) = at(first);
    let (mut x1, mut y1) = (x0, y0);
    for &i in indices {
        let (x, y) = at(i);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    for py in y0 - 5..=y1 + 5 {
        for px in x0 - 5..=x1 + 5 {
            let outside = (x0 - px).max(px - x1).max(y0 - py).max(py - y1);
            if outside < 4 || !(0..w).contains(&px) || !(0..h).contains(&py) {
                continue;
            }
            let i = ((py * w + px) * 4) as usize;
            frame.pixels[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
    }
}

/// The swap-lag distribution for one flight (issue #378): how long a node
/// that should have been swapped for a different level of detail kept being
/// drawn. `NodeStreaming` only counts frames of its own `update` calls (rule
/// 2: no clock inside it); this is where those become milliseconds, with
/// the flight's own pacing, and blocks travelled, with its speed -- the two
/// units decision 3 asks the report to carry.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwapLagStats {
    pub count: usize,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub p50_blocks: f64,
    pub p90_blocks: f64,
    pub p99_blocks: f64,
    pub max_blocks: f64,
}

impl SwapLagStats {
    /// `lags` is [`crate::streaming::NodeStreaming::swap_lags`]'s frame
    /// counts; `frames_per_second` and `speed` (blocks/s) convert a frame
    /// count to time and distance the way the flight itself paced and moved.
    /// The rate is the one the flight *achieved*, frames drawn over seconds
    /// flown -- not the one it asked for: a frame that runs late is not made
    /// up (`fly`'s pacing), so under load a frame is longer than 1/`fps` and
    /// the nominal rate would understate the lag.
    pub fn of(lags: &[u64], frames_per_second: f64, speed: f32) -> Self {
        if lags.is_empty() {
            return Self::default();
        }
        let mut sorted = lags.to_vec();
        sorted.sort_unstable();
        let at = |per_mille: usize| sorted[(sorted.len() - 1) * per_mille / 1000] as f64;
        let rate = frames_per_second.max(1e-3);
        let ms_per_frame = 1000.0 / rate;
        let blocks_per_frame = speed as f64 / rate;
        let (p50, p90, p99, max) = (at(500), at(900), at(990), *sorted.last().unwrap() as f64);
        Self {
            count: sorted.len(),
            p50_ms: p50 * ms_per_frame,
            p90_ms: p90 * ms_per_frame,
            p99_ms: p99 * ms_per_frame,
            max_ms: max * ms_per_frame,
            p50_blocks: p50 * blocks_per_frame,
            p90_blocks: p90 * blocks_per_frame,
            p99_blocks: p99 * blocks_per_frame,
            max_blocks: max * blocks_per_frame,
        }
    }
}

/// What a flight found.
#[derive(Debug)]
pub struct FlightReport {
    pub samples: Vec<Sample>,
    /// The part of each frame of the real-time pass the game spent streaming
    /// and drawing, in seconds. Not the whole frame: the rest is this
    /// measurement's sleep standing in for a display, and a sleep wakes when
    /// it likes -- about 4 ms late at p99 on an idle M3.
    pub work_times: Vec<f32>,
    /// The same frames' work phase by phase, with what each phase counted
    /// (issue #454): each one's total is its [`work_times`](Self::work_times)
    /// entry.
    pub frame_work: Vec<FrameWork>,
    /// Per frame of the real-time pass, the pixels that were holes: candidates
    /// ([`HoleTracker`]) the finished frame confirmed ([`confirm_holes`]).
    pub holes: Vec<u32>,
    /// Per frame, how many of [`holes`](Self::holes) lay inside the screen
    /// box of a node whose swap lag was open on that frame -- the same
    /// attribution as the stale term's, so a "hole" that is a late swap's
    /// silhouette can be told from one that is not.
    pub holes_late: Vec<u32>,
    /// Per frame of the real-time pass, the candidates before confirmation.
    pub candidates: Vec<u32>,
    /// Every how-manieth candidate frame was checked against the finished
    /// frame (issue #384 decision 1): 1 is all of them.
    pub checked_every: usize,
    /// Pixels in a frame.
    pub pixels: usize,
    /// Every swap of the real-time pass, with what it changed on screen.
    pub pops: Vec<Pop>,
    /// How long a node kept being drawn after it should have swapped for a
    /// different level of detail (issue #378) -- the live pass only; the
    /// settled pass jumps around and is not what a player experiences.
    pub swap_lags: SwapLagStats,
    /// How often the world was copied while this ran, and what one copy
    /// weighs (issue #387).
    pub world_clones: WorldClones,
    /// What the chunk arena refused for want of room (issue #434): holes
    /// from a full arena, told apart from the holes of loading above.
    pub arena_overflows: ArenaOverflows,
}

/// What a flight's detail swaps cost its frames ([`FlightReport::transition_line`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransitionCost {
    pub frames: usize,
    /// Frames with a node sliding or dissolving.
    pub fading_frames: usize,
    /// Frames that drew a dissolving node.
    pub dissolving_frames: usize,
    /// Nodes in the arena, and in view: mean and most.
    pub resident: (f64, u64),
    pub drawn: (f64, u64),
    /// Nodes fading, over the frames with one: mean and most.
    pub fading: (f64, u64),
    /// Draws of dissolving nodes, over the frames with one: mean and most.
    pub dissolving_draws: (f64, u64),
    /// Mean work of a frame with a fade under way and of one without, ms.
    pub work_fading_ms: f64,
    pub work_resting_ms: f64,
}

impl TransitionCost {
    pub fn of(frames: &[FrameWork]) -> Self {
        use crate::frame_work::Count;
        let stat = |of: &[&FrameWork], what: Count| {
            let sum: u64 = of.iter().map(|f| f.count(what)).sum();
            let most = of.iter().map(|f| f.count(what)).max().unwrap_or(0);
            (sum as f64 / of.len().max(1) as f64, most)
        };
        let work_ms = |of: &[&FrameWork]| {
            of.iter().map(|f| f.total().as_secs_f64()).sum::<f64>() * 1e3 / of.len().max(1) as f64
        };
        let all: Vec<&FrameWork> = frames.iter().collect();
        let (fading, resting): (Vec<&FrameWork>, Vec<&FrameWork>) =
            all.iter().partition(|f| f.count(Count::Fading) > 0);
        let dissolving: Vec<&FrameWork> = all
            .iter()
            .copied()
            .filter(|f| f.count(Count::DissolvingDraws) > 0)
            .collect();
        Self {
            frames: all.len(),
            fading_frames: fading.len(),
            dissolving_frames: dissolving.len(),
            resident: stat(&all, Count::Resident),
            drawn: stat(&all, Count::Drawn),
            fading: stat(&fading, Count::Fading),
            dissolving_draws: stat(&dissolving, Count::DissolvingDraws),
            work_fading_ms: work_ms(&fading),
            work_resting_ms: work_ms(&resting),
        }
    }

    pub fn line(&self, flight: &Flight) -> String {
        let how = match flight.transition {
            cubara_render::Transition::Dither => "dither",
            cubara_render::Transition::Morph if flight.morph => "morph",
            cubara_render::Transition::Morph => "morph (off)",
        };
        format!(
            "TRANSITION: {how}, {} ms | nodes resident mean {:.0} max {}, drawn mean {:.0} \
             max {} | a fade under way on {} of {} frames, fading nodes mean {:.1} max {} | \
             dissolving nodes drawn on {} frames, their draws mean {:.1} max {} | work mean \
             {:.2} ms with a fade under way, {:.2} ms without",
            flight.swap_fade.as_millis(),
            self.resident.0,
            self.resident.1,
            self.drawn.0,
            self.drawn.1,
            self.fading_frames,
            self.frames,
            self.fading.0,
            self.fading.1,
            self.dissolving_frames,
            self.dissolving_draws.0,
            self.dissolving_draws.1,
            self.work_fading_ms,
            self.work_resting_ms,
        )
    }
}

/// What a run's chunk arena refused for want of room, and what room it had
/// (issue #434). Every one is a hole that is not a late mesh: the capacity
/// did not hold the selection. Zero on every standard flight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArenaOverflows {
    /// Inserts refused, counting each retry of the same node.
    pub refused_inserts: u64,
    /// Different nodes refused.
    pub refused_nodes: u32,
    pub vertices_capacity: u32,
    pub indices_capacity: u32,
}

impl ArenaOverflows {
    pub fn of(usage: cubara_render::ArenaUsage) -> Self {
        Self {
            refused_inserts: usage.refused_inserts,
            refused_nodes: usage.refused_nodes,
            vertices_capacity: usage.vertices_capacity,
            indices_capacity: usage.indices_capacity,
        }
    }

    /// The `ARENA OVERFLOWS` term of a bench line.
    pub fn term(&self) -> String {
        format!(
            "ARENA OVERFLOWS: {} refused inserts for {} nodes (arena {} vertices, {} indices)",
            self.refused_inserts, self.refused_nodes, self.vertices_capacity, self.indices_capacity,
        )
    }
}

/// `World` clones over a run: the count, what one clone copies, and the run's
/// length -- the `clones/s` and `bytes/s` of issue #387, which asked for them
/// to be measured before the snapshot was redesigned. A clone is paid by an
/// `Arc::make_mut` that finds its `Arc` shared, so the count says how often
/// the tick met a mesh job's held snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldClones {
    pub clones: u64,
    pub bytes_each: usize,
    pub seconds: f32,
}

impl WorldClones {
    pub fn clones_per_second(&self) -> f64 {
        self.clones as f64 / f64::from(self.seconds.max(f32::EPSILON))
    }

    pub fn bytes_per_second(&self) -> f64 {
        self.clones_per_second() * self.bytes_each as f64
    }

    /// The `WORLD CLONES` term of a bench line.
    pub fn term(&self) -> String {
        format!(
            "WORLD CLONES: {} in {:.1} s = {:.1} clones/s, {:.0} bytes/s ({} bytes each)",
            self.clones,
            self.seconds,
            self.clones_per_second(),
            self.bytes_per_second(),
            self.bytes_each,
        )
    }
}

impl FlightReport {
    /// The share of kept frames with more than `fraction` of the screen still
    /// loading.
    pub fn frames_over(&self, fraction: f64) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let over = self.samples.iter().filter(|s| s.loading > fraction).count();
        over as f64 / self.samples.len() as f64
    }

    /// The mean fraction of the screen still loading.
    pub fn mean(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        self.samples.iter().map(|s| s.loading).sum::<f64>() / self.samples.len() as f64
    }

    /// The worst kept frame.
    pub fn worst(&self) -> Option<Sample> {
        self.samples
            .iter()
            .copied()
            .max_by(|a, b| a.loading.total_cmp(&b.loading))
    }

    /// The summary line: the frame terms, then the three terms gate item 0
    /// reads (issue #384) -- `HOLES:` (geometry missing, confirmed by the
    /// finished frame), `POPS:` (what a detail swap changed on screen) and
    /// `STALE:` (a kept frame showing nothing where the finished frame has
    /// land, and its three shares, issue #398: under a swap that was running
    /// late, under a node still loading, and under neither) -- and the swap
    /// lag. `scripts/check-phase-gate.sh` parses it; change a
    /// term's wording and the script's pattern together.
    pub fn line(&self) -> String {
        let worst = self.worst().unwrap_or(Sample {
            frame: 0,
            t: 0.0,
            eye: [0.0; 3],
            loading: 0.0,
            stale: 0.0,
            stale_late: 0.0,
            stale_loading: 0.0,
            flicker: 0.0,
        });
        let tail = WorkTail::of(&self.work_times);
        let (any, worst_px) = self.hole_frames();
        let candidate_frames = self.candidates.iter().filter(|&&n| n > 0).count();
        let checked = candidate_frames.div_ceil(self.checked_every.max(1));
        let sampled = if self.checked_every > 1 {
            format!(", sampled 1 in {}", self.checked_every)
        } else {
            String::new()
        };
        let stale_frames = self.samples.iter().filter(|s| s.stale > 0.0).count();
        let stale_worst = self.samples.iter().map(|s| s.stale).fold(0.0, f64::max);
        let Flicker {
            frames: flicker_frames,
            with_hole: flicker_holes,
            kept: flicker_kept,
            worst: flicker_worst,
        } = self.flicker_frames();
        let first_load = |s: &Sample| s.stale - s.flicker;
        let first_frames = self.samples.iter().filter(|s| first_load(s) > 0.0).count();
        let first_worst = self.samples.iter().map(first_load).fold(0.0, f64::max);
        let p = PopStats::of(&self.pops);
        let s = &self.swap_lags;
        format!(
            "FLIGHT: loading mean {:.2}% worst {:.2}% (at {:.2} s, {:.0?}), \
             frames over 1%: {:.0}%, work p99 {:.1} ms p99.9 {:.1} ms max {:.1} ms, \
             over 16.7 ms {} over 33.3 ms {} ({} kept frames) | \
             HOLES: {any} of {} frames show a hole, worst {:.3}%, of which under a \
             late swap {:.0}% ({candidate_frames} candidate frames, {checked} checked \
             against the finished frame{sampled}) | \
             POPS: {} swaps, pixels p50/p99/max {}/{}/{}, \
             silhouette px p50/p99/max {}/{}/{} | \
             STALE: {stale_frames} kept frames with nothing where the finished frame \
             has land, worst {:.3}%, of which under a late swap {:.0}%, under a node \
             still loading {:.0}%, neither {:.0}% | \
             FLICKER: {flicker_frames} frames show land drawn before as nothing where \
             the finished frame has it inside land ({flicker_holes} with a hole, \
             {flicker_kept} kept frames), worst {flicker_worst} px | \
             FIRST LOAD: {first_frames} kept frames show land not drawn yet as nothing, \
             worst {:.3}% | \
             SWAP LAG: n {}, p50/p90/p99/max {:.0}/{:.0}/{:.0}/{:.0} ms \
             ({:.2}/{:.2}/{:.2}/{:.2} blocks) | {} | {}",
            self.mean() * 100.0,
            worst.loading * 100.0,
            worst.t,
            worst.eye,
            self.frames_over(0.01) * 100.0,
            tail.p99 * 1000.0,
            tail.p999 * 1000.0,
            tail.max * 1000.0,
            tail.over_one,
            tail.over_two,
            self.samples.len(),
            self.holes.len(),
            worst_px as f64 * 100.0 / self.pixels.max(1) as f64,
            self.holes_under_late_swap() * 100.0,
            p.count,
            p.pixels_p50,
            p.pixels_p99,
            p.pixels_max,
            p.silhouette_p50,
            p.silhouette_p99,
            p.silhouette_max,
            stale_worst * 100.0,
            self.stale_under_late_swap() * 100.0,
            self.stale_under_loading() * 100.0,
            self.stale_under_neither() * 100.0,
            first_worst * 100.0,
            s.count,
            s.p50_ms,
            s.p90_ms,
            s.p99_ms,
            s.max_ms,
            s.p50_blocks,
            s.p90_blocks,
            s.p99_blocks,
            s.max_blocks,
            self.world_clones.term(),
            self.arena_overflows.term(),
        )
    }

    /// The `LIFTS` line (#477): per frame, the bytes of the origins the
    /// slides changed, the bytes written for them and in how many writes,
    /// and the bytes one write of the range from the lowest changed slot to
    /// the highest covers -- p50/p99/max over every frame of the flight, and
    /// how many frames wrote any.
    pub fn lifts_line(&self) -> String {
        use crate::frame_work::Count;
        let dist = |what: Count, scale: u64| {
            let mut v: Vec<u64> = self
                .frame_work
                .iter()
                .map(|f| f.count(what) * scale)
                .collect();
            v.sort_unstable();
            let at = |q: usize| {
                v.get((v.len() * q / 1000).min(v.len().saturating_sub(1)))
                    .copied()
            };
            match (at(500), at(990), v.last()) {
                (Some(a), Some(b), Some(c)) => format!("{a}/{b}/{c}"),
                _ => "-".to_string(),
            }
        };
        let flushed = self
            .frame_work
            .iter()
            .filter(|f| f.count(Count::LiftWrites) > 0)
            .count();
        format!(
            "LIFTS: {flushed} of {} frames wrote slides' origins; per frame p50/p99/max: \
             changed {} bytes, written {} bytes in {} writes; one write of the range {} bytes",
            self.frame_work.len(),
            dist(Count::LiftChanged, 16),
            dist(Count::LiftWritten, 16),
            dist(Count::LiftWrites, 1),
            dist(Count::LiftSpan, 16),
        )
    }

    /// The `WORST FRAMES` line ([`crate::frame_work::worst_line`]): which
    /// phase of the longest frames took the time (issue #454). Printed
    /// beside [`line`](Self::line), not in it: the gate script parses that
    /// one.
    pub fn worst_frames_line(&self) -> String {
        crate::frame_work::worst_line(&self.frame_work)
    }

    /// The `TRANSITION` line (issue #492): what holding and drawing a
    /// swap's old level beside its new one cost the flight's frames -- the
    /// nodes resident and in view, how many frames had a fade under way
    /// and how much was drawn twice on them, and the frames' work with and
    /// without one. `flight` is the flight this is the report of.
    pub fn transition_line(&self, flight: &Flight) -> String {
        TransitionCost::of(&self.frame_work).line(flight)
    }

    /// **The owner's flicker over the flight** (#398): the frames that
    /// showed land drawn before as nothing where the finished frame has it
    /// inside land -- every frame with a hole, and every kept frame with a
    /// stale pixel drawn before ([`split_stale`]), each frame once -- how
    /// many of them had a hole and how many were such kept frames (a frame
    /// can be both: a kept frame's holes are among its stale pixels drawn
    /// before), and the most such pixels in one frame. Gate item 0 wants
    /// none.
    pub fn flicker_frames(&self) -> Flicker {
        let mut pixels: BTreeMap<u32, u32> = self
            .holes
            .iter()
            .enumerate()
            .filter(|&(_, &n)| n > 0)
            .map(|(f, &n)| (f as u32, n))
            .collect();
        for s in self.samples.iter().filter(|s| s.flicker > 0.0) {
            let n = (s.flicker * self.pixels as f64).round() as u32;
            let at = pixels.entry(s.frame).or_default();
            *at = (*at).max(n);
        }
        Flicker {
            frames: pixels.len(),
            with_hole: self.holes.iter().filter(|&&n| n > 0).count(),
            kept: self.samples.iter().filter(|s| s.flicker > 0.0).count(),
            worst: pixels.values().copied().max().unwrap_or(0),
        }
    }

    /// Frames of the real-time pass with any confirmed hole pixel, and the
    /// most hole pixels in one frame.
    pub fn hole_frames(&self) -> (usize, u32) {
        (
            self.holes.iter().filter(|&&n| n > 0).count(),
            self.holes.iter().copied().max().unwrap_or(0),
        )
    }

    /// Of all the confirmed hole pixels, the share that lay inside the screen
    /// box of a node whose swap lag was open on that frame. Zero when there
    /// were none.
    pub fn holes_under_late_swap(&self) -> f64 {
        let holes: u64 = self.holes.iter().map(|&n| n as u64).sum();
        if holes == 0 {
            return 0.0;
        }
        self.holes_late.iter().map(|&n| n as u64).sum::<u64>() as f64 / holes as f64
    }

    /// Of all the kept frames' stale pixels, the share that lay inside the
    /// screen box of a node whose swap lag was open on that frame: the part
    /// of the stale terrain that is swap lag showing (issue #384 decision 3).
    /// Zero when nothing was stale.
    pub fn stale_under_late_swap(&self) -> f64 {
        self.stale_share(|s| s.stale_late)
    }

    /// Of all the kept frames' stale pixels, the share under no open swap
    /// but inside the screen box of a visible node not yet resident (issue
    /// #398 decision 1, share (b)): terrain still loading. Zero when nothing
    /// was stale.
    pub fn stale_under_loading(&self) -> f64 {
        self.stale_share(|s| s.stale_loading)
    }

    /// Of all the kept frames' stale pixels, the share under neither (share
    /// (c)): what no open swap and no loading node accounts for.
    pub fn stale_under_neither(&self) -> f64 {
        self.stale_share(|s| s.stale - s.stale_late - s.stale_loading)
    }

    /// `part`'s share of the stale pixels, summed over the kept frames.
    fn stale_share(&self, part: impl Fn(&Sample) -> f64) -> f64 {
        let stale: f64 = self.samples.iter().map(|s| s.stale).sum();
        if stale <= 0.0 {
            return 0.0;
        }
        self.samples.iter().map(part).sum::<f64>() / stale
    }
}

/// [`FlightReport::flicker_frames`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flicker {
    pub frames: usize,
    pub with_hole: usize,
    pub kept: usize,
    pub worst: u32,
}

/// The slow end of the work per frame, in seconds -- what a player feels as a
/// stutter (block 3.0a; the exit gate's item 0 asks for p99.9 under a 60 Hz
/// interval and no frame over two).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorkTail {
    pub p99: f32,
    pub p999: f32,
    pub max: f32,
    /// Frames whose work alone took longer than one 60 Hz interval, and two.
    pub over_one: usize,
    pub over_two: usize,
}

/// One frame at 60 Hz, in seconds.
const INTERVAL_60HZ: f32 = 1.0 / 60.0;

impl WorkTail {
    pub fn of(times: &[f32]) -> Self {
        let mut sorted = times.to_vec();
        sorted.sort_by(f32::total_cmp);
        let at = |per_mille: usize| {
            sorted
                .get(sorted.len().saturating_sub(1) * per_mille / 1000)
                .copied()
                .unwrap_or(0.0)
        };
        Self {
            p99: at(990),
            p999: at(999),
            max: sorted.last().copied().unwrap_or(0.0),
            over_one: times.iter().filter(|&&t| t > INTERVAL_60HZ).count(),
            over_two: times.iter().filter(|&&t| t > 2.0 * INTERVAL_60HZ).count(),
        }
    }
}

/// What `--bench walk` found: every frame's whole time, start to GPU done.
pub struct WalkReport {
    /// How the fresh world the walk starts in loaded, before the walk.
    pub cold_start: ColdStart,
    pub frame_times: Vec<f32>,
    pub ticks: u64,
    pub distance: f32,
    /// The game's own loop ticks the world and meshes it at once, so this is
    /// where the tick meets a held mesh snapshot (issue #387).
    pub world_clones: WorldClones,
}

impl WalkReport {
    pub fn line(&self) -> String {
        let t = WorkTail::of(&self.frame_times);
        format!(
            "WALK: {} frames, {} ticks, walked {:.0} blocks | frame p99 {:.1} ms p99.9 {:.1} ms \
             max {:.1} ms, over 16.7 ms {} over 33.3 ms {} | {}",
            self.frame_times.len(),
            self.ticks,
            self.distance,
            t.p99 * 1000.0,
            t.p999 * 1000.0,
            t.max * 1000.0,
            t.over_one,
            t.over_two,
            self.world_clones.term(),
        )
    }
}

/// **How long a fresh world takes to load, standing at the spawn** (issue
/// #491 decision 2): `--bench walk` loads one before it walks, through the
/// game's own loop, and this is what that took -- above all, how long the
/// voxels' edge stood against the sky with no far terrain behind it, which
/// is how long the edge fog stays at the voxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColdStart {
    /// From the start of the first frame until the far terrain was drawn to
    /// the horizon (`FarStreaming::drawn_to` at its whole reach), and the
    /// frames that took; `None` if it never was.
    pub far_drawn: Option<(Duration, usize)>,
    /// From the start of the first frame until nothing was left to load --
    /// the fog at rest included -- and the frames that took; `None` if the
    /// spawn did not settle.
    pub settled: Option<(Duration, usize)>,
}

impl ColdStart {
    pub fn line(&self) -> String {
        let term = |at: Option<(Duration, usize)>| match at {
            Some((t, frames)) => format!("after {:.2} s ({frames} frames)", t.as_secs_f64()),
            None => "never".to_string(),
        };
        format!(
            "COLD START: far terrain drawn to the horizon {}, everything loaded and the fog at \
             rest {}, from the start of the first frame",
            term(self.far_drawn),
            term(self.settled),
        )
    }
}

/// The keys `--bench walk` presses, for whichever loop runs it: W held, Space
/// once a second -- or, with `fly`, F4 on the first frame and then W.
pub struct WalkScript {
    fly: bool,
    phase: WalkPhase,
    next_jump: f32,
    jumping: bool,
}

#[derive(Clone, Copy)]
enum WalkPhase {
    Start,
    ReleaseF4,
    Moving,
}

impl WalkScript {
    pub fn new(fly: bool) -> Self {
        Self {
            fly,
            phase: WalkPhase::Start,
            next_jump: 1.0,
            jumping: false,
        }
    }

    /// Before a frame's `Game::advance`; `t` is seconds since the script began.
    pub fn before(&mut self, game: &mut crate::game::Game, t: f32) {
        use winit::keyboard::KeyCode;
        match self.phase {
            WalkPhase::Start if self.fly => {
                game.key_input(KeyCode::F4, true);
                self.phase = WalkPhase::ReleaseF4;
                return;
            }
            WalkPhase::Start => {
                game.key_input(KeyCode::KeyW, true);
                self.phase = WalkPhase::Moving;
            }
            WalkPhase::ReleaseF4 | WalkPhase::Moving => {}
        }
        if matches!(self.phase, WalkPhase::Moving) && !self.fly && t >= self.next_jump {
            game.key_input(KeyCode::Space, true);
            self.next_jump += 1.0;
            self.jumping = true;
        }
    }

    /// After that frame.
    pub fn after(&mut self, game: &mut crate::game::Game) {
        use winit::keyboard::KeyCode;
        if matches!(self.phase, WalkPhase::ReleaseF4) {
            game.key_input(KeyCode::F4, false);
            game.key_input(KeyCode::KeyW, true);
            self.phase = WalkPhase::Moving;
        }
        if self.jumping {
            game.key_input(KeyCode::Space, false);
            self.jumping = false;
        }
    }
}

/// `--bench walk`: the game's own loop, offscreen -- [`Game::advance`] (the
/// simulation and the server, in process), the voxel and far streaming, the
/// renderer -- while a scripted player walks forward for `seconds`, jumping
/// every second to take steps. Each frame is timed from its start until the
/// GPU has finished it, paced at `fps`: the whole frame the exit gate's item 0
/// asks about (block 3.0a), where `--bench flight` times only streaming and
/// drawing. Starts once the spawn has loaded. `None` without a GPU.
///
/// With `fly`, F4 first: the same loop with the player spectating, flying
/// forward through everything at free-fly speed -- the streaming under load,
/// with the simulation still ticking.
pub fn walk(seconds: f32, size: (u32, u32), fps: u32, fly: bool) -> Option<WalkReport> {
    use crate::game::{load_item_registry, load_recipe_book, Game};
    let mut game = Game::new();
    let (mut renderer, assets) = Renderer::offscreen(
        size.0,
        size.1,
        game.camera_pose(),
        crate::arena_capacity::game_capacity(),
    )?;
    crate::streaming::set_lod_bands(
        &mut renderer,
        cubara_world::node::DEFAULT_RING_SCHEDULE,
        crate::streaming::VERTICAL_LOD_SQUASH,
        true,
        cubara_render::Transition::Morph,
    );
    renderer.set_swap_fade(cubara_render::FADE);
    let layers = assets.layers;
    let registry = Arc::new(assets.registry);
    let items = load_item_registry();
    let recipes = load_recipe_book(&items);
    game.set_assets(Arc::clone(&registry), items, recipes);
    // The game's own budget of threads (issue #454).
    let threads = crate::threads::ThreadBudget::of_this_machine();
    let mut nodes = NodeStreaming::new(
        registry,
        &crate::game::load_structure_registry(),
        &crate::game::load_ore_registry(),
        move |name: &str| layers.layer_of(name),
        threads,
    );
    let mut far = FarStreaming::new(
        game.world().seed(),
        Arc::clone(game.world().maps()),
        FarQuality::High,
        threads,
    )
    .with_trees(nodes.blocks())
    .with_far_trees(nodes.blocks());
    far.lend_helpers(nodes.help_offers());
    let budget = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let mut frame = |game: &mut Game, dt: f32, renderer: &mut Renderer| {
        for cc in game.advance(dt) {
            nodes.invalidate(game.world(), cc);
        }
        renderer.advance_fades(Duration::from_secs_f32(dt.max(0.0)));
        let camera = game.camera_pose();
        let eye = camera.eye.as_vec3().to_array();
        nodes.update(renderer, game.world(), eye);
        let voxels = nodes.voxel_box(
            renderer,
            eye,
            far.draws() && nodes.far_in_sight(eye),
            || far.coarse_quads(),
        );
        far.update(renderer, eye, voxels);
        nodes.hand_over(renderer, |n| far.takes_over(n));
        renderer.set_far_shown(nodes.far_in_sight(eye));
        let fog = nodes.fog_reach(far.drawn_to(), Duration::from_secs_f32(dt.max(0.0)));
        // The view of the water, asked as the game's frame asks it (#341).
        renderer.set_water_view(nodes.water_view(game.world(), nodes.blocks(), camera.eye, true));
        renderer.render(
            camera,
            game.selected_block(),
            game.cracking(),
            &game.other_players(),
            cubara_render::Hud {
                hotbar: None,
                panel: None,
                health: Some(game.health_view()),
                crosshair: true,
                menu: None,
            },
            fog,
        );
        let _ = renderer.device().poll(wgpu::PollType::wait_indefinitely());
        let settled = nodes.settled()
            && far.settled()
            && renderer.uploads_pending() == 0
            && renderer.fades_pending() == 0;
        (settled, far.drawn_to() >= FAR_VIEW_RADIUS)
    };
    // Load the spawn first, standing still: what the walk measures is
    // walking through a loaded world, not loading one.
    // In real time, as the game's frames are: the fog moves by the time a
    // frame took, and how long the load takes is itself reported (#491).
    let waiting = Instant::now();
    let mut cold_start = ColdStart {
        far_drawn: None,
        settled: None,
    };
    let mut last = waiting;
    for frames in 1.. {
        let began = Instant::now();
        let dt = (began - last).as_secs_f32();
        last = began;
        let (settled, far_drawn) = frame(&mut game, dt, &mut renderer);
        if far_drawn && cold_start.far_drawn.is_none() {
            cold_start.far_drawn = Some((waiting.elapsed(), frames));
        }
        if settled {
            cold_start.settled = Some((waiting.elapsed(), frames));
            break;
        }
        if waiting.elapsed() > Duration::from_secs(120) {
            log::warn!("walk: the spawn did not settle in two minutes");
            break;
        }
    }
    let start_pos = game.camera_pose().eye;
    let ticks_before = game.sim_tick();
    let clones_before = game.world().clone_generation();
    let mut script = WalkScript::new(fly);
    script.before(&mut game, 0.0); // F4, or W
    if fly {
        frame(&mut game, budget.as_secs_f32(), &mut renderer);
        script.after(&mut game); // F4 up, W down
    }
    let mut frame_times = Vec::new();
    let start = Instant::now();
    let mut last = start;
    let mut next_frame = start;
    while start.elapsed().as_secs_f32() < seconds {
        let t = start.elapsed().as_secs_f32();
        script.before(&mut game, t);
        let began = Instant::now();
        let dt = (began - last).as_secs_f32();
        last = began;
        frame(&mut game, dt, &mut renderer);
        frame_times.push(began.elapsed().as_secs_f32());
        script.after(&mut game);
        next_frame += budget;
        let now = Instant::now();
        match next_frame.checked_duration_since(now) {
            Some(rest) => std::thread::sleep(rest),
            None => next_frame = now,
        }
    }
    Some(WalkReport {
        cold_start,
        frame_times,
        ticks: game.sim_tick() - ticks_before,
        distance: (game.camera_pose().eye - start_pos).length() as f32,
        world_clones: WorldClones {
            clones: game.world().clone_generation() - clones_before,
            bytes_each: game.world().clone_bytes(),
            seconds: start.elapsed().as_secs_f32(),
        },
    })
}

/// Everything a flight streams: the world, the game's two streamers, and the
/// game's renderer.
pub(crate) struct Streamed {
    pub(crate) world: Arc<World>,
    pub(crate) nodes: NodeStreaming,
    pub(crate) far: FarStreaming,
    pub(crate) renderer: Renderer,
    /// How long a settle may wait for everything to load: a minute, times
    /// how slow the pools were made ([`crate::threads::ThreadBudget::slow`]).
    patience: Duration,
    /// What the GPU still had to finish as each frame was drawn, for the
    /// test of [`finish_frame`](Self::finish_frame).
    #[cfg(test)]
    gpu_frames: GpuFrames,
}

/// The frames a [`Streamed`] drew, as the GPU finished them: how many were
/// drawn, how many of them the GPU has not finished, and the most
/// unfinished ones a frame was drawn behind.
#[cfg(test)]
#[derive(Default)]
struct GpuFrames {
    drawn: usize,
    unfinished: Arc<std::sync::atomic::AtomicUsize>,
    most_ahead: usize,
}

impl Streamed {
    /// `sky`: frames clear to the real sky (a video) rather than to
    /// [`NOTHING`] (the hole count, which a sky-cleared run cannot make).
    pub(crate) fn new(flight: &Flight, sky: bool) -> Option<Self> {
        Self::with_threads(flight, sky, crate::threads::ThreadBudget::of_this_machine())
    }

    /// [`new`](Self::new), its pools sized and slowed by `threads` -- a slow
    /// machine's, for #454's test of one.
    pub(crate) fn with_threads(
        flight: &Flight,
        sky: bool,
        threads: crate::threads::ThreadBudget,
    ) -> Option<Self> {
        let camera = pose(flight, flight.start);
        // The arena and the morph's bands follow from the rings flown with
        // (the game's, unless `--ring-schedule` set others): for the game's
        // these are `game_capacity` and `morph_params` exactly.
        let schedule = flight.rings.schedule();
        let squash = crate::streaming::VERTICAL_LOD_SQUASH;
        let (mut renderer, assets) = Renderer::offscreen(
            flight.size.0,
            flight.size.1,
            camera,
            crate::arena_capacity::capacity_for(schedule, squash),
        )?;
        if !sky {
            renderer.set_clear_color(NOTHING);
        }
        crate::streaming::set_lod_bands(
            &mut renderer,
            schedule,
            squash,
            flight.morph,
            flight.transition,
        );
        renderer.set_transition(flight.transition);
        renderer.set_swap_fade(flight.swap_fade);
        let layers = assets.layers;
        let registry = Arc::new(assets.registry);
        let nodes = NodeStreaming::new(
            registry,
            &crate::game::load_structure_registry(),
            &crate::game::load_ore_registry(),
            move |name: &str| layers.layer_of(name),
            threads,
        )
        .with_rings(flight.rings);
        let world = Arc::new(World::new());
        let far = FarStreaming::new(
            world.seed(),
            Arc::clone(world.maps()),
            flight.quality,
            threads,
        )
        .with_quad_scale(flight.far_quad_scale)
        .with_trees(nodes.blocks());
        let mut far = if flight.far_trees {
            far.with_far_trees(nodes.blocks())
        } else {
            far
        };
        far.lend_helpers(nodes.help_offers());
        Some(Self {
            world,
            nodes,
            far,
            renderer,
            patience: Duration::from_secs(60) * threads.slow.max(1),
            #[cfg(test)]
            gpu_frames: GpuFrames::default(),
        })
    }

    /// Stream for `stream_eye` and draw one frame from `camera_eye` -- the
    /// two are equal for every caller except the #380 pop measure (decision
    /// 7/D), which holds the camera still while the streaming centre moves.
    /// [`frame`](Self::frame) is the one-eye case the rest of the module
    /// uses, so there is still one frame path (`ARCHITECTURE.md` Rule 5).
    ///
    /// Returns the frame's work, phase by phase (issue #454): the game's
    /// calls, lapped as they go ([`crate::frame_work`]); its total is the
    /// frame's work.
    ///
    /// `step` is the frame's wall-clock step, for the detail swaps' slides
    /// (#380 decision 4): the time since the last frame in a real-time
    /// pass, a fixed one in a measurement.
    pub(crate) fn frame_at(
        &mut self,
        flight: &Flight,
        stream_eye: [f32; 3],
        camera_eye: [f32; 3],
        step: Duration,
    ) -> FrameWork {
        let mut laps = Stopwatch::start();
        self.renderer.advance_fades(step);
        self.nodes
            .update_lapped(&mut self.renderer, &self.world, stream_eye, &mut laps);
        let far_draws = self.far.draws() && self.nodes.far_in_sight(stream_eye);
        let far = &self.far;
        let voxels = self
            .nodes
            .voxel_box(&mut self.renderer, stream_eye, far_draws, || {
                far.coarse_quads()
            });
        laps.lap(Phase::VoxelBox);
        self.far
            .update_lapped(&mut self.renderer, stream_eye, voxels, &mut laps);
        let far = &self.far;
        self.nodes
            .hand_over(&mut self.renderer, |n| far.takes_over(n));
        self.renderer
            .set_far_shown(self.nodes.far_in_sight(stream_eye));
        // The fog follows what is drawn, as in the game's frame (#491).
        self.nodes.fog_reach(self.far.drawn_to(), step);
        laps.lap(Phase::VoxelBox);
        self.draw(flight, camera_eye);
        laps.lap_render(&self.renderer.last_work());
        laps.finish()
    }

    /// Draw one frame from `camera_eye` with what is streamed now: the
    /// drawing half of [`frame_at`](Self::frame_at), which is its only
    /// caller but for `crate::lod_motion` -- that draws the last frame's
    /// level of detail again from the next frame's camera, the renderer
    /// holding its uploads meanwhile (issue #492).
    pub(crate) fn draw(&mut self, flight: &Flight, camera_eye: [f32; 3]) {
        #[cfg(test)]
        {
            use std::sync::atomic::Ordering;
            let ahead = self.gpu_frames.unfinished.load(Ordering::SeqCst);
            self.gpu_frames.most_ahead = self.gpu_frames.most_ahead.max(ahead);
        }
        self.render(flight, camera_eye);
        #[cfg(test)]
        {
            use std::sync::atomic::Ordering;
            self.gpu_frames.drawn += 1;
            self.gpu_frames.unfinished.fetch_add(1, Ordering::SeqCst);
            let unfinished = Arc::clone(&self.gpu_frames.unfinished);
            self.renderer.queue().on_submitted_work_done(move || {
                unfinished.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    /// [`draw`](Self::draw)'s frame, through the game's renderer.
    fn render(&mut self, flight: &Flight, camera_eye: [f32; 3]) {
        let pose = pose(flight, camera_eye);
        // The view of the water, asked as the game's frame asks it (#341):
        // a flight that dips under the sea is hazed and tinted as the game
        // is, and its water is opaque by where the far terrain takes over.
        self.renderer.set_water_view(self.nodes.water_view(
            &self.world,
            self.nodes.blocks(),
            pose.eye,
            true,
        ));
        self.renderer.render(
            pose,
            None,
            None,
            &[],
            cubara_render::Hud {
                hotbar: None,
                panel: None,
                health: None,
                crosshair: false,
                menu: None,
            },
            self.nodes.fog(),
        );
    }

    /// Stream for `eye` and draw one frame `step` after the last, the way
    /// the game's frame does; what it did, phase by phase.
    pub(crate) fn frame(&mut self, flight: &Flight, eye: [f32; 3], step: Duration) -> FrameWork {
        self.frame_at(flight, eye, eye, step)
    }

    /// **Wait until the GPU has finished every frame drawn.** An offscreen
    /// frame is submitted and never presented, so nothing holds a loop of
    /// them back: [`settle_at`](Self::settle_at) drew a frame a millisecond
    /// whether or not the GPU had finished the last. A graphics card keeps
    /// up; a software adapter does not -- CI's Windows runner draws on
    /// D3D12's WARP at a few frames a second -- and every frame waiting
    /// there holds its uploads and its commands in memory: the jump tests'
    /// first settle (#465) reached 13.7 GB within 17 s on WARP, and CI's
    /// runner failed an allocation and aborted. With the wait the same test
    /// peaks at 1.0 GB there. A frame that is read back has waited already
    /// (`Renderer::read_frame`); `walk` waits the same way.
    pub(crate) fn finish_frame(&self) {
        let _ = self
            .renderer
            .device()
            .poll(wgpu::PollType::wait_indefinitely());
    }

    /// Stream for `stream_eye` and draw from `camera_eye` until nothing is
    /// left to load, then once more so what arrived last is drawn. Every
    /// frame is finished by the GPU before the next is drawn, and the last
    /// before this returns ([`finish_frame`](Self::finish_frame)).
    fn settle_at(&mut self, flight: &Flight, stream_eye: [f32; 3], camera_eye: [f32; 3]) {
        let waiting = Instant::now();
        // Each frame a frame of the flight's display rate on, so a slide
        // under way finishes in its own frames whatever this machine's speed.
        let step = Duration::from_secs_f64(1.0 / flight.fps.max(1) as f64);
        loop {
            self.frame_at(flight, stream_eye, camera_eye, step);
            self.finish_frame();
            if self.settled() {
                break;
            }
            if waiting.elapsed() > self.patience {
                log::warn!(
                    "flight: nothing settled at {stream_eye:?} in {:?}",
                    self.patience
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.frame_at(flight, stream_eye, camera_eye, step);
        self.finish_frame();
    }

    /// Stream and draw at `eye` until nothing is left to load, then once more
    /// so what arrived last is drawn.
    pub(crate) fn settle(&mut self, flight: &Flight, eye: [f32; 3]) {
        self.settle_at(flight, eye, eye);
    }

    /// [`settle`](Self::settle), waiting up to `patience` for everything to
    /// load (`crate::reload`'s tests: a debug build loads the same world,
    /// slower).
    #[cfg(test)]
    pub(crate) fn settle_within(&mut self, flight: &Flight, eye: [f32; 3], patience: Duration) {
        let kept = std::mem::replace(&mut self.patience, patience);
        self.settle_at(flight, eye, eye);
        self.patience = kept;
    }

    /// Nothing left to load, and no detail swap still sliding (#380).
    pub(crate) fn settled(&self) -> bool {
        self.streamed() && self.renderer.fades_pending() == 0
    }

    /// Nothing left to load -- whatever is still sliding (#380): a frame of
    /// `crate::lod_motion`, which waits for every node but lets a slide take
    /// the frames it takes.
    pub(crate) fn streamed(&self) -> bool {
        self.nodes.settled() && self.far.settled() && self.renderer.uploads_pending() == 0
    }
}

pub(crate) fn pose(flight: &Flight, eye: [f32; 3]) -> CameraPose {
    if let Some(p) = crate::tour::path() {
        let (look_dir, bank) = p.look_near(eye);
        crate::tour::bank(bank);
        return CameraPose {
            eye: glam::Vec3::from(eye).as_dvec3(),
            look_dir,
        };
    }
    CameraPose {
        eye: glam::Vec3::from(eye).as_dvec3(),
        look_dir: glam::Vec3::from(flight.look).normalize_or_zero(),
    }
}

/// Every how-manieth candidate frame the finished frame is rendered for
/// (issue #384 decision 1): 1 is every one. Measured on the Linux machine
/// (GTX 1060 Max-Q, 1280x720): the low flight, with about 500 candidate
/// frames of its 1,200, took 46 s before this check and under 2x that with
/// every candidate frame checked, so nothing is sampled.
const FINISHED_CHECK_EVERY: usize = 1;

/// Counted holes written as frame dumps with `--frames` (issue #384
/// decision 1), so the class of what is counted can be read, not guessed.
const HOLE_DUMPS: usize = 20;

/// Candidates the finished frame rejected, written as frame dumps too -- the
/// class of what is *not* counted (a pop, usually) read the same way.
const REJECTED_DUMPS: usize = 10;

/// Kept frames with stale pixels written as frame dumps, the pixels ringed
/// (issue #398): what the three shares attribute, read rather than guessed.
const STALE_DUMPS: usize = 10;

/// Kept frames with flicker -- stale pixels that showed land before
/// ([`split_stale`]) -- written as frame dumps, those pixels ringed.
const FLICKER_DUMPS: usize = 10;

/// How far a stale pixel's ray is marched for ground ([`surface_hit`]), in
/// blocks, and how far each step is. Eight times the voxel nodes' reach: far
/// enough to tell "beyond the voxels" from "sky" for any ridge big enough to
/// be a stale pixel, cheap enough (2,000 height lookups a pixel) to run on
/// every stale pixel of a kept frame in the settled pass.
const STALE_RAY_MAX: f32 = 8192.0;
const STALE_RAY_STEP: f32 = 4.0;

/// Keeps the live frames a dump may need -- every candidate frame and the
/// frame before it -- as PNG bytes, encoded on its own thread so the
/// real-time pass pays a clone and a channel send per frame rather than an
/// encode. Raw, 500 candidate frames at 1280x720 are 1.8 GB; encoded, the
/// flat colours of a flight frame come to tens of kilobytes each. Only
/// built when `--frames` is given.
struct FrameKeeper {
    send: std::sync::mpsc::Sender<(u32, bool, Frame)>,
    done: std::thread::JoinHandle<BTreeMap<(u32, bool), Vec<u8>>>,
}

impl FrameKeeper {
    fn new() -> Self {
        let (send, recv) = std::sync::mpsc::channel::<(u32, bool, Frame)>();
        let done = std::thread::spawn(move || {
            let mut kept = BTreeMap::new();
            for (frame, before, f) in recv {
                let mut png = std::io::Cursor::new(Vec::new());
                let ok = image::write_buffer_with_format(
                    &mut png,
                    &f.pixels,
                    f.width,
                    f.height,
                    image::ExtendedColorType::Rgba8,
                    image::ImageFormat::Png,
                );
                if ok.is_ok() {
                    kept.insert((frame, before), png.into_inner());
                }
            }
            kept
        });
        Self { send, done }
    }

    /// Keep `frame`'s live frame `f`, or with `before` the frame before it.
    fn keep(&self, frame: u32, before: bool, f: &Frame) {
        let _ = self.send.send((frame, before, f.clone()));
    }

    /// Everything kept, decoded on demand.
    fn finish(self) -> KeptFrames {
        drop(self.send);
        KeptFrames(self.done.join().unwrap_or_default())
    }
}

struct KeptFrames(BTreeMap<(u32, bool), Vec<u8>>);

impl KeptFrames {
    fn get(&self, frame: u32, before: bool) -> Option<Frame> {
        let png = self.0.get(&(frame, before))?;
        let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
        Some(Frame {
            width: img.width(),
            height: img.height(),
            pixels: img.into_raw(),
        })
    }
}

/// Tour only: what the live frame drew, and wanted, where a pixel of the finished frame shows land.
#[allow(clippy::type_complexity)]
fn explain(
    pixel: u32,
    (width, height): (u32, u32),
    to_screen: glam::Mat4,
    from_near: glam::Vec3,
    eye: [f32; 3],
    gen: &cubara_world::WorldGen,
    (nodes, far, (hole, want)): &(
        (Vec<(cubara_world::node::NodeKey, bool)>, Vec<cubara_world::node::NodeKey>),
        (
            Vec<(cubara_world::far::PatchKey, bool, String, bool)>,
            Vec<cubara_world::far::PatchKey>,
            Option<cubara_world::far::Hole>,
        ),
        (([i32; 3], [i32; 3]), ([i32; 3], [i32; 3])),
    ),
) {
    use cubara_world::far;
    let (px, py) = (pixel % width, pixel / width);
    let ndc = glam::Vec3::new(
        (px as f32 + 0.5) / width as f32 * 2.0 - 1.0,
        1.0 - (py as f32 + 0.5) / height as f32 * 2.0,
        0.0005,
    );
    let dir = (to_screen.inverse().project_point3(ndc) - from_near).normalize();
    let from = glam::Vec3::from(eye);
    // Where the ray passes nearest the ground (a ridge's edge: it may miss it by less than a pixel).
    let mut best = (f32::INFINITY, 0.0f32);
    let mut d = 60.0f32;
    while d < 12_000.0 {
        let p = from + dir * d;
        let over = p.y - (gen.surface_height(p.x.floor() as i32, p.z.floor() as i32) as f32 + 1.0);
        if over / d < best.0 {
            best = (over / d, d);
        }
        if over < 0.0 {
            break;
        }
        d += 1.0;
    }
    let d = best.1;
    let p = from + dir * d;
    let (x, z) = (p.x.floor() as i64, p.z.floor() as i64);
    let ground = gen.surface_height(x as i32, z as i32);
    let chunk = [p.x, p.y, p.z].map(|v| (v / 16.0).floor() as i32);
    let inside = |b: &([i32; 3], [i32; 3])| (0..3).all(|a| b.0[a] <= chunk[a] && chunk[a] < b.1[a]);
    log::info!(
        "WHY ({px}, {py}): ground at ({x}, {ground}, {z}), the ray at {:.1}, {d:.0} blocks off (a pixel is {:.2} blocks); in the far hole {}, in the voxels' box {}, the far terrain holed at {:?}",
        p.y,
        d * 2.0 * 30f32.to_radians().tan() / height as f32,
        inside(hole),
        inside(want),
        far.2.map(|h| (h.min, h.max))
    );
    for (key, wanted, how, envelope) in &far.0 {
        if far::PatchKey::containing(key.level, x, z) != *key {
            continue;
        }
        let q = key.quad();
        let [ox, oz] = key.origin();
        let (i, j) = (((x - ox).div_euclid(q)) as i32, ((z - oz).div_euclid(q)) as i32);
        let patch = far::generate(gen, *key);
        log::info!(
            "WHY   far patch {key:?} drawn, wanted {wanted}, {how}, envelope known {envelope}: quad ({i}, {j}) of {q}, top {} envelope {}",
            patch.top(i, j),
            patch.envelope_top(i, j)
        );
    }
    for key in far.1.iter().filter(|k| far::PatchKey::containing(k.level, x, z) == **k) {
        log::info!("WHY   far patch {key:?} wanted, not drawn");
    }
    let over = |n: &cubara_world::node::NodeKey| {
        let side = 1i32 << n.level;
        n.pos[0] == chunk[0].div_euclid(side) && n.pos[2] == chunk[2].div_euclid(side)
            && (n.pos[1] - chunk[1].div_euclid(side)).abs() <= 1
    };
    for (n, held) in nodes.0.iter().filter(|(n, _)| over(n)) {
        let w = 1i32 << n.level;
        let cell = [x, z].map(|v| (v as i32).div_euclid(w) * w);
        log::info!(
            "WHY   node {n:?} drawn, held {held}; its cell there: top {} envelope {}",
            gen.cell_top(cell[0], cell[1], w) + 1,
            gen.cell_envelope(cell[0], cell[1], w) + 1
        );
    }
    for n in nodes.1.iter().filter(|n| over(n)) {
        log::info!("WHY   node {n:?} seen, not drawn");
    }
}

/// Tour only, never merged: `CUBARA_LOOK=24.3-24.7` keeps and checks the candidate frames of those seconds only.
fn looked_at(t: f32) -> bool {
    static WINDOW: std::sync::OnceLock<Option<(f32, f32)>> = std::sync::OnceLock::new();
    WINDOW
        .get_or_init(|| {
            let v = std::env::var("CUBARA_LOOK").ok()?;
            let (a, b) = v.split_once('-')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .is_none_or(|(a, b)| (a..=b).contains(&t))
}

/// Whether rendered frame `frame` is a video frame when every `every`th is
/// kept: frames 0, `every`, 2 `every`, ... (`every` 0 counts as 1).
fn video_frame_selected(frame: u32, every: u32) -> bool {
    frame.is_multiple_of(every.max(1))
}

/// The file a video frame is written as: its number among the video frames,
/// then the flight time it was drawn at, so a sheet can print the time.
fn video_frame_name(index: u32, t: f32) -> String {
    format!("v{index:05}-t{t:07.3}.png")
}

/// Writes every Nth rendered frame to a directory as it is drawn (`--bench
/// flight --frames DIR --frames-every N`), encoded on its own thread. The
/// channel is bounded, so a slow disk slows the flight rather than filling
/// memory; this is for videos, not for a measurement.
struct VideoDump {
    every: u32,
    send: std::sync::mpsc::SyncSender<(u32, f32, Frame)>,
    done: std::thread::JoinHandle<u32>,
}

impl VideoDump {
    fn new(dir: &Path, every: u32) -> Self {
        let dir = dir.to_path_buf();
        let (send, recv) = std::sync::mpsc::sync_channel::<(u32, f32, Frame)>(32);
        let done = std::thread::spawn(move || {
            let mut written = 0;
            for (index, t, f) in recv {
                let file = match std::fs::File::create(dir.join(video_frame_name(index, t))) {
                    Ok(file) => std::io::BufWriter::new(file),
                    Err(e) => {
                        log::error!("flight: video frame {index}: {e}");
                        continue;
                    }
                };
                let encoder = image::codecs::png::PngEncoder::new_with_quality(
                    file,
                    image::codecs::png::CompressionType::Fast,
                    image::codecs::png::FilterType::Sub,
                );
                let ok = image::ImageEncoder::write_image(
                    encoder,
                    &f.pixels,
                    f.width,
                    f.height,
                    image::ExtendedColorType::Rgba8,
                );
                match ok {
                    Ok(()) => written += 1,
                    Err(e) => log::error!("flight: video frame {index}: {e}"),
                }
            }
            written
        });
        Self { every, send, done }
    }

    /// Writes `f`, rendered as frame `frame` at time `t`, if it is selected.
    fn offer(&self, frame: u32, t: f32, f: &Frame) {
        if video_frame_selected(frame, self.every) {
            let _ = self.send.send((frame / self.every.max(1), t, f.clone()));
        }
    }

    /// How many frames were written, once the writer has caught up.
    fn finish(self) -> u32 {
        drop(self.send);
        self.done.join().unwrap_or(0)
    }
}

/// `--bench flight --film`: the frames of a film, none of the measuring. No
/// clock, no judge, no second pass: settle at the first frame's eye, then for
/// every frame `from..to` settle at its eye (the path's, at `i / fps`), read it
/// and write it as a numbered PNG. The numbering is the frame's own, so a film
/// made in parts (`--film-from A --film-to B`) goes on where the last part
/// stopped. Returns how many frames were written; `None` without a GPU.
pub fn film(flight: &Flight, dir: &Path, from: u32, to: u32) -> Option<u32> {
    let fps = flight.fps.max(1);
    let total = (flight.seconds * fps as f32).round() as u32;
    let to = to.min(total);
    let mut live = Streamed::new(flight, true)?;
    let at = |i: u32| i as f64 / fps as f64;
    crate::tour::film_at(at(from));
    live.settle(flight, eye_at(flight, at(from) as f32));
    let dump = VideoDump::new(dir, 1);
    for i in from..to {
        let t = at(i);
        crate::tour::film_at(t);
        let eye = eye_at(flight, t as f32);
        live.settle_at(flight, eye, eye);
        let shown = live.renderer.read_frame()?;
        dump.offer(i, t as f32, &shown);
        if i % 30 == 0 {
            log::info!("FILM: frame {i} of {total} at {t:.2} s");
        }
    }
    Some(dump.finish())
}

/// Fly `flight` and compare what was on screen with what should have been.
/// With `frames`, the worst kept frame and its finished version are written
/// there as `worst-live.png` and `worst-settled.png`, every kept frame over
/// 1% loading as `tNN.NN-live.png`/`-settled.png`, the first [`HOLE_DUMPS`]
/// counted holes as `hole-fNNNN-live.png`/`-finished.png` with the pixels
/// ringed in red ([`mark_pixels`]), the first [`REJECTED_DUMPS`] rejected
/// candidate frames as `pop-fNNNN-...`, the first [`STALE_DUMPS`] kept
/// frames with stale pixels as `stale-tNN.NN-live.png`/`-settled.png`, the
/// pixels ringed, and the first [`FLICKER_DUMPS`] kept frames with flicker
/// as `flicker-tNN.NN-...`, its pixels ringed. `None` without a GPU.
pub fn fly(
    flight: &Flight,
    frames: Option<&Path>,
    video_every: Option<u32>,
) -> Option<FlightReport> {
    fly_with(
        flight,
        frames,
        video_every,
        crate::threads::ThreadBudget::of_this_machine(),
    )
}

/// [`fly`], the real-time pass's pools sized and slowed by `threads`: a slow
/// machine flies the same flight (#454). The finished frames it is held
/// against are the machine's own, at full speed, as ever.
pub fn fly_with(
    flight: &Flight,
    frames: Option<&Path>,
    video_every: Option<u32>,
    threads: crate::threads::ThreadBudget,
) -> Option<FlightReport> {
    // The real-time pass: what a player sees -- once the start is loaded, as
    // it is for a player who has been standing there. Loading a world from
    // nothing is a different question, with its own answer.
    let mut live = Streamed::with_threads(flight, video_every.is_some(), threads)?;
    // Tour: where the path begins, not the straight flight's start 22 km away (that made every tour begin with a jump).
    live.settle(flight, eye_at(flight, 0.0));
    // The flight ticks no simulation: nothing here calls `Arc::make_mut` on
    // the world, so this can only count a clone something else makes.
    let clones_before = live.world.clone_generation();
    let budget = Duration::from_secs_f64(1.0 / flight.fps.max(1) as f64);
    let (width, height) = flight.size;
    let aspect = width as f32 / height.max(1) as f32;
    // Per frame of the real-time pass: when and from where.
    let mut eyes: Vec<(f32, [f32; 3])> = Vec::new();
    // Per frame: the boxes, in blocks, of the nodes whose swap lag was open
    // when it was drawn -- what a stale pixel, or a hole, is laid under.
    let mut open_swaps: Vec<Vec<BlockBox>> = Vec::new();
    // The kept frames, by frame.
    let mut kept: BTreeMap<u32, Frame> = BTreeMap::new();
    // Per kept frame: what was still loading when it was drawn -- what a
    // stale pixel under no open swap is laid under (issue #398 decision 1,
    // share (b)).
    let mut kept_loading: BTreeMap<u32, Loading> = BTreeMap::new();
    // Per kept frame: its pixels showing land drawn before as nothing
    // (`HoleTracker::drawn_and_missing`) -- what splits its stale pixels
    // into flicker and first load (#398, the owner's rule).
    let mut kept_drawn: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    // The last `HOLE_MAX_FRAMES + 1` frames, oldest first: a candidate run
    // closes at most that far back, and a pop compares with the frame before.
    let mut recent: VecDeque<Frame> = VecDeque::new();
    // Candidate frames' live frames and the frame before each, for the dumps.
    let keeper = frames.map(|_| FrameKeeper::new());
    // `--frames-every N`: every Nth rendered frame written to `--frames DIR`
    // as it is drawn, for assembling a video. Those frames clear to the real
    // sky, so the hole and stale counts of such a run mean nothing.
    let video = frames
        .zip(video_every)
        .map(|(dir, every)| VideoDump::new(dir, every));
    let mut frame_work: Vec<FrameWork> = Vec::new();
    let mut holes: Option<HoleTracker> = None;
    let mut pops = Vec::new();
    let mut seen_by = BTreeMap::new();
    // The most nodes resident at a kept frame, and how many of each level
    // were drawn then: what a ring schedule costs in nodes (issue #492).
    let mut most_nodes = (0usize, [0usize; 4]);
    let start = Instant::now();
    let mut next_frame = start;
    let mut next_keep = 0.0;
    let mut next_look = 0.0;
    let mut classed = [[0u64; 3]; 8];
    let mut tally = [0u64; 7];
    let mut whys = [0u64; 6];
    let mut far_then = vec![[0u64; 2]; 14];
    let mut asked = [0u64; 6];
    let mut growth = [0u64; 7];
    // The real-time pass's clock: the detail swaps slide by the time each
    // frame really took, as in the game (#380 decision 4).
    let mut last_t = 0.0f32;
    loop {
        let t = start.elapsed().as_secs_f32();
        if t > flight.seconds {
            break;
        }
        let eye = eye_at(flight, t);
        let step = Duration::from_secs_f32((t - last_t).max(0.0));
        last_t = t;
        let mut work = live.frame(flight, eye, step);
        work.t = t;
        frame_work.push(work);
        // Every frame, for the holes: one lasts a few frames, and the kept
        // ones are a quarter of a second apart. Read after the work is timed,
        // so the readback is not counted as the game's.
        let shown = live.renderer.read_frame()?;
        let frame = eyes.len() as u32;
        if let Some(video) = &video {
            video.offer(frame, t, &shown);
        }
        eyes.push((t, eye));
        open_swaps.push(live.nodes.open_swaps());
        if std::env::var_os("CUBARA_LOOK").is_some() && looked_at(t) {
            seen_by.insert(frame, (live.nodes.snapshot(), live.far.snapshot(), live.nodes.far_boxes()));
        }
        // A swap this frame applied (nodes left the arena): its pop is what
        // changed inside the leavers' screen boxes since the frame before.
        let swapped = live.renderer.swapped_out();
        if let (false, Some(before)) = (swapped.is_empty(), recent.back()) {
            // The leavers' boxes are relative to the renderer's anchor
            // (issue #379), so they project through the same matrix it drew
            // with.
            let vp = pose(flight, eye).view_proj(aspect, live.renderer.anchor());
            let boxes: Vec<ScreenBox> = swapped
                .iter()
                .filter_map(|b| screen_box(b.min.to_array(), b.max.to_array(), vp, width, height))
                .collect();
            pops.push(Pop {
                frame,
                nodes: swapped.len(),
                pixels: changed_pixels(before, &shown, &boxes, POP_TOLERANCE),
                silhouette: silhouette_shift(before, &shown, &boxes),
            });
        }
        let tracker = holes
            .get_or_insert_with(|| HoleTracker::new(shown.width as usize, shown.pixels.len() / 4));
        let newly = tracker.push(
            shown
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| shows_nothing(p)),
        );
        recent.push_back(shown);
        if recent.len() > HOLE_MAX_FRAMES as usize + 1 {
            recent.pop_front();
        }
        // The frames that just became candidate frames are still in
        // `recent`; keep them, and the frame before each, for their dumps.
        if let Some(keeper) = &keeper {
            for f in newly {
                if !looked_at(eyes[f as usize].0) {
                    continue;
                }
                let at = recent.len() - 1 - (frame - f) as usize;
                keeper.keep(f, false, &recent[at]);
                if at > 0 {
                    keeper.keep(f, true, &recent[at - 1]);
                }
            }
        }
        if t >= next_look {
            // One line a second: what the voxels round the eye have (tour only).
            next_look += 1.0;
            let (resident, held, meshing, visible) = live.nodes.counts();
            let level = live.nodes.drawn_per_level();
            let (hole, want) = live.nodes.far_boxes();
            let side = |b: ([i32; 3], [i32; 3])| {
                let c = [0, 1, 2].map(|i| (eye[i] / 16.0).floor() as i32);
                format!(
                    "x -{}+{} y -{}+{} z -{}+{}",
                    c[0] - b.0[0],
                    b.1[0] - c[0],
                    c[1] - b.0[1],
                    b.1[1] - c[1],
                    c[2] - b.0[2],
                    b.1[2] - c[2]
                )
            };
            let now = live.nodes.tally();
            let g = live.nodes.growth;
            let per = [0, 1, 2, 3, 4].map(|i| g[i] - growth[i]);
            growth = g;
            let [workers, waiting, jobs, busy, wasted, ground, ground_us] = now;
            log::info!(
                "VOX t {t:.1}: resident {resident} {level:?} held {held} meshing {meshing} \
                 visible {visible} uploads {} | jobs {} at {:.1} ms ({} with a mesh at {:.1} ms), \
                 unwanted {}, waiting \
                 {waiting}, busy {:.0}% | hole {} | want {} | frames {}: searched here {}, hole \
                 short {}, opening {}, hole moves {}; missing outside {}, not seen {}",
                live.renderer.uploads_pending(),
                jobs - tally[2],
                (busy - tally[3]) as f64 / 1e3 / (jobs - tally[2]).max(1) as f64,
                ground - tally[5],
                (ground_us - tally[6]) as f64 / 1e3 / (ground - tally[5]).max(1) as f64,
                wasted - tally[4],
                (busy - tally[3]) as f64 / 1e4 / workers as f64,
                side(hole),
                side(want),
                per[0],
                per[1],
                per[2],
                per[3],
                per[4],
                g[5],
                g[6]
            );
            tally = now;
            let classes = live.nodes.per_class();
            let per: Vec<String> = (0..8)
                .map(|i| {
                    let d: [u64; 3] = std::array::from_fn(|j| classes[i][j] - classed[i][j]);
                    format!("{}/{}ms/{}", d[0], d[1] / 1000, d[2])
                })
                .collect();
            classed = classes;
            let (out, inside, unknown, walls) = live.nodes.held_by();
            log::info!(
                "CLS t {t:.1}: bare {} | swaps {} | missing outside {out:?} inside {inside:?} | \
                 behind walls {unknown}, asked for the hole {walls}",
                per[..4].join(" "),
                per[4..].join(" ")
            );
            let why: [u64; 6] = std::array::from_fn(|i| live.nodes.why[i] - whys[i]);
            whys = live.nodes.why;
            let far_now: Vec<[u64; 2]> = crate::far_streaming::FAR_TALLY
                .iter()
                .map(|t| [0, 1].map(|i| t[i].load(std::sync::atomic::Ordering::Relaxed)))
                .collect();
            let made: Vec<String> = far_now
                .iter()
                .zip(&far_then)
                .enumerate()
                .filter(|(_, (n, b))| n[0] > b[0])
                .map(|(i, (n, b))| {
                    let (jobs, us) = (n[0] - b[0], n[1] - b[1]);
                    let what = match i {
                        12 => "envelopes".to_string(),
                        13 => "regions".to_string(),
                        l => format!("L{l}"),
                    };
                    format!("{what} {jobs} at {:.1} ms", us as f64 / 1e3 / jobs as f64)
                })
                .collect();
            far_then = far_now;
            let at = live.nodes.far_boxes();
            log::info!(
                "FAR t {t:.1}: made {} | {}",
                made.join(", "),
                live.far.report(eye, at.0, at.1)
            );
            let asks: [u64; 6] = std::array::from_fn(|i| live.nodes.asks[i] - asked[i]);
            asked = live.nodes.asks;
            let per = |i: usize| asks[i] as f64 / (asks[1] + asks[2]).max(1) as f64;
            log::info!(
                "FRT t {t:.1}: frames short: no search from here {}, going up {}, missing {} \
                 (mean {:.1} nodes, {:.1} of them being meshed), free {} | SRC t {t:.1}: searches \
                 {} started, {} applied, {} dropped, {:.1} frames each, from {:.1} chunks, {:.0} \
                 nodes seen",
                why[0],
                why[1],
                why[2],
                why[4] as f64 / why[2].max(1) as f64,
                why[5] as f64 / why[2].max(1) as f64,
                why[3],
                asks[0],
                asks[1],
                asks[2],
                per(3),
                per(4),
                per(5),
            );
        }
        if t >= next_keep {
            let (resident, held, meshing, visible) = live.nodes.counts();
            if resident + held > most_nodes.0 {
                most_nodes = (resident + held, live.nodes.drawn_per_level());
            }
            log::debug!(
                "flight: t {t:5.2} s: {resident} resident, {held} held, {meshing} meshing, \
                 {visible} visible, {} uploads queued",
                live.renderer.uploads_pending()
            );
            let shown = recent.back()?.clone();
            kept.insert(frame, shown);
            kept_drawn.insert(frame, tracker.drawn_and_missing());
            kept_loading.insert(
                frame,
                Loading {
                    nodes: live.nodes.loading_nodes(),
                    strip: live.nodes.far_strip(),
                    search_behind: live.nodes.search_behind(),
                },
            );
            next_keep += flight.every;
        }
        // Paced like a display showing `fps` frames a second: a frame that
        // ran late starts the next at once rather than catching up.
        next_frame += budget;
        let now = Instant::now();
        match next_frame.checked_duration_since(now) {
            Some(rest) => std::thread::sleep(rest),
            None => next_frame = now,
        }
    }
    drop(recent);
    if let Some(video) = video {
        log::info!("flight: {} video frames written", video.finish());
    }
    let kept_frames = keeper.map(FrameKeeper::finish);
    // The live pass only (#378): the settled pass below jumps the eye around
    // to reconstruct each kept frame, which is not a swap a player ever
    // waits on.
    let achieved = frame_work.len() as f64 / flight.seconds.max(1e-3) as f64;
    let swap_lags = SwapLagStats::of(live.nodes.swap_lags(), achieved, flight.speed);
    let world_clones = WorldClones {
        clones: live.world.clone_generation() - clones_before,
        bytes_each: live.world.clone_bytes(),
        seconds: start.elapsed().as_secs_f32(),
    };
    let arena_overflows = ArenaOverflows::of(live.renderer.arena_usage());
    log::info!(
        "FLIGHT NODES: rings {}: at most {} nodes resident at a kept frame ({:?} drawn at \
         levels 0 to 3)",
        flight.rings,
        most_nodes.0,
        most_nodes.1
    );
    drop(live);
    let (candidates, counts) = holes.map_or((Vec::new(), Vec::new()), |h| {
        let counts = h.counts();
        (h.candidates, counts)
    });

    // The settled pass: the same eyes, each loaded completely -- every kept
    // frame's, and every candidate frame's, so a candidate is confirmed a
    // hole only where the finished frame shows land (decision 1). In flight
    // order, so the settled world has little to load from one eye to the
    // next.
    // Settled frames are what the world looks like once everything has
    // landed: no slide is under way in one (#380), so none is drawn -- and
    // no dissolve (#492): the flight's own transition, so its levels stand
    // at the heights the live pass draws them at, swapped at once.
    let mut settled = Streamed::new(
        &Flight {
            swap_fade: Duration::ZERO,
            ..flight.clone()
        },
        false,
    )?;
    let mut samples = Vec::with_capacity(kept.len());
    let mut worst: Option<(f64, (Frame, Frame))> = None;
    let mut confirmed = vec![0u32; eyes.len()];
    let mut confirmed_late = vec![0u32; eyes.len()];
    let mut flicker_dumps = 0usize;
    let mut candidate_frames = 0usize;
    let (mut hole_dumps, mut rejected_dumps, mut stale_dumps) = (0usize, 0usize, 0usize);
    // Tour only: frames with a hole in the land, its worst pixels, frames with one at a tree.
    let mut in_the_land = (0usize, 0usize, 0usize);
    let gen = cubara_world::WorldGen::new(settled.world.seed());
    for (frame, &(t, eye)) in eyes.iter().enumerate() {
        let frame = frame as u32;
        let kept_here = kept.remove(&frame);
        let cands = &candidates[frame as usize];
        let check =
            !cands.is_empty() && std::env::var_os("CUBARA_NO_CHECK").is_none() && looked_at(t) && {
                candidate_frames += 1;
                (candidate_frames - 1).is_multiple_of(FINISHED_CHECK_EVERY)
            };
        if kept_here.is_none() && !check {
            continue;
        }
        settled.far.reselect();
        settled.settle(flight, eye);
        let reference = settled.renderer.read_frame()?;
        // `open_swaps` holds world-space boxes (the streaming side has no
        // render anchor), so they project through the matrix against the
        // world origin; the flights run near it.
        let vp = pose(flight, eye).view_proj(aspect, cubara_render::anchor::ORIGIN);
        let open = &open_swaps[frame as usize];
        let late_boxes: Vec<ScreenBox> = open
            .iter()
            .filter_map(|&(min, max)| screen_box(min, max, vp, width, height))
            .collect();
        if check {
            let found = confirm_holes(cands, &reference);
            // Tour only: of those, the ones the land itself shows -- the same finished frame
            // without its trees. The rest is sky under or beside a tree that stands on a
            // coarser level's ground, a block higher than it will.
            if !found.is_empty() {
                settled.renderer.set_trees_shown(false);
                settled.draw(flight, eye);
                let bare = settled.renderer.read_frame()?;
                settled.renderer.set_trees_shown(true);
                settled.draw(flight, eye);
                let land = confirm_holes(&found, &bare).len();
                in_the_land.0 += usize::from(land > 0);
                in_the_land.1 = in_the_land.1.max(land);
                in_the_land.2 += usize::from(land < found.len());
            }
            confirmed[frame as usize] = found.len() as u32;
            confirmed_late[frame as usize] = under_boxes(&found, width, &late_boxes) as u32;
            let at = |i: u32| (i % width, i / width);
            log::info!(
                "flight: frame {frame} (t {t:5.2} s at {eye:.0?}): {} candidates, the first at \
                 {:?}; {} holes{}, {} under one of {} late swaps",
                cands.len(),
                at(cands[0]),
                found.len(),
                found
                    .first()
                    .map_or(String::new(), |&i| format!(" (the first at {:?})", at(i))),
                confirmed_late[frame as usize],
                open.len(),
            );
            if let (false, Some(seen)) = (found.is_empty(), seen_by.get(&frame)) {
                for &i in [found[0], found[found.len() / 2], found[found.len() - 1]].iter() {
                    let near = cubara_render::anchor::anchor_for(glam::Vec3::from(eye).as_dvec3());
                    let to_screen = pose(flight, eye).view_proj(aspect, near);
                    let from = pose(flight, eye).relative_eye(near);
                    explain(i, (width, height), to_screen, from, eye, &gen, seen);
                }
            }
            let dump = if found.is_empty() {
                (rejected_dumps < REJECTED_DUMPS).then(|| {
                    rejected_dumps += 1;
                    ("pop", cands)
                })
            } else {
                (hole_dumps < HOLE_DUMPS).then(|| {
                    hole_dumps += found.len();
                    ("hole", &found)
                })
            };
            if let (Some(dir), Some(kept), Some((kind, marked))) = (frames, &kept_frames, dump) {
                let name = |what: &str| dir.join(format!("{kind}-f{frame:04}-{what}.png"));
                let mut finished = reference.clone();
                mark_pixels(&mut finished, marked);
                save(&name("finished"), &finished);
                for (what, before) in [("live", false), ("before", true)] {
                    if let Some(mut f) = kept.get(frame, before) {
                        mark_pixels(&mut f, marked);
                        save(&name(what), &f);
                    }
                }
            }
        }
        if let Some(shown) = kept_here {
            let loading = loading_fraction(&shown, &reference);
            let stale = stale_pixels(&shown, &reference);
            let split = split_stale(&stale, &kept_drawn.remove(&frame).unwrap_or_default());
            let still = kept_loading.remove(&frame).unwrap_or_default();
            let loading_boxes: Vec<ScreenBox> = still
                .nodes
                .iter()
                .filter_map(|&(min, max)| screen_box(min, max, vp, width, height))
                .collect();
            // A pixel under neither box: where its ray meets the ground,
            // against the generator's surface (no GPU, no streaming state),
            // and whether that is in the strip the voxels have yet to draw.
            // The hits are kept for the log below, which places share (c)
            // in the world: inside the voxel nodes' reach, beyond it in the
            // far terrain, or at nothing (issue #398 decision 3's question).
            let mut hits: Vec<(Option<Hit>, bool)> = Vec::new();
            let shares = attribute_stale(&stale, width, &late_boxes, &loading_boxes, |i| {
                let dir = pixel_ray(flight.look, width, height, i % width, i / width);
                let hit = surface_hit(
                    |x, z| gen.surface_height(x, z),
                    eye,
                    dir,
                    STALE_RAY_MAX,
                    STALE_RAY_STEP,
                )
                .map(|d| {
                    let p = glam::Vec3::from(eye) + glam::Vec3::from(dir) * d;
                    (d, p.to_array())
                });
                let in_strip = match (hit, still.strip) {
                    (Some((_, p)), Some((hole, want))) => in_voxel_strip(p, hole, want),
                    _ => false,
                };
                hits.push((hit, in_strip));
                in_strip
            });
            let n = shown.pixels.len() as f64 / 4.0;
            log::info!(
                "flight: t {t:5.2} s at {eye:.0?}: {:.2}% loading, {} stale px ({:.3}%; {} \
                 flicker, drawn before{}; {} first load): {} under one of {} late swaps, {} \
                 under one of {} loading nodes, {} under neither{}",
                loading * 100.0,
                stale.len(),
                stale.len() as f64 * 100.0 / n,
                split.flicker.len(),
                split.flicker.first().map_or(String::new(), |&i| format!(
                    ", the first at {:?}",
                    (i % width, i / width)
                )),
                split.first_load.len(),
                shares.late,
                open.len(),
                shares.loading,
                still.nodes.len(),
                shares.other,
                if still.search_behind {
                    " (the search for this chunk was still running)"
                } else {
                    ""
                },
            );
            if let Some(dir) = frames.filter(|_| loading > 0.01) {
                for (kind, f) in [("live", &shown), ("settled", &reference)] {
                    save(&dir.join(format!("t{:05.2}-{kind}.png", t)), f);
                }
            }
            if shares.other > 0 {
                // Where share (c) looks: the voxel nodes reach the edge of
                // the box they cover around the eye; ground met beyond it is
                // the far terrain's.
                let reach = {
                    let b = cubara_world::node::covered_box_3d(
                        cubara_voxel::ChunkCoord::from_world_pos(eye),
                        flight.rings.schedule(),
                    );
                    (b.0.map(|c| (c * 16) as f32), b.1.map(|c| (c * 16) as f32))
                };
                let look = FarLook::of(
                    hits.iter()
                        .filter(|(_, in_strip)| !in_strip)
                        .map(|(hit, _)| *hit),
                    reach,
                );
                log::info!(
                    "flight: t {t:5.2} s: of the {} stale px under neither, {} look at ground \
                     beyond the voxel nodes' reach (far terrain), {} at nothing within \
                     {STALE_RAY_MAX} blocks; hits {:.0}..{:.0} blocks away",
                    shares.other,
                    look.far,
                    look.sky,
                    look.nearest,
                    look.farthest,
                );
            }
            if let Some(dir) = frames.filter(|_| !stale.is_empty() && stale_dumps < STALE_DUMPS) {
                stale_dumps += 1;
                for (kind, f) in [("live", &shown), ("settled", &reference)] {
                    let mut marked = f.clone();
                    mark_pixels(&mut marked, &stale);
                    save(&dir.join(format!("stale-t{:05.2}-{kind}.png", t)), &marked);
                }
            }
            if let Some(dir) =
                frames.filter(|_| !split.flicker.is_empty() && flicker_dumps < FLICKER_DUMPS)
            {
                flicker_dumps += 1;
                for (kind, f) in [("live", &shown), ("settled", &reference)] {
                    let mut marked = f.clone();
                    mark_pixels(&mut marked, &split.flicker);
                    save(
                        &dir.join(format!("flicker-t{:05.2}-{kind}.png", t)),
                        &marked,
                    );
                }
            }
            samples.push(Sample {
                frame,
                t,
                eye,
                loading,
                stale: stale.len() as f64 / n,
                stale_late: shares.late as f64 / n,
                stale_loading: shares.loading as f64 / n,
                flicker: split.flicker.len() as f64 / n,
            });
            keep_worst(&mut worst, loading, (shown, reference));
        }
    }
    // The measurement's own zero. The first kept frame is at the start, which
    // the live pass loaded completely before it set off, so it must match its
    // finished frame exactly; a difference is the two passes disagreeing about
    // something other than loading -- the camera, the far terrain's selection,
    // the lighting -- and every number here would carry it. (Checked by
    // flying at speed 0: every kept frame 0.00%.)
    if let Some(first) = samples.first().filter(|s| s.loading > 0.0) {
        log::warn!(
            "flight: the start, loaded completely, differs from itself by {:.2}% -- \
             every number below includes that",
            first.loading * 100.0
        );
    }
    if let (Some(dir), Some((_, (live, settled)))) = (frames, worst) {
        for (name, frame) in [("worst-live.png", live), ("worst-settled.png", settled)] {
            save(&dir.join(name), &frame);
        }
    }
    let pixels = (flight.size.0 * flight.size.1) as usize;
    // Tour only.
    log::info!(
        "FLIGHT LAND: {} frames show a hole in the land, worst {} px; {} frames show sky at a tree that moves with its ground",
        in_the_land.0,
        in_the_land.1,
        in_the_land.2
    );
    Some(FlightReport {
        samples,
        // Each frame's work is its phases' sum (issue #454): the same span
        // as timing the call, from the same clock reads as the parts, so a
        // breakdown always adds up to the work this reports.
        work_times: frame_work.iter().map(|w| w.total().as_secs_f32()).collect(),
        frame_work,
        holes: confirmed,
        holes_late: confirmed_late,
        candidates: counts,
        checked_every: FINISHED_CHECK_EVERY,
        pixels,
        pops,
        swap_lags,
        world_clones,
        arena_overflows,
    })
}

/// Keep `candidate` as the worst so far if it is: more of it was loading.
fn keep_worst<T>(worst: &mut Option<(f64, T)>, loading: f64, candidate: T) {
    if worst.as_ref().is_none_or(|(l, _)| loading > *l) {
        *worst = Some((loading, candidate));
    }
}

pub(crate) fn save(path: &Path, frame: &Frame) {
    if let Err(e) = image::save_buffer(
        path,
        &frame.pixels,
        frame.width,
        frame.height,
        image::ExtendedColorType::Rgba8,
    ) {
        log::error!("flight: could not write {}: {e}", path.display());
    }
}

/// How long [`swap_pop_arm`] waits for a step to settle before giving up and
/// moving on with whatever it drew -- the same ceiling [`Streamed::settle`]
/// uses.
#[cfg(test)]
const SWAP_POP_STEP_TIMEOUT: Duration = Duration::from_secs(60);

/// How far the streaming eye moves per step of [`swap_pop_arm`] (#380
/// decision 7/D).
#[cfg(test)]
const SWAP_POP_STEP_BLOCKS: f32 = 16.0;

/// [`swap_pop_arm`]'s eight steps (decision 7/D: "eight times").
#[cfg(test)]
const SWAP_POP_STEPS: u32 = 8;

/// The frame step [`swap_pop_arm`] hands the renderer for the slides,
/// whatever the machine's speed (#380 amendment D): 1/60 s, the flights'
/// display rate -- "never shorter, never changed to pass".
#[cfg(test)]
const POP_STEP: Duration = Duration::from_nanos(16_666_667);

/// One arm's maxima of #380's pop measure (decision 7/D): over every
/// consecutive frame pair of every step, inside that step's union of the
/// screen boxes of every node that left the arena -- in either arm.
#[cfg(test)]
#[derive(Clone, Debug, Default)]
struct SwapPopRun {
    /// `changed_pixels` at [`POP_TOLERANCE`]: the deciding number
    /// (decision 7/D).
    max_changed_pixels: u32,
    /// Diagnostic only, never deciding (decision 7/D): land/nothing flips
    /// at the same maximisation.
    max_land_nothing_flips: u32,
    /// Diagnostic only: the largest silhouette shift, same maximisation.
    max_silhouette_shift: u32,
    /// Diagnostic only: [`land_to_land_share`] of the frame pair that gave
    /// [`max_changed_pixels`](Self::max_changed_pixels) -- "the land→land
    /// share of the maximum frame" (decision 7/D), not the share's own max.
    land_to_land_share_at_max: f64,
    /// Diagnostic only: where the later frame of that same pair stands in
    /// the slides (amendment H) -- whether the maximum is a flicker while
    /// nodes slide, a coplanar switch at a rise's or a hold's end, or a
    /// height class at an arrival or a removal.
    phase_at_max: SlidePhase,
    /// The same two counts over only the frames in which a held node is
    /// drawn beside what replaces it -- the streaming's held nodes, and with
    /// the slide on the renderer's holding ones: where a finished
    /// replacement and the node it replaces can be coplanar (the lead's
    /// amendment of 2026-12-01, condition 2: the hold at full height is no
    /// worse there than the coexistence without the slide).
    max_changed_coexisting: u32,
    max_flips_coexisting: u32,
    /// Diagnostic only, per step (amendment H): its largest change, the
    /// pair that made it, and its total change.
    steps: Vec<StepPop>,
}

/// One step of one arm of the pop measure, inside the step's union (#380
/// amendment H): the most pixels changed between two consecutive frames,
/// which pair of the step's that was, and the pixels changed summed over
/// all of its pairs -- decision 7's "total change over the fade", which a
/// slide must leave as it was and a flicker adds to.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct StepPop {
    max: u32,
    /// The index in the step's pairs of the largest; `None` for a step
    /// that drew no pair.
    at: Option<usize>,
    total: u64,
}

/// Where a frame stands in the detail swaps' slides (#380 amendment H):
/// how many nodes arrived on it, ended a rise, ended a hold, and left --
/// the renderer's own counts ([`cubara_render::RenderWork`]). A frame with
/// none of them moved only lifts.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SlidePhase {
    arrived: u32,
    rises_ended: u32,
    holds_ended: u32,
    left: u32,
}

#[cfg(test)]
impl SlidePhase {
    fn of(work: &cubara_render::RenderWork) -> Self {
        Self {
            arrived: work.uploaded_nodes,
            rises_ended: work.rises_ended,
            holds_ended: work.holds_ended,
            left: work.dropped_nodes,
        }
    }
}

#[cfg(test)]
impl std::fmt::Display for SlidePhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "arrived {}, rises ended {}, holds ended {}, left {}",
            self.arrived, self.rises_ended, self.holds_ended, self.left
        )
    }
}

/// How many steps the slide makes worse (#380 amendment D's "nothing got
/// worse", per step; amendment H): those whose `on` value is over its `off`
/// one, step by step. Pure.
#[cfg(test)]
fn steps_worse<T: PartialOrd>(on: &[T], off: &[T]) -> usize {
    on.iter().zip(off).filter(|(a, b)| a > b).count()
}

/// A `(width, height)` pixel size's aspect ratio, `height` floored to 1 so a
/// malformed zero-height size divides cleanly instead of producing infinity
/// (`fly`'s own `width as f32 / height.max(1) as f32`, pulled out so a flip
/// to `.min` is something a test can see).
#[cfg(test)]
fn aspect_of(size: (u32, u32)) -> f32 {
    size.0 as f32 / size.1.max(1) as f32
}

/// Whether [`swap_pop_arm`]'s step-settle loop has waited longer than
/// `timeout` -- pulled out of the loop (which needs a real GPU and only
/// runs under `--ignored`) so the comparison itself is something a
/// no-GPU test can see broken.
#[cfg(test)]
fn timed_out(waited: Duration, timeout: Duration) -> bool {
    waited > timeout
}

/// Fold one frame pair's measurements into the running maximum (decision
/// 7/D): `changed`'s own running maximum decides which pair's
/// `land_to_land_share` and slide phase are kept ("the land→land share of
/// the maximum frame", not the share's own maximum); `flips` and
/// `silhouette` each keep their own maximum independently. Pulled out of
/// [`swap_pop_measure`] so the fold itself is testable without a GPU.
#[cfg(test)]
fn fold_pop_pair(
    run: &mut SwapPopRun,
    changed: u32,
    flips: u32,
    silhouette: u32,
    (share_if_max, phase_if_max): (f64, SlidePhase),
) {
    if changed >= run.max_changed_pixels {
        run.max_changed_pixels = changed;
        run.land_to_land_share_at_max = share_if_max;
        run.phase_at_max = phase_if_max;
    }
    run.max_land_nothing_flips = run.max_land_nothing_flips.max(flips);
    run.max_silhouette_shift = run.max_silhouette_shift.max(silhouette);
}

/// Which pixels of a frame show nothing, one bit each, column by column:
/// all of a frame [`silhouette_shift_by`] needs, at a thirty-second of its
/// size -- #380's pop measure keeps one per frame of a step until the boxes
/// of both arms are known.
#[cfg(test)]
struct NothingMap {
    height: u32,
    /// Bit `x * height + y`.
    bits: Vec<u64>,
}

#[cfg(test)]
impl NothingMap {
    fn of(frame: &Frame) -> Self {
        let (w, h) = (frame.width, frame.height);
        let px = frame.pixels.as_chunks::<4>().0;
        let mut bits = vec![0u64; (w as usize * h as usize).div_ceil(64)];
        for y in 0..h {
            for x in 0..w {
                if shows_nothing(&px[(y * w + x) as usize][..]) {
                    let i = x as usize * h as usize + y as usize;
                    bits[i / 64] |= 1 << (i % 64);
                }
            }
        }
        Self { height: h, bits }
    }

    fn nothing(&self, x: u32, y: u32) -> bool {
        let i = x as usize * self.height as usize + y as usize;
        (self.bits[i / 64] >> (i % 64)) & 1 == 1
    }
}

/// One frame pair of a pop-measure step, kept as the pixels that matter
/// ([`pixel_changed`]: what changed, which of those went between land and
/// nothing, which were land on both sides) so that the union of both arms'
/// boxes can be laid over it afterwards -- "the same union is used for both
/// arms" (#380 amendment D) -- whether the later frame drew a held node
/// beside what replaces it ([`SwapPopRun::max_changed_coexisting`]), and
/// where the later frame stands in the slides ([`SlidePhase`]).
#[cfg(test)]
#[derive(Default)]
struct PairChange {
    changed: Vec<u32>,
    flips: Vec<u32>,
    land_both: Vec<u32>,
    coexisting: bool,
    phase: SlidePhase,
}

#[cfg(test)]
impl PairChange {
    fn of(before: &Frame, after: &Frame, coexisting: bool, phase: SlidePhase) -> Self {
        let (b, a) = (
            before.pixels.as_chunks::<4>().0,
            after.pixels.as_chunks::<4>().0,
        );
        let mut pair = Self {
            coexisting,
            phase,
            ..Self::default()
        };
        for (i, (pa, pb)) in a.iter().zip(b).enumerate() {
            if !pixel_changed(&pa[..], &pb[..], POP_TOLERANCE) {
                continue;
            }
            pair.changed.push(i as u32);
            let (na, nb) = (shows_nothing(&pa[..]), shows_nothing(&pb[..]));
            if na != nb {
                pair.flips.push(i as u32);
            } else if !na {
                pair.land_both.push(i as u32);
            }
        }
        pair
    }
}

/// One step of one arm of the pop measure: its frame pairs, each frame's
/// [`NothingMap`], the boxes of every node that left the arena, and a hash
/// of its final frame (decision 7/D: "the final frame of each step is
/// byte-equal on vs off") -- and the nodes that left, for the per-step
/// report ([`swap_pop_step_lines`]).
#[cfg(test)]
#[derive(Default)]
struct StepTrace {
    pairs: Vec<PairChange>,
    maps: Vec<NothingMap>,
    boxes: Vec<ScreenBox>,
    last: u64,
    left: Vec<LeftNode>,
}

/// A node that left the arena during a pop-measure step, as far as its
/// culling box says (the renderer reports boxes, not nodes): its level from
/// the box's widest horizontal side -- a mesh's bounds, so a node whose
/// ground does not reach both of its sides reads finer than it is -- its
/// horizontal distance from the camera to the box's middle, and its screen
/// box. What the per-step report sorts a step's largest change by (#380
/// amendment H). Printed, never deciding.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct LeftNode {
    level: u32,
    width: f32,
    dist: f32,
    screen: Option<ScreenBox>,
}

/// Draw one frame at `stream_eye`/`camera_eye`, the slides moved on by
/// [`POP_STEP`], and fold it into `step`: the boxes of the nodes that left
/// (projected as [`fly`] projects `swapped_out()`'s, issue #379's anchor),
/// the pair it makes with `prev` and where the frame stands in the slides,
/// and its nothing map.
#[cfg(test)]
fn draw_into_step(
    live: &mut Streamed,
    flight: &Flight,
    (stream_eye, camera_eye): ([f32; 3], [f32; 3]),
    step: &mut StepTrace,
    prev: &mut Option<Frame>,
) {
    let (width, height) = flight.size;
    let aspect = aspect_of(flight.size);
    live.frame_at(flight, stream_eye, camera_eye, POP_STEP);
    let phase = SlidePhase::of(&live.renderer.last_work());
    let camera = pose(flight, camera_eye);
    let vp = camera.view_proj(aspect, live.renderer.anchor());
    let eye = camera.relative_eye(live.renderer.anchor());
    for b in live.renderer.swapped_out() {
        let screen = screen_box(b.min.to_array(), b.max.to_array(), vp, width, height);
        if let Some(s) = screen {
            step.boxes.push(s);
        }
        let side = (b.max.x - b.min.x).max(b.max.z - b.min.z);
        let middle = (b.min + b.max) * 0.5;
        step.left.push(LeftNode {
            level: (side / 16.0).log2().round().clamp(0.0, 3.0) as u32,
            width: side,
            dist: glam::Vec2::new(middle.x - eye.x, middle.z - eye.z).length(),
            screen,
        });
    }
    let frame = live
        .renderer
        .read_frame()
        .expect("an offscreen renderer always has a frame");
    let coexisting = live.nodes.counts().1 > 0 || live.renderer.fades_holding() > 0;
    if let Some(before) = prev.as_ref() {
        step.pairs
            .push(PairChange::of(before, &frame, coexisting, phase));
    }
    step.maps.push(NothingMap::of(&frame));
    *prev = Some(frame);
}

/// Which of the pop measure's three arms a run measures (#380 amendment
/// H, decision 5). Only [`Base`](Self::Base) decides (decision 7,
/// amendment D); the other two are printed beside it and say what its
/// swaps are made of.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopArm {
    /// The measure as defined: the camera fixed, the streaming eye moved
    /// 16 blocks ahead of it per step. The morph is measured from the
    /// camera, so steps 1 to 4 swap on time and steps 5 to 8 early: a
    /// level-1 node in or past its own band splits into children drawn as
    /// level 1 is built (`docs/PHASE3_ARCHITECTURE.md` §9.17).
    Base,
    /// The morph measured from the streaming eye: every swap where its
    /// bands put it -- the game's on-time swap.
    Aligned,
    /// The streaming eye starts the whole walk behind the camera and walks
    /// up to it, so every step's rings stand nearer the camera than
    /// designed: 112 blocks late at step 1, 16 fewer each step, on time at
    /// the last -- the game's late swap, a slow machine under a fast
    /// camera.
    Late,
}

#[cfg(test)]
impl PopArm {
    /// The arm `CUBARA_POP_MORPH_EYE` and `CUBARA_POP_ARM` name: `stream`
    /// for the first, or `aligned` or `late` for the second; neither is the
    /// base arm. Two different arms named at once is an error, not a guess.
    fn named(morph_eye: Option<&str>, arm: Option<&str>) -> Result<Self, String> {
        let by_eye = match morph_eye {
            None => None,
            Some("stream") => Some(Self::Aligned),
            Some(other) => return Err(format!("CUBARA_POP_MORPH_EYE={other}: only `stream`")),
        };
        let by_arm = match arm {
            None => None,
            Some("base") => Some(Self::Base),
            Some("aligned") => Some(Self::Aligned),
            Some("late") => Some(Self::Late),
            Some(other) => {
                return Err(format!(
                    "CUBARA_POP_ARM={other}: one of `base`, `aligned`, `late`"
                ))
            }
        };
        match (by_eye, by_arm) {
            (Some(a), Some(b)) if a != b => Err(format!("two arms named at once: {a:?} and {b:?}")),
            (a, b) => Ok(a.or(b).unwrap_or(Self::Base)),
        }
    }

    fn from_env() -> Self {
        let var = |name| std::env::var(name).ok();
        Self::named(
            var("CUBARA_POP_MORPH_EYE").as_deref(),
            var("CUBARA_POP_ARM").as_deref(),
        )
        .unwrap_or_else(|e| panic!("print_swap_pop: {e}"))
    }
}

/// One arm of #380's pop measure (decision 7/D): camera fixed at
/// `flight.start`/`flight.look`, the slides at `flight.swap_fade`; the
/// streaming eye moves [`SWAP_POP_STEP_BLOCKS`] in x, [`SWAP_POP_STEPS`]
/// times, each step drawn until [`Streamed::settled`] -- nothing loading,
/// nothing sliding -- and once more, every frame [`POP_STEP`] after the
/// last; `arm` says from where the streaming eye starts and from which eye
/// the morph is measured ([`PopArm`]). `None` without a GPU.
///
/// `check-tests-can-fail.sh` cannot pin the settle loop's own `if`s here
/// without a GPU: `Streamed::settled`'s state and [`timed_out`] have unit
/// tests; the two `if` statements wrapping them are reachable only from
/// `print_swap_pop`. Accepted: the same shape as `Streamed::settle`'s.
#[cfg(test)]
fn swap_pop_arm(flight: &Flight, arm: PopArm) -> Option<Vec<StepTrace>> {
    let mut live = Streamed::new(flight, false)?;
    // `CUBARA_HOLD_BIAS=0.01`: the issue's hold bias instead of the game's
    // 0, to see what holding a hundredth low does to the measure (the
    // lead's amendment of 2026-12-01).
    if let Some(bias) = std::env::var("CUBARA_HOLD_BIAS")
        .ok()
        .and_then(|b| b.parse().ok())
    {
        live.renderer.set_hold_bias(bias);
    }
    let morph_from = |live: &mut Streamed, eye: [f32; 3]| {
        if arm == PopArm::Aligned {
            live.renderer
                .set_morph_eyes(Some([glam::Vec3::from(eye).as_dvec3(); 4]));
        }
    };
    let camera_eye = flight.start;
    let mut stream_eye = flight.start;
    if arm == PopArm::Late {
        stream_eye[0] -= SWAP_POP_STEPS as f32 * SWAP_POP_STEP_BLOCKS;
    }
    morph_from(&mut live, stream_eye);
    live.settle_at(flight, stream_eye, camera_eye);
    let mut steps = Vec::new();
    for _ in 0..SWAP_POP_STEPS {
        stream_eye[0] += SWAP_POP_STEP_BLOCKS;
        morph_from(&mut live, stream_eye);
        let mut step = StepTrace::default();
        let mut prev = None;
        let waiting = Instant::now();
        loop {
            draw_into_step(
                &mut live,
                flight,
                (stream_eye, camera_eye),
                &mut step,
                &mut prev,
            );
            if live.settled() {
                break;
            }
            if timed_out(waiting.elapsed(), SWAP_POP_STEP_TIMEOUT) {
                log::warn!("print_swap_pop: a step did not settle at {stream_eye:?} in a minute");
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // Once more so what arrived last is drawn and read (`Streamed::settle`'s
        // own convention).
        draw_into_step(
            &mut live,
            flight,
            (stream_eye, camera_eye),
            &mut step,
            &mut prev,
        );
        let last = prev.expect("a step draws at least one frame");
        step.last = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            last.pixels.hash(&mut h);
            h.finish()
        };
        steps.push(step);
    }
    Some(steps)
}

/// One arm's [`SwapPopRun`] from its steps, step `k` measured inside
/// `unions[k]` -- the union of both arms' boxes for that step. Pure.
#[cfg(test)]
fn swap_pop_measure(
    steps: &[StepTrace],
    unions: &[Vec<ScreenBox>],
    size: (u32, u32),
) -> SwapPopRun {
    let mut run = SwapPopRun::default();
    for (step, union) in steps.iter().zip(unions) {
        let inside = coverage(union, size.0, size.1);
        let count = |pixels: &[u32]| pixels.iter().filter(|&&i| inside[i as usize]).count() as u32;
        let mut this = StepPop::default();
        for (i, pair) in step.pairs.iter().enumerate() {
            let changed = count(&pair.changed);
            let flips = count(&pair.flips);
            let share = if changed == 0 {
                0.0
            } else {
                count(&pair.land_both) as f64 / changed as f64
            };
            let (before, after) = (&step.maps[i], &step.maps[i + 1]);
            let silhouette = silhouette_shift_by(
                |x, y| before.nothing(x, y),
                |x, y| after.nothing(x, y),
                union,
            );
            fold_pop_pair(&mut run, changed, flips, silhouette, (share, pair.phase));
            if pair.coexisting {
                run.max_changed_coexisting = run.max_changed_coexisting.max(changed);
                run.max_flips_coexisting = run.max_flips_coexisting.max(flips);
            }
            if this.at.is_none() || changed > this.max {
                this.max = changed;
                this.at = Some(i);
            }
            this.total += u64::from(changed);
        }
        run.steps.push(this);
    }
    run
}

/// The pop measure's report of each step (#380 amendment H; printed, never
/// deciding): its largest frame pair inside the step's union -- its changed
/// pixels, where the later frame stands in the slides, the step's total,
/// its flips and land-to-land pixels, their bounding box on screen, and
/// inside the boxes of which nodes that left they lie (by level, and for
/// levels 1 and 2 whether the node reaches its own morph band from the
/// camera: an early split in the base arm) -- and the nodes that left
/// during the step, by the same classes, with their distances from the
/// camera (box middles, horizontal).
#[cfg(test)]
fn swap_pop_step_lines(
    label: &str,
    steps: &[StepTrace],
    run: &SwapPopRun,
    unions: &[Vec<ScreenBox>],
    size: (u32, u32),
) -> Vec<String> {
    let mut lines = Vec::new();
    let bands = crate::streaming::morph_params().bands;
    let class = |n: &LeftNode| -> String {
        let reaches = bands
            .get(n.level as usize)
            .copied()
            .flatten()
            .is_some_and(|(start, _)| n.dist + n.width * std::f32::consts::FRAC_1_SQRT_2 >= start);
        match n.level {
            0 | 3 => format!("L{}", n.level),
            l if reaches => format!("L{l} reaching its band"),
            l => format!("L{l} short of its band"),
        }
    };
    for (k, ((step, union), pop)) in steps.iter().zip(unions).zip(&run.steps).enumerate() {
        let inside = coverage(union, size.0, size.1);
        let count = |pixels: &[u32]| pixels.iter().filter(|&&i| inside[i as usize]).count() as u32;
        let classes: Vec<String> = step.left.iter().map(class).collect();
        let mut summary: BTreeMap<&str, (u32, f32, f32)> = BTreeMap::new();
        for (n, c) in step.left.iter().zip(&classes) {
            let e = summary.entry(c.as_str()).or_insert((0, f32::MAX, 0.0));
            e.0 += 1;
            e.1 = e.1.min(n.dist);
            e.2 = e.2.max(n.dist);
        }
        let left: Vec<String> = summary
            .iter()
            .map(|(c, (n, lo, hi))| format!("{c} x{n} d {lo:.0}-{hi:.0}"))
            .collect();
        let Some(i) = pop.at else {
            lines.push(format!(
                "    {label} step {}: no frame pair; left: {}",
                k + 1,
                left.join(", ")
            ));
            continue;
        };
        let pair = &step.pairs[i];
        let w = size.0;
        let mut bbox: Option<(u32, u32, u32, u32)> = None;
        let mut by_class: BTreeMap<&str, u32> = BTreeMap::new();
        let mut in_no_box = 0u32;
        for &p in pair.changed.iter().filter(|&&p| inside[p as usize]) {
            let (x, y) = (p % w, p / w);
            bbox = Some(match bbox {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
            let mut seen: Vec<&str> = Vec::new();
            for (n, c) in step.left.iter().zip(&classes) {
                if n.screen.is_some_and(|s| s.contains(x, y)) && !seen.contains(&c.as_str()) {
                    seen.push(c.as_str());
                }
            }
            if seen.is_empty() {
                in_no_box += 1;
            }
            for c in seen {
                *by_class.entry(c).or_insert(0) += 1;
            }
        }
        let by: Vec<String> = by_class.iter().map(|(c, n)| format!("{c} {n}")).collect();
        lines.push(format!(
            "    {label} step {}: max {} px at pair {} of {}{}, flips {}, land-land {}, \
             box (x0, y0, x1, y1) {:?}; its px inside boxes of: {} (in none: {in_no_box}); \
             left: {}; total {} px; the max frame: {}",
            k + 1,
            pop.max,
            i,
            step.pairs.len(),
            if pair.coexisting { " (coexisting)" } else { "" },
            count(&pair.flips),
            count(&pair.land_both),
            bbox,
            by.join(", "),
            left.join(", "),
            pop.total,
            pair.phase,
        ));
    }
    lines
}

/// The pop measure's per-step summary over its runs (#380 amendment H;
/// printed, never deciding): per step, the medians of the runs' maxima and
/// totals with the slide on and off, and how many steps the slide makes
/// worse by each -- amendment D's "nothing got worse", step by step, and
/// decision 7's "total change over the fade unchanged" beside it.
#[cfg(test)]
fn swap_pop_step_summary(on: &[SwapPopRun], off: &[SwapPopRun]) -> Vec<String> {
    let steps = on
        .iter()
        .chain(off)
        .map(|r| r.steps.len())
        .max()
        .unwrap_or(0);
    let per_step = |runs: &[SwapPopRun], of: fn(&StepPop) -> u64| -> Vec<u64> {
        (0..steps)
            .map(|k| {
                let mut v: Vec<u64> = runs.iter().filter_map(|r| r.steps.get(k)).map(of).collect();
                v.sort_unstable();
                v.get(v.len() / 2).copied().unwrap_or(0)
            })
            .collect()
    };
    let (on_max, off_max) = (
        per_step(on, |s| u64::from(s.max)),
        per_step(off, |s| u64::from(s.max)),
    );
    let (on_total, off_total) = (per_step(on, |s| s.total), per_step(off, |s| s.total));
    let mut lines =
        vec!["  per step, the medians of the runs: maximum on / off, total on / off".to_string()];
    for k in 0..steps {
        lines.push(format!(
            "    step {}: max {} / {}, total {} / {}",
            k + 1,
            on_max[k],
            off_max[k],
            on_total[k],
            off_total[k]
        ));
    }
    lines.push(format!(
        "  steps the slide makes worse (medians): by the maximum {} of {steps}, by the total {} of {steps}",
        steps_worse(&on_max, &off_max),
        steps_worse(&on_total, &off_total),
    ));
    lines
}

/// The middle of three, or of any odd count (#380 amendment D: "median
/// over three runs", chosen, not derived).
#[cfg(test)]
fn median(mut values: Vec<u32>) -> u32 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// #380 amendment D's pass: the median fade-on maximum, times 4, at most
/// the median fade-off maximum.
#[cfg(test)]
fn pop_passes(on: &[u32], off: &[u32]) -> bool {
    median(on.to_vec()).saturating_mul(4) <= median(off.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `TRANSITION` line's numbers (#492): the frames with a fade under
    /// way are told from those without, the dissolving draws are taken over
    /// the frames that drew one, and the work of each kind is its own mean.
    #[test]
    fn a_fades_cost_is_read_off_the_frames_that_had_one() {
        use crate::frame_work::{Count, Phase};
        let frame = |resident, drawn, fading, draws, ms| {
            let mut f = FrameWork::default();
            f.add(Phase::Encode, Duration::from_millis(ms));
            f.add_count(Count::Resident, resident);
            f.add_count(Count::Drawn, drawn);
            f.add_count(Count::Fading, fading);
            f.add_count(Count::DissolvingDraws, draws);
            f
        };
        let cost = TransitionCost::of(&[
            frame(100, 40, 0, 0, 2),
            frame(110, 50, 8, 6, 4),
            // Fading, but none of it in view: nothing drawn twice.
            frame(120, 60, 4, 0, 6),
            frame(100, 40, 0, 0, 4),
        ]);
        assert_eq!(
            cost,
            TransitionCost {
                frames: 4,
                fading_frames: 2,
                dissolving_frames: 1,
                resident: (107.5, 120),
                drawn: (47.5, 60),
                fading: (6.0, 8),
                dissolving_draws: (6.0, 6),
                work_fading_ms: 5.0,
                work_resting_ms: 3.0,
            }
        );
        let flight = Flight {
            transition: cubara_render::Transition::Dither,
            swap_fade: cubara_render::DITHER_FADE,
            ..flight()
        };
        let line = cost.line(&flight);
        assert!(line.starts_with("TRANSITION: dither, 400 ms | "), "{line}");
        assert!(line.contains("a fade under way on 2 of 4 frames"), "{line}");
        assert_eq!(TransitionCost::of(&[]), TransitionCost::default());
    }

    #[test]
    fn every_nth_frame_is_a_video_frame() {
        let kept: Vec<u32> = (0..10).filter(|&f| video_frame_selected(f, 3)).collect();
        assert_eq!(kept, [0, 3, 6, 9]);
        assert!((0..5).all(|f| video_frame_selected(f, 1)));
        assert!((0..5).all(|f| video_frame_selected(f, 0)), "0 counts as 1");
        assert_eq!(video_frame_name(7, 1.5), "v00007-t001.500.png");
    }

    #[test]
    fn video_dump_writes_only_the_selected_frames() {
        let dir = std::env::temp_dir().join(format!("cubara-video-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dump = VideoDump::new(&dir, 2);
        let f = Frame {
            width: 2,
            height: 2,
            pixels: vec![200; 16],
        };
        for frame in 0..5 {
            dump.offer(frame, frame as f32 / 60.0, &f);
        }
        assert_eq!(dump.finish(), 3, "frames 0, 2, 4");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3);
        assert_eq!(names[1], "v00001-t000.033.png");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn flight() -> Flight {
        Flight {
            start: [0.0, 100.0, 0.0],
            look: [3.0, 0.0, 4.0],
            speed: 10.0,
            seconds: 5.0,
            fps: 60,
            every: 0.5,
            size: (64, 32),
            quality: FarQuality::High,
            far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
            far_trees: true,
            morph: true,
            transition: cubara_render::Transition::Morph,
            swap_fade: cubara_render::FADE,
            rings: crate::ring_schedule::Rings::GAME,
        }
    }

    /// **A settle draws no frame while the GPU has not finished the last**
    /// ([`Streamed::finish_frame`]). Nothing else holds an offscreen loop
    /// back, and on a software adapter -- CI's Windows runner -- the frames
    /// waiting to be drawn took all the memory there was: #465's jump tests,
    /// the first to settle the game's world in CI, aborted there.
    ///
    /// A settle with no patience is two frames, the loop's one and the last:
    /// the second must find none ahead of it, and the settle must leave
    /// none behind. A frame counts as finished when wgpu says so
    /// (`Queue::on_submitted_work_done`), which it only does while the
    /// device is polled -- so without the wait this fails on any GPU, not
    /// only on a slow one. Needs a GPU; skipped loudly without one.
    #[test]
    fn a_settle_draws_no_frame_before_the_gpu_finished_the_last() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let f = Flight {
            quality: FarQuality::Off,
            ..flight()
        };
        let Some(mut live) = Streamed::new(&f, false) else {
            cubara_render::headless::skip_or_require_gpu(
                "a_settle_draws_no_frame_before_the_gpu_finished_the_last",
            );
            return;
        };
        live.settle_within(&f, f.start, Duration::ZERO);
        let frames = &live.gpu_frames;
        assert_eq!(frames.drawn, 2, "the loop's frame and the last one");
        assert_eq!(
            frames.most_ahead, 0,
            "a frame was drawn with {} before it unfinished",
            frames.most_ahead
        );
        assert_eq!(
            frames.unfinished.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the settle left a frame the GPU has not finished"
        );
    }

    /// **A slow machine shows no land drawn before as nothing** (#454, the
    /// owner on 2026-11-29: "houd in gedachten dat het in principe op elke
    /// pc, en wellicht ook op telefoons moet kunnen draaien. als een traag
    /// proces doorschijnende pixels oplevert, is dat niet goed. er kan
    /// namelijk een pc zijn waarop dat proces te traag gaat"). The gate's
    /// low flight, flown as `--bench flight` flies it -- the start loaded
    /// first, every frame held against the finished frame at its eye -- by a
    /// machine with one mesh worker, one far worker and every job of the
    /// two pools and the search worked out ten times
    /// ([`ThreadBudget::slow_machine`]). FIRST LOAD, land not drawn yet
    /// showing through once, may be what it likes; FLICKER -- land drawn
    /// before showing nothing -- may show only [`SLOW_SKYLINE_PX`] pixels in
    /// a frame.
    ///
    /// Not 0, and not land let go: what is left is the skyline of the old
    /// detail while a swap is late -- 3.5 s at the median on this machine.
    /// A coarser node's peak is lower than a finer one's (its tops are the
    /// mean of what the sky sees of its columns, `docs/PHASE3_ARCHITECTURE.md`
    /// §9.9), so a pixel just under the finished frame's skyline shows sky
    /// until the finer node lands. A ray from each such pixel grazes a ridge
    /// 450 to 1,700 blocks out. Land let go showed far more: 931,256 pixels
    /// in a frame -- half the screen -- when the search's answer dropped
    /// every drawn node it did not reach, and 501 along the skyline when the
    /// far terrain's stand-in was taken down before the next was generated
    /// (§9.13). GPU-backed; minutes.
    /// One of the gate's four flights by name -- `low`, `high`, `down` or
    /// `peak` (toward it) -- as `--bench flight` flies it (`ROADMAP.md`'s
    /// gate item 0, the lead's bench commands). `CUBARA_SWAP_FADE_MS=N`:
    /// the detail swaps slide over N ms instead of the game's
    /// ([`cubara_render::FADE`], 250; 0 swaps at once), for an A/B from one
    /// binary.
    fn gate_flight(name: &str) -> Flight {
        let (start, look, seconds) = match name {
            "low" => ([8.0, 120.0, 8.0], [1.0, -0.15, 0.3], 20.0),
            "high" => ([8.0, 400.0, 8.0], [1.0, -0.35, 0.3], 20.0),
            "down" => ([8.0, 450.0, 8.0], [0.4, -0.8, 0.2], 15.0),
            "peak" => {
                let (start, look) = toward_peak(&cubara_world::WorldGen::new(
                    cubara_world::World::new().seed(),
                ));
                (start, look, 30.0)
            }
            _ => panic!("no gate flight {name:?}: low, high, down or peak"),
        };
        Flight {
            start,
            look,
            speed: FLY_SPEED,
            seconds,
            fps: 60,
            every: 0.25,
            size: (1920, 1080),
            quality: FarQuality::High,
            far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
            far_trees: true,
            morph: true,
            transition: cubara_render::Transition::Morph,
            swap_fade: std::env::var("CUBARA_SWAP_FADE_MS")
                .ok()
                .and_then(|ms| ms.parse().ok())
                .map_or(cubara_render::FADE, Duration::from_millis),
            rings: crate::ring_schedule::Rings::GAME,
        }
    }

    /// **The gate's four flights show no land drawn before as nothing on
    /// this machine** -- FLICKER, a term of gate item 0 that must be 0 --
    /// flown as `--bench flight` flies them, with this machine's budget.
    /// `CUBARA_FLIGHTS=down,high`: only those; `CUBARA_FLIGHT_FRAMES=DIR`:
    /// the hole and flicker dumps written there. GPU-backed; minutes.
    #[test]
    #[ignore = "the gate's four flights, minutes: cargo test --release -p cubara the_gate_flights_show -- --ignored --nocapture"]
    fn the_gate_flights_show_no_land_drawn_before_as_nothing() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let _ = env_logger::builder().is_test(true).try_init();
        let names = std::env::var("CUBARA_FLIGHTS").unwrap_or_else(|_| "low,high,down,peak".into());
        let dumps = std::env::var("CUBARA_FLIGHT_FRAMES")
            .ok()
            .map(std::path::PathBuf::from);
        let threads = crate::threads::ThreadBudget::of_this_machine();
        let mut flickered = Vec::new();
        for name in names.split(',') {
            let Some(report) = fly_with(&gate_flight(name), dumps.as_deref(), None, threads) else {
                cubara_render::headless::skip_or_require_gpu(
                    "the_gate_flights_show_no_land_drawn_before_as_nothing",
                );
                return;
            };
            println!("{name}: {}", report.line());
            if report.flicker_frames().frames > 0 {
                flickered.push(format!("{name}: {}", report.line()));
            }
        }
        assert!(
            flickered.is_empty(),
            "land drawn before shown as nothing: {flickered:#?}"
        );
    }

    /// No ground the generator makes stands above this height, so a ray
    /// rising past it meets none again ([`meets_ground`]). **Chosen, not
    /// derived**: the highest surface `WorldGen::surface_height` can make is
    /// about 258 -- base 24, amplitude 14, uplift 30 and peak 190, its
    /// noises in about [-1, 1] and [0, 1] -- and this is twice that.
    const GROUND_CEILING: f32 = 512.0;

    /// Of the see-through `pixels` of `frame`, drawn from `eye` looking
    /// along `look`, **those through which level 0's ground is met**
    /// ([`meets_ground`]: `gen`'s terrain with its caves carved, trees
    /// aside -- the ground a hole is a hole in -- out to the far terrain's
    /// reach); and, second, the rest: enclosed sky the world has there too,
    /// through an arch or under an overhang (issue #474). Both in order.
    fn through_level_0(
        pixels: &[u32],
        eye: [f32; 3],
        look: [f32; 3],
        frame: &Frame,
        gen: &cubara_world::WorldGen,
    ) -> (Vec<u32>, Vec<u32>) {
        let (w, h) = (frame.width, frame.height);
        pixels.iter().copied().partition(|&i| {
            meets_ground(
                eye,
                pixel_ray(look, w, h, i % w, i / w),
                FAR_VIEW_RADIUS as f32,
                GROUND_CEILING,
                |b| gen.is_solid(b[0], b[1], b[2]),
            )
            .is_some()
        })
    }

    /// Each of `poses` (a name, an eye, a look) loaded from nothing -- no
    /// history, every node and far tile the eye's selection wants, drawn as
    /// the game draws them, cleared to [`NOTHING`] -- and its see-through
    /// pixels ([`see_through_pixels`]: enclosed, of any size): one line per
    /// eye that shows any. With `ground_only`, only the holes in the ground
    /// count ([`holes_in_the_ground`]: a frame that shows any is drawn again
    /// without the trees' instances, and what that frame no longer encloses
    /// is named and left out). Of those, a pixel counts only if level 0's
    /// ground is behind it ([`through_level_0`]): enclosed sky the world
    /// has too -- an arch's window -- is named and left out, by a ray cast,
    /// never by its size (issue #474). `CUBARA_SETTLED_ONLY=TEXT` keeps only
    /// the eyes whose name holds it; `CUBARA_SETTLED_FRAMES=DIR` writes each
    /// frame that shows any there, the pixels ringed. `None` without a GPU.
    fn settled_see_through(
        mut poses: Vec<(String, [f32; 3], [f32; 3])>,
        ground_only: bool,
    ) -> Option<Vec<String>> {
        if let Ok(only) = std::env::var("CUBARA_SETTLED_ONLY") {
            poses.retain(|(name, _, _)| name.contains(&only));
        }
        let dumps = std::env::var("CUBARA_SETTLED_FRAMES")
            .ok()
            .map(std::path::PathBuf::from);
        let mut found = Vec::new();
        for (name, eye, look) in poses {
            let flight = Flight {
                start: eye,
                look,
                ..gate_flight("down")
            };
            let mut settled = Streamed::new(&flight, false)?;
            settled.far.reselect();
            settled.settle(&flight, eye);
            let gen = cubara_world::WorldGen::new(settled.world.seed());
            let frame = settled.renderer.read_frame()?;
            let land = land_of(&frame).iter().filter(|l| **l).count();
            let mut through = see_through_pixels(&frame);
            let width = frame.width;
            if ground_only && !through.is_empty() {
                settled.renderer.set_trees_shown(false);
                // Settled: nothing slides, so any step draws the same.
                let step = Duration::from_secs_f64(1.0 / flight.fps.max(1) as f64);
                settled.frame(&flight, eye, step);
                let bare = settled.renderer.read_frame()?;
                settled.renderer.set_trees_shown(true);
                let (holes, under_trees) = holes_in_the_ground(&through, &bare);
                through = holes;
                let at: Vec<(u32, u32)> = under_trees
                    .iter()
                    .map(|&i| (i % width, i / width))
                    .collect();
                println!(
                    "{name}: {} enclosed only with the trees drawn (a tree's outline, not counted): {:?}",
                    at.len(),
                    &at[..at.len().min(12)]
                );
            }
            if !through.is_empty() {
                let (holes, sky) = through_level_0(&through, eye, look, &frame, &gen);
                through = holes;
                let at: Vec<(u32, u32)> = sky.iter().map(|&i| (i % width, i / width)).collect();
                println!(
                    "{name}: {} enclosed, level 0 sees sky through them too (an arch, an overhang; not counted): {:?}",
                    at.len(),
                    &at[..at.len().min(12)]
                );
            }
            let at: Vec<(u32, u32)> = through.iter().map(|&i| (i % width, i / width)).collect();
            println!(
                "{name}: eye {eye:?}, land on {land} pixels, {} see-through {:?}",
                at.len(),
                &at[..at.len().min(12)]
            );
            if !at.is_empty() {
                if let Some(dir) = &dumps {
                    let _ = std::fs::create_dir_all(dir);
                    let mut marked = frame.clone();
                    mark_pixels(&mut marked, &through);
                    let slug: String = name
                        .chars()
                        .map(|c| match c {
                            '+' => 'p',
                            '-' => 'm',
                            c if c.is_ascii_alphanumeric() => c,
                            _ => '_',
                        })
                        .collect();
                    save(&dir.join(format!("settled-{slug}.png")), &marked);
                }
                found.push(format!(
                    "{name}: {} at {:?}",
                    at.len(),
                    &at[..at.len().min(12)]
                ));
            }
        }
        Some(found)
    }

    /// **The down flight's pit floor shows nothing through it, settled**
    /// (issue #460). The gate's down flight passes eye (137.11, 191.78,
    /// 72.55) at about 12.33 s; main draws a line of single see-through
    /// pixels across a level-1 pit floor 240 blocks out there -- (1902, 925)
    /// to (1906, 929) at 1920 x 1080 -- in the finished frame too, so the
    /// flight's counters, which hold a frame against the finished frame,
    /// never saw it. A wall the morph turned over: its foot, further from
    /// the eye, moved by a larger factor than its top and passed it, and the
    /// arena drops a node's walls by the way they face as built
    /// (`cubara_world::morph::morph_metric`). At the flight's eyes from
    /// 12.32 to 12.41 s, settled from nothing: no see-through pixel. Red
    /// with the morph's vertical part taken at each vertex again (9 pixels
    /// at 12.33 s by #460's rule, land on four sides: the line and four
    /// more; the enclosed rule of #474 counts each of them too). GPU-backed;
    /// under a minute.
    #[test]
    #[ignore = "GPU, settles the down flight's eyes from nothing: cargo test --release -p cubara the_down_flights_pit_floor -- --ignored --nocapture"]
    fn the_down_flights_pit_floor_shows_nothing_through_it_settled() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let _ = env_logger::builder().is_test(true).try_init();
        let down = gate_flight("down");
        let mut poses = vec![(
            "the down flight at 12.33 s".to_string(),
            [137.11, 191.78, 72.55],
            down.look,
        )];
        for t in [12.32f32, 12.35, 12.38, 12.41] {
            poses.push((
                format!("the down flight at {t:.2} s"),
                eye_at(&down, t),
                down.look,
            ));
        }
        let Some(found) = settled_see_through(poses, false) else {
            cubara_render::headless::skip_or_require_gpu(
                "the_down_flights_pit_floor_shows_nothing_through_it_settled",
            );
            return;
        };
        assert!(
            found.is_empty(),
            "the down flight's settled frames show nothing through land: {found:#?}"
        );
    }

    /// `look` turned level: the same way across the ground, pitched neither
    /// up nor down -- how [`settled_frames_show_nothing_through_land`] looks
    /// (issue #461).
    ///
    /// **Under a level look only a hole, or an overhang, can enclose sky.**
    /// Every column of the screen is then a vertical plane through the eye:
    /// the ray through a pixel and the ray through the pixel above it go the
    /// same way across the ground, the upper one higher. Ground that is
    /// solid from below up to its top -- every level's, and the far
    /// terrain's, are -- stops the lower ray wherever it stops the upper
    /// one, so a pixel showing nothing under one showing land is a hole in
    /// what is drawn, or sky under an overhang (a tree's canopy:
    /// [`holes_in_the_ground`] leaves those out). A pitched look tilts the
    /// columns: vertical edges lean across them, and two silhouettes at
    /// different depths can leave a sliver of sky thinner than a pixel
    /// between their edges, with land on all four sides of the one pixel
    /// whose centre it crosses. That is the drawn ground's own outline, not
    /// a hole: nine of the ten pixels the ground eye showed pitched (#461),
    /// each a ray that clears the drawn ground; the tenth was sky under a
    /// canopy.
    fn level(look: [f32; 3]) -> [f32; 3] {
        assert!(
            look[0] != 0.0 || look[2] != 0.0,
            "a look straight up or down has no level form: {look:?}"
        );
        [look[0], 0.0, look[2]]
    }

    /// **A settled frame shows nothing through land** (issues #460, #461,
    /// #474), by [`see_through_pixels`]' rule -- nothing that land encloses,
    /// of any size -- at the gate's three eyes (`bench::GATE_EYES`), four
    /// ways each; and with `CUBARA_SETTLED_EVERY=S`, every `S` seconds along
    /// the gate's four flights (`CUBARA_SETTLED_FLIGHTS=low,down`: only
    /// those). See [`settled_see_through`] for the other switches.
    ///
    /// **It counts holes in the ground, not outlines** (#461). Every look
    /// is level ([`level`]): pitched as `--bench gate` turns them, the
    /// ground eye showed 2 or 3 single pixels a direction just under far
    /// ridges' skylines -- slivers between two leaning edges at different
    /// depths, each a ray that clears the drawn ground, the far terrain and
    /// level 3 closed, no face missing (`docs/PHASE3_ARCHITECTURE.md`
    /// §9.8). And a pixel counts only if the frame drawn without the trees'
    /// instances still encloses it ([`holes_in_the_ground`]): sky under a
    /// canopy is a tree's outline, #433's measure. The pitched check of a
    /// hole the morph opened stays with its own test,
    /// [`the_down_flights_pit_floor_shows_nothing_through_it_settled`].
    /// GPU-backed; about ten seconds an eye.
    #[test]
    #[ignore = "GPU, settles eyes from nothing: cargo test --release -p cubara settled_frames_show -- --ignored --nocapture"]
    fn settled_frames_show_nothing_through_land() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let _ = env_logger::builder().is_test(true).try_init();
        let mut poses: Vec<(String, [f32; 3], [f32; 3])> = Vec::new();
        for gate in crate::bench::GATE_EYES {
            for k in 0..4 {
                let yaw = k as f32 * std::f32::consts::FRAC_PI_2;
                poses.push((
                    format!("{} looking {}", gate.name, ["+x", "+z", "-x", "-z"][k]),
                    gate.eye,
                    // The look `--bench gate` turns, levelled.
                    level([yaw.cos(), -0.25, yaw.sin()]),
                ));
            }
        }
        if let Some(every) = std::env::var("CUBARA_SETTLED_EVERY")
            .ok()
            .and_then(|s| s.parse::<f32>().ok())
        {
            let names = std::env::var("CUBARA_SETTLED_FLIGHTS")
                .unwrap_or_else(|_| "low,high,down,peak".into());
            for name in names.split(',') {
                let f = gate_flight(name);
                let mut t = every;
                while t < f.seconds {
                    poses.push((format!("{name} at {t:.2} s"), eye_at(&f, t), level(f.look)));
                    t += every;
                }
            }
        }
        let Some(found) = settled_see_through(poses, true) else {
            cubara_render::headless::skip_or_require_gpu(
                "settled_frames_show_nothing_through_land",
            );
            return;
        };
        assert!(
            found.is_empty(),
            "settled frames show nothing through land: {found:#?}"
        );
    }

    /// The most pixels of one frame the slow machine's flight may show as
    /// flicker ([`a_slow_machine_shows_no_land_drawn_before_as_nothing`]):
    /// the old detail's skyline while a swap is late. **Chosen, not
    /// derived**: 14 and 16 measured on the M3 (#454), doubled for room --
    /// still a fifteenth of the least land let go showed.
    const SLOW_SKYLINE_PX: u32 = 32;

    #[test]
    #[ignore = "a slow machine flies the gate's low flight, minutes: cargo test --release -p cubara a_slow_machine_shows -- --ignored --nocapture"]
    fn a_slow_machine_shows_no_land_drawn_before_as_nothing() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let _ = env_logger::builder().is_test(true).try_init();
        // `CUBARA_SLOW_FLIGHT=high|down|peak`: another of the gate's four
        // flights (the low one by default).
        let name = std::env::var("CUBARA_SLOW_FLIGHT").unwrap_or_else(|_| "low".into());
        let mut flight = gate_flight(&name);
        // `CUBARA_SLOW_TRANSITION=dither`: the same flight as `--transition
        // dither` flies it (issue #492's A/B on a slow machine); and
        // `CUBARA_SLOW_MORPH=off`: as `--no-morph` does. The cover pass
        // stands a late node over what replaces it under either (#423).
        match std::env::var("CUBARA_SLOW_TRANSITION").as_deref() {
            Ok("dither") => {
                flight.transition = cubara_render::Transition::Dither;
                flight.swap_fade = cubara_render::DITHER_FADE;
            }
            Ok("morph") | Err(_) => {}
            Ok(other) => panic!("no transition {other:?}: morph or dither"),
        }
        if std::env::var("CUBARA_SLOW_MORPH").as_deref() == Ok("off") {
            flight.morph = false;
        }
        let slow = std::env::var("CUBARA_SLOW")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
        let threads = crate::threads::ThreadBudget::slow_machine(slow);
        // `CUBARA_SLOW_FRAMES=DIR`: the flight's hole and flicker dumps
        // written there, to look at what showed through.
        let dumps = std::env::var("CUBARA_SLOW_FRAMES")
            .ok()
            .map(std::path::PathBuf::from);
        let Some(report) = fly_with(&flight, dumps.as_deref(), None, threads) else {
            cubara_render::headless::skip_or_require_gpu(
                "a_slow_machine_shows_no_land_drawn_before_as_nothing",
            );
            return;
        };
        println!(
            "SLOW x{slow} ({:?}, morph {}): {}",
            flight.transition,
            flight.morph,
            report.line()
        );
        println!("SLOW x{slow}: {}", report.worst_frames_line());
        let flicker = report.flicker_frames();
        assert!(
            flicker.worst <= SLOW_SKYLINE_PX,
            "a slow machine (x{slow}) showed land drawn before as nothing: {}",
            report.line()
        );
    }

    #[test]
    fn the_eye_moves_along_the_look_at_the_speed() {
        let f = flight();
        assert_eq!(eye_at(&f, 0.0), [0.0, 100.0, 0.0]);
        let e = eye_at(&f, 2.0);
        assert!(
            (e[0] - 12.0).abs() < 1e-4 && (e[2] - 16.0).abs() < 1e-4,
            "{e:?}"
        );
        assert_eq!(e[1], 100.0);
    }

    fn frame(pixels: Vec<u8>) -> Frame {
        Frame {
            width: (pixels.len() / 4) as u32,
            height: 1,
            pixels,
        }
    }

    #[test]
    fn a_pixel_counts_as_loading_only_when_far_off() {
        let settled = frame(vec![100, 100, 100, 255, 100, 100, 100, 255]);
        let near = frame(vec![120, 100, 100, 255, 100, 100, 100, 255]);
        let hole = frame(vec![200, 100, 100, 255, 100, 100, 100, 255]);
        assert_eq!(loading_fraction(&near, &settled), 0.0);
        assert_eq!(loading_fraction(&hole, &settled), 0.5);
    }

    #[test]
    fn the_report_counts_the_frames_over_a_share() {
        let sample = |loading| Sample {
            frame: 0,
            t: 0.0,
            eye: [0.0; 3],
            loading,
            stale: 0.0,
            stale_late: 0.0,
            stale_loading: 0.0,
            flicker: 0.0,
        };
        let r = FlightReport {
            samples: vec![sample(0.0), sample(0.02), sample(0.005), sample(0.1)],
            work_times: vec![0.002; 10],
            frame_work: Vec::new(),
            holes: Vec::new(),
            holes_late: Vec::new(),
            candidates: Vec::new(),
            checked_every: 1,
            pixels: 4,
            pops: Vec::new(),
            swap_lags: SwapLagStats::default(),
            world_clones: WorldClones::default(),
            arena_overflows: ArenaOverflows::default(),
        };
        assert_eq!(r.frames_over(0.01), 0.5);
        assert!((r.mean() - 0.03125).abs() < 1e-12);
        assert_eq!(r.worst().unwrap().loading, 0.1);
    }

    /// Land all round, nothing for a few frames, land again: a hole, counted
    /// in every frame it showed. A pixel on a skyline, one on the screen's
    /// border, and a gap longer than half a second are not.
    #[test]
    fn a_hole_is_land_all_round_then_briefly_nothing_then_land() {
        // 5 x 3 pixels. Index 6 is inside land: a 3-frame hole (frames 1..=3).
        // Index 7 sits under 2, which is sky throughout: a skyline pixel doing
        // the same is not a hole. Index 3, on the top border, neither.
        // Index 8 shows nothing for 32 frames: too long to be a hole.
        let (n, l) = (true, false);
        let base = |f: usize| {
            let mut px = [l; 15];
            px[2] = n;
            if (1..=3).contains(&f) {
                px[6] = n;
                px[7] = n;
                px[3] = n;
            }
            if (1..=32).contains(&f) {
                px[8] = n;
            }
            px
        };
        let frames: Vec<[bool; 15]> = (0..=33).map(base).collect();
        let mut t = HoleTracker::new(5, 15);
        let mut newly = Vec::new();
        for f in &frames {
            newly.push(t.push(f.iter().copied()));
        }
        let mut want = vec![0u32; frames.len()];
        for w in &mut want[1..=3] {
            *w = 1;
        }
        assert_eq!(t.counts(), want);
        assert_eq!(t.candidates[2], vec![6], "the candidate is pixel 6");
        // The run closed on frame 4, which is when frames 1..=3 became
        // candidate frames -- all three at once, in order, no other frame.
        let mut want_newly = vec![Vec::new(); frames.len()];
        want_newly[4] = vec![1, 2, 3];
        assert_eq!(newly, want_newly);
    }

    /// A stale pixel is nothing in the live frame where the finished frame has
    /// land on the pixel and on all four sides; a skyline pixel drawn
    /// differently is not one, and neither is sky in both.
    #[test]
    fn a_stale_pixel_is_nothing_inside_the_finished_frames_land() {
        let (nothing, land) = ([255u8, 0, 255, 255], [90u8, 120, 60, 255]);
        let image = |px: [[u8; 4]; 9]| Frame {
            width: 3,
            height: 3,
            pixels: px.concat(),
        };
        let done = image([land; 9]);
        let mut live = [land; 9];
        live[4] = nothing;
        assert_eq!(stale_pixels(&image(live), &done), vec![4]);
        // The same pixel, but the finished frame has sky above it.
        let mut skyline = [land; 9];
        skyline[1] = nothing;
        assert_eq!(
            stale_pixels(&image(live), &image(skyline)),
            Vec::<u32>::new()
        );
        // Sky in both.
        assert!(stale_pixels(&image([nothing; 9]), &image([nothing; 9])).is_empty());
    }

    const NOTHING_PX: [u8; 4] = [255, 0, 255, 255];
    const LAND_PX: [u8; 4] = [90, 120, 60, 255];

    /// A `width` x `height` frame from a map of rows: `#` land, `.` nothing.
    fn picture(rows: &[&str]) -> Frame {
        let width = rows[0].len() as u32;
        let pixels = rows
            .iter()
            .flat_map(|r| r.bytes())
            .flat_map(|c| if c == b'#' { LAND_PX } else { NOTHING_PX })
            .collect();
        Frame {
            width,
            height: rows.len() as u32,
            pixels,
        }
    }

    /// #380 decision 7/D's two diagnostics: a 2x2 flip (land<->nothing) is
    /// one for both `changed_pixels` and `land_nothing_flips`, and
    /// contributes nothing to `land_to_land_share` (it is not land in both
    /// frames). A land-to-land luminance change over the tolerance is a
    /// `changed_pixels` hit with no flip, and it is the whole share.
    #[test]
    fn land_nothing_flips_and_land_to_land_share_split_the_two_kinds_of_change() {
        let before = picture(&["##", "##"]);
        let mut after = before.clone();
        after.pixels[0] = NOTHING_PX[0];
        after.pixels[1] = NOTHING_PX[1];
        after.pixels[2] = NOTHING_PX[2];
        after.pixels[3] = NOTHING_PX[3];
        let b = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };
        assert_eq!(changed_pixels(&before, &after, &[b], POP_TOLERANCE), 1);
        assert_eq!(land_nothing_flips(&before, &after, &[b]), 1);
        assert_eq!(
            land_to_land_share(&before, &after, &[b], POP_TOLERANCE),
            0.0
        );

        // A second pixel shaded past the tolerance (green dominates
        // luminance, weight 0.587: +50 moves it well past POP_TOLERANCE's
        // 12), still land in both.
        let mut shaded = before.clone();
        shaded.pixels[5] = LAND_PX[1] + 50;
        assert_eq!(changed_pixels(&before, &shaded, &[b], POP_TOLERANCE), 1);
        assert_eq!(land_nothing_flips(&before, &shaded, &[b]), 0);
        assert_eq!(
            land_to_land_share(&before, &shaded, &[b], POP_TOLERANCE),
            1.0
        );

        // Nothing changed: the share is 0.0, not a division by zero.
        assert_eq!(
            land_to_land_share(&before, &before, &[b], POP_TOLERANCE),
            0.0
        );
    }

    /// `land_to_land_share` only looks inside its boxes: a flip at (0,0)
    /// (inside the top-row-only box) and a land-to-land shade at (0,1)
    /// (outside it) must not be mixed. If the box were ignored, the
    /// outside land-to-land pixel would join the count and the share would
    /// read 0.5 instead of 0.0.
    #[test]
    fn land_to_land_share_counts_only_pixels_inside_the_box() {
        let before = picture(&["##", "##"]);
        let mut after = before.clone();
        after.pixels[0] = NOTHING_PX[0];
        after.pixels[1] = NOTHING_PX[1];
        after.pixels[2] = NOTHING_PX[2];
        after.pixels[3] = NOTHING_PX[3]; // (0,0): a flip.
        after.pixels[9] = LAND_PX[1] + 50; // (0,1): land-to-land, outside the box.
        let top_row_only = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        };
        assert_eq!(land_nothing_flips(&before, &after, &[top_row_only]), 1);
        assert_eq!(
            land_to_land_share(&before, &after, &[top_row_only], POP_TOLERANCE),
            0.0,
            "the outside land-to-land pixel must not inflate the share"
        );
    }

    /// `land_to_land_share`'s luminance test is strictly `>` the tolerance,
    /// not `>=`: a red-channel change chosen so the two frames' luminance
    /// differs by exactly [`POP_TOLERANCE`] (12) must not count as changed.
    #[test]
    fn land_to_land_share_tolerance_is_strictly_greater_than() {
        let before = picture(&["#"]);
        let mut at_tolerance = before.clone();
        at_tolerance.pixels[0] = LAND_PX[0] + 40; // luminance +12, exactly.
        let whole = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };
        assert_eq!(
            luminance(&at_tolerance.pixels).abs_diff(luminance(&before.pixels)),
            POP_TOLERANCE,
            "fixture check: the luminance delta must land exactly on the tolerance"
        );
        assert_eq!(
            changed_pixels(&before, &at_tolerance, &[whole], POP_TOLERANCE),
            0,
            "exactly at the tolerance is not over it"
        );
        assert_eq!(
            land_to_land_share(&before, &at_tolerance, &[whole], POP_TOLERANCE),
            0.0,
            "nothing changed, so the share is 0.0"
        );
    }

    /// `aspect_of` divides width by height, floored to 1 -- not the other
    /// way round, and a zero height does not divide by zero.
    #[test]
    fn aspect_of_divides_width_by_height_floored_to_one() {
        assert_eq!(aspect_of((1920, 1080)), 1920.0 / 1080.0);
        assert_eq!(aspect_of((64, 32)), 2.0);
        assert_eq!(aspect_of((10, 0)), 10.0, "a zero height floors to 1");
    }

    /// `timed_out` is strictly greater-than, not always true and not
    /// always false: under the timeout is not timed out, over it is, and
    /// exactly at it (the boundary a `>=` flip would also move) is not.
    #[test]
    fn timed_out_is_strictly_past_the_limit() {
        let limit = Duration::from_secs(60);
        assert!(!timed_out(Duration::from_secs(59), limit));
        assert!(!timed_out(limit, limit));
        assert!(timed_out(Duration::from_secs(61), limit));
    }

    /// `fold_pop_pair`'s three maxima are independent, and the kept
    /// `land_to_land_share_at_max` is the one from the pair that set
    /// `max_changed_pixels`, not the share's own maximum: the third fold
    /// (`changed = 3`) is not a new changed-maximum, so its `share_if_max`
    /// (0.0) must not overwrite the second fold's 0.9, even though its own
    /// `flips`/`silhouette` do push their running maxima further.
    #[test]
    fn fold_pop_pair_tracks_each_maximum_independently_and_pins_the_share_to_the_max_pair() {
        let phase = |n| SlidePhase {
            arrived: n,
            ..SlidePhase::default()
        };
        let mut run = SwapPopRun::default();
        fold_pop_pair(&mut run, 5, 2, 1, (0.1, phase(1)));
        fold_pop_pair(&mut run, 10, 1, 9, (0.9, phase(2)));
        fold_pop_pair(&mut run, 3, 7, 0, (0.0, phase(3)));
        assert_eq!(run.max_changed_pixels, 10);
        assert_eq!(run.land_to_land_share_at_max, 0.9);
        assert_eq!(
            run.phase_at_max,
            phase(2),
            "the max pair's phase, as its share"
        );
        assert_eq!(run.max_land_nothing_flips, 7);
        assert_eq!(run.max_silhouette_shift, 9);
    }

    /// **#380's pop measure** (decision 7/D, amendment D): the camera fixed
    /// at the low flight's start, the streaming eye moved 16 blocks in x
    /// eight times, every frame a fixed 1/60 s on; `changed_pixels` at
    /// [`POP_TOLERANCE`] inside the union of the screen boxes of every node
    /// that left the arena during the step, in either arm; the maximum over
    /// every frame of the eight steps. Three runs of each arm, the slide on
    /// ([`cubara_render::FADE`]) and off (as before R6), alternating, from
    /// this one binary. Pass: the median fade-on maximum times 4 at most the
    /// median fade-off one. Printed beside it, never deciding: land/nothing
    /// flips, the silhouette's shift, the land-to-land share of the maximum
    /// frame and where that frame stands in the slides, the two counts over
    /// the frames where a held node is drawn beside its replacements (the
    /// hold at full height against the coexistence without the slide; the
    /// lead's amendment of 2026-12-01), how many steps end on the same
    /// frame, byte for byte, in both arms -- and (amendment H) each step's
    /// maximum and total, how many steps the slide makes worse, and the
    /// fade-off maxima's spread over the runs. The pass is the base arm's;
    /// `CUBARA_POP_MORPH_EYE=stream` or `CUBARA_POP_ARM=aligned|late` runs
    /// the arms printed beside it ([`PopArm`]). 1920x1080; minutes in
    /// release. `CUBARA_POP_RUNS`: fewer runs. `None` without a GPU: skip
    /// loudly rather than fail.
    #[test]
    #[ignore = "a measurement, minutes: cargo test --release -p cubara print_swap_pop -- --ignored --nocapture"]
    fn print_swap_pop() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let _ = env_logger::builder().is_test(true).try_init();
        let flight = Flight {
            start: [8.0, 120.0, 8.0],
            look: [1.0, -0.15, 0.3],
            speed: FLY_SPEED,
            seconds: 20.0,
            fps: 60,
            every: 1.0,
            size: (1920, 1080),
            quality: FarQuality::High,
            far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
            far_trees: true,
            morph: true,
            transition: cubara_render::Transition::Morph,
            swap_fade: cubara_render::FADE,
            rings: crate::ring_schedule::Rings::GAME,
        };
        let off = Flight {
            transition: cubara_render::Transition::Morph,
            swap_fade: Duration::ZERO,
            ..flight
        };
        let runs: usize = std::env::var("CUBARA_POP_RUNS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(3);
        let arm = PopArm::from_env();
        let (mut on_runs, mut off_runs) = (Vec::new(), Vec::new());
        println!(
            "\n#380 pop measure, 1920x1080, the low flight's eye and look, 1/60 s a frame, \
             fade {} ms against 0; arm {arm:?}{}:",
            cubara_render::FADE.as_millis(),
            if arm == PopArm::Base {
                " (deciding)"
            } else {
                " (printed beside the base arm, never deciding)"
            }
        );
        for run in 1..=runs {
            let (Some(a), Some(b)) = (swap_pop_arm(&flight, arm), swap_pop_arm(&off, arm)) else {
                cubara_render::headless::skip_or_require_gpu("print_swap_pop");
                return;
            };
            let unions: Vec<Vec<ScreenBox>> = a
                .iter()
                .zip(&b)
                .map(|(x, y)| x.boxes.iter().chain(&y.boxes).copied().collect())
                .collect();
            let same_end = a.iter().zip(&b).filter(|(x, y)| x.last == y.last).count();
            for (fade, steps) in [("on ", &a), ("off", &b)] {
                let r = swap_pop_measure(steps, &unions, flight.size);
                let frames: usize = steps.iter().map(|s| s.maps.len()).sum();
                println!(
                    "  run {run} fade {fade}: changed_pixels max = {}, land<->nothing flips max = {}, \
                     silhouette_shift max = {}, land->land share at the max = {:.3}; \
                     while a held node is drawn beside its replacements: changed max = {}, flips \
                     max = {}; {frames} frames; the max frame: {}",
                    r.max_changed_pixels,
                    r.max_land_nothing_flips,
                    r.max_silhouette_shift,
                    r.land_to_land_share_at_max,
                    r.max_changed_coexisting,
                    r.max_flips_coexisting,
                    r.phase_at_max,
                );
                for line in swap_pop_step_lines(
                    &format!("run {run} fade {fade}"),
                    steps,
                    &r,
                    &unions,
                    flight.size,
                ) {
                    println!("{line}");
                }
                if fade == "on " {
                    on_runs.push(r);
                } else {
                    off_runs.push(r);
                }
            }
            let (on, off) = (&on_runs[run - 1].steps, &off_runs[run - 1].steps);
            let max = |s: &[StepPop]| s.iter().map(|p| p.max).collect::<Vec<_>>();
            let total = |s: &[StepPop]| s.iter().map(|p| p.total).collect::<Vec<_>>();
            println!(
                "  run {run}: {same_end} of {SWAP_POP_STEPS} steps end on the same frame in both arms; \
                 the slide makes {} steps worse by the maximum, {} by the total",
                steps_worse(&max(on), &max(off)),
                steps_worse(&total(on), &total(off)),
            );
        }
        for line in swap_pop_step_summary(&on_runs, &off_runs) {
            println!("{line}");
        }
        let on_max: Vec<u32> = on_runs.iter().map(|r| r.max_changed_pixels).collect();
        let off_max: Vec<u32> = off_runs.iter().map(|r| r.max_changed_pixels).collect();
        println!(
            "  the denominator over the runs: fade-off maxima {off_max:?}, from {} to {}",
            off_max.iter().min().copied().unwrap_or(0),
            off_max.iter().max().copied().unwrap_or(0),
        );
        println!(
            "  median fade-on max {} x 4 <= median fade-off max {}: {}",
            median(on_max.clone()),
            median(off_max.clone()),
            if pop_passes(&on_max, &off_max) {
                "PASS"
            } else {
                "NOT MET"
            }
        );
    }

    #[test]
    fn the_pop_measure_passes_on_the_medians_times_four() {
        assert_eq!(median(vec![9, 1, 5]), 5);
        assert!(pop_passes(&[100, 1, 2500], &[400, 9000, 300]));
        assert!(!pop_passes(&[101, 1, 2500], &[400, 9000, 300]));
        assert!(
            pop_passes(&[0, 0, 0], &[0, 0, 0]),
            "nothing changed in either"
        );
    }

    /// The pop measure counts each arm inside the union it is handed, and
    /// the window of coexistence only where a pair says it is in it.
    #[test]
    fn the_pop_measure_counts_inside_the_union_it_is_given() {
        let size = (4u32, 2u32);
        let frame = |px: [[u8; 4]; 8]| Frame {
            width: 4,
            height: 2,
            pixels: px.concat(),
        };
        let land = [100u8, 100, 100, 255];
        let bright = [200u8, 200, 200, 255];
        let a = frame([land; 8]);
        let mut b_px = [land; 8];
        b_px[0] = bright; // inside the left box
        b_px[3] = NOTHING_PX; // outside it, a flip
        let b = frame(b_px);
        let step = StepTrace {
            pairs: vec![PairChange::of(&a, &b, true, SlidePhase::default())],
            maps: vec![NothingMap::of(&a), NothingMap::of(&b)],
            boxes: Vec::new(),
            last: 0,
            left: Vec::new(),
        };
        let left = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };
        let r = swap_pop_measure(std::slice::from_ref(&step), &[vec![left]], size);
        assert_eq!((r.max_changed_pixels, r.max_land_nothing_flips), (1, 0));
        assert_eq!(r.land_to_land_share_at_max, 1.0);
        assert_eq!((r.max_changed_coexisting, r.max_flips_coexisting), (1, 0));
        let whole = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 2,
        };
        let r = swap_pop_measure(std::slice::from_ref(&step), &[vec![whole]], size);
        assert_eq!((r.max_changed_pixels, r.max_land_nothing_flips), (2, 1));
        assert_eq!(r.land_to_land_share_at_max, 0.5);
        let apart = StepTrace {
            pairs: vec![PairChange::of(&a, &b, false, SlidePhase::default())],
            ..step
        };
        let r = swap_pop_measure(&[apart], &[vec![whole]], size);
        assert_eq!((r.max_changed_coexisting, r.max_flips_coexisting), (0, 0));
    }

    /// Each step's maximum is its largest pair inside its own union -- the
    /// first of equals -- and its total the sum over all its pairs; the
    /// run's maximum frame keeps the slide phase of the pair that made it;
    /// a step with no pair has neither (#380 amendment H).
    #[test]
    fn the_pop_measure_keeps_each_steps_maximum_and_total() {
        let size = (4u32, 1u32);
        let frame = |n: usize| Frame {
            width: 4,
            height: 1,
            pixels: (0..4)
                .flat_map(|i| {
                    let v = if i < n { 200u8 } else { 100 };
                    [v, v, v, 255]
                })
                .collect(),
        };
        let phase = |n| SlidePhase {
            rises_ended: n,
            ..SlidePhase::default()
        };
        // Frames 0 to 3 light 0, 3, 1 and 4 pixels: the pairs change 3, 2
        // and 3 of them.
        let frames = [frame(0), frame(3), frame(1), frame(4)];
        let step = StepTrace {
            pairs: (0..3)
                .map(|i| PairChange::of(&frames[i], &frames[i + 1], false, phase(i as u32)))
                .collect(),
            maps: frames.iter().map(NothingMap::of).collect(),
            ..StepTrace::default()
        };
        let whole = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 1,
        };
        let empty = StepTrace {
            maps: vec![NothingMap::of(&frames[0])],
            ..StepTrace::default()
        };
        let r = swap_pop_measure(&[step, empty], &[vec![whole], vec![whole]], size);
        assert_eq!(
            r.steps,
            [
                StepPop {
                    max: 3,
                    at: Some(0),
                    total: 8
                },
                StepPop::default()
            ]
        );
        // The last of equal maxima sets the run's (`fold_pop_pair`'s `>=`).
        assert_eq!((r.max_changed_pixels, r.phase_at_max), (3, phase(2)));
    }

    /// The per-step report says of a step's largest pair how many pixels
    /// changed, which pair of how many it was, where its pixels lie among
    /// the boxes of the nodes that left -- by class, a pixel in two boxes
    /// of one class counted once, a pixel in none counted apart -- the
    /// step's total and where the frame stands in the slides; and of a
    /// step with no pair, only who left.
    #[test]
    fn the_pop_measures_step_report_places_its_largest_change() {
        let size = (4u32, 1u32);
        let frame = |lit: [bool; 4]| Frame {
            width: 4,
            height: 1,
            pixels: lit
                .iter()
                .flat_map(|&l| {
                    let v = if l { 200u8 } else { 100 };
                    [v, v, v, 255]
                })
                .collect(),
        };
        let frames = [
            frame([false; 4]),
            frame([true, false, false, false]),
            frame([false, true, true, true]),
        ];
        let phase = SlidePhase {
            holds_ended: 2,
            ..SlidePhase::default()
        };
        let node = |level, dist, x0, x1| LeftNode {
            level,
            width: (16u32 << level) as f32,
            dist,
            screen: Some(ScreenBox {
                x0,
                y0: 0,
                x1,
                y1: 1,
            }),
        };
        let step = StepTrace {
            pairs: vec![
                PairChange::of(&frames[0], &frames[1], false, SlidePhase::default()),
                PairChange::of(&frames[1], &frames[2], true, phase),
            ],
            maps: frames.iter().map(NothingMap::of).collect(),
            // Pixel 0 in a level-0 box, pixels 1 and 2 in two level-1 boxes
            // short of their band (one class), pixel 3 in no box.
            left: vec![
                node(0, 100.0, 0, 1),
                node(1, 150.0, 1, 3),
                node(1, 170.0, 2, 3),
            ],
            ..StepTrace::default()
        };
        let quiet = StepTrace {
            maps: vec![NothingMap::of(&frames[0])],
            left: vec![node(3, 600.0, 0, 4)],
            ..StepTrace::default()
        };
        let whole = vec![ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 1,
        }];
        let steps = [step, quiet];
        let unions = [whole.clone(), whole];
        let run = swap_pop_measure(&steps, &unions, size);
        let lines = swap_pop_step_lines("arm", &steps, &run, &unions, size);
        assert_eq!(
            lines,
            [
                "    arm step 1: max 4 px at pair 1 of 2 (coexisting), flips 0, land-land 4, \
                 box (x0, y0, x1, y1) Some((0, 0, 3, 0)); its px inside boxes of: L0 1, \
                 L1 short of its band 2 (in none: 1); left: L0 x1 d 100-100, \
                 L1 short of its band x2 d 150-170; total 5 px; the max frame: arrived 0, \
                 rises ended 0, holds ended 2, left 0",
                "    arm step 2: no frame pair; left: L3 x1 d 600-600",
            ]
        );
    }

    /// The summary over the runs takes each step's median maximum and
    /// median total, with the slide and without, and counts the steps the
    /// slide makes worse by each -- what the per-step table of #380's
    /// amendment H is read from.
    #[test]
    fn the_pop_measures_summary_is_each_steps_median() {
        let run = |steps: &[(u32, u64)]| SwapPopRun {
            steps: steps
                .iter()
                .map(|&(max, total)| StepPop {
                    max,
                    at: Some(0),
                    total,
                })
                .collect(),
            ..SwapPopRun::default()
        };
        let on = [
            run(&[(5, 50), (1, 10)]),
            run(&[(9, 90), (3, 30)]),
            run(&[(7, 70), (2, 20)]),
        ];
        let off = [
            run(&[(6, 40), (4, 40)]),
            run(&[(6, 60), (4, 40)]),
            run(&[(8, 80), (4, 40)]),
        ];
        assert_eq!(
            swap_pop_step_summary(&on, &off),
            [
                "  per step, the medians of the runs: maximum on / off, total on / off",
                "    step 1: max 7 / 6, total 70 / 60",
                "    step 2: max 2 / 4, total 20 / 40",
                "  steps the slide makes worse (medians): by the maximum 1 of 2, by the total 1 of 2",
            ]
        );
    }

    /// The slide makes a step worse when its value is over the one without
    /// it -- not when they are equal -- step by step.
    #[test]
    fn a_step_is_worse_only_when_the_slide_changes_more() {
        assert_eq!(steps_worse(&[5u32, 3, 9, 0], &[4u32, 3, 10, 0]), 1);
        assert_eq!(steps_worse(&[1u64, 2], &[1u64, 2]), 0);
        assert_eq!(steps_worse(&[7u64, 8], &[1u64, 2]), 2);
    }

    /// The arms are named by `CUBARA_POP_MORPH_EYE=stream` (the commands
    /// of #380's design) or `CUBARA_POP_ARM`; neither is the base arm, and
    /// two different arms at once, or a name it does not know, is refused.
    #[test]
    fn the_pop_arm_is_the_one_named() {
        assert_eq!(PopArm::named(None, None), Ok(PopArm::Base));
        assert_eq!(PopArm::named(Some("stream"), None), Ok(PopArm::Aligned));
        assert_eq!(PopArm::named(None, Some("aligned")), Ok(PopArm::Aligned));
        assert_eq!(PopArm::named(None, Some("late")), Ok(PopArm::Late));
        assert_eq!(PopArm::named(None, Some("base")), Ok(PopArm::Base));
        assert_eq!(
            PopArm::named(Some("stream"), Some("aligned")),
            Ok(PopArm::Aligned)
        );
        assert!(PopArm::named(Some("stream"), Some("late")).is_err());
        assert!(PopArm::named(Some("camera"), None).is_err());
        assert!(PopArm::named(None, Some("early")).is_err());
    }

    /// A frame's slide phase is the renderer's counts of it, each in its
    /// own place.
    #[test]
    fn a_frames_slide_phase_is_the_renderers_counts() {
        let work = cubara_render::RenderWork {
            uploaded_nodes: 1,
            rises_ended: 2,
            holds_ended: 3,
            dropped_nodes: 4,
            ..cubara_render::RenderWork::default()
        };
        assert_eq!(
            SlidePhase::of(&work),
            SlidePhase {
                arrived: 1,
                rises_ended: 2,
                holds_ended: 3,
                left: 4
            }
        );
        assert_eq!(
            SlidePhase::of(&work).to_string(),
            "arrived 1, rises ended 2, holds ended 3, left 4"
        );
    }

    /// Feed `frames` to a tracker, return it.
    fn track(frames: &[Frame]) -> HoleTracker {
        let first = &frames[0];
        let mut t = HoleTracker::new(first.width as usize, first.pixels.len() / 4);
        for f in frames {
            t.push(f.pixels.as_chunks::<4>().0.iter().map(|p| shows_nothing(p)));
        }
        t
    }

    /// Issue #384 done-when (a): a ridge against the sky drops two pixels at
    /// frame 1 and stays there. The row that was its top had land above it
    /// in frame 0 (the row above it was also ridge), so the tracker's
    /// previous-frame rule makes those pixels candidates when the ridge rises
    /// again at frame 3. The finished frame at frame 1's eye shows sky there:
    /// the silhouette moved, nothing is missing. Today's tracker counted
    /// this as a hole; confirmed against the finished frame it is 0.
    #[test]
    fn a_ridge_dropping_two_pixels_is_not_a_hole_when_the_finished_frame_shows_sky() {
        let tall = picture(&[".....", ".###.", ".###.", "#####", "#####"]);
        let dropped = picture(&[".....", ".....", ".....", "#####", "#####"]);
        let t = track(&[tall.clone(), dropped.clone(), dropped.clone(), tall]);
        let candidates = &t.candidates[1];
        assert_eq!(
            candidates,
            &vec![12],
            "the tracker's candidate rule itself changed: pixel (2,2) had land on \
             all four sides in frame 0 and went to nothing in frame 1"
        );
        // The finished frame at frame 1's eye is the dropped ridge: sky at
        // the candidate. Not a hole.
        assert_eq!(confirm_holes(candidates, &dropped), Vec::<u32>::new());
        assert_eq!(t.counts()[1], 1, "a candidate, for the record");
    }

    /// Issue #384 done-when (b): a node inside land missing for one frame,
    /// which the finished frame covers with land: one hole, by the tracker's
    /// candidate rule and by the finished frame alike.
    #[test]
    fn a_missing_node_inside_land_the_finished_frame_covers_is_one_hole() {
        let full = picture(&["#####", "#####", "#####", "#####", "#####"]);
        let missing = picture(&["#####", "#####", "##.##", "#####", "#####"]);
        let t = track(&[full.clone(), missing, full.clone()]);
        assert_eq!(t.candidates[1], vec![12]);
        assert_eq!(confirm_holes(&t.candidates[1], &full), vec![12]);
        assert_eq!(t.counts(), vec![0, 1, 0]);
    }

    /// `inside_land` is land on the pixel and on each of its four sides, and
    /// never a pixel on the screen's border, whose side is off screen -- not
    /// the first pixel of the next row, which is not its right-hand
    /// neighbour. Every condition in it changes the answer for one of these
    /// pixels (found by `check-tests-can-fail.sh`: the right border's bound
    /// survived).
    #[test]
    fn inside_land_is_land_on_the_pixel_and_its_four_sides_off_the_border() {
        let inside = |land: &[bool], width: usize| -> Vec<usize> {
            (0..land.len())
                .filter(|&i| inside_land(land, width, i))
                .collect()
        };
        // 4 x 3, all land: only the two pixels off every border.
        assert_eq!(inside(&[true; 12], 4), vec![5, 6]);
        // 5 x 5, all land but the middle: the middle is not inside, nor is
        // any pixel it is a side of; the four corners of the middle 3 x 3 are.
        let mut land = [true; 25];
        land[12] = false;
        assert_eq!(inside(&land, 5), vec![6, 8, 16, 18]);
    }

    /// Where `frame` shows see-through pixels ([`see_through_pixels`]), as
    /// `(x, y)`.
    fn see_through_at(frame: &Frame) -> Vec<(u32, u32)> {
        let width = frame.width;
        see_through_pixels(frame)
            .iter()
            .map(|&i| (i % width, i / width))
            .collect()
    }

    /// **A see-through pixel shows nothing and land encloses it** (issues
    /// #460, #474). The cases of #460's rule, land on all four sides, still
    /// hold: a line of single pixels across land, one a pixel apart
    /// diagonally, is three of them; a pixel on the border and land itself
    /// are none. And the case that rule could not see is no longer none: a
    /// gap two wide, land all round it, is two.
    #[test]
    fn a_see_through_pixel_shows_nothing_with_land_all_round_it() {
        let frame = picture(&[
            "#.######", // on the border: none
            "##.#####", // (2,1): land on four sides
            "###.####", // (3,2)
            "####.###", // (4,3)
            "#####..#", // a gap two wide: (5,4) and (6,4), since #474
            "########",
        ]);
        assert_eq!(
            see_through_at(&frame),
            vec![(2, 1), (3, 2), (4, 3), (5, 4), (6, 4)]
        );
        assert!(see_through_pixels(&picture(&["###", "###", "###"])).is_empty());
    }

    /// **A hole of any size or shape is seen** (issue #474): a crack three
    /// pixels long, a slit two tall, a 2 x 2 hole, a missing patch 6 x 3 and
    /// a ring of nothing round an island of land -- with land all round each,
    /// every pixel of it counts. Each is a hole #460's rule read as 0: none
    /// of their pixels has land on all four sides.
    #[test]
    fn a_hole_of_any_size_or_shape_is_seen() {
        let shapes: [(&str, &[&str], usize); 5] = [
            ("a crack 3 x 1", &["#####", "#...#", "#####"], 3),
            ("a slit 1 x 2", &["###", "#.#", "#.#", "###"], 2),
            ("2 x 2", &["####", "#..#", "#..#", "####"], 4),
            (
                "a missing patch 6 x 3",
                &["########", "#......#", "#......#", "#......#", "########"],
                18,
            ),
            (
                "a ring round an island",
                &["#####", "#...#", "#.#.#", "#...#", "#####"],
                8,
            ),
        ];
        let mut missed = Vec::new();
        for (name, rows, area) in shapes {
            let frame = picture(rows);
            let nothing = land_of(&frame).iter().filter(|l| !**l).count();
            assert_eq!(nothing, area, "{name}: the picture");
            let seen = see_through_pixels(&frame).len();
            if seen != area {
                missed.push(format!("{name}: {seen} of {area} pixels seen"));
            }
        }
        assert!(missed.is_empty(), "{missed:#?}");
    }

    /// **Nothing that reaches the border is enclosed** (issue #474): sky
    /// over a skyline; a bay open to that sky through a channel a pixel
    /// wide -- a crack that opens onto the sky at its top, which a rule of
    /// this kind cannot tell from a valley (only a frame to hold it against
    /// can); and nothing on the border itself. A hole that touches the sky
    /// only at a corner is enclosed: its pixels and the sky's share no side.
    #[test]
    fn nothing_that_reaches_the_border_is_enclosed() {
        let skyline = picture(&[
            "........", //
            "...##...", //
            "..####.#", //
            "########",
        ]);
        assert!(see_through_at(&skyline).is_empty(), "a skyline");
        let bay = picture(&[
            ".......", //
            "###.###", // the channel
            "##...##", // the bay
            "#######",
        ]);
        assert!(see_through_at(&bay).is_empty(), "a bay");
        let border = picture(&["####", "....", "####"]);
        assert!(see_through_at(&border).is_empty(), "nothing on the border");
        let corner = picture(&[
            "......", //
            "#.####", //
            "##..##", // touches (1, 1) only at its corner
            "######",
        ]);
        assert_eq!(see_through_at(&corner), vec![(2, 2), (3, 2)], "a corner");
    }

    /// **A ray meets the ground a solid field says is there, and passes an
    /// arch's window** (issue #474, [`meets_ground`]). Over flat ground (y
    /// under 0) from 10.5 blocks up, a ray down 45 degrees meets it about
    /// 14.8 blocks out; a level ray meets nothing in its reach. A rising
    /// ray stops looking at the ceiling: ground put above it (which the
    /// ceiling says is never there) is not met. A wall at x 20 with a
    /// window from y 9 to 11: a level ray at y 10.5 passes through the
    /// window, one at y 12.5 meets the wall's face 19.5 blocks out.
    #[test]
    fn a_ray_meets_the_ground_and_passes_an_arch() {
        let flat = |b: [i32; 3]| b[1] < 0;
        let eye = [0.5, 10.5, 0.5];
        let down = [1.0, -1.0, 0.0];
        let d = meets_ground(eye, down, 1000.0, 512.0, flat).expect("down meets it");
        assert!((d - 10.5 * 2f32.sqrt()).abs() < 1e-3, "{d}");
        assert_eq!(
            meets_ground(eye, [1.0, 0.0, 0.0], 1000.0, 512.0, flat),
            None
        );
        let overhead = |b: [i32; 3]| b[1] >= 600;
        let up = [1.0, 1.0, 0.0];
        assert!(
            meets_ground(eye, up, 1e4, 1e4, overhead).is_some(),
            "no ceiling"
        );
        assert_eq!(meets_ground(eye, up, 1e4, 512.0, overhead), None);
        let arch = |b: [i32; 3]| b[1] < 0 || (b[0] == 20 && !(9..=11).contains(&b[1]));
        assert_eq!(
            meets_ground(eye, [1.0, 0.0, 0.0], 1000.0, 512.0, arch),
            None
        );
        let over = [0.5, 12.5, 0.5];
        let d = meets_ground(over, [1.0, 0.0, 0.0], 1000.0, 512.0, arch).expect("the wall");
        assert!((d - 19.5).abs() < 1e-3, "{d}");
        // Out of reach: the wall is 19.5 out, the reach 10.
        assert_eq!(meets_ground(over, [1.0, 0.0, 0.0], 10.0, 512.0, arch), None);
    }

    /// **Level 0's ground is behind a pixel looking down at it, not behind
    /// one looking up** ([`through_level_0`], issue #474): over spawn, 300
    /// blocks up, a 4 x 3 frame looking level across the ground -- every
    /// pixel of its bottom row looks about 21 degrees down and meets the
    /// world's ground; every pixel of its top row looks as far up and
    /// meets none.
    #[test]
    fn level_0_is_behind_a_pixel_looking_down_not_one_looking_up() {
        let gen = cubara_world::WorldGen::new(cubara_world::World::new().seed());
        let frame = picture(&["....", "....", "...."]);
        let (bottom, top): (Vec<u32>, Vec<u32>) = ((8..12).collect(), (0..4).collect());
        let eye = [8.5, 300.0, 8.5];
        let look = [1.0, 0.0, 0.3];
        let (met, sky) = through_level_0(&bottom, eye, look, &frame, &gen);
        assert_eq!((met, sky), (bottom.clone(), vec![]), "looking down");
        let (met, sky) = through_level_0(&top, eye, look, &frame, &gen);
        assert_eq!((met, sky), (vec![], top.clone()), "looking up");
    }

    /// **A hole in the ground is enclosed whatever stands on it; sky under
    /// a canopy is not a hole** (issue #461). In the frame as drawn, (1, 1)
    /// and (5, 1) both show nothing with land on four sides; drawn without
    /// the trees' instances, the land above (1, 1) -- a canopy -- is gone
    /// and that pixel is open sky, while (5, 1) is still enclosed by ground.
    #[test]
    fn a_hole_in_the_ground_is_enclosed_without_the_trees_too() {
        let drawn = picture(&[
            "#########", // the canopy over (1, 1)
            "#.###.###", // (1, 1) and (5, 1)
            "#########",
        ]);
        let bare = picture(&[
            "...######", // no canopy: sky over (1, 1)
            "#.###.###",
            "#########",
        ]);
        let width = drawn.width;
        let candidates = see_through_pixels(&drawn);
        assert_eq!(candidates, vec![width + 1, width + 5]);
        let (holes, under_trees) = holes_in_the_ground(&candidates, &bare);
        assert_eq!(holes, vec![width + 5], "the hole in the ground");
        assert_eq!(under_trees, vec![width + 1], "the sky under the canopy");
        // Nothing drawn differently without the trees: every candidate stays.
        let (holes, under_trees) = holes_in_the_ground(&candidates, &drawn);
        assert_eq!(holes, candidates);
        assert!(under_trees.is_empty());
    }

    /// **A level look keeps its way across the ground and drops its pitch**
    /// (issue #461): the gate's looks and every gate flight's -- the down
    /// flight's too, which looks down at 0.8 of its length -- have a way
    /// across the ground, so each has a level form, as long across it.
    #[test]
    fn a_level_look_keeps_its_way_across_the_ground() {
        assert_eq!(level([1.0, -0.25, 0.3]), [1.0, 0.0, 0.3]);
        for name in ["low", "high", "down", "peak"] {
            let look = gate_flight(name).look;
            let levelled = level(look);
            assert_eq!(levelled[1], 0.0, "{name}");
            assert_eq!([levelled[0], levelled[2]], [look[0], look[2]], "{name}");
        }
    }

    /// **Land drawn, then missing, is flicker; land never drawn yet is
    /// first load** (the owner's rule of 2026-11-25, #398). On a 5 x 5
    /// screen, pixel 8 is inside land and then shows nothing for good;
    /// pixel 16 shows nothing from the start; pixel 6 was land on a skyline
    /// (sky above it) when it went; and pixel 12 showed nothing for a frame
    /// and land again. Only pixel 8 is land drawn and missing now, and it
    /// stays so however long it lasts -- past `HOLE_MAX_FRAMES`, where the
    /// hole tracker gives up on it.
    #[test]
    fn land_drawn_then_missing_is_flicker_and_land_never_drawn_is_first_load() {
        let first = picture(&["#.###", "#####", "#####", "#.###", "#####"]);
        let gone = picture(&["#.###", "#.#.#", "##.##", "#.###", "#####"]);
        let back = picture(&["#.###", "#.#.#", "#####", "#.###", "#####"]);
        let mut frames = vec![first, gone];
        frames.extend(std::iter::repeat_n(back, HOLE_MAX_FRAMES as usize + 5));
        let t = track(&frames);
        assert_eq!(
            t.drawn_and_missing(),
            vec![8],
            "8 was inside land and is missing; 16 never showed land, 6 was on \
             a skyline, 12 came back"
        );
        // The finished frame has land at all three: 8 is flicker, 6 and 16
        // first load.
        assert_eq!(
            split_stale(&[6, 8, 16], &t.drawn_and_missing()),
            StaleSplit {
                flicker: vec![8],
                first_load: vec![6, 16],
            }
        );
        // Land again: no longer missing.
        frames.push(picture(&["#####"; 5]));
        assert!(track(&frames).drawn_and_missing().is_empty());
    }

    /// **The two ways a far mountain shows sky where the finished frame has
    /// land, told apart.** A ridge drawn a level too coarse while its finer
    /// patch generates is lower: the pixels between the two outlines were
    /// sky all along, and show the finer ridge for the first time when it
    /// comes -- first load. The low flight's hole at t 11.29 s was land (the
    /// voxels' strip in front) and then sky (the strip taken over, the far
    /// patch behind still a level coarse): flicker.
    #[test]
    fn a_late_finer_ridge_is_first_load_and_land_lost_in_front_of_it_is_flicker() {
        let coarse = picture(&[".....", ".....", ".....", "#####", "#####"]);
        let finer = picture(&[".....", ".###.", ".###.", "#####", "#####"]);
        let stale = stale_pixels(&coarse, &finer);
        assert_eq!(stale, vec![12], "the finer ridge's inside");
        let waiting = track(&[coarse.clone(), coarse.clone()]);
        assert_eq!(
            split_stale(&stale, &waiting.drawn_and_missing()),
            StaleSplit {
                flicker: Vec::new(),
                first_load: vec![12],
            },
            "never drawn: first load"
        );
        // The strip in front covered (2, 2) and went; the far patch behind
        // does not reach it yet.
        let strip = picture(&["#####"; 5]);
        let lost = track(&[strip, coarse.clone()]);
        assert_eq!(
            split_stale(&stale, &lost.drawn_and_missing()),
            StaleSplit {
                flicker: vec![12],
                first_load: Vec::new(),
            },
            "drawn, then missing: flicker"
        );
    }

    /// The report's flicker: every frame with a hole and every kept frame
    /// with a stale pixel drawn before, each frame once, and the most such
    /// pixels in one frame. Here frames 0 and 3 have holes, kept frames 2
    /// and 3 have 2 and 5 drawn stale pixels, kept frame 4 none: frame 3 is
    /// both, and its 5 are more than its hole's 1.
    #[test]
    fn flicker_frames_count_each_frame_once() {
        let sample = |frame, flicker| Sample {
            frame,
            t: 0.0,
            eye: [0.0; 3],
            loading: 0.0,
            stale: flicker,
            stale_late: 0.0,
            stale_loading: 0.0,
            flicker,
        };
        let r = FlightReport {
            samples: vec![sample(2, 0.002), sample(3, 0.005), sample(4, 0.0)],
            work_times: Vec::new(),
            frame_work: Vec::new(),
            holes: vec![3, 0, 0, 1, 0],
            holes_late: vec![0; 5],
            candidates: vec![3, 0, 0, 1, 0],
            checked_every: 1,
            pixels: 1000,
            pops: Vec::new(),
            swap_lags: SwapLagStats::default(),
            world_clones: WorldClones::default(),
            arena_overflows: ArenaOverflows::default(),
        };
        assert_eq!(
            r.flicker_frames(),
            Flicker {
                frames: 3,
                with_hole: 2,
                kept: 2,
                worst: 5,
            }
        );
    }

    /// **A sliver on the finished frame's skyline is a pop, not a hole** (the
    /// low flight's frame 326 on PR #441). The pixels are that frame,
    /// reproduced: x 206..=216 by y 354..=361 at 1920 x 1080 of the game's
    /// renderer at the flight's eyes, cleared to its magenta (`#` land, `.`
    /// nothing), in the state the live pass was in -- the far terrain
    /// standing in for a strip the level-3 nodes were taking over -- at
    /// t 5.47, 5.48 and 5.50 s, and the finished frame at 5.48 s, which draws
    /// that strip with the nodes.
    /// A sliver of sky between two ridges, a fifth of a pixel wide, slides
    /// down across (211, 358): land all round the frame before, nothing,
    /// land again -- a candidate, and land in the finished frame, but with
    /// sky directly above it there. Judged by the pixel alone it was the
    /// flight's one hole.
    #[test]
    fn a_sliver_on_the_finished_frames_skyline_is_not_a_hole() {
        let before = picture(&[
            "###########",
            "###########",
            "#####.#####",
            "###########",
            "###########",
            "###########",
            "###########",
            "###########",
        ]);
        let sliver = picture(&[
            "###########",
            "###########",
            "###########",
            "#####.#####",
            "#####.#####",
            "###########",
            "###########",
            "###########",
        ]);
        let after = picture(&["###########"; 8]);
        let finished = picture(&[
            ".....######",
            ".....######",
            ".....######",
            "......#####",
            "....#######",
            "###########",
            "###########",
            "###########",
        ]);
        let t = track(&[before, sliver, after]);
        // (211, 358) is (5, 4) here; (211, 357) above it had nothing on its
        // own upper side the frame before, so it is not a candidate.
        let pixel = 4 * 11 + 5;
        assert_eq!(t.candidates[1], vec![pixel]);
        assert!(
            !shows_nothing(&finished.pixels[pixel as usize * 4..][..4]),
            "the finished frame shows land at the candidate itself"
        );
        assert_eq!(
            confirm_holes(&t.candidates[1], &finished),
            Vec::<u32>::new(),
            "a pixel the finished frame has on its skyline is not a hole"
        );
    }

    /// Issue #384 done-when (c): two frames differing by a 3-pixel silhouette
    /// shift inside the box report `silhouette max = 3`, and 0 for a box that
    /// does not cover the shift. The pixel term sees the three rows that
    /// changed inside the box and nothing outside it.
    #[test]
    fn a_three_pixel_silhouette_shift_inside_the_box_is_a_three_pixel_pop() {
        let before = picture(&["........", "........", "........", "....####", "########"]);
        let after = picture(&["....####", "....####", "....####", "....####", "########"]);
        let over_the_ridge = ScreenBox {
            x0: 4,
            y0: 0,
            x1: 8,
            y1: 5,
        };
        let beside_it = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 5,
        };
        assert_eq!(silhouette_shift(&before, &after, &[over_the_ridge]), 3);
        assert_eq!(silhouette_shift(&before, &after, &[beside_it]), 0);
        assert_eq!(
            changed_pixels(&before, &after, &[over_the_ridge], POP_TOLERANCE),
            12
        );
        assert_eq!(
            changed_pixels(&before, &after, &[beside_it], POP_TOLERANCE),
            0
        );
        // A luminance change within the tolerance is not a pop.
        let mut shaded = before.clone();
        shaded.pixels[(4 * 8 + 4) * 4] += POP_TOLERANCE;
        assert_eq!(
            changed_pixels(&before, &shaded, &[over_the_ridge], POP_TOLERANCE),
            0
        );
        shaded.pixels[(4 * 8 + 4) * 4] = 255;
        assert_eq!(
            changed_pixels(&before, &shaded, &[over_the_ridge], POP_TOLERANCE),
            1
        );
        // Luminance weights the channels as the eye does (Rec. 601: red
        // 0.299, green 0.587, blue 0.114). A blue change of 80 is 9 of
        // luminance, under the tolerance; the same change in green is 47,
        // a pop; and a red change of 30 is 9 where green's would be 18.
        let change = |channel: usize, by: u8| {
            let mut f = before.clone();
            f.pixels[(4 * 8 + 4) * 4 + channel] += by;
            changed_pixels(&before, &f, &[over_the_ridge], POP_TOLERANCE)
        };
        assert_eq!(change(2, 80), 0, "blue weighs little");
        assert_eq!(change(1, 80), 1, "green weighs much");
        assert_eq!(change(0, 30), 0, "red weighs less than green");
    }

    /// Issue #384 done-when (d): a stale pixel lies under an open swap's box
    /// and is attributed; one under a swap that already closed (its box is
    /// not among the open ones) is not.
    #[test]
    fn a_stale_pixel_is_attributed_to_an_open_swap_lag_not_a_closed_one() {
        let finished = picture(&["#####", "#####", "#####", "#####"]);
        let live = picture(&["#####", "#.###", "###.#", "#####"]);
        let stale = stale_pixels(&live, &finished);
        assert_eq!(stale, vec![6, 13]);
        let open = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };
        let closed = ScreenBox {
            x0: 2,
            y0: 2,
            x1: 5,
            y1: 4,
        };
        assert_eq!(
            under_boxes(&stale, 5, &[open]),
            1,
            "pixel (1,1) is under the open swap"
        );
        assert_eq!(under_boxes(&stale, 5, &[]), 0, "no swap is open");
        assert_eq!(
            under_boxes(&stale, 5, &[open, closed]),
            2,
            "were the closed one still open, (3,2) would count too"
        );
    }

    /// A box in front of the eye lands where the camera puts it: a 2-block
    /// cube 10 blocks ahead, centred, covers a box around the screen's
    /// centre; off to the side it is `None`; straddling the eye it is the
    /// whole screen.
    #[test]
    fn a_world_box_projects_to_the_screen_box_around_its_corners() {
        let vp = CameraPose {
            eye: glam::DVec3::ZERO,
            look_dir: glam::Vec3::NEG_Z,
        }
        .view_proj(16.0 / 9.0, cubara_render::anchor::ORIGIN);
        let centred = screen_box([-1.0, -1.0, -11.0], [1.0, 1.0, -9.0], vp, 1600, 900).unwrap();
        assert!(centred.x0 < 800 && 800 < centred.x1, "{centred:?}");
        assert!(centred.y0 < 450 && 450 < centred.y1, "{centred:?}");
        assert!(centred.x1 - centred.x0 < 400, "{centred:?}");
        let higher = screen_box([-1.0, 2.0, -11.0], [1.0, 4.0, -9.0], vp, 1600, 900).unwrap();
        assert!(
            higher.y1 <= centred.y0,
            "higher in the world is higher on screen"
        );
        assert_eq!(
            screen_box([50.0, 0.0, -11.0], [52.0, 2.0, -9.0], vp, 1600, 900),
            None
        );
        assert_eq!(
            screen_box([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0], vp, 1600, 900),
            Some(ScreenBox {
                x0: 0,
                y0: 0,
                x1: 1600,
                y1: 900
            }),
            "a box around the eye is the whole screen"
        );
        assert_eq!(
            screen_box([-1.0, -1.0, 9.0], [1.0, 1.0, 11.0], vp, 1600, 900),
            None,
            "a box wholly behind the eye is not on screen"
        );
        // A box reaching from behind the eye to ahead of it, off to the
        // right and outside the 60-degree view: its part in front is still
        // off screen, so it is `None` rather than the whole screen.
        assert_eq!(
            screen_box([5.0, -1.0, -1.0], [7.0, 1.0, 1.0], vp, 1600, 900),
            None
        );
        // The same reach past the eye but centred: the part in front fills
        // the screen's width, since the near cut is right at the eye.
        let straddling = screen_box([-1.0, -1.0, -3.0], [1.0, 1.0, 1.0], vp, 1600, 900).unwrap();
        assert_eq!((straddling.x0, straddling.x1), (0, 1600), "{straddling:?}");
    }

    /// Two boxes over the same pixels count a changed pixel once.
    #[test]
    fn overlapping_boxes_do_not_double_count_a_changed_pixel() {
        let before = picture(&["....", "####"]);
        let after = picture(&["..##", "####"]);
        let b = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 2,
        };
        assert_eq!(changed_pixels(&before, &after, &[b, b], POP_TOLERANCE), 2);
    }

    #[test]
    fn pop_stats_are_the_distribution_of_each_term() {
        let pop = |pixels, silhouette| Pop {
            frame: 0,
            nodes: 1,
            pixels,
            silhouette,
        };
        let s = PopStats::of(&[pop(10, 0), pop(20, 2), pop(30, 1), pop(400, 5)]);
        assert_eq!(s.count, 4);
        assert_eq!((s.pixels_p50, s.pixels_p99, s.pixels_max), (20, 30, 400));
        assert_eq!(
            (s.silhouette_p50, s.silhouette_p99, s.silhouette_max),
            (1, 2, 5)
        );
        assert_eq!(PopStats::of(&[]), PopStats::default());
    }

    /// Issue #398 decision 1: every stale pixel falls under exactly one of
    /// the three shares -- late swap first, then a loading node, then
    /// neither -- and a pixel under both a late swap and a loading node is
    /// the late swap's (a held node and its replacements share a box).
    #[test]
    fn a_stale_pixel_is_a_late_swap_else_a_loading_node_else_neither() {
        let finished = picture(&["######", "######", "######", "######"]);
        let live = picture(&["######", "#.#.##", "###..#", "######"]);
        let stale = stale_pixels(&live, &finished);
        assert_eq!(stale, vec![7, 9, 15, 16]);
        let late = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };
        // Covers the late box's pixel too, and (3,1) and (3,2); not (4,2).
        let loading = ScreenBox {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 3,
        };
        let never = |_: u32| false;
        assert_eq!(
            attribute_stale(&stale, 6, &[late], &[loading], never),
            StaleShares {
                late: 1,
                loading: 2,
                other: 1,
            }
        );
        assert_eq!(
            attribute_stale(&stale, 6, &[], &[loading], never),
            StaleShares {
                late: 0,
                loading: 3,
                other: 1,
            },
            "with no swap open, the shared pixel is the loading node's"
        );
        assert_eq!(
            attribute_stale(&stale, 6, &[], &[], never),
            StaleShares {
                late: 0,
                loading: 0,
                other: 4,
            },
            "nothing to lay them under: all three shares' remainder"
        );
        assert_eq!(
            attribute_stale(&[], 6, &[late], &[loading], never),
            StaleShares::default()
        );
        // The strip is asked only about pixels under neither box, and a
        // pixel it claims is loading: (4,2) is the one under neither.
        let mut asked = Vec::new();
        let shares = attribute_stale(&stale, 6, &[late], &[loading], |i| {
            asked.push(i);
            i == 16
        });
        assert_eq!(asked, vec![16], "only the pixel under neither box");
        assert_eq!(
            shares,
            StaleShares {
                late: 1,
                loading: 3,
                other: 0,
            }
        );
    }

    /// Share (c) placed in the world: a hit beyond the voxel nodes' reach is
    /// the far terrain's, one inside it is not, a miss is sky, and the
    /// nearest and farthest hits are the nearest and farthest.
    #[test]
    fn where_the_unattributed_pixels_look_is_told_by_their_hits() {
        let reach = ([-1024.0, -1024.0, -1024.0], [1024.0, 1024.0, 1024.0]);
        let look = FarLook::of(
            [
                Some((1800.0, [1700.0, 200.0, 500.0])),
                Some((530.0, [500.0, 100.0, 150.0])),
                None,
                Some((1500.0, [1023.0, 100.0, 1100.0])),
            ],
            reach,
        );
        assert_eq!(
            look,
            FarLook {
                far: 2,
                sky: 1,
                nearest: 530.0,
                farthest: 1800.0,
            }
        );
        assert_eq!(FarLook::of([], reach).far, 0);
    }

    /// The strip the far terrain stands in for is what the voxels want and
    /// do not draw yet: a point in the new part of the box is in it, one in
    /// the part already drawn is not, and neither is one outside both.
    #[test]
    fn the_voxel_strip_is_the_wanted_box_less_the_drawn_one() {
        let hole = ([0.0, 0.0, 0.0], [128.0, 128.0, 128.0]);
        let want = ([64.0, 0.0, 0.0], [192.0, 128.0, 128.0]);
        assert!(
            in_voxel_strip([150.0, 10.0, 10.0], hole, want),
            "new ground"
        );
        assert!(
            !in_voxel_strip([100.0, 10.0, 10.0], hole, want),
            "drawn already"
        );
        assert!(
            !in_voxel_strip([10.0, 10.0, 10.0], hole, want),
            "no longer wanted"
        );
        assert!(
            !in_voxel_strip([300.0, 10.0, 10.0], hole, want),
            "far terrain"
        );
        // `max` is exclusive, `min` inclusive: the hole's far face is the
        // strip's first block.
        assert!(in_voxel_strip([128.0, 0.0, 0.0], hole, want));
        assert!(!in_voxel_strip([192.0, 0.0, 0.0], hole, want));
    }

    /// The report's three shares are shares of the stale pixels over all
    /// kept frames, they sum to one whenever anything was stale, and are all
    /// zero when nothing was.
    #[test]
    fn the_three_stale_shares_sum_to_one_over_the_kept_frames() {
        let sample = |stale, stale_late, stale_loading| Sample {
            frame: 0,
            t: 0.0,
            eye: [0.0; 3],
            loading: 0.0,
            stale,
            stale_late,
            stale_loading,
            flicker: 0.0,
        };
        let report = |samples| FlightReport {
            samples,
            work_times: Vec::new(),
            frame_work: Vec::new(),
            holes: Vec::new(),
            holes_late: Vec::new(),
            candidates: Vec::new(),
            checked_every: 1,
            pixels: 1000,
            pops: Vec::new(),
            swap_lags: SwapLagStats::default(),
            world_clones: WorldClones::default(),
            arena_overflows: ArenaOverflows::default(),
        };
        // 10 stale pixels per mille in all: 2 late, 5 loading, 3 neither.
        let r = report(vec![sample(0.004, 0.002, 0.002), sample(0.006, 0.0, 0.003)]);
        assert!((r.stale_under_late_swap() - 0.2).abs() < 1e-9);
        assert!((r.stale_under_loading() - 0.5).abs() < 1e-9);
        assert!((r.stale_under_neither() - 0.3).abs() < 1e-9);
        let clean = report(vec![sample(0.0, 0.0, 0.0)]);
        assert_eq!(clean.stale_under_late_swap(), 0.0);
        assert_eq!(clean.stale_under_loading(), 0.0);
        assert_eq!(clean.stale_under_neither(), 0.0);
    }

    /// A pixel's ray follows the renderer's projection: the screen's centre
    /// looks along `look`, the top centre 30 degrees above it (half the
    /// vertical field of view), and the right-hand side to the right of a
    /// camera looking along -Z. Where a pixel's ray goes agrees with where
    /// `screen_box` puts a point: the two are inverses.
    #[test]
    fn a_pixel_ray_inverts_the_projection() {
        let look = [0.0, 0.0, -1.0];
        let (w, h) = (1600, 900);
        let centre = glam::Vec3::from(pixel_ray(look, w, h, 800, 450));
        assert!(centre.abs_diff_eq(glam::Vec3::NEG_Z, 2e-3), "{centre}");
        let top = glam::Vec3::from(pixel_ray(look, w, h, 800, 0));
        let elevation = top.y.atan2(-top.z).to_degrees();
        assert!((elevation - 30.0).abs() < 0.1, "{elevation} degrees");
        let right = glam::Vec3::from(pixel_ray(look, w, h, 1599, 450));
        assert!(right.x > 0.5, "the right of the screen is +X here: {right}");
        // The inverse of `screen_box`: a point 20 blocks along the ray of
        // pixel (1200, 300) projects to a box containing that pixel.
        let ray = glam::Vec3::from(pixel_ray(look, w, h, 1200, 300)) * 20.0;
        let vp = CameraPose {
            eye: glam::DVec3::ZERO,
            look_dir: glam::Vec3::NEG_Z,
        }
        .view_proj(w as f32 / h as f32, cubara_render::anchor::ORIGIN);
        let b = screen_box((ray - 0.01).to_array(), (ray + 0.01).to_array(), vp, w, h).unwrap();
        assert!(b.contains(1200, 300), "{b:?}");
    }

    /// Marching for ground: a ray at 45 degrees down from 10 blocks above a
    /// flat surface meets it about 10 * sqrt 2 blocks out, within a step; a
    /// level ray never does; and the surface block's own height counts as
    /// ground, not the air above it.
    #[test]
    fn a_ray_meets_the_surface_where_it_drops_below_it() {
        let flat = |_: i32, _: i32| 0;
        let eye = [0.0, 11.0, 0.0];
        let down = [
            std::f32::consts::FRAC_1_SQRT_2,
            -std::f32::consts::FRAC_1_SQRT_2,
            0.0,
        ];
        let d = surface_hit(flat, eye, down, 100.0, 0.5).unwrap();
        assert!((d - 10.0 * std::f32::consts::SQRT_2).abs() <= 0.5, "{d}");
        assert_eq!(surface_hit(flat, eye, [1.0, 0.0, 0.0], 100.0, 0.5), None);
        // A wall 20 blocks tall 5 blocks ahead stops a level ray at 5.
        let wall = |x: i32, _: i32| if x >= 5 { 20 } else { 0 };
        assert_eq!(
            surface_hit(wall, eye, [1.0, 0.0, 0.0], 100.0, 1.0),
            Some(5.0)
        );
        // Beyond `max` is sky, even where ground would be.
        assert_eq!(surface_hit(wall, eye, [1.0, 0.0, 0.0], 4.0, 1.0), None);
    }

    /// The summary line carries the terms gate item 0 parses
    /// (`scripts/check-phase-gate.sh`), in the words its patterns look for,
    /// and the stale shares are shares of stale pixels, not of the screen.
    /// FLICKER counts the frames with a hole or a kept frame's stale pixel
    /// drawn before, each frame once; FIRST LOAD the kept frames with a
    /// stale pixel not drawn before.
    #[test]
    fn the_line_prints_holes_pops_stale_flicker_and_first_load() {
        let sample = |frame, stale, stale_late, stale_loading, flicker| Sample {
            frame,
            t: 0.0,
            eye: [0.0; 3],
            loading: 0.0,
            stale,
            stale_late,
            stale_loading,
            flicker,
        };
        let r = FlightReport {
            // Frame 1 is a kept frame with a hole among its four stale
            // pixels drawn before: one frame, not two.
            samples: vec![
                sample(0, 0.0, 0.0, 0.0, 0.0),
                sample(1, 0.004, 0.003, 0.0, 0.004),
                sample(3, 0.002, 0.0, 0.0015, 0.0),
            ],
            work_times: vec![0.002; 10],
            frame_work: Vec::new(),
            holes: vec![0, 4, 0, 0],
            holes_late: vec![0, 1, 0, 0],
            candidates: vec![0, 5, 3, 0],
            checked_every: 1,
            pixels: 1000,
            pops: vec![Pop {
                frame: 1,
                nodes: 2,
                pixels: 7,
                silhouette: 3,
            }],
            swap_lags: SwapLagStats::default(),
            world_clones: WorldClones {
                clones: 30,
                bytes_each: 140,
                seconds: 10.0,
            },
            arena_overflows: ArenaOverflows {
                refused_inserts: 7,
                refused_nodes: 3,
                vertices_capacity: 5_000_000,
                indices_capacity: 7_500_000,
            },
        };
        let line = r.line();
        assert!(
            line.contains("ARENA OVERFLOWS: 7 refused inserts for 3 nodes (arena 5000000 vertices, 7500000 indices)"),
            "{line}"
        );
        assert!(
            line.contains("HOLES: 1 of 4 frames show a hole, worst 0.400%, of which under a late swap 25% (2 candidate frames, 2 checked against the finished frame)"),
            "{line}"
        );
        assert!(
            line.contains(
                "POPS: 1 swaps, pixels p50/p99/max 7/7/7, silhouette px p50/p99/max 3/3/3"
            ),
            "{line}"
        );
        assert!(
            line.contains("STALE: 2 kept frames with nothing where the finished frame has land, worst 0.400%, of which under a late swap 50%, under a node still loading 25%, neither 25%"),
            "{line}"
        );
        assert!(
            line.contains("FLICKER: 1 frames show land drawn before as nothing where the finished frame has it inside land (1 with a hole, 1 kept frames), worst 4 px"),
            "{line}"
        );
        assert!(
            line.contains(
                "FIRST LOAD: 1 kept frames show land not drawn yet as nothing, worst 0.200%"
            ),
            "{line}"
        );
        assert!(!line.contains("sampled"));
        assert!(
            line.contains(
                "WORLD CLONES: 30 in 10.0 s = 3.0 clones/s, 420 bytes/s (140 bytes each)"
            ),
            "{line}"
        );
        let sampled = FlightReport {
            checked_every: 3,
            ..r
        };
        assert!(
            sampled.line().contains(
                "(2 candidate frames, 1 checked against the finished frame, sampled 1 in 3)"
            ),
            "{}",
            sampled.line()
        );
    }

    /// The ring goes around the marked pixels' bounding box, not each pixel:
    /// two neighbours share one ring, so neither covers the other.
    #[test]
    fn marking_pixels_rings_their_box_in_red_without_covering_them() {
        let mut f = picture(&["#################"; 15]);
        // (6,5) and (8,7): box (6..=8, 5..=7); ring at 4..=5 outside it.
        mark_pixels(&mut f, &[5 * 17 + 6, 7 * 17 + 8]);
        let red = [255u8, 0, 0, 255];
        let px = |x: usize, y: usize| &f.pixels[(y * 17 + x) * 4..(y * 17 + x) * 4 + 4];
        assert_eq!(px(6, 5), &LAND_PX, "a marked pixel is covered");
        assert_eq!(px(8, 7), &LAND_PX, "a marked pixel is covered");
        assert_eq!(px(7, 6), &LAND_PX, "between them is covered");
        assert_eq!(
            px(7, 9),
            &LAND_PX,
            "2 outside the box: too close to be ring"
        );
        assert_eq!(px(7, 11), &red, "4 outside the box: ring");
        assert_eq!(px(7, 12), &red, "5 outside: ring");
        assert_eq!(px(7, 13), &LAND_PX, "6 outside: beyond the ring");
        assert_eq!(px(1, 0), &red, "the corner of the ring");
        assert_eq!(px(0, 0), &LAND_PX, "beyond the corner");
        // Near the border, the ring is clipped rather than wrapped.
        let mut g = picture(&["#################"; 15]);
        mark_pixels(&mut g, &[0]);
        let gx = |x: usize, y: usize| &g.pixels[(y * 17 + x) * 4..(y * 17 + x) * 4 + 4];
        assert_eq!(gx(16, 4), &LAND_PX, "wrapped round");
        assert_eq!(gx(4, 0), &red);
        mark_pixels(&mut g, &[]);
    }

    /// The tail reads the slow end: p99.9 and the worst, and counts frames
    /// over one and two 60 Hz intervals -- not frames at exactly one.
    #[test]
    fn the_work_tail_is_the_slow_end() {
        let mut times = vec![0.002f32; 1000];
        times[10] = 0.020; // over one interval
        times[20] = 0.040; // over two
        times[30] = 1.0 / 60.0; // exactly one: not over
        let t = WorkTail::of(&times);
        assert_eq!((t.over_one, t.over_two), (2, 1));
        assert_eq!(t.max, 0.040);
        assert_eq!(t.p999, 0.020, "p99.9 of 1,000 frames is the second worst");
        assert_eq!(t.p99, 0.002);
    }

    #[test]
    fn the_frames_kept_are_the_worst_ones() {
        let mut worst = None;
        for (loading, name) in [(0.02, "a"), (0.3, "b"), (0.1, "c"), (0.3, "d")] {
            keep_worst(&mut worst, loading, name);
        }
        assert_eq!(worst, Some((0.3, "b")), "kept a later or a lesser frame");
    }

    /// Issue #378: frames become milliseconds at the flight's own pace, and
    /// blocks at its speed -- at 60 FPS and 24 blocks/s (`FLY_SPEED`), one
    /// frame is 1000/60 ms and 24/60 of a block.
    #[test]
    fn swap_lag_stats_convert_frames_with_the_flights_own_pace_and_speed() {
        let lags = [1u64, 2, 10, 100];
        let s = SwapLagStats::of(&lags, 60.0, 24.0);
        assert_eq!(s.count, 4);
        assert!((s.max_ms - 100.0 * 1000.0 / 60.0).abs() < 1e-9);
        assert!((s.max_blocks - 100.0 * 24.0 / 60.0).abs() < 1e-9);
        // p99 of these 4 sorted values is index (4-1)*990/1000 = 2: `10`.
        assert!((s.p99_ms - 10.0 * 1000.0 / 60.0).abs() < 1e-9);
    }

    /// A flight that only managed 30 frames a second under load: the same
    /// 30-frame lag is a whole second and 24 blocks, not the half second the
    /// 60 FPS it asked for would claim.
    #[test]
    fn a_slow_flight_converts_at_the_rate_it_achieved() {
        let s = SwapLagStats::of(&[30], 30.0, 24.0);
        assert!((s.max_ms - 1000.0).abs() < 1e-9);
        assert!((s.max_blocks - 24.0).abs() < 1e-9);
    }

    /// `--bench walk`'s `COLD START:` line (issue #491 decision 2) gives
    /// both times with their frames, and says so when one never came.
    #[test]
    fn the_cold_start_line_gives_both_times_or_says_never() {
        let loaded = ColdStart {
            far_drawn: Some((Duration::from_millis(4250), 255)),
            settled: Some((Duration::from_millis(7130), 428)),
        };
        assert_eq!(
            loaded.line(),
            "COLD START: far terrain drawn to the horizon after 4.25 s (255 frames), everything \
             loaded and the fog at rest after 7.13 s (428 frames), from the start of the first \
             frame"
        );
        let stuck = ColdStart {
            far_drawn: None,
            settled: None,
        };
        assert_eq!(
            stuck.line(),
            "COLD START: far terrain drawn to the horizon never, everything loaded and the fog \
             at rest never, from the start of the first frame"
        );
    }

    #[test]
    fn swap_lag_stats_of_nothing_is_the_default() {
        assert_eq!(SwapLagStats::of(&[], 60.0, 24.0), SwapLagStats::default());
    }

    /// **A flight frame's work is the game's calls, lapped, with the
    /// renderer's own split inside it** (issue #454): over the frames that
    /// load the start, each frame's renderer phases and upload counts are
    /// the renderer's own [`cubara_render::RenderWork`] for that frame, and
    /// the phases together lie inside the call. Run until a frame has
    /// uploaded nodes and an answer has asked for meshes, so it is not
    /// vacuous. The far terrain off: its patches at the game's radius take
    /// minutes to generate in a debug build, and its laps are the same
    /// `Laps`. GPU-backed (the frame is the real one); without an adapter it
    /// skips.
    #[test]
    fn a_flight_frames_work_holds_the_renderers_own_split() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let f = Flight {
            quality: FarQuality::Off,
            ..flight()
        };
        let Some(mut live) = Streamed::new(&f, false) else {
            cubara_render::headless::skip_or_require_gpu(
                "a_flight_frames_work_holds_the_renderers_own_split",
            );
            return;
        };
        let (mut uploaded, mut asked) = (0u64, 0u64);
        let waiting = Instant::now();
        while uploaded == 0 || asked == 0 {
            assert!(
                waiting.elapsed() < Duration::from_secs(120),
                "nothing was asked for and uploaded in two minutes"
            );
            let began = Instant::now();
            let work = live.frame(&f, f.start, Duration::from_millis(16));
            let outer = began.elapsed();
            let r = live.renderer.last_work();
            assert!(work.total() <= outer, "the phases outlast the frame");
            for (phase, own) in [
                (Phase::Rebase, r.rebase),
                (Phase::Uploads, r.uploads),
                (Phase::LightingWait, r.lighting_wait),
                (Phase::Cull, r.cull),
                (Phase::FarCull, r.far_cull),
                (Phase::Trees, r.trees),
                (Phase::Encode, r.encode),
                (Phase::Submit, r.submit),
            ] {
                assert_eq!(work.phase(phase), own, "{phase:?} is not the renderer's");
            }
            assert!(
                work.phase(Phase::Encode) + work.phase(Phase::Submit) > Duration::ZERO,
                "the renderer's frame was not split"
            );
            assert_eq!(
                work.count(crate::frame_work::Count::Uploaded),
                u64::from(r.uploaded_nodes)
            );
            uploaded += u64::from(r.uploaded_nodes);
            asked += work.count(crate::frame_work::Count::Asked);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
