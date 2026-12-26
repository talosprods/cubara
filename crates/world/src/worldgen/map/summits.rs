//! Summits that stand alone, and patches of steep hills (#357, `docs/MOUNTAINS.md` §8.1).
//!
//! Ranges, rings and plain land change over tens of kilometres, so a walk of hours
//! sees one kind of ground and no goal. Two things fill that in.
//!
//! - **A summit** is a mountain with a form of its own: ridges that run down from one
//!   point, hollows between them, flanks that grow steeper toward the top
//!   ([`Summit::form`]). It *carries* the land: every map level climbs the same form on
//!   top of what the land costs it ([`Steepness::lift`](super::steepness::Steepness::lift)),
//!   so its rivers and its place in the far terrain follow from the one climb, and all
//!   levels have the same form, if not the same height to the block: each still climbs to
//!   its foot in its own way. A summit that was only a place with a
//!   steeper climb had none of that: each map level added up its own way to the middle, they
//!   disagreed there, and the top came out broad and flat.
//! - **A patch of steep hills** is where a slow noise is high: map levels 2 and 3
//!   climb steeply there, which makes the hills themselves steep and leaves the
//!   height of the country alone. There is none where a world starts ([`GENTLE`]), nor
//!   inside a range.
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
/// The most a range weighs there, unless it stands on the range's crest: on its side it would
/// be one peak of many.
pub(super) const OFF_RANGES: f64 = 0.3;
/// How near the middle of a range is its crest: the ribbon's own weight there, some 6 km to
/// both sides. **A range has a summit of its own** in every cell its crest runs through, as
/// far as there is room: one in some 25 km.
pub(super) const ON_A_CREST: f64 = 0.9;
/// No summit's middle lies nearer the middle of the map than this, blocks: a world starts
/// some kilometres from there, with a peak to walk to and not on its foot.
pub(super) const OFF_THE_START: f64 = 6_000.0;
/// **One near every start**: the four cells round the middle of the map try nearer to it, from
/// [`MARGIN`] to this share of a cell off along both axes (some 5 to 13 km in all), and three
/// times as often. A goal for the first day.
const BY_THE_START: f64 = 0.38;

/// A ridge that runs down from a summit's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ridge {
    /// The way it runs, a unit vector.
    pub way: [f64; 2],
    /// How far out its foot lies, as a share of the summit's.
    pub reach: f64,
    /// How wide it is: the sine of the angle at which it has gone over into the hollow.
    pub wide: f64,
}

/// One kind of summit: how it looks from far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    /// How high it stands over the land that carries it, blocks.
    pub high: f64,
    /// How far out its foot lies, in heights.
    pub foot: f64,
    /// How much steeper its flanks grow toward the top: 0 as a parabola, 1 as a cubic.
    pub hollow: f64,
    /// How far out the foot lies between two ridges, as a share.
    pub between: f64,
    pub ridges: &'static [Ridge],
    /// A second head along the first ridge: how far out, as a share of the foot, and how
    /// high beside the first. `None`: one head.
    pub second: Option<[f64; 2]>,
}

const fn ridge(way: [f64; 2], reach: f64, wide: f64) -> Ridge {
    Ridge { way, reach, wide }
}

/// The kinds: the horn, the ridge with two heads, the steep front with a long back, the great
/// one, the small sharp one.
pub const KINDS: [Kind; 5] = [
    Kind {
        high: 950.0,
        foot: 2.9,
        hollow: 0.6,
        between: 0.75,
        ridges: &[
            ridge([1.0, 0.0], 1.30, 0.75),
            ridge([-0.2588190451, 0.9659258263], 1.12, 0.70),
            ridge([-0.7660444431, -0.6427876097], 1.32, 0.75),
        ],
        second: None,
    },
    Kind {
        high: 850.0,
        foot: 2.9,
        hollow: 0.5,
        between: 0.75,
        ridges: &[
            ridge([1.0, 0.0], 1.35, 0.60),
            ridge([-1.0, 0.0], 1.30, 0.60),
            ridge([0.1736481777, 0.984807753], 1.0, 0.60),
            ridge([-0.2588190451, -0.9659258263], 1.05, 0.60),
        ],
        second: Some([0.42, 0.80]),
    },
    Kind {
        high: 900.0,
        foot: 2.9,
        hollow: 0.4,
        between: 0.62,
        ridges: &[
            ridge([1.0, 0.0], 1.65, 0.90),
            ridge([0.2079116908, 0.9781476007], 1.0, 0.60),
            ridge([0.2419218956, -0.9702957263], 1.05, 0.60),
        ],
        second: None,
    },
    Kind {
        high: 1_050.0,
        foot: 3.2,
        hollow: 0.6,
        between: 0.82,
        ridges: &[
            ridge([1.0, 0.0], 1.25, 0.55),
            ridge([0.3090169944, 0.9510565163], 1.1, 0.55),
            ridge([-0.7660444431, 0.6427876097], 1.3, 0.55),
            ridge([-0.8191520443, -0.5735764364], 1.15, 0.55),
            ridge([0.3420201433, -0.9396926208], 1.2, 0.55),
        ],
        second: None,
    },
    Kind {
        high: 560.0,
        foot: 2.8,
        hollow: 0.6,
        between: 0.75,
        ridges: &[
            ridge([1.0, 0.0], 1.35, 0.80),
            ridge([-0.8660254038, 0.5], 1.2, 0.80),
        ],
        second: None,
    },
];
/// The most ridges a kind has.
const MOST_RIDGES: usize = 5;
/// How much higher and wider a summit on a range is than one on plain land, and the least it
/// is there: it has to stand out from the crest, whose own tops rise some hundreds of blocks
/// over its valleys.
const IN_A_RANGE: f64 = 0.35;
const LEAST_IN_A_RANGE: f64 = 900.0;
/// The most a form falls within [`VOXELS_REACH`] blocks, in a hollow: the voxels hold 1,024
/// blocks of height there (#385), and the land under a summit falls too.
const FALLS_MOST: f64 = 900.0;
const VOXELS_REACH: f64 = 1_152.0;
/// How far a slow noise bends the ridges, as a share of the foot, and how long its waves are.
/// It moves nothing at the top.
const BEND: f64 = 0.13;
const BEND_WAVES: f64 = 0.6;
/// The most the bend can move a place, in [`BEND`]s: two values of a noise of at most 1.2.
const BEND_MOST: f64 = 2.4;
/// How near a summit's top a trunk river comes at most, as a share of its foot
/// ([`Summit::round`]): out where the form has all but ended. A river that cut through a
/// ridge would take the climb over it down with it, and the whole top.
const ROUND: f64 = 1.1;
/// How far from a summit's edge a place may still be pushed by it, blocks.
pub(super) const ROUND_WITHIN: f64 = 4_000.0;
/// The steepest a summit's own flank is, blocks up per block: what a bound adds between two
/// nodes.
pub(super) const STEEPEST: f64 = 2.0;

/// How steep the climb is on a summit beside its own form, per map level: the spurs and
/// gullies of its flanks. Map levels 1 and 2 climb it alike, so that the line that comes
/// from the top lies as high as the flank beside it.
///
/// **Map level 3 climbs twice as steeply as map level 2, or more**, as in the ranges.
/// Where it does not, a node's cheapest climb starts at a low river far off and not at
/// the high one beside it, and a region depends on more nodes than its window holds
/// (`the_same_nodes_from_two_windows_with_summits`).
///
/// The last is that of a summit of 1,000 blocks; a smaller one has smaller spurs.
pub const FLANK: [f64; LEVELS] = [0.0, 0.05, 0.05, 0.42];
const _: () = assert!(FLANK[3] >= 2.0 * FLANK[2] && HILLS[3] >= 2.0 * HILLS[2]);
/// How far up a summit its flank has taken over from the land it stands on, as a share of its
/// height.
const TAKES_OVER: f64 = 0.12;
/// The part of a flank's steepness that is left at the top, which is a point and no knob, and
/// how far up it begins to fade.
const AT_THE_TOP: f64 = 0.15;
const FADES_FROM: f64 = 0.3;

/// No summit reaches half a cell: a place looks at the cells on its own side alone
/// ([`first_cell`]).
const _: () = {
    let mut k = 0;
    while k < KINDS.len() {
        let kind = &KINDS[k];
        assert!(kind.ridges.len() <= MOST_RIDGES);
        let least = if kind.high < LEAST_IN_A_RANGE {
            LEAST_IN_A_RANGE
        } else {
            kind.high
        };
        let foot = foot_of(least * HIGHER * (1.0 + IN_A_RANGE), kind);
        let mut out = kind.between;
        let mut r = 0;
        while r < kind.ridges.len() {
            if kind.ridges[r].reach * LONGER > out {
                out = kind.ridges[r].reach * LONGER;
            }
            r += 1;
        }
        let second = match kind.second {
            Some([at, _]) => at,
            None => 0.0,
        };
        assert!(foot * (out + second + BEND * BEND_MOST) < 0.5 * CELL);
        k += 1;
    }
};
/// How much higher than its kind a summit is at most, and a ridge longer.
const HIGHER: f64 = 1.1;
const LONGER: f64 = 1.08;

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

/// A place where a summit may stand: a node of map level 1.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub x: f64,
    pub z: f64,
    node: [i64; 2],
    pub(super) kind: usize,
}

/// A summit that stands alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summit {
    /// Its top, blocks.
    pub x: f64,
    pub z: f64,
    /// Which of the [`KINDS`] it is.
    pub kind: usize,
    /// How high it carries the land at its top, blocks.
    pub high: f64,
    /// How far out its foot lies, blocks: a ridge's further, a hollow's nearer.
    pub foot: f64,
    /// Its ridges as they lie on the land, as many as its kind has.
    ridges: [Ridge; MOST_RIDGES],
    /// The bend's two noises at the top, so that it moves nothing there.
    still: [f64; 2],
    /// No place further than this from its top is carried, blocks.
    reach: f64,
}

/// How far out the foot of a summit of `kind` lies that is `high`: its kind's share of the
/// height, and further only where it would fall more than [`FALLS_MOST`] otherwise.
const fn foot_of(high: f64, kind: &Kind) -> f64 {
    let mut foot = high * kind.foot;
    loop {
        let t = 1.0 - VOXELS_REACH / (foot * kind.between);
        let up = if t > 0.0 {
            t * t * (1.0 - kind.hollow + kind.hollow * t)
        } else {
            0.0
        };
        if high * (1.0 - up) <= FALLS_MOST {
            return foot;
        }
        foot *= 1.02;
    }
}

impl Summit {
    /// The kind of the summit of cell `(i, j)`: another one than in each of the eight cells
    /// round it, whose numbers here differ from its own by 1, 2 or 3 of five.
    fn kind_of(seed: u64, i: i64, j: i64) -> usize {
        let first = (hash(seed + salts::SUMMIT, 0, 0) % KINDS.len() as u64) as i64;
        (first + i + 2 * j).rem_euclid(KINDS.len() as i64) as usize
    }

    /// The places cell `(i, j)` may have its summit at, the first that has room is the one:
    /// a function of the seed and the cell.
    pub(super) fn tried(seed: u64, i: i64, j: i64) -> impl Iterator<Item = Place> {
        let kind = Self::kind_of(seed, i, j);
        let by_the_start = [i, j].iter().all(|cell| (-1..=0).contains(cell));
        let (tries, last) = if by_the_start {
            (3 * TRIES, BY_THE_START)
        } else {
            (TRIES, 1.0 - MARGIN)
        };
        (0..tries).map(move |k| {
            let h = hash3(seed + salts::SUMMIT, i, k + 1, j);
            let node = |cell: i64, at: f64| {
                let at = MARGIN + (last - MARGIN) * at;
                // From the side of the cell that the middle of the map is on.
                let at = if by_the_start && cell < 0 {
                    1.0 - at
                } else {
                    at
                };
                ((cell as f64 + at) * CELL / SPACING[1]).floor() as i64
            };
            let node = [node(i, lo01(h)), node(j, hi01(h))];
            let (x, z) = node_position(seed, 1, node[0], node[1], SPACING[1]);
            Place { x, z, node, kind }
        })
    }

    /// The summit at `place`, where a range weighs `range` (0 on plain land, 1 in the middle
    /// of a full one).
    pub(super) fn at(seed: u64, place: Place, range: f64) -> Self {
        let kind = &KINDS[place.kind];
        let [gx, gz] = place.node;
        let turned = hash(seed + salts::SUMMIT, gx, gz);
        let (ax, az) = (lo01(turned) - 0.5, hi01(turned) - 0.5);
        let l = (ax * ax + az * az).sqrt();
        let [ax, az] = if l > 1e-3 {
            [ax / l, az / l]
        } else {
            [1.0, 0.0]
        };
        // Its own height and ridges within its kind, and half of them mirrored: no two
        // of a kind look the same.
        let own = hash3(seed + salts::SUMMIT, gx, -1, gz);
        let side = if own & 1 == 0 { 1.0 } else { -1.0 };
        let high = kind.high + range * (LEAST_IN_A_RANGE - kind.high).max(0.0);
        let high = high * (2.0 - HIGHER + 2.0 * (HIGHER - 1.0) * hi01(own));
        let high = high * (1.0 + IN_A_RANGE * range);
        let foot = foot_of(high, kind);
        let mut ridges = [ridge([1.0, 0.0], 0.0, 1.0); MOST_RIDGES];
        for (k, (to, from)) in ridges.iter_mut().zip(kind.ridges).enumerate() {
            let long = lo01(hash3(seed + salts::SUMMIT, gx, -2 - k as i64, gz));
            let [wx, wz] = [from.way[0], side * from.way[1]];
            *to = Ridge {
                way: [wx * ax - wz * az, wx * az + wz * ax],
                reach: from.reach * (2.0 - LONGER + 2.0 * (LONGER - 1.0) * long),
                wide: from.wide,
            };
        }
        let second = kind.second.map_or(0.0, |[at, _]| at);
        let out = ridges.iter().fold(1.0f64, |out, r| out.max(r.reach));
        let mut summit = Self {
            x: place.x,
            z: place.z,
            kind: place.kind,
            high,
            foot,
            ridges,
            still: [0.0; 2],
            reach: foot * (out + second + BEND * BEND_MOST),
        };
        summit.still = summit.bend(seed, summit.x, summit.z);
        summit
    }

    /// Whether it may carry a place within `within` blocks of `(x, z)`.
    pub fn reaches(&self, x: f64, z: f64, within: f64) -> bool {
        let (dx, dz, out) = (x - self.x, z - self.z, self.reach + within);
        dx * dx + dz * dz < out * out
    }

    /// Where a trunk river that would run through a place runs instead: what lies within twice
    /// [`ROUND`] of the top is pushed out, the top itself to [`ROUND`], so that the river goes
    /// round the mountain and does not cut it in two.
    pub(super) fn round(&self, x: f64, z: f64) -> (f64, f64) {
        let (dx, dz, least) = (x - self.x, z - self.z, ROUND * self.foot);
        let d = (dx * dx + dz * dz).sqrt();
        let left = 1.0 - d / (2.0 * least);
        if left <= 0.0 {
            return (x, z);
        }
        if d < 1e-6 {
            return (self.x + least, self.z); // the top itself, to one side of its two
        }
        let by = (d + least * left * left) / d;
        (self.x + dx * by, self.z + dz * by)
    }

    /// How far up the summit a place lies, 0 off it to 1 at its top, and how near the crest of
    /// a ridge, 0 in a hollow to 1 on the crest.
    pub fn form(&self, seed: u64, x: f64, z: f64) -> (f64, f64) {
        if !self.reaches(x, z, 0.0) {
            return (0.0, 0.0);
        }
        let bent = self.bend(seed, x, z);
        let (dx, dz) = (
            x - self.x + BEND * self.foot * (bent[0] - self.still[0]),
            z - self.z + BEND * self.foot * (bent[1] - self.still[1]),
        );
        let head = self.head(dx, dz, 1.0);
        let Some([at, share]) = KINDS[self.kind].second else {
            return head;
        };
        let [wx, wz] = self.ridges[0].way;
        let (ox, oz) = (at * self.foot * wx, at * self.foot * wz);
        let other = self.head(dx - ox, dz - oz, share);
        if other.0 > head.0 {
            other
        } else {
            head
        }
    }

    /// The two noises that bend it at a place.
    fn bend(&self, seed: u64, x: f64, z: f64) -> [f64; 2] {
        let l = BEND_WAVES * self.foot;
        let noise = |salt: u64| gradient_noise(seed + salt, x / l, z / l);
        [noise(salts::SUMMIT_FOOT), noise(salts::SUMMIT_BEND)]
    }

    /// One head, `share` of the summit's size, at `(dx, dz)` from its top: how far up and how
    /// near a crest, as [`form`](Self::form).
    fn head(&self, dx: f64, dz: f64, share: f64) -> (f64, f64) {
        let kind = &KINDS[self.kind];
        let d = (dx * dx + dz * dz).sqrt();
        if d < 1e-6 {
            return (share, 1.0);
        }
        let (ux, uz) = (dx / d, dz / d);
        let (mut out, mut crest) = (kind.between, 0.0f64);
        for r in &self.ridges[..kind.ridges.len()] {
            if ux * r.way[0] + uz * r.way[1] <= 0.0 {
                continue;
            }
            let near = clamp01(1.0 - (ux * r.way[1] - uz * r.way[0]).abs() / r.wide);
            // An edge on the crest, and eased out into the hollow.
            let near = near * (0.5 + 0.5 * near);
            out = out.max(kind.between + (r.reach - kind.between) * near);
            crest = crest.max(near);
        }
        let up = clamp01(1.0 - d / (self.foot * share * out));
        let up = up * up * (1.0 - kind.hollow + kind.hollow * up);
        (share * up, crest)
    }
}

/// The steepness of map level `level` where the land has `s` and a summit's
/// [`form`](Summit::form) is `(up, crest)` and it stands `high`: its flank's own from a little
/// way up. The ridges cost more than the hollows, so the streams run in the hollows. `shore`
/// as in [`raised`].
pub(super) fn on_the_flank(
    level: usize,
    shore: f64,
    s: f64,
    high: f64,
    (up, crest): (f64, f64),
) -> f64 {
    let fade = 1.0 - (1.0 - AT_THE_TOP) * smooth((up - FADES_FROM) / (1.0 - FADES_FROM));
    let size = if level == 3 {
        (high / 1_000.0).min(1.2)
    } else {
        1.0
    };
    let flank = FLANK[level] * size * shore * (0.7 + 0.6 * crest) * fade;
    s + smooth(up / TAKES_OVER) * (flank - s)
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

/// The steepness `s` of map level `level` where steep hills ask for the share `hills` of
/// theirs: raised, never lowered. `shore` is the part of a steepness the distance to the sea
/// leaves.
pub(super) fn raised(level: usize, shore: f64, s: f64, hills: f64) -> f64 {
    s + hills * (HILLS[level] * shore - s).max(0.0)
}

fn smooth(x: f64) -> f64 {
    let t = clamp01(x);
    t * t * (3.0 - 2.0 * t)
}
