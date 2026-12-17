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

use super::hydro::{Hydro, Near, KM2};
use super::map::maps::{Maps, Steep};
use super::map::node::wet_state;
use super::map::rivers::river_width;
use super::map::rock::Stack;
use super::map::steepness::Steepness;

/// How far from a column a line segment can still pull its ground down, blocks.
/// The prototype reaches 3 node cells for a brook and `d > 3` only for wide
/// rivers (up to 7 cells = 224 blocks); one distance for all is the stated form
/// of that. **Chosen, not derived**: `a_line_at_the_reach_pulls_nothing_down`
/// measures how much ground a segment 256 blocks away still takes.
pub const PAD: f64 = 256.0;

/// What a climb costs on the spot: the prototype's `0.3`, which keeps the bank
/// above the line's water. *Chosen, not derived* (all constants of this block).
pub const BANK_LIFT: f64 = 0.3;
/// The prototype's `1.1`: the bank's rise per unit of steepness.
pub const BANK_RISE: f64 = 1.1;
/// How deep under its water a river's bed lies: `0.6 + 0.35 * sqrt(half width)`.
pub const BED_DEPTH: f64 = 0.6;
/// The root part of the bed's depth.
pub const BED_ROOT: f64 = 0.35;
/// Within this many blocks of a wet channel the bank is lifted to
/// `water + BANK_LIFT` at least.
pub const LIFT_REACH: f64 = 10.0;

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
    fn distance_at_least(&self, lo: [f64; 2], hi: [f64; 2]) -> f64 {
        let (ex, ez) = (self.x + self.dx * self.len, self.z + self.dz * self.len);
        let (bx0, bx1) = (self.x.min(ex), self.x.max(ex));
        let (bz0, bz1) = (self.z.min(ez), self.z.max(ez));
        let gx = (lo[0] - bx1).max(bx0 - hi[0]).max(0.0);
        let gz = (lo[1] - bz1).max(bz0 - hi[1]).max(0.0);
        (gx * gx + gz * gz).sqrt()
    }
}

/// The segments of the river lines near an area, in the fixed order of the query.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    segs: Vec<Seg>,
}

impl Reach {
    /// The segments of `near`'s pieces, replacing what was there.
    pub fn fill(&mut self, near: &Near) {
        self.segs.clear();
        for (_, pts) in near.pieces() {
            for w in pts.windows(2) {
                let (p0, p1) = (&w[0], &w[1]);
                let (dx, dz) = (p1.x - p0.x, p1.z - p0.z);
                let len = (dx * dx + dz * dz).sqrt().max(1e-6);
                let wet = p1.state == wet_state::WET;
                let bed = p1.state == wet_state::DRY;
                let area = p1.area as f64 / KM2;
                let (h0, h1) = (f64::from(p0.bed) / 256.0, f64::from(p1.bed) / 256.0);
                self.segs.push(Seg {
                    x: p0.x,
                    z: p0.z,
                    dx: dx / len,
                    dz: dz / len,
                    len,
                    h: h0,
                    g: (h0 - h1) / len,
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
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.segs.len()
    }

    /// This reach read at a steepness `sv` (blocks climbed per block walked at the
    /// column's 32-block cell, map level 3): the prototype's per segment `r2` and
    /// `ci`, the two numbers the cheapest point of the climb needs.
    ///
    /// Only the segments that can matter to a column of the rectangle `[lo, hi]`
    /// are kept, **exactly**: those within [`PAD`] of it that can offer a height
    /// under `plane_max` (the plane's highest there; none is dropped that could
    /// pull a column under it), or that a channel, its bank's lift or a dry bed
    /// is read from. `plane_max` is `None` in the rock world, whose climb the
    /// bound does not cover.
    pub fn climb(&self, sv: f64, lo: [f64; 2], hi: [f64; 2], plane_max: Option<f64>) -> Climb {
        let all: Vec<u32> = (0..self.segs.len() as u32).collect();
        self.climb_among(&all, sv, lo, hi, plane_max)
    }

    /// [`climb`](Self::climb) over the segments `among` (ascending indices of a
    /// superset of those within [`PAD`] of the rectangle): the same list.
    pub fn climb_among(
        &self,
        among: &[u32],
        sv: f64,
        lo: [f64; 2],
        hi: [f64; 2],
        plane_max: Option<f64>,
    ) -> Climb {
        let (mut idx, mut slope) = (Vec::new(), Vec::new());
        let (mut low_of, mut reads) = (Vec::new(), Vec::new());
        for &i in among {
            let (i, s) = (i as usize, &self.segs[i as usize]);
            let d = s.distance_at_least(lo, hi);
            if d > PAD {
                continue;
            }
            let e = (d - s.hw).max(0.0);
            let reads_it = (s.wet && e < LIFT_REACH) || (s.bed && e <= 0.0);
            let low = s.h.min(s.h - s.g * s.len) + BANK_LIFT + BANK_RISE * sv * e * e / (e + s.e0);
            if !reads_it && plane_max.is_some_and(|t| low >= t) {
                continue;
            }
            if (s.wet && e < NEAR_REACH) || (s.bed && e <= 0.0) {
                reads.push(idx.len() as u32);
            }
            low_of.push(if plane_max.is_some() {
                low - BOUND_SLACK
            } else {
                s.h - s.g * s.len - 1.0 / 256.0 - BOUND_SLACK
            });
            // How steep the line is against its sides.
            let k = (s.g / (BANK_RISE * sv)).clamp(0.0, 0.95);
            let r = s.hw + s.e0 * (1.0 / (1.0 - k).sqrt() - 1.0);
            idx.push(i as u32);
            slope.push((r * r, 1.0 / (1.0 - k * k)));
        }
        let mut order: Vec<u32> = (0..idx.len() as u32).collect();
        order.sort_by(|&a, &b| low_of[a as usize].total_cmp(&low_of[b as usize]));
        let (mut h_least, mut e0_most) = (f64::MAX, 0.0f64);
        for &i in &idx {
            let s = &self.segs[i as usize];
            h_least = h_least.min(s.h.min(s.h - s.g * s.len));
            e0_most = e0_most.max(s.e0);
        }
        let ord = order
            .iter()
            .map(|&k| {
                let s = &self.segs[idx[k as usize] as usize];
                Near1 {
                    x: s.x,
                    z: s.z,
                    dx: s.dx,
                    dz: s.dz,
                    len: s.len,
                    hw: s.hw,
                    low: low_of[k as usize],
                    h: s.h,
                    g: s.g,
                    h_least: s.h.min(s.h - s.g * s.len),
                    e0: s.e0,
                    r2: slope[k as usize].0,
                    ci: slope[k as usize].1,
                    k,
                }
            })
            .collect();
        Climb {
            sv,
            idx,
            slope,
            low: low_of,
            order,
            reads,
            ord,
            h_least,
            e0_most,
            last: std::sync::atomic::AtomicU32::new(u32::MAX),
        }
    }
}

/// The steepness of one 32-block cell and what it makes of every segment of a
/// [`Reach`] (made by [`Reach::climb`] and read with the same reach).
#[derive(Debug)]
pub struct Climb {
    sv: f64,
    /// The segments of the reach this climb reads.
    idx: Vec<u32>,
    slope: Vec<(f64, f64)>,
    /// For each of them, the least height it can pull any column of the cell up to:
    /// its lowest point plus the lift and the rise at the nearest the cell comes to
    /// it (in the rock world the lowest point alone, less a 256th: the climb through
    /// the layers never ends under where it starts, floored to a 256th).
    low: Vec<f64>,
    /// Positions in `idx`, by `low` ascending: a column takes them in this order
    /// and stops where `low` reaches the ground it already has.
    order: Vec<u32>,
    /// Positions in `idx` of the wet segments within [`NEAR_REACH`] of the cell and
    /// the dry beds that reach it, in `idx` order: what the channel, the bank's lift
    /// and a dry bed are read from.
    reads: Vec<u32>,
    /// The lowest height any segment of the list gives a column, before the cell's
    /// own bank (blocks), and the greatest `e0` of the list: what a column's reach
    /// is bounded by ([`Climb::reach_for`]).
    h_least: f64,
    e0_most: f64,
    /// What a column's pass over the list reads of each segment, in `order`, side by
    /// side in memory.
    ord: Vec<Near1>,
    /// The position in `idx` of the segment that gave the column asked last: where
    /// the next column starts (a speed, never a result: the minimum does not depend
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
    low: f64,
    h: f64,
    g: f64,
    h_least: f64,
    e0: f64,
    r2: f64,
    ci: f64,
    k: u32,
}

impl Climb {
    /// **How far from a segment's channel edge a column can still be pulled to
    /// under `ceiling`** (blocks): the bank rises by `BANK_RISE * sv * e^2 / (e +
    /// e0)` at `e` from the edge, never less than from a line at the list's
    /// lowest height plus the lift; a segment further than this offers nothing
    /// below `ceiling`. A bound, **exact** to drop by (`inf` where it is not one).
    fn reach_for(&self, ceiling: f64) -> f64 {
        let t = ceiling - self.h_least - BANK_LIFT;
        let a = BANK_RISE * self.sv;
        if !(a > 1e-9) {
            return f64::INFINITY;
        }
        if t <= 0.0 {
            return 0.0;
        }
        (t + (t * t + 4.0 * a * t * self.e0_most).sqrt()) / (2.0 * a) * (1.0 + 1e-9) + 1e-6
    }
}

/// How far from a wet channel's edge a column knows it (`Raised::near`), blocks:
/// the lift reaches [`LIFT_REACH`], the bank test looks to 28.
pub const NEAR_REACH: f64 = 28.0;

/// Margin on a bound, blocks, so that float rounding in two ways of working out the
/// same distance never makes a bound exceed the thing it bounds.
const BOUND_SLACK: f64 = 1e-6;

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
}

impl Reach {
    /// The column `(x, z)`: the plane `t` (blocks above the sea) taken down to
    /// the climb from the lines in reach; a river's channel at its bed and
    /// its water in it; the bank beside a channel never under the water.
    ///
    /// `rock` is the rock world's stack and the tilt of the column (1/256 block),
    /// where the climb goes through the layers ([`Stack::up`]) as the maps' own
    /// does.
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
        self.column_with(climb, x, z, t, rock, true)
    }

    /// [`column`](Self::column), with the rock world's pruned climb switched on or
    /// off: the two are the same bits (a test holds them to it).
    pub(crate) fn column_with(
        &self,
        climb: &Climb,
        x: f64,
        z: f64,
        t: f64,
        rock: Option<(&Stack, i64)>,
        prune: bool,
    ) -> Raised {
        let none = Raised {
            ground: t,
            water: None,
            dir: 0,
            dry_bed: false,
            near: f64::MAX,
            nearest_level: 0.0,
        };
        if t < 0.0 || climb.idx.is_empty() {
            return none;
        }
        let (mut up, mut near, mut rl, mut hw, mut dir, mut dry) =
            (f64::MAX, f64::MAX, 0.0, 0.0, 0u8, false);
        // What a segment is to this column: where it stands, nearest and cheapest.
        let terms = |k: u32| {
            let i = climb.idx[k as usize] as usize;
            let (r2, ci) = climb.slope[k as usize];
            let s = &self.segs[i];
            let (px, pz) = (x - s.x, z - s.z);
            let a = px * s.dx + pz * s.dz;
            let q2 = (px * px + pz * pz - a * a).max(0.0);
            // The nearest point of the segment, and whether it is within reach.
            let an = a.clamp(0.0, s.len);
            let n2 = q2 + (a - an) * (a - an);
            (s, a, an, q2, n2, r2, ci)
        };
        // The height a segment pulls this column to.
        let pulled = |k: u32| -> Option<f64> {
            let (s, a, _, q2, n2, r2, ci) = terms(k);
            if n2 > PAD * PAD {
                return None;
            }
            // Not the nearest point of the line but the cheapest to climb from:
            // further down, the steeper the line.
            let b = (a + (r2 + q2 * (ci - 1.0)).sqrt()).clamp(0.0, s.len);
            let e = ((q2 + (a - b) * (a - b)).sqrt() - s.hw).max(0.0);
            let cost = BANK_LIFT + BANK_RISE * climb.sv * e * e / (e + s.e0);
            let line = s.h - s.g * b;
            Some(match rock {
                None => line + cost,
                Some((stack, tilt)) => {
                    stack.up(
                        tilt,
                        (line * 256.0).floor() as i64,
                        (cost * 256.0).floor() as i64,
                    ) as f64
                        / 256.0
                }
            })
        };
        if prune {
            // The segments in the order of the least they can pull a column to, and
            // no more of them once that reaches the ground the column has: nothing
            // after can bring it lower (**exact**: the bound is under every height
            // the segment can give, [`Climb::low`]). Start from the segment that won
            // the column before (any real candidate is a fair start: the minimum
            // does not depend on the order), and pass over a segment further from
            // the column than it can pull below what is held ([`Climb::reach_for`]).
            use std::sync::atomic::Ordering::Relaxed;
            let mut best = u32::MAX;
            let hint = climb.last.load(Relaxed);
            if (hint as usize) < climb.idx.len() {
                if let Some(p) = pulled(hint) {
                    up = p;
                    best = hint;
                }
                prof(4, 1);
            }
            // (In the rock world the climb goes through the layers: no bound here.)
            let reach_of = |up: f64| {
                if rock.is_some() {
                    f64::INFINITY
                } else {
                    climb.reach_for(t.min(up))
                }
            };
            let mut reach = reach_of(up);
            let mut visits = 0u64;
            for o in &climb.ord {
                if o.low >= t.min(up) {
                    break;
                }
                visits += 1;
                let (px, pz) = (x - o.x, z - o.z);
                let a = px * o.dx + pz * o.dz;
                let an = a.clamp(0.0, o.len);
                let n2 = px * px + pz * pz - a * a + (a - an) * (a - an);
                let lim = reach + o.hw;
                if n2 > lim * lim {
                    continue;
                }
                let p = if rock.is_none() {
                    let q2 = (px * px + pz * pz - a * a).max(0.0);
                    let n2 = q2 + (a - an) * (a - an);
                    if n2 > PAD * PAD {
                        continue;
                    }
                    // What the segment gives at best here, from its lowest point
                    // and its nearest: not under what is held, so no more of it.
                    let en = (n2.sqrt() - o.hw).max(0.0);
                    let rise = BANK_RISE * climb.sv;
                    if o.h_least + BANK_LIFT + rise * en * en / (en + o.e0) - BOUND_SLACK
                        >= t.min(up)
                    {
                        continue;
                    }
                    let b = (a + (o.r2 + q2 * (o.ci - 1.0)).sqrt()).clamp(0.0, o.len);
                    let e = ((q2 + (a - b) * (a - b)).sqrt() - o.hw).max(0.0);
                    let cost = BANK_LIFT + rise * e * e / (e + o.e0);
                    o.h - o.g * b + cost
                } else {
                    match pulled(o.k) {
                        Some(p) => p,
                        None => continue,
                    }
                };
                prof(4, 1);
                if p < up {
                    up = p;
                    best = o.k;
                    reach = reach_of(up);
                }
            }
            prof(6, visits);
            if best != u32::MAX {
                climb.last.store(best, Relaxed);
            }
        } else {
            for k in 0..climb.idx.len() as u32 {
                if let Some(p) = pulled(k) {
                    if p < up {
                        up = p;
                    }
                }
            }
        }
        // The channel, the bank and a dry bed: from the segments that reach (every
        // one when the climb is not pruned: the same answer where it matters).
        let reads_all: Vec<u32>;
        let reads: &[u32] = if prune {
            &climb.reads
        } else {
            reads_all = (0..climb.idx.len() as u32).collect();
            &reads_all
        };
        for &k in reads {
            let (s, _, an, _, n2, _, _) = terms(k);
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
                dry |= s.bed && q < 0.0;
            }
        }
        let mut ground = t.min(up);
        let mut water = None;
        if near <= 0.0 {
            ground = rl - BED_DEPTH - BED_ROOT * hw.sqrt();
            water = Some(rl);
        } else if near < LIFT_REACH {
            ground = ground.max(rl + BANK_LIFT);
        }
        Raised {
            ground,
            water,
            dir: if water.is_some() { dir } else { 0 },
            dry_bed: dry,
            near,
            nearest_level: rl,
        }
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
    /// The highest block of the river's water above the sea, and how much of it
    /// is full in sixteenths (1 to 16); `None` for a column no river stands in.
    pub water: Option<(i32, u8)>,
    pub dir: u8,
    /// The column lies in a dry bed: nothing grows in it.
    pub dry_bed: bool,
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
            water: None,
            dir: 0,
            dry_bed: r.dry_bed,
        },
        Some(h) => {
            let top = h.floor() as i32;
            let fill = ((h - f64::from(top)) * 16.0).floor() as u8 + 1;
            Blocks {
                surface: floor.min(top - 1),
                water: Some((top, fill.min(16))),
                dir: r.dir,
                dry_bed: false,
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
    /// The same per [`SUB`]-block square, which a column's rule reads: a tighter list.
    subs: Vec<std::sync::OnceLock<Climb>>,
    /// Segment indices by 128-block bucket of the area plus [`PAD`]: a cell asks the
    /// buckets round it, not every segment of the reach.
    grid: Grid,
    /// (`None` when no line is in reach: nothing reads it then.)
    steep: Option<<Steep as Steepness>::Near>,
    /// The highest water of the wet segments of the reach.
    highest: i32,
    /// The highest plane of the job ([`Reach::climb`]'s bound).
    plane_max: f64,
    /// Every column of the area, worked out once, when first asked: the rule is
    /// a loop over the segments and the voxels ask a column many times (a row
    /// each, a neighbour each). The area belongs to one job.
    area: ([i32; 2], [usize; 2]),
    /// Empty for an area wider than [`MEMO_SIDE`]: see there.
    memo: Vec<std::sync::OnceLock<Option<Blocks>>>,
    /// How many columns the rule was worked out for: what a test bounds by the
    /// area's size.
    worked: std::sync::atomic::AtomicU64,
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

/// PROFILE (scratch): [segments in reach, cells, sum of the cells' list lengths, columns
/// worked out, `pulled` calls, ns in `over`, ns in `work_out`, `over` calls].
pub static PROF: [std::sync::atomic::AtomicU64; 8] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 8];
fn prof(k: usize, n: u64) {
    PROF[k].fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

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
const SUB: i32 = 8;
const SUBS: usize = (CELL / SUB) as usize;

impl Rivers {
    /// The rivers over the columns `[min, max]` (blocks, inclusive), asked of
    /// `near`, which the caller keeps from tile to tile.
    pub fn over(
        maps: &Arc<Maps>,
        near: &mut Near,
        min: [i32; 2],
        max: [i32; 2],
        plane_max: f64,
    ) -> Self {
        let t_over = std::time::Instant::now();
        let hydro = Hydro::new(maps.clone());
        hydro.near_area(
            [f64::from(min[0]) - PAD, f64::from(min[1]) - PAD],
            [f64::from(max[0] + 1) + PAD, f64::from(max[1] + 1) + PAD],
            0,
            near,
        );
        let mut reach = Reach::default();
        reach.fill(near);
        let (w, h) = (
            (max[0] - min[0] + 1) as usize,
            (max[1] - min[1] + 1) as usize,
        );
        if reach.is_empty() {
            // No line in reach: nothing is allocated or worked out.
            return Self {
                maps: maps.clone(),
                reach,
                cell0: [0, 0],
                cells: [0, 0],
                climbs: Vec::new(),
                subs: Vec::new(),
                grid: Grid::default(),
                steep: None,
                highest: 0,
                plane_max: 0.0,
                area: (min, [w, h]),
                memo: Vec::new(),
                worked: std::sync::atomic::AtomicU64::new(0),
            };
        }
        let (c0, c1) = (
            [min[0].div_euclid(CELL), min[1].div_euclid(CELL)],
            [max[0].div_euclid(CELL), max[1].div_euclid(CELL)],
        );
        let cells = [(c1[0] - c0[0] + 1) as usize, (c1[1] - c0[1] + 1) as usize];
        let steep_s = maps.steepness();
        let steep = steep_s.near(
            [f64::from(c0[0] * CELL), f64::from(c0[1] * CELL)],
            [f64::from((c1[0] + 1) * CELL), f64::from((c1[1] + 1) * CELL)],
        );
        let climbs: Vec<std::sync::OnceLock<Climb>> = (0..cells[0] * cells[1])
            .map(|_| std::sync::OnceLock::new())
            .collect();
        let grid = Grid::of(&reach);
        let highest = reach
            .segs
            .iter()
            .filter(|s| s.wet)
            .map(|s| s.h.ceil() as i32)
            .max()
            .unwrap_or(0);
        prof(0, reach.len() as u64);
        prof(5, t_over.elapsed().as_nanos() as u64);
        prof(7, 1);
        let plane_max_of = plane_max;
        let _ = plane_max_of;
        Self {
            maps: maps.clone(),
            reach,
            cell0: c0,
            cells,
            climbs,
            subs: (0..cells[0] * cells[1] * SUBS * SUBS)
                .map(|_| std::sync::OnceLock::new())
                .collect(),
            grid,
            steep: Some(steep),
            plane_max,
            highest,
            area: (min, [w, h]),
            memo: if w <= MEMO_SIDE && h <= MEMO_SIDE {
                (0..w * h).map(|_| std::sync::OnceLock::new()).collect()
            } else {
                Vec::new()
            },
            worked: std::sync::atomic::AtomicU64::new(0),
        }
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
    pub fn wet_cell(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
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

    /// The climb of the [`SUB`]-block square `(i, j)` (counted from the area's first
    /// cell): the steepness of the cell it stands in, the segments within reach of
    /// the square alone.
    fn sub_of(&self, i: usize, j: usize) -> &Climb {
        self.subs[j * self.cells[0] * SUBS + i].get_or_init(|| {
            let (cx, cz) = (
                (i / SUBS) as i32 + self.cell0[0],
                (j / SUBS) as i32 + self.cell0[1],
            );
            let lo = [
                f64::from(self.cell0[0] * CELL) + (i as i32 * SUB) as f64,
                f64::from(self.cell0[1] * CELL) + (j as i32 * SUB) as f64,
            ];
            self.make_climb(
                (cx, cz),
                lo,
                [lo[0] + f64::from(SUB), lo[1] + f64::from(SUB)],
            )
        })
    }

    /// The climb over the rectangle `[lo, hi]` inside the cell `cell`, read at that
    /// cell's steepness.
    fn make_climb(&self, cell: (i32, i32), lo: [f64; 2], hi: [f64; 2]) -> Climb {
        let steep = self.maps.steepness();
        let (mx, mz) = (
            f64::from(cell.0 * CELL) + f64::from(CELL) / 2.0,
            f64::from(cell.1 * CELL) + f64::from(CELL) / 2.0,
        );
        let bound = steep.rock().is_none().then_some(self.plane_max);
        let near = self.steep.as_ref().expect("lines are in reach");
        let among = self.grid.near(lo, hi);
        self.reach
            .climb_among(&among, steep.steep(near, 3, mx, mz, 1.0), lo, hi, bound)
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

    /// The column worked out with the rock world's pruned climb on or off, no memo
    /// and no count: for the test that the two are the same bits.
    #[cfg(test)]
    pub fn column_pruned_or_not(&self, x: i32, z: i32, plane: i32, prune: bool) -> Option<Blocks> {
        self.work_out_with(x, z, plane, prune)
    }

    /// How far the nearest wet channel's edge is from `(x, z)`, blocks
    /// (`f64::MAX` if none is within [`PAD`], 0 or less on the water): what a
    /// crack keeps its distance by. Not memoised: asked only of the few columns
    /// a crack reaches.
    pub fn near(&self, x: i32, z: i32, plane: i32) -> f64 {
        if self.reach.is_empty() {
            return f64::MAX;
        }
        self.raised_with(x, z, plane, true).near
    }

    fn work_out(&self, x: i32, z: i32, plane: i32) -> Option<Blocks> {
        self.worked
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        prof(3, 1);
        self.work_out_with(x, z, plane, true)
    }

    fn work_out_with(&self, x: i32, z: i32, plane: i32, prune: bool) -> Option<Blocks> {
        let t = f64::from(plane) / 256.0;
        let r = self.raised_with(x, z, plane, prune);
        if r.water.is_none() && r.ground.to_bits() == t.to_bits() {
            return None;
        }
        Some(blocks(&r))
    }

    /// What the rule makes of the column `(x, z)` whose plane is `plane`.
    fn raised_with(&self, x: i32, z: i32, plane: i32, prune: bool) -> Raised {
        let (i, j) = (
            x.div_euclid(CELL) - self.cell0[0],
            z.div_euclid(CELL) - self.cell0[1],
        );
        assert!(
            i >= 0 && j >= 0 && (i as usize) < self.cells[0] && (j as usize) < self.cells[1],
            "a column outside the area the rivers were asked for"
        );
        let (si, sj) = (
            (x.div_euclid(SUB) - self.cell0[0] * SUBS as i32) as usize,
            (z.div_euclid(SUB) - self.cell0[1] * SUBS as i32) as usize,
        );
        let climb = self.sub_of(si, sj);
        let steep = self.maps.steepness();
        let (fx, fz) = (f64::from(x), f64::from(z));
        let t = f64::from(plane) / 256.0;
        let near = self.steep.as_ref().expect("lines are in reach");
        let rock = steep
            .rock()
            .map(|stack| (stack, i64::from(steep.tilt(near, 3, fx, fz))));
        self.reach.column_with(climb, fx, fz, t, rock, prune)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                hw,
                wet: true,
                bed: false,
                e0: 8.0,
                dir: 1,
            })
            .collect();
        Reach { segs }
    }

    #[test]
    fn a_reach_without_lines_gives_the_plane_back_to_the_bit() {
        let reach = Reach::default();
        let climb = reach.climb(0.3, [-1e4; 2], [1e4; 2], None);
        for t in [-3.5, 0.0, 0.3, 17.123_456, 400.0] {
            let r = reach.column(&climb, 5.0, 9.0, t, None);
            assert_eq!(r.ground.to_bits(), t.to_bits());
            assert_eq!(r.water, None);
        }
    }

    #[test]
    fn a_column_on_the_channel_is_water_over_a_bed() {
        let reach = river(30.0, 0.002, 4.0, 10, 0.0);
        let climb = reach.climb(0.3, [-1e4; 2], [1e4; 2], None);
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
            let climb = reach.climb(sv, [-1e4; 2], [1e4; 2], None);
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
}
