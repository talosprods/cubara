//! Part 3 of a canyon's record (`docs/PHASE3_ARCHITECTURE.md` §12.21.4): the
//! map-level-3 lines that cut the lifted land, with what the ground rule reads at
//! every point of them, and per cell of [`LIST`] blocks the pieces that can reach
//! it.
//!
//! The lines are **every map-level-3 line that drains at least [`A_SIDE`]**, each
//! point with its lift `u` (PR 3, [`super::lift`]): the trunk and the side rivers
//! from outside the lifted land keep their level (`u = 0`), and a line that rises
//! on the lifted land is lifted, the more the further up it is, into a side
//! canyon. A line lifted all the way to the land's lift is not kept; a smaller
//! line is lifted with the land.
//!
//! **The walls are a climb through the rock** (§12.21.2, PR 2): the stack's
//! [`Stack::up`] at the column's own tilt, which the record keeps over its
//! cells ([`Walls::tilt`]): the rock's folds on their lattice of 16 and its
//! faults as lines, worked out once, so a column asks no noise.
//!
//! **Pure.** The record is a function of the canyon (part 1) and the maps' own
//! lines and nodes: the pieces are kept in the order of their node and arm, and
//! every reach comes from the maps' bound, never from what was asked before.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::floor::{self, Floor};
use super::lift::{self, Course, Lifts};
use super::Canyon;
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::maps::{fold_mix, Maps, FOLD_LATTICE};
use crate::worldgen::map::node::wet_state;
use crate::worldgen::map::rivers::RiverNode;
use crate::worldgen::map::rock::{fault_bend, faults_over, FaultLine, Stack, FAULT_CELL};
use crate::worldgen::map::steepness::Steepness;
use crate::worldgen::map::{REGION_NODES, SPACING};
use crate::worldgen::Cover;

/// The bank beside a channel, blocks: the floor of a line is its channel's half
/// width and this (§12.20's bank).
pub const BANK: f64 = 10.0;

/// The narrowest ledge that wears grass, blocks. A narrower one is bare rock: as a
/// green line along the lip of a cliff the owner found it odd (2026-12-24).
/// PROVISIONAL.
pub const GRASS_LEDGE: f64 = 8.0;

/// The least area a line drains, in cells of 32 x 32 blocks, for it to keep its
/// level and cut a canyon of its own: 30 km2, a river 4 blocks wide where it is
/// wet, the width under which §12.21.2's bound 3 calls a line a brook. A smaller
/// line is lifted with the land. PROVISIONAL (how cut up the plateau may be is
/// the owner's, §12.21.12): with every line from outside kept, 6 to 52 of them
/// entered each test canyon, with this 2 to 6, the trunk's own entry among them.
pub const A_SIDE: i64 = 30 * 977;

/// The cells the pieces are listed by, blocks (§12.21.4). Chosen, not derived:
/// against cells of 32 the wide test canyon's record holds 2.6 MB instead of 8.3,
/// and a lattice point looks at 11.7 pieces instead of 11.1.
pub const LIST: i32 = 64;

/// Every how many of a drawn line's points a piece keeps (and its last): the
/// line is drawn at about a block a point. Chosen, not derived: on the test
/// canyons every drawn point lies within a block of its piece (1% more than
/// half a block), which the bank of 10 takes, and a column's distance to a
/// piece costs 6.9 ns instead of 12.4 with every 6th.
pub(crate) const THIN: usize = 12;

/// The squares the ground's highest is taken over for the reaches, blocks.
pub(crate) const SQUARE: i32 = 256;

/// What every reach is widened by, blocks: what a column's square of 8 can lie
/// beyond the lattice point its winner was found at. Chosen, not derived.
const REACH_MARGIN: f64 = 16.0;

/// The least area a line drains, in cells of 32 x 32 blocks, for its floor to
/// be the canyon's `F`: half what a canyon's river drains where its stretch
/// starts ([`A_TRUNK`](super::A_TRUNK)). The trunk, and a river as large that
/// joins it in the canyon. Chosen, not derived: at map level 3 the trunk is the
/// line of the map above (its nodes are that line's seeds), and a node's `down`
/// does not follow it, so the trunk is told by its size.
pub(crate) const TRUNK_AREA: i64 = super::A_TRUNK / 2;

/// A bound on the widest channel's half width, blocks, for the margin lines are
/// gathered over before they are known. Chosen, not derived: a river of 8,000 km2
/// is 50 blocks wide.
const WIDEST_HALF: f64 = 64.0;

/// The tiles the lines are drawn in, blocks: only the tiles a kept line passes.
const TILE: f64 = 1024.0;

/// How many blocks of cost, and of rise, the climb's bounds are kept for, one
/// value a block ([`Climb`]); beyond, they take the softest layer all the way.
/// Chosen, not derived: a wall's reach costs well under it at every `s`.
const CLIMB_TABLE: i64 = 2048;

/// The corners of the rock's tilt a cell of [`LIST`] keeps, per row.
const TILT_ROW: usize = (LIST / FOLD_LATTICE + 1) as usize;

/// The corners a cell of [`LIST`] keeps: its folds, and its faults' bend.
const TILT_CORNERS: usize = TILT_ROW * TILT_ROW;

const _: () = assert!(LIST % FOLD_LATTICE == 0);

/// A cell with no tilt: flat (plain land), and no fault reaches it, or no
/// piece reaches it.
const FLAT: u32 = u32::MAX;

/// The bit of a cell's tilt that says a fault reaches it: its faults' bend
/// follows its folds.
const FAULTED: u32 = 1 << 31;

/// The climb the walls take through the rock (§12.21.2): the stack of the
/// maps' seed, and per block the two bounds every reach, and every shortcut of
/// the winners, is worked out with. One for the maps, made with the first
/// record. The bounds are the plain climb's ([`Stack::up`]); a wall is the
/// cliff climb ([`Stack::up_cliff`]), which never stands lower, so each is
/// still a bound.
#[derive(Debug, PartialEq)]
pub struct Climb {
    stack: Stack,
    /// Per block of cost (256 of the plain world), the least a climb of it
    /// rises anywhere ([`Stack::min_rise`]).
    least_rise: Vec<i64>,
    /// Per block of rise, the most cost it needs anywhere ([`Stack::max_cost`]).
    most_cost: Vec<i64>,
    max_inv: i64,
}

impl Climb {
    pub fn new(stack: Stack) -> Climb {
        let least_rise = (0..=CLIMB_TABLE).map(|b| stack.min_rise(b * 256)).collect();
        let most_cost = (0..=CLIMB_TABLE).map(|b| stack.max_cost(b * 256)).collect();
        let max_inv = stack.max_inverse();
        Climb {
            stack,
            least_rise,
            most_cost,
            max_inv,
        }
    }

    pub fn stack(&self) -> &Stack {
        &self.stack
    }

    /// At most what a climb of `cost` rises from anywhere, at any tilt
    /// (1/256 block): `up(t, h, cost) - h` is at least this.
    pub fn least_rise(&self, cost: i64) -> i64 {
        if cost <= 0 {
            return 0;
        }
        let k = (cost >> 8) as usize;
        if k < self.least_rise.len() {
            return self.least_rise[k];
        }
        // The table's last, or the softest layer all the way (less one for the
        // rounding), whichever is more.
        let soft = (cost << 16) / self.max_inv - 1;
        self.least_rise[self.least_rise.len() - 1].max(soft)
    }

    /// At least what a climb needs to rise `rise` from anywhere, at any tilt
    /// (1/256 block): `up(t, h, c) >= h + rise` for every `c` at least this.
    pub fn most_cost(&self, rise: i64) -> i64 {
        if rise <= 0 {
            return 0;
        }
        let k = ((rise + 255) >> 8) as usize;
        if k < self.most_cost.len() {
            return self.most_cost[k];
        }
        -(-(rise * self.max_inv)).div_euclid(1 << 16)
    }
}

/// The least key a piece of lowest `L` `lmin` gives `e` blocks beyond its
/// widest floor, at any tilt: the plain wall's line inside the floor, and
/// beyond it the least the climb can rise (1/256 block).
fn least_key_any(steep: f64, climb: &Climb, lmin: f64, e: f64) -> f64 {
    let l = lmin.floor();
    if e <= 0.0 {
        l + steep * 256.0 * e
    } else {
        l + climb.least_rise((steep * 256.0 * e).floor() as i64) as f64
    }
}

/// The least corner, along one axis, of the cell of [`LIST`] blocks holding
/// `v`, the cells starting at `o`.
fn x0_of(v: i32, o: i32) -> i32 {
    o + (v - o).div_euclid(LIST) * LIST
}

/// The distance from the cell of [`LIST`] blocks at `(cx, cz)` (its least
/// corner) to a box `[x0, z0, x1, z1]`: no column of the cell is nearer.
fn cell_gap(cx: f64, cz: f64, bbox: [f64; 4]) -> f64 {
    let last = f64::from(LIST - 1);
    let gx = (bbox[0] - (cx + last)).max(cx - bbox[2]).max(0.0);
    let gz = (bbox[1] - (cz + last)).max(cz - bbox[3]).max(0.0);
    (gx * gx + gz * gz).sqrt()
}

/// One point of a piece, as the rule reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallPoint {
    pub x: f64,
    pub z: f64,
    /// `L`: the line's level, 1/256 block above the sea. Its bed until §12.20's
    /// water is in `main`, plus `u`.
    pub l: f64,
    /// `f`: the floor's half width, blocks.
    pub f: f64,
    /// `u`: how far the line is lifted here, 1/256 block, a whole number (the
    /// search of [`super::lift`]): 0 where it keeps its level.
    pub u: f64,
}

/// A run of points of one map-level-3 line: one node's line, thinned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallPiece {
    first: u32,
    len: u32,
    /// `[min x, min z, max x, max z]` of its points.
    pub bbox: [f64; 4],
    /// The lowest `L` of its points, 1/256 block.
    pub lmin: f64,
    /// The widest floor of its points, blocks.
    pub fmax: f64,
    /// The narrowest.
    pub fmin: f64,
    /// The highest `u` of its points: 0 for a line that keeps its level.
    pub umax: f64,
    /// The widest its canyon is at any of its points, rim to rim, blocks
    /// ([`Walls::width_at`]); unbounded in a record without widths.
    pub wmax: f64,
    /// How far from the piece its term can lie under the lifted land, blocks:
    /// beyond it the wall stands above every column the canyon lifts.
    pub reach: f64,
    /// Whether it is the trunk's (its floor is at least the canyon's `F`).
    pub trunk: bool,
    /// The node it is the line of, in map-level-3 node indices, and its arm.
    pub node: (i64, i64),
    pub arm: u8,
}

/// Part 3 of one canyon's record.
#[derive(Debug, PartialEq)]
#[cfg_attr(test, derive(Clone))]
pub struct Walls {
    /// The canyon's wall steepness, blocks a block (a plain wall in this pull
    /// request: `W(e) = s * e`).
    pub steep: f64,
    pieces: Vec<WallPiece>,
    points: Vec<WallPoint>,
    /// Per point, the segment to the next point of its piece (the last
    /// point's is unused): what the distance reads without a division.
    segs: Vec<Seg>,
    /// Per point, how wide its canyon is there, rim to rim, blocks: what a far
    /// quad keeps a line's term by (§12.21.5). Empty: unbounded, as in the
    /// record the search reads.
    widths: Vec<f64>,
    /// The cells of [`LIST`] blocks from `(x0, z0)`, `w` across and `h` down,
    /// over the lifted land: for each, the pieces whose reach meets it.
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    start: Vec<u32>,
    index: Vec<u32>,
    /// The climb the walls take.
    climb: Arc<Climb>,
    /// Per cell, where its corners of the rock's tilt start in `corners`
    /// ([`FLAT`] for none; [`FAULTED`] where its faults' bend follows its
    /// folds), and the corners: [`TILT_CORNERS`] folds a cell, blocks, at the
    /// corners of the [`FOLD_LATTICE`] cells it holds, then as many bends.
    tilt_at: Vec<u32>,
    corners: Vec<f64>,
    /// The faults that can reach the lists' cells, in the order a place reads
    /// them (the rock's `fault`), each with its throw.
    faults: Vec<(FaultLine, f64)>,
    /// What lies between the walls (§12.21.13), where the canyon has a floor of its
    /// own.
    floor: Option<Floor>,
}

/// A segment of a piece: from its point, by `(dx, dz)`, and `1 / (dx² + dz²)`
/// (0 for a segment of no length).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
    dx: f64,
    dz: f64,
    inv: f64,
}

/// What a piece gives at a column: the distance to it, and `L`, `f` and `u` at
/// its point nearest the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near3 {
    pub d: f64,
    pub l: f64,
    pub f: f64,
    pub u: f64,
}

impl Walls {
    pub fn pieces(&self) -> &[WallPiece] {
        &self.pieces
    }

    pub fn points_of(&self, p: &WallPiece) -> &[WallPoint] {
        &self.points[p.first as usize..(p.first + p.len) as usize]
    }

    /// Bytes the record holds.
    pub fn bytes(&self) -> usize {
        self.pieces.len() * std::mem::size_of::<WallPiece>()
            + self.points.len() * (std::mem::size_of::<WallPoint>() + std::mem::size_of::<Seg>())
            + self.widths.len() * 8
            + (self.start.len() + self.index.len() + self.tilt_at.len()) * 4
            + self.corners.len() * 8
            + self.floor.as_ref().map_or(0, Floor::bytes)
    }

    /// The canyon's own floor, if it has one.
    pub fn floor(&self) -> Option<&Floor> {
        self.floor.as_ref()
    }

    /// The climb the walls take.
    pub fn climb(&self) -> &Climb {
        &self.climb
    }

    /// The cell of [`LIST`] blocks holding `(x, z)`, if it is one of the
    /// record's.
    fn cell(&self, x: i32, z: i32) -> Option<usize> {
        let (i, j) = (
            (x - self.x0).div_euclid(LIST),
            (z - self.z0).div_euclid(LIST),
        );
        (i >= 0 && j >= 0 && (i as usize) < self.w && (j as usize) < self.h)
            .then(|| j as usize * self.w + i as usize)
    }

    /// The pieces that can reach the cell of [`LIST`] blocks holding `(x, z)`;
    /// none outside the lifted land.
    pub fn listed(&self, x: i32, z: i32) -> &[u32] {
        let Some(c) = self.cell(x, z) else {
            return &[];
        };
        &self.index[self.start[c] as usize..self.start[c + 1] as usize]
    }

    /// **The rock's tilt at column `(x, z)`**, 1/256 block (§12.21.4): the
    /// folds mixed from its cell's corners as the maps' level-3 fit mixes them,
    /// and the faults' throw with their bend mixed the same way. 0 in a cell no
    /// piece reaches: a wall there stands above the lifted land at any tilt.
    pub fn tilt(&self, x: i32, z: i32) -> i64 {
        let Some(c) = self.cell(x, z) else {
            return 0;
        };
        let at = self.tilt_at[c];
        if at == FLAT {
            return 0;
        }
        let k = (at & !FAULTED) as usize;
        let end = k + if at & FAULTED != 0 { 2 } else { 1 } * TILT_CORNERS;
        tilt_of(&self.corners[k..end], &self.faults, x, z)
    }

    /// The least corner of the lists' cells, and how many there are across and
    /// down.
    pub(super) fn lists(&self) -> ([i32; 2], [usize; 2]) {
        ([self.x0, self.z0], [self.w, self.h])
    }

    /// The lowest any of its lines lies, 1/256 block above the sea.
    pub(super) fn lowest_line(&self) -> i64 {
        let lines = self.pieces.iter().map(|p| p.lmin);
        lines
            .reduce(f64::min)
            .map_or(i64::MAX, |l| l.floor() as i64)
    }

    /// The distance from `(x, z)` to piece `i`, with `L`, `f` and `u` at its
    /// nearest point (the first of equally near ones).
    #[inline]
    pub fn near(&self, i: u32, x: f64, z: f64) -> Near3 {
        self.near_at(i, x, z).0
    }

    /// [`near`](Self::near), and where its nearest point lies: on the segment
    /// from the piece's point `k` (counted in the piece) to the next, `t` of
    /// the way (`k` 0 and `t` 0 for a piece of one point).
    pub fn near_at(&self, i: u32, x: f64, z: f64) -> (Near3, usize, f64) {
        let p = &self.pieces[i as usize];
        let (first, len) = (p.first as usize, p.len as usize);
        let pts = &self.points[first..first + len];
        if len == 1 {
            let (ex, ez) = (pts[0].x - x, pts[0].z - z);
            let n = Near3 {
                d: (ex * ex + ez * ez).sqrt(),
                l: pts[0].l,
                f: pts[0].f,
                u: pts[0].u,
            };
            return (n, 0, 0.0);
        }
        let segs = &self.segs[first..first + len - 1];
        let (mut best, mut at, mut tt) = (f64::MAX, 0usize, 0.0f64);
        for (k, (a, s)) in pts.iter().zip(segs).enumerate() {
            let (ax, az) = (x - a.x, z - a.z);
            let t = ((ax * s.dx + az * s.dz) * s.inv).clamp(0.0, 1.0);
            let (ex, ez) = (s.dx * t - ax, s.dz * t - az);
            let d2 = ex * ex + ez * ez;
            if d2 < best {
                (best, at, tt) = (d2, k, t);
            }
        }
        let (a, b) = (&pts[at], &pts[at + 1]);
        let n = Near3 {
            d: best.sqrt(),
            l: a.l + (b.l - a.l) * tt,
            f: a.f + (b.f - a.f) * tt,
            u: a.u + (b.u - a.u) * tt,
        };
        (n, at, tt)
    }

    /// How wide piece `i`'s canyon is `t` of the way from its point `k` to the
    /// next ([`near_at`](Self::near_at)), rim to rim, blocks: unbounded in a
    /// record without widths.
    pub fn width_at(&self, i: u32, k: usize, t: f64) -> f64 {
        if self.widths.is_empty() {
            return f64::INFINITY;
        }
        let p = &self.pieces[i as usize];
        let a = p.first as usize + k;
        if k + 1 >= p.len as usize {
            return self.widths[a];
        }
        self.widths[a] + (self.widths[a + 1] - self.widths[a]) * t
    }

    /// Sets each point's width rim to rim, blocks, to `width` of it, and each
    /// piece's widest.
    fn set_widths(&mut self, width: impl Fn(&WallPoint) -> f64) {
        self.widths = self.points.iter().map(width).collect();
        for p in &mut self.pieces {
            let (a, b) = (p.first as usize, (p.first + p.len) as usize);
            p.wmax = self.widths[a..b].iter().copied().fold(0.0, f64::max);
        }
    }

    /// The least piece `i`'s wall can stand at column `(x, z)` whatever its
    /// lift, 1/256 block above the sea: from its box, its lowest `L` and its
    /// widest floor, at any tilt (a hard layer's face only stands higher).
    /// `None` where the column may lie on its floor.
    pub(crate) fn least_wall(&self, i: u32, x: i32, z: i32) -> Option<f64> {
        let p = &self.pieces[i as usize];
        let (fx, fz) = (f64::from(x), f64::from(z));
        let gx = (p.bbox[0] - fx).max(fx - p.bbox[2]).max(0.0);
        let gz = (p.bbox[1] - fz).max(fz - p.bbox[3]).max(0.0);
        let e = (gx * gx + gz * gz).sqrt() - p.fmax;
        (e > 0.0).then(|| least_key_any(self.steep, &self.climb, p.lmin, e))
    }

    /// The cost of a wall `e` blocks beyond the floor (`e > 0`), 1/256 block
    /// of the plain world: `s` a block.
    pub fn cost(&self, e: f64) -> i64 {
        (self.steep * 256.0 * e).floor() as i64
    }

    /// The wall at a column of tilt `t` (1/256 block), `e` blocks beyond the
    /// floor of a line at `l`: the climb from the line's level through the
    /// stack, `up(t, L, s * e)`, with every hard layer's face vertical
    /// ([`Stack::up_cliff`], §12.21.2).
    pub fn wall(&self, t: i64, l: f64, e: f64) -> i64 {
        self.climb.stack.up_cliff(t, l.floor() as i64, self.cost(e))
    }

    /// What a column whose ground is a wall of this record at `w` wears, at
    /// tilt `t`, where the wall climbs from a line at `l` (all 1/256 block; §12.21.2): bare rock where the wall climbs
    /// `s * H >= 1` a block (45 degrees or more), grass on the rock where it
    /// climbs less (a bench) and on a hard layer's top (a ledge) of at least
    /// [`GRASS_LEDGE`].
    pub fn cover(&self, w: i32, l: i64, t: i64) -> Cover {
        let h = i64::from(w) - t;
        match self.climb.stack.wall_slope_at(h) {
            Some(inv) if self.steep * 65_536.0 >= inv as f64 => Cover::Bare,
            None if self.ledge_width(l - t, h) < GRASS_LEDGE => Cover::Bare,
            _ => Cover::Bench,
        }
    }

    /// How wide the ledge at height `h` is on a wall that climbs from `from` (both
    /// 1/256 block, within the stack), blocks.
    fn ledge_width(&self, from: i64, h: i64) -> f64 {
        self.climb.stack.ledge_run(from, h) as f64 / (self.steep * 256.0)
    }

    /// The least a piece's key can be at `e` blocks beyond its widest floor,
    /// over its lowest `L`, at a column whose tilt lies in `tilts` (any tilt
    /// for `None`): the plain wall's line inside the floor, and beyond it the
    /// least the climb from that level rises at those tilts. A climb rises with
    /// its start and its cost, so no point of the piece gives less.
    fn least_over(&self, lmin: f64, e: f64, tilts: Option<(i64, i64)>) -> f64 {
        let l = lmin.floor();
        if e <= 0.0 {
            return l + self.steep * 256.0 * e;
        }
        let cost = self.cost(e);
        let rise = match tilts {
            None => return least_key_any(self.steep, &self.climb, lmin, e),
            Some((t, u)) if t == u => self.climb.stack.up(t, l as i64, cost) - l as i64,
            Some((t, u)) => self
                .climb
                .stack
                .min_rise_in(l as i64 - u, l as i64 - t, cost),
        };
        l + rise as f64
    }

    /// The least and the most the tilt of a column in the square of `win`
    /// blocks from `(x0, z0)` can be, where only the folds tilt it: they are
    /// bilinear inside a cell of [`FOLD_LATTICE`], so least and most at its
    /// corners. `None` where a fault may throw it (or for a square across two
    /// cells of the folds).
    pub fn tilts_in(&self, x0: i32, z0: i32, win: i32) -> Option<(i64, i64)> {
        let c = self.cell(x0, z0)?;
        let at = self.tilt_at[c];
        if at == FLAT {
            return Some((0, 0));
        }
        if at & FAULTED != 0 {
            return None;
        }
        let (lx, lz) = (
            (x0 - self.x0).rem_euclid(LIST),
            (z0 - self.z0).rem_euclid(LIST),
        );
        let (i, j) = ((lx / FOLD_LATTICE) as usize, (lz / FOLD_LATTICE) as usize);
        if (lx + win - 1) / FOLD_LATTICE != lx / FOLD_LATTICE
            || (lz + win - 1) / FOLD_LATTICE != lz / FOLD_LATTICE
        {
            return None;
        }
        let k = at as usize + j * TILT_ROW + i;
        let c = [
            self.corners[k],
            self.corners[k + 1],
            self.corners[k + TILT_ROW],
            self.corners[k + TILT_ROW + 1],
        ];
        let t = |f: f64| (f * 256.0).floor() as i64;
        let (lo, hi) = c
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        // A unit either way for the mix's rounding.
        Some((t(lo) - 1, t(hi) + 1))
    }

    /// What decides the winner at a point of tilt `t`: the plain climb's
    /// wall there ([`Stack::up`]); inside the floor, below `L` by `s` a block.
    /// The lowest wins. Not the cliff's: a wall the plain climb puts lower is
    /// never higher as a cliff, so the winner's term is still the lowest, but
    /// on a ledge two walls tie, and the plain one tells which of them drops
    /// below the ledge first.
    pub fn key(&self, n: &Near3, t: i64) -> f64 {
        let e = n.d - n.f;
        if e <= 0.0 {
            n.l + self.steep * 256.0 * e
        } else {
            self.climb.stack.up(t, n.l.floor() as i64, self.cost(e)) as f64
        }
    }

    /// The piece whose wall is lowest at `(x, z)` among those that can reach
    /// it; ties go to the lower index. `None` where none can.
    pub fn winner(&self, x: i32, z: i32) -> Option<u32> {
        self.winner_near(x, z).map(|(i, _)| i)
    }

    /// [`winner`](Self::winner), with what the piece gives at `(x, z)`.
    pub fn winner_near(&self, x: i32, z: i32) -> Option<(u32, Near3)> {
        self.winner_near_wide(x, z, 0.0)
    }

    /// The piece whose wall is lowest at `(x, z)` among those that can reach
    /// it and whose canyon is at least `min_w` blocks across there, rim to rim,
    /// at the piece's point nearest the column: what a far quad `2 min_w` wide
    /// reads (§12.21.5). Ties go to the lower index; `min_w` 0 is
    /// [`winner`](Self::winner).
    pub fn winner_wide(&self, x: i32, z: i32, min_w: f64) -> Option<u32> {
        self.winner_near_wide(x, z, min_w).map(|(i, _)| i)
    }

    fn winner_near_wide(&self, x: i32, z: i32, min_w: f64) -> Option<(u32, Near3)> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let list = self.listed(x, z);
        if list.is_empty() {
            return None;
        }
        let t = self.tilt(x, z);
        let (cx, cz) = (f64::from(x0_of(x, self.x0)), f64::from(x0_of(z, self.z0)));
        let mut best: Option<(f64, u32, Near3)> = None;
        for &i in list {
            let p = &self.pieces[i as usize];
            // The list is in the order of the least key each piece can give in
            // the cell: past the best, no later piece can win.
            if let Some((b, _, _)) = best {
                let cell_key = least_key_any(
                    self.steep,
                    &self.climb,
                    p.lmin,
                    cell_gap(cx, cz, p.bbox) - p.fmax,
                );
                if cell_key > b {
                    break;
                }
            }
            if p.wmax < min_w {
                continue;
            }
            let gx = (p.bbox[0] - fx).max(fx - p.bbox[2]).max(0.0);
            let gz = (p.bbox[1] - fz).max(fz - p.bbox[3]).max(0.0);
            let gap = (gx * gx + gz * gz).sqrt();
            if gap >= p.reach {
                continue;
            }
            // No point of the piece can give a lower key than this: at any
            // tilt (a table), then at this point's.
            let any_key = least_key_any(self.steep, &self.climb, p.lmin, gap - p.fmax);
            if best.is_some_and(|(b, j, _)| any_key > b || (any_key == b && i > j)) {
                continue;
            }
            let floor_key = self.least_over(p.lmin, gap - p.fmax, Some((t, t)));
            // (Equal to the best, it can still win the tie by a lower index:
            // the lists are not in the order of the index.)
            if best.is_some_and(|(b, j, _)| floor_key > b || (floor_key == b && i > j)) {
                continue;
            }
            let (n, at, along) = self.near_at(i, fx, fz);
            if n.d >= p.reach || (min_w > 0.0 && self.width_at(i, at, along) < min_w) {
                continue;
            }
            let k = self.key(&n, t);
            if best.is_none_or(|(b, j, _)| k < b || (k == b && i < j)) {
                best = Some((k, i, n));
            }
        }
        best.map(|(_, i, n)| (i, n))
    }

    /// The least key piece `i` can give at any column `d` blocks from it whose
    /// tilt lies in `tilts` (any tilt for `None`): its lowest `L`, its widest
    /// floor, and the least the climb rises there.
    pub fn least_key(&self, i: u32, d: f64, tilts: Option<(i64, i64)>) -> f64 {
        let p = &self.pieces[i as usize];
        self.least_over(p.lmin, d - p.fmax, tilts)
    }

    /// The term of piece `i` at a column of tilt `t` whose ground without
    /// canyons is `g` (1/256 block): `g + u` on the floor, else the higher of
    /// that and the wall (§12.21.2).
    pub fn term(&self, i: u32, g: i32, x: i32, z: i32, t: i64) -> i32 {
        self.term_of(i, [g; 2], x, z, t).0
    }

    /// [`term`](Self::term), and the level of the line the wall there climbs from
    /// (1/256 block), or `None` where the term is the land's own ground lifted by `u`
    /// (on the floor, or where the wall stands under it): what the column wears comes
    /// from it (§12.21.2, "What covers it"). Where the canyon
    /// has a floor of its own `own` is the ground that floor makes of `g` (§12.21.13):
    /// only a line at the trunk's level stands on it. A lifted line is a side canyon's
    /// and climbs from the land, or the trunk's floor would come up inside it.
    pub fn term_of(
        &self,
        i: u32,
        [g, own]: [i32; 2],
        x: i32,
        z: i32,
        t: i64,
    ) -> (i32, Option<i64>) {
        #[cfg(test)]
        TERMS.with(|c| c.set(c.get() + 1));
        let n = self.near(i, f64::from(x), f64::from(z));
        let from = if n.u > 0.0 { g } else { own };
        let land = (i64::from(from) + n.u.floor() as i64).min(i64::from(i32::MAX));
        if n.d <= n.f {
            return (land as i32, None);
        }
        let wall = self.wall(t, n.l, n.d - n.f);
        if wall <= land {
            (land as i32, None)
        } else {
            (
                wall.min(i64::from(i32::MAX)) as i32,
                Some(n.l.floor() as i64),
            )
        }
    }
}

#[cfg(test)]
impl Walls {
    /// These walls over the valley's own ground: the canyon as it is without a floor of
    /// its own.
    pub(crate) fn bare(&self) -> Walls {
        Walls {
            floor: None,
            ..self.clone()
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many terms this thread worked out: `a_column_reads_at_most_five_winners`.
    pub(crate) static TERMS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How far beyond the lifted land the lines part 3 reads are gathered, blocks:
/// a line farther out stands, at the steepness of the canyon's wall, above the
/// highest the lifted land can be (the maps' bound of the ground round it,
/// without the canyons, and the lift).
pub(crate) fn margin(maps: &Maps, canyon: &Canyon, climb: &Climb) -> f64 {
    let (lo, hi) = relief_area(canyon);
    let (glo, ghi) = maps.ground_bound(lo, hi);
    let relief = i64::from(ghi) - i64::from(glo.max(0));
    let fmax = canyon.floor.max(WIDEST_HALF) + BANK;
    let cost = climb.most_cost(relief + i64::from(canyon.lift)) + 1;
    (fmax + cost as f64 / (canyon.steep * 256.0) + REACH_MARGIN).ceil()
}

/// The area whose relief [`margin`] reads: the lifted land and 4,096 blocks
/// round it (chosen, not derived: the lines it gathers lie well inside).
pub(crate) fn relief_area(canyon: &Canyon) -> ([i32; 2], [i32; 2]) {
    const BY: i32 = 4096;
    let (lo, hi) = canyon.lifted_area();
    ([lo[0] - BY, lo[1] - BY], [hi[0] + BY, hi[1] + BY])
}

/// The map-level-3 regions part 3 of `canyon` reads with margin `m` (see
/// [`margin`]): what [`Maps::prepare`] makes before it makes the record.
pub(crate) fn regions(canyon: &Canyon, m: f64) -> Vec<RegionKey> {
    let (lo, hi) = canyon.lifted_area();
    let sp = SPACING[3];
    // The lines of a node lie within `REACH` spacings of it; two more for the
    // arms' nodes and the bound's fit; and a line looks `LAKE_WALK` nodes down its
    // river for the lake it runs into (§12.30).
    let pad =
        m + (crate::worldgen::hydro::REACH + 2.0 + crate::worldgen::hydro::LAKE_WALK as f64) * sp;
    let rsz = REGION_NODES as f64 * sp;
    let r = |v: f64| (v / rsz).floor() as i64;
    let (rx0, rx1) = (r(f64::from(lo[0]) - pad), r(f64::from(hi[0]) + pad));
    let (rz0, rz1) = (r(f64::from(lo[1]) - pad), r(f64::from(hi[1]) + pad));
    let mut out = Vec::new();
    for rz in rz0..=rz1 {
        for rx in rx0..=rx1 {
            out.push(RegionKey::new(3, rx, rz));
        }
    }
    out
}

/// Part 3 of `canyon` (§12.21.4): its lines with their lift, their reaches,
/// the lists, and the rock's tilt over them; its walls climb `climb`.
pub(crate) fn make(hydro: &Hydro, canyon: &Canyon, climb: Arc<Climb>) -> Walls {
    made(hydro, canyon, climb).walls
}

/// What [`made`] gives: the record; the record of every line drawn at `u = 0`,
/// each a piece in the order of `courses` whatever its reach, which the search
/// read; the lines; and the search's answer (for every line, those lifted all
/// the way too). What the lift's tests read.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Made {
    pub walls: Walls,
    pub every: Walls,
    pub courses: Vec<Course>,
    pub lifts: Lifts,
}

/// [`make`], and everything it found on the way ([`Made`]).
pub(crate) fn made(hydro: &Hydro, canyon: &Canyon, climb: Arc<Climb>) -> Made {
    let maps = hydro.maps();
    let m = margin(maps, canyon, &climb);
    let (llo, lhi) = canyon.lifted_area();
    let (glo, ghi) = (
        [f64::from(llo[0]) - m, f64::from(llo[1]) - m],
        [f64::from(lhi[0]) + m, f64::from(lhi[1]) + m],
    );
    // 1. The river nodes of the gathered area that drain at least `A_SIDE`:
    //    the lines this record keeps.
    let r = REGION_NODES as i64;
    let sp = SPACING[3];
    let rsz = r as f64 * sp;
    let mut big: BTreeMap<(i64, i64), RiverNode> = BTreeMap::new();
    for key in regions(canyon, m) {
        let made = maps.made(key);
        for n in &made.water.nodes {
            if n.ix < 0 || n.iz < 0 || i64::from(n.ix) >= r || i64::from(n.iz) >= r {
                continue;
            }
            if n.state == wet_state::NEVER || n.area < A_SIDE {
                continue;
            }
            let at = [
                key.rx as f64 * rsz + f64::from(n.x) / 256.0,
                key.rz as f64 * rsz + f64::from(n.z) / 256.0,
            ];
            if at[0] < glo[0] || at[0] > ghi[0] || at[1] < glo[1] || at[1] > ghi[1] {
                continue;
            }
            big.insert(
                (key.rx * r + i64::from(n.ix), key.rz * r + i64::from(n.iz)),
                *n,
            );
        }
    }
    // 2. Their lines, drawn in the tiles they pass.
    let mut tiles: BTreeSet<(i64, i64)> = BTreeSet::new();
    for (&(gx, gz), n) in &big {
        let (ox, oz) = (gx.div_euclid(r) as f64 * rsz, gz.div_euclid(r) as f64 * rsz);
        let b = n.bbox;
        let t = |v: f64| (v / TILE).floor() as i64;
        for tz in t(oz + f64::from(b[1]))..=t(oz + f64::from(b[3])) {
            for tx in t(ox + f64::from(b[0]))..=t(ox + f64::from(b[2])) {
                tiles.insert((tx, tz));
            }
        }
    }
    // A kept node's lines lie within two spacings of the gathered area, so the
    // query never reaches past the regions `regions` names.
    let (clo, chi) = (
        [glo[0] - 2.0 * sp, glo[1] - 2.0 * sp],
        [ghi[0] + 2.0 * sp, ghi[1] + 2.0 * sp],
    );
    let mut lines: BTreeMap<(i64, i64, u8), Course> = BTreeMap::new();
    let mut near = Near::default();
    for &(tx, tz) in &tiles {
        let lo = [
            (tx as f64 * TILE).max(clo[0]),
            (tz as f64 * TILE).max(clo[1]),
        ];
        let hi = [
            ((tx + 1) as f64 * TILE).min(chi[0]),
            ((tz + 1) as f64 * TILE).min(chi[1]),
        ];
        hydro.near_area_of_level(lo, hi, 3, &mut near);
        for (piece, pts) in near.pieces() {
            let key = (piece.gx, piece.gz, piece.arm);
            let Some(node) = big.get(&(piece.gx, piece.gz)) else {
                continue;
            };
            if lines.contains_key(&key) {
                continue;
            }
            let on_trunk = node.area >= TRUNK_AREA;
            let point = |p: &crate::worldgen::hydro::PiecePoint| {
                let f = f64::from(p.half_width) + BANK;
                WallPoint {
                    x: p.x,
                    z: p.z,
                    l: f64::from(p.bed),
                    f: if on_trunk { f.max(canyon.floor) } else { f },
                    u: 0.0,
                }
            };
            let mut kept: Vec<&crate::worldgen::hydro::PiecePoint> =
                pts.iter().step_by(THIN).collect();
            if (pts.len() - 1) % THIN != 0 {
                kept.push(&pts[pts.len() - 1]);
            }
            lines.insert(
                key,
                Course {
                    key,
                    trunk: on_trunk,
                    pts: kept.iter().map(|p| point(p)).collect(),
                    hw: kept.iter().map(|p| f64::from(p.half_width)).collect(),
                },
            );
        }
    }
    let courses: Vec<Course> = lines.into_values().collect();
    let squares = Squares::over(maps, canyon);
    // A line the search leaves at its level has the same reach in both records
    // below: worked out once.
    let reaches: std::cell::RefCell<BTreeMap<[u64; 6], f64>> = Default::default();
    let reach = |bbox: [f64; 4], lmin: f64, fmax: f64| {
        let key = [
            bbox[0].to_bits(),
            bbox[1].to_bits(),
            bbox[2].to_bits(),
            bbox[3].to_bits(),
            lmin.to_bits(),
            fmax.to_bits(),
        ];
        if let Some(r) = reaches.borrow().get(&key) {
            return *r;
        }
        let r = squares.reach(bbox, lmin, fmax, canyon.steep, &climb);
        reaches.borrow_mut().insert(key, r);
        r
    };
    // 3. Their lift (§12.21.2): the search reads the other lines' terms from a
    //    record of every line, each a piece whatever its reach (one that
    //    reaches nothing still carries the bounds along its course).
    let mut every = assemble(
        canyon.steep,
        climb.clone(),
        courses.iter().map(|c| (c.key, c.trunk, c.pts.clone())),
        |bbox, lmin, fmax| reach(bbox, lmin, fmax).max(lift::JOIN + 2.0),
        canyon.lifted_area(),
    );
    every.make_tilt(maps);
    let lifts = lift::search(
        &courses,
        canyon.steep,
        |a, b| canyon.min_lift_in(a, b),
        &every,
        |x, z| maps.ground(x, z),
    );
    // 4. The record: every line at its lift, but one lifted all the way to
    //    the land's (it changes nothing).
    let full = i64::from(canyon.lift);
    let kept = courses
        .iter()
        .zip(&lifts.u)
        .filter(|(c, u)| c.trunk || u.iter().any(|&u| u < full))
        .map(|(c, u)| {
            let pts = c
                .pts
                .iter()
                .zip(u)
                .map(|(p, &u)| WallPoint {
                    l: p.l + u as f64,
                    u: u as f64,
                    ..*p
                })
                .collect();
            (c.key, c.trunk, pts)
        });
    let mut walls = assemble(
        canyon.steep,
        climb.clone(),
        kept,
        reach,
        canyon.lifted_area(),
    );
    walls.tilt_from(&every);
    // How wide its canyon is at each point, rim to rim (§12.21.5).
    walls.set_widths(|p| squares.width(p, canyon.steep));
    walls.floor = canyon
        .bottom
        .and_then(|kind| floor::make(maps.seed(), canyon, kind, &courses, &lifts));
    Made {
        walls,
        every,
        courses,
        lifts,
    }
}

/// The tilt at `(x, z)`, 1/256 block, from what its cell of [`LIST`] blocks keeps:
/// [`TILT_CORNERS`] folds, and as many bends where one of `faults` can reach it.
/// The cells of folds lie on the lattice of the world, whoever asks.
pub(super) fn tilt_of(corners: &[f64], faults: &[(FaultLine, f64)], x: i32, z: i32) -> i64 {
    let (lx, lz) = (x.rem_euclid(LIST), z.rem_euclid(LIST));
    let (i, j) = ((lx / FOLD_LATTICE) as usize, (lz / FOLD_LATTICE) as usize);
    let l = f64::from(FOLD_LATTICE);
    let (u, v) = (
        f64::from(lx % FOLD_LATTICE) / l,
        f64::from(lz % FOLD_LATTICE) / l,
    );
    let mix = |c: &[f64]| {
        let a = j * TILT_ROW + i;
        fold_mix([c[a], c[a + 1], c[a + TILT_ROW], c[a + TILT_ROW + 1]], u, v)
    };
    let (folds, bends) = corners.split_at(TILT_CORNERS);
    let fold = mix(folds);
    let mut throw = 0.0f64;
    if !bends.is_empty() {
        let bend = mix(bends);
        let (fx, fz) = (f64::from(x), f64::from(z));
        let (ci, cj) = (
            (fx / FAULT_CELL).floor() as i64,
            (fz / FAULT_CELL).floor() as i64,
        );
        for (line, amp) in faults {
            if (line.cell.0 - ci).abs() > 1 || (line.cell.1 - cj).abs() > 1 {
                continue;
            }
            if let Some(t) = line.along(fx, fz) {
                throw += FaultLine::throw(*amp, t, line.across(fx, fz, bend));
            }
        }
    }
    ((fold + throw) * 256.0).floor() as i64
}

/// What a cell of [`LIST`] blocks from the corner `low` keeps for [`tilt_of`], for a
/// cell of its own: `fold` gives the folds at a place. (A record's cells share their
/// edges, [`Walls::make_tilt`].)
pub(super) fn cell_corners(
    seed: u64,
    low: [i32; 2],
    faults: &[(FaultLine, f64)],
    fold: impl Fn(f64, f64) -> f64,
) -> Vec<f64> {
    let at = |k: usize| {
        let [i, j] = [k % TILT_ROW, k / TILT_ROW].map(|v| v as i32 * FOLD_LATTICE);
        [f64::from(low[0] + i), f64::from(low[1] + j)]
    };
    let hi = low.map(|v| f64::from(v + LIST - 1));
    let reached = faults
        .iter()
        .any(|(line, _)| line.may_reach(low.map(f64::from), hi));
    let folds = (0..TILT_CORNERS).map(at).map(|[x, z]| fold(x, z));
    let bends = (0..TILT_CORNERS).map(at);
    let bends = bends.map(|[x, z]| fault_bend(seed, x, z));
    folds.chain(bends.filter(|_| reached)).collect()
}

impl Walls {
    /// The rock's tilt over this record's lists taken from `other`'s, made
    /// ([`make_tilt`](Self::make_tilt)) over the same lists' area for pieces
    /// that list in every cell this record's do: one record of a canyon made
    /// from the other's, the tilt worked out once for both.
    fn tilt_from(&mut self, other: &Walls) {
        debug_assert_eq!(
            (self.x0, self.z0, self.w, self.h),
            (other.x0, other.z0, other.w, other.h),
            "the same lists' area"
        );
        self.faults.clone_from(&other.faults);
        for c in 0..self.w * self.h {
            if self.start[c] == self.start[c + 1] {
                continue;
            }
            debug_assert!(
                other.start[c] != other.start[c + 1],
                "a cell the other did not list"
            );
            let at = other.tilt_at[c];
            if at == FLAT {
                continue;
            }
            let k = (at & !FAULTED) as usize;
            let n = if at & FAULTED != 0 { 2 } else { 1 } * TILT_CORNERS;
            self.tilt_at[c] = self.corners.len() as u32 | (at & FAULTED);
            self.corners.extend_from_slice(&other.corners[k..k + n]);
        }
    }

    /// The rock's tilt over every cell with a list (§12.21.4): at the corners
    /// of its [`FOLD_LATTICE`] cells the folds, as the rock gives them whether
    /// or not the maps climb with it, and where a fault can reach the cell the
    /// faults' bend; and the faults themselves.
    fn make_tilt(&mut self, maps: &Maps) {
        let seed = maps.seed();
        let (lo, hi) = (
            [self.x0, self.z0],
            [
                self.x0 + self.w as i32 * LIST,
                self.z0 + self.h as i32 * LIST,
            ],
        );
        self.faults = faults_over(seed, lo, hi);
        let steep = maps.steep();
        let near = steep.near(
            [f64::from(lo[0]), f64::from(lo[1])],
            [f64::from(hi[0]), f64::from(hi[1])],
        );
        // The folds at the lattice's points, each made once (a cell shares its
        // edges' corners with its neighbours).
        let n = self.w * (TILT_ROW - 1) + 1;
        let mut folds = vec![f64::NAN; n * (self.h * (TILT_ROW - 1) + 1)];
        for c in 0..self.w * self.h {
            if self.start[c] == self.start[c + 1] {
                continue;
            }
            let (ci, cj) = (c % self.w, c / self.w);
            let (cx, cz) = (self.x0 + ci as i32 * LIST, self.z0 + cj as i32 * LIST);
            let mut fold = [0.0f64; TILT_CORNERS];
            for (k, f) in fold.iter_mut().enumerate() {
                let (i, j) = (k % TILT_ROW, k / TILT_ROW);
                let slot = &mut folds[(cj * (TILT_ROW - 1) + j) * n + ci * (TILT_ROW - 1) + i];
                if slot.is_nan() {
                    *slot = steep.rock_fold(
                        &near,
                        f64::from(cx + i as i32 * FOLD_LATTICE),
                        f64::from(cz + j as i32 * FOLD_LATTICE),
                    );
                }
                *f = *slot;
            }
            let (clo, chi) = (
                [f64::from(cx), f64::from(cz)],
                [f64::from(cx + LIST - 1), f64::from(cz + LIST - 1)],
            );
            let faulted = self.faults.iter().any(|(l, _)| l.may_reach(clo, chi));
            if !faulted && fold.iter().all(|f| *f == 0.0) {
                continue;
            }
            self.tilt_at[c] = self.corners.len() as u32 | if faulted { FAULTED } else { 0 };
            self.corners.extend_from_slice(&fold);
            if faulted {
                for k in 0..TILT_CORNERS {
                    let (i, j) = (k % TILT_ROW, k / TILT_ROW);
                    self.corners.push(fault_bend(
                        seed,
                        f64::from(cx + i as i32 * FOLD_LATTICE),
                        f64::from(cz + j as i32 * FOLD_LATTICE),
                    ));
                }
            }
        }
    }
}

/// A record from its lines, in the order given (by their node and arm): each
/// one piece, with its reach (`reach` of its box, lowest `L` and widest floor;
/// a piece that reaches nothing is dropped), and the lists over `lifted`
/// (blocks, inclusive).
fn assemble(
    steep: f64,
    climb: Arc<Climb>,
    lines: impl IntoIterator<Item = ((i64, i64, u8), bool, Vec<WallPoint>)>,
    reach: impl Fn([f64; 4], f64, f64) -> f64,
    (llo, lhi): ([i32; 2], [i32; 2]),
) -> Walls {
    // The pieces with their reaches.
    let mut pieces = Vec::new();
    let mut points = Vec::new();
    for ((gx, gz, arm), trunk, pts) in lines {
        let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let (mut lmin, mut fmax, mut fmin, mut umax) = (f64::MAX, 0.0f64, f64::MAX, 0.0f64);
        for p in &pts {
            bbox = [
                bbox[0].min(p.x),
                bbox[1].min(p.z),
                bbox[2].max(p.x),
                bbox[3].max(p.z),
            ];
            lmin = lmin.min(p.l);
            fmax = fmax.max(p.f);
            fmin = fmin.min(p.f);
            umax = umax.max(p.u);
        }
        let reach = reach(bbox, lmin, fmax);
        if reach <= 0.0 {
            continue;
        }
        let first = points.len() as u32;
        points.extend_from_slice(&pts);
        pieces.push(WallPiece {
            first,
            len: pts.len() as u32,
            bbox,
            lmin,
            fmax,
            fmin,
            umax,
            wmax: f64::INFINITY,
            reach,
            trunk,
            node: (gx, gz),
            arm,
        });
    }
    // The lists.
    let (x0, z0) = (
        llo[0].div_euclid(LIST) * LIST,
        llo[1].div_euclid(LIST) * LIST,
    );
    let (w, h) = (
        ((lhi[0] - x0).div_euclid(LIST) + 1) as usize,
        ((lhi[1] - z0).div_euclid(LIST) + 1) as usize,
    );
    let cells_of = |p: &WallPiece| {
        let c = |v: f64, o: i32, n: usize| {
            (((v.floor() as i64 - i64::from(o)).div_euclid(i64::from(LIST))).clamp(0, n as i64 - 1))
                as usize
        };
        let r = p.reach;
        (
            c(p.bbox[0] - r, x0, w),
            c(p.bbox[2] + r, x0, w),
            c(p.bbox[1] - r, z0, h),
            c(p.bbox[3] + r, z0, h),
        )
    };
    let inside = |p: &WallPiece| {
        p.bbox[2] + p.reach >= f64::from(x0)
            && p.bbox[0] - p.reach < f64::from(x0) + (w as f64) * f64::from(LIST)
            && p.bbox[3] + p.reach >= f64::from(z0)
            && p.bbox[1] - p.reach < f64::from(z0) + (h as f64) * f64::from(LIST)
    };
    let mut count = vec![0u32; w * h + 1];
    for p in pieces.iter().filter(|p| inside(p)) {
        let (i0, i1, j0, j1) = cells_of(p);
        for j in j0..=j1 {
            for i in i0..=i1 {
                count[j * w + i] += 1;
            }
        }
    }
    let mut start = vec![0u32; w * h + 1];
    for c in 0..w * h {
        start[c + 1] = start[c] + count[c];
    }
    let mut fill = start.clone();
    let mut index = vec![0u32; start[w * h] as usize];
    for (k, p) in pieces.iter().enumerate() {
        if !inside(p) {
            continue;
        }
        let (i0, i1, j0, j1) = cells_of(p);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let c = j * w + i;
                index[fill[c] as usize] = k as u32;
                fill[c] += 1;
            }
        }
    }
    // Each cell's list in the order of the least key each piece can give
    // anywhere in the cell, at any tilt: the winner's search finds a low wall
    // early and stops at the first piece whose least is past it. The order is
    // a speed only: the winner is the lowest key, ties to the lower index.
    for c in 0..w * h {
        let (cx, cz) = (
            f64::from(x0) + (c % w) as f64 * f64::from(LIST),
            f64::from(z0) + (c / w) as f64 * f64::from(LIST),
        );
        let least =
            |p: &WallPiece| least_key_any(steep, &climb, p.lmin, cell_gap(cx, cz, p.bbox) - p.fmax);
        let list = &mut index[start[c] as usize..start[c + 1] as usize];
        list.sort_by(|&a, &b| {
            let (pa, pb) = (&pieces[a as usize], &pieces[b as usize]);
            least(pa).total_cmp(&least(pb)).then(a.cmp(&b))
        });
    }
    let segs = points
        .iter()
        .zip(
            points
                .iter()
                .skip(1)
                .chain(std::iter::once(&points[points.len().max(1) - 1])),
        )
        .map(|(a, b)| {
            let (dx, dz) = (b.x - a.x, b.z - a.z);
            let l2 = dx * dx + dz * dz;
            Seg {
                dx,
                dz,
                inv: if l2 > 0.0 { 1.0 / l2 } else { 0.0 },
            }
        })
        .collect();
    Walls {
        steep,
        pieces,
        points,
        segs,
        widths: Vec::new(),
        x0,
        z0,
        w,
        h,
        start,
        index,
        climb,
        tilt_at: vec![FLAT; w * h],
        corners: Vec::new(),
        faults: Vec::new(),
        floor: None,
    }
}

#[cfg(test)]
impl Walls {
    /// A record of the given lines alone (none the trunk's), every piece with
    /// reach `reach`, listed over `lifted`, flat, and its walls plain (the
    /// stack of hardness one, `s` blocks a block): what the rule's own tests
    /// read.
    pub(crate) fn of_lines(
        steep: f64,
        lines: Vec<Vec<WallPoint>>,
        reach: f64,
        lifted: ([i32; 2], [i32; 2]),
    ) -> Walls {
        Self::of_lines_climbing(
            steep,
            Arc::new(Climb::new(Stack::new(0, true))),
            lines,
            reach,
            lifted,
        )
    }

    /// The record with its folds `fold` (blocks, at a place) over every cell
    /// with a list, and no fault: a tilt the rule's own tests choose.
    pub(crate) fn with_folds(mut self, fold: impl Fn(f64, f64) -> f64) -> Walls {
        for c in 0..self.w * self.h {
            if self.start[c] == self.start[c + 1] {
                continue;
            }
            let (cx, cz) = (
                self.x0 + (c % self.w) as i32 * LIST,
                self.z0 + (c / self.w) as i32 * LIST,
            );
            self.tilt_at[c] = self.corners.len() as u32;
            for k in 0..TILT_CORNERS {
                let (i, j) = ((k % TILT_ROW) as i32, (k / TILT_ROW) as i32);
                self.corners.push(fold(
                    f64::from(cx + i * FOLD_LATTICE),
                    f64::from(cz + j * FOLD_LATTICE),
                ));
            }
        }
        self
    }

    /// [`of_lines`](Self::of_lines), the walls climbing `climb`.
    pub(crate) fn of_lines_climbing(
        steep: f64,
        climb: Arc<Climb>,
        lines: Vec<Vec<WallPoint>>,
        reach: f64,
        lifted: ([i32; 2], [i32; 2]),
    ) -> Walls {
        let lines = lines
            .into_iter()
            .enumerate()
            .map(|(k, pts)| ((k as i64, 0, 0), false, pts));
        assemble(steep, climb, lines, |_, _, _| reach, lifted)
    }
}

/// The highest the lifted land can stand over squares of [`SQUARE`] blocks:
/// the maps' bound of the ground plus the lift `P` gives there, 1/256 block.
struct Squares {
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    top: Vec<i32>,
}

impl Squares {
    fn over(maps: &Maps, canyon: &Canyon) -> Squares {
        let (lo, hi) = canyon.lifted_area();
        let (x0, z0) = (
            lo[0].div_euclid(SQUARE) * SQUARE,
            lo[1].div_euclid(SQUARE) * SQUARE,
        );
        let w = ((hi[0] - x0).div_euclid(SQUARE) + 1) as usize;
        let h = ((hi[1] - z0).div_euclid(SQUARE) + 1) as usize;
        let mut top = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                let a = [x0 + i as i32 * SQUARE, z0 + j as i32 * SQUARE];
                let b = [a[0] + SQUARE - 1, a[1] + SQUARE - 1];
                let lift = canyon.max_lift_in(a, b);
                top.push(if lift == 0 {
                    i32::MIN
                } else {
                    maps.ground_bound(a, b).1 + lift
                });
            }
        }
        Squares { x0, z0, w, h, top }
    }

    /// How wide a canyon is at point `p`, rim to rim, blocks: its floor either
    /// side, and on each a wall at the canyon's mean steepness `steep` up to
    /// the highest the lifted land stands over the point's square. The floor
    /// alone where nothing is lifted.
    fn width(&self, p: &WallPoint, steep: f64) -> f64 {
        let (i, j) = (
            (p.x.floor() as i32 - self.x0).div_euclid(SQUARE),
            (p.z.floor() as i32 - self.z0).div_euclid(SQUARE),
        );
        let inside = (0..self.w as i32).contains(&i) && (0..self.h as i32).contains(&j);
        let top = if inside {
            self.top[j as usize * self.w + i as usize]
        } else {
            i32::MIN
        };
        let depth = if top == i32::MIN {
            0.0
        } else {
            (f64::from(top) - p.l).max(0.0)
        };
        2.0 * (p.f + depth / (steep * 256.0))
    }

    /// How far from a piece (its box, its lowest `L` and widest floor) its wall
    /// can lie under the lifted land: the farthest any square it reaches needs,
    /// 0 if it reaches none.
    fn reach(&self, bbox: [f64; 4], lmin: f64, fmax: f64, steep: f64, climb: &Climb) -> f64 {
        let mut reach = 0.0f64;
        for j in 0..self.h {
            for i in 0..self.w {
                let top = self.top[j * self.w + i];
                if top == i32::MIN {
                    continue;
                }
                // The wall clears the square beyond `need` blocks from the piece:
                // there it costs more than any climb needs to rise from the
                // piece's lowest level to the square's highest (a unit more for
                // the cost's rounding down). Under the level, the plain wall's
                // line, as inside the floor.
                let rise = i64::from(top) - lmin.floor() as i64;
                let over = if rise > 0 {
                    (climb.most_cost(rise) + 1) as f64
                } else {
                    rise as f64
                };
                let need = fmax + over / (steep * 256.0) + REACH_MARGIN;
                if need <= 0.0 {
                    continue;
                }
                let a = [
                    f64::from(self.x0 + i as i32 * SQUARE),
                    f64::from(self.z0 + j as i32 * SQUARE),
                ];
                let b = [a[0] + f64::from(SQUARE), a[1] + f64::from(SQUARE)];
                let gx = (bbox[0] - b[0]).max(a[0] - bbox[2]).max(0.0);
                let gz = (bbox[1] - b[1]).max(a[1] - bbox[3]).max(0.0);
                if (gx * gx + gz * gz).sqrt() < need {
                    reach = reach.max(need);
                }
            }
        }
        reach
    }
}
