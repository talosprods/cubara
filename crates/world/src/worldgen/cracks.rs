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
//! four runs across it). A crack is a line of steps of [`STEP`] blocks from its
//! middle both ways, turning a little at each. It is widest and deepest in the
//! middle and rises evenly to the ground over the outer half of each arm.
//! Across, its depth is `depth * (1 - q^4)` with `q` the distance over the half
//! width: steep walls and a floor in the middle.

use super::SEA_LEVEL;

// ---- The numbers. All of them *chosen, not derived* (the lead's, 2026-12-16,
// from the prototype that drew them), in one block so that one reads them
// together.

/// Cells the land is cut in, blocks.
const CELL: i32 = 640;
/// The share of cells that hold a set of cracks.
const SET_SHARE: f64 = 0.45;
/// A crack is a line of steps this long, blocks.
const STEP: f64 = 12.0;
/// Spacing of the cracks of a set, across: 24 to 70 blocks.
const SET_GAP: (f64, f64) = (24.0, 46.0);
/// How far along the set's direction a crack of a set is shifted at most: +-55.
const SET_ALONG: f64 = 110.0;
/// Half width in the middle: this much plus this much times the square of a
/// hash (most are narrow), blocks.
const HALF_WIDTH: (f64, f64) = (0.9, 2.6);
/// A second or third crack of a set is this much narrower.
const SIBLING: f64 = 0.7;
/// No crack is narrower than this, half width, blocks: its floor is one path.
const MIN_HALF_WIDTH: f64 = 1.0;
/// Depth in the middle: this much, plus this much times the half width, plus
/// up to this much more, blocks.
const DEPTH: (f64, f64, f64) = (9.0, 9.5, 6.0);
/// How rough a wall is: its half width shifts by up to half this per 2 x 2
/// columns, blocks. (The floor, `q < 0.5`, stays smooth.)
const WALL_ROUGH: f64 = 0.7;
/// Where a crack's wall starts to be rough, as a fraction of the half width.
const SMOOTH_FLOOR: f64 = 0.5;
/// The farthest a crack's point lies from the middle of its cell's set, plus
/// its widest half width, blocks: what a query looks out to (verified by
/// `cracks_stay_within_reach`).
const REACH: i32 = 260;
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

/// One crack: its points from one end to the other, and the box that holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crack {
    pub(crate) points: Vec<Point>,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl Crack {
    fn new(points: Vec<Point>) -> Self {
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
    fn nearest(&self, px: f64, pz: f64) -> Option<(f64, f64, f64)> {
        if px < self.lo[0] || px > self.hi[0] || pz < self.lo[1] || pz > self.hi[1] {
            return None;
        }
        let mut best: Option<(f64, f64, f64)> = None;
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let (qx, qz) = (px - a.x, pz - a.z);
            let t = ((qx * ex + qz * ez) / (ex * ex + ez * ez)).clamp(0.0, 1.0);
            let (dx, dz) = (qx - ex * t, qz - ez * t);
            let d = (dx * dx + dz * dz).sqrt();
            if best.is_none_or(|(bd, _, _)| d < bd) {
                best = Some((d, a.half + (b.half - a.half) * t, a.depth + (b.depth - a.depth) * t));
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

/// The cracks of the set of cell `(ci, cj)`, whose middle is `(cx, cz)`.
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
        let big = h(seed, [8, ci, cj, k]);
        let sibling = if k == 0 { 1.0 } else { SIBLING };
        let w0 = ((HALF_WIDTH.0 + HALF_WIDTH.1 * big * big) * sibling).max(MIN_HALF_WIDTH);
        let depth = DEPTH.0 + DEPTH.1 * w0 + DEPTH.2 * h(seed, [9, ci, cj, k]);
        let steps = 3 + (9.99 * (0.25 + 0.75 * big) * (0.6 + 0.4 * h(seed, [10, ci, cj, k]))) as i64;
        let mut pts: Vec<Point> = Vec::new();
        for side in [1i64, -1] {
            let (mut x, mut z) = (mx, mz);
            let (dx, dz) = (jx * side as f64, jz * side as f64);
            let mut turn = 0.0;
            for s in 0..=steps {
                let t = s as f64 / steps as f64;
                // Whole in the middle, up to the ground over the outer half.
                let f = (2.0 * (1.0 - t)).min(1.0);
                let rough = 0.75 + 0.25 * h(seed, [12, ci, cj, k, side, s]);
                let p = Point {
                    x,
                    z,
                    half: (w0 * (0.35 + 0.65 * f) * rough).max(MIN_HALF_WIDTH),
                    depth: depth * f,
                };
                if side == 1 {
                    pts.push(p);
                } else if s > 0 {
                    pts.insert(0, p);
                }
                turn = 0.45 * turn + 0.75 * (h(seed, [13, ci, cj, k, side, s]) - 0.5);
                let (ex, ez) = unit(dx - dz * turn, dz + dx * turn);
                x += ex * STEP;
                z += ez * STEP;
            }
        }
        out.push(Crack::new(pts));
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
        for cj in cell(min[1], -REACH)..=cell(max[1], REACH) {
            for ci in cell(min[0], -REACH)..=cell(max[0], REACH) {
                let Some((cx, cz)) = set_middle(seed, ci, cj) else {
                    continue;
                };
                // The set's middle must be within reach of the area at all.
                let r = f64::from(REACH);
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
        Self { seed, cracks, min, max }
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
        if self.cracks.is_empty() || surface < SEA_LEVEL + ABOVE_SEA {
            return surface;
        }
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let mut cut = 0.0_f64;
        let mut dry = None;
        for crack in &self.cracks {
            let Some((d, half, depth)) = crack.nearest(px, pz) else {
                continue;
            };
            let half = half + WALL_ROUGH * (h(self.seed, [31, i64::from(x >> 1), i64::from(z >> 1)]) - 0.5);
            if half <= 0.0 || d >= half {
                continue;
            }
            let q = d / half;
            let q2 = q * q;
            // The floor stays smooth; the wall is rough.
            let rough = 0.9 + 0.2 * h(self.seed, [32, i64::from(x), i64::from(z)]);
            let wall = ((q - SMOOTH_FLOOR) / (1.0 - SMOOTH_FLOOR)).clamp(0.0, 1.0);
            let here = depth * (1.0 - q2 * q2) * (1.0 + (rough - 1.0) * wall);
            let scale = *dry.get_or_insert_with(|| {
                ((river_near() - RIVER_CLEAR) / (RIVER_FULL - RIVER_CLEAR)).clamp(0.0, 1.0)
            });
            cut = cut.max(here * scale);
        }
        let blocks = (cut + 0.5).floor() as i32;
        if blocks == 0 {
            return surface;
        }
        (surface - blocks).max(SEA_LEVEL + FLOOR_ABOVE_SEA).min(surface)
    }

    /// Whether `(x, z)` lies within `margin` blocks of a crack's edge, or in
    /// it: where no tree stands and nobody spawns. A line, not its depth, so
    /// conservative at the ends.
    pub(crate) fn near(&self, x: i32, z: i32, margin: i32) -> bool {
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        self.cracks.iter().any(|c| {
            c.nearest(px, pz)
                .is_some_and(|(d, half, _)| d < half + WALL_ROUGH / 2.0 + f64::from(margin))
        })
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
                    out.push((i64::from(ci), i64::from(cj), m, set_of(SEED, i64::from(ci), i64::from(cj), m)));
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
            assert!((1..=3).contains(&cracks.len()));
        }
    }

    #[test]
    fn cracks_stay_within_reach() {
        for (_, _, (cx, cz), cracks) in many(30) {
            for c in cracks {
                for p in &c.points {
                    let (dx, dz) = ((p.x - cx).abs(), (p.z - cz).abs());
                    assert!(dx.max(dz) + p.half < f64::from(REACH), "{dx} {dz} {}", p.half);
                }
            }
        }
    }

    #[test]
    fn a_crack_is_70_to_290_blocks_long_and_never_narrower_than_a_path() {
        for (.., cracks) in many(30) {
            for c in cracks {
                let length = (c.points.len() - 1) as f64 * STEP;
                let n = c.points.len() - 1;
                assert!((70.0..=290.0).contains(&length), "{length}");
                assert!(c.points.iter().all(|p| p.half >= MIN_HALF_WIDTH));
                let (w, d) = c.widest();
                assert!((MIN_HALF_WIDTH..=3.5 + 1e-9).contains(&w), "{w}");
                assert!(d <= 9.0 + 9.5 * 3.5 + 6.0 + 1e-9, "{d}");
                // Ends on the ground.
                assert_eq!(c.points[0].depth, 0.0);
                assert_eq!(c.points[n].depth, 0.0);
            }
        }
    }

    #[test]
    fn a_tile_and_a_single_column_ask_the_same_cracks() {
        let big = Cracks::over(SEED, [-1000, -1000], [1000, 1000]);
        for (x, z) in [(300, 300), (-640, 17), (2534, 591)] {
            let one = Cracks::over(SEED, [x, z], [x, z]);
            assert_eq!(one.floor(x, z, 100, &|| f64::MAX), Cracks::over(SEED, [x - 9, z - 9], [x + 9, z + 9]).floor(x, z, 100, &|| f64::MAX));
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
}
