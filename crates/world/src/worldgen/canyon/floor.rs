//! **The floor of a giant canyon** (`docs/PHASE3_ARCHITECTURE.md` §12.21.13): what
//! lies between its walls. Without it that is the valley the river had, the plain's
//! grass from wall to wall.
//!
//! **Three floors** ([`FloorKind`]), one to a canyon, drawn from the seed with the
//! climate's wetness weighing in:
//!
//! - a **river** from wall to wall: the land between the walls is cut into a bed
//!   under still water, with bars of sand inside its bends;
//! - a **green** floor: the river as it was, a lush strip along it, red sand
//!   towards the walls;
//! - a **dry** one: red sand, and gravel where water ran.
//!
//! On all three, fallen rock slopes up against the walls.
//!
//! **Another ground for the walls' rule to start from, and nothing more.** The rule
//! of §12.21.2 takes a column's ground without canyons, `g`. The floor hands it its
//! own in the tube round the trunk ([`Floor::under`]), so the walls, the side
//! canyons and the lifted land are what they were.
//!
//! **One record, four nodes a column.** The floor is worked out once, on a lattice
//! ([`Node`]), by the worker that makes the walls. A column mixes the four nodes
//! round it in whole numbers and asks no noise and no line, so a tile, a coarse
//! cell, a far quad's samples and a lone column have one answer.
//!
//! **The water stands in pools** ([`Pool`]), one below the other: still water, as a
//! lake's. Where one runs over into the next the bed rises to a block under the
//! surface from wall to wall, which is the way across for who has no boat.
//!
//! Floats with `+ - * /`, `sqrt` and `floor` only (Rule 1). Every number is chosen,
//! not derived, and those that decide the look are PROVISIONAL.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::lift::{Course, Lifts};
use super::walls::LIST;
use super::{lerp, smoothstep, Canyon, Kind};
use crate::worldgen::map::gradient::{clamp01, gradient_noise};
use crate::worldgen::map::hashing::{hash, hi01, lo01};
use crate::worldgen::salts;
use crate::worldgen::Cover;

/// What the floor of a canyon is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloorKind {
    /// Water from wall to wall.
    River,
    /// A river with a lush strip along it.
    Green,
    /// Red sand and gravel.
    Dry,
}

/// Which floors the canyons of a world have: the switch of §12.21.13.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Floors {
    /// The valley the river had, as in the game.
    #[default]
    Valley,
    /// Each canyon its own, drawn from the seed and the climate.
    Drawn,
    /// One kind for every canyon: what the kinds are compared by.
    All(FloorKind),
}

impl Floors {
    /// The floor of the canyon that starts at node `start`, where the climate's
    /// wetness is `wet` (0 to 1000).
    pub(crate) fn of(
        self,
        seed: u64,
        start: (i64, i64),
        wet: impl FnOnce() -> i32,
    ) -> Option<FloorKind> {
        match self {
            Floors::Valley => None,
            Floors::All(kind) => Some(kind),
            Floors::Drawn => Some(draw(seed, start, wet())),
        }
    }
}

/// The chance of a river from wall to wall where it is driest and where it is
/// wettest, and the wetness (of 1000) either end stands for. PROVISIONAL: about half
/// of all canyons, and nearly every one in wet country.
const RIVER_CHANCE: (f64, f64) = (0.1, 0.95);
const RIVER_WET: (f64, f64) = (150.0, 900.0);

/// The wetness from which a floor without such a river is never dry, and up to
/// which it is never green. PROVISIONAL.
const GREEN_WET: (f64, f64) = (150.0, 550.0);

/// The floor drawn for the canyon that starts at `start`.
pub(super) fn draw(seed: u64, start: (i64, i64), wet: i32) -> FloorKind {
    let between = |(a, b): (f64, f64)| clamp01((f64::from(wet) - a) / (b - a));
    let h = hash(seed + salts::FLOOR_KIND, start.0, start.1);
    if lo01(h) < lerp(RIVER_CHANCE, between(RIVER_WET)) {
        FloorKind::River
    } else if hi01(h) < between(GREEN_WET) {
        FloorKind::Green
    } else {
        FloorKind::Dry
    }
}

/// The numbers of a floor by the canyon's kind.
struct Shape {
    /// Blocks between two nodes.
    step: i32,
    /// How deep the river is in its middle, blocks.
    depth: f64,
    /// How deep it still is at the foot of the wall outside a bend, and how far a
    /// bar stands over it inside a sharp one, blocks.
    at_wall: f64,
    bar: f64,
    /// How far the land beside the river's own bed goes over into the valley's,
    /// blocks.
    blend: f64,
    /// How far beyond the floor's edge the record reaches, blocks.
    beyond: f64,
    /// The most fallen rock stands at the wall's foot, as a share of the wall's
    /// height.
    fall: f64,
    /// How wide a fan of fallen rock is along the wall, blocks.
    fan: f64,
    /// How many blocks along the bed takes to fall a block away from a lip.
    shoal: i32,
}

impl Shape {
    fn of(canyon: &Canyon) -> Shape {
        match canyon.kind {
            Kind::Narrow => Shape {
                step: 4,
                depth: 5.0,
                at_wall: 2.0,
                bar: 2.5,
                blend: 10.0,
                beyond: 12.0,
                fall: 0.10,
                fan: 34.0,
                shoal: 5,
            },
            Kind::Wide => Shape {
                step: 8,
                depth: 8.0,
                at_wall: 2.5,
                bar: 3.5,
                blend: 40.0,
                beyond: 32.0,
                fall: 0.14,
                fan: 110.0,
                shoal: 9,
            },
        }
    }
}

/// How steep fallen rock lies, blocks a block: some 36 degrees, so a player walks
/// up it a block at a time.
const SCREE: f64 = 0.72;

/// The shares of the lift between which the floor opens up from the river's own
/// channel to the whole width: at both ends of a canyon it narrows down to the
/// river that runs in and out.
const OPEN: (f64, f64) = (0.2, 0.5);

/// How far the deep line of the river lies aside at most, as a share of its half
/// width.
const ASIDE: f64 = 0.45;

/// How far a pool may lie under the river's own level, blocks: a reach that falls
/// faster keeps its own river. With the depth it is what the ground can be lowered
/// by ([`DEEPEST`]).
const UNDER_RIVER: f64 = 8.0;

/// How far to either side of a lip the bed stays a block under the water, half
/// blocks: a ford as wide as one can wade along without stepping off it.
const FORD: i32 = 6;

/// The most one pool lies over the next, blocks, where the river falls slowly.
const STEP_DOWN: i32 = 5;

/// How deep the bed is cut under the river's level at most, blocks: the deepest
/// river, a pool as far under the river as it may lie, the next lower one where the
/// two meet between two nodes, and two for the bed's own waves and the rounding.
pub(crate) const DEEPEST: i32 = 8 + UNDER_RIVER as i32 + STEP_DOWN + 2;

/// One node of the lattice.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Node {
    /// How far up the canyon it lies from where the water leaves it, half blocks,
    /// along the floor.
    along: u16,
    /// The river's bed, or the bar's ground, against the water's level, 1/16 block.
    bed: i16,
    /// How far fallen rock raises the ground, 1/16 block; none at 0 or less.
    scree: i16,
    /// How lush it is (a river's bars, a green floor), or how much gravel (a dry
    /// one): there where it is above 0.
    growth: i8,
    /// The share of the canyon's own floor against the valley's, 0 to 255: of the
    /// ground for a river, of what it wears on every floor.
    own: u8,
}

/// A pool of the river: from its lip on, up to the lip of the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pool {
    /// Where its lip is, half blocks up the canyon.
    lip: i32,
    /// Its highest block of water, blocks above the sea.
    level: i32,
}

/// The floor of one canyon, on the lattice.
#[derive(Clone, Debug, PartialEq)]
pub struct Floor {
    pub kind: FloorKind,
    step: i32,
    shoal: i32,
    /// The cells of [`LIST`] blocks, laid out as the walls' lists; per cell where its
    /// nodes start in `nodes`, [`NO_CELL`] for none.
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    at: Vec<u32>,
    /// Per cell with nodes, the highest pool that stands in it.
    high: Vec<i32>,
    /// The nodes of a cell, its edges on both sides, row by row.
    nodes: Vec<Node>,
    /// The pools up the canyon; empty for a floor without them.
    pools: Vec<Pool>,
}

/// A cell the floor does not reach.
const NO_CELL: u32 = u32::MAX;

/// The land under a canyon's walls at one column, for the walls' rule to start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Under {
    /// The ground, 1/256 block above the sea.
    pub ground: i32,
    /// What it wears.
    pub cover: Cover,
    /// The highest block of the canyon's own water, blocks above the sea, where the
    /// canyon decides the water: the river's own is then not drawn.
    pub level: Option<i32>,
}

impl Under {
    /// The valley's own ground.
    pub fn valley(g: i32) -> Under {
        Under {
            ground: g,
            cover: Cover::Land,
            level: None,
        }
    }
}

/// The four nodes round a column, mixed.
struct Mixed {
    along: i32,
    /// 1/256 block.
    bed: i32,
    scree: i32,
    growth: i32,
    own: i32,
}

#[cfg(test)]
thread_local! {
    /// How many columns this thread read a floor for: at most one a column.
    pub(crate) static READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Floor {
    /// Bytes the record holds.
    pub fn bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<Node>() + (self.at.len() + self.high.len()) * 4
    }

    /// Its pools from where the water leaves the canyon up: how far up each begins,
    /// half blocks, and its highest block of water, blocks above the sea.
    pub fn pools(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.pools.iter().map(|p| (p.lip, p.level))
    }

    fn mixed(&self, x: i32, z: i32) -> Option<Mixed> {
        let (dx, dz) = (x - self.x0, z - self.z0);
        let (ci, cj) = (dx.div_euclid(LIST), dz.div_euclid(LIST));
        if ci < 0 || cj < 0 || ci as usize >= self.w || cj as usize >= self.h {
            return None;
        }
        let at = self.at[cj as usize * self.w + ci as usize];
        if at == NO_CELL {
            return None;
        }
        #[cfg(test)]
        READS.with(|c| c.set(c.get() + 1));
        let s = self.step;
        let (lx, lz) = (dx.rem_euclid(LIST), dz.rem_euclid(LIST));
        let (u, v) = (lx % s, lz % s);
        let row = (LIST / s + 1) as usize;
        let k = at as usize + (lz / s) as usize * row + (lx / s) as usize;
        let n = [k, k + 1, k + row, k + row + 1].map(|k| self.nodes[k]);
        let share = [(s - u) * (s - v), u * (s - v), (s - u) * v, u * v];
        let mix = |f: fn(&Node) -> i32| -> i32 {
            n.iter().zip(share).map(|(n, w)| f(n) * w).sum::<i32>()
        };
        let all = s * s;
        Some(Mixed {
            along: mix(|n| i32::from(n.along)) / all,
            bed: (mix(|n| i32::from(n.bed)) * 16).div_euclid(all),
            scree: (mix(|n| i32::from(n.scree)) * 16).div_euclid(all),
            growth: mix(|n| i32::from(n.growth)).div_euclid(all),
            own: mix(|n| i32::from(n.own)) / all,
        })
    }

    /// The pool at `along`, and the least its bed may lie against its level there,
    /// 1/256 block: a block under it at a lip, and deeper away from one.
    fn pool(&self, along: i32) -> (i32, i32) {
        let k = self
            .pools
            .partition_point(|p| p.lip <= along)
            .saturating_sub(1);
        let here = self.pools[k];
        let away = |half_blocks: i32| -256 - (half_blocks - FORD).max(0) * 128 / self.shoal;
        let mut least = i32::MIN;
        if k > 0 {
            least = away(along - here.lip);
        }
        if let Some(next) = self.pools.get(k + 1) {
            let (down, rise) = (next.lip - along, next.level - here.level);
            // Up to the lip of the next pool a block a block, so that one can walk
            // from the one to the other; and shallow before a low lip, deep under a
            // higher fall.
            least = least.max(rise * 256 - 256 - down * 128);
            if rise <= 2 {
                least = least.max(away(down));
            }
        }
        (here.level, least)
    }

    /// **The land under the walls at column `(x, z)`**, whose valley's ground is
    /// `g` (1/256 block): the one place a canyon's floor is decided.
    pub(crate) fn under(&self, g: i32, x: i32, z: i32) -> Under {
        let mut out = Under::valley(g);
        let Some(n) = self.mixed(x, z) else {
            return out;
        };
        let mine = n.own >= 128;
        match self.kind {
            FloorKind::River if n.own > 0 && !self.pools.is_empty() => {
                let (level, least) = self.pool(n.along);
                // Gravel stands out of the water here and there on a lip.
                let least = least.saturating_add(n.growth.max(0) * 3);
                let shoal = least > n.bed;
                let bed = n.bed.max(least);
                let own = i64::from(level * 256 + bed);
                out.ground = (i64::from(g)
                    + ((own - i64::from(g)) * i64::from(n.own)).div_euclid(255))
                    as i32;
                out.level = Some(level);
                let over = out.ground - level * 256;
                if mine {
                    out.cover = match over {
                        _ if shoal => Cover::Gravel,
                        o if o < -5 * 256 => Cover::Gravel,
                        o if o < 5 * 64 => Cover::Sand,
                        _ if n.growth > 0 => Cover::Lush,
                        _ => Cover::RedSand,
                    };
                }
            }
            FloorKind::River => {}
            FloorKind::Green if mine => {
                out.cover = match n.growth {
                    v if v > 112 => Cover::Gravel,
                    v if v > 0 => Cover::Lush,
                    _ => Cover::RedSand,
                };
            }
            FloorKind::Dry if mine => {
                out.cover = if n.growth > 0 {
                    Cover::Gravel
                } else {
                    Cover::RedSand
                };
            }
            _ => {}
        }
        if n.scree > 0 {
            out.ground = out.ground.saturating_add(n.scree);
            if n.scree >= 128 {
                out.cover = Cover::Rubble;
            }
        }
        out
    }

    /// The highest pool that stands in `[min, max]` (blocks, inclusive), blocks
    /// above the sea.
    pub(crate) fn highest_water(&self, min: [i32; 2], max: [i32; 2]) -> Option<i32> {
        let row = (LIST / self.step + 1) as usize;
        let cells = |lo: i32, hi: i32, o: i32, n: usize| {
            let a = (lo - o).div_euclid(LIST).max(0);
            let b = (hi - o).div_euclid(LIST).min(n as i32 - 1);
            a..=b
        };
        cells(min[1], max[1], self.z0, self.h)
            .flat_map(|j| cells(min[0], max[0], self.x0, self.w).map(move |i| (i, j)))
            .map(|(i, j)| self.at[j as usize * self.w + i as usize])
            .filter(|at| *at != NO_CELL)
            .map(|at| self.high[at as usize / (row * row)])
            .max()
            .filter(|high| *high > i32::MIN)
    }
}

/// A segment of a line, from upstream down.
#[derive(Clone, Copy, Debug)]
struct Seg {
    a: [f64; 2],
    d: [f64; 2],
    /// `1 / |d|²`, 0 for a segment of no length.
    inv: f64,
    /// At its two ends: the river's level (blocks), the floor's half width, the
    /// channel's, and how far aside its deep line lies.
    level: [f64; 2],
    floor: [f64; 2],
    channel: [f64; 2],
    aside: [f64; 2],
}

/// What a segment gives at a place.
#[derive(Clone, Copy, Debug, Default)]
struct Place {
    /// The distance to it, and on which side of it the place lies: 1 where a line
    /// that turns that way turns towards it.
    d: f64,
    side: f64,
    level: f64,
    floor: f64,
    channel: f64,
    aside: f64,
}

impl Seg {
    fn new(p: [f64; 2], q: [f64; 2]) -> Seg {
        let d = [q[0] - p[0], q[1] - p[1]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        Seg {
            a: p,
            d,
            inv: if l2 > 0.0 { 1.0 / l2 } else { 0.0 },
            level: [0.0; 2],
            floor: [0.0; 2],
            channel: [0.0; 2],
            aside: [0.0; 2],
        }
    }

    /// The square of the distance to `c`, and how far along the nearest point is.
    fn gap2(&self, c: [f64; 2]) -> (f64, f64) {
        let e = [c[0] - self.a[0], c[1] - self.a[1]];
        let t = ((e[0] * self.d[0] + e[1] * self.d[1]) * self.inv).clamp(0.0, 1.0);
        let g = [e[0] - self.d[0] * t, e[1] - self.d[1] * t];
        (g[0] * g[0] + g[1] * g[1], t)
    }

    fn place(&self, c: [f64; 2], d2: f64, t: f64) -> Place {
        let at = |v: [f64; 2]| v[0] + (v[1] - v[0]) * t;
        let cross = self.d[0] * (c[1] - self.a[1]) - self.d[1] * (c[0] - self.a[0]);
        Place {
            d: d2.sqrt(),
            side: if cross < 0.0 { -1.0 } else { 1.0 },
            level: at(self.level),
            floor: at(self.floor),
            channel: at(self.channel),
            aside: at(self.aside),
        }
    }
}

/// The nearest of `segs` (by index in `all`) to `c`: the first of equally near
/// ones.
fn nearest(all: &[Seg], segs: &[u32], c: [f64; 2]) -> Option<Place> {
    let mut best: Option<(f64, f64, u32)> = None;
    for &i in segs {
        let (d2, t) = all[i as usize].gap2(c);
        if best.is_none_or(|(b, _, _)| d2 < b) {
            best = Some((d2, t, i));
        }
    }
    best.map(|(d2, t, i)| all[i as usize].place(c, d2, t))
}

/// The segments of `all` that can be the nearest to a place within `r` of `c`.
fn close(all: &[Seg], c: [f64; 2], r: f64) -> Vec<u32> {
    let gaps: Vec<f64> = all.iter().map(|s| s.gap2(c).0.sqrt()).collect();
    let least = gaps.iter().copied().fold(f64::MAX, f64::min);
    (0..all.len() as u32)
        .filter(|&i| gaps[i as usize] <= least + 2.0 * r)
        .collect()
}

/// Where a walk of `far` blocks along the courses from point `k` of course `i`
/// ends, down the river or up it: the end of the last line where they run out.
fn walk(
    courses: &[Course],
    next: &[Option<(usize, usize)>],
    (mut i, mut k): (usize, usize),
    far: f64,
    down: bool,
) -> [f64; 2] {
    let mut left = far;
    let mut p = &courses[i].pts[k];
    // (A line runs into another, never round: the count is a guard only.)
    for _ in 0..4096 {
        let more = if down {
            k + 1 < courses[i].pts.len()
        } else {
            k > 0
        };
        if more {
            k = if down { k + 1 } else { k - 1 };
        } else {
            let Some((j, m)) = next[i] else {
                break;
            };
            (i, k) = (j, m);
        }
        let q = &courses[i].pts[k];
        let d = ((q.x - p.x) * (q.x - p.x) + (q.z - p.z) * (q.z - p.z)).sqrt();
        if d >= left {
            let t = left / d;
            return [p.x + (q.x - p.x) * t, p.z + (q.z - p.z) * t];
        }
        left -= d;
        p = q;
    }
    [p.x, p.z]
}

/// The trunk's segments, with how far aside the river's deep line lies at every
/// point: to the outside of the bend there, and a little by noise.
fn trunk(seed: u64, courses: &[Course], down: &[Option<(usize, usize)>]) -> Vec<Seg> {
    // The course each comes from: of several, the widest.
    let mut up: Vec<Option<(usize, usize)>> = vec![None; courses.len()];
    for (i, c) in courses.iter().enumerate().filter(|(_, c)| c.trunk) {
        let Some((j, _)) = down[i] else {
            continue;
        };
        let wide = |i: usize| *courses[i].hw.last().expect("a point");
        if up[j].is_none_or(|(k, _)| wide(i) > wide(k)) {
            up[j] = Some((i, c.pts.len() - 1));
        }
    }
    let aside = |i: usize, k: usize| {
        let p = &courses[i].pts[k];
        let span = (1.2 * p.f).max(40.0);
        let (a, b) = (
            walk(courses, &up, (i, k), span, false),
            walk(courses, down, (i, k), span, true),
        );
        let (m, n) = ([p.x - a[0], p.z - a[1]], [b[0] - p.x, b[1] - p.z]);
        let l = ((m[0] * m[0] + m[1] * m[1]) * (n[0] * n[0] + n[1] * n[1])).sqrt();
        let turn = if l > 0.0 {
            (m[0] * n[1] - m[1] * n[0]) / l
        } else {
            0.0
        };
        let wave = (5.0 * p.f).max(120.0);
        let own = gradient_noise(seed + salts::FLOOR_BEND, p.x / wave, p.z / wave);
        (0.5 * own - 0.9 * turn).clamp(-ASIDE, ASIDE)
    };
    let mut out = Vec::new();
    for (i, c) in courses.iter().enumerate().filter(|(_, c)| c.trunk) {
        let aside: Vec<f64> = (0..c.pts.len()).map(|k| aside(i, k)).collect();
        for k in 0..c.pts.len().max(2) - 1 {
            let q = (k + 1).min(c.pts.len() - 1);
            let (a, b) = (&c.pts[k], &c.pts[q]);
            out.push(Seg {
                level: [a.l / 256.0, b.l / 256.0],
                floor: [a.f, b.f],
                channel: [c.hw[k], c.hw[q]],
                aside: [aside[k], aside[q]],
                ..Seg::new([a.x, a.z], [b.x, b.z])
            });
        }
    }
    out
}

/// The segments of the other lines that cut the lifted land: where they come in no
/// rock lies.
fn sides(canyon: &Canyon, courses: &[Course], lifts: &Lifts) -> Vec<Seg> {
    let full = i64::from(canyon.lift);
    let cuts = |(c, u): &(&Course, &Vec<i64>)| !c.trunk && u.iter().any(|u| *u < full);
    let mut out = Vec::new();
    for (c, _) in courses.iter().zip(&lifts.u).filter(cuts) {
        for w in c.pts.windows(2) {
            out.push(Seg {
                floor: [w[0].f, w[1].f],
                ..Seg::new([w[0].x, w[0].z], [w[1].x, w[1].z])
            });
        }
    }
    out
}

/// The lattice while the floor is made: every node of the cells the tube round the
/// trunk meets once, each cell's own from its low corner on.
struct Lattice {
    step: i32,
    /// Nodes a side of a cell.
    per: usize,
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    /// Per cell, one more each way than the record has, its place in `cells`.
    slot: Vec<u32>,
    cells: Vec<(usize, usize)>,
    /// Per node, what the trunk gives there.
    place: Vec<Place>,
}

impl Lattice {
    /// The node `(i, j)` of the lattice, counted from the record's corner.
    fn node(&self, i: i64, j: i64) -> Option<usize> {
        let per = self.per as i64;
        let (ci, cj) = (i.div_euclid(per), j.div_euclid(per));
        if ci < 0 || cj < 0 || ci > self.w as i64 || cj > self.h as i64 {
            return None;
        }
        let slot = self.slot[cj as usize * (self.w + 1) + ci as usize];
        (slot != NO_CELL).then(|| {
            slot as usize * self.per * self.per
                + (j.rem_euclid(per) * per + i.rem_euclid(per)) as usize
        })
    }

    /// Where node `n` is, on the lattice.
    fn at(&self, n: usize) -> (i64, i64) {
        let (cell, k) = (n / (self.per * self.per), n % (self.per * self.per));
        let (ci, cj) = self.cells[cell];
        (
            (ci * self.per + k % self.per) as i64,
            (cj * self.per + k / self.per) as i64,
        )
    }

    fn block(&self, (i, j): (i64, i64)) -> [i32; 2] {
        [
            self.x0 + i as i32 * self.step,
            self.z0 + j as i32 * self.step,
        ]
    }

    /// The node nearest to `p`.
    fn near(&self, p: [f64; 2]) -> Option<usize> {
        let s = f64::from(self.step);
        let at = |v: f64, o: i32| ((v - f64::from(o)) / s + 0.5).floor() as i64;
        self.node(at(p[0], self.x0), at(p[1], self.z0))
    }

    /// Spreads `far` from the nodes it holds to every node `open` lets it into,
    /// the shortest way over the lattice, half blocks.
    fn spread(&self, far: &mut [u32], open: impl Fn(usize) -> bool) {
        let mut heap: BinaryHeap<Reverse<(u32, u32)>> = far
            .iter()
            .enumerate()
            .filter(|(_, f)| **f != u32::MAX)
            .map(|(n, f)| Reverse((*f, n as u32)))
            .collect();
        // Half blocks: 2 a block, and 2.83 along a diagonal.
        let (straight, across) = (2 * self.step as u32, (self.step as u32 * 181) / 64);
        while let Some(Reverse((f, n))) = heap.pop() {
            if f > far[n as usize] {
                continue;
            }
            let (i, j) = self.at(n as usize);
            for (di, dj) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let Some(m) = self.node(i + di, j + dj) else {
                    continue;
                };
                let next = f + if di != 0 && dj != 0 { across } else { straight };
                if next < far[m] && open(m) {
                    far[m] = next;
                    heap.push(Reverse((next, m as u32)));
                }
            }
        }
    }
}

/// The lattice over the cells within `reach` of the trunk's floor. `None` where the
/// trunk has none in the lifted land.
fn lattice(canyon: &Canyon, shape: &Shape, trunk: &[Seg]) -> Option<Lattice> {
    let (lo, hi) = canyon.lifted_area();
    let (x0, z0) = (lo[0].div_euclid(LIST) * LIST, lo[1].div_euclid(LIST) * LIST);
    let (w, h) = (
        ((hi[0] - x0).div_euclid(LIST) + 1) as usize,
        ((hi[1] - z0).div_euclid(LIST) + 1) as usize,
    );
    let list = f64::from(LIST);
    // From a cell's middle to its corner.
    let half = list * 0.5 * std::f64::consts::SQRT_2;
    let mut mark = vec![false; w * h];
    for s in trunk {
        let r = s.floor[0].max(s.floor[1]) + shape.beyond + half;
        let ends = |k: usize| {
            let (a, b) = (s.a[k], s.a[k] + s.d[k]);
            (a.min(b) - r, a.max(b) + r)
        };
        let cells = |(a, b): (f64, f64), o: i32, n: usize| {
            let c = |v: f64| ((v - f64::from(o)) / list).floor() as i64;
            c(a).max(0)..=c(b).min(n as i64 - 1)
        };
        for j in cells(ends(1), z0, h) {
            for i in cells(ends(0), x0, w) {
                let at = j as usize * w + i as usize;
                if mark[at] {
                    continue;
                }
                let c = [
                    f64::from(x0) + (i as f64 + 0.5) * list,
                    f64::from(z0) + (j as f64 + 0.5) * list,
                ];
                mark[at] = s.gap2(c).0 < r * r;
            }
        }
    }
    if !mark.contains(&true) {
        return None;
    }
    // Each cell's far edges are its neighbours' near ones: those are made too.
    let mut slot = vec![NO_CELL; (w + 1) * (h + 1)];
    let mut cells = Vec::new();
    for j in 0..=h {
        for i in 0..=w {
            let of = |i: usize, j: usize| i < w && j < h && mark[j * w + i];
            let wanted = of(i, j)
                || (i > 0 && of(i - 1, j))
                || (j > 0 && of(i, j - 1))
                || (i > 0 && j > 0 && of(i - 1, j - 1));
            if wanted {
                slot[j * (w + 1) + i] = cells.len() as u32;
                cells.push((i, j));
            }
        }
    }
    let per = (LIST / shape.step) as usize;
    let mut out = Lattice {
        step: shape.step,
        per,
        x0,
        z0,
        w,
        h,
        slot,
        cells,
        place: Vec::new(),
    };
    out.place.reserve(out.cells.len() * per * per);
    for c in 0..out.cells.len() {
        let (i, j) = out.cells[c];
        let middle = [
            f64::from(x0) + (i as f64 + 0.5) * list,
            f64::from(z0) + (j as f64 + 0.5) * list,
        ];
        let segs = close(trunk, middle, half);
        for k in 0..per * per {
            let [x, z] = out.block(out.at(c * per * per + k));
            let place = nearest(trunk, &segs, [f64::from(x), f64::from(z)]);
            out.place.push(place.expect("a trunk"));
        }
    }
    Some(out)
}

/// The pools of a river from wall to wall, by the trunk's points `river` as `(how
/// far up, half blocks; the river's level, blocks)`: each stands at the river's own
/// level where it runs over, so never above it anywhere, and is at least `long`
/// half blocks long unless the river falls [`STEP_DOWN`] sooner.
fn pools(mut river: Vec<(u32, f64)>, long: u32) -> Vec<Pool> {
    river.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
    // From the top down: the lowest the river is from here up.
    let mut low = f64::MAX;
    for p in &mut river {
        low = low.min(p.1);
        p.1 = low;
    }
    let mut out: Vec<Pool> = Vec::new();
    for &(lip, level) in river.iter().rev() {
        let (lip, level) = (lip as i32, level.floor() as i32);
        let Some(last) = out.last() else {
            out.push(Pool { lip: 0, level });
            continue;
        };
        let rise = level - last.level;
        if rise > 0 && (lip - last.lip >= long as i32 || rise >= STEP_DOWN) {
            out.push(Pool { lip, level });
        }
    }
    // A river that never falls has no lip, so no way across: one in its middle.
    if let ([only], Some(&(far, _))) = (&out[..], river.first()) {
        let only = *only;
        out.push(Pool {
            lip: far as i32 / 2,
            level: only.level,
        });
    }
    out
}

/// The floor of `canyon` by its lines and their lift.
pub(crate) fn make(
    seed: u64,
    canyon: &Canyon,
    kind: FloorKind,
    courses: &[Course],
    lifts: &Lifts,
) -> Option<Floor> {
    let shape = Shape::of(canyon);
    let trunk = trunk(seed, courses, &lifts.down);
    let lat = lattice(canyon, &shape, &trunk)?;
    let sides = sides(canyon, courses, lifts);
    let share = |x: i32, z: i32| f64::from(canyon.lift_at(x, z)) / f64::from(canyon.lift);

    // How far up the canyon every node lies: from where the river is lowest, over
    // the floor and never through the rock between two bends; the nodes in the wall
    // take their neighbour's.
    let mut up = vec![u32::MAX; lat.place.len()];
    let mut river = Vec::new();
    let mut pool = Vec::new();
    if kind == FloorKind::River {
        let points = || {
            courses
                .iter()
                .filter(|c| c.trunk)
                .flat_map(|c| c.pts.iter())
                .filter(|p| canyon.lift_at(p.x.floor() as i32, p.z.floor() as i32) > 0)
        };
        let outlet = points().min_by(|a, b| a.l.total_cmp(&b.l))?;
        let on_floor = |n: usize| lat.place[n].d <= lat.place[n].floor + f64::from(shape.step);
        for n in 0..up.len() {
            let [x, z] = lat.block(lat.at(n));
            let d = [f64::from(x) - outlet.x, f64::from(z) - outlet.z];
            let d = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if d <= outlet.f && on_floor(n) {
                up[n] = (2.0 * d).floor() as u32;
            }
        }
        lat.spread(&mut up, on_floor);
        for p in points() {
            let far = lat.near([p.x, p.z]).map_or(u32::MAX, |n| up[n]);
            if far != u32::MAX {
                river.push((far, p.l / 256.0));
            }
        }
        lat.spread(&mut up, |n| !on_floor(n));
        if river.is_empty() {
            return None;
        }
        let long = 2.0 * (1.6 * canyon.floor).clamp(110.0, 700.0);
        pool = pools(river, long as u32);
    }

    let mut floor = Floor {
        kind,
        step: shape.step,
        shoal: shape.shoal,
        x0: lat.x0,
        z0: lat.z0,
        w: lat.w,
        h: lat.h,
        at: vec![NO_CELL; lat.w * lat.h],
        high: Vec::new(),
        nodes: Vec::new(),
        pools: pool,
    };
    let row = lat.per + 1;
    let half = f64::from(LIST) * 0.5 * std::f64::consts::SQRT_2;
    for &(ci, cj) in &lat.cells {
        let inside = |i: usize, j: usize| {
            i < lat.w + 1 && j < lat.h + 1 && lat.slot[j * (lat.w + 1) + i] != NO_CELL
        };
        // (A cell made for its neighbour's edge alone has no far edges.)
        if ci >= lat.w
            || cj >= lat.h
            || !inside(ci + 1, cj)
            || !inside(ci, cj + 1)
            || !inside(ci + 1, cj + 1)
        {
            continue;
        }
        let middle = [
            f64::from(lat.x0) + (ci as f64 + 0.5) * f64::from(LIST),
            f64::from(lat.z0) + (cj as f64 + 0.5) * f64::from(LIST),
        ];
        let near_sides = close(&sides, middle, half);
        let mut nodes = Vec::with_capacity(row * row);
        for j in 0..row {
            for i in 0..row {
                let at = ((ci * lat.per + i) as i64, (cj * lat.per + j) as i64);
                let n = lat.node(at.0, at.1).expect("a node of the cell");
                let [x, z] = lat.block(at);
                let c = [f64::from(x), f64::from(z)];
                let side = nearest(&sides, &near_sides, c);
                let spot = Spot {
                    c,
                    lifted: share(x, z),
                    height: f64::from(canyon.lift_at(x, z)) / 256.0,
                    line: lat.place[n],
                    side: side.map_or(f64::MAX, |s| s.d - s.floor),
                    far: up[n],
                };
                let mut node = node(seed, &shape, kind, &spot);
                if kind == FloorKind::River && node.own > 0 {
                    // Where the river falls faster than its pools it keeps its own.
                    let under = spot.line.level - f64::from(floor.pool(i32::from(node.along)).0);
                    let keep = clamp01((UNDER_RIVER - under) / 3.0);
                    node.own = (f64::from(node.own) * keep).floor() as u8;
                }
                nodes.push(node);
            }
        }
        if nodes.iter().all(|n| n.own == 0 && n.scree <= 0) {
            continue;
        }
        let high = nodes
            .iter()
            .filter(|n| kind == FloorKind::River && n.own > 0)
            .map(|n| floor.pool(i32::from(n.along)).0)
            .max();
        floor.at[cj * lat.w + ci] = floor.nodes.len() as u32;
        floor.high.push(high.unwrap_or(i32::MIN));
        floor.nodes.extend(nodes);
    }
    Some(floor)
}

/// What a node is made from.
struct Spot {
    /// Where it is, blocks.
    c: [f64; 2],
    /// The share of the canyon's lift there, and how far that is, blocks.
    lifted: f64,
    height: f64,
    /// The trunk there, and how far beyond a side river's floor it lies.
    line: Place,
    side: f64,
    /// How far up the canyon, half blocks; `u32::MAX` where no water of the
    /// canyon's comes.
    far: u32,
}

/// One node of a floor of `kind`.
fn node(seed: u64, shape: &Shape, kind: FloorKind, spot: &Spot) -> Node {
    let noise =
        |salt: u64, wave: f64| gradient_noise(seed + salt, spot.c[0] / wave, spot.c[1] / wave);
    let p = &spot.line;
    let open = smoothstep((spot.lifted - OPEN.0) / (OPEN.1 - OPEN.0));
    // Beyond the floor's edge the floor's own land goes over into the valley's,
    // under the wall.
    let beyond = p.d - p.floor;
    let within = clamp01(1.0 - (beyond - 4.0) / (shape.beyond - 8.0));
    let patches = noise(
        salts::FLOOR_GROWTH,
        if shape.step == 4 { 34.0 } else { 90.0 },
    );

    let mut out = Node::default();
    let room;
    match kind {
        FloorKind::River => {
            // As wide as the floor where the land is lifted, its own channel at the
            // canyon's ends.
            let own = p.channel + 2.0;
            let wide = own + (p.floor - own).max(0.0) * open;
            let deep = lerp((2.0, shape.depth), open);
            let aside = p.aside * open;
            let v = p.side * p.d / wide;
            // 0 on the deep line, 1 at the water's edge; and how far the river
            // leaves this side to the bar.
            let (t, bar) = if v >= aside {
                ((v - aside) / (1.0 - aside), -aside)
            } else {
                ((aside - v) / (1.0 + aside), aside)
            };
            let rim = lerp((-shape.at_wall, shape.bar), smoothstep((bar - 0.06) / 0.26));
            let rim = lerp((1.2, rim), open);
            let e = t.min(1.0);
            let mut bed = -deep + (rim + deep) * e * e.sqrt();
            bed += 0.7 * noise(salts::FLOOR_SHORE, 26.0);
            if shape.step > 4 {
                // Islands, where the river is wide enough for them.
                let isle = noise(salts::FLOOR_ISLE, 170.0);
                bed += (deep + 1.5) * smoothstep((isle - 0.3) / 0.35) * open;
            }
            if t > 1.0 {
                bed += ((p.d - wide) * 0.1).min(3.0);
            }
            out.along = spot.far.min(u32::from(u16::MAX)) as u16;
            out.bed = (bed * 16.0).floor() as i16;
            let beside = clamp01(1.0 - (p.d - wide) / shape.blend);
            let share = beside.min(clamp01(4.0 * open)).min(within);
            if spot.far != u32::MAX {
                out.own = (share * 255.0).floor() as u8;
            }
            out.growth = (patches * 127.0).clamp(-127.0, 127.0) as i8;
            room = 0.45 * wide;
        }
        FloorKind::Green | FloorKind::Dry => {
            let off = p.d - p.channel;
            let lush = if kind == FloorKind::Green {
                // A strip along the river, wide here and narrow there.
                let strip = 12.0 + 0.45 * (p.floor - p.channel).max(0.0);
                1.0 - off / (strip * (1.0 + 0.7 * patches))
            } else {
                // Gravel along the stream, and in the beds it had before.
                let bed = noise(
                    salts::FLOOR_BRAID,
                    if shape.step == 4 { 40.0 } else { 130.0 },
                );
                let bed = if bed < 0.0 { -bed } else { bed };
                (1.0 - off / 9.0).max((0.11 - bed) * 3.0)
            };
            out.growth = (lush * 127.0).clamp(-127.0, 127.0) as i8;
            let share = (open * 1.5 - 0.25 + 0.5 * patches).min(within);
            out.own = (clamp01(share) * 255.0).floor() as u8;
            room = p.floor - p.channel - 5.0;
        }
    }

    // Fallen rock against the wall, in fans: the higher the wall the more, never
    // into the river's channel, and none where a side river comes in.
    let fan = noise(salts::FLOOR_SCREE, shape.fan);
    let fan = match kind {
        FloorKind::River => smoothstep((fan + 0.05) / 0.6),
        _ => 0.25 + 0.75 * smoothstep((fan + 0.35) / 0.8),
    };
    let foot = (shape.fall * spot.height * fan).min(SCREE * room.max(0.0));
    let scree = (foot + SCREE * beyond).min(SCREE * (spot.side - 6.0));
    let scree = if foot < 0.5 { -1.0 } else { scree };
    out.scree = (scree * 16.0).clamp(-64.0, 32_000.0).floor() as i16;
    out
}

#[cfg(test)]
impl Floor {
    /// How far up the canyon column `(x, z)` lies, half blocks, where the canyon's
    /// own river is.
    pub(crate) fn along(&self, x: i32, z: i32) -> Option<i32> {
        self.mixed(x, z).filter(|n| n.own > 0).map(|n| n.along)
    }
}
