//! Cracks in the rock: long, narrow, steep-walled clefts in dry land, where
//! the ground used to have round pits (issue #535, block 3.3e;
//! `docs/PHASE3_ARCHITECTURE.md` §12).
//!
//! **Pure and stateless**: a crack is a function of the seed and the cell it
//! belongs to, and a column's floor is a function of the cracks near it and its
//! own surface. Only `+`, `-`, `*`, `/`, `sqrt` and comparisons on `f64`: no
//! trigonometry, so every platform agrees to the bit.
//!
//! **What a crack is.** The land is cut in cells of [`CELL`] blocks; [`SET_SHARE`]
//! of them hold a *set* of one to three cracks beside each other, roughly
//! parallel and in the direction the land's rock is jointed in there
//! ([`joint`]: a slow noise, so cracks near each other run alike; one set in
//! four runs across it; the second and third lean off the first, so a set is
//! not a ruler). A crack is **straight runs of uneven length that meet at
//! corners** (rock that split, not a trench that was dug), from its middle both
//! ways: each run leans off the joint, the side changes at most corners, and the
//! width pinches and opens. It is widest and deepest in the middle and rises
//! evenly to the ground over the outer half of each arm, narrowing to a path at
//! its ends. A wide one has side cracks, and some ends fork in two thin ones.
//! Across, its depth is `depth * (1 - q^4)` with `q` the distance over the half
//! width: steep walls and a floor in the middle.

use super::SEA_LEVEL;

pub(super) fn mutant() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| std::env::var("CRACK_MUT").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

// ---- The numbers. All of them *chosen, not derived* (the lead's, 2026-12-16,
// from the prototype that drew them), in one block so that one reads them
// together.

/// Cells the land is cut in, blocks.
const CELL: i32 = 640;
/// The share of cells that hold a set of cracks.
const SET_SHARE: f64 = 0.45;
/// Spacing of the cracks of a set, across: 24 to 70 blocks.
const SET_GAP: (f64, f64) = (24.0, 46.0);
/// How far along the set's direction a crack of a set is shifted at most: +-55.
const SET_ALONG: f64 = 110.0;
/// Half width in the middle: this much plus this much times the square of a
/// hash (most are narrow), blocks.
const HALF_WIDTH: (f64, f64) = (0.9, 2.6);
/// A run of a crack is this long, blocks: this much plus this much times a hash.
const RUN: (f64, f64) = (6.0, 20.0);
/// A run leans off its crack's direction by a tangent of this much plus this
/// much times a hash, to the side that changes at [`SIDE_CHANGE`] of the corners.
const LEAN: (f64, f64) = (0.15, 0.75);
const SIDE_CHANGE: f64 = 0.8;
/// A corner's half width is this much plus this much times a hash of its
/// crack's: it pinches and opens.
const PINCH: (f64, f64) = (0.45, 0.55);
/// A crack narrows over its last [`NARROW_LENGTH`] blocks to this much plus
/// this much times how much of them is left, of its width.
const NARROW_ENDS: (f64, f64) = (0.25, 0.75);
const NARROW_LENGTH: f64 = 40.0;
/// The second and third crack of a set lean off the first's direction by up to
/// this tangent (about 20 degrees).
const SET_LEAN: f64 = 0.36;
/// A crack wider than this (half width) has one side crack, two in
/// [`SECOND_SIDE`] of the cases.
const SIDE_FROM: f64 = 1.3;
const SECOND_SIDE: f64 = 0.33;
/// A side crack leaves at 35 to 60 degrees (a tangent of this much plus this
/// much times a hash), 25 to 80 blocks long, half as wide and 0.6 of the depth
/// where it leaves.
const SIDE_TAN: (f64, f64) = (0.70, 1.03);
const SIDE_LENGTH: (f64, f64) = (25.0, 55.0);
const SIDE_HALF: f64 = 0.5;
const SIDE_DEPTH: f64 = 0.6;
/// The share of cracks one end of which forks, and the tangent the fork leaves at.
const FORK_SHARE: f64 = 0.33;
const FORK_TAN: f64 = 0.6;
/// Ledges: a column in the outer part of the half width (beyond this
/// fraction of it) reaches only this share of the depth there (from, to), by a
/// hash that holds over a run of this many blocks of the crack's length (from,
/// to; one number for the whole crack), and differs by side.
const LEDGE_FROM: f64 = 0.75;
const LEDGE_REACH: (f64, f64) = (0.45, 0.85);
const LEDGE_LENGTH: (f64, f64) = (3.0, 6.0);
/// A second or third crack of a set is this much narrower.
const SIBLING: f64 = 0.7;
/// No crack is narrower than this, half width, blocks: its floor is one path.
const MIN_HALF_WIDTH: f64 = 1.0;
/// Depth in the middle: this much, plus this much times the half width, plus
/// up to this much more, blocks.
const DEPTH: (f64, f64, f64) = (9.0, 9.5, 6.0);
/// How rough a wall is: its half width grows by up to this per 2 x 2
/// columns, blocks (never shrinks: the floor is one path). (The floor, `q < 0.5`, stays smooth.)
const WALL_ROUGH: f64 = 0.7;
/// Where a crack's wall starts to be rough, as a fraction of the half width.
const SMOOTH_FLOOR: f64 = 0.5;
/// The farthest a crack's point lies from the middle of its cell's set, plus
/// its widest half width, blocks: what a query looks out to (verified by
/// `cracks_stay_within_reach`).
const REACH: i32 = 330;
fn reach() -> i32 {
    if mutant() == 11 { 100 } else { REACH }
}
/// Dry: the ground must stand this far over the sea for a crack to cut it.
pub(super) const ABOVE_SEA: i32 = 12;
/// Dry: the floor is never under the sea's level plus this.
const FLOOR_ABOVE_SEA: i32 = 4;
/// Dry: none within this of a wet river's edge, and full depth from
/// [`RIVER_FULL`] on, blocks; less between.
const RIVER_CLEAR: f64 = 16.0;
const RIVER_FULL: f64 = 48.0;
/// Beside a crack, no tree stands and nobody spawns within this of its edge.
pub(crate) const MARGIN: i32 = 3;

/// A seeded hash to `[0, 1)`: `mix` is the integer mixer of every stream here.
fn h<const N: usize>(seed: u64, a: [i64; N]) -> f64 {
    let mut x = seed;
    for v in a {
        x = (x ^ v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 29;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 32;
    }
    (x >> 11) as f64 / (1u64 << 53) as f64
}

/// Value noise on a lattice of 1, smoothed.
fn value_noise(seed: u64, x: f64, z: f64, k: i64) -> f64 {
    let (i, j) = (x.floor(), z.floor());
    let (u, v) = (x - i, z - j);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let (i, j) = (i as i64, j as i64);
    let n = |a: i64, b: i64| h(seed, [k, a, b]);
    (n(i, j) * (1.0 - u) + n(i + 1, j) * u) * (1.0 - v)
        + (n(i, j + 1) * (1.0 - u) + n(i + 1, j + 1) * u) * v
}

fn unit(a: f64, b: f64) -> (f64, f64) {
    let l = (a * a + b * b).sqrt();
    if l == 0.0 {
        (1.0, 0.0)
    } else {
        (a / l, b / l)
    }
}

/// The direction the rock cracks in at `(x, z)`: turns over some 5 km.
fn joint(seed: u64, x: f64, z: f64) -> (f64, f64) {
    unit(
        value_noise(seed, x / 5000.0, z / 5000.0, 11) - 0.5,
        value_noise(seed, x / 5000.0, z / 5000.0, 12) - 0.5,
    )
}

/// One point of a crack's line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) z: f64,
    /// Half width, blocks.
    pub(crate) half: f64,
    /// Depth under the ground, blocks.
    pub(crate) depth: f64,
}

/// What the nearest point of a crack's line says of a column.
#[derive(Clone, Copy)]
struct Nearest {
    d: f64,
    half: f64,
    depth: f64,
    /// How far along the line, blocks.
    at: f64,
    /// Which side of the line the column lies.
    left: bool,
}

/// One crack: its points from one end to the other, and the box that holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crack {
    pub(crate) points: Vec<Point>,
    /// Which crack it is: what its ledges are hashed by.
    key: i64,
    /// The length of the line up to each point, blocks.
    arc: Vec<f64>,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl Crack {
    fn new(key: [i64; 4], points: Vec<Point>) -> Self {
        let key = key[0].wrapping_mul(73_856_093)
            ^ key[1].wrapping_mul(19_349_663)
            ^ key[2].wrapping_mul(83_492_791)
            ^ key[3].wrapping_mul(2_654_435_761);
        let mut arc = vec![0.0];
        for w in points.windows(2) {
            let last = arc[arc.len() - 1];
            arc.push(last + ((w[1].x - w[0].x).powi(2) + (w[1].z - w[0].z).powi(2)).sqrt());
        }
        let widest = points.iter().map(|p| p.half).fold(0.0, f64::max) + 2.0;
        let fold = |f: fn(f64, f64) -> f64, init: f64, g: fn(&Point) -> f64| {
            points.iter().map(g).fold(init, f)
        };
        Self {
            lo: [
                fold(f64::min, f64::MAX, |p| p.x) - widest,
                fold(f64::min, f64::MAX, |p| p.z) - widest,
            ],
            hi: [
                fold(f64::max, f64::MIN, |p| p.x) + widest,
                fold(f64::max, f64::MIN, |p| p.z) + widest,
            ],
            points,
            key,
            arc,
        }
    }

    /// The box that holds the crack and its walls, as columns: `(lo, hi)`.
    pub(crate) fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        (
            [self.lo[0].floor() as i32, self.lo[1].floor() as i32],
            [self.hi[0].ceil() as i32, self.hi[1].ceil() as i32],
        )
    }

    /// The widest half width and the greatest depth, in the middle.
    pub(crate) fn widest(&self) -> (f64, f64) {
        let w = self.points.iter().map(|p| p.half).fold(0.0, f64::max);
        let d = self.points.iter().map(|p| p.depth).fold(0.0, f64::max);
        (w, d)
    }

    /// The point of the line nearest `(px, pz)`: its distance, and the half
    /// width and depth there.
    fn nearest(&self, px: f64, pz: f64) -> Option<Nearest> {
        if px < self.lo[0] || px > self.hi[0] || pz < self.lo[1] || pz > self.hi[1] {
            return None;
        }
        let mut best: Option<Nearest> = None;
        for (i, pair) in self.points.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let (qx, qz) = (px - a.x, pz - a.z);
            let t = ((qx * ex + qz * ez) / (ex * ex + ez * ez)).clamp(0.0, 1.0);
            let (dx, dz) = (qx - ex * t, qz - ez * t);
            let d = (dx * dx + dz * dz).sqrt();
            if best.is_none_or(|n| d < n.d) {
                best = Some(Nearest {
                    d,
                    half: a.half + (b.half - a.half) * t,
                    depth: a.depth + (b.depth - a.depth) * t,
                    at: self.arc[i] + (self.arc[i + 1] - self.arc[i]) * t,
                    left: ex * qz - ez * qx > 0.0,
                });
            }
        }
        best
    }
}

/// Where a cell's set is, if it holds one: its middle.
fn set_middle(seed: u64, ci: i64, cj: i64) -> Option<(f64, f64)> {
    if h(seed, [1, ci, cj]) > SET_SHARE {
        return None;
    }
    let c = f64::from(CELL);
    Some((
        (ci as f64 + 0.15 + 0.7 * h(seed, [3, ci, cj])) * c,
        (cj as f64 + 0.15 + 0.7 * h(seed, [4, ci, cj])) * c,
    ))
}

/// One arm of a crack: from `start` along `dir` for `length` blocks of path, as
/// **straight runs of uneven length that meet at corners** (a crack is rock that
/// split, not a trench that was dug): each run leans off `dir` by a hashed
/// amount, and the side changes at most corners, so the line zigzags and keeps
/// its way. Returns the corners, `start` first. `key` names the hash streams.
///
/// The depth is `depth` over the first `flat` of the arm and rises evenly to the
/// ground at its end; the half width pinches and opens corner by corner
/// (`0.45` to `1.0` of `half`) and narrows to a path over the last runs.
fn arm(
    seed: u64,
    key: [i64; 4],
    start: Point,
    dir: (f64, f64),
    length: f64,
    flat: f64,
) -> Vec<Point> {
    let (mut x, mut z) = (start.x, start.z);
    let mut side = if h(seed, [19, key[0], key[1], key[2], key[3]]) < 0.5 {
        1.0
    } else {
        -1.0
    };
    let mut travelled = 0.0;
    let mut out = vec![start];
    let mut s = 0i64;
    while travelled < length - 1e-9 {
        let hs = |tag: i64| h(seed, [tag, key[0], key[1], key[2], key[3] * 64 + s]);
        let run = (RUN.0 + RUN.1 * hs(14)).min(length - travelled);
        let lean = if mutant() == 4 { 0.0 } else { LEAN.0 + LEAN.1 * hs(15) };
        if hs(16) < SIDE_CHANGE {
            side = -side;
        }
        let (ex, ez) = unit(dir.0 - dir.1 * side * lean, dir.1 + dir.0 * side * lean);
        x += ex * run;
        z += ez * run;
        travelled += run;
        let left = length - travelled;
        let f = if left <= 1e-9 {
            0.0
        } else {
            ((1.0 - travelled / length) / (1.0 - flat)).min(1.0)
        };
        let narrow = NARROW_ENDS.0 + NARROW_ENDS.1 * (left / NARROW_LENGTH).min(1.0);
        out.push(Point {
            x,
            z,
            half: if mutant() == 3 { start.half * (PINCH.0 + PINCH.1 * hs(17)) * narrow } else { (start.half * (PINCH.0 + PINCH.1 * hs(17)) * narrow).max(MIN_HALF_WIDTH) },
            depth: start.depth * f,
        });
        s += 1;
    }
    out
}

/// The direction of the run from corner `i` of `points` to the next.
fn run_dir(points: &[Point], i: usize) -> (f64, f64) {
    let (a, b) = (points[i], points[i + 1]);
    unit(b.x - a.x, b.z - a.z)
}

/// The cracks of the set of cell `(ci, cj)`, whose middle is `(cx, cz)`: the
/// cracks themselves, and the side cracks and forks that leave them.
fn set_of(seed: u64, ci: i64, cj: i64, (cx, cz): (f64, f64)) -> Vec<Crack> {
    let n = 1 + (h(seed, [2, ci, cj]) * 3.0) as i64;
    let (mut jx, mut jz) = joint(seed, cx, cz);
    if h(seed, [5, ci, cj]) < 0.25 {
        // The other joint: across.
        (jx, jz) = unit(jx * 0.35 - jz, jz * 0.35 + jx);
    }
    let mut out = Vec::new();
    for k in 0..n {
        let off = if k == 0 {
            0.0
        } else {
            (SET_GAP.0 + SET_GAP.1 * h(seed, [6, ci, cj, k])) * if k == 1 { 1.0 } else { -1.0 }
        };
        let along = (h(seed, [7, ci, cj, k]) - 0.5) * SET_ALONG;
        let (mx, mz) = (cx - jz * off + jx * along, cz + jx * off + jz * along);
        // A set is not a ruler: the others lean off the first one's direction.
        let lean = if k == 0 {
            0.0
        } else {
            (h(seed, [18, ci, cj, k]) - 0.5) * 2.0 * SET_LEAN
        };
        let (dx, dz) = unit(jx - jz * lean, jz + jx * lean);
        let big = h(seed, [8, ci, cj, k]);
        let sibling = if k == 0 { 1.0 } else { SIBLING };
        let w0 = ((HALF_WIDTH.0 + HALF_WIDTH.1 * big * big) * sibling).max(MIN_HALF_WIDTH);
        let depth = DEPTH.0 + DEPTH.1 * w0 + DEPTH.2 * h(seed, [9, ci, cj, k]);
        let length = 12.0
            * (3 + (9.99 * (0.25 + 0.75 * big) * (0.6 + 0.4 * h(seed, [10, ci, cj, k]))) as i64)
                as f64;
        let mid = Point {
            x: mx,
            z: mz,
            half: w0,
            depth,
        };
        let tag = |t: i64| [ci, cj, k, t];
        let mut back = arm(seed, tag(1), mid, (-dx, -dz), length, 0.5);
        back.reverse();
        let mut pts = back;
        pts.extend(
            arm(seed, tag(2), mid, (dx, dz), length, 0.5)
                .into_iter()
                .skip(1),
        );
        // Side cracks: from a corner in the middle 60%, to one side.
        if w0 > SIDE_FROM && mutant() != 5 {
            let count = 1 + (h(seed, [20, ci, cj, k]) < SECOND_SIDE) as i64;
            for m in 0..count {
                let hs = |tag: i64| h(seed, [tag, ci, cj, k, m]);
                let last = pts.len() - 2;
                let at = ((pts.len() as f64 * (0.2 + 0.6 * hs(21))) as usize).clamp(1, last);
                let from = pts[at];
                let d = run_dir(&pts, at);
                let side = if hs(22) < 0.5 { 1.0 } else { -1.0 };
                let tan = SIDE_TAN.0 + SIDE_TAN.1 * hs(23);
                let dir = unit(d.0 - d.1 * side * tan, d.1 + d.0 * side * tan);
                let len = SIDE_LENGTH.0 + SIDE_LENGTH.1 * hs(24);
                let start = Point {
                    half: (from.half * SIDE_HALF).max(MIN_HALF_WIDTH),
                    depth: from.depth * SIDE_DEPTH,
                    ..from
                };
                out.push(Crack::new(
                    [ci, cj, k, 30 + m],
                    arm(seed, [ci, cj, k, 30 + m], start, dir, len, 0.0),
                ));
            }
        }
        // A fork: the last run of one end splits in two thin ones.
        if h(seed, [25, ci, cj, k]) < FORK_SHARE && mutant() != 6 {
            let at_front = h(seed, [26, ci, cj, k]) < 0.5;
            let (from, d) = if at_front {
                (pts[1], {
                    let (ex, ez) = run_dir(&pts, 0);
                    (-ex, -ez)
                })
            } else {
                let l = pts.len() - 2;
                (pts[l], run_dir(&pts, l))
            };
            let side = if h(seed, [27, ci, cj, k]) < 0.5 {
                1.0
            } else {
                -1.0
            };
            let dir = unit(d.0 - d.1 * side * FORK_TAN, d.1 + d.0 * side * FORK_TAN);
            let start = Point {
                half: MIN_HALF_WIDTH,
                depth: from.depth * SIDE_DEPTH,
                ..from
            };
            let len = RUN.0 + RUN.1 * h(seed, [28, ci, cj, k]);
            out.push(Crack::new(
                [ci, cj, k, 40],
                arm(seed, [ci, cj, k, 40], start, dir, len, 0.0),
            ));
        }
        out.push(Crack::new([ci, cj, k, 0], pts));
    }
    out
}

/// The cracks within reach of an area of columns, asked once for it (a tile
/// asks them once, as it asks the river lines: a column then pays nothing
/// where none runs).
#[derive(Clone, Debug)]
pub(crate) struct Cracks {
    seed: u64,
    cracks: Vec<Crack>,
    /// The area the cracks were asked for, blocks, inclusive.
    min: [i32; 2],
    max: [i32; 2],
}

impl Cracks {
    /// The cracks that may cut a column of `[min, max]` (blocks, inclusive)
    /// or stand within [`MARGIN`] of one.
    pub(crate) fn over(seed: u64, min: [i32; 2], max: [i32; 2]) -> Self {
        let mut cracks = Vec::new();
        let cell = |v: i32, by: i32| i64::from((v + by).div_euclid(CELL));
        for cj in cell(min[1], -reach())..=cell(max[1], reach()) {
            for ci in cell(min[0], -reach())..=cell(max[0], reach()) {
                let Some((cx, cz)) = set_middle(seed, ci, cj) else {
                    continue;
                };
                // The set's middle must be within reach of the area at all.
                let r = f64::from(reach());
                if cx < f64::from(min[0]) - r
                    || cx > f64::from(max[0]) + r
                    || cz < f64::from(min[1]) - r
                    || cz > f64::from(max[1]) + r
                {
                    continue;
                }
                for crack in set_of(seed, ci, cj, (cx, cz)) {
                    let m = f64::from(MARGIN);
                    if crack.hi[0] >= f64::from(min[0]) - m
                        && crack.lo[0] <= f64::from(max[0] + 1) + m
                        && crack.hi[1] >= f64::from(min[1]) - m
                        && crack.lo[1] <= f64::from(max[1] + 1) + m
                    {
                        cracks.push(crack);
                    }
                }
            }
        }
        Self {
            seed,
            cracks,
            min,
            max,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.cracks.is_empty()
    }

    pub(crate) fn cracks(&self) -> &[Crack] {
        &self.cracks
    }

    /// Whether `(x, z)` is a column of the area the cracks were asked for:
    /// only those are answered from here.
    pub(crate) fn contains(&self, x: i32, z: i32) -> bool {
        (self.min[0]..=self.max[0]).contains(&x) && (self.min[1]..=self.max[1]).contains(&z)
    }

    /// **The floor of the column `(x, z)`**: the highest block no crack has
    /// taken, `surface` where none runs. `river_near` is asked, once, only of a
    /// column a crack reaches: how far the nearest wet river's edge is, blocks
    /// (`f64::MAX` if none), `0` or less for water in the column itself.
    pub(crate) fn floor(&self, x: i32, z: i32, surface: i32, river_near: &dyn Fn() -> f64) -> i32 {
        if self.cracks.is_empty() || mutant() == 8 || surface < SEA_LEVEL + if mutant() == 9 { 0 } else { ABOVE_SEA } {
            return surface;
        }
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let mut cut = 0.0_f64;
        let mut dry = None;
        for crack in &self.cracks {
            let Some(Nearest {
                d,
                half,
                depth,
                at,
                left,
            }) = crack.nearest(px, pz)
            else {
                continue;
            };
            // Never narrower than the line's own: a floor of one path stays one.
            let half = half + WALL_ROUGH * h(self.seed, [31, i64::from(x >> 1), i64::from(z >> 1)]);
            if half <= 0.0 || d >= half {
                continue;
            }
            let q = d / half;
            let q2 = q * q;
            // The floor stays smooth; the wall is rough.
            let rough = 0.9 + 0.2 * h(self.seed, [32, i64::from(x), i64::from(z)]);
            let wall = ((q - SMOOTH_FLOOR) / (1.0 - SMOOTH_FLOOR)).clamp(0.0, 1.0);
            let mut here = depth * (1.0 - q2 * q2) * (1.0 + (rough - 1.0) * wall);
            if q > LEDGE_FROM && mutant() != 7 {
                // The outer quarter of a wall stops short, by a hash that holds
                // over a few blocks of length and differs by side: ledges.
                let long = LEDGE_LENGTH.0
                    + (LEDGE_LENGTH.1 - LEDGE_LENGTH.0) * h(self.seed, [33, crack.key]);
                let run = (at / long).floor() as i64;
                let reach = LEDGE_REACH.0
                    + (LEDGE_REACH.1 - LEDGE_REACH.0)
                        * h(self.seed, [34, crack.key, run, i64::from(left)]);
                here = here.min(depth * reach);
            }
            let scale = *dry.get_or_insert_with(|| {
                if mutant() == 10 { 1.0 } else { ((river_near() - RIVER_CLEAR) / (RIVER_FULL - RIVER_CLEAR)).clamp(0.0, 1.0) }
            });
            cut = cut.max(here * scale);
        }
        let blocks = (cut + 0.5).floor() as i32;
        if blocks == 0 {
            return surface;
        }
        (surface - blocks)
            .max(SEA_LEVEL + FLOOR_ABOVE_SEA)
            .min(surface)
    }

    /// Whether `(x, z)` lies within `margin` blocks of a crack's edge, or in
    /// it: where no tree stands and nobody spawns. A line, not its depth, so
    /// conservative at the ends.
    pub(crate) fn near(&self, x: i32, z: i32, margin: i32) -> bool {
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        self.cracks.iter().any(|c| {
            c.nearest(px, pz)
                .is_some_and(|n| n.d < n.half + WALL_ROUGH + f64::from(margin))
        })
    }

    /// How many sets have their middle in `[min, max]` (blocks): what the
    /// density is measured by, apart from the cracks' own shapes.
    pub(crate) fn sets_in(seed: u64, min: [i32; 2], max: [i32; 2]) -> usize {
        let cell = |v: i32| i64::from(v.div_euclid(CELL));
        let inside = |(x, z): (f64, f64)| {
            x >= f64::from(min[0])
                && x <= f64::from(max[0])
                && z >= f64::from(min[1])
                && z <= f64::from(max[1])
        };
        (cell(min[1])..=cell(max[1]))
            .flat_map(|cj| (cell(min[0])..=cell(max[0])).map(move |ci| (ci, cj)))
            .filter_map(|(ci, cj)| set_middle(seed, ci, cj))
            .filter(|&m| inside(m))
            .count()
    }

    /// The cracks of the sets whose middles lie within `radius` of
    /// `(x, z)`: what a test or a place finds a wide crack by (never a scan of
    /// columns).
    pub(crate) fn around(seed: u64, x: i32, z: i32, radius: i32) -> Self {
        let mut all = Self::over(seed, [x - radius, z - radius], [x + radius, z + radius]);
        all.cracks.retain(|c| {
            c.points.iter().any(|p| {
                (p.x - f64::from(x)).abs() <= f64::from(radius)
                    && (p.z - f64::from(z)).abs() <= f64::from(radius)
            })
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u64 = 0x5EED_CAFE;

    fn many(n: i32) -> Vec<(i64, i64, (f64, f64), Vec<Crack>)> {
        let mut out = Vec::new();
        for cj in -n..n {
            for ci in -n..n {
                if let Some(m) = set_middle(SEED, i64::from(ci), i64::from(cj)) {
                    out.push((
                        i64::from(ci),
                        i64::from(cj),
                        m,
                        set_of(SEED, i64::from(ci), i64::from(cj), m),
                    ));
                }
            }
        }
        out
    }

    #[test]
    fn a_set_holds_one_to_three_cracks_and_a_share_of_cells_have_one() {
        let sets = many(40);
        let share = sets.len() as f64 / 6400.0;
        assert!((0.40..=0.50).contains(&share), "{share}");
        for (.., cracks) in &sets {
            // One to three cracks, and the side cracks and forks that leave them.
            assert!(!cracks.is_empty() && cracks.len() <= 3 * 4);
        }
    }

    #[test]
    fn cracks_stay_within_reach() {
        for (_, _, (cx, cz), cracks) in many(30) {
            for c in cracks {
                for p in &c.points {
                    let (dx, dz) = ((p.x - cx).abs(), (p.z - cz).abs());
                    assert!(
                        dx.max(dz) + p.half < f64::from(REACH),
                        "{dx} {dz} {}",
                        p.half
                    );
                }
            }
        }
    }

    #[test]
    fn a_crack_is_at_most_290_blocks_long_and_never_narrower_than_a_path() {
        for (.., cracks) in many(30) {
            for c in cracks {
                let n = c.points.len() - 1;
                let length: f64 = c
                    .points
                    .windows(2)
                    .map(|p| ((p[1].x - p[0].x).powi(2) + (p[1].z - p[0].z).powi(2)).sqrt())
                    .sum();
                // A crack of the set: 70 to 290; a side crack or a fork: 6 to 80.
                assert!((6.0..=290.0 + 1e-6).contains(&length), "{length}");
                assert!(c.points.iter().all(|p| p.half >= MIN_HALF_WIDTH));
                let (w, d) = c.widest();
                assert!((MIN_HALF_WIDTH..=3.5 + 1e-9).contains(&w), "{w}");
                assert!(d <= 9.0 + 9.5 * 3.5 + 6.0 + 1e-9, "{d}");
                // Ends on the ground.
                assert!(c.points[n].depth == 0.0 || c.points[0].depth == 0.0);
            }
        }
    }

    #[test]
    fn a_tile_and_a_single_column_ask_the_same_cracks() {
        let big = Cracks::over(SEED, [-1000, -1000], [1000, 1000]);
        for (x, z) in [(300, 300), (-640, 17), (2534, 591)] {
            let one = Cracks::over(SEED, [x, z], [x, z]);
            assert_eq!(
                one.floor(x, z, 100, &|| f64::MAX),
                Cracks::over(SEED, [x - 9, z - 9], [x + 9, z + 9]).floor(x, z, 100, &|| f64::MAX)
            );
            let area = Cracks::over(SEED, [x - 20, z - 20], [x + 20, z + 20]);
            let far = || f64::MAX;
            for dz in -3..3 {
                for dx in -3..3 {
                    let (x, z) = (x + dx * 5, z + dz * 5);
                    if big.contains(x, z) {
                        assert_eq!(big.floor(x, z, 100, &far), area.floor(x, z, 100, &far));
                    }
                }
            }
        }
    }

    #[test]
    fn a_crack_turns_at_its_corners() {
        // The corners of a crack leave the straight line between its ends by
        // blocks: kinks, not a ruler.
        let (mut bent, mut total) = (0, 0);
        for (.., cracks) in many(20) {
            for c in cracks.iter().filter(|c| c.points.len() >= 8) {
                let (a, b) = (c.points[0], c.points[c.points.len() - 1]);
                let (dx, dz) = unit(b.x - a.x, b.z - a.z);
                let off = c
                    .points
                    .iter()
                    .map(|p| ((p.x - a.x) * dz - (p.z - a.z) * dx).abs())
                    .fold(0.0, f64::max);
                total += 1;
                bent += (off >= 3.0) as u32;
            }
        }
        assert!(
            total > 400 && bent * 10 >= total * 8,
            "{bent} of {total} cracks leave their chord by 3 blocks"
        );
    }

    #[test]
    fn a_set_has_side_cracks_and_forks() {
        // Per set: 1 to 3 cracks (2 on average), a side crack or two on each
        // that is wider than 1.3 (about 61% of them), and a fork on one in
        // three: about 4 cracks a set (4.05 measured); 2.7 without the side
        // cracks and 3.4 without the forks.
        let sets = many(30);
        let n: usize = sets.iter().map(|(.., c)| c.len()).sum();
        let per = n as f64 / sets.len() as f64;
        assert!((3.6..=4.5).contains(&per), "{per} cracks a set");
    }

    #[test]
    fn a_walls_outer_quarter_has_ledges() {
        // Alone on flat ground (a surface of 100), a column beyond three
        // quarters of the half width reaches 45 to 85% of the depth there; the
        // reach differs from run to run along the wall.
        let all = Cracks::over(SEED, [-3000, -3000], [3000, 3000]);
        let wide = all.cracks().iter().filter(|c| c.widest().0 >= 2.5).take(6);
        let (mut seen, mut reaches) = (0, std::collections::BTreeSet::new());
        for crack in wide {
            let (lo, hi) = crack.bounds();
            let alone = Cracks {
                seed: SEED,
                cracks: vec![crack.clone()],
                min: lo,
                max: hi,
            };
            for z in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let Some(n) = crack.nearest(f64::from(x) + 0.5, f64::from(z) + 0.5) else {
                        continue;
                    };
                    let half =
                        n.half + WALL_ROUGH * h(SEED, [31, i64::from(x >> 1), i64::from(z >> 1)]);
                    let q = n.d / half;
                    if q <= LEDGE_FROM + 0.02 || q >= 1.0 || n.depth < 10.0 {
                        continue;
                    }
                    let cut = f64::from(100 - alone.floor(x, z, 100, &|| f64::MAX));
                    assert!(
                        cut <= n.depth * LEDGE_REACH.1 + 0.5 + 1e-9,
                        "cut {cut} of {} at q {q}",
                        n.depth
                    );
                    seen += 1;
                    reaches.insert((cut / n.depth * 10.0) as i32);
                }
            }
        }
        assert!(
            seen > 100 && reaches.len() >= 3,
            "{seen} wall columns, reaches {reaches:?}"
        );
    }
}
