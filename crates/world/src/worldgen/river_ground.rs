//! The ground and the water of a column where river lines are near it
//! (issue #354, `docs/PHASE3_ARCHITECTURE.md` §12.7).
//!
//! **One rule, in one place.** The single column, the tile of a chunk and the far
//! quads of `q <= 16` all call [`Climb::column`]; nothing else decides how the
//! ground climbs from a river or where its water stands. The rule is the
//! prototype's `column` (`docs/worldgen/worldmap.rs`), its numbers unchanged
//! ([`BANK_LIFT`] and the constants beside it, *chosen, not derived*): for every
//! line segment within reach the ground is offered the height of the cheapest
//! climb from it, not from its nearest point, `line height - slope * distance
//! along + bank rise`; the ground is the lowest of that and the plane the maps
//! give ([`Climb::column`]'s `t`).
//!
//! **Pure.** The answer is a function of the column, the plane's height there, the
//! segments within [`PAD`] blocks of it and the steepness of its 32-block cell. A
//! caller asks the lines of a whole tile once (`Hydro::near_area`) and a column
//! asks them for nothing; which pieces were asked for never matters, because a
//! segment farther than [`PAD`] from the column is left out here, whoever
//! returned it (the cut is by distance, not by piece).
//!
//! **Where no line is within reach nothing changes, to the bit**: [`Raised`]
//! carries the plane's own height back, and the integer ground is that.
//!
//! What this is not: the lakes and basins (a later step of the column function,
//! through the same lines), the prototype's small noise (the engine's ground has
//! none anywhere; adding it only beside rivers would draw a zone), and the
//! volcano cone (the prototype's `ac`).

use std::sync::Arc;

use super::hydro::Pool;
use super::hydro::{bed_height, Hydro, Near, PiecePoint, KM2};
use super::map::lakes::{Lake, LAKE_REACH};
use super::map::lattice::Corners;
use super::map::maps::{Maps, Steep, LATTICE};
use super::map::node::wet_state;
use super::map::rivers::river_width;
use super::map::rock::Stack;
use super::map::steepness::{Steepness, LIFTS_WITHIN};
use super::map::tilts::Tilts;
use super::soak::{Soaks, Stretch};

/// How far from a column a line segment can still pull its ground down, blocks.
/// The prototype reaches 3 node cells for a brook and `d > 3` only for wide
/// rivers (up to 7 cells = 224 blocks); one distance for all is the stated form
/// of that. **Chosen, not derived**: `a_line_at_the_reach_pulls_nothing_down`
/// measures how much ground a segment 256 blocks away still takes.
pub const PAD: f64 = 256.0;

/// What a climb costs on the spot: the prototype's `0.3`, which keeps the bank
/// above the line's water. *Chosen, not derived* (all constants of this block).
pub const BANK_LIFT: f64 = 0.3;

/// The lowest steepness a column can have on map level 3 (blocks climbed per block
/// walked): the cap of a lake's bank is never under the cap at this steepness. It is
/// the plain roughness's least (0.45, `steepness::roughness`) times map level 3's
/// plain steepness (0.055) with the coast's ramp (40 blocks) behind it: a lake lies
/// 1.5 spacings from the coast at least, and every other part of the steepness only
/// adds (`steep_of`). `the_least_steepness_is_the_plains` keeps the product.
const LEAST_STEEPNESS: f64 = 0.02475;
/// The prototype's `1.1`: the bank's rise per unit of steepness.
pub const BANK_RISE: f64 = 1.1;
/// How deep under its water a river's bed lies: `0.6 + 0.35 * sqrt(half width)`.
pub const BED_DEPTH: f64 = 0.6;
/// The root part of the bed's depth.
pub const BED_ROOT: f64 = 0.35;
/// Within this many blocks of a wet channel the bank is lifted to
/// `water + BANK_LIFT` at least.
pub const LIFT_REACH: f64 = 10.0;
/// How fast that bank falls away beyond [`LIFT_REACH`], blocks a block: a river that
/// runs along a flank over lower ground holds its water behind a slope, not a wall.
/// PROVISIONAL, chosen, not derived: up to [`NEAR_REACH`] it takes in 36 blocks.
pub const BANK_FALL: f64 = 2.0;

/// **How thick the bank is between still water and a river at another level**,
/// blocks: a lake's column this near to a river's column whose water stands a block or
/// more over or under the lake's is ground. Chosen, not derived: 6 is the least that leaves
/// no still water within four columns, straight or diagonal, of such a river.
pub const STILL_BANK: f64 = 6.0;

/// Half the width in which a river passes the bank of a lake it falls away from (or
/// into) more steeply than a block a block, blocks: a notch three columns wide. A river
/// that falls less passes it as wide as it is ([`Mouth`]). *Chosen, not derived.*
pub const NOTCH: f64 = 1.5;

/// How far past its extent ([`LAKE_REACH`] radii) a lake still pulls a column,
/// blocks: the prototype's `2.2 r + 60`.
pub const LAKE_PAD: f64 = 60.0;
/// How far from a lake's shore the bank is lifted to at least the water and 0.3,
/// blocks (the prototype's 14).
pub const SHORE_LIFT_REACH: f64 = 14.0;

/// A line segment of a river: from one point of a piece to the next.
#[derive(Clone, Copy, Debug)]
struct Seg {
    x: f64,
    z: f64,
    /// Unit direction, from the point towards the next.
    dx: f64,
    dz: f64,
    len: f64,
    /// The line's height at its start, blocks; `g` the blocks it falls per block.
    h: f64,
    g: f64,
    /// How high of that a mountain's own form carries it, and what of the fall is the form's.
    form: f64,
    form_g: f64,
    /// Half the channel's width, blocks.
    hw: f64,
    wet: bool,
    /// A dry bed: a channel that has lost its water.
    bed: bool,
    /// How far from the channel the bank's rise is slow: the prototype's `e0`.
    e0: f64,
    /// Compass direction of the segment, 1 to 8 ([`compass`]).
    dir: u8,
}

impl Seg {
    /// A lower bound of the distance from this segment to the rectangle
    /// `[lo, hi]`: the distance of its bounding box (so never over the true one).
    /// How steep the line is against its sides, at the steepness `sv`: the two
    /// numbers the cheapest point of its climb needs, `r2` and `ci`.
    fn slope(&self, sv: f64) -> (f64, f64) {
        let k = (self.g / (BANK_RISE * sv)).clamp(0.0, 0.95);
        let r = self.hw + self.e0 * (1.0 / (1.0 - k).sqrt() - 1.0);
        (r * r, 1.0 / (1.0 - k * k))
    }

    fn distance_at_least(&self, lo: [f64; 2], hi: [f64; 2]) -> f64 {
        let (ex, ez) = (self.x + self.dx * self.len, self.z + self.dz * self.len);
        let (bx0, bx1) = (self.x.min(ex), self.x.max(ex));
        let (bz0, bz1) = (self.z.min(ez), self.z.max(ez));
        let gx = (lo[0] - bx1).max(bx0 - hi[0]).max(0.0);
        let gz = (lo[1] - bz1).max(bz0 - hi[1]).max(0.0);
        (gx * gx + gz * gz).sqrt()
    }

    /// How low the segment's line lies at least, blocks, and how low over what carries it (a
    /// hair under both, so that no rounding turns them round): a place the form carries `form`
    /// high sees no point of it under the higher of the first and the second and `form`
    /// ([`carried`]).
    fn least(&self) -> (f64, f64) {
        let end = self.h - self.g * self.len;
        let own = (self.h - self.form).min(end - (self.form - self.form_g * self.len));
        (self.h.min(end) - 1e-6, own - 1e-6)
    }
}

/// **A river's mouth** (§12.32): the end of its line on the shore of a lake that holds
/// water, whether it runs in there or out. Through the bank the lake is drawn in by there,
/// the river runs at the lake's level.
#[derive(Clone, Copy, Debug)]
struct Mouth {
    /// The lake's id.
    lake: u64,
    x: f64,
    z: f64,
    /// The way the line runs from the lake, a unit vector.
    dx: f64,
    dz: f64,
    /// Half the width in which it passes the bank: the channel's, or [`NOTCH`] where the
    /// river falls (`falls`).
    half: f64,
    /// Half the channel's own width.
    hw: f64,
    /// Whether the river lies more than [`STILL_BANK`] blocks off the lake's level that
    /// many blocks along: a fall and not a slope.
    falls: bool,
    /// Compass direction of the water, 1 to 8 ([`compass`]).
    dir: u8,
}

impl Mouth {
    /// The mouth at the first point of `line` (a run of a river's points, away from the
    /// shore), if that point lies on the shore of a lake that holds water; `out` whether the
    /// river runs that way.
    fn at<'a>(
        lakes: &[Lake],
        mut line: impl Iterator<Item = &'a PiecePoint>,
        out: bool,
    ) -> Option<Self> {
        let p = line.next()?;
        let lake = lakes.iter().find(|l| {
            super::hydro::lake_top(l) == Some(p.bed) && l.sdf(p.x, p.z).abs() < ON_THE_SHORE
        })?;
        let (mut last, mut far, mut off) = (p, 0.0, 0);
        for q in line {
            far += ((q.x - last.x).powi(2) + (q.z - last.z).powi(2)).sqrt();
            off = off.max((q.bed - p.bed).abs());
            last = q;
            if far >= STILL_BANK {
                break;
            }
        }
        let (dx, dz) = (last.x - p.x, last.z - p.z);
        let len = (dx * dx + dz * dz).sqrt();
        if len <= 0.0 {
            return None;
        }
        let falls = f64::from(off) / 256.0 > STILL_BANK;
        let hw = f64::from(p.half_width);
        Some(Self {
            lake: lake.id,
            x: p.x,
            z: p.z,
            dx: dx / len,
            dz: dz / len,
            half: if falls { hw.min(NOTCH) } else { hw },
            hw,
            falls,
            dir: if out {
                compass(dx, dz)
            } else {
                compass(-dx, -dz)
            },
        })
    }

    /// How far `(x, z)` lies along the line from the shore (negative on the lake's side)
    /// and how far beside it.
    fn seen_from(&self, x: f64, z: f64) -> (f64, f64) {
        let (px, pz) = (x - self.x, z - self.z);
        (
            px * self.dx + pz * self.dz,
            (px * self.dz - pz * self.dx).abs(),
        )
    }
}

/// How far off a lake's outline the end of a line that was cut there may lie, blocks (the
/// cut is found by bisection, far closer than this).
const ON_THE_SHORE: f64 = 0.05;

/// How many segments of a line of map level 3 make one [`Stretch`]: such a line has a point
/// every block, and wet ground is some hundred blocks wide. Eight blocks of it bend by less
/// than half a block. (Chosen.)
const STRETCH: usize = 8;

/// The segments of the river lines near an area, in the fixed order of the query.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    segs: Vec<Seg>,
    /// Its lines: where each ends among the segments, and how many of those make one
    /// [`Stretch`].
    lines: Vec<(usize, usize)>,
    /// The lakes the query found (`Near::lakes`): each pulls the columns within
    /// [`LAKE_REACH`] of its radii and [`LAKE_PAD`] more, and no others.
    lakes: Vec<Lake>,
    /// The nodes of closed basins with water that the query found (`Near::pools`).
    pools: Vec<Pool>,
    /// Where its lines end at a lake.
    mouths: Vec<Mouth>,
}

impl Reach {
    /// The segments of `near`'s pieces, replacing what was there.
    pub fn fill(&mut self, near: &Near) {
        self.lakes.clear();
        self.lakes.extend_from_slice(near.lakes());
        self.pools.clear();
        self.pools.extend_from_slice(near.pools());
        self.segs.clear();
        self.lines.clear();
        self.mouths.clear();
        for (piece, pts) in near.pieces() {
            self.add(pts);
            let each = if piece.level == 3 { STRETCH } else { 1 };
            self.lines.push((self.segs.len(), each));
        }
    }

    /// The segments of one run of a river's points, and its mouths at the lakes of the reach.
    fn add(&mut self, pts: &[PiecePoint]) {
        let wet = |k: usize| pts.get(k).is_some_and(|p| p.state == wet_state::WET);
        if wet(1) {
            self.mouths.extend(Mouth::at(&self.lakes, pts.iter(), true));
        }
        if pts.len() > 1 && wet(pts.len() - 1) {
            self.mouths
                .extend(Mouth::at(&self.lakes, pts.iter().rev(), false));
        }
        for w in pts.windows(2) {
            let (p0, p1) = (&w[0], &w[1]);
            let (dx, dz) = (p1.x - p0.x, p1.z - p0.z);
            let len = (dx * dx + dz * dz).sqrt().max(1e-6);
            let wet = p1.state == wet_state::WET;
            let bed = p1.state == wet_state::DRY;
            let area = p1.area as f64 / KM2;
            let (h0, h1) = (f64::from(p0.bed) / 256.0, f64::from(p1.bed) / 256.0);
            let (f0, f1) = (f64::from(p0.lift) / 256.0, f64::from(p1.lift) / 256.0);
            self.segs.push(Seg {
                x: p0.x,
                z: p0.z,
                dx: dx / len,
                dz: dz / len,
                len,
                h: h0,
                g: (h0 - h1) / len,
                form: f0,
                form_g: (f0 - f1) / len,
                // (A line that is neither wet nor a dry bed is 0.2 across.)
                hw: if wet || bed {
                    f64::from(p1.half_width)
                } else {
                    0.2
                },
                wet,
                bed,
                e0: if area > 0.15 {
                    5.0 + 1.5 * river_width(area)
                } else {
                    11.0
                },
                dir: compass(dx, dz),
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty() && self.lakes.is_empty() && self.pools.is_empty()
    }

    /// The stretches of river that hold water: what wets their banks ([`Soaks`]). A line's
    /// segments go together from its own beginning on ([`STRETCH`]), so a stretch is the same
    /// whatever area was asked for.
    pub(super) fn stretches(&self) -> impl Iterator<Item = Stretch> + '_ {
        let from = std::iter::once(0).chain(self.lines.iter().map(|line| line.0));
        (from.zip(&self.lines))
            .flat_map(|(from, &(to, each))| self.segs[from..to].chunks(each))
            .flat_map(|run| run.chunk_by(|a, b| a.wet == b.wet))
            .filter(|run| run[0].wet)
            .map(|run| {
                let (first, last) = (&run[0], &run[run.len() - 1]);
                let end = [last.x + last.len * last.dx, last.z + last.len * last.dz];
                let [dx, dz] = [end[0] - first.x, end[1] - first.z];
                let len = (dx * dx + dz * dz).sqrt().max(1e-6);
                Stretch {
                    at: [first.x, first.z],
                    way: [dx / len, dz / len],
                    len,
                    level: first.h,
                    fall: (first.h - last.h + last.g * last.len) / len,
                    half: run.iter().map(|s| s.hw).fold(0.0, f64::max),
                    slow: first.e0,
                }
            })
    }

    pub(super) fn lakes(&self) -> &[Lake] {
        &self.lakes
    }

    pub fn len(&self) -> usize {
        self.segs.len()
    }

    /// This reach read at a steepness `sv` (blocks climbed per block walked at the
    /// column's 32-block cell, map level 3): the prototype's per segment `r2` and
    /// `ci`, the two numbers the cheapest point of the climb needs.
    ///
    /// Only the segments that can matter to a column of the rectangle `[lo, hi]`
    /// are kept, **exactly**: those within [`PAD`] of it.
    #[cfg(test)]
    pub fn climb(&self, sv: f64, lo: [f64; 2], hi: [f64; 2]) -> Climb {
        let all: Vec<u32> = (0..self.segs.len() as u32).collect();
        self.climb_among(&all, sv, lo, hi, 0.0, None)
    }

    /// [`climb`](Self::climb) over the segments `among` (ascending indices of a
    /// superset of those within [`PAD`] of the rectangle): the same list. `form` is how high a
    /// mountain's form carries the middle of the cell, `rock` the rock world's stack and its
    /// tilt there.
    pub fn climb_among(
        &self,
        among: &[u32],
        sv: f64,
        lo: [f64; 2],
        hi: [f64; 2],
        form: f64,
        rock: Option<(&Stack, i64)>,
    ) -> Climb {
        let (mut idx, mut reads) = (Vec::new(), Vec::new());
        // Of each kept: the least mark it gives a column, its place in `idx`, its line's mark.
        let mut order: Vec<(f64, u32, f64)> = Vec::new();
        let (mut from_least, mut e0_most) = (f64::MAX, 0.0f64);
        for &i in among {
            let s = &self.segs[i as usize];
            let d = s.distance_at_least(lo, hi);
            if d > PAD {
                continue;
            }
            let e = (d - s.hw).max(0.0);
            if (s.wet && e < NEAR_REACH) || (s.bed && e <= 0.0) {
                reads.push(idx.len() as u32);
            }
            let (line, own) = s.least();
            let from = mark(line.max(own + form), rock);
            from_least = from_least.min(from);
            e0_most = e0_most.max(s.e0);
            let low = from + bank(BANK_RISE * sv, e, s.e0);
            order.push((low, idx.len() as u32, from));
            idx.push(i);
        }
        // Few are looked at before the rest can give nothing lower: only the first are sorted.
        let sorted = order.len().min(SORTED);
        let by_low = |a: &(f64, u32, f64), b: &(f64, u32, f64)| a.0.total_cmp(&b.0);
        if sorted < order.len() {
            order.select_nth_unstable_by(sorted, by_low);
        }
        order[..sorted].sort_unstable_by(by_low);
        let ord = order
            .iter()
            .map(|&(low, k, from)| {
                let s = &self.segs[idx[k as usize] as usize];
                let (line, own) = s.least();
                Near1 {
                    x: s.x,
                    z: s.z,
                    dx: s.dx,
                    dz: s.dz,
                    len: s.len,
                    hw: s.hw,
                    e0: s.e0,
                    low,
                    from,
                    line,
                    own,
                    k,
                }
            })
            .collect();
        Climb {
            sv,
            form,
            idx,
            reads,
            ord,
            sorted,
            from_least,
            e0_most,
            tilt: rock.map(|(stack, tilt)| (tilt, stack.inverses().map(|v| v as f64 / 65_536.0))),
            last: std::sync::atomic::AtomicU32::new(u32::MAX),
        }
    }
}

/// How many segments of a [`Climb`]'s list are put in order; the rest stand behind them as
/// they come.
const SORTED: usize = 128;

/// The steepness of one 32-block cell and what it makes of every segment of a
/// [`Reach`] (made by [`Reach::climb`] and read with the same reach).
#[derive(Debug)]
pub struct Climb {
    sv: f64,
    /// How high a mountain's form carries the middle of the cell, blocks: the marks of the
    /// list are those of its lines carried there.
    form: f64,
    /// The segments of the reach this climb reads.
    idx: Vec<u32>,
    /// Positions in `idx` of the wet segments within [`NEAR_REACH`] of the cell and
    /// the dry beds that reach it, in `idx` order: what the channel, the bank's lift
    /// and a dry bed are read from.
    reads: Vec<u32>,
    /// The lowest [`mark`] of any segment's line carried to the cell, and the greatest `e0` of
    /// the list: what a column's reach is bounded by ([`Climb::reach_for`]).
    from_least: f64,
    e0_most: f64,
    /// What a column's pass over the list reads of each segment, side by side in memory:
    /// the first `sorted` in the order of the least they can give, the rest behind them,
    /// none of which can give less.
    ord: Vec<Near1>,
    sorted: usize,
    /// The rock's tilt the marks of the list were taken at, and the least and the most a
    /// block of height costs in it ([`Stack::inverses`]).
    tilt: Option<(i64, [f64; 2])>,
    /// The segment (an index into the reach) that won the point asked last: where
    /// the next search starts (a speed, never a result: the winner does not depend
    /// on the order).
    last: std::sync::atomic::AtomicU32,
}

/// A segment of a [`Climb`] as the pass over the list sees it.
#[derive(Debug, Clone, Copy)]
struct Near1 {
    x: f64,
    z: f64,
    dx: f64,
    dz: f64,
    len: f64,
    hw: f64,
    e0: f64,
    /// The least [`mark`] it gives a column of the cell, and that of its line's lowest point
    /// carried there.
    low: f64,
    from: f64,
    /// [`Seg::least`].
    line: f64,
    own: f64,
    k: u32,
}

impl Climb {
    /// **How far from a segment's channel edge a climb of `cost` still comes** (blocks): the
    /// bank costs [`bank`] at `e` from the edge, the lift and more with every block. What a
    /// climb from the list's lowest line may cost at most to end under what is held: a
    /// segment further than this offers nothing below it. A bound, **exact** to drop by
    /// (`inf` where it is not one).
    fn reach_for(&self, cost: f64) -> f64 {
        let t = cost - BANK_LIFT;
        let a = BANK_RISE * self.sv;
        if a.is_nan() || a <= 1e-9 {
            return f64::INFINITY;
        }
        if t <= 0.0 {
            return 0.0;
        }
        (t + (t * t + 4.0 * a * t * self.e0_most).sqrt()) / (2.0 * a) * (1.0 + 1e-9) + 1e-6
    }

    /// How much a line's [`mark`] at a point lies over the one the list was made with, at
    /// least and at whatever height: a mountain's form carries it `form` high there and not
    /// quite as high as the cell's middle, and the rock's tilt is not quite the cell's. (Where
    /// the form carries the point higher, not every line comes along: one that lies on higher
    /// land still stands where it is.)
    fn apart(&self, form: f64, rock: Option<(&Stack, i64)>) -> f64 {
        let higher = (form - self.form).min(0.0);
        let (Some((own, [least, most])), Some((_, tilt))) = (self.tilt, rock) else {
            return higher;
        };
        let higher = higher + (own - tilt) as f64 / 256.0;
        higher * if higher > 0.0 { least } else { most }
    }
}

/// How far from a wet channel's edge a column knows it (`Raised::near`), blocks:
/// the lift reaches [`LIFT_REACH`], the bank test looks to 28.
pub const NEAR_REACH: f64 = 28.0;

/// Margin on a bound, blocks, so that rounding never makes a bound exceed the thing it bounds:
/// that of floats in two ways of working out the same distance, and that of a climb through the
/// rock, which takes its cost down to 1/256 block.
const BOUND_SLACK: f64 = 1.0 / 256.0 + 1e-6;

/// **Where the height `h` stands on the scale a climb is paid on** (blocks), at one tilt of the
/// rock: a climb of `cost` from a line ends at `h` or over it exactly where the line's mark and
/// the cost come to the mark of `h`, which is what [`Stack::up`] works out. So climbs through
/// the rock are compared without going up them. In the plain world a block of height costs a
/// block and the mark is the height.
#[inline]
fn mark(h: f64, rock: Option<(&Stack, i64)>) -> f64 {
    rock.map_or(h, |(stack, tilt)| {
        stack.r((h * 256.0).floor() as i64 - tilt) as f64 / (65_536.0 * 256.0)
    })
}

/// What the bank costs at `e` from the channel's edge (blocks): the lift and
/// `rise * e^2 / (e + e0)`, `rise` being [`BANK_RISE`] times the steepness.
#[inline]
pub(super) fn bank(rise: f64, e: f64, e0: f64) -> f64 {
    BANK_LIFT + rise * e * e / (e + e0)
}

/// **The height of a river's line as a place on a mountain sees it**, blocks. The mountain's
/// own form ([`Steepness::lift`]) carries the line's point `of_line` high and the place `form`:
/// all it rises between the two lies under the climb from the one to the other, and a place
/// lower on it gets nothing back. The rule of the maps' own climb
/// ([`climb`](super::map::climb::climb)): a bank that climbed at the land's steepness alone lay
/// up to 235 blocks under the flank it is cut in, and a block past [`PAD`] stood the rest of it
/// as a wall. Off every mountain both are 0, and the line stands where it is.
#[inline]
fn carried(line: f64, of_line: f64, form: f64) -> f64 {
    line + (form - of_line).max(0.0)
}

#[cfg(test)]
thread_local! {
    /// How many climbs this thread worked out.
    pub(crate) static CLIMBS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many lines its searches weighed at the point itself, having passed the list's bound.
    pub(crate) static WEIGHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Over how many blocks before [`PAD`] a line lets go of a mountain, and how much higher the
/// bank has climbed there by then.
const LET_GO: f64 = 64.0;

/// How much of a mountain a column lies on whose land its form carries `form` high, 0 to 1: what
/// holds on a mountain alone comes in with its first blocks, so nothing starts at an edge.
#[inline]
fn mountain_share(form: f64) -> f64 {
    (form / LET_GO).min(1.0)
}

/// **What the bank of a line still climbs on a mountain where its reach ends**, blocks, `n2` being
/// the square of how far off its nearest point lies: a block for each of the last [`LET_GO`]. The
/// maps' climb goes over every ridge between the line and the column and pays it, where
/// [`carried`] knows the two ends alone. So behind a ridge a bank lies lower than the maps' ground,
/// up to 33 blocks, and that much stood there as a wall where the line let go.
#[inline]
fn letting_go(n2: f64, form: f64) -> f64 {
    const FROM: f64 = PAD - LET_GO;
    if form <= 0.0 || n2 <= FROM * FROM {
        return 0.0;
    }
    (n2.sqrt() - FROM) * mountain_share(form)
}

/// Where a climb of `cost` from the line at `line` ends, blocks above the sea: through the
/// rock's layers ([`Stack::up`]) where there is rock.
#[inline]
fn climbed(line: f64, cost: f64, rock: Option<(&Stack, i64)>) -> f64 {
    #[cfg(test)]
    CLIMBS.set(CLIMBS.get() + 1);
    let Some((stack, tilt)) = rock else {
        return line + cost;
    };
    let [line, cost] = [line, cost].map(|v| (v * 256.0).floor() as i64);
    stack.up(tilt, line, cost) as f64 / 256.0
}

/// What the rule makes of a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raised {
    /// The ground, blocks above the sea (continuous; the surface block is its
    /// floor, [`blocks`]).
    pub ground: f64,
    /// The height of the river's water in the column, blocks above the sea, if the
    /// column is on a river's water; `dir` its flow direction (1 to 8, 0 if
    /// none).
    pub water: Option<f64>,
    pub dir: u8,
    /// The column lies in a dry bed (a river that lost its water).
    pub dry_bed: bool,
    /// How far the nearest wet channel's edge is, blocks (`f64::MAX` if none is
    /// within [`PAD`]); at most 0 on the water.
    pub near: f64,
    /// The height of that nearest river's water at its nearest point (where
    /// `near` is finite).
    pub nearest_level: f64,
    /// The lowest and the highest height of the wet lines whose channel's edge lies within
    /// [`STILL_BANK`] of the column, blocks; `(f64::MAX, f64::MIN)` where none runs so
    /// near. **A bound** of the river water that near: where it is within a block of still
    /// water's level no column has to look round ([`Reach::off_level`]).
    pub beside: (f64, f64),
    /// The level of the still water the column holds back, blocks above the sea: set where
    /// it is a bank or a shore (§12.32). No cave opens in it under that level
    /// ([`WorldGen::level0`](super::WorldGen)).
    pub bank: Option<f64>,
}

impl Raised {
    /// Whether the column is the maps' own, whose plane is `t`: nothing here changes it.
    fn is_the_plane(&self, t: f64) -> bool {
        self.water.is_none() && self.bank.is_none() && self.ground.to_bits() == t.to_bits()
    }
}

/// No segment.
pub const NO_SEG: u32 = u32::MAX;

/// Which segments a column is pulled by.
#[derive(Clone, Copy)]
pub(crate) enum Pulls<'a> {
    /// Every segment of the climb: the rule's own statement.
    All,
    /// These (indices into the reach, [`NO_SEG`] for none): the winners at the
    /// corners of the column's [`SUB`]-block square.
    Only(&'a [u32; 5]),
}

/// What the climb from a line to a column goes by.
#[derive(Clone, Copy)]
pub(crate) struct Way<'a> {
    /// How high a mountain's own form carries the column, blocks.
    form: f64,
    /// How steep the land is there, blocks climbed per block walked.
    sv: f64,
    /// The rock world's stack and its tilt at the column (1/256 block).
    rock: Option<(&'a Stack, i64)>,
}

impl Reach {
    /// What segment `s` pulls the column `(x, z)` up to, blocks above the sea: the
    /// line's height at the cheapest point of its climb, [`carried`] to the column, plus the
    /// climb's cost ([`Stack::up`] through the rock world's layers) and [`letting_go`]; `None`
    /// out of [`PAD`].
    fn pull(&self, s: &Seg, (x, z): (f64, f64), way: Way) -> Option<f64> {
        let Way { form, sv, rock } = way;
        let (r2, ci) = s.slope(sv);
        let (px, pz) = (x - s.x, z - s.z);
        let a = px * s.dx + pz * s.dz;
        let q2 = (px * px + pz * pz - a * a).max(0.0);
        // The nearest point of the segment, and whether it is within reach.
        let an = a.clamp(0.0, s.len);
        let n2 = q2 + (a - an) * (a - an);
        if n2 > PAD * PAD {
            return None;
        }
        // Not the nearest point of the line but the cheapest to climb from:
        // further down, the steeper the line.
        let b = (a + (r2 + q2 * (ci - 1.0)).sqrt()).clamp(0.0, s.len);
        let e = ((q2 + (a - b) * (a - b)).sqrt() - s.hw).max(0.0);
        let cost = bank(BANK_RISE * sv, e, s.e0);
        let line = carried(s.h - s.g * b, s.form - s.form_g * b, form);
        Some(climbed(line, cost, rock) + letting_go(n2, form))
    }

    /// **The segment that pulls the point `(x, z)` lowest** (an index into the
    /// reach, [`NO_SEG`] if none is within [`PAD`]; of equal ones the lowest index):
    /// the point's winner, which the columns of the squares round it are pulled by
    /// ([`Pulls::Only`]). With `prune` the search starts from the winner of the point
    /// asked last, goes through the climb's list in the order of the least a segment
    /// can give, and passes a segment that cannot beat what is held: **the same
    /// answer as without, to the bit** (a test holds it to it).
    pub(crate) fn winner(
        &self,
        climb: &Climb,
        (x, z): (f64, f64),
        form: f64,
        rock: Option<(&Stack, i64)>,
        prune: bool,
    ) -> u32 {
        use std::sync::atomic::Ordering::Relaxed;
        let sv = climb.sv;
        let way = Way { form, sv, rock };
        let (mut up, mut best) = (f64::MAX, NO_SEG);
        let consider = |gi: u32, p: f64, up: &mut f64, best: &mut u32| {
            if p < *up || (p == *up && gi < *best) {
                *up = p;
                *best = gi;
                return true;
            }
            false
        };
        if !prune {
            for &gi in &climb.idx {
                if let Some(p) = self.pull(&self.segs[gi as usize], (x, z), way) {
                    consider(gi, p, &mut up, &mut best);
                }
            }
            return best;
        }
        // The mark a segment's least must stay under to give the point no more than `up`; by the
        // list's own marks `apart` less.
        let beyond = |up: f64| {
            if up == f64::MAX {
                return f64::INFINITY; // Nothing is held yet.
            }
            mark(up + 1.0 / 256.0, rock) + BOUND_SLACK
        };
        let apart = climb.apart(form, rock);
        // The least a block of height costs on the scale of the marks.
        let a_block = climb.tilt.map_or(1.0, |(_, [least, _])| least);
        let hint = climb.last.load(Relaxed);
        if (hint as usize) < self.segs.len() {
            if let Some(p) = self.pull(&self.segs[hint as usize], (x, z), way) {
                consider(hint, p, &mut up, &mut best);
            }
        }
        let mut most = beyond(up);
        let mut reach = climb.reach_for(most - apart - climb.from_least);
        let rise = BANK_RISE * sv;
        for (n, o) in climb.ord.iter().enumerate() {
            if o.low >= most - apart {
                if n < climb.sorted {
                    break;
                }
                continue;
            }
            let (px, pz) = (x - o.x, z - o.z);
            let a = px * o.dx + pz * o.dz;
            let an = a.clamp(0.0, o.len);
            let n2 = px * px + pz * pz - a * a + (a - an) * (a - an);
            let lim = reach + o.hw;
            if n2 > lim * lim {
                continue;
            }
            // What the segment gives at best here, from its lowest point and its nearest, and
            // what it climbs on a mountain where it lets go: by the list's mark, and then by its
            // own at this very point. Not under what is held, so no more of it.
            let go = (letting_go(n2, form) - BOUND_SLACK).max(0.0);
            let cost = bank(rise, (n2.max(0.0).sqrt() - o.hw).max(0.0), o.e0) + go * a_block;
            if o.from + cost >= most - apart {
                continue;
            }
            #[cfg(test)]
            WEIGHED.set(WEIGHED.get() + 1);
            if mark(o.line.max(o.own + form), rock) + cost >= most {
                continue;
            }
            let gi = climb.idx[o.k as usize];
            let Some(p) = self.pull(&self.segs[gi as usize], (x, z), way) else {
                continue;
            };
            if consider(gi, p, &mut up, &mut best) {
                most = beyond(up);
                reach = climb.reach_for(most - apart - climb.from_least);
            }
        }
        if best != NO_SEG {
            climb.last.store(best, Relaxed);
        }
        best
    }

    /// The column `(x, z)`: the plane `t` (blocks above the sea) taken down to
    /// the climb from the lines in reach; a river's channel at its bed and
    /// its water in it; the bank beside a channel never under the water.
    ///
    /// A plane under the sea (`t < 0`) is the sea floor and no river is cut in it.
    #[cfg(test)]
    pub fn column(
        &self,
        climb: &Climb,
        x: f64,
        z: f64,
        t: f64,
        rock: Option<(&Stack, i64)>,
    ) -> Raised {
        let (form, sv) = (0.0, climb.sv);
        let way = Way { form, sv, rock };
        self.column_with(climb, (x, z), t, way, Pulls::All, &climb.reads)
    }

    /// [`column`](Self::column) pulled by the segments `from` says, `way` up from them.
    pub(crate) fn column_with(
        &self,
        climb: &Climb,
        (x, z): (f64, f64),
        t: f64,
        way: Way,
        from: Pulls,
        reads: &[u32],
    ) -> Raised {
        let none = Raised {
            ground: t,
            water: None,
            dir: 0,
            dry_bed: false,
            near: f64::MAX,
            nearest_level: 0.0,
            beside: (f64::MAX, f64::MIN),
            bank: None,
        };
        if t < 0.0 || climb.idx.is_empty() {
            return none;
        }
        let (mut up, mut near, mut rl, mut hw, mut dir, mut dry) =
            (f64::MAX, f64::MAX, 0.0, 0.0, 0u8, false);
        match from {
            Pulls::All => {
                for &gi in &climb.idx {
                    if let Some(p) = self.pull(&self.segs[gi as usize], (x, z), way) {
                        up = up.min(p);
                    }
                }
            }
            Pulls::Only(ws) => {
                for (n, &gi) in ws.iter().enumerate() {
                    if gi == NO_SEG || ws[..n].contains(&gi) {
                        continue;
                    }
                    if let Some(p) = self.pull(&self.segs[gi as usize], (x, z), way) {
                        up = up.min(p);
                    }
                }
            }
        }
        let mut beside = (f64::MAX, f64::MIN);
        // How high the banks of the wet channels near by stand under this column.
        let mut foot = f64::MIN;
        // The channel, the bank and a dry bed: from the segments that reach.
        for &k in reads {
            let s = &self.segs[climb.idx[k as usize] as usize];
            let (px, pz) = (x - s.x, z - s.z);
            let a = px * s.dx + pz * s.dz;
            let q2 = (px * px + pz * pz - a * a).max(0.0);
            let an = a.clamp(0.0, s.len);
            let n2 = q2 + (a - an) * (a - an);
            if n2 > PAD * PAD {
                continue;
            }
            if s.wet || s.bed {
                let q = n2.sqrt() - s.hw;
                if s.wet && q < near {
                    near = q;
                    rl = s.h - s.g * an;
                    hw = s.hw;
                    dir = s.dir;
                }
                if s.wet && q < NEAR_REACH {
                    let bank = s.h - s.g * an + BANK_LIFT;
                    foot = foot.max(bank - BANK_FALL * (q - LIFT_REACH).max(0.0));
                }
                if s.wet && q <= STILL_BANK {
                    let end = s.h - s.g * s.len;
                    beside = (beside.0.min(s.h.min(end)), beside.1.max(s.h.max(end)));
                }
                dry |= s.bed && q < 0.0;
            }
        }
        let mut ground = t.min(up);
        let mut water = None;
        if near <= 0.0 {
            ground = rl - BED_DEPTH - BED_ROOT * hw.sqrt();
            water = Some(rl);
        } else {
            // Near a channel its own bank; farther out what the banks of those round
            // about have come down to. (Near, another river's higher bank would raise the
            // ground over this one's bed.)
            ground = ground.max(if near < LIFT_REACH {
                rl + BANK_LIFT
            } else {
                foot
            });
        }
        Raised {
            ground,
            water,
            dir: if water.is_some() { dir } else { 0 },
            dry_bed: dry,
            near,
            nearest_level: rl,
            beside,
            bank: None,
        }
    }
}

/// The wet lines a column of still water looks for a river in: a climb and the positions
/// in it its square reads ([`Reach::column_with`]'s `reads`). `None` where no line is in
/// reach.
pub(crate) type Lines<'a> = Option<(&'a Climb, &'a [u32])>;

impl Reach {
    /// The height of the river's water in the column `(x, z)` if it is a channel's: of the
    /// wet segments `segs` the one whose edge is nearest, as [`column_with`](Self::column_with)
    /// has it.
    fn channel_at(&self, segs: &[u32], x: f64, z: f64) -> Option<f64> {
        let (mut near, mut level) = (f64::MAX, 0.0);
        for &gi in segs {
            let s = &self.segs[gi as usize];
            let (px, pz) = (x - s.x, z - s.z);
            let a = px * s.dx + pz * s.dz;
            let an = a.clamp(0.0, s.len);
            let q2 = (px * px + pz * pz - a * a).max(0.0);
            let q = (q2 + (a - an) * (a - an)).sqrt() - s.hw;
            if q < near {
                near = q;
                level = s.h - s.g * an;
            }
        }
        (near <= 0.0).then_some(level)
    }

    /// **The river beside a column of still water at `level`** (§12.32): of the river's
    /// columns within [`STILL_BANK`] of `(x, z)` whose water stands a block or more off
    /// `level` (over it alone where `over` says so) the height of the highest; `None` if
    /// there is none. A column inside a lake's outline is the lake's or its bank and no
    /// river's.
    fn off_level(
        &self,
        lines: Lines,
        x: f64,
        z: f64,
        r: &Raised,
        level: f64,
        over: bool,
    ) -> Option<f64> {
        let (under, higher) = (
            !over && level - r.beside.0 >= 1.0,
            r.beside.1 - level >= 1.0,
        );
        let (climb, reads) = lines.filter(|_| under || higher)?;
        let segs: Vec<u32> = reads
            .iter()
            .map(|&k| climb.idx[k as usize])
            .filter(|&gi| {
                let s = &self.segs[gi as usize];
                s.wet && s.distance_at_least([x, z], [x, z]) - s.hw <= STILL_BANK
            })
            .collect();
        let (n, mut highest) = (STILL_BANK as i32, None::<f64>);
        for (dx, dz) in (-n..=n).flat_map(|dz| (-n..=n).map(move |dx| (dx, dz))) {
            if dx * dx + dz * dz > n * n {
                continue;
            }
            let (px, pz) = (x + f64::from(dx), z + f64::from(dz));
            let Some(w) = self.channel_at(&segs, px, pz) else {
                continue;
            };
            if (under && level - w >= 1.0 || w - level >= 1.0)
                && super::hydro::lake_over(&self.lakes, px, pz).is_none()
            {
                highest = Some(highest.map_or(w, |h| h.max(w)));
                if !higher {
                    break;
                }
            }
        }
        highest
    }

    /// The mouth of a river in the lake `l` through whose bank `(x, z)` lies: on the lake's
    /// side of the shore (or a step past it, where the outline runs across at a slant),
    /// within the width the river keeps there.
    fn mouth_at(&self, l: &Lake, x: f64, z: f64) -> Option<&Mouth> {
        self.mouths.iter().filter(|m| m.lake == l.id).find(|m| {
            let (along, beside) = m.seen_from(x, z);
            (-2.0 * STILL_BANK..=2.0).contains(&along) && beside <= m.half
        })
    }

    /// **The closed basins' water** (§12.26, the prototype's `kind 4`): a column whose
    /// ground is under the water level of the basin of the nearest node (within the
    /// plane's reach) has water at that level. No floor is shaped: the ground is the
    /// maps' deepened one. The nearest of **all** the nodes decides, a node that holds
    /// no water included (it has level minus infinity and the column stays dry): so
    /// water never crosses a divide to the far side of a node that holds none.
    ///
    /// A river's water under the basin's level is the basin's water: the river has run
    /// into it (it kept a trench of lower water inside the basin, fault B of #354). Beside a
    /// river that stands a block or more over the basin's water the column is bank, as
    /// a lake's is (§12.32): the river falls into the basin behind it, never over a wall of
    /// its own water.
    pub(crate) fn pools_step(&self, lines: Lines, x: f64, z: f64, r: &mut Raised) {
        let mut best: Option<(f64, f64)> = None;
        for p in &self.pools {
            let d2 = (x - p.x) * (x - p.x) + (z - p.z) * (z - p.z);
            if d2 < p.reach2 && best.is_none_or(|(b, _)| d2 < b) {
                best = Some((d2, p.level));
            }
        }
        // (A node with no water has level -infinity: the nearest node decides.)
        let Some((_, level)) = best else { return };
        if r.ground >= level || r.water.is_some_and(|w| w >= level) {
            return;
        }
        if r.water.is_none() {
            if let Some(w) = self.off_level(lines, x, z, r, level, true) {
                r.ground = w + BANK_LIFT;
                r.bank = Some(w);
                return;
            }
        }
        r.water = Some(level);
        r.dir = 0;
        r.dry_bed = false;
    }

    /// **The lakes' step of the column** (issue #353 part 3, #354 decision 6, the
    /// prototype's): after the rivers have carved, a column inside a lake's
    /// outline is the lake's floor ([`hydro::lake_ground`](super::hydro::lake_ground)) with the lake's water over it, or, in a dry
    /// lake, a bare flat at its height; a column outside it that holds no river's
    /// water is lifted to the water and 0.3 within [`SHORE_LIFT_REACH`] of the shore
    /// and never higher than the bank that climbs from the shore at the steepness
    /// `sv` (the prototype's `h + 0.4 + 1.2 sv d^2 / (d + 8)`), so the shore is a
    /// bank and not a wall. **The same function for the single column, the tile and
    /// the coarse levels' columns**; a lake pulls the columns inside its own reach
    /// only, so the answer is the same whichever area asked for the lake.
    ///
    /// The sea beats a lake: no lake is worked out for a plane under the sea (the
    /// caller). A lake's water top is [`bed_height`] of its level, so a lake less than
    /// a block over the sea is drawn at the sea (decision 12).
    ///
    /// **The bank toward a river at another level** (§12.32): inside the outline a column
    /// within [`STILL_BANK`] of a river's column that stands a block or more off the lake's
    /// level is ground over both waters, and the lake is drawn in by it; but where that
    /// river enters or leaves ([`Mouth`]) it passes the bank at the lake's level. The
    /// bank, and the shore the lake lifts, hold the lake's water back (`Raised::bank`): no
    /// cave opens in them under its level.
    pub(crate) fn lakes_step(
        &self,
        sv: &mut dyn FnMut() -> f64,
        lines: Lines,
        x: f64,
        z: f64,
        r: &mut Raised,
    ) {
        for l in &self.lakes {
            let reach = LAKE_REACH * l.r + LAKE_PAD;
            if (x - l.x).abs() >= reach || (z - l.z).abs() >= reach {
                continue;
            }
            let d = l.sdf(x, z);
            let top = f64::from(bed_height(l.h)) / 256.0;
            if d < 0.0 {
                // Overlapping lakes: the one with the highest water holds the point
                // (`hydro::lake_over`), the same answer as the cell's and the line's.
                if super::hydro::lake_over(&self.lakes, x, z).is_some_and(|w| w.id != l.id) {
                    continue;
                }
                r.dir = 0;
                r.dry_bed = false;
                let beside = if l.dry {
                    None
                } else {
                    self.off_level(lines, x, z, r, top, false)
                };
                if let Some(w) = beside {
                    if let Some(m) = self.mouth_at(l, x, z) {
                        r.ground = top - BED_DEPTH - BED_ROOT * m.half.sqrt();
                        r.water = Some(top);
                        r.dir = m.dir;
                    } else {
                        let over = top.max(w);
                        r.ground = over + BANK_LIFT;
                        r.water = None;
                        r.bank = Some(over);
                    }
                    continue;
                }
                // The lake's ground is `hydro::lake_ground`, written there once.
                r.ground = super::hydro::lake_ground(l, x, z).unwrap_or(top);
                r.water = (!l.dry).then_some(top);
                continue;
            }
            // Beside the notch of a river that falls away from the lake, the end of its
            // channel is a round pool at the lake's level over the fall: bank as well.
            if r.water.is_some_and(|w| (w - top).abs() < 1.0 / 256.0)
                && self.beside_a_notch(l, x, z)
            {
                r.water = None;
                r.dir = 0;
                r.ground = top + BANK_LIFT;
            }
            if r.water.is_none() {
                let mut g = r.ground;
                if d < SHORE_LIFT_REACH {
                    g = g.max(top + BANK_LIFT);
                    if !l.dry {
                        r.bank = Some(r.bank.map_or(top, |b| b.max(top)));
                    }
                }
                // Where a river's bank stands (within `NEAR_REACH` of its water) the
                // river's own rule shaped the ground: the lake's cap would cut it away
                // (the coordinator's review of #575, point 7).
                // The steepness is asked only where the cap can bite: it is never under
                // `LEAST_STEEPNESS`, so a ground at or under the cap of that steepness
                // is the cap's answer to the bit (point 4 of the review: most columns).
                let lowest_cap = top + 0.4 + 1.2 * LEAST_STEEPNESS * d * d / (d + 8.0);
                if r.near < NEAR_REACH || g <= lowest_cap {
                    r.ground = g;
                } else {
                    let cap = top + 0.4 + 1.2 * sv() * d * d / (d + 8.0);
                    r.ground = g.min(cap).max(g.min(top + BANK_LIFT));
                }
            }
        }
    }

    /// Whether the water at `level` (its top block) of a cell of `w` columns with its middle
    /// at `(x, z)` can be the channel's round end at the mouth of a river that falls away
    /// from a lake (or into it).
    fn by_a_fall(&self, x: f64, z: f64, w: f64, level: i32) -> bool {
        self.mouths.iter().filter(|m| m.falls).any(|m| {
            let (along, beside) = m.seen_from(x, z);
            along * along + beside * beside <= (m.hw + w + STILL_BANK).powi(2)
                && self
                    .lakes
                    .iter()
                    .any(|l| l.id == m.lake && bed_height(l.h).div_euclid(256) == level)
        })
    }

    /// Whether `(x, z)`, outside the outline of `l`, lies in the channel's round end at the
    /// mouth of a river that falls away from it (or into it), beside the notch. (Which side
    /// of the mouth is not asked: the first piece of a line is short and points its own way.)
    fn beside_a_notch(&self, l: &Lake, x: f64, z: f64) -> bool {
        self.mouths
            .iter()
            .filter(|m| m.falls && m.lake == l.id)
            .any(|m| {
                let (along, beside) = m.seen_from(x, z);
                beside > m.half && along * along + beside * beside <= m.hw * m.hw
            })
    }
}

/// The compass direction of `(dx, dz)`, 1 to 8 counter-clockwise from east (the
/// maps' own order, [`DX`](super::map::node::DX) and `DZ` plus one), 0 for no
/// direction. By comparison alone: no trigonometry, so every platform agrees.
pub fn compass(dx: f64, dz: f64) -> u8 {
    if dx == 0.0 && dz == 0.0 {
        return 0;
    }
    // tan 22.5 degrees.
    const T: f64 = 0.414_213_562_373_095;
    let (ax, az) = (dx.abs(), dz.abs());
    let d = if az <= ax * T {
        if dx > 0.0 {
            0
        } else {
            4
        }
    } else if ax <= az * T {
        if dz > 0.0 {
            2
        } else {
            6
        }
    } else {
        match (dx > 0.0, dz > 0.0) {
            (true, true) => 1,
            (false, true) => 3,
            (false, false) => 5,
            (true, false) => 7,
        }
    };
    d + 1
}

/// A column in blocks, relative to the sea: what the voxels store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocks {
    /// The surface block's height above the sea (its floor).
    pub surface: i32,
    /// The ground that block is the floor of, 1/256 block above the sea; the block's own
    /// height in a column of water. **What a canyon's lift takes**: a ground rounded down
    /// before the lift and again after it lies up to a block under that of the column
    /// beside it, and such a column stood dry in the midst of the water.
    pub ground: i32,
    /// The highest block of the river's water above the sea, and how much of it
    /// is full in sixteenths (1 to 16); `None` for a column no river stands in.
    pub water: Option<(i32, u8)>,
    pub dir: u8,
    /// The column lies in a dry bed: nothing grows in it.
    pub dry_bed: bool,
    /// The top block of the still water the column holds back, above the sea
    /// ([`Raised::bank`]); `None` in a column of water.
    pub bank: Option<i32>,
}

/// [`Raised`] in blocks. The water's top block is the floor of its level and its
/// top face stands `fill / 16` up it, so the surface rises by a sixteenth where
/// the level does and never above the block's top (the bank's plane, which the
/// ground's own floor keeps at or over it); the bed is at least one block under
/// that top, so a river's channel always holds water.
pub fn blocks(r: &Raised) -> Blocks {
    let floor = r.ground.floor() as i32;
    match r.water {
        None => Blocks {
            surface: floor,
            ground: (r.ground * 256.0).floor() as i32,
            water: None,
            dir: 0,
            dry_bed: r.dry_bed,
            bank: r.bank.map(|b| b.floor() as i32),
        },
        Some(h) => {
            let top = h.floor() as i32;
            let fill = ((h - f64::from(top)) * 16.0).floor() as u8 + 1;
            let surface = floor.min(top - 1);
            Blocks {
                surface,
                ground: surface * 256,
                water: Some((top, fill.min(16))),
                dir: r.dir,
                dry_bed: false,
                bank: None,
            }
        }
    }
}

/// The rivers over an area of columns: the segments within [`PAD`] of it, and the
/// steepness of every 32-block cell it touches, made once (**one query per
/// tile**: [`Hydro::near_area`], never per column).
pub struct Rivers {
    maps: Arc<Maps>,
    reach: Reach,
    /// The cells of 32 x 32 blocks over the area: the first one's indices, the
    /// width, and the climb of each.
    cell0: [i32; 2],
    cells: [usize; 2],
    climbs: Vec<std::sync::OnceLock<Climb>>,
    /// The winner ([`Reach::winner`]) of each lattice point (the multiples of [`SUB`]
    /// the area's squares have for corners): the first point's indices, how many each
    /// way, and each point's, worked out when first asked.
    lat0: [i32; 2],
    lat: [usize; 2],
    winners: Vec<std::sync::OnceLock<u32>>,
    /// The same for the middle of each square (`SUB / 2` on from the lattice point).
    middles: Vec<std::sync::OnceLock<u32>>,
    /// For each [`SUB`]-block square, the positions in its cell's climb of the segments
    /// its columns read the channel, the bank and the dry bed from: those of the cell's
    /// `reads` within reach of the square alone.
    reads: Vec<std::sync::OnceLock<Vec<u32>>>,
    /// Segment indices by 128-block bucket of the area plus [`PAD`]: a cell asks the
    /// buckets round it, not every segment of the reach.
    grid: Grid,
    /// (`None` when no line is in reach: nothing reads it then.)
    steep: Option<<Steep as Steepness>::Near>,
    /// The rock's tilt over the cells, for the climbs through its layers; `None` without a
    /// line in reach, or without rock.
    tilts: Option<Tilts>,
    /// How high a mountain's own form carries the land over the cells, and how steep it is in
    /// their middles; `None` without a line in reach, or where no mountain reaches the area.
    mountain: Option<[Corners; 2]>,
    /// The highest water of the wet segments of the reach.
    highest: i32,
    /// Every column of the area, worked out once, when first asked: the rule is
    /// a loop over the segments and the voxels ask a column many times (a row
    /// each, a neighbour each). The area belongs to one job.
    area: ([i32; 2], [usize; 2]),
    /// Empty for an area wider than [`MEMO_SIDE`]: see there.
    memo: Vec<std::sync::OnceLock<Option<Blocks>>>,
    /// How many columns the rule was worked out for: what a test bounds by the
    /// area's size.
    worked: std::sync::atomic::AtomicU64,
    /// What of all this wets the ground: made when a world with biomes first asks.
    soaks: std::sync::OnceLock<Soaks>,
}

impl std::fmt::Debug for Rivers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rivers({} segments)", self.reach.len())
    }
}

/// The widest side, in columns, of an area whose columns are kept once worked out.
/// *Chosen:* a node's tile of level 3 is the widest a job asks for one column many
/// times (a row of voxels each, a neighbour each), 128 columns across with its
/// border and the lattice's slack inside 160. A far patch's area is 512 or 1,024
/// across and asks a column a few times, not once a row: a memo there would be
/// 25 MB of slots a job (1,024 x 1,024 of 24 bytes) for a river in reach somewhere.
pub const MEMO_SIDE: usize = 160;

/// Bucket side of [`Grid`], blocks.
const BUCKET: f64 = 128.0;

/// The segments of a [`Reach`] filed by the 128-block buckets their bounding boxes
/// touch, so that a cell finds its candidates without walking the reach.
#[derive(Default)]
struct Grid {
    x0: i64,
    z0: i64,
    w: usize,
    h: usize,
    buckets: Vec<Vec<u32>>,
}

impl Grid {
    fn of(reach: &Reach) -> Self {
        if reach.segs.is_empty() {
            return Self::default();
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for s in &reach.segs {
            for (x, z) in [(s.x, s.z), (s.x + s.dx * s.len, s.z + s.dz * s.len)] {
                lo = [lo[0].min(x), lo[1].min(z)];
                hi = [hi[0].max(x), hi[1].max(z)];
            }
        }
        let (x0, z0) = (
            (lo[0] / BUCKET).floor() as i64,
            (lo[1] / BUCKET).floor() as i64,
        );
        let (w, h) = (
            ((hi[0] / BUCKET).floor() as i64 - x0 + 1) as usize,
            ((hi[1] / BUCKET).floor() as i64 - z0 + 1) as usize,
        );
        let mut buckets = vec![Vec::new(); w * h];
        for (i, s) in reach.segs.iter().enumerate() {
            let (ex, ez) = (s.x + s.dx * s.len, s.z + s.dz * s.len);
            let b = |v: f64, o: i64| (v / BUCKET).floor() as i64 - o;
            for bz in b(s.z.min(ez), z0)..=b(s.z.max(ez), z0) {
                for bx in b(s.x.min(ex), x0)..=b(s.x.max(ex), x0) {
                    buckets[bz as usize * w + bx as usize].push(i as u32);
                }
            }
        }
        Self {
            x0,
            z0,
            w,
            h,
            buckets,
        }
    }

    /// Ascending indices of every segment whose box touches a bucket within [`PAD`]
    /// (and a little over) of `[lo, hi]`: a superset of those within [`PAD`].
    fn near(&self, lo: [f64; 2], hi: [f64; 2]) -> Vec<u32> {
        let pad = PAD + 1.0;
        let cl =
            |v: f64, o: i64, n: usize| (((v / BUCKET).floor() as i64) - o).clamp(0, n as i64 - 1);
        if self.w == 0 {
            return Vec::new();
        }
        let (bx0, bx1) = (
            cl(lo[0] - pad, self.x0, self.w),
            cl(hi[0] + pad, self.x0, self.w),
        );
        let (bz0, bz1) = (
            cl(lo[1] - pad, self.z0, self.h),
            cl(hi[1] + pad, self.z0, self.h),
        );
        let mut out = Vec::new();
        for bz in bz0..=bz1 {
            for bx in bx0..=bx1 {
                out.extend_from_slice(&self.buckets[bz as usize * self.w + bx as usize]);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Blocks per cell of the steepness the climb reads (map level 3's spacing).
const CELL: i32 = 32;

/// Blocks per square of the lists a column reads, and how many make a [`CELL`].
pub const SUB: i32 = 8;

impl Rivers {
    /// The rivers over the columns `[min, max]` (blocks, inclusive), asked of
    /// `near`, which the caller keeps from tile to tile.
    pub fn over(
        maps: &Arc<Maps>,
        near: &mut Near,
        min: [i32; 2],
        max: [i32; 2],
        _plane_max: f64,
    ) -> Self {
        let hydro = Hydro::new(maps.clone());
        hydro.near_area(
            [f64::from(min[0] - SUB) - PAD, f64::from(min[1] - SUB) - PAD],
            [
                f64::from(max[0] + 1 + SUB) + PAD,
                f64::from(max[1] + 1 + SUB) + PAD,
            ],
            0,
            near,
        );
        Self::over_found(maps, near, min, max)
    }

    /// **The lakes alone** over the columns `[min, max]` for a far patch of quads of
    /// `q` blocks, wider than a tile's lattice: the lakes of the map level that
    /// answers `q` ([`Hydro::lakes_area`]), no river line (a wide quad draws none,
    /// #355). A column is the same read from here as from [`over`](Self::over):
    /// the lake record is one record on every level and pulls the columns within its
    /// own reach only.
    pub fn over_lakes(
        maps: &Arc<Maps>,
        near: &mut Near,
        min: [i32; 2],
        max: [i32; 2],
        q: i32,
    ) -> Self {
        let hydro = Hydro::new(maps.clone());
        let pad = LAKE_PAD + f64::from(SUB);
        hydro.lakes_area(
            [f64::from(min[0]) - pad, f64::from(min[1]) - pad],
            [f64::from(max[0] + 1) + pad, f64::from(max[1] + 1) + pad],
            q,
            near,
        );
        Self::over_found(maps, near, min, max)
    }

    /// The rivers over `[min, max]` from what `near` found.
    fn over_found(maps: &Arc<Maps>, near: &Near, min: [i32; 2], max: [i32; 2]) -> Self {
        let mut reach = Reach::default();
        reach.fill(near);
        let (w, h) = (
            (max[0] - min[0] + 1) as usize,
            (max[1] - min[1] + 1) as usize,
        );
        if reach.is_empty() {
            // No line and no lake in reach: nothing is allocated or worked out.
            return Self {
                maps: maps.clone(),
                reach,
                cell0: [0, 0],
                cells: [0, 0],
                climbs: Vec::new(),
                lat0: [0, 0],
                lat: [0, 0],
                winners: Vec::new(),
                middles: Vec::new(),
                reads: Vec::new(),
                grid: Grid::default(),
                steep: None,
                tilts: None,
                mountain: None,
                highest: 0,
                area: (min, [w, h]),
                memo: Vec::new(),
                worked: std::sync::atomic::AtomicU64::new(0),
                soaks: Default::default(),
            };
        }
        if reach.segs.is_empty() {
            // Lakes alone: no climbs, winners or memo (a far patch is wide and asks
            // each column once); the steepness of a column's 32-block cell is read
            // when a column needs it for a shore.
            let steep = maps.steepness().near(
                [f64::from(min[0] - CELL), f64::from(min[1] - CELL)],
                [f64::from(max[0] + CELL), f64::from(max[1] + CELL)],
            );
            let highest = reach
                .lakes
                .iter()
                .filter(|l| !l.dry)
                .map(|l| (f64::from(bed_height(l.h)) / 256.0).ceil() as i32)
                .chain(
                    reach
                        .pools
                        .iter()
                        .filter(|p| p.level.is_finite())
                        .map(|p| p.level.ceil() as i32),
                )
                .max()
                .unwrap_or(0);
            return Self {
                maps: maps.clone(),
                reach,
                cell0: [0, 0],
                cells: [0, 0],
                climbs: Vec::new(),
                lat0: [0, 0],
                lat: [0, 0],
                winners: Vec::new(),
                middles: Vec::new(),
                reads: Vec::new(),
                grid: Grid::default(),
                steep: Some(steep),
                tilts: None,
                mountain: None,
                highest,
                area: (min, [w, h]),
                memo: if w <= MEMO_SIDE && h <= MEMO_SIDE {
                    (0..w * h).map(|_| std::sync::OnceLock::new()).collect()
                } else {
                    Vec::new()
                },
                worked: std::sync::atomic::AtomicU64::new(0),
                soaks: Default::default(),
            };
        }
        let (c0, c1) = (
            [
                (min[0] - SUB).div_euclid(CELL),
                (min[1] - SUB).div_euclid(CELL),
            ],
            [
                (max[0] + SUB).div_euclid(CELL),
                (max[1] + SUB).div_euclid(CELL),
            ],
        );
        // The lattice points of the squares of the area: every multiple of SUB from
        // the one at or under the first column to the one over the last.
        let lat0 = [min[0].div_euclid(SUB), min[1].div_euclid(SUB)];
        let lat = [
            (max[0].div_euclid(SUB) + 1 - lat0[0] + 1) as usize,
            (max[1].div_euclid(SUB) + 1 - lat0[1] + 1) as usize,
        ];
        let cells = [(c1[0] - c0[0] + 1) as usize, (c1[1] - c0[1] + 1) as usize];
        let steep_s = maps.steepness();
        let steep = steep_s.near(
            [f64::from(c0[0] * CELL), f64::from(c0[1] * CELL)],
            [f64::from((c1[0] + 1) * CELL), f64::from((c1[1] + 1) * CELL)],
        );
        let (first, last) = (c0.map(|c| c * CELL), c1.map(|c| (c + 1) * CELL));
        let [wide, high] = [0, 1].map(|k| f64::from(last[k] - first[k]));
        let far = (wide * wide + high * high).sqrt();
        let middle = [0, 1].map(|k| 0.5 * (f64::from(first[k]) + f64::from(last[k])));
        let on_a_mountain =
            far > LIFTS_WITHIN || steep_s.lifts_within(&steep, middle[0], middle[1], far);
        let climbs: Vec<std::sync::OnceLock<Climb>> = (0..cells[0] * cells[1])
            .map(|_| std::sync::OnceLock::new())
            .collect();
        let grid = Grid::of(&reach);
        let highest = reach
            .segs
            .iter()
            .filter(|s| s.wet)
            .map(|s| s.h.ceil() as i32)
            .chain(
                reach
                    .lakes
                    .iter()
                    .filter(|l| !l.dry)
                    .map(|l| (f64::from(bed_height(l.h)) / 256.0).ceil() as i32),
            )
            .chain(
                reach
                    .pools
                    .iter()
                    .filter(|p| p.level.is_finite())
                    .map(|p| p.level.ceil() as i32),
            )
            .max()
            .unwrap_or(0);
        Self {
            maps: maps.clone(),
            reach,
            cell0: c0,
            cells,
            climbs,
            lat0,
            lat,
            winners: (0..lat[0] * lat[1])
                .map(|_| std::sync::OnceLock::new())
                .collect(),
            middles: (0..lat[0] * lat[1])
                .map(|_| std::sync::OnceLock::new())
                .collect(),
            reads: (0..lat[0] * lat[1])
                .map(|_| std::sync::OnceLock::new())
                .collect(),
            grid,
            steep: Some(steep),
            tilts: steep_s.tilts(first, last),
            mountain: on_a_mountain.then(|| {
                // (The middles of the cells round the outer ones as well.)
                let (from, to) = (first.map(|v| v - CELL), last.map(|v| v + CELL));
                [
                    Corners::over(LATTICE, first, last),
                    Corners::over(CELL, from, to),
                ]
            }),
            highest,
            area: (min, [w, h]),
            memo: if w <= MEMO_SIDE && h <= MEMO_SIDE {
                (0..w * h).map(|_| std::sync::OnceLock::new()).collect()
            } else {
                Vec::new()
            },
            worked: std::sync::atomic::AtomicU64::new(0),
            soaks: Default::default(),
        }
    }

    /// The waters among them that wet the ground of the area (`docs/BIOMES.md` §5).
    pub(super) fn soaks(&self) -> &Soaks {
        self.soaks.get_or_init(|| {
            let ([x, z], [w, h]) = self.area;
            let last = [x + w as i32 - 1, z + h as i32 - 1];
            Soaks::over(&self.reach, [x, z], last, 1, self.maps.wet_by_squares())
        })
    }

    /// The highest water of the lines within reach, blocks above the sea.
    pub fn highest_water(&self) -> i32 {
        self.highest
    }

    /// Whether `(x, z)` is a column of the area the lines were asked for: only
    /// those are answered from here (the tile's lattice reaches a little past it).
    pub fn contains(&self, x: i32, z: i32) -> bool {
        let ([x0, z0], [w, h]) = self.area;
        x >= x0 && z >= z0 && ((x - x0) as usize) < w && ((z - z0) as usize) < h
    }

    /// **Whether the cell of `w` x `w` columns at `(x0, z0)` is a river's, and its
    /// water's top block above the sea** (issue #354, the lead's rule for the
    /// coarse levels, so that a course is whole or absent and never a row of
    /// dashes): the river's full width is at least `w / 2` and the line passes
    /// through the cell, that is, the cell's middle is within `max(half width,
    /// w / 2 * sqrt 2)` of it (the cell's own half diagonal: a line that clips a
    /// corner passes through the cell too; the lead's rule said `w / 2`). A narrower river is not drawn at this width at all. Of the
    /// nearest such line, its level at the nearest point.
    ///
    /// Where a river falls away from a lake its channel lies at the lake's level over the
    /// bank on both sides of its notch: there a cell whose middle column is bank is none.
    pub fn wet_cell(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
        let (mx, mz) = (x0 + w / 2, z0 + w / 2);
        self.wet_cell_of_a_river(x0, z0, w)
            .filter(|&y| {
                let (fx, fz) = (f64::from(mx), f64::from(mz));
                !(self.reach.by_a_fall(fx, fz, f64::from(w), y) && self.is_bank(mx, mz))
            })
            .or_else(|| self.lake_cell(x0, z0, w))
    }

    /// **A lake's cell**, as a river's is whole or absent: the cell of `w` x `w`
    /// columns is a lake's when its middle lies inside the outline of a lake that
    /// holds water, and its water's top block is the lake's ([`bed_height`]). The
    /// lakes of a reach never overlap rivers (a line is cut at the shore), so a cell
    /// is a river's or a lake's, never both. Where the column at its middle is the lake's
    /// bank ([`Reach::lakes_step`]) the cell is none.
    fn lake_cell(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
        let (mx, mz) = (
            f64::from(x0) + f64::from(w - 1) / 2.0,
            f64::from(z0) + f64::from(w - 1) / 2.0,
        );
        super::hydro::lake_over(self.reach.lakes.iter(), mx, mz)
            .filter(|l| !l.dry && !self.is_bank(x0 + w / 2, z0 + w / 2))
            .map(|l| (f64::from(bed_height(l.h)) / 256.0).floor() as i32)
    }

    /// Whether the column `(x, z)`, inside a lake's outline, is the lake's bank; `false` for
    /// one outside the area, whose lines are not here.
    fn is_bank(&self, x: i32, z: i32) -> bool {
        if self.reach.segs.is_empty() || !self.contains(x, z) {
            return false;
        }
        let (i, j) = (
            x.div_euclid(CELL) - self.cell0[0],
            z.div_euclid(CELL) - self.cell0[1],
        );
        let climb = self.climb_of(i as usize, j as usize);
        // Most of a lake has no river within reach. (Inside an outline nothing is read of
        // the plane, here the sea's level: not kept, as the column's own answer is.)
        !self
            .reads_of(climb, x.div_euclid(SUB), z.div_euclid(SUB))
            .is_empty()
            && self
                .work_out_with(x, z, 0, How::Winners)
                .is_some_and(|b| b.bank.is_some())
    }

    fn wet_cell_of_a_river(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
        // For a cell of at most 16 columns (inside one 32-block cell) the segments
        // of that cell's climb are enough: a line that counts is at most
        // `half * sqrt 2` from the middle with a half width of at least `half / 2`,
        // so at most `0.92 * half <= 7.4` blocks from its edge, and the climb keeps
        // every wet segment whose edge is within [`LIFT_REACH`] (10) of the cell.
        if (2..=16).contains(&w) {
            let (i, j) = (
                x0.div_euclid(CELL) - self.cell0[0],
                z0.div_euclid(CELL) - self.cell0[1],
            );
            if i >= 0 && j >= 0 && (i as usize) < self.cells[0] && (j as usize) < self.cells[1] {
                let climb = self.climb_of(i as usize, j as usize);
                return self.wet_among(
                    climb.idx.iter().map(|&k| &self.reach.segs[k as usize]),
                    x0,
                    z0,
                    w,
                );
            }
        }
        self.wet_cell_by_the_whole_reach(x0, z0, w)
    }

    /// The climb of cell `(i, j)` of the area (made when first asked).
    fn climb_of(&self, i: usize, j: usize) -> &Climb {
        self.climbs[j * self.cells[0] + i].get_or_init(|| {
            let (cx, cz) = (i as i32 + self.cell0[0], j as i32 + self.cell0[1]);
            let lo = [f64::from(cx * CELL), f64::from(cz * CELL)];
            self.make_climb(
                (cx, cz),
                lo,
                [lo[0] + f64::from(CELL), lo[1] + f64::from(CELL)],
            )
        })
    }

    /// The winner of the lattice point `(i, j)` (in multiples of [`SUB`]): worked
    /// out from the climb of the cell the point stands in, once.
    fn winner_at(&self, i: i32, j: i32) -> u32 {
        let slot = (j - self.lat0[1]) as usize * self.lat[0] + (i - self.lat0[0]) as usize;
        *self.winners[slot].get_or_init(|| self.winner_of_point(i * SUB, j * SUB, true))
    }

    /// The positions in `climb` (the cell's) the columns of the square `(i, j)` read
    /// the channel, the bank and a dry bed from: the cell's own `reads` that reach the
    /// square, a few of them.
    fn reads_of(&self, climb: &Climb, i: i32, j: i32) -> &[u32] {
        let slot = (j - self.lat0[1]) as usize * self.lat[0] + (i - self.lat0[0]) as usize;
        self.reads[slot].get_or_init(|| {
            let lo = [f64::from(i * SUB), f64::from(j * SUB)];
            let hi = [lo[0] + f64::from(SUB), lo[1] + f64::from(SUB)];
            climb
                .reads
                .iter()
                .copied()
                .filter(|&k| {
                    let s = &self.reach.segs[climb.idx[k as usize] as usize];
                    let e = (s.distance_at_least(lo, hi) - s.hw).max(0.0);
                    (s.wet && e < NEAR_REACH) || (s.bed && e <= 0.0)
                })
                .collect()
        })
    }

    /// The winners that pull the columns of the square `(i, j)`: those at its four
    /// corners, and, **where the corners disagree**, the one at its middle (where they
    /// all name the same segment the middle is taken to as well). `full` finds each
    /// by going through every segment.
    fn winners_for(&self, i: i32, j: i32, full: bool) -> [u32; 5] {
        let c = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| {
            if full {
                self.winner_of_point((i + a) * SUB, (j + b) * SUB, false)
            } else {
                self.winner_at(i + a, j + b)
            }
        });
        let middle = if c.iter().all(|&w| w == c[0]) {
            NO_SEG
        } else if full {
            self.winner_of_point(i * SUB + SUB / 2, j * SUB + SUB / 2, false)
        } else {
            self.middle_at(i, j)
        };
        [c[0], c[1], c[2], c[3], middle]
    }

    /// The winner at the middle of the square whose first corner is `(i, j)`.
    fn middle_at(&self, i: i32, j: i32) -> u32 {
        let slot = (j - self.lat0[1]) as usize * self.lat[0] + (i - self.lat0[0]) as usize;
        *self.middles[slot]
            .get_or_init(|| self.winner_of_point(i * SUB + SUB / 2, j * SUB + SUB / 2, true))
    }

    /// The winner at the point `(px, pz)`, by the pruned search or the full one.
    fn winner_of_point(&self, px: i32, pz: i32, prune: bool) -> u32 {
        let (ci, cj) = (
            px.div_euclid(CELL) - self.cell0[0],
            pz.div_euclid(CELL) - self.cell0[1],
        );
        let climb = self.climb_of(ci as usize, cj as usize);
        let at = (f64::from(px), f64::from(pz));
        let (form, rock) = (self.form_at(px, pz), self.rock_at(px, pz));
        self.reach.winner(climb, at, form, rock, prune)
    }

    /// How high a mountain's own form carries the column `(x, z)`, blocks, 0 off every mountain:
    /// its own where the maps' ground is fitted ([`LATTICE`]), and between those the mix of
    /// theirs, as the ground is. In whole 1/256 blocks there, as a line's point has it.
    fn form_at(&self, x: i32, z: i32) -> f64 {
        let (Some([forms, _]), Some(near)) = (&self.mountain, &self.steep) else {
            return 0.0;
        };
        let steep = self.maps.steepness();
        forms.at(x, z, |x, z| {
            (steep.lift(near, 3, x, z) * 256.0).floor() / 256.0
        })
    }

    /// What a line's climb to the column `(x, z)` in the cell of `climb` goes by. The land is as
    /// steep as in the cell's middle; on a mountain, where that changes from cell to cell, as the
    /// middles of the four cells round the column have it together, or the ground had a stair of
    /// up to ten blocks along the cells' borders.
    fn way_to(&self, climb: &Climb, x: i32, z: i32) -> Way<'_> {
        let (form, rock) = (self.form_at(x, z), self.rock_at(x, z));
        let mut sv = climb.sv;
        if let (true, Some([_, middles]), Some(near)) = (form > 0.0, &self.mountain, &self.steep) {
            let (steep, half) = (self.maps.steepness(), CELL / 2);
            let mixed = middles.at(x - half, z - half, |x, z| {
                let [x, z] = [x, z].map(|v| v + f64::from(half));
                steep.steep(near, 3, x, z, 1.0)
            });
            sv += (mixed - sv) * mountain_share(form);
        }
        Way { form, sv, rock }
    }

    /// The rock a climb to the column `(x, z)` goes through, and its tilt there: the tilt
    /// the plane at the column was fitted with.
    fn rock_at(&self, x: i32, z: i32) -> Option<(&Stack, i64)> {
        let steep = self.maps.steepness();
        let (near, tilts) = (self.steep.as_ref()?, self.tilts.as_ref()?);
        Some((steep.rock()?, steep.tilt_over(tilts, near, x, z).into()))
    }

    /// The climb over the rectangle `[lo, hi]` inside the cell `cell`, read at that
    /// cell's steepness.
    fn make_climb(&self, cell: (i32, i32), lo: [f64; 2], hi: [f64; 2]) -> Climb {
        let steep = self.maps.steepness();
        let (mx, mz) = (
            f64::from(cell.0 * CELL) + f64::from(CELL) / 2.0,
            f64::from(cell.1 * CELL) + f64::from(CELL) / 2.0,
        );
        let (form, rock) = (
            self.form_at(mx as i32, mz as i32),
            self.rock_at(mx as i32, mz as i32),
        );
        let near = self.steep.as_ref().expect("lines are in reach");
        let among = self.grid.near(lo, hi);
        let sv = steep.steep(near, 3, mx, mz, 1.0);
        self.reach.climb_among(&among, sv, lo, hi, form, rock)
    }

    /// [`wet_cell`](Self::wet_cell) over every segment of the reach: the rule's
    /// own statement, which the short list must agree with.
    pub fn wet_cell_by_the_whole_reach(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
        self.wet_among(self.reach.segs.iter(), x0, z0, w)
    }

    fn wet_among<'a>(
        &self,
        segs: impl Iterator<Item = &'a Seg>,
        x0: i32,
        z0: i32,
        w: i32,
    ) -> Option<i32> {
        let half = f64::from(w) / 2.0;
        let (mx, mz) = (
            f64::from(x0) + f64::from(w - 1) / 2.0,
            f64::from(z0) + f64::from(w - 1) / 2.0,
        );
        let mut best: Option<(f64, f64)> = None;
        for s in segs.filter(|s| s.wet && 2.0 * s.hw >= half) {
            let (px, pz) = (mx - s.x, mz - s.z);
            let a = (px * s.dx + pz * s.dz).clamp(0.0, s.len);
            let (ex, ez) = (px - a * s.dx, pz - a * s.dz);
            let d = (ex * ex + ez * ez).sqrt();
            if d <= s.hw.max(half * std::f64::consts::SQRT_2) && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, s.h - s.g * a));
            }
        }
        best.map(|(_, level)| level.floor() as i32)
    }

    /// How many columns the rule has been worked out for ([`Rivers::column`] asks
    /// each column of the area at most once).
    #[cfg(test)]
    pub fn worked(&self) -> u64 {
        self.worked.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How far the column `(x, z)` is from the nearest river line, blocks (`f64::MAX` without
    /// one): within [`PAD`] a line may pull it.
    #[cfg(test)]
    pub fn to_a_line(&self, x: i32, z: i32) -> f64 {
        let at = [f64::from(x), f64::from(z)];
        let end = |s: &Seg| [s.x + s.dx * s.len, s.z + s.dz * s.len];
        (self.reach.segs.iter())
            .map(|s| super::hydro::segment_distance(at, [s.x, s.z], end(s)))
            .fold(f64::MAX, f64::min)
    }

    /// How many column slots the area keeps (0 for an area wider than
    /// [`MEMO_SIDE`], and where no line is in reach).
    #[cfg(test)]
    pub fn memo_len(&self) -> usize {
        self.memo.len()
    }

    /// No line within reach of the area: nothing here changes any column.
    pub fn is_empty(&self) -> bool {
        self.reach.is_empty()
    }

    /// The column `(x, z)`, whose plane (the maps' ground) is `plane`, 1/256 block
    /// above the sea, in blocks; `None` where the rivers change nothing (no
    /// line in reach, or the ground the plane's own to the bit), so that a column
    /// no river touches is the one the maps give.
    pub fn column(&self, x: i32, z: i32, plane: i32) -> Option<Blocks> {
        if self.reach.is_empty() {
            return None;
        }
        assert!(
            self.contains(x, z),
            "a column outside the area the rivers were asked for"
        );
        let ([x0, z0], [w, _]) = self.area;
        match self.memo.get((z - z0) as usize * w + (x - x0) as usize) {
            Some(slot) => *slot.get_or_init(|| self.work_out(x, z, plane)),
            None => self.work_out(x, z, plane),
        }
    }

    /// The column worked out one way or another, no memo and no count: for the
    /// tests that the ways agree.
    #[cfg(test)]
    pub(crate) fn column_by(&self, x: i32, z: i32, plane: i32, how: How) -> Option<Blocks> {
        self.work_out_with(x, z, plane, how)
    }

    /// The ground (blocks above the sea, continuous) the column has one way or another.
    #[cfg(test)]
    pub(crate) fn ground_by(&self, x: i32, z: i32, plane: i32, how: How) -> f64 {
        let (i, j) = (
            x.div_euclid(CELL) - self.cell0[0],
            z.div_euclid(CELL) - self.cell0[1],
        );
        let climb = self.climb_of(i as usize, j as usize);
        let (fx, fz) = (f64::from(x), f64::from(z));
        let (si, sj) = (x.div_euclid(SUB), z.div_euclid(SUB));
        let winners = self.winners_for(si, sj, false);
        let from = match how {
            How::AllSegments => Pulls::All,
            _ => Pulls::Only(&winners),
        };
        self.reach
            .column_with(
                climb,
                (fx, fz),
                f64::from(plane) / 256.0,
                self.way_to(climb, x, z),
                from,
                self.reads_of(climb, si, sj),
            )
            .ground
    }

    fn work_out(&self, x: i32, z: i32, plane: i32) -> Option<Blocks> {
        self.worked
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.work_out_with(x, z, plane, How::Winners)
    }

    fn work_out_with(&self, x: i32, z: i32, plane: i32, how: How) -> Option<Blocks> {
        if self.reach.segs.is_empty() {
            return self.lakes_alone(x, z, plane);
        }
        let (i, j) = (
            x.div_euclid(CELL) - self.cell0[0],
            z.div_euclid(CELL) - self.cell0[1],
        );
        assert!(
            i >= 0 && j >= 0 && (i as usize) < self.cells[0] && (j as usize) < self.cells[1],
            "a column outside the area the rivers were asked for"
        );
        let climb = self.climb_of(i as usize, j as usize);
        let (fx, fz) = (f64::from(x), f64::from(z));
        let t = f64::from(plane) / 256.0;
        let (si, sj) = (x.div_euclid(SUB), z.div_euclid(SUB));
        // (Lakes alone in reach, no segment, were answered above by `lakes_alone`.)
        let winners = self.winners_for(si, sj, matches!(how, How::FullWinners));
        let from = match how {
            How::AllSegments => Pulls::All,
            _ => Pulls::Only(&winners),
        };
        let reads = self.reads_of(climb, si, sj);
        let way = self.way_to(climb, x, z);
        let mut r = (self.reach).column_with(climb, (fx, fz), t, way, from, reads);
        let lines = Some((climb, reads));
        // A plane under the sea is the sea floor: no lake is cut in it.
        if t >= 0.0 && !self.reach.lakes.is_empty() {
            self.reach
                .lakes_step(&mut || climb.sv, lines, fx, fz, &mut r);
        }
        if !self.reach.pools.is_empty() {
            self.reach.pools_step(lines, fx, fz, &mut r);
        }
        if r.is_the_plane(t) {
            return None;
        }
        Some(blocks(&r))
    }
}

impl Rivers {
    /// A column where only lakes are in reach: the plane and the lakes' step, no
    /// segment (the same step as [`work_out_with`](Self::work_out_with) ends in).
    fn lakes_alone(&self, x: i32, z: i32, plane: i32) -> Option<Blocks> {
        let t = f64::from(plane) / 256.0;
        let mut r = Raised {
            ground: t,
            water: None,
            dir: 0,
            dry_bed: false,
            near: f64::MAX,
            nearest_level: 0.0,
            beside: (f64::MAX, f64::MIN),
            bank: None,
        };
        let (fx, fz) = (f64::from(x), f64::from(z));
        if t >= 0.0 && !self.reach.lakes.is_empty() {
            let near = self.steep.as_ref().expect("lakes are in reach");
            let steep = self.maps.steepness();
            let (mx, mz) = (
                f64::from(x.div_euclid(CELL) * CELL + CELL / 2),
                f64::from(z.div_euclid(CELL) * CELL + CELL / 2),
            );
            let mut sv = || steep.steep(near, 3, mx, mz, 1.0);
            self.reach.lakes_step(&mut sv, None, fx, fz, &mut r);
        }
        self.reach.pools_step(None, fx, fz, &mut r);
        if r.is_the_plane(t) {
            return None;
        }
        Some(blocks(&r))
    }
}

/// How a column is worked out.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum How {
    /// The rule: pulled by the winners at the corners of its square, which were
    /// found by the pruned search.
    Winners,
    /// The same winners found by going through every segment of the cell's list.
    FullWinners,
    /// Pulled by every segment in reach: what the rule would be without the
    /// lattice. **Not the rule**; what the rule is measured against.
    AllSegments,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_steepness_is_the_plains() {
        let plain = crate::worldgen::map::steepness::PLAIN[3];
        assert!((LEAST_STEEPNESS - 0.45 * plain).abs() < 1e-12);
    }

    /// A straight line of `n` segments of 32 blocks from the origin along +x,
    /// falling `g` per block from `h`, wet and `hw` across.
    fn river(h: f64, g: f64, hw: f64, n: usize, dz: f64) -> Reach {
        let segs = (0..n)
            .map(|i| Seg {
                x: i as f64 * 32.0,
                z: dz,
                dx: 1.0,
                dz: 0.0,
                len: 32.0,
                h: h - g * 32.0 * i as f64,
                g,
                form: 0.0,
                form_g: 0.0,
                hw,
                wet: true,
                bed: false,
                e0: 8.0,
                dir: 1,
            })
            .collect();
        Reach {
            segs,
            lines: Vec::new(),
            lakes: Vec::new(),
            pools: Vec::new(),
            mouths: Vec::new(),
        }
    }

    /// **The winner may stand behind the lines that are put in order** ([`SORTED`]): with
    /// hundreds of lines through one cell, all about as low, the nearest pulls a point lowest,
    /// and that is any of them. The search finds it as the full one does.
    #[test]
    fn the_winner_may_stand_behind_the_lines_in_order() {
        let mut state = 1u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as f64 / f64::from(1u32 << 31)
        };
        let mut reach = river(0.0, 0.0, 0.25, 600, 0.0);
        for seg in &mut reach.segs {
            (seg.x, seg.z, seg.len) = (46.0 * next() - 10.0, 40.0 * next() - 4.0, 6.0);
            seg.h = 10.0 + 0.01 * next();
        }
        let climb = reach.climb(0.5, [0.0, 0.0], [32.0, 32.0]);
        let mut behind = 0;
        for (x, z) in (0..25).map(|k| (f64::from(k % 5 * 8), f64::from(k / 5 * 8))) {
            let want = reach.winner(&climb, (x, z), 0.0, None, false);
            assert_eq!(
                reach.winner(&climb, (x, z), 0.0, None, true),
                want,
                "{x} {z}"
            );
            let is_it = |o: &Near1| climb.idx[o.k as usize] == want;
            behind += usize::from(climb.ord.iter().position(is_it) >= Some(climb.sorted));
        }
        assert!(
            climb.sorted < climb.ord.len() && behind >= 5,
            "{behind} of 25"
        );
    }

    #[test]
    fn a_reach_without_lines_gives_the_plane_back_to_the_bit() {
        let reach = Reach::default();
        let climb = reach.climb(0.3, [-1e4; 2], [1e4; 2]);
        for t in [-3.5, 0.0, 0.3, 17.123_456, 400.0] {
            let r = reach.column(&climb, 5.0, 9.0, t, None);
            assert_eq!(r.ground.to_bits(), t.to_bits());
            assert_eq!(r.water, None);
        }
    }

    #[test]
    fn a_column_on_the_channel_is_water_over_a_bed() {
        let reach = river(30.0, 0.002, 4.0, 10, 0.0);
        let climb = reach.climb(0.3, [-1e4; 2], [1e4; 2]);
        let r = reach.column(&climb, 100.0, 1.0, 60.0, None);
        let level = 30.0 - 0.002 * 100.0;
        assert_eq!(r.water, Some(level));
        assert!((r.ground - (level - 0.6 - 0.35 * 2.0)).abs() < 1e-9);
        let b = blocks(&r);
        let (top, fill) = b.water.unwrap();
        assert!(b.surface < top, "the bed is under the water's top block");
        assert!((1..=16).contains(&fill));
        assert_eq!(b.dir, 1);
    }

    #[test]
    fn the_bed_is_a_block_under_the_water_even_where_the_level_ends_high_in_its_block() {
        // A level of 9.95: the continuous bed (9.95 - 0.95 = 9.0) floors to the
        // water's own block; the rule takes it one down.
        let r = Raised {
            ground: 9.99,
            water: Some(9.95),
            dir: 3,
            dry_bed: false,
            near: -1.0,
            nearest_level: 9.95,
            beside: (f64::MAX, f64::MIN),
            bank: None,
        };
        let b = blocks(&r);
        assert_eq!(b.water, Some((9, 15 + 1)));
        assert_eq!(b.surface, 8);
    }

    #[test]
    fn the_water_rises_by_sixteenths_and_never_falls_downstream() {
        let mut last = (i32::MAX, 16u8);
        for i in 0..2000 {
            let h = 20.0 - i as f64 * 0.003;
            let b = blocks(&Raised {
                ground: 0.0,
                water: Some(h),
                dir: 1,
                dry_bed: false,
                near: 0.0,
                nearest_level: h,
                beside: (f64::MAX, f64::MIN),
                bank: None,
            });
            let now = b.water.unwrap();
            assert!(
                (now.0, now.1) <= (last.0, last.1),
                "level {h}: {now:?} after {last:?}"
            );
            last = now;
        }
    }

    #[test]
    fn the_compass_has_eight_directions_by_comparison() {
        let d = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
        ];
        for (i, (x, z)) in d.iter().enumerate() {
            assert_eq!(compass(*x, *z), i as u8 + 1);
        }
        assert_eq!(compass(0.0, 0.0), 0);
        assert_eq!(compass(1.0, 0.41), 1);
        assert_eq!(compass(1.0, 0.42), 2);
    }

    /// The bank test on a straight river: every column beside the channel, as far
    /// out as the lift and the climb reach, stands in a block at least as high as
    /// the water's block at the nearest point. (The real-lines test is the one
    /// that matters, `bank_test_on_the_real_lines` in the world's tests; this is
    /// the rule alone.)
    #[test]
    fn a_straight_river_has_banks_above_its_water() {
        for (g, sv, hw) in [
            (0.0005, 0.05, 1.0),
            (0.01, 0.3, 4.0),
            (0.05, 0.3, 6.0),
            (0.2, 1.0, 2.0),
        ] {
            let reach = river(40.0, g, hw, 20, 0.0);
            let climb = reach.climb(sv, [-1e4; 2], [1e4; 2]);
            for xi in 0..600 {
                for zi in -30..=30 {
                    let (x, z) = (50.0 + xi as f64 * 0.7, zi as f64);
                    let r = reach.column(&climb, x, z, 80.0, None);
                    if r.water.is_some() || r.near >= 28.0 {
                        continue;
                    }
                    let b = blocks(&r);
                    let at = 40.0 - g * x.clamp(0.0, 640.0);
                    assert!(
                        b.surface >= at.floor() as i32,
                        "g {g} sv {sv} hw {hw} at ({x}, {z}): surface {} under the water's block {}",
                        b.surface,
                        at.floor()
                    );
                }
            }
        }
    }

    /// The lake of [`a_lake`] and the river that leaves it on the +x axis, `hw` half wide: it
    /// starts at the shore at the lake's level, 30, and lies at `bed(d)` `d` blocks on. Its
    /// first piece is short and points another way, as the maps' own lines do. With it where
    /// the shore is.
    fn a_lake_and_its_river(hw: f32, bed: impl Fn(f64) -> f64) -> (Reach, f64) {
        let mut reach = a_lake(false);
        let (mut lo, mut hi) = (0.0, 4000.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if reach.lakes[0].sdf(mid, 0.0) < 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let at = |d: f64, z: f64, bed: f64| PiecePoint {
            x: hi + d,
            z,
            bed: (bed * 256.0) as i32,
            lift: 0,
            q: 1,
            state: wet_state::WET,
            half_width: hw,
            area: 4096,
        };
        let on = (1..60).map(|k| 0.2 + f64::from(k) * 2.0);
        let mut pts = vec![at(0.0, 0.0, 30.0), at(0.2, 0.2, bed(0.2))];
        pts.extend(on.map(|d| at(d, 0.0, bed(d))));
        reach.add(&pts);
        (reach, hi)
    }

    /// The columns round the mouth of that river, by the rivers' rule and the lake's: the
    /// `side` columns each way, the first at `(x0, -side / 2)`.
    fn round_the_mouth(reach: &Reach, x0: i32, side: i32) -> Vec<(i32, i32, Raised)> {
        let lo = [f64::from(x0), f64::from(-side / 2)];
        let hi = lo.map(|v| v + f64::from(side));
        let climb = reach.climb(0.1, lo, hi);
        let at = |k: i32| (x0 + k % side, k / side - side / 2);
        (0..side * side)
            .map(|k| {
                let ((x, z), t) = (at(k), 31.0);
                let (fx, fz) = (f64::from(x), f64::from(z));
                let mut r = reach.column(&climb, fx, fz, t, None);
                let lines = Some((&climb, &climb.reads[..]));
                reach.lakes_step(&mut || 0.1, lines, fx, fz, &mut r);
                (x, z, r)
            })
            .collect()
    }

    /// **A lake is drawn in from a river that falls away from it, but for a notch**
    /// (§12.32): the river leaves the shore 40 blocks under the lake. No column of the
    /// lake's water has one of that river's within [`STILL_BANK`], and the bank is no
    /// wider than that; every dry column holds the lake back at its level; and through the
    /// bank runs a notch of three columns with the river's water at the lake's level.
    #[test]
    fn a_lake_is_drawn_in_from_a_river_that_falls_but_for_a_notch() {
        let (reach, shore) = a_lake_and_its_river(8.0, |_| -10.0);
        let cells = round_the_mouth(&reach, shore as i32 - 24, 48);
        let falls: Vec<(i32, i32)> = cells
            .iter()
            .filter(|(_, _, r)| r.dir != 0 && r.water.is_some_and(|w| w < 29.0))
            .map(|&(x, z, _)| (x, z))
            .collect();
        assert!(falls.len() > 100, "{} columns of the river", falls.len());
        let lake = &reach.lakes[0];
        let (mut still, mut bank, mut notch) = (0, 0, std::collections::BTreeSet::new());
        for (x, z, r) in &cells {
            let near = falls
                .iter()
                .any(|(a, b)| f64::from((a - x).pow(2) + (b - z).pow(2)) <= STILL_BANK.powi(2));
            let inside = lake.sdf(f64::from(*x), f64::from(*z)) < 0.0;
            match r.water {
                Some(_) if r.dir == 0 => {
                    assert!(inside && !near, "({x}, {z}): still water by the fall");
                    still += 1;
                }
                Some(30.0) => {
                    assert!(z.abs() <= 1, "({x}, {z}): the notch is three columns wide");
                    notch.insert(*z);
                }
                Some(_) => {}
                None => {
                    if inside || lake.sdf(f64::from(*x), f64::from(*z)) < SHORE_LIFT_REACH {
                        assert!(
                            r.ground >= 30.0 + BANK_LIFT && r.bank == Some(30.0),
                            "({x}, {z}): {r:?}"
                        );
                    }
                    if inside {
                        assert!(near, "({x}, {z}): bank with no river by it");
                        bank += 1;
                    }
                }
            }
        }
        println!("{still} of still water, {bank} of bank inside the outline, notch {notch:?}");
        assert!(still > 300 && bank > 50, "{still} still, {bank} bank");
        assert_eq!(notch.len(), 3, "the notch {notch:?}");
    }

    /// A river that slopes away from a lake by less than a block a block passes the bank as
    /// wide as it is: no column of its channel there is ground.
    #[test]
    fn a_river_that_slopes_away_from_a_lake_keeps_its_width_through_the_bank() {
        let (reach, shore) = a_lake_and_its_river(8.0, |d| 30.0 - 0.6 * d);
        let cells = round_the_mouth(&reach, shore as i32 - 24, 48);
        let dry = cells
            .iter()
            .filter(|(x, z, r)| z.abs() <= 7 && r.water.is_none() && f64::from(*x) < shore)
            .count();
        assert_eq!(dry, 0, "{dry} columns of bank across the river");
        let bank = cells
            .iter()
            .filter(|(x, z, r)| {
                r.water.is_none() && reach.lakes[0].sdf(f64::from(*x), f64::from(*z)) < 0.0
            })
            .count();
        assert!(bank > 0, "no bank beside the river: the case is gone");
    }

    /// A lake of radius 1,000 at the origin whose water stands at 30 blocks, level 0,
    /// pointing along +x.
    fn a_lake(dry: bool) -> Reach {
        Reach {
            segs: Vec::new(),
            lines: Vec::new(),
            pools: Vec::new(),
            mouths: Vec::new(),
            lakes: vec![Lake {
                x: 0.0,
                z: 0.0,
                r: 1000.0,
                ux: 1.0,
                uz: 0.0,
                h: 30 * 256,
                id: 7,
                level: 0,
                dry,
            }],
        }
    }

    fn plane(ground: f64) -> Raised {
        Raised {
            ground,
            water: None,
            dir: 0,
            dry_bed: false,
            near: f64::MAX,
            nearest_level: 0.0,
            beside: (f64::MAX, f64::MIN),
            bank: None,
        }
    }

    /// A river's bank beside a lake is not cut by the lake's cap (the review of #575,
    /// point 7), and the steepness is not asked where the cap cannot bite (point 4).
    #[test]
    fn a_lake_leaves_a_river_bank_alone_and_asks_no_steepness_where_it_need_not() {
        let l = a_lake(false);
        let lake = l.lakes[0];
        let out = (0..4000)
            .map(f64::from)
            .find(|&x| lake.sdf(x, 0.0) > 40.0)
            .unwrap();
        // Land 12 blocks over the water, 40 blocks from the shore: the cap cuts it
        // down, unless a river's bank is there.
        let mut r = plane(42.0);
        l.lakes_step(&mut || 0.1, None, out, 0.0, &mut r);
        assert!(r.ground < 42.0, "cut: {}", r.ground);
        let mut r = plane(42.0);
        r.near = 10.0;
        r.nearest_level = 30.0;
        l.lakes_step(&mut || 0.1, None, out, 0.0, &mut r);
        assert_eq!(r.ground, 42.0, "a bank stays");
        // Land at the water's height asks nothing.
        let mut r = plane(30.2);
        l.lakes_step(
            &mut || panic!("no steepness is asked"),
            None,
            out,
            0.0,
            &mut r,
        );
        assert_eq!(r.ground, 30.2);
    }

    /// The prototype's rule at a lake, number by number: inside, the floor
    /// `0.12` a block from the shore and half a block more, under the water; a dry
    /// lake a flat at its height; outside, a bank at the water and 0.3 within 14
    /// blocks of the shore, and no higher than the bank that climbs from it.
    #[test]
    fn a_lake_cuts_its_floor_lifts_its_bank_and_caps_the_land() {
        let l = a_lake(false);
        let lake = l.lakes[0];
        // Inside, 100 blocks from the shore, on the axis.
        let x = (0..2000)
            .map(f64::from)
            .find(|&x| lake.sdf(x, 0.0) > -100.0)
            .unwrap();
        let mut r = plane(35.0);
        l.lakes_step(&mut || 0.1, None, x, 0.0, &mut r);
        let d = -lake.sdf(x, 0.0);
        assert_eq!(r.water, Some(30.0));
        assert!((r.ground - (30.0 - (0.12 * d).min(40.0) - 0.5)).abs() < 1e-12);
        // A dry lake: bare and flat at its height, no water.
        let dry = a_lake(true);
        let mut r = plane(35.0);
        dry.lakes_step(&mut || 0.1, None, x, 0.0, &mut r);
        assert_eq!((r.water, r.ground), (None, 30.0));
        // Just outside: ground under the water is lifted to the water and 0.3, 5
        // blocks out; land far over the cap is cut down to it.
        let out = (0..4000)
            .map(f64::from)
            .find(|&x| lake.sdf(x, 0.0) > 5.0)
            .unwrap();
        let d = lake.sdf(out, 0.0);
        let mut r = plane(25.0);
        l.lakes_step(&mut || 0.1, None, out, 0.0, &mut r);
        assert!((r.ground - 30.3).abs() < 1e-12, "{}", r.ground);
        let mut r = plane(500.0);
        l.lakes_step(&mut || 0.1, None, out, 0.0, &mut r);
        let cap = 30.0 + 0.4 + 1.2 * 0.1 * d * d / (d + 8.0);
        assert!((r.ground - cap).abs() < 1e-12, "{} against {cap}", r.ground);
        // A column that holds a river's water is left alone outside the outline.
        let mut r = plane(25.0);
        r.water = Some(24.0);
        l.lakes_step(&mut || 0.1, None, out, 0.0, &mut r);
        assert_eq!((r.ground, r.water), (25.0, Some(24.0)));
        // Well out of the lake's reach nothing happens, to the bit.
        let mut r = plane(500.0);
        l.lakes_step(&mut || 0.1, None, 9000.0, 0.0, &mut r);
        assert_eq!(r.ground.to_bits(), 500.0f64.to_bits());
    }
}
