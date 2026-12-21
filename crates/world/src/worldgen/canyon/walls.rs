//! Part 3 of a canyon's record (`docs/PHASE3_ARCHITECTURE.md` §12.21.4): the
//! map-level-3 lines that cut the lifted land, with what the ground rule reads at
//! every point of them, and per cell of [`LIST`] blocks the pieces that can reach
//! it.
//!
//! In this pull request (§12.21.11, 1b) the lines are **every map-level-3 line
//! that drains at least [`A_SIDE`]**, all of them with `u = 0`: they keep their
//! level. Those are the trunk and the side rivers from outside the lifted land,
//! and the few that grow that large on it; a smaller line is lifted with the
//! land. Which of the large ones rise on the lifted land, and so get a `u` of
//! their own, is the side canyons' search (PR 3).
//!
//! **Pure.** The record is a function of the canyon (part 1) and the maps' own
//! lines and nodes: the pieces are kept in the order of their node and arm, and
//! every reach comes from the maps' bound, never from what was asked before.

use std::collections::{BTreeMap, BTreeSet};

use super::Canyon;
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::node::wet_state;
use crate::worldgen::map::rivers::RiverNode;
use crate::worldgen::map::{REGION_NODES, SPACING};

/// The bank beside a channel, blocks: the floor of a line is its channel's half
/// width and this (§12.20's bank).
pub const BANK: f64 = 10.0;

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
const SQUARE: i32 = 256;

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

/// One point of a piece, as the rule reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallPoint {
    pub x: f64,
    pub z: f64,
    /// `L`: the line's level, 1/256 block above the sea. Its bed until §12.20's
    /// water is in `main`, plus `u` (0 for every line of this record).
    pub l: f64,
    /// `f`: the floor's half width, blocks.
    pub f: f64,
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
pub struct Walls {
    /// The canyon's wall steepness, blocks a block (a plain wall in this pull
    /// request: `W(e) = s * e`).
    pub steep: f64,
    pieces: Vec<WallPiece>,
    points: Vec<WallPoint>,
    /// Per point, the segment to the next point of its piece (the last
    /// point's is unused): what the distance reads without a division.
    segs: Vec<Seg>,
    /// The cells of [`LIST`] blocks from `(x0, z0)`, `w` across and `h` down,
    /// over the lifted land: for each, the pieces whose reach meets it.
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    start: Vec<u32>,
    index: Vec<u32>,
}

/// A segment of a piece: from its point, by `(dx, dz)`, and `1 / (dx² + dz²)`
/// (0 for a segment of no length).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
    dx: f64,
    dz: f64,
    inv: f64,
}

/// What a piece gives at a column: the distance to it, and `L` and `f` at its
/// point nearest the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near3 {
    pub d: f64,
    pub l: f64,
    pub f: f64,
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
            + (self.start.len() + self.index.len()) * 4
    }

    /// The pieces that can reach the cell of [`LIST`] blocks holding `(x, z)`;
    /// none outside the lifted land.
    pub fn listed(&self, x: i32, z: i32) -> &[u32] {
        let (i, j) = (
            (x - self.x0).div_euclid(LIST),
            (z - self.z0).div_euclid(LIST),
        );
        if i < 0 || j < 0 || i as usize >= self.w || j as usize >= self.h {
            return &[];
        }
        let c = j as usize * self.w + i as usize;
        &self.index[self.start[c] as usize..self.start[c + 1] as usize]
    }

    /// The distance from `(x, z)` to piece `i`, with `L` and `f` at its nearest
    /// point (the first of equally near ones).
    pub fn near(&self, i: u32, x: f64, z: f64) -> Near3 {
        let p = &self.pieces[i as usize];
        let (first, len) = (p.first as usize, p.len as usize);
        let pts = &self.points[first..first + len];
        if len == 1 {
            let (ex, ez) = (pts[0].x - x, pts[0].z - z);
            return Near3 {
                d: (ex * ex + ez * ez).sqrt(),
                l: pts[0].l,
                f: pts[0].f,
            };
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
        Near3 {
            d: best.sqrt(),
            l: a.l + (b.l - a.l) * tt,
            f: a.f + (b.f - a.f) * tt,
        }
    }

    /// The wall's height over the line's level at `e` blocks beyond the floor,
    /// 1/256 block: a plain wall, `s` blocks a block (§12.21.11, 1b).
    pub fn wall(&self, e: f64) -> f64 {
        self.steep * e * 256.0
    }

    /// What decides the winner at a point: `L + W(d - f)`, the wall's surface
    /// there (below `L` inside the floor). The lowest wins.
    pub fn key(&self, n: &Near3) -> f64 {
        n.l + self.wall(n.d - n.f)
    }

    /// The piece whose wall is lowest at `(x, z)` among those that can reach
    /// it; ties go to the lower index. `None` where none can.
    pub fn winner(&self, x: i32, z: i32) -> Option<u32> {
        self.winner_near(x, z).map(|(i, _)| i)
    }

    /// [`winner`](Self::winner), with what the piece gives at `(x, z)`.
    pub fn winner_near(&self, x: i32, z: i32) -> Option<(u32, Near3)> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let mut best: Option<(f64, u32, Near3)> = None;
        for &i in self.listed(x, z) {
            let p = &self.pieces[i as usize];
            let gx = (p.bbox[0] - fx).max(fx - p.bbox[2]).max(0.0);
            let gz = (p.bbox[1] - fz).max(fz - p.bbox[3]).max(0.0);
            let gap = (gx * gx + gz * gz).sqrt();
            if gap >= p.reach {
                continue;
            }
            // No point of the piece can give a lower key than this.
            let floor_key = p.lmin + self.wall(gap - p.fmax);
            // (Equal to the best, it can still win the tie by a lower index:
            // the lists are not in the order of the index.)
            if best.is_some_and(|(b, j, _)| floor_key > b || (floor_key == b && i > j)) {
                continue;
            }
            let n = self.near(i, fx, fz);
            if n.d >= p.reach {
                continue;
            }
            let k = self.key(&n);
            if best.is_none_or(|(b, j, _)| k < b || (k == b && i < j)) {
                best = Some((k, i, n));
            }
        }
        best.map(|(_, i, n)| (i, n))
    }

    /// The least `L + W(d - f)` piece `i` can give at a column `d` blocks from
    /// it: its lowest `L`, and its widest floor.
    pub fn least_key(&self, i: u32, d: f64) -> f64 {
        let p = &self.pieces[i as usize];
        p.lmin + self.wall(d - p.fmax)
    }

    /// The term of piece `i` at a column whose ground without canyons is `g`
    /// (1/256 block): `g + u` on the floor, else the higher of that and the
    /// wall (§12.21.2).
    pub fn term(&self, i: u32, g: i32, x: i32, z: i32) -> i32 {
        #[cfg(test)]
        TERMS.with(|c| c.set(c.get() + 1));
        let n = self.near(i, f64::from(x), f64::from(z));
        if n.d <= n.f {
            return g;
        }
        let wall = (n.l + self.wall(n.d - n.f)).floor();
        if wall >= f64::from(g) {
            wall.min(f64::from(i32::MAX)) as i32
        } else {
            g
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
pub(crate) fn margin(maps: &Maps, canyon: &Canyon) -> f64 {
    let (lo, hi) = relief_area(canyon);
    let (glo, ghi) = maps.ground_bound(lo, hi);
    let relief = f64::from(ghi) - f64::from(glo.max(0));
    let fmax = canyon.floor.max(WIDEST_HALF) + BANK;
    (fmax + (relief + f64::from(canyon.lift)) / (canyon.steep * 256.0) + REACH_MARGIN).ceil()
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
    // arms' nodes and the bound's fit.
    let pad = m + (crate::worldgen::hydro::REACH + 2.0) * sp;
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

/// Part 3 of `canyon` (§12.21.4): its lines, their reaches and the lists.
pub(crate) fn make(hydro: &Hydro, canyon: &Canyon) -> Walls {
    let maps = hydro.maps();
    let m = margin(maps, canyon);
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
    let mut lines: Lines = BTreeMap::new();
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
                }
            };
            let mut thin: Vec<WallPoint> = pts.iter().step_by(THIN).map(point).collect();
            if (pts.len() - 1) % THIN != 0 {
                thin.push(point(&pts[pts.len() - 1]));
            }
            lines.insert(key, (on_trunk, thin));
        }
    }
    let squares = Squares::over(maps, canyon);
    assemble(
        canyon.steep,
        lines,
        |bbox, lmin, fmax| squares.reach(bbox, lmin, fmax, canyon.steep),
        canyon.lifted_area(),
    )
}

/// The lines of a record, by their node and arm: whether each is the trunk's,
/// and its points.
type Lines = BTreeMap<(i64, i64, u8), (bool, Vec<WallPoint>)>;

/// A record from its lines: each one piece, with its reach (`reach` of its box,
/// lowest `L` and widest floor; a piece that reaches nothing is dropped), and
/// the lists over `lifted` (blocks, inclusive).
fn assemble(
    steep: f64,
    lines: Lines,
    reach: impl Fn([f64; 4], f64, f64) -> f64,
    (llo, lhi): ([i32; 2], [i32; 2]),
) -> Walls {
    // The pieces with their reaches.
    let mut pieces = Vec::new();
    let mut points = Vec::new();
    for ((gx, gz, arm), (trunk, pts)) in lines {
        let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let (mut lmin, mut fmax, mut fmin) = (f64::MAX, 0.0f64, f64::MAX);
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
    // Each cell's list, nearest piece first, so the winner's search finds a
    // low wall early and passes over the rest by their boxes. The order is a
    // speed only: the winner is the lowest key, ties to the lower index.
    for c in 0..w * h {
        let (cx, cz) = (
            f64::from(x0) + ((c % w) as f64 + 0.5) * f64::from(LIST),
            f64::from(z0) + ((c / w) as f64 + 0.5) * f64::from(LIST),
        );
        let gap = |p: &WallPiece| {
            let gx = (p.bbox[0] - cx).max(cx - p.bbox[2]).max(0.0);
            let gz = (p.bbox[1] - cz).max(cz - p.bbox[3]).max(0.0);
            p.lmin + steep * 256.0 * ((gx * gx + gz * gz).sqrt() - p.fmax)
        };
        let list = &mut index[start[c] as usize..start[c + 1] as usize];
        list.sort_by(|&a, &b| {
            let (pa, pb) = (&pieces[a as usize], &pieces[b as usize]);
            gap(pa).total_cmp(&gap(pb)).then(a.cmp(&b))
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
        x0,
        z0,
        w,
        h,
        start,
        index,
    }
}

#[cfg(test)]
impl Walls {
    /// A record of the given lines alone (none the trunk's), every piece with
    /// reach `reach`, listed over `lifted`: what the rule's own tests read.
    pub(crate) fn of_lines(
        steep: f64,
        lines: Vec<Vec<WallPoint>>,
        reach: f64,
        lifted: ([i32; 2], [i32; 2]),
    ) -> Walls {
        let lines = lines
            .into_iter()
            .enumerate()
            .map(|(k, pts)| ((k as i64, 0, 0), (false, pts)))
            .collect();
        assemble(steep, lines, |_, _, _| reach, lifted)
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

    /// How far from a piece (its box, its lowest `L` and widest floor) its wall
    /// can lie under the lifted land: the farthest any square it reaches needs,
    /// 0 if it reaches none.
    fn reach(&self, bbox: [f64; 4], lmin: f64, fmax: f64, steep: f64) -> f64 {
        let mut reach = 0.0f64;
        for j in 0..self.h {
            for i in 0..self.w {
                let top = self.top[j * self.w + i];
                if top == i32::MIN {
                    continue;
                }
                // The wall clears the square beyond `need` blocks from the piece.
                let need = fmax + (f64::from(top) - lmin) / (steep * 256.0) + REACH_MARGIN;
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
