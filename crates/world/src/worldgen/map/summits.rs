//! Summits that stand alone, and patches of steep hills (#357, `docs/MOUNTAINS.md` §8.1).
//!
//! Ranges, rings and plain land change over tens of kilometres, so a walk of hours
//! sees one kind of ground and no goal. Two more reasons for land to be steep fill
//! that in, both as every other one is: a larger number for the climb, so the
//! mountain, its rivers and the way up all come from the one rule.
//!
//! - **A summit** is a place, round or long, where map levels 1 to 3 climb steeply, the
//!   more so the nearer its middle. Its middle is a node of map level 1, which is where
//!   the climb gives the land its height. Every cell has one that has a place for it, and
//!   no two cells side by side have the same kind ([`KINDS`]).
//! - **A patch of steep hills** is where a slow noise is high: map levels 2 and 3
//!   climb steeply there, which makes the hills themselves steep and leaves the
//!   height of the country alone. There is none where a world starts ([`GENTLE`]).
//!
//! What stands where is [`RangeSteepness::summit`](super::steepness::RangeSteepness::summit)'s:
//! it knows the land. PROVISIONAL, all numbers: ours, until the owner has seen them.

use super::gradient::{clamp01, gradient_noise};
use super::hashing::{hash, hash3, hi01, lo01};
use super::lattice::node_position;
use super::{LEVELS, SPACING};
use crate::worldgen::salts;

/// One summit in each square cell this wide, blocks, where the cell has a place for it.
pub const CELL: f64 = 24_000.0;
/// The part of a cell along each of its sides that has no summit's middle, so that two in
/// cells side by side stand apart.
const MARGIN: f64 = 0.15;
/// How many places in a cell are tried, in their order, before it goes without.
const TRIES: i64 = 4;
/// The least the land field is where a summit stands: some 2.6 km from the sea.
pub(super) const ON_LAND: f64 = 0.02;
/// The most a range weighs there: in a range it would be one peak of many.
pub(super) const OFF_RANGES: f64 = 0.3;
/// No summit's middle lies nearer the middle of the map than this, blocks: a world starts
/// some kilometres from there, and not on the foot of a mountain.
pub(super) const OFF_THE_START: f64 = 15_000.0;

/// One kind of summit: how it looks from far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    /// The radius, blocks: of a long one the mean of its two.
    pub radius: f64,
    /// How many times as long as wide it is.
    pub long: f64,
    /// How steep, as a share of [`SUMMIT`].
    pub steep: f64,
}

/// The kinds: the great one, the horn, the long crest, the broad one, the least one.
pub const KINDS: [Kind; 5] = [
    Kind {
        radius: 5_600.0,
        long: 1.0,
        steep: 1.0,
    },
    Kind {
        radius: 3_400.0,
        long: 1.0,
        steep: 1.0,
    },
    Kind {
        radius: 4_200.0,
        long: 1.7,
        steep: 0.95,
    },
    Kind {
        radius: 5_000.0,
        long: 1.2,
        steep: 0.8,
    },
    Kind {
        radius: 3_600.0,
        long: 1.4,
        steep: 0.85,
    },
];

/// How steep the steepest summit's middle is, per map level (as `YOUNG` of the ranges). Map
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
/// No summit reaches half a cell: a place looks at the cells on its own side alone
/// ([`first_cell`]). The kinds are no steeper than [`SUMMIT`].
const _: () = {
    let mut k = 0;
    while k < KINDS.len() {
        let (r, long) = (KINDS[k].radius * REACH, KINDS[k].long);
        assert!(r * r * long < 0.25 * CELL * CELL && KINDS[k].steep <= 1.0);
        k += 1;
    }
};

/// The size of the patches of steep hills, blocks.
const HILLS_SIZE: f64 = 6_000.0;
/// Where the noise begins to make the hills steeper, and where it is done.
const HILLS_FROM: f64 = 0.18;
const HILLS_WHOLE: f64 = 0.34;
/// Where a world starts the hills are gentle: none of the steep ones within the first of
/// these of the middle of the map, all of them from the second on, blocks.
pub const GENTLE: [f64; 2] = [2_000.0, 5_000.0];
/// How steep such hills are, per map level.
pub const HILLS: [f64; LEVELS] = [0.0, 0.0, 0.25, 0.8];

/// A summit that stands alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summit {
    /// Its middle, blocks.
    pub x: f64,
    pub z: f64,
    pub kind: Kind,
    /// The way its long side runs, a unit vector.
    pub along: [f64; 2],
}

impl Summit {
    /// The kind of the summit of cell `(i, j)`: another one than in each of the eight cells
    /// round it, whose numbers here differ from its own by 1, 2 or 3 of five.
    fn kind_of(seed: u64, i: i64, j: i64) -> Kind {
        let first = (hash(seed + salts::SUMMIT, 0, 0) % KINDS.len() as u64) as i64;
        KINDS[(first + i + 2 * j).rem_euclid(KINDS.len() as i64) as usize]
    }

    /// The summits cell `(i, j)` may have, the first that has room is the one it has: a
    /// function of the seed and the cell.
    pub(super) fn tried(seed: u64, i: i64, j: i64) -> impl Iterator<Item = Self> {
        let kind = Self::kind_of(seed, i, j);
        (0..TRIES).map(move |k| {
            let h = hash3(seed + salts::SUMMIT, i, k + 1, j);
            let node = |cell: i64, at: f64| {
                let at = cell as f64 + MARGIN + (1.0 - 2.0 * MARGIN) * at;
                (at * CELL / SPACING[1]).floor() as i64
            };
            let (gx, gz) = (node(i, lo01(h)), node(j, hi01(h)));
            let (x, z) = node_position(seed, 1, gx, gz, SPACING[1]);
            let turned = hash(seed + salts::SUMMIT, gx, gz);
            let (ax, az) = (lo01(turned) - 0.5, hi01(turned) - 0.5);
            let l = (ax * ax + az * az).sqrt();
            let along = if l > 1e-3 {
                [ax / l, az / l]
            } else {
                [1.0, 0.0]
            };
            Self { x, z, kind, along }
        })
    }

    /// How far up the summit a place lies, 0 off it to 1 in the middle of a steepest one.
    pub fn weight(&self, seed: u64, x: f64, z: f64) -> f64 {
        let (dx, dz, [ax, az]) = (x - self.x, z - self.z, self.along);
        let (r, stretch) = (self.kind.radius, self.kind.long.sqrt());
        let (u, w) = ((dx * ax + dz * az) / stretch, (dz * ax - dx * az) * stretch);
        let d = (u * u + w * w).sqrt() / r;
        if d >= REACH {
            return 0.0;
        }
        let bend = gradient_noise(seed + salts::SUMMIT_FOOT, x / r * 1.7, z / r * 1.7);
        let d = d * (1.0 + BEND * bend);
        self.kind.steep * smooth((1.0 - d) / (1.0 - CORE))
    }
}

/// The first of the two cells along an axis whose summits can cover a place at `v`: those
/// on the near side of its own.
pub(super) fn first_cell(v: f64) -> i64 {
    (v / CELL - 0.5).floor() as i64
}

/// How far a place lies in a patch of steep hills, 0 to 1.
pub fn hills_weight(seed: u64, x: f64, z: f64) -> f64 {
    let n = gradient_noise(seed + salts::STEEP_HILLS, x / HILLS_SIZE, z / HILLS_SIZE);
    let off_the_start = ((x * x + z * z).sqrt() - GENTLE[0]) / (GENTLE[1] - GENTLE[0]);
    smooth((n - HILLS_FROM) / (HILLS_WHOLE - HILLS_FROM)) * smooth(off_the_start)
}

/// The steepness `s` of map level `level` where a summit asks for the share `peak` of its
/// steepest and steep hills for the share `hills` of theirs: raised, never lowered. `shore`
/// is the part of a steepness the distance to the sea leaves.
pub(super) fn raised(level: usize, shore: f64, s: f64, peak: f64, hills: f64) -> f64 {
    let up = |s: f64, share: f64, most: f64| s + share * (most * shore - s).max(0.0);
    up(up(s, peak, SUMMIT[level]), hills, HILLS[level])
}

fn smooth(x: f64) -> f64 {
    let t = clamp01(x);
    t * t * (3.0 - 2.0 * t)
}
