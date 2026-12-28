//! How the floor of a giant canyon is worked out (`docs/PHASE3_ARCHITECTURE.md`
//! §12.21.13): once, by the worker that makes its walls.
//!
//! **Two lines.** Where a wall's foot is follows from the river's own line, with all
//! its small bends ([`Line`]): the floor is what lies within its half width of it.
//! What lies on the floor follows **the canyon's middle** ([`Mid`]), that line without
//! the small bends: how far up the canyon a place is, on which side of it, and which
//! way the canyon turns there. So the pools run over straight across, a bar of sand
//! fills the inside of a whole bend, and an island lies along the stream.
//!
//! **The islands are a list** ([`Isle`]), a few to a canyon, at its bends. A noise
//! with a threshold makes many small ones and never says how many.

use super::{
    Floor, FloorKind, Node, Pool, ALONG, BEFORE, DEEP, GREEN_FROM, NO_CELL, UNDER_RIVER, WHOLE,
};
use crate::worldgen::canyon::lift::{Course, Lifts};
use crate::worldgen::canyon::walls::LIST;
use crate::worldgen::canyon::{lerp, smoothstep, Canyon, Kind};
use crate::worldgen::map::gradient::{clamp01, gradient_noise};
use crate::worldgen::map::hashing::{hash, hi01, lo01};
use crate::worldgen::salts;

/// The numbers of a floor by the canyon's kind. PROVISIONAL, all that is not a step
/// of the lattice.
struct Shape {
    /// Blocks between two nodes, and between two points of the canyon's middle.
    step: i32,
    /// A river from wall to wall: how deep, and how far from its edge it is so.
    deep: f64,
    shelf: f64,
    /// The sand along its edge, blocks wide; and the bar inside a bend, as a share of
    /// the floor's half width.
    sand: f64,
    bar: f64,
    /// How steep that sand rises from the water, blocks a block, and how high a bar
    /// and an island stand over it at most, blocks.
    rise: f64,
    top: f64,
    /// From how wide a bar is green behind its sand, blocks.
    green: f64,
    /// Half an island's length and half its width, as shares of the floor's half width.
    isle: ((f64, f64), (f64, f64)),
    /// The least half length and half width of an island, blocks, and from how wide a
    /// floor there are any: its half width, blocks.
    isle_least: (f64, f64),
    isles_from: f64,
    /// How much wider than itself a side river's mouth is on a floor with water, blocks
    /// on each side: about a node, or it would fall between two.
    inlet: f64,
    /// How long the waves of the shore are, blocks.
    shore: f64,
    /// The river of a green floor: its half width, its depth and the sand beside it.
    stream: (f64, f64, f64),
    /// The bed a dry floor's river left: its half width. In it tongues of gravel, and
    /// here and there the pool it dried up in, of cracked mud.
    wash: f64,
    tongues: Patches,
    pans: Patches,
    /// How far the land beside the river's own bed goes over into the valley's,
    /// blocks: beside a river from wall to wall, and beside another floor's.
    blend: (f64, f64),
    /// How far beyond the floor's edge the record reaches, blocks.
    beyond: f64,
    /// The most fallen rock stands at the wall's foot, as a share of the wall's
    /// height.
    fall: f64,
    /// How wide a fan of fallen rock is along the wall, blocks.
    fan: f64,
    /// How many blocks along the bed takes to fall a block away from a lip.
    shoal: i32,
    /// The least from one lip to the next, blocks.
    pool: f64,
}

/// Long patches along a river's own line, one to every `every` blocks at most.
struct Patches {
    every: f64,
    chance: f64,
    /// Half their length, their half width, and how far their middle lies to a side of
    /// the line at most, blocks; an end lies up to twice as far, for they lie aslant.
    long: (f64, f64),
    wide: f64,
    aside: f64,
}

impl Shape {
    fn of(canyon: &Canyon) -> Shape {
        match canyon.kind {
            Kind::Narrow => Shape {
                step: 4,
                deep: 5.0,
                shelf: 14.0,
                sand: 2.4,
                bar: 0.32,
                rise: 0.3,
                top: 2.4,
                green: 5.0,
                isle: ((0.9, 1.4), (0.16, 0.2)),
                isle_least: (44.0, 8.0),
                isles_from: 48.0,
                inlet: 3.5,
                shore: 46.0,
                stream: (6.0, 2.6, 2.4),
                wash: 5.5,
                tongues: Patches {
                    every: 130.0,
                    chance: 0.75,
                    long: (15.0, 58.0),
                    wide: 3.2,
                    aside: 2.5,
                },
                pans: Patches {
                    every: 340.0,
                    chance: 0.6,
                    long: (18.0, 34.0),
                    wide: 9.0,
                    aside: 3.0,
                },
                blend: (10.0, 8.0),
                beyond: 12.0,
                fall: 0.10,
                fan: 34.0,
                shoal: 5,
                pool: 14.0,
            },
            Kind::Wide => Shape {
                step: 8,
                deep: DEEP,
                shelf: 60.0,
                sand: 16.0,
                bar: 0.19,
                rise: 0.11,
                top: 3.6,
                green: 32.0,
                isle: ((0.36, 0.66), (0.075, 0.125)),
                isle_least: (120.0, 30.0),
                isles_from: 200.0,
                inlet: 7.0,
                shore: 150.0,
                stream: (13.0, 3.6, 5.5),
                wash: 11.0,
                tongues: Patches {
                    every: 330.0,
                    chance: 0.75,
                    long: (40.0, 150.0),
                    wide: 6.5,
                    aside: 6.0,
                },
                pans: Patches {
                    every: 900.0,
                    chance: 0.65,
                    long: (55.0, 110.0),
                    wide: 26.0,
                    aside: 8.0,
                },
                blend: (40.0, 16.0),
                beyond: 32.0,
                fall: 0.14,
                fan: 110.0,
                shoal: 9,
                pool: 48.0,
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
const OPEN: (f64, f64) = (0.12, 0.85);

/// How far the river's own line is evened out into the canyon's middle, either way
/// along it, as a share of the floor's half width.
const EVEN: f64 = 0.6;

/// How much a canyon turns where a bend begins: the sine of the angle between its
/// ways over a half width before and after.
const BEND: f64 = 0.1;

/// The chance of an island in a bend that has room for it. PROVISIONAL.
const ISLE_CHANCE: f64 = 0.9;

/// One point of a river's own line.
#[derive(Clone, Copy, Debug)]
struct Pt {
    at: [f64; 2],
    /// The river's level, blocks; the floor's half width and the channel's.
    level: f64,
    floor: f64,
    channel: f64,
}

/// One point of the canyon's middle.
#[derive(Clone, Copy, Debug)]
struct Mid {
    at: [f64; 2],
    /// How far up the canyon, blocks.
    up: f64,
    /// Which way the canyon turns there and how much ([`BEND`]): positive to the side
    /// where [`Beside::aside`] is.
    turn: f64,
    level: f64,
    floor: f64,
}

/// A line of the trunk, from its head down to where it leaves the record or runs into
/// another.
struct Line {
    /// The canyon's middle, a point every `step` blocks of the line.
    mid: Vec<Mid>,
    step: f64,
    /// The line it runs into, by its place among them, and how far up that is.
    into: Option<(usize, f64)>,
    /// How far up the canyon other lines run into it, blocks.
    met: Vec<f64>,
}

/// Where a place lies beside the canyon's middle.
#[derive(Clone, Copy, Debug, Default)]
struct Beside {
    up: f64,
    /// How far to the side, blocks: positive on the one, negative on the other.
    aside: f64,
    /// The river's level there.
    level: f64,
    turn: f64,
}

fn gap(a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

fn between(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

impl Line {
    /// The line over `pts`, each `arc` blocks down it, whose last lies `up` blocks up
    /// the canyon.
    fn new(pts: Vec<Pt>, arc: Vec<f64>, step: f64, up: f64, into: Option<(usize, f64)>) -> Line {
        let all = arc[arc.len() - 1];
        let n = (all / step).floor() as usize + 1;
        let mut mid = Vec::with_capacity(n);
        let mut k = 0;
        for i in 0..n {
            let s = i as f64 * step;
            while k + 2 < pts.len() && arc[k + 1] < s {
                k += 1;
            }
            let (a, b) = (&pts[k], &pts[(k + 1).min(pts.len() - 1)]);
            let long = arc[(k + 1).min(pts.len() - 1)] - arc[k];
            let t = if long > 0.0 {
                clamp01((s - arc[k]) / long)
            } else {
                0.0
            };
            mid.push(Mid {
                at: between(a.at, b.at, t),
                up: 0.0,
                turn: 0.0,
                level: a.level + (b.level - a.level) * t,
                floor: a.floor + (b.floor - a.floor) * t,
            });
        }
        let mut line = Line {
            mid,
            step,
            into,
            met: Vec::new(),
        };
        line.even_out();
        line.measure(up);
        line
    }

    /// The small bends out of the middle: each point the mean of those round it, three
    /// times. At an end the reach is as long as there is line, so the ends stay.
    fn even_out(&mut self) {
        let n = self.mid.len();
        let mut sums = vec![[0.0f64; 2]; n + 1];
        for _ in 0..3 {
            for k in 0..n {
                let p = self.mid[k].at;
                sums[k + 1] = [sums[k][0] + p[0], sums[k][1] + p[1]];
            }
            for k in 0..n {
                let reach = (EVEN * self.mid[k].floor / self.step).floor() as usize;
                let r = reach.min(k).min(n - 1 - k);
                let (a, b) = (sums[k - r], sums[k + r + 1]);
                let many = (2 * r + 1) as f64;
                self.mid[k].at = [(b[0] - a[0]) / many, (b[1] - a[1]) / many];
            }
        }
    }

    /// How far up each point of the middle is, and how the canyon turns there.
    fn measure(&mut self, up: f64) {
        let n = self.mid.len();
        self.mid[n - 1].up = up;
        for k in (0..n - 1).rev() {
            self.mid[k].up = self.mid[k + 1].up + gap(self.mid[k].at, self.mid[k + 1].at);
        }
        let turns: Vec<f64> = (0..n)
            .map(|k| {
                let r = ((self.mid[k].floor / self.step) as usize)
                    .max(1)
                    .min(k)
                    .min(n - 1 - k);
                let (a, p, b) = (self.mid[k - r].at, self.mid[k].at, self.mid[k + r].at);
                let (m, n) = ([p[0] - a[0], p[1] - a[1]], [b[0] - p[0], b[1] - p[1]]);
                let l = gap(a, p) * gap(p, b);
                if l > 0.0 {
                    (m[0] * n[1] - m[1] * n[0]) / l
                } else {
                    0.0
                }
            })
            .collect();
        for (m, turn) in self.mid.iter_mut().zip(turns) {
            m.turn = turn;
        }
    }

    /// Whether this line has one floor with that of `m`, and how far up it does.
    fn one_floor_with(&self, m: &Mid) -> impl Iterator<Item = f64> + '_ {
        let (at, floor) = (m.at, m.floor);
        let is_near = move |o: &&Mid| gap(at, o.at) < TWO_FLOORS * (floor + o.floor);
        self.mid.iter().step_by(4).filter(is_near).map(|o| o.up)
    }

    /// How far up the canyon the place `arc` blocks down the line is.
    fn up_at(&self, arc: f64) -> f64 {
        let k = ((arc / self.step).floor().max(0.0) as usize).min(self.mid.len() - 1);
        self.mid[k].up
    }

    /// Where `c` lies beside the middle, `arc` being where the line passes it: the
    /// nearest of the middle's points within `reach` of there, so never one of another
    /// bend.
    fn beside(&self, arc: f64, reach: f64, c: [f64; 2]) -> Beside {
        let n = self.mid.len();
        if n < 2 {
            return Beside::default();
        }
        let k = ((arc / self.step).floor().max(0.0) as usize).min(n - 1);
        let r = (reach / self.step).floor() as usize + 4;
        let (lo, hi) = (k.saturating_sub(r), (k + r).min(n - 1));
        let far = |k: usize| {
            let p = self.mid[k].at;
            (c[0] - p[0]) * (c[0] - p[0]) + (c[1] - p[1]) * (c[1] - p[1])
        };
        let nearest = |a: usize, b: usize, by: usize| {
            let mut best = (f64::MAX, a);
            for k in (a..=b).step_by(by) {
                let d = far(k);
                if d < best.0 {
                    best = (d, k);
                }
            }
            best.1
        };
        // Every fourth, and then those round the best.
        let k = nearest(lo, hi, 4);
        let k = nearest(k.saturating_sub(4).max(lo), (k + 4).min(hi), 1);
        // Between the point and the one after it, or the one before.
        let along = |i: usize| {
            let (p, q) = (&self.mid[i], &self.mid[i + 1]);
            let d = [q.at[0] - p.at[0], q.at[1] - p.at[1]];
            let l2 = d[0] * d[0] + d[1] * d[1];
            let e = [c[0] - p.at[0], c[1] - p.at[1]];
            let t = if l2 > 0.0 {
                clamp01((e[0] * d[0] + e[1] * d[1]) / l2)
            } else {
                0.0
            };
            let off = gap(between(p.at, q.at, t), c);
            let cross = d[0] * e[1] - d[1] * e[0];
            let beside = Beside {
                up: p.up + (q.up - p.up) * t,
                aside: if cross < 0.0 { -off } else { off },
                turn: p.turn + (q.turn - p.turn) * t,
                level: p.level + (q.level - p.level) * t,
            };
            (off, beside)
        };
        let after = along(k.min(n - 2));
        let before = along(k.saturating_sub(1).min(n - 2));
        if before.0 < after.0 {
            before.1
        } else {
            after.1
        }
    }
}

/// The least of the most blocks from where a line of the trunk ends to the one that takes
/// its water: two of the river's nodes. Farther where the floor is wider: two rivers on
/// one floor are one water.
const ONWARD: f64 = 64.0;

/// Where each course of the trunk runs on: another of its courses, and at which of its
/// points. The lift joins lines by the points they are kept by; one that comes out
/// between two of those, or where a second ends as well, runs on into the nearest that
/// does not come from it.
fn onward(courses: &[Course], down: &[Option<(usize, usize)>]) -> Vec<Option<(usize, usize)>> {
    let trunk: Vec<usize> = (0..courses.len()).filter(|&i| courses[i].trunk).collect();
    let mut out: Vec<Option<(usize, usize)>> = down
        .iter()
        .zip(courses)
        .map(|(d, c)| d.filter(|&(j, _)| c.trunk && courses[j].trunk))
        .collect();
    let comes_from = |out: &[Option<(usize, usize)>], j: usize, i: usize| {
        let (mut at, mut left) = (Some(j), courses.len());
        while let Some(k) = at.filter(|_| left > 0) {
            if k == i {
                return true;
            }
            at = out[k].map(|(j, _)| j);
            left -= 1;
        }
        false
    };
    for &i in trunk.iter() {
        if out[i].is_some() {
            continue;
        }
        let end = courses[i].pts[courses[i].pts.len() - 1];
        let mut near: Vec<(f64, usize, usize)> = Vec::new();
        for &j in &trunk {
            let segs = courses[j].pts.windows(2).enumerate();
            let gaps = segs.map(|(k, w)| {
                let seg = Seg::new([w[0].x, w[0].z], [w[1].x, w[1].z]);
                (seg.gap2([end.x, end.z]).0, j, k + 1)
            });
            let best = gaps.fold((f64::MAX, j, 0), |a, b| if b.0 < a.0 { b } else { a });
            // (Never one that lies higher: there it would run up.)
            let reach = ONWARD.max(end.f);
            if best.0 < reach * reach && courses[j].pts[best.2].l <= end.l + 128.0 {
                near.push(best);
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let on = near.iter().find(|(_, j, _)| !comes_from(&out, *j, i));
        out[i] = on.map(|&(_, j, k)| (j, k));
    }
    out
}

/// The river from wall to wall as this record needs it.
struct Trunk {
    /// Its lines: first the longest way down, then each river as large that runs into
    /// one of those.
    lines: Vec<Line>,
    /// Every segment of them, and of the short ways that run into them (the second arm
    /// round a small island): those have no middle of their own, a place beside one
    /// lies beside the line it runs into.
    segs: Vec<Seg>,
}

/// Where a course lies in the lines.
#[derive(Clone, Copy, Debug)]
struct Taken {
    line: usize,
    /// The first of its points that does, how far down the line that is, and how much
    /// further down it a block of the course is: none in a short way.
    first: usize,
    arc: f64,
    on: f64,
}

/// The trunk of `courses`.
fn trunk(courses: &[Course], down: &[Option<(usize, usize)>], step: f64) -> Trunk {
    let down = onward(courses, down);
    let mut fed = vec![false; courses.len()];
    for (j, _) in down.iter().flatten() {
        fed[*j] = true;
    }
    // From each head down, as (course, its first point here).
    let way = |head: usize| {
        let mut out = vec![(head, 0)];
        while let Some(next) = down[out[out.len() - 1].0].filter(|_| out.len() <= courses.len()) {
            out.push(next);
        }
        out
    };
    let long = |i: usize, from: usize, to: usize| -> f64 {
        let pts = courses[i].pts[from..=to].windows(2);
        pts.map(|w| gap([w[0].x, w[0].z], [w[1].x, w[1].z])).sum()
    };
    let last = |i: usize| courses[i].pts.len() - 1;
    let mut ways: Vec<(f64, Vec<(usize, usize)>)> = (0..courses.len())
        .filter(|&i| courses[i].trunk && !fed[i])
        .map(way)
        .map(|w| (w.iter().map(|&(i, m)| long(i, m, last(i))).sum(), w))
        .collect();
    // (Of two as long the first: the sort is stable.)
    ways.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut out = Trunk {
        lines: Vec::new(),
        segs: Vec::new(),
    };
    let mut taken: Vec<Option<Taken>> = vec![None; courses.len()];
    for (arm, (_, way)) in (0..).zip(ways) {
        let mut pts: Vec<Pt> = Vec::new();
        let mut arc = vec![];
        let mut push = |i: usize, k: usize| {
            let p = &courses[i].pts[k];
            let pt = Pt {
                at: [p.x, p.z],
                level: p.l / 256.0,
                floor: p.f,
                channel: courses[i].hw[k],
            };
            match pts.last().map(|last: &Pt| gap(last.at, pt.at)) {
                None => arc.push(0.0),
                Some(d) if d > 0.0 => arc.push(arc[arc.len() - 1] + d),
                _ => return arc[arc.len() - 1],
            }
            pts.push(pt);
            arc[arc.len() - 1]
        };
        // Down to where it leaves the record, or into a line there is.
        let mut begins: Vec<(usize, usize, f64)> = Vec::new();
        let mut into: Option<(usize, f64)> = None;
        for (i, m) in way {
            let first = push(i, m);
            if let Some(t) = taken[i] {
                let far = if m >= t.first {
                    long(i, t.first, m)
                } else {
                    -long(i, m, t.first)
                };
                into = Some((t.line, t.arc + t.on * far));
                break;
            }
            begins.push((i, m, first));
            for k in m + 1..=last(i) {
                push(i, k);
            }
        }
        let Some(floor) = pts.iter().map(|p| p.floor).max_by(|a, b| a.total_cmp(b)) else {
            continue;
        };
        let all = arc[arc.len() - 1];
        let short = into.filter(|_| all < 3.0 * floor);
        let line = short.map_or(out.lines.len(), |(line, _)| line);
        for (k, w) in pts.windows(2).enumerate() {
            out.segs.push(Seg {
                level: [w[0].level, w[1].level],
                floor: [w[0].floor, w[1].floor],
                channel: [w[0].channel, w[1].channel],
                arc: short.map_or([arc[k], arc[k + 1]], |(_, at)| [at; 2]),
                reach: 1.2 * floor + short.map_or(0.0, |_| all),
                line: line as u32,
                main: short.is_none(),
                arm,
                ..Seg::new(w[0].at, w[1].at)
            });
        }
        for (i, first, arc) in begins {
            taken[i] = Some(Taken {
                line,
                first,
                arc: short.map_or(arc, |(_, at)| at),
                on: short.map_or(1.0, |_| 0.0),
            });
        }
        if short.is_some() || pts.len() < 2 {
            continue;
        }
        let into = into.map(|(line, arc)| {
            let on = &mut out.lines[line];
            let up = on.up_at(arc);
            on.met.push(up);
            (line, up)
        });
        let up = into.map_or(0.0, |(_, up)| up);
        out.lines.push(Line::new(pts, arc, step, up, into));
    }
    out
}

/// How the lines are counted: how far up each a place is, every line beyond the last, so
/// that each has pools of its own. **What is one water has one count**: a branch is counted
/// with the line it runs into up to the last place where the two have one floor. So an arm
/// round an island, which comes back to that line at its head, is so all the way.
struct Count(Vec<Own>);

struct Own {
    /// From how far up its own count begins, and the count there. For a line that has none
    /// the first is without end.
    up: f64,
    count: f64,
    into: Option<usize>,
    /// Whether it is counted at all: nothing beside the lifted land is.
    counted: bool,
}

/// How far a branch is counted with the line it runs into, in half widths of the floor: so
/// far at the least, and farther where it comes in beside that one.
const MOUTH: f64 = 3.0;

/// Two rivers have a floor each where their middles lie so many times both half widths
/// apart. (A river's own bends reach some way beyond the canyon's middle.)
const TWO_FLOORS: f64 = 1.2;

/// The count goes over from one river into another where the other lies no farther than so
/// much of the floor's half width more: none is left where rock lies between them
/// ([`TWO_FLOORS`]).
const GOES_OVER: f64 = 0.4;

/// How far apart the counts of two lines lie, blocks: more than one shoal reaches.
const APART: f64 = 2_048.0;

impl Count {
    /// The count of `lines` over the land that is `lifted`.
    fn of(lines: &[Line], lifted: impl Fn(&Mid) -> bool) -> Count {
        let mut out = Count(Vec::with_capacity(lines.len()));
        let mut next = 0.0;
        for line in lines {
            let ups = || line.mid.iter().filter(|m| lifted(m)).map(|m| m.up);
            let into = line.into.filter(|(on, _)| out.0[*on].counted);
            let far = ups().fold(f64::MIN, f64::max);
            let up = match into {
                Some(foot) => out.clear(lines, line, foot, &lifted),
                None => ups().fold(f64::MAX, f64::min),
            };
            // A line that ends before that has no pools of its own: beside its end one would
            // read those of the next.
            let up = if into.is_some() && far <= up {
                f64::INFINITY
            } else {
                up
            };
            out.0.push(Own {
                up,
                count: next,
                into: into.map(|(on, _)| on),
                counted: into.is_some() || far > f64::MIN,
            });
            if far > up {
                next += far - up + APART;
            }
        }
        out
    }

    /// How far up `line`, which runs into line `on` at `foot`, rock lies between it and the
    /// water it runs into for good.
    fn clear(
        &self,
        lines: &[Line],
        line: &Line,
        (on, foot): (usize, f64),
        lifted: &dyn Fn(&Mid) -> bool,
    ) -> f64 {
        let water = self.at(on, foot).0;
        let is_one_water = |m: &&Mid| {
            let mut before = lines.iter().take(self.0.len()).enumerate();
            before.any(|(j, l)| {
                let mut ups = l.one_floor_with(m);
                ups.any(|up| self.at(j, up).0 == water)
            })
        };
        // (Its head comes first.)
        let last = line.mid.iter().filter(|m| lifted(m)).find(is_one_water);
        let least = foot + MOUTH * line.mid[line.mid.len() - 1].floor;
        last.map_or(least, |m| m.up.max(least))
    }

    /// With which line a place `up` blocks up line `k` is counted, and its count.
    fn at(&self, mut k: usize, up: f64) -> (usize, f64) {
        loop {
            let own = &self.0[k];
            match own.into {
                Some(on) if up < own.up => k = on,
                _ => return (k, own.count + (up - own.up)),
            }
        }
    }

    /// **How far up a place is counted**, which lies by its own line as `(p, m)`, and by the
    /// other lines round it as `others`; `winds` is how much farther up it is taken to be.
    ///
    /// Where two rivers are one water the count goes over from the one into the other. So
    /// what runs across the one, a lip, runs on across the other, and never ends in the
    /// midst of the water where the ways along the two are not as long.
    fn along(&self, (p, m): (&Place, &Beside), others: &[(Place, Beside)], winds: f64) -> f64 {
        let (of, own) = self.at(p.line as usize, m.up + winds);
        let (mut sum, mut all) = (own, 1.0);
        for (q, n) in others {
            let (with, there) = self.at(q.line as usize, n.up + winds);
            if with != of {
                continue;
            }
            let over = (there - own).abs().min(GOES_OVER * p.floor).max(1.0);
            let share = 1.0 - smoothstep((q.d - p.d) / over);
            sum += share * there;
            all += share;
        }
        sum / all
    }

    /// The count, on the line it runs into, of where the own count of line `k` begins.
    fn mouth(&self, k: usize) -> Option<f64> {
        let own = &self.0[k];
        let on = own.into.filter(|_| own.up.is_finite())?;
        Some(self.at(on, own.up).1)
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
    /// channel's, and how far down its line it is.
    level: [f64; 2],
    floor: [f64; 2],
    channel: [f64; 2],
    arc: [f64; 2],
    line: u32,
    /// How far along the line's middle the nearest point of it can be, blocks.
    reach: f64,
    /// Of a line itself, and not of a short way into it.
    main: bool,
    /// Which arm of the river it is of: every line is one, and every short way into a line.
    arm: u32,
}

/// What a segment gives at a place.
#[derive(Clone, Copy, Debug, Default)]
struct Place {
    /// The distance to it, and the same with a sign: positive on the one side of it,
    /// negative on the other.
    d: f64,
    aside: f64,
    level: f64,
    floor: f64,
    channel: f64,
    /// How wide that channel would be with its bank as near as the nearest there is, whichever
    /// arm's that is ([`on_the_trunk`]).
    bank: f64,
    arc: f64,
    line: u32,
    reach: f64,
    main: bool,
}

impl Place {
    /// How far inside one of `patches` the place is: 1 in its middle, 0 at its edge.
    fn within(&self, seed: u64, patches: &Patches) -> f64 {
        let k = (self.arc / patches.every).floor();
        let h = hash(seed, k as i64, i64::from(self.line));
        if !self.main || lo01(h) >= patches.chance {
            return -8.0;
        }
        let g = hash(seed, h as i64, 1);
        let long = lerp(patches.long, hi01(h));
        // Whole in its own stretch of the line.
        let free = (0.5 * patches.every - long).max(0.0);
        let at = (k + 0.5) * patches.every + (2.0 * lo01(g) - 1.0) * free;
        let u = (self.arc - at) / long;
        // Aslant over the bed: in a row down its middle they would be a road's marks.
        let slant = 2.0 * lo01(hash(seed, h as i64, 2)) - 1.0;
        let aside = (2.0 * hi01(g) - 1.0 + slant * u) * patches.aside;
        let v = (self.aside - aside) / patches.wide;
        1.0 - u * u - if v < 0.0 { -v } else { v }
    }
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
            arc: [0.0; 2],
            line: 0,
            reach: 0.0,
            main: false,
            arm: 0,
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
        let (d, channel) = (d2.sqrt(), at(self.channel));
        Place {
            d,
            aside: if cross < 0.0 { -d } else { d },
            level: at(self.level),
            floor: at(self.floor),
            channel,
            bank: channel,
            arc: at(self.arc),
            line: self.line,
            reach: self.reach,
            main: self.main,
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

/// What the trunk gives at `c` by those of its segments that can be the nearest there, `segs`
/// ([`close`]).
///
/// The nearest arm of the river says where on the floor that is. How far the river itself
/// reaches there says the arm whose bank is the nearest, and round an islet that may be the
/// other one: by the nearest arm alone the floor's edge jumped, where a floor narrows down to
/// its river, by up to nine blocks at the seam between an arm of twenty blocks and one of a
/// single block.
fn on_the_trunk(all: &[Seg], segs: &[u32], c: [f64; 2]) -> Option<Place> {
    let mut out: Option<Place> = None;
    let mut near = f64::MAX;
    for arm in segs.chunk_by(|a, b| all[*a as usize].arm == all[*b as usize].arm) {
        let there = nearest(all, arm, c)?;
        near = near.min(there.d - there.channel);
        if out.is_none_or(|out| there.d < out.d) {
            out = Some(there);
        }
    }
    let mut out = out?;
    if near < out.d - out.channel {
        out.bank = out.d - near;
    }
    Some(out)
}

/// The segments of each line that can be the nearest of that line to a place within `r` of
/// `c`, of the lines that come near enough there for a place to be counted with two; none
/// where there is one line.
fn lines_near(all: &[Seg], c: [f64; 2], r: f64) -> Vec<(u32, Vec<u32>)> {
    let mut lines: Vec<(u32, Vec<(f64, u32)>)> = Vec::new();
    let mut far = f64::MAX;
    for (i, s) in (0..).zip(all) {
        let gap = s.gap2(c).0.sqrt();
        far = far.min(gap + 2.0 * r + GOES_OVER * s.floor[0].max(s.floor[1]));
        match lines.iter_mut().find(|(line, _)| *line == s.line) {
            Some((_, of)) => of.push((gap, i)),
            None => lines.push((s.line, vec![(gap, i)])),
        }
    }
    let gap = |of: &[(f64, u32)]| of.iter().fold(f64::MAX, |d, s| d.min(s.0));
    lines.retain(|(_, of)| gap(of) <= far);
    if lines.len() < 2 {
        return Vec::new();
    }
    let near = |(line, of): (u32, Vec<(f64, u32)>)| {
        let least = gap(&of) + 2.0 * r;
        let of = of.into_iter().filter(|s| s.0 <= least).map(|s| s.1);
        (line, of.collect())
    };
    lines.into_iter().map(near).collect()
}

/// The segments of `all` that can be the nearest to a place within `r` of `c`, by their line
/// or by the bank of their channel.
fn close(all: &[Seg], c: [f64; 2], r: f64) -> Vec<u32> {
    let gaps: Vec<f64> = all.iter().map(|s| s.gap2(c).0.sqrt()).collect();
    let least = gaps.iter().copied().fold(f64::MAX, f64::min);
    let wide = |s: &Seg| s.channel[0].max(s.channel[1]);
    (0..all.len() as u32)
        .filter(|&i| gaps[i as usize] <= least + 2.0 * r + wide(&all[i as usize]))
        .collect()
}

/// The segments of the other lines that cut the lifted land: where they come in no
/// rock lies.
fn sides(canyon: &Canyon, courses: &[Course], lifts: &Lifts) -> Vec<Seg> {
    let full = i64::from(canyon.lift);
    let cuts = |(c, u): &(&Course, &Vec<i64>)| !c.trunk && u.iter().any(|u| *u < full);
    let mut out = Vec::new();
    for (c, _) in courses.iter().zip(&lifts.u).filter(cuts) {
        for (k, w) in c.pts.windows(2).enumerate() {
            out.push(Seg {
                floor: [w[0].f, w[1].f],
                channel: [c.hw[k], c.hw[k + 1]],
                ..Seg::new([w[0].x, w[0].z], [w[1].x, w[1].z])
            });
        }
    }
    out
}

/// A long island in a river from wall to wall.
#[derive(Clone, Copy, Debug)]
struct Isle {
    /// The line it lies beside.
    line: u32,
    /// Where its middle is: how far up the canyon and how far to the side
    /// ([`Beside`]), blocks.
    up: f64,
    aside: f64,
    /// Half its length along the stream and half its width, blocks.
    long: f64,
    wide: f64,
}

impl Isle {
    /// How far inside its edge the place `at` is, across the stream, blocks, negative
    /// beyond it; and half the island's width there. `rough` is what the shore's noise
    /// adds, a share of its width.
    fn inside(&self, at: &Beside, rough: f64) -> (f64, f64) {
        let u = (at.up - self.up) / self.long;
        let v = at.aside - self.aside;
        let v = if v < 0.0 { -v } else { v };
        // Blunt against the stream and drawn out behind.
        let u = if u > 0.0 { u * u * u } else { -u * (-u).sqrt() };
        let half = (1.0 - u) * self.wide;
        (half + rough * self.wide - v, half)
    }
}

/// The islands beside line `of`, `line`: at the inside of its bends, and one in the
/// middle of a long way without a bend; never two beside each other, and none where
/// another river as large runs in.
fn isles(seed: u64, canyon: &Canyon, shape: &Shape, of: u32, line: &Line) -> Vec<Isle> {
    let foot = line.mid[line.mid.len() - 1].up;
    let runs_in = line.into.is_some();
    let whole = |m: &Mid| {
        let at = [m.at[0].floor() as i32, m.at[1].floor() as i32];
        let mouth = |up: &f64| (-1.5..3.0).contains(&((m.up - up) / m.floor));
        canyon.lift_at(at[0], at[1]) >= canyon.lift / 100 * 95
            && m.floor >= shape.isles_from
            && !line.met.iter().any(mouth)
            && !(runs_in && mouth(&foot))
    };
    // The ways that turn to one side, or to none.
    let to = |m: &Mid| -> i32 {
        if m.turn > BEND {
            1
        } else if m.turn < -BEND {
            -1
        } else {
            0
        }
    };
    let mut out: Vec<Isle> = Vec::new();
    let mut k = 0;
    while k < line.mid.len() {
        let (first, side) = (k, to(&line.mid[k]));
        while k < line.mid.len() && to(&line.mid[k]) == side {
            k += 1;
        }
        let run = &line.mid[first..k];
        // The bend's sharpest place, or the middle of the way without one.
        let mut at = run.len() / 2;
        if side != 0 {
            for (i, m) in run.iter().enumerate() {
                if m.turn * f64::from(side) > run[at].turn * f64::from(side) {
                    at = i;
                }
            }
        }
        let m = &run[at];
        let far = run[0].up - run[run.len() - 1].up;
        let least = if side == 0 { 4.0 } else { 0.5 };
        if !whole(m) || far < least * m.floor {
            continue;
        }
        let place = [m.at[0].floor() as i64, m.at[1].floor() as i64];
        let h = hash(seed + salts::FLOOR_ISLE, place[0], place[1]);
        if lo01(h) >= ISLE_CHANCE {
            continue;
        }
        let g = hash(seed + salts::FLOOR_ISLE, h as i64, 1);
        let turned = match side {
            0 if hi01(h) < 0.5 => -0.5,
            0 => 0.5,
            _ => f64::from(side),
        };
        let isle = Isle {
            line: of,
            up: m.up,
            aside: turned * m.floor * lerp((0.34, 0.46), lo01(g)),
            long: (m.floor * lerp(shape.isle.0, hi01(g))).max(shape.isle_least.0),
            wide: (m.floor * lerp(shape.isle.1, hi01(h))).max(shape.isle_least.1),
        };
        let free = |o: &Isle| o.up - isle.up > o.long + isle.long + 0.3 * m.floor;
        if out.last().is_none_or(free) {
            out.push(isle);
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
            let place = on_the_trunk(trunk, &segs, [f64::from(x), f64::from(z)]);
            out.place.push(place.expect("a trunk"));
        }
    }
    Some(out)
}

/// The pools of a river by its points `river` as `(its count, blocks; the river's level,
/// blocks)`: one a block over the next, each from where the river has risen to it and at
/// least `least` blocks after the one below. So the water never stands over the river's
/// own, and under it only where the river falls faster than that. The lowest is `start`,
/// or as high as the river there. None ends so near to one of the `mouths`, the counts where
/// a branch gets one of its own: over there nobody knows of the lip, and its ford would end
/// in the midst of the water.
fn pools(mut river: Vec<(f64, f64)>, least: f64, start: Option<i32>, mouths: &[f64]) -> Vec<Pool> {
    let clear = |lip: i32| {
        let mut off = mouths.iter().map(|m| (f64::from(lip) - 2.0 * m).abs());
        off.all(|off| off >= 2.0 * least)
    };
    river.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
    // From the top down: the lowest the river is from here up.
    let mut low = f64::MAX;
    for p in &mut river {
        low = low.min(p.1);
        p.1 = low;
    }
    let mut out: Vec<Pool> = Vec::new();
    let mut last = 0;
    for &(count, level) in river.iter().rev() {
        let (lip, level) = ((2.0 * count).floor() as i32, level.floor() as i32);
        let Some(below) = out.last().map(|p| p.level) else {
            // Its lip lies out of the way, under its end.
            out.push(Pool {
                lip: lip - (0.5 * APART) as i32,
                level: start.map_or(level, |start| start.min(level)),
            });
            last = lip;
            continue;
        };
        if level > below && f64::from(lip - last) >= 2.0 * least && clear(lip) {
            let level = below + 1;
            out.push(Pool { lip, level });
            last = lip;
        }
    }
    // A river that never falls has no lip, so no way across: one in its middle.
    if let ([only], [(far, _), .., (near, _)]) = (&out[..], &river[..]) {
        let level = only.level;
        let middle = (far + near) as i32;
        let lip = (middle..(2.0 * far) as i32).find(|lip| clear(*lip));
        out.push(Pool {
            lip: lip.unwrap_or(middle),
            level,
        });
    }
    out
}

/// How high the pools of a floor stand on the whole: a line that rises all the way from each
/// to the next, through the middle of the step at a lip.
#[derive(Default)]
struct Rise {
    /// A count (half blocks) and a height each, those of one river after another's.
    knots: Vec<(i32, f64)>,
}

impl Rise {
    /// Adds a river by its pools `own`, each `least` blocks long or longer. A branch runs into
    /// a river that was added before it, at `mouth`, and begins as high as that one is there.
    fn add(&mut self, own: &[Pool], least: f64, mouth: Option<f64>) {
        let (Some(first), Some(last)) = (own.first(), own.last()) else {
            return;
        };
        let low = |p: &Pool| f64::from(p.level) - 0.5;
        let from = mouth.map_or(low(first), |at| self.at((2.0 * at) as i32));
        if let Some(&(_, level)) = self.knots.last() {
            self.knots.push((first.lip - 1, level));
        }
        // (The lip of its first pool lies out of the way, under its end: see `pools`.)
        let begins = first.lip + (0.5 * APART) as i32;
        self.knots.extend([(first.lip, from), (begins, from)]);
        self.knots.extend(own[1..].iter().map(|p| (p.lip, low(p))));
        let ends = last.lip.max(begins) + (2.0 * least) as i32;
        self.knots.push((ends, low(last) + 1.0));
    }

    /// At `along`, half blocks.
    fn at(&self, along: i32) -> f64 {
        let k = self.knots.partition_point(|knot| knot.0 <= along);
        match (self.knots[..k].last(), self.knots.get(k)) {
            (Some(&(a, low)), Some(&(b, high))) => {
                lerp((low, high), f64::from(along - a) / f64::from(b - a))
            }
            (Some(&(_, level)), None) | (None, Some(&(_, level))) => level,
            (None, None) => unreachable!("a floor with a river has pools"),
        }
    }

    /// The share of the floor that is left at `along` where its river stands `level` high.
    /// Where the river falls faster than its pools can follow it keeps its own channel: none
    /// is left [`UNDER_RIVER`] under it. (By each pool itself a third of the floor came or
    /// went at once at every lip there.)
    fn left(&self, level: f64, along: i32) -> f64 {
        clamp01((UNDER_RIVER - (level - self.at(along))) / 3.0)
    }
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
    let lifted = |m: &Mid| canyon.lift_at(m.at[0].floor() as i32, m.at[1].floor() as i32) > 0;
    let Trunk { lines, segs } = trunk(courses, &lifts.down, f64::from(shape.step));
    let count = Count::of(&lines, lifted);
    let lat = lattice(canyon, &shape, &segs)?;
    let sides = sides(canyon, courses, lifts);
    let share = |x: i32, z: i32| f64::from(canyon.lift_at(x, z)) / f64::from(canyon.lift);

    let mut pool: Vec<Pool> = Vec::new();
    let mut rise = Rise::default();
    let mut islands = Vec::new();
    if kind != FloorKind::Dry {
        let mut rivers = vec![Vec::new(); lines.len()];
        for (k, line) in lines.iter().enumerate() {
            for m in line.mid.iter().filter(|m| lifted(m)) {
                let (of, at) = count.at(k, m.up);
                rivers[of].push((at, m.level));
            }
        }
        let mouths: Vec<f64> = (0..lines.len()).filter_map(|k| count.mouth(k)).collect();
        for (k, river) in rivers.into_iter().enumerate() {
            // A branch begins as high as the water it runs into stands there.
            let mouth = count.mouth(k).filter(|_| !pool.is_empty());
            let start = mouth.and_then(|at| {
                let above = pool.partition_point(|p| f64::from(p.lip) <= 2.0 * at);
                pool[..above].last().map(|p| p.level)
            });
            let own = pools(river, shape.pool, start, &mouths);
            rise.add(&own, shape.pool, mouth);
            pool.extend(own);
        }
        if pool.is_empty() {
            return None;
        }
    }
    if kind == FloorKind::River {
        for (k, line) in lines.iter().enumerate() {
            islands.extend(isles(seed, canyon, &shape, k as u32, line));
        }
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
    let half = f64::from(LIST) * 0.5 * std::f64::consts::SQRT_2;
    let mut made: Vec<Node> = Vec::with_capacity(lat.place.len());
    for &(ci, cj) in &lat.cells {
        let middle = [
            f64::from(lat.x0) + (ci as f64 + 0.5) * f64::from(LIST),
            f64::from(lat.z0) + (cj as f64 + 0.5) * f64::from(LIST),
        ];
        let near_sides = close(&sides, middle, half);
        let near_lines = lines_near(&segs, middle, half);
        for _ in 0..lat.per * lat.per {
            let n = made.len();
            let [x, z] = lat.block(lat.at(n));
            let c = [f64::from(x), f64::from(z)];
            let side = nearest(&sides, &near_sides, c);
            let place = lat.place[n];
            let beside = |p: &Place| lines[p.line as usize].beside(p.arc, p.reach, c);
            let far = place.d + GOES_OVER * place.floor;
            let others = near_lines.iter().filter(|(line, _)| *line != place.line);
            let others = others.filter_map(|(_, of)| nearest(&segs, of, c));
            let others = others.filter(|q| q.d < far).map(|q| (q, beside(&q)));
            let spot = Spot {
                c,
                lifted: share(x, z),
                height: f64::from(canyon.lift_at(x, z)) / 256.0,
                line: place,
                mid: beside(&place),
                others: others.collect(),
                side,
            };
            let mut node = node(seed, &shape, kind, &islands, &count, &spot);
            if node.cut > 0 && !floor.pools.is_empty() {
                let left = rise.left(spot.mid.level, i32::from(node.along) * 2 * ALONG);
                node.cut = (f64::from(node.cut) * left).floor() as u8;
                if kind == FloorKind::River {
                    node.own = node.own.min(node.cut);
                }
            }
            made.push(node);
        }
    }
    if kind != FloorKind::Dry {
        sink_crumbs(&lat, &mut made);
    }
    // (Of a floor with a pool the outermost columns are the valley's still.)
    let (outer, edge) = match kind {
        FloorKind::River => (floor.next(WHOLE), shape.blend.0),
        FloorKind::Green => (floor.next(WHOLE), shape.blend.1),
        FloorKind::Dry => (0, shape.blend.1),
    };
    how_far_in(&lat, &mut made, (outer, edge), |n| {
        // (A dry one is lowered from where the land's river is left behind.)
        let beyond_the_river = i32::from(n.along) - WHOLE;
        match kind {
            FloorKind::Dry => beyond_the_river.min(i32::from(n.cut)),
            _ => i32::from(n.cut),
        }
    });
    how_far_ahead(&lat, &mut made);

    let row = lat.per + 1;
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
        let at = |k: usize| {
            let (i, j) = (ci * lat.per + k % row, cj * lat.per + k / row);
            lat.node(i as i64, j as i64).expect("a node of the cell")
        };
        let nodes: Vec<Node> = (0..row * row).map(|k| made[at(k)]).collect();
        let empty = |n: &Node| {
            let holds_water_out = kind == FloorKind::Dry && n.along > 0;
            n.own == 0 && n.cut == 0 && n.scree <= 0 && !holds_water_out
        };
        if nodes.iter().all(empty) {
            continue;
        }
        let high = nodes
            .iter()
            .filter(|n| n.cut > 0 && !floor.pools.is_empty())
            .map(|n| floor.level_at(i32::from(n.along) * 2 * ALONG))
            .max();
        floor.at[cj * lat.w + ci] = floor.nodes.len() as u32;
        floor.high.push(high.unwrap_or(i32::MIN));
        floor.nodes.extend(nodes);
    }
    Some(floor)
}

/// Puts each of `nodes` under water that would come up out of it as a lone block: the bed
/// lies at the water's level there or over it, and under that in the column beside it on all
/// four sides.
fn sink_crumbs(lat: &Lattice, nodes: &mut [Node]) {
    let far = lat.step - 1;
    for n in 0..nodes.len() {
        let (i, j) = lat.at(n);
        let bed = i32::from(nodes[n].bed);
        let wet = |m: usize| bed * far + i32::from(nodes[m].bed) < 0;
        let beside = [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(a, b)| lat.node(i + a, j + b));
        if bed >= 0 && beside.into_iter().all(|m| m.is_some_and(wet)) {
            nodes[n].bed = -1;
        }
    }
}

/// Says of each of `nodes` how far it lies inside the line where the ground is first lowered
/// ([`Node::into`]), a `share` of `outer` of the way: that line runs between two nodes, and
/// from it on it is counted from node to node, straight on or over the corner.
///
/// In the midst of a floor too a part may be only partly the canyon's own: the ridge between
/// two rivers' floors, or where a river falls faster than its pools. It lies no farther in
/// than such a share does at the floor's edge, `edge` blocks wide. By its way to that line
/// alone it lay so far in that nothing held the ground on both sides of it: where the valley
/// stands a hundred blocks over the pool a ridge went down by five blocks a column.
fn how_far_in(
    lat: &Lattice,
    nodes: &mut [Node],
    (outer, edge): (i32, f64),
    share: impl Fn(&Node) -> i32,
) {
    // (In 1/16 block.)
    const PART: i32 = 16;
    let edge = (edge * f64::from(PART)) as i32;
    let most = (i32::from(u8::MAX) - BEFORE) * PART;
    let (far, over) = (lat.step * PART, lat.step * PART * 181 / 128);
    let round = |n: usize| {
        let (i, j) = lat.at(n);
        let all = (-1..=1).flat_map(|a| (-1..=1).map(move |b| (a, b)));
        all.filter_map(move |(a, b)| {
            let gap = if a != 0 && b != 0 { over } else { far };
            Some((lat.node(i + a, j + b)?, gap))
        })
    };
    let mut into = vec![most; nodes.len()];
    let mut found: Vec<Vec<usize>> = vec![Vec::new(); most as usize];
    for (n, here) in nodes.iter().enumerate() {
        let cut = share(here);
        let others = round(n).map(|(m, gap)| (share(&nodes[m]), gap));
        if cut <= outer {
            // As far before that line as the nearest way over it says.
            let lowered = others.filter(|(there, _)| *there > outer);
            let before = lowered.map(|(there, gap)| gap * (outer - cut) / (there - cut));
            into[n] = -before.min().unwrap_or(over);
        } else {
            let as_it_was = others.filter(|(there, _)| *there <= outer);
            let from = as_it_was.map(|(there, gap)| gap * (cut - outer) / (cut - there));
            // (And a block, as the first one in is the valley's still: see `slope`.)
            let own = i32::from(here.cut);
            let partly = PART + edge * (own - outer) / (WHOLE - outer);
            let partly = (own < WHOLE).then_some(partly);
            if let Some(d) = from.chain(partly).min().filter(|d| *d < most) {
                into[n] = d;
                found[d as usize].push(n);
            }
        }
    }
    for d in 0..most {
        for n in std::mem::take(&mut found[d as usize]) {
            if into[n] != d {
                continue;
            }
            for (m, gap) in round(n) {
                if d + gap < into[m] {
                    into[m] = d + gap;
                    found[(d + gap) as usize].push(m);
                }
            }
        }
    }
    // (And on the way to that line two differ by no more than they lie apart either.)
    let first = into.clone();
    for (n, into) in into.iter_mut().enumerate().filter(|(_, into)| **into < 0) {
        let near = round(n).map(|(m, gap)| first[m] - gap);
        *into = near.fold(*into, i32::max);
    }
    for (node, into) in nodes.iter_mut().zip(into) {
        node.into = ((into + PART / 2).div_euclid(PART) + BEFORE) as u8;
    }
}

/// Says of each of `nodes` how much further up or down one beside it is counted
/// ([`Node::ahead`]).
fn how_far_ahead(lat: &Lattice, nodes: &mut [Node]) {
    for n in 0..nodes.len() {
        let (i, j) = lat.at(n);
        let beside = [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(a, b)| lat.node(i + a, j + b));
        let off = |m: usize| nodes[m].along.abs_diff(nodes[n].along);
        let most = beside.into_iter().flatten().map(off).max();
        nodes[n].ahead = most.map_or(0, |most| most.min(u16::from(u8::MAX)) as u8);
    }
}

/// What a node is made from.
struct Spot {
    /// Where it is, blocks.
    c: [f64; 2],
    /// The share of the canyon's lift there, and how far that is, blocks.
    lifted: f64,
    height: f64,
    /// The river's own line there, and the canyon's middle.
    line: Place,
    mid: Beside,
    /// The same by the other lines of the trunk that lie not much farther.
    others: Vec<(Place, Beside)>,
    /// The nearest side river's line.
    side: Option<Place>,
}

/// A river's bed `e` blocks inside its edge, and its sand beyond that where `e` is
/// negative, blocks against its level: as deep as `deep` from `shelf` blocks on, and
/// `rise` a block up to `top` over it.
fn profile(e: f64, (deep, shelf): (f64, f64), (rise, top): (f64, f64)) -> f64 {
    if e > 0.0 {
        let t = 1.0 - (e / shelf).min(1.0);
        -deep * (1.0 - t * t)
    } else {
        (-e * rise).min(top)
    }
}

/// The short waves of the line a pool runs over along, blocks.
fn wave_of(shape: &Shape) -> f64 {
    if shape.step == 4 {
        24.0
    } else {
        70.0
    }
}

/// One node of a floor of `kind`.
fn node(
    seed: u64,
    shape: &Shape,
    kind: FloorKind,
    isles: &[Isle],
    count: &Count,
    spot: &Spot,
) -> Node {
    let noise =
        |salt: u64, wave: f64| gradient_noise(seed + salt, spot.c[0] / wave, spot.c[1] / wave);
    let (p, m) = (&spot.line, &spot.mid);
    let open = smoothstep((spot.lifted - OPEN.0) / (OPEN.1 - OPEN.0));
    // Beyond the floor's edge the floor's own land goes over into the valley's,
    // under the wall.
    let beyond = p.d - p.floor;
    let within = clamp01(1.0 - (beyond - 4.0) / (shape.beyond - 8.0));
    let percent = |share: f64| (clamp01(share) * 255.0).floor() as u8;
    let signed = |v: f64| (v * 127.0).clamp(-127.0, 127.0) as i8;

    let mut out = Node {
        edge: (-beyond).floor().clamp(-127.0, 127.0) as i8,
        ..Node::default()
    };
    if kind != FloorKind::Dry {
        // A pool runs over along a line that winds a little.
        let long = 0.5 * p.floor;
        let winds = 0.09 * p.floor * noise(salts::FLOOR_BEND, long)
            + 0.12 * wave_of(shape) * noise(salts::FLOOR_BEND, wave_of(shape));
        let at = count.along((p, m), &spot.others, winds);
        let steps = (at.max(0.0) / f64::from(ALONG)).floor();
        out.along = steps.min(f64::from(u16::MAX)) as u16;
    }
    // The river that runs in and out of the canyon.
    let own = p.bank + 2.0;
    // Where a side river comes in the water reaches out to it, or the floor's own ground
    // would cut it off short of the water.
    let inlet = spot
        .side
        .map_or(f64::MIN, |s| s.channel + shape.inlet - s.d);
    // How much of the floor is free for what falls from the walls, blocks.
    let room = match kind {
        FloorKind::River => {
            // As wide as the floor where the land is lifted, its own channel at the
            // canyon's ends.
            let wide = own + (p.floor - own).max(0.0) * open;
            let deep = lerp((2.0, shape.deep), open);
            // The sand at the wall's foot: a strip, and a bar inside a bend.
            let towards = if m.aside < 0.0 { -m.turn } else { m.turn };
            let bend = smoothstep((towards - BEND) / 0.3);
            let wave = noise(salts::FLOOR_SHORE, shape.shore);
            let strip = shape.sand * (1.0 + 1.1 * wave);
            let bar = shape.bar * p.floor * (1.0 + 0.6 * wave);
            let sand = lerp((strip, bar), bend).max(0.0) * open;
            let e = (wide - p.d - sand).max(inlet);
            let mut bed = profile(e, (deep, shape.shelf), (shape.rise, shape.top));
            let mut green = (sand - shape.green) / 6.0;
            let mut on_an_island = false;
            for isle in isles.iter().filter(|isle| isle.line == p.line) {
                let rough = 0.18 * noise(salts::FLOOR_SHORE, 0.35 * shape.shore);
                let (e, half) = isle.inside(m, rough);
                // Its ends under water where it is no wider than two nodes: a thinner
                // tip would come up in crumbs between them.
                let ends = half - f64::from(shape.step);
                let steep = if e > 0.0 {
                    shape.rise
                } else {
                    2.0 * shape.rise
                };
                let at = (e * steep).min(ends * shape.rise).min(shape.top);
                if at > bed {
                    bed = at;
                    green = 1.0;
                    on_an_island = true;
                }
            }
            out.bed = (bed * 16.0).floor() as i16;
            out.growth = signed(green);
            let beside = clamp01(1.0 - (p.d - wide) / shape.blend.0);
            let share = beside.min(clamp01(4.0 * open)).min(within);
            out.cut = percent(share);
            // Nothing of the valley's own river, whose bed it was, runs on over a bar, and no
            // brook on its way to that over an island. (By the arm that is nearest: by the
            // nearest bank a brook beside another arm would end on the sand.)
            let off = (p.d - (p.channel + 2.0)) / f64::from(2 * shape.step);
            out.own = if on_an_island {
                0
            } else {
                percent(off).min(out.cut)
            };
            0.45 * wide
        }
        FloorKind::Green => {
            // A river of its own, sand along it, green behind that and red sand from
            // there to the walls.
            let (half, deep, sand) = shape.stream;
            let wave = noise(salts::FLOOR_SHORE, 0.4 * shape.shore);
            let wide = lerp((own, (half * (1.0 + 0.3 * wave)).max(own)), open);
            let sand = sand * (1.0 - 0.8 * wave);
            let e = wide - p.d;
            let shore = (GREEN_FROM as f64 / 256.0 / sand, shape.top);
            let bed = profile(e.max(inlet), (lerp((2.0, deep), open), 0.7 * wide), shore);
            out.bed = (bed * 16.0).floor() as i16;
            let share = clamp01(1.0 - (-e - sand) / shape.blend.1).min(clamp01(4.0 * open));
            out.cut = percent(share);
            // Wide here and narrow there.
            let patches = noise(salts::FLOOR_GROWTH, 0.45 * p.floor + 30.0);
            let strip = 0.5 * (p.floor - wide).max(0.0) * (1.0 + 0.8 * patches);
            out.growth = signed((strip + wide - p.d) / 24.0);
            out.own = percent((open * 2.0 - 0.6 + 0.5 * patches).min(within));
            p.floor - wide - 8.0
        }
        FloorKind::Dry => {
            // The bed the river left: at both ends of the canyon it comes up to a bar of
            // sand. Its height here is over the sea.
            let wave = noise(salts::FLOOR_SHORE, 0.4 * shape.shore);
            let half = shape.wash.max(p.bank + 3.0) * (1.0 + 0.4 * wave);
            let pan = p.within(seed + salts::FLOOR_PAN, &shape.pans);
            let tongue = p.within(seed + salts::FLOOR_GRAVEL, &shape.tongues);
            let e = (half - p.d).max(pan * shape.pans.wide);
            let deep = lerp((-1.2, 0.8), smoothstep((open - 0.2) / 0.3));
            let bed = p.level + profile(e, (deep, 0.6 * half), (0.3, 1.5));
            let share = clamp01(1.0 - (-e - 3.0) / shape.blend.1).min(clamp01(4.0 * open));
            out.bed = (bed * 16.0).clamp(-32_000.0, 32_000.0).floor() as i16;
            out.cut = percent(share.min(within));
            // How far inside its edge, whichever way the land's water comes: down the
            // canyon, or out of a side canyon at the wall's foot.
            let inside = (4.0 * open).min(1.0 - (beyond - 4.0) / (shape.beyond - 8.0));
            out.along = (inside.clamp(0.0, 2.0) * f64::from(WHOLE)).floor() as u16;
            // Gravel over 0 and cracked mud under a half; red sand between.
            out.growth = signed(tongue.max(-0.45).min(-0.5 - 0.5 * pan));
            let patches = noise(salts::FLOOR_GROWTH, 0.45 * p.floor + 30.0);
            out.own = percent((open * 2.0 - 0.6 + 0.5 * patches).min(within));
            p.floor - half - 8.0
        }
    };

    // Fallen rock against the wall, in fans: the higher the wall the more, never
    // into the river's channel, and none where a side river comes in.
    // (By how far along the wall alone, or a fan would lie loose from it.)
    let side = if m.aside < 0.0 { 0.5 } else { 64.5 };
    let fan = gradient_noise(seed + salts::FLOOR_SCREE, m.up / shape.fan, side);
    let fan = match kind {
        FloorKind::River => smoothstep((fan + 0.05) / 0.6),
        _ => 0.25 + 0.75 * smoothstep((fan + 0.35) / 0.8),
    };
    let foot = (shape.fall * spot.height * fan).min(SCREE * room.max(0.0));
    let clear = spot.side.map_or(f64::MAX, |s| s.d - s.floor - 6.0);
    let scree = (foot + SCREE * beyond).min(SCREE * clear);
    let scree = if foot < 0.5 { -1.0 } else { scree };
    out.scree = (scree * 16.0).clamp(-64.0, 32_000.0).floor() as i16;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a place lies from the river's own bank goes by a block a block, over the seam
    /// between two arms round an islet too: that is what the floor's edge is laid by where a
    /// canyon narrows down to its river. By the arm whose middle is the nearest it went eight
    /// blocks at once between an arm of twenty blocks and one of a single block.
    #[test]
    fn the_rivers_bank_does_not_jump_between_two_arms() {
        let arm = |z: f64, half: f64, arm: u32| {
            let seg = move |k: f64| Seg {
                channel: [half; 2],
                arm,
                ..Seg::new([100.0 * k, z], [100.0 * (k + 1.0), z])
            };
            [0.0, 1.0, 2.0].map(seg)
        };
        let all = [arm(0.0, 10.0, 0), arm(160.0, 0.5, 1)].concat();
        let at = |z: i32| {
            let c = [150.0, f64::from(z)];
            // (No more of them than a place here needs.)
            on_the_trunk(&all, &close(&all, c, 0.5), c).expect("a trunk")
        };
        let bank = |z: i32| at(z).d - at(z).bank;
        for z in -20..180 {
            let step = (bank(z + 1) - bank(z)).abs();
            assert!(step < 1.0 + 1e-9, "{step} blocks at once at {z}");
        }
        // Beside each arm that is its own bank, and the nearer arm says all the rest.
        assert_eq!([at(60), at(120)].map(|p| p.bank), [10.0, 0.5]);
        assert_eq!([at(79), at(81)].map(|p| p.d), [79.0, 79.0]);
        assert_eq!([at(79), at(81)].map(|p| p.channel), [10.0, 0.5]);
    }

    /// No lip lies near the count where a branch gets one of its own: neither one of a river
    /// that rises, whose next pool waits, nor the only one of a river that never falls.
    #[test]
    fn no_lip_lies_at_a_branchs_mouth() {
        // A block up in fifty, and a pool 48 blocks long at the least.
        let least = 48.0;
        let lips = |up: f64, mouths: &[f64]| -> Vec<f64> {
            let points = (0..=1_000).map(f64::from).map(|at| (at, 100.0 + up * at));
            let pools = pools(points.collect(), least, None, mouths);
            pools[1..].iter().map(|p| 0.5 * f64::from(p.lip)).collect()
        };
        for up in [0.02, 0.0] {
            let free = lips(up, &[]);
            let mouth = free[free.len() / 2];
            let near = |lips: &[f64]| lips.iter().filter(|l| (*l - mouth).abs() < least).count();
            let kept = lips(up, &[mouth]);
            assert_eq!([near(&free), near(&kept)], [1, 0], "{mouth}: {kept:?}");
            assert!(!kept.is_empty() && kept.len() + 2 > free.len(), "{kept:?}");
        }
    }

    /// Where a river falls faster than its pools can follow the floor fades out evenly, past
    /// every lip and into a branch: what is left of it changes no faster than the river gets
    /// away from them. By each pool itself a third of it came or went at once at a lip.
    #[test]
    fn a_floor_fades_out_evenly() {
        // A block up in thirty, and a pool 48 blocks long at the least.
        let (least, far) = (48.0, 800);
        let level = |count: i32| 100.0 + f64::from(count) / 30.0;
        let points = |from: i32, up: i32| (0..=far / 4).map(move |k| (from + 4 * k, up + 4 * k));
        let river = |from: i32, up: i32, start: Option<i32>| {
            let points = points(from, up).map(|(at, up)| (f64::from(at), level(up)));
            pools(points.collect(), least, start, &[])
        };
        let trunk = river(0, 0, None);
        let mut rise = Rise::default();
        rise.add(&trunk, least, None);
        // One that comes in 460 blocks up, in the midst of a pool, is counted from 4,000 on.
        let mouth = trunk[..trunk.partition_point(|p| p.lip <= 920)].last();
        let branch = river(4_000, 460, mouth.map(|p| p.level));
        assert!(branch.len() > 5 && trunk.len() > 12);
        rise.add(&branch, least, Some(460.0));

        let left = |at: i32, up: i32| rise.left(level(up), 2 * at);
        let mut most: f64 = 0.0;
        for (from, up) in [(0, 0), (4_000, 460)] {
            for ((a, low), (b, high)) in points(from, up).zip(points(from, up).skip(1)) {
                most = most.max((left(a, low) - left(b, high)).abs());
            }
        }
        assert!(most < 0.05, "{most} of the floor at once");
        let there = left(460, 460);
        let into = (there - left(4_000, 460)).abs();
        assert!(into < 0.05, "{into} of it at the branch's mouth");
        assert_eq!([left(0, 0), left(4_800, 1_260)], [1.0, 0.0]);
        assert!((0.1..0.9).contains(&there), "{there} of it is left there");
    }
}
