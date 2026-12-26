//! Giant canyons (`docs/PHASE3_ARCHITECTURE.md` §12.21, the owner's decision of
//! 2026-12-16): **where they go**, the first part of a canyon's record.
//!
//! A canyon is the land lifted round a stretch of a large river while the river
//! keeps its level (§12.21.1). This module decides, for every cell of 64 km,
//! which stretches get one ([`plan_cell`]), and how far the land is lifted round
//! each: `P`, 1 within `half` of the stretch and falling smoothly to 0 over
//! [`FRONT`] beyond, kept on a lattice of [`P_STEP`] blocks ([`Canyon::lift_at`]).
//! The walls, the side canyons, the bounds and the far terrain are the later
//! pull requests of §12.21.11; nothing in the game asks for a canyon yet.
//!
//! **Pure.** A cell's canyons are a function of the seed and the cell alone: the
//! map-level-1 lines and nodes in it and the land field. What
//! [`Canyons`] remembers is an accelerator (§3): with nothing remembered every
//! answer is the same.
//!
//! **Floats** with `+ - * /`, `sqrt` and `floor` only, as in the maps (Rule 1);
//! every choice is the maps' hash of a salt and an integer place, and the lift
//! is an integer (1/256 block).
//!
//! Every number below is chosen, not derived. The ones that decide the look are
//! marked PROVISIONAL: how many canyons, how deep, how wide is the owner's
//! (§12.21.12).

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::keep;
use crate::worldgen::hydro::{segment_distance, Hydro, Near};
use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::ground::Made;
use crate::worldgen::map::hashing::{hash, hi01, lo01};
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::node::{flag, wet_state, DX, DZ};
use crate::worldgen::map::rivers::RiverNode;
use crate::worldgen::map::{REGION_NODES, SPACING};

pub mod calm;
pub mod floor;
pub mod ground;
pub mod lift;
mod most;
pub mod walls;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_calm;
#[cfg(test)]
mod tests_far;
#[cfg(test)]
mod tests_floor;
#[cfg(test)]
mod tests_lift;
#[cfg(test)]
mod tests_rock;
#[cfg(test)]
pub(crate) mod tests_walls;

/// A cell, blocks a side: 64 km, a quarter of a map-level-1 region, so a cell's
/// canyons are made from one region's nodes. Chosen, not derived.
pub const CELL: i64 = 65_536;

/// The lattice `P` is kept on, blocks. `P` changes over [`FRONT`] blocks, so
/// twelve lattice cells cross the front. Chosen, not derived.
pub const P_STEP: i32 = 128;

/// How far beyond `half` the lifted land falls to the land round it, blocks: a
/// long rise from outside. PROVISIONAL (a look).
pub const FRONT: f64 = 1_500.0;

/// The least distance from a canyon's lifted land to any coast, blocks.
/// Chosen, not derived.
pub const COAST: f64 = 3_000.0;

/// How far apart the land field is sampled when a candidate is checked,
/// blocks. Chosen, not derived: `the_conditions_hold_between_the_samples_too`
/// checks four times finer.
pub const CHECK_STEP: f64 = 1_000.0;

/// The least area a river drains where its stretch starts, in cells of
/// 32 x 32 blocks (976.5625 a square kilometre): 250 km2, a river some 10
/// blocks wide. Chosen, not derived, from `how_many_with_other_numbers`: at
/// 2,000 km2 the cells held 0.37 canyons per cell of land, because in most cells
/// of 64 km the largest river drains 700 to 1,800 km2. The score still takes
/// the largest river that fits.
pub const A_TRUNK: i64 = 250 * 977;

/// The chances that a cell keeps its best candidate, and then the best one that
/// does not overlap it. PROVISIONAL: how many canyons is the owner's; the aim is
/// 1 to 2 per 64 x 64 km of land on average (`canyons_are_rare_and_large`), and
/// these give 1.30 over its eight seeds.
pub const KEEP: [f64; 2] = [0.9, 0.7];

/// How much of a candidate's score each map-level-1 line that joins it from
/// outside the lifted land costs: `score = area * JOIN / (JOIN + joins)`. Each
/// such line is a side canyon as deep as the canyon itself (§12.21.2). Chosen,
/// not derived.
pub const JOIN: i64 = 4;

/// The two kinds (§12.21.3): deep and narrow, or wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Narrow,
    Wide,
}

/// The share of the wide kind. PROVISIONAL (the owner's: "soms echt diep, maar
/// soms ook erg breed").
pub const WIDE_SHARE: f64 = 0.5;

/// What a kind's numbers are drawn from, each evenly between its two ends.
/// PROVISIONAL (§12.21.3), but for `steep`: 3 to 4 in both kinds is the
/// owner's wall, C, approved on 2026-12-22 (§12.21.2).
#[derive(Clone, Copy, Debug)]
pub struct KindRange {
    /// How far the land is lifted, blocks.
    pub lift: (f64, f64),
    /// The wall's mean rise a block, over the rock's stack.
    pub steep: (f64, f64),
    /// The floor's half width beside the trunk, blocks (at least the river's own).
    pub floor: (f64, f64),
}

/// The deep and narrow kind.
pub const NARROW: KindRange = KindRange {
    lift: (300.0, 450.0),
    steep: (3.0, 4.0),
    floor: (8.0, 20.0),
};

/// The wide kind: as steep as the narrow one, and wide by its floor. Its walls
/// are cliffs with ledges and steep slopes between them (the owner's
/// combination, 2026-12-22, §12.21.2): every layer that is not a hard one
/// rises more than a block a block, so a wall does not lean back above a
/// ledge. At `s` 1.5 to 2 it did, and read as a mountain on a plateau.
pub const WIDE: KindRange = KindRange {
    lift: (200.0, 350.0),
    steep: (3.0, 4.0),
    floor: (150.0, 500.0),
};

/// How far from the stretch `P` stays 1, blocks: between these. PROVISIONAL.
pub const HALF: (f64, f64) = (2_500.0, 4_000.0);

/// How many map-level-1 nodes a stretch runs down (2,048 blocks apart: 8 to 16 km).
/// PROVISIONAL.
pub const NODES: (usize, usize) = (4, 8);

/// The least rise a block the rock's stack gives a wall of steepness 1: its
/// softest layer (`H >= 0.45`, §12.15). How far a wall can reach follows from it.
const SOFTEST: f64 = 0.45;

/// The salts of a canyon's choices (the maps' hash, §12.12).
const SALT_KIND: u64 = 2_101;
const SALT_SIZE: u64 = 2_102;
const SALT_SHAPE: u64 = 2_103;
const SALT_KEEP: u64 = 2_104;

/// One canyon, as far as part 1 of its record holds it (§12.21.4).
#[derive(Clone, Debug, PartialEq)]
pub struct Canyon {
    pub kind: Kind,
    /// How far the land is lifted where `P` is 1, 1/256 block.
    pub lift: i32,
    /// The wall's mean rise a block, over the rock's stack.
    pub steep: f64,
    /// The floor's half width beside the trunk, blocks.
    pub floor: f64,
    /// `P` is 1 within this many blocks of the stretch.
    pub half: f64,
    /// The map-level-1 node the stretch starts at, in node indices.
    pub start: (i64, i64),
    /// How many nodes the stretch runs down from it.
    pub nodes: usize,
    /// The stretch: the river's map-level-1 line, upstream first.
    pub stretch: Vec<[f64; 2]>,
    /// The area the river drains where the stretch ends, in cells of 32 x 32
    /// blocks.
    pub area: i64,
    /// The map-level-1 lines that join the stretch from outside the lifted land.
    pub joins: u32,
    /// What lies between its walls (§12.21.13): `None` for the valley the river
    /// had, in a world whose canyons have no floor of their own.
    pub bottom: Option<floor::FloorKind>,
    /// `P` on its lattice.
    field: PField,
}

/// `P` on the lattice of [`P_STEP`]: 0 to 65,535 for 0 to 1, from the corner
/// `(x0, z0)` (a multiple of `P_STEP`), `w` across and `h` down.
#[derive(Clone, Debug, PartialEq)]
struct PField {
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    p: Vec<u16>,
    /// The largest values of `p`'s squares ([`Canyon::max_lift_in`]).
    most: most::Most,
}

impl PField {
    fn new(x0: i32, z0: i32, w: usize, h: usize, p: Vec<u16>) -> Self {
        let most = most::Most::of(w, &p);
        Self {
            x0,
            z0,
            w,
            h,
            p,
            most,
        }
    }
}

/// The canyons of one cell: none, one or two.
#[derive(Clone, Debug, PartialEq)]
pub struct CellPlan {
    pub cell: (i64, i64),
    pub canyons: Vec<Canyon>,
}

impl Canyon {
    /// How far the land is lifted at a column by `P` alone, 1/256 block: the
    /// lift times `P` mixed from the four lattice points round the column, in
    /// integers (`floor`). Zero outside the lattice.
    pub fn lift_at(&self, x: i32, z: i32) -> i32 {
        let f = &self.field;
        let (dx, dz) = (x - f.x0, z - f.z0);
        if dx < 0 || dz < 0 {
            return 0;
        }
        let (i, j) = ((dx / P_STEP) as usize, (dz / P_STEP) as usize);
        if i + 1 >= f.w || j + 1 >= f.h {
            return 0;
        }
        let (fx, fz) = (i64::from(dx % P_STEP), i64::from(dz % P_STEP));
        let s = i64::from(P_STEP);
        let k = j * f.w + i;
        let p = |k: usize| i64::from(f.p[k]);
        let mixed = p(k) * (s - fx) * (s - fz)
            + p(k + 1) * fx * (s - fz)
            + p(k + f.w) * (s - fx) * fz
            + p(k + f.w + 1) * fx * fz;
        (i64::from(self.lift) * mixed / (65_535 * s * s)) as i32
    }

    /// The rectangle `P` is kept over, `[min x, min z]` and `[max x, max z]`
    /// (blocks, inclusive): outside it `P` is 0.
    pub fn lifted_area(&self) -> ([i32; 2], [i32; 2]) {
        let f = &self.field;
        (
            [f.x0, f.z0],
            [
                f.x0 + (f.w as i32 - 1) * P_STEP,
                f.z0 + (f.h as i32 - 1) * P_STEP,
            ],
        )
    }

    /// The most `P` lifts the land anywhere in `[a, b]` (blocks, inclusive),
    /// 1/256 block: never under [`lift_at`](Self::lift_at) there.
    pub fn max_lift_in(&self, a: [i32; 2], b: [i32; 2]) -> i32 {
        let f = &self.field;
        let cells = |lo: i32, hi: i32, o: i32, n: usize| {
            let i0 = (lo - o).div_euclid(P_STEP).max(0);
            let i1 = ((hi - o).div_euclid(P_STEP) + 1).min(n as i32 - 1);
            (i0, i1)
        };
        let (i0, i1) = cells(a[0], b[0], f.x0, f.w);
        let (j0, j1) = cells(a[1], b[1], f.z0, f.h);
        let top = f.most.within(f.w, &f.p, (i0, i1), (j0, j1));
        (i64::from(self.lift) * i64::from(top) / 65_535) as i32
    }

    /// The least `P` lifts the land anywhere in `[a, b]` (blocks, inclusive),
    /// 1/256 block: [`lift_at`](Self::lift_at) at its lowest there. Along a
    /// row or a column the mix is linear between the lattice's lines and runs
    /// on across them (and `P` is 0 on the lattice's edge, as beyond it), and
    /// it rounds down: so the least lies on the rectangle's edges or on a line
    /// of the lattice, both ways.
    pub fn min_lift_in(&self, a: [i32; 2], b: [i32; 2]) -> i32 {
        let f = &self.field;
        let at = |lo: i32, hi: i32, o: i32| {
            let mut v = vec![lo, hi];
            let mut c = o + ((lo - o).div_euclid(P_STEP) + 1) * P_STEP;
            while c <= hi {
                v.push(c);
                c += P_STEP;
            }
            v
        };
        let (xs, zs) = (at(a[0], b[0], f.x0), at(a[1], b[1], f.z0));
        let mut least = i32::MAX;
        for &z in &zs {
            for &x in &xs {
                least = least.min(self.lift_at(x, z));
            }
        }
        least
    }

    /// How far from its line a wall can reach at the full lift, blocks: the
    /// floor and the climb through the softest rock.
    pub fn wall_reach(&self) -> f64 {
        wall_reach(self.lift as f64 / 256.0, self.steep, self.floor)
    }

    /// The rectangle everything of the canyon lies in: where `P > 0`, its walls'
    /// reach beyond that, and one map-level-1 node spacing more (§12.21.3).
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let (lo, hi) = aabb(&self.stretch);
        let r = self.half + FRONT + self.wall_reach() + SPACING[1];
        ([lo[0] - r, lo[1] - r], [hi[0] + r, hi[1] + r])
    }

    /// The distance from `(x, z)` to the stretch, blocks.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        polyline_distance(&self.stretch, [x, z], f64::MAX)
    }
}

/// [`Canyon::wall_reach`] from the numbers.
fn wall_reach(lift: f64, steep: f64, floor: f64) -> f64 {
    floor + lift / (SOFTEST * steep)
}

/// `[min x, min z]` and `[max x, max z]` of points.
fn aabb(pts: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    pts.iter().fold(
        ([f64::MAX, f64::MAX], [f64::MIN, f64::MIN]),
        |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        },
    )
}

/// The distance from `c` to the polyline `pts`, or something at least `stop`
/// once it is known to be at least that (the caller only asks whether it is
/// under `stop`). The polyline is walked in runs of [`RUN`] segments, and a run
/// whose box is farther than the best found so far is passed.
fn polyline_distance(pts: &[[f64; 2]], c: [f64; 2], stop: f64) -> f64 {
    const RUN: usize = 16;
    let mut best = stop;
    let mut i = 0;
    while i + 1 < pts.len() {
        let end = (i + RUN).min(pts.len() - 1);
        let (lo, hi) = aabb(&pts[i..=end]);
        let gx = (lo[0] - c[0]).max(c[0] - hi[0]).max(0.0);
        let gz = (lo[1] - c[1]).max(c[1] - hi[1]).max(0.0);
        if gx * gx + gz * gz < best * best {
            for w in pts[i..=end].windows(2) {
                best = best.min(segment_distance(c, w[0], w[1]));
            }
        }
        i = end;
    }
    best
}

/// `t * t * (3 - 2 t)` for `t` clamped to `0..1`.
fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `a + (b - a) * t`.
fn lerp((a, b): (f64, f64), t: f64) -> f64 {
    a + (b - a) * t
}

/// The cell `(x, z)` (blocks) lies in.
pub fn cell_of(x: i64, z: i64) -> (i64, i64) {
    (x.div_euclid(CELL), z.div_euclid(CELL))
}

/// The map-level-1 river nodes a decision reads: the lists of the regions it
/// has met, kept for the decision.
struct Nodes<'a> {
    maps: &'a Maps,
    held: Vec<(RegionKey, Arc<Made>)>,
}

impl Nodes<'_> {
    fn made(&mut self, rx: i64, rz: i64) -> Arc<Made> {
        let key = RegionKey::new(1, rx, rz);
        if let Some((_, m)) = self.held.iter().find(|(k, _)| *k == key) {
            return m.clone();
        }
        let m = self.maps.made(key);
        self.held.push((key, m.clone()));
        m
    }

    /// The river node at node indices `(gx, gz)` of map level 1, if it is listed
    /// and carries water or a dry bed.
    fn get(&mut self, gx: i64, gz: i64) -> Option<RiverNode> {
        let r = REGION_NODES as i64;
        let (rx, rz) = (gx.div_euclid(r), gz.div_euclid(r));
        let made = self.made(rx, rz);
        made.water
            .get((gx - rx * r) as i16, (gz - rz * r) as i16)
            .filter(|n| n.state != wet_state::NEVER)
            .copied()
    }

    /// Where node `(gx, gz)` is, blocks.
    fn position(n: &RiverNode, gx: i64, gz: i64) -> [f64; 2] {
        let r = REGION_NODES as i64;
        let rsz = r as f64 * SPACING[1];
        [
            gx.div_euclid(r) as f64 * rsz + n.x as f64 / 256.0,
            gz.div_euclid(r) as f64 * rsz + n.z as f64 / 256.0,
        ]
    }
}

/// A candidate: a stretch with its numbers, before the expensive checks.
struct Candidate {
    canyon: Canyon,
    score: i64,
}

/// The canyons of cell `(ci, cj)`: a pure function of the seed and the cell
/// (§12.21.3).
///
/// 1. **Candidates**: every wet map-level-1 node of the cell that drains at
///    least [`A_TRUNK`] starts one, with its numbers drawn from its own hash
///    (kind, lift, steepness, floor, `half`, how many nodes the stretch runs
///    down). Its stretch is the river's line down that many nodes, and
///    everything of the canyon ([`Canyon::bounds`]) must lie inside the cell.
/// 2. **Score**: the area the river drains at the stretch's end, less a share
///    for every line that joins it from outside the lifted land ([`JOIN`]).
/// 3. **The checks**, in the order of the score, until a cell has what it
///    keeps: land at least [`COAST`] round the lifted land, and no closed
///    basin's node in it. Ranges and plateaus may hold a canyon.
/// 4. **At most two**: the best candidate that passes, kept with chance
///    `KEEP[0]`; then the best one that passes and does not overlap it, kept
///    with chance `KEEP[1]`.
pub fn plan_cell(hydro: &Hydro, ci: i64, cj: i64) -> CellPlan {
    plan_cell_with(hydro, ci, cj, A_TRUNK, &KEEP)
}

/// [`plan_cell`], every canyon with the floor `floors` gives it (§12.21.13): the
/// climate asked where its stretch has its middle.
fn plan_cell_floors(hydro: &Hydro, ci: i64, cj: i64, floors: floor::Floors) -> CellPlan {
    let mut plan = plan_cell(hydro, ci, cj);
    let maps = hydro.maps().as_ref();
    for canyon in &mut plan.canyons {
        let [x, z] = canyon.stretch[canyon.stretch.len() / 2];
        canyon.bottom = floors.of(maps.seed(), canyon.start, || {
            crate::worldgen::climate::climate(maps, x.floor() as i32, z.floor() as i32).wet
        });
    }
    plan
}

/// [`plan_cell`] with another least area and other chances: what the tests
/// tune the two from.
fn plan_cell_with(hydro: &Hydro, ci: i64, cj: i64, a_trunk: i64, keep: &[f64]) -> CellPlan {
    let maps = hydro.maps().as_ref();
    let seed = maps.seed();
    let mut candidates = candidates(hydro, ci, cj, a_trunk);
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.canyon.start.1.cmp(&b.canyon.start.1))
            .then(a.canyon.start.0.cmp(&b.canyon.start.0))
    });
    let mut canyons: Vec<Canyon> = Vec::new();
    let mut first: Option<([f64; 2], [f64; 2])> = None;
    for (k, keep) in keep.iter().enumerate() {
        let found = candidates.iter().position(|c| {
            let b = c.canyon.bounds();
            first.is_none_or(|f| !overlap(f, b)) && passes(maps, &c.canyon)
        });
        let Some(i) = found else {
            break;
        };
        let c = candidates.remove(i);
        if first.is_none() {
            first = Some(c.canyon.bounds());
        }
        if lo01(hash(seed + SALT_KEEP + k as u64, ci, cj)) < *keep {
            let mut canyon = c.canyon;
            canyon.field = field(&canyon);
            canyons.push(canyon);
        }
    }
    CellPlan {
        cell: (ci, cj),
        canyons,
    }
}

/// Every candidate of cell `(ci, cj)` (§12.21.3, step 1), in no order: the
/// stretches down a wet river that drains at least `a_trunk` where they start,
/// whose box lies inside the cell.
fn candidates(hydro: &Hydro, ci: i64, cj: i64, a_trunk: i64) -> Vec<Candidate> {
    let maps = hydro.maps().as_ref();
    let seed = maps.seed();
    let cell_lo = [(ci * CELL) as f64, (cj * CELL) as f64];
    let cell_hi = [((ci + 1) * CELL) as f64, ((cj + 1) * CELL) as f64];
    // The least any canyon keeps from the cell's edge: its lines lie this far in.
    let inner =
        HALF.0 + FRONT + wall_reach(NARROW.lift.0, NARROW.steep.1, NARROW.floor.0) + SPACING[1];
    let (qlo, qhi) = (
        [cell_lo[0] + inner, cell_lo[1] + inner],
        [cell_hi[0] - inner, cell_hi[1] - inner],
    );
    let mut near = Near::default();
    hydro.near_area_of_level(qlo, qhi, 1, &mut near);
    // The lines of the query by the node they run into and the arm they come
    // along.
    let mut lines: BTreeMap<(i64, i64, u8), Vec<[f64; 2]>> = BTreeMap::new();
    for (piece, pts) in near.pieces() {
        lines.insert(
            (piece.gx, piece.gz, piece.arm),
            pts.iter().map(|p| [p.x, p.z]).collect(),
        );
    }
    let mut nodes = Nodes {
        maps,
        held: Vec::new(),
    };
    let r = REGION_NODES as i64;
    let (rx, rz) = (ci.div_euclid(2), cj.div_euclid(2));
    let list = nodes.made(rx, rz).water.clone();
    let mut out = Vec::new();
    for n in &list.nodes {
        let (gx, gz) = (rx * r + n.ix as i64, rz * r + n.iz as i64);
        let at = Nodes::position(n, gx, gz);
        if n.state != wet_state::WET
            || n.area < a_trunk
            || at[0] < qlo[0]
            || at[0] >= qhi[0]
            || at[1] < qlo[1]
            || at[1] >= qhi[1]
        {
            continue;
        }
        if let Some(c) = candidate(seed, &mut nodes, &lines, (gx, gz), *n) {
            let (lo, hi) = c.canyon.bounds();
            if lo[0] >= cell_lo[0]
                && lo[1] >= cell_lo[1]
                && hi[0] < cell_hi[0]
                && hi[1] < cell_hi[1]
            {
                out.push(c);
            }
        }
    }
    out
}

/// Whether two rectangles overlap.
fn overlap(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> bool {
    a.0[0] <= b.1[0] && b.0[0] <= a.1[0] && a.0[1] <= b.1[1] && b.0[1] <= a.1[1]
}

/// The candidate that starts at node `(gx, gz)`, if its river runs on for the
/// whole stretch: its numbers, its stretch and its score. `P`'s lattice is made
/// only for a canyon that is kept.
fn candidate(
    seed: u64,
    nodes: &mut Nodes,
    lines: &BTreeMap<(i64, i64, u8), Vec<[f64; 2]>>,
    (gx, gz): (i64, i64),
    n0: RiverNode,
) -> Option<Candidate> {
    let h = hash(seed + SALT_KIND, gx, gz);
    let kind = if lo01(h) < WIDE_SHARE {
        Kind::Wide
    } else {
        Kind::Narrow
    };
    let range = match kind {
        Kind::Narrow => NARROW,
        Kind::Wide => WIDE,
    };
    let lift = lerp(range.lift, hi01(h));
    let h = hash(seed + SALT_SIZE, gx, gz);
    let (steep, floor) = (lerp(range.steep, lo01(h)), lerp(range.floor, hi01(h)));
    let h = hash(seed + SALT_SHAPE, gx, gz);
    let half = lerp(HALF, lo01(h));
    let count = NODES.0 + ((h >> 40) % (NODES.1 - NODES.0 + 1) as u64) as usize;
    // Down the river, node by node: the line of each edge is the line of the
    // node it runs into, along the arm it comes from.
    let mut stretch: Vec<[f64; 2]> = Vec::new();
    let mut path = vec![((gx, gz), n0)];
    let (mut at, mut n) = ((gx, gz), n0);
    for _ in 0..count {
        if n.down >= 8 || n.flags & (flag::END | flag::SEA | flag::BAD) != 0 {
            return None;
        }
        let next = (at.0 + DX[n.down as usize], at.1 + DZ[n.down as usize]);
        let m = nodes.get(next.0, next.1)?;
        if m.state != wet_state::WET {
            return None;
        }
        let line = lines.get(&(next.0, next.1, (n.down + 4) & 7))?;
        let skip = usize::from(!stretch.is_empty());
        stretch.extend_from_slice(&line[skip..]);
        path.push((next, m));
        (at, n) = (next, m);
    }
    if stretch.len() < 2 {
        return None;
    }
    let mut canyon = Canyon {
        kind,
        lift: (lift * 256.0 + 0.5).floor() as i32,
        steep,
        floor,
        half,
        start: (gx, gz),
        nodes: count,
        stretch,
        area: n.area,
        joins: 0,
        bottom: None,
        field: PField::new(0, 0, 0, 0, Vec::new()),
    };
    canyon.joins = joins(nodes, &canyon, &path);
    let score = canyon.area * JOIN / (JOIN + i64::from(canyon.joins));
    Some(Candidate { canyon, score })
}

/// How many map-level-1 lines join the stretch from outside the lifted land:
/// every arm into a node of the stretch other than the stretch's own, whose
/// main stem reaches a place where `P` is 0 (§12.21.3). The stem of the first
/// node is the river itself and does not count.
fn joins(nodes: &mut Nodes, canyon: &Canyon, path: &[((i64, i64), RiverNode)]) -> u32 {
    let reach = canyon.half + FRONT;
    let mut count = 0;
    for (k, &((gx, gz), n)) in path.iter().enumerate() {
        for d in 0..8u8 {
            let own = if k == 0 {
                d == n.main_dir
            } else {
                let (px, pz) = path[k - 1].0;
                (px, pz) == (gx + DX[d as usize], gz + DZ[d as usize])
            };
            if own {
                continue;
            }
            let mut at = (gx + DX[d as usize], gz + DZ[d as usize]);
            let Some(mut u) = nodes.get(at.0, at.1) else {
                continue;
            };
            if u.down != (d + 4) & 7 || u.state != wet_state::WET {
                continue;
            }
            // Up its main stem until it leaves the lifted land or starts.
            for _ in 0..64 {
                let p = Nodes::position(&u, at.0, at.1);
                if canyon.distance(p[0], p[1]) > reach {
                    count += 1;
                    break;
                }
                if u.main_dir >= 8 {
                    break;
                }
                let up = (
                    at.0 + DX[u.main_dir as usize],
                    at.1 + DZ[u.main_dir as usize],
                );
                match nodes.get(up.0, up.1) {
                    Some(v) => (at, u) = (up, v),
                    None => break,
                }
            }
        }
    }
    count
}

/// The checks of a candidate that need the land itself (§12.21.3): no node of
/// a closed basin or of the sea under the lifted land ([`basin_free`]), and
/// land at least [`COAST`] round it ([`on_land`]). Any landscape may hold a
/// canyon, ranges and plateaus included (the owner, 2026-12-21).
fn passes(maps: &Maps, canyon: &Canyon) -> bool {
    basin_free(maps, canyon) && on_land(maps, canyon)
}

/// `[min x, min z]` and `[max x, max z]` of the land `P` lifts, blocks.
fn lifted_rect(canyon: &Canyon) -> ([f64; 2], [f64; 2]) {
    let (lo, hi) = aabb(&canyon.stretch);
    let r = canyon.half + FRONT;
    ([lo[0] - r, lo[1] - r], [hi[0] + r, hi[1] + r])
}

/// No map-level-1 node under the lifted land is the floor or part of a closed
/// basin, or at sea: lifting a basin would move its floor and its lake.
fn basin_free(maps: &Maps, canyon: &Canyon) -> bool {
    let (plo, phi) = lifted_rect(canyon);
    let sp = SPACING[1];
    let rr = REGION_NODES as i64;
    for gz in (plo[1] / sp).floor() as i64 - 1..=(phi[1] / sp).floor() as i64 + 1 {
        for gx in (plo[0] / sp).floor() as i64 - 1..=(phi[0] / sp).floor() as i64 + 1 {
            let (rx, rz) = (gx.div_euclid(rr), gz.div_euclid(rr));
            let region = maps.region(1, rx, rz);
            let Some(n) = region.node(gx, gz) else {
                continue;
            };
            let inside = n.x >= plo[0] && n.x <= phi[0] && n.z >= plo[1] && n.z <= phi[1];
            if inside && (n.basin != 0 || n.flags & (flag::SINK | flag::SEA) != 0) {
                return false;
            }
        }
    }
    true
}

/// The land field is land, every [`CHECK_STEP`], over the lifted land and
/// [`COAST`] round it.
fn on_land(maps: &Maps, canyon: &Canyon) -> bool {
    let (plo, phi) = lifted_rect(canyon);
    let (llo, lhi) = (
        [plo[0] - COAST, plo[1] - COAST],
        [phi[0] + COAST, phi[1] + COAST],
    );
    grid(llo, lhi).all(|[x, z]| maps.land_field(x, z).0 > 0.0)
}

/// The places `CHECK_STEP` apart over `[lo, hi]`, both edges included.
fn grid(lo: [f64; 2], hi: [f64; 2]) -> impl Iterator<Item = [f64; 2]> {
    let n = |a: f64, b: f64| ((b - a) / CHECK_STEP).floor() as usize + 1;
    let (nx, nz) = (n(lo[0], hi[0]), n(lo[1], hi[1]));
    (0..=nz).flat_map(move |j| {
        (0..=nx).map(move |i| {
            [
                (lo[0] + i as f64 * CHECK_STEP).min(hi[0]),
                (lo[1] + j as f64 * CHECK_STEP).min(hi[1]),
            ]
        })
    })
}

/// `P` of a canyon on its lattice: over the stretch's box and `half + FRONT`
/// round it, the lattice points from a multiple of [`P_STEP`] on.
fn field(canyon: &Canyon) -> PField {
    let (lo, hi) = aabb(&canyon.stretch);
    let r = canyon.half + FRONT;
    let s = f64::from(P_STEP);
    let x0 = ((lo[0] - r) / s).floor() as i32 - 1;
    let z0 = ((lo[1] - r) / s).floor() as i32 - 1;
    let x1 = ((hi[0] + r) / s).floor() as i32 + 2;
    let z1 = ((hi[1] + r) / s).floor() as i32 + 2;
    let (w, h) = ((x1 - x0 + 1) as usize, (z1 - z0 + 1) as usize);
    let mut p = Vec::with_capacity(w * h);
    for j in 0..h {
        for i in 0..w {
            let c = [
                f64::from((x0 + i as i32) * P_STEP),
                f64::from((z0 + j as i32) * P_STEP),
            ];
            // Past `half + FRONT` `P` is 0 and nearer than `half` it is 1, so
            // the distance is only wanted between the two.
            let d = polyline_distance(&canyon.stretch, c, r).max(canyon.half);
            let v = smoothstep((r - d) / FRONT);
            p.push((v * 65_535.0 + 0.5).floor() as u16);
        }
    }
    PField::new(x0 * P_STEP, z0 * P_STEP, w, h, p)
}

/// The cells the maps keep before they forget the least recently asked.
/// Chosen, not derived: the view's 262 km reach about 64 cells.
const KEEP_CELLS: usize = 256;

/// The walls (part 3) the maps keep, and the floors between them. Chosen, not derived: a
/// view holds a canyon or two, and a record is 1 to 3 MB (§12.21.7) with a floor of 2 to 8
/// (§12.21.13).
const KEEP_WALLS: usize = 8;

/// What the maps of a world with canyons keep of them (§12.21.4): the cells
/// decided (part 1) and the walls made (part 3).
///
/// An accelerator behind locks (§3): a part is made outside the lock, once, by
/// the first that asks (the others wait for that one), and an answer is the
/// same whether it was kept or not.
pub struct Store {
    cells: keep::Keep<(i64, i64), CellPlan>,
    walls: keep::Keep<(i64, i64, usize), walls::Walls>,
    /// What the walls make of the winding of the rock round them; made only where
    /// the rock winds, in a world with rock layers.
    calms: keep::Keep<(i64, i64, usize), calm::Calm>,
    /// The climb every canyon's walls take: the stack of the maps' seed, made
    /// with the first record.
    climb: std::sync::OnceLock<Arc<walls::Climb>>,
    /// Which floors the canyons have.
    floors: floor::Floors,
}

impl Store {
    /// Nothing kept yet, for canyons with `floors`.
    pub(crate) fn new(floors: floor::Floors) -> Self {
        Self {
            cells: keep::Keep::new(KEEP_CELLS),
            walls: keep::Keep::new(KEEP_WALLS),
            calms: keep::Keep::new(KEEP_WALLS),
            climb: std::sync::OnceLock::new(),
            floors,
        }
    }

    /// Which floors the canyons have.
    pub(crate) fn floors(&self) -> floor::Floors {
        self.floors
    }

    /// The canyons of cell `(ci, cj)`, decided by `hydro`'s maps if they are
    /// not yet; and whether this call decided them.
    pub(crate) fn cell(
        &self,
        ci: i64,
        cj: i64,
        hydro: impl FnOnce() -> Hydro,
    ) -> (Arc<CellPlan>, bool) {
        self.cells
            .get((ci, cj), || plan_cell_floors(&hydro(), ci, cj, self.floors))
    }

    /// The canyons of cell `(ci, cj)` if they are decided.
    pub(crate) fn peek_cell(&self, ci: i64, cj: i64) -> Option<Arc<CellPlan>> {
        self.cells.peek((ci, cj))
    }

    /// The walls of canyon `k` of `plan`, made if they are not yet; and
    /// whether this call made them.
    pub(crate) fn walls(
        &self,
        plan: &CellPlan,
        k: usize,
        hydro: impl FnOnce() -> Hydro,
    ) -> (Arc<walls::Walls>, bool) {
        let (ci, cj) = plan.cell;
        self.walls.get((ci, cj, k), || {
            let hydro = hydro();
            let climb = self.climb(hydro.maps().seed());
            walls::make(&hydro, &plan.canyons[k], climb)
        })
    }

    /// The climb the walls take: the stack of the maps' seed `seed` (the
    /// rock's, §12.15), whether or not the maps climb with it.
    pub(crate) fn climb(&self, seed: u64) -> Arc<walls::Climb> {
        self.climb
            .get_or_init(|| {
                Arc::new(walls::Climb::new(crate::worldgen::map::rock::Stack::new(
                    seed, false,
                )))
            })
            .clone()
    }

    /// The walls of canyon `k` of cell `(ci, cj)` if they are made.
    pub(crate) fn peek_walls(&self, ci: i64, cj: i64, k: usize) -> Option<Arc<walls::Walls>> {
        self.walls.peek((ci, cj, k))
    }

    /// What the walls of canyon `k` of `plan` make of the winding round them, made
    /// if it is not yet from the walls that `walls` gives; and whether this call made
    /// it.
    pub(crate) fn calm(
        &self,
        plan: &CellPlan,
        k: usize,
        maps: &Maps,
        walls: impl FnOnce() -> Arc<walls::Walls>,
    ) -> (Arc<calm::Calm>, bool) {
        let (ci, cj) = plan.cell;
        self.calms
            .get((ci, cj, k), || calm::Calm::new(maps, walls()))
    }

    /// Whether that is made for canyon `k` of cell `(ci, cj)`.
    pub(crate) fn has_calm(&self, ci: i64, cj: i64, k: usize) -> bool {
        self.calms.peek((ci, cj, k)).is_some()
    }
}

/// The cells of [`CELL`] blocks that `[min, max]` (blocks, inclusive) meets.
pub fn cells_meeting(min: [i32; 2], max: [i32; 2]) -> impl Iterator<Item = (i64, i64)> {
    let (c0, d0) = cell_of(i64::from(min[0]), i64::from(min[1]));
    let (c1, d1) = cell_of(i64::from(max[0]), i64::from(max[1]));
    (d0..=d1).flat_map(move |cj| (c0..=c1).map(move |ci| (ci, cj)))
}

/// Whether the lifted land of `canyon` (where `P` is kept) meets `[min, max]`.
pub fn lifts(canyon: &Canyon, min: [i32; 2], max: [i32; 2]) -> bool {
    let (lo, hi) = canyon.lifted_area();
    lo[0] <= max[0] && min[0] <= hi[0] && lo[1] <= max[1] && min[1] <= hi[1]
}
