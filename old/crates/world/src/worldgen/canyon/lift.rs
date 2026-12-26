//! The lift of each line of a canyon's record, `u` (`docs/PHASE3_ARCHITECTURE.md`
//! §12.21.2): at every point the highest it can be without breaking a bound.
//!
//! **The four bounds**, each on one point and each a rising function of other
//! points' `u` that is never below them:
//!
//! 1. never above the land's own lift: `u` is at most the least `U * P` over the
//!    channel round the point and the segments to its neighbours, so the
//!    channel lies under the lifted land all along;
//! 2. the water falls: never above a point upstream of it;
//! 3. it grows slowly upstream: by at most [`side_slope`] a block;
//! 4. no other line's term passes under its channel and banks: across them
//!    (the record's floor `f` either way, square to the line), every other
//!    line's term stands at least at the column's own ground lifted by `u`,
//!    that line's lift taken at the downstream end of the segment its nearest
//!    point lies on (by bound 2 the lower end). So where two floors meet (at
//!    a join) they stand at one height, and on a line's floor no other line's
//!    term is lower than its own: the record's winners, picked by a key
//!    without the ground, pick a lowest term there.
//!
//! **The search.** Each bound on a point is a rising function of one other
//! point's `u` and never below it, so the four together are one search in the
//! order of rising `u` (ties by the point's index): what is settled first
//! stays settled, and it ends at the highest `u` that breaks no bound
//! (`no_line_could_be_lifted_more`). Bound 4's columns are found after a first
//! search of bounds 1 to 3, which no point can be lifted above: only where
//! another line's term could come under that.
//!
//! The trunk keeps its level (`u = 0`) by decision; a line from outside the
//! lifted land keeps it by bounds 1 and 2 (where it enters, `P` is 0).
//!
//! Integers (1/256 block) throughout; positions are the record's floats, with
//! `+ - * /`, `sqrt` and `floor` only (Rule 1).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use super::walls::{WallPoint, Walls};

/// The channel width under which a line is a brook, blocks: its lift may grow
/// as fast as the canyon's wall rises (§12.21.2, bound 3). Chosen, not derived.
pub const BROOK: f64 = 4.0;

/// The channel width from which a line is a river, blocks, and how fast its
/// lift may grow upstream then, blocks a block. Chosen, not derived.
pub const RIVER: f64 = 16.0;
pub const RIVER_G: f64 = 0.02;

/// How `g` goes between a brook and a river (PROVISIONAL, §12.21.2): `true`,
/// its logarithm linear in the logarithm of the width (a power law, as real
/// streams' slopes fall with their size); `false`, `g` itself linear in it.
pub const SIDE_SLOPE_BY_POWER: bool = true;

/// How far a line's end may lie from the line it runs into and still join it,
/// blocks, where the two do not share the point (the trunk's line drawn on
/// from a neighbour, §12.21.4). Chosen, not derived.
pub const JOIN: f64 = 2.0;

/// How fast the lift of a line whose channel is `w` blocks wide may grow
/// upstream, blocks a block, in a canyon whose walls rise `s` a block on
/// average (§12.21.2, bound 3): `s` up to [`BROOK`] wide, [`RIVER_G`] from
/// [`RIVER`], and between by the logarithm of the width
/// ([`SIDE_SLOPE_BY_POWER`]). The logarithm is taken bit by bit with square
/// roots, so the answer is the same on every machine.
pub fn side_slope(s: f64, w: f64) -> f64 {
    if w <= BROOK {
        return s;
    }
    if w >= RIVER {
        return RIVER_G;
    }
    // `t = log(w / BROOK) / log(RIVER / BROOK)`, and `y = (RIVER_G / s)^t`,
    // a bit of `t` at a time: the k-th root of the ratio is k square roots.
    let (mut r, mut root, mut base) = (w / BROOK, RIVER / BROOK, RIVER_G / s);
    let (mut t, mut y, mut bit) = (0.0f64, 1.0f64, 1.0f64);
    for _ in 0..40 {
        root = root.sqrt();
        base = base.sqrt();
        bit *= 0.5;
        if r >= root {
            r /= root;
            t += bit;
            y *= base;
        }
    }
    if SIDE_SLOPE_BY_POWER {
        s * y
    } else {
        s + (RIVER_G - s) * t
    }
}

/// One line of a record before its lift: its node and arm, whether it is the
/// trunk's, its points upstream first (`l` the bed, `u` 0) and each point's
/// channel half width, blocks.
#[derive(Clone, Debug)]
pub(crate) struct Course {
    pub key: (i64, i64, u8),
    pub trunk: bool,
    pub pts: Vec<WallPoint>,
    pub hw: Vec<f64>,
}

/// What the search found, for the record and its tests.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lifts {
    /// Per course, per point, `u` (1/256 block).
    pub u: Vec<Vec<i64>>,
    /// Per course, the course it runs into and the point there, if any.
    pub down: Vec<Option<(usize, usize)>>,
    /// How many courses join another by a shared point, and how many by
    /// [`JOIN`].
    pub shared: usize,
    pub near: usize,
    /// Bound 4: how many of its columns bound a point by a line that keeps its
    /// level there, and how many by one whose lift the search finds.
    pub fixed: usize,
    pub linked: usize,
}

/// A link of the search, listed under the point it starts from: point `to`
/// lies downstream (`Down`), or upstream with the most `u` may grow over the
/// way (`Up`, 1/256 block), or its channel crosses a column of bound 4 where
/// this point is one end of the other line's segment (`Term`, by its index
/// among the columns).
#[derive(Clone, Copy, Debug)]
enum Link {
    Down(u32),
    Up(u32, i64),
    Term(u32, u32),
}

/// A column of bound 4: its ground without canyons and its tilt (1/256
/// block), and at the other line's nearest point its bed and how far beyond
/// its floor the column lies (blocks, 0 or less on it).
#[derive(Clone, Copy, Debug)]
struct Across {
    g: i32,
    t: i64,
    bed: f64,
    e: f64,
}

impl Across {
    /// The other line's term over the column's own ground with its lift `v`
    /// (1/256 block): `v` on its floor, else the higher of that and its wall.
    /// Rises with `v`, and never below it.
    fn over(&self, walls: &Walls, v: i64) -> i64 {
        if self.e <= 0.0 {
            return v;
        }
        let wall = walls.wall(self.t, self.bed + v as f64, self.e);
        v.max(wall.min(i64::from(i32::MAX)) - i64::from(self.g))
    }
}

/// The lift of every point of `courses` (§12.21.2). `steep` is the canyon's
/// `s`; `least_lift(a, b)` the least `U * P` over a rectangle of columns
/// (inclusive); `walls` the record of the same courses at `u = 0`, every one a
/// piece in the same order (whatever its reach), which the search reads the
/// other lines' terms from; `ground(x, z)` the ground without canyons.
pub(crate) fn search(
    courses: &[Course],
    steep: f64,
    least_lift: impl Fn([i32; 2], [i32; 2]) -> i32,
    walls: &Walls,
    ground: impl Fn(i32, i32) -> i32,
) -> Lifts {
    let n = courses.len();
    debug_assert_eq!(walls.pieces().len(), n, "a piece per course");
    let mut first = Vec::with_capacity(n + 1);
    first.push(0usize);
    for c in courses {
        first.push(first[first.len() - 1] + c.pts.len());
    }
    let total = first[n];
    let at = |c: usize, k: usize| first[c] + k;
    let mut lifts = Lifts {
        u: Vec::new(),
        down: vec![None; n],
        ..Lifts::default()
    };

    let (down, shared, near) = joins(courses);
    (lifts.down, lifts.shared, lifts.near) = (down, shared, near);

    // The links, and what bound 3 lets grow over each.
    let mut links: Vec<Vec<Link>> = vec![Vec::new(); total];
    let grow = |c: usize, k: usize, d: f64| -> i64 {
        let g = side_slope(steep, 2.0 * courses[c].hw[k]);
        (g * 256.0 * d).floor() as i64
    };
    for (c, course) in courses.iter().enumerate() {
        for k in 0..course.pts.len().saturating_sub(1) {
            let (a, b) = (course.pts[k], course.pts[k + 1]);
            let d = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
            let (i, j) = (at(c, k), at(c, k + 1));
            links[i].push(Link::Down(j as u32));
            links[j].push(Link::Up(i as u32, grow(c, k, d)));
        }
        if let Some((b, k)) = lifts.down[c] {
            let last = course.pts.len() - 1;
            let (p, q) = (course.pts[last], courses[b].pts[k]);
            let d = ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt();
            let (i, j) = (at(c, last), at(b, k));
            links[i].push(Link::Down(j as u32));
            links[j].push(Link::Up(i as u32, grow(c, last, d)));
        }
    }

    // Bound 1, and the trunk's level.
    let mut cap = vec![0i64; total];
    for (c, course) in courses.iter().enumerate() {
        if course.trunk {
            continue;
        }
        let len = course.pts.len();
        for k in 0..len {
            let seg = |a: usize, b: usize| {
                let (p, q) = (course.pts[a], course.pts[b]);
                ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt()
            };
            let mut r = course.hw[k];
            let mut s = 0.0f64;
            if k > 0 {
                r = r.max(course.hw[k - 1]);
                s = s.max(seg(k - 1, k));
            }
            if k + 1 < len {
                r = r.max(course.hw[k + 1]);
                s = s.max(seg(k, k + 1));
            }
            let r = r + s + 1.0;
            let p = course.pts[k];
            let lo = [(p.x - r).floor() as i32, (p.z - r).floor() as i32];
            let hi = [(p.x + r).ceil() as i32, (p.z + r).ceil() as i32];
            cap[at(c, k)] = i64::from(least_lift(lo, hi)).max(0);
        }
    }

    // Bounds 1 to 3 alone: no point is lifted more than this.
    let top = settle(&cap, &links, &[], walls);

    // Bound 4: across each point they lift, the floor either way, every other
    // line that can reach a column there and whose term could come under the
    // point's lift. A line whose lift is 0 at the downstream end of its segment
    // there (the trunk, a line from outside) bounds the point now; any other,
    // by a link from that end.
    let mut terms: Vec<Across> = Vec::new();
    for (c, course) in courses.iter().enumerate() {
        let len = course.pts.len();
        for k in 0..len {
            let i = at(c, k);
            if top[i] == 0 {
                continue;
            }
            let (a, b) = (
                course.pts[k.saturating_sub(1)],
                course.pts[(k + 1).min(len - 1)],
            );
            let (tx, tz) = (b.x - a.x, b.z - a.z);
            let tl = (tx * tx + tz * tz).sqrt();
            if tl == 0.0 {
                continue;
            }
            let (nx, nz) = (-tz / tl, tx / tl);
            let p = course.pts[k];
            let reach = p.f.floor() as i32;
            let mut seen: Vec<(i32, i32)> = Vec::new();
            for s in -reach..=reach {
                let (x, z) = (
                    (p.x + nx * f64::from(s)).floor() as i32,
                    (p.z + nz * f64::from(s)).floor() as i32,
                );
                if seen.contains(&(x, z)) {
                    continue;
                }
                seen.push((x, z));
                let listed = walls.listed(x, z);
                if listed.iter().all(|&r| r as usize == c) {
                    continue;
                }
                let (g, t) = (ground(x, z), walls.tilt(x, z));
                for &r in listed {
                    let r = r as usize;
                    if r == c {
                        continue;
                    }
                    // Its term is at least its wall's least there.
                    if walls
                        .least_wall(r as u32, x, z)
                        .is_some_and(|w| w - f64::from(g) >= top[i] as f64)
                    {
                        continue;
                    }
                    let (n, m, _) = walls.near_at(r as u32, f64::from(x), f64::from(z));
                    let across = Across {
                        g,
                        t,
                        bed: n.l,
                        e: n.d - n.f,
                    };
                    let least = across.over(walls, 0);
                    if least >= top[i] {
                        continue;
                    }
                    // The segment's downstream end: by bound 2 the lower.
                    let e = at(r, (m + 1).min(courses[r].pts.len() - 1));
                    if top[e] == 0 {
                        cap[i] = cap[i].min(least);
                        lifts.fixed += 1;
                    } else {
                        let id = terms.len() as u32;
                        terms.push(across);
                        links[e].push(Link::Term(i as u32, id));
                        lifts.linked += 1;
                    }
                }
            }
        }
    }
    let u = settle(&cap, &links, &terms, walls);
    lifts.u = (0..n).map(|c| u[first[c]..first[c + 1]].to_vec()).collect();
    lifts
}

/// Where each course runs into another (bounds 2 and 3): the course whose
/// first point is its last, to the bit (the first such); failing that, the
/// nearest point of another course within [`JOIN`] (ties to the lower course,
/// then the lower point), unless that one runs into this one. With how many
/// joined each way.
pub(crate) fn joins(courses: &[Course]) -> (Vec<Option<(usize, usize)>>, usize, usize) {
    let n = courses.len();
    let (mut down, mut shared, mut near) = (vec![None; n], 0, 0);
    // The points kept in squares of `2 * JOIN`: a point within JOIN of an
    // end lies in one of the nine round the end's.
    let mut starts: BTreeMap<(u64, u64), Vec<usize>> = BTreeMap::new();
    let mut squares: BTreeMap<(i64, i64), Vec<(usize, usize)>> = BTreeMap::new();
    let square = |v: f64| (v / (2.0 * JOIN)).floor() as i64;
    for (c, course) in courses.iter().enumerate() {
        let p = course.pts[0];
        starts
            .entry((p.x.to_bits(), p.z.to_bits()))
            .or_default()
            .push(c);
        for (k, q) in course.pts.iter().enumerate() {
            squares
                .entry((square(q.x), square(q.z)))
                .or_default()
                .push((c, k));
        }
    }
    for (c, course) in courses.iter().enumerate() {
        let p = course.pts[course.pts.len() - 1];
        if let Some(b) = starts
            .get(&(p.x.to_bits(), p.z.to_bits()))
            .and_then(|v| v.iter().find(|&&b| b != c))
        {
            down[c] = Some((*b, 0));
            shared += 1;
            continue;
        }
        let mut best: Option<(f64, usize, usize)> = None;
        let (i, j) = (square(p.x), square(p.z));
        for (b, k) in (j - 1..=j + 1)
            .flat_map(|j| (i - 1..=i + 1).map(move |i| (i, j)))
            .filter_map(|s| squares.get(&s))
            .flatten()
            .copied()
        {
            if b == c {
                continue;
            }
            let q = courses[b].pts[k];
            let d = ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt();
            if d <= JOIN && best.is_none_or(|e| (d, b, k) < e) {
                best = Some((d, b, k));
            }
        }
        if let Some((_, b, k)) = best {
            // Never a loop: the course it would run into must not run into it.
            let mut v = Some(b);
            let mut steps = 0;
            while let Some(x) = v {
                if x == c || steps > n {
                    break;
                }
                v = down[x].map(|(y, _)| y);
                steps += 1;
            }
            if v.is_none() {
                down[c] = Some((b, k));
                near += 1;
            }
        }
    }
    (down, shared, near)
}

/// The highest `u` under `cap` and `links` (bound 4's over `terms`, of
/// `walls`): one search in the order of rising `u`, ties by the point's index.
/// Every link's bound rises with the `u` it starts from and is never below
/// it, so what is settled first stays settled.
fn settle(cap: &[i64], links: &[Vec<Link>], terms: &[Across], walls: &Walls) -> Vec<i64> {
    let total = cap.len();
    let mut u: Vec<i64> = cap.iter().map(|c| (*c).max(0)).collect();
    let mut done = vec![false; total];
    let mut heap: BinaryHeap<Reverse<(i64, u32)>> =
        (0..total).map(|i| Reverse((u[i], i as u32))).collect();
    while let Some(Reverse((v, i))) = heap.pop() {
        let i = i as usize;
        if done[i] || v != u[i] {
            continue;
        }
        done[i] = true;
        for link in &links[i] {
            let (j, w) = match *link {
                Link::Down(j) => (j as usize, v),
                Link::Up(j, grow) => (j as usize, v + grow),
                Link::Term(j, id) => (j as usize, terms[id as usize].over(walls, v)),
            };
            if !done[j] && w < u[j] {
                u[j] = w;
                heap.push(Reverse((w, j as u32)));
            }
        }
    }
    u
}
