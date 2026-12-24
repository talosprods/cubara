//! Summits that stand alone, and patches of steep hills (#357, `docs/MOUNTAINS.md` §8.1).
//!
//! Ranges, rings and plain land change over tens of kilometres, so a walk of hours
//! sees one kind of ground and no goal. Two more reasons for land to be steep fill
//! that in, both as every other one is: a larger number for the climb, so the
//! mountain, its rivers and the way up all come from the one rule.
//!
//! - **A summit** is a round place where map levels 1 to 3 climb steeply, the more
//!   so the nearer its middle. Its middle is a node of map level 1, which is where
//!   the climb gives the land its height.
//! - **A patch of steep hills** is where a slow noise is high: map levels 2 and 3
//!   climb steeply there, which makes the hills themselves steep and leaves the
//!   height of the country alone.
//!
//! PROVISIONAL, all numbers: ours, until the owner has seen them.

use super::gradient::{clamp01, gradient_noise};
use super::hashing::{hash, hi01, lo01};
use super::lattice::node_position;
use super::{LEVELS, SPACING};
use crate::worldgen::salts;

/// One place for a summit in each square cell this wide, blocks.
pub const CELL: f64 = 30_000.0;
/// The share of the cells that have one.
const CHANCE: f64 = 0.6;
/// The radius of the least and the largest summit, blocks. The square of the draw
/// goes between them: large ones are rare.
pub const RADIUS: [f64; 2] = [3_000.0, 5_000.0];
/// How steep a summit's middle is, per map level (as `YOUNG` of the ranges). Map
/// level 0 has no part: a summit is smaller than one of its nodes.
///
/// **Map level 3 climbs twice as steeply as map level 2, or more**, as in the ranges.
/// Where it does not, a node's cheapest climb starts at a low river far off and not at
/// the high one beside it, and a region depends on more nodes than its window holds: at
/// 0.7, 1.1 and 1.2 one region in seven on a summit came out other than from a larger
/// window (`the_same_nodes_from_two_windows_with_summits`).
pub const SUMMIT: [f64; LEVELS] = [0.0, 0.6, 0.85, 1.8];
const _: () = assert!(SUMMIT[3] >= 2.0 * SUMMIT[2] && HILLS[3] >= 2.0 * HILLS[2]);
/// The share of the radius that is as steep as the middle.
const CORE: f64 = 0.05;
/// How far a noise bends a summit's foot in and out, as a share of the distance.
const BEND: f64 = 0.4;
/// No summit reaches further than this many radii: the noise lies within -1 and 1.
const REACH: f64 = 1.0 / (1.0 - BEND);

/// The size of the patches of steep hills, blocks.
const HILLS_SIZE: f64 = 6_000.0;
/// Where the noise begins to make the hills steeper, and where it is done.
const HILLS_FROM: f64 = 0.18;
const HILLS_WHOLE: f64 = 0.34;
/// How steep such hills are, per map level.
pub const HILLS: [f64; LEVELS] = [0.0, 0.0, 0.25, 0.8];

/// A summit that stands alone: its middle and its radius, blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summit {
    pub x: f64,
    pub z: f64,
    pub radius: f64,
}

/// The summit of cell `(i, j)`, if it has one: a function of the seed and the cell.
pub fn summit(seed: u64, i: i64, j: i64) -> Option<Summit> {
    let h = hash(seed + salts::SUMMIT, i, j);
    if lo01(h >> 23) >= CHANCE {
        return None;
    }
    let (x, z) = ((i as f64 + lo01(h)) * CELL, (j as f64 + hi01(h)) * CELL);
    let spacing = SPACING[1];
    let node = |v: f64| (v / spacing).floor() as i64;
    let (x, z) = node_position(seed, 1, node(x), node(z), spacing);
    let t = lo01(h >> 11);
    let radius = RADIUS[0] + (RADIUS[1] - RADIUS[0]) * t * t;
    Some(Summit { x, z, radius })
}

/// How far a place lies up a summit, 0 off it to 1 in the middle.
pub fn summit_weight(seed: u64, x: f64, z: f64) -> f64 {
    // A summit reaches less than half a cell, so only the cells on the near side of
    // the place's own can have one that covers it.
    let near = |v: f64| {
        let c = v / CELL;
        let first = (c - 0.5).floor() as i64;
        [first, first + 1]
    };
    let mut most = 0.0f64;
    for j in near(z) {
        for i in near(x) {
            let Some(s) = summit(seed, i, j) else {
                continue;
            };
            let (dx, dz, r) = (x - s.x, z - s.z, s.radius);
            let d = (dx * dx + dz * dz).sqrt() / r;
            if d >= REACH {
                continue;
            }
            let bend = gradient_noise(seed + salts::SUMMIT_FOOT, x / r * 1.7, z / r * 1.7);
            let d = d * (1.0 + BEND * bend);
            most = most.max(smooth((1.0 - d) / (1.0 - CORE)));
        }
    }
    most
}

/// How far a place lies in a patch of steep hills, 0 to 1.
pub fn hills_weight(seed: u64, x: f64, z: f64) -> f64 {
    let n = gradient_noise(seed + salts::STEEP_HILLS, x / HILLS_SIZE, z / HILLS_SIZE);
    smooth((n - HILLS_FROM) / (HILLS_WHOLE - HILLS_FROM))
}

/// The steepness `s` of map level `level` at a place, raised where a summit or steep
/// hills ask for more; never lowered. `shore` is the part of a steepness the
/// distance to the sea leaves.
pub(super) fn raised(seed: u64, level: usize, x: f64, z: f64, shore: f64, s: f64) -> f64 {
    let up = |s: f64, weight: f64, most: f64| s + weight * (most * shore - s).max(0.0);
    let mut s = s;
    if SUMMIT[level] > 0.0 {
        s = up(s, summit_weight(seed, x, z), SUMMIT[level]);
    }
    if HILLS[level] > 0.0 {
        s = up(s, hills_weight(seed, x, z), HILLS[level]);
    }
    s
}

fn smooth(x: f64) -> f64 {
    let t = clamp01(x);
    t * t * (3.0 - 2.0 * t)
}
