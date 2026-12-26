//! The lift of the lines, `u` (§12.21.2, the side canyons, §12.21.11 PR 3): the
//! search's answer against its four bounds worked out again here, point by
//! point, on both test canyons.

use std::sync::Arc;

use super::lift::{
    self, joins, side_slope, Course, Lifts, BROOK, JOIN, RIVER, RIVER_G, SIDE_SLOPE_BY_POWER,
};
use super::tests_walls::{fixture, Fixture};
use super::walls::{self, Climb};
use super::*;
use crate::worldgen::hydro::Hydro;
use crate::worldgen::map::rock::Stack;

impl Fixture {
    /// The canyon's record made again, with every line it drew and what the
    /// search of their lift found.
    pub(super) fn made(&self) -> walls::Made {
        let climb = Arc::new(Climb::new(Stack::new(self.maps.seed(), false)));
        walls::made(&Hydro::new(self.maps.clone()), self.canyon(), climb)
    }
}

/// Where each course runs into another, found here by brute force: the course
/// whose first point is its last, else the nearest point of another within
/// [`JOIN`] (nearest first, then the lower course and point), never round a
/// loop.
fn joints(courses: &[Course]) -> Vec<Option<(usize, usize)>> {
    let n = courses.len();
    let mut down: Vec<Option<(usize, usize)>> = vec![None; n];
    for c in 0..n {
        let p = courses[c].pts[courses[c].pts.len() - 1];
        if let Some(b) =
            (0..n).find(|&b| b != c && courses[b].pts[0].x == p.x && courses[b].pts[0].z == p.z)
        {
            down[c] = Some((b, 0));
            continue;
        }
        let mut best: Option<(f64, usize, usize)> = None;
        for b in (0..n).filter(|&b| b != c) {
            for (k, q) in courses[b].pts.iter().enumerate() {
                let d = ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt();
                if d <= JOIN && best.is_none_or(|e| (d, b, k) < e) {
                    best = Some((d, b, k));
                }
            }
        }
        if let Some((_, b, k)) = best {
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
            }
        }
    }
    down
}

#[test]
fn side_slope_is_s_for_a_brook_and_a_rivers_from_sixteen() {
    for s in [1.0, 1.52, 2.4, 3.97, 5.0] {
        assert_eq!(side_slope(s, 0.5), s);
        assert_eq!(side_slope(s, BROOK), s);
        assert_eq!(side_slope(s, RIVER), RIVER_G);
        assert_eq!(side_slope(s, 400.0), RIVER_G);
        // Halfway on the logarithm of the width: the mean of the two on the
        // logarithm of `g` (a power law), or of `g` itself.
        let half = side_slope(s, (BROOK * RIVER).sqrt());
        let want = if SIDE_SLOPE_BY_POWER {
            (s * RIVER_G).sqrt()
        } else {
            (s + RIVER_G) / 2.0
        };
        assert!((half - want).abs() <= 1e-9 * want, "{s}: {half} for {want}");
        // A quarter of the way: the power law's `s^(3/4) * 0.02^(1/4)`.
        let quarter = side_slope(s, (BROOK.powi(3) * RIVER).sqrt().sqrt());
        let want = if SIDE_SLOPE_BY_POWER {
            (s * (s * RIVER_G).sqrt()).sqrt()
        } else {
            s + (RIVER_G - s) / 4.0
        };
        assert!(
            (quarter - want).abs() <= 1e-9 * want,
            "{s}: {quarter} for {want}"
        );
        // Never rising with the width, and from one end to the other.
        let mut last = s;
        for k in 0..=2_000 {
            let w = BROOK + (RIVER - BROOK) * f64::from(k) / 2_000.0;
            let g = side_slope(s, w);
            assert!(g <= last && g >= RIVER_G, "{s}: {g} at {w}");
            last = g;
        }
        assert!(side_slope(s, BROOK + 1e-9) > s * 0.999_999);
        assert!(side_slope(s, RIVER - 1e-9) < RIVER_G * 1.000_001);
    }
}

#[test]
fn a_line_joins_the_one_it_runs_into() {
    let course = |pts: &[(f64, f64)]| Course {
        key: (0, 0, 0),
        trunk: false,
        pts: pts
            .iter()
            .map(|&(x, z)| walls::WallPoint {
                x,
                z,
                l: 0.0,
                f: 2.0,
                u: 0.0,
            })
            .collect(),
        hw: vec![1.0; pts.len()],
    };
    let b: Vec<(f64, f64)> = (0..6).map(|k| (10.0 + 2.0 * f64::from(k), 0.0)).collect();
    let courses = [
        // 0 and 1 meet where 2 starts: both run into it, not into each other.
        course(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)]),
        course(&[(10.0, -10.0), (10.0, -5.0), (10.0, 0.0)]),
        // 2 runs into 9, which starts where it ends.
        course(&b),
        // 3 ends 1.9 from 2's third point: it joins there; 4 ends 2.1 from
        // its fourth: it does not.
        course(&[(14.0, 10.0), (14.0, 5.0), (14.0, 1.9)]),
        course(&[(16.0, 10.0), (16.0, 5.0), (16.0, 2.1)]),
        // 5 ends as near 2's fifth and sixth points as 9's first: the lower
        // course, then the lower point.
        course(&[(19.0, 10.0), (19.0, 5.0), (19.0, 1.0)]),
        // 6 ends a block from 7's first point; 7 comes back to a block from
        // 6's second, which would be a loop.
        course(&[(30.0, 0.0), (35.0, 0.0), (40.0, 0.0)]),
        course(&[(40.0, 1.0), (45.0, 5.0), (35.0, 1.0)]),
        // 8 ends 1.8 from 9's second point.
        course(&[(24.0, 10.0), (24.0, 5.0), (24.0, 1.5)]),
        course(&[(20.0, 0.0), (25.0, 0.0), (30.0, -10.0)]),
    ];
    let (down, shared, near) = joins(&courses);
    assert_eq!(
        down,
        [
            Some((2, 0)),
            Some((2, 0)),
            Some((9, 0)),
            Some((2, 2)),
            None,
            Some((2, 4)),
            Some((7, 0)),
            None,
            Some((9, 1)),
            None,
        ]
    );
    assert_eq!((shared, near), (3, 4));
}

#[test]
fn a_line_rises_from_the_one_it_joins_by_the_least_bound() {
    // A trunk on the ground along z = 0, its floor half a block either way;
    // a line down x = 50 ends 2 blocks from its point (50, 0), off that floor,
    // where the trunk's plain wall at `s` 3 stands 1.5 blocks beyond it: 1,152
    // over the land. Across the join the line may rise `g` a block over the
    // trunk (bound 3); at its last point no other line's term may stand under
    // it (bound 4). A river 16 wide rises 0.02 a block: bound 3 holds it at
    // 10. A brook rises `s`: bound 3 would allow 1,536, and the trunk's wall
    // holds it at 1,152, though the least that wall can be from its box is
    // more than half of what bound 3 allows.
    const G0: i32 = 64 * 256;
    let point = |x: f64, z: f64, f: f64| walls::WallPoint {
        x,
        z,
        l: f64::from(G0),
        f,
        u: 0.0,
    };
    let trunk: Vec<_> = (0..=10)
        .map(|k| point(10.0 * f64::from(k), 0.0, 0.5))
        .collect();
    for (hw, last) in [(8.0, 10), (1.0, 1_152)] {
        let side: Vec<_> = (0..=6)
            .map(|k| point(50.0, 62.0 - 10.0 * f64::from(k), hw))
            .collect();
        let every = walls::Walls::of_lines(
            3.0,
            vec![trunk.clone(), side.clone()],
            1_000.0,
            ([-256, -256], [256, 256]),
        );
        let courses = [
            Course {
                key: (0, 0, 0),
                trunk: true,
                pts: trunk.clone(),
                hw: vec![0.5; trunk.len()],
            },
            Course {
                key: (1, 0, 0),
                trunk: false,
                pts: side,
                hw: vec![hw; 7],
            },
        ];
        let lifts = lift::search(&courses, 3.0, |_, _| 50 * 256, &every, |_, _| G0);
        assert_eq!(lifts.down, [None, Some((0, 5))], "a join 2 blocks off");
        assert_eq!(lifts.u[0], vec![0; 11], "the trunk keeps its level");
        assert_eq!(lifts.u[1][6], last, "a channel {} wide", 2.0 * hw);
    }
}

#[test]
fn the_least_lift_of_a_rectangle_is_its_lowest_column() {
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        let (lo, hi) = c.lifted_area();
        let (mut checked, mut on_front) = (0, 0);
        for k in 0..400i64 {
            let r = |s: i64| crate::worldgen::map::hashing::hash(77, k, s) as i64;
            let x = lo[0] - 200 + r(0).rem_euclid(i64::from(hi[0] - lo[0] + 400)) as i32;
            let z = lo[1] - 200 + r(1).rem_euclid(i64::from(hi[1] - lo[1] + 400)) as i32;
            let (w, h) = (r(2).rem_euclid(300) as i32, r(3).rem_euclid(300) as i32);
            let (a, b) = ([x, z], [x + w, z + h]);
            let mut least = i32::MAX;
            for zz in a[1]..=b[1] {
                for xx in a[0]..=b[0] {
                    least = least.min(c.lift_at(xx, zz));
                }
            }
            assert_eq!(c.min_lift_in(a, b), least, "{kind:?}: {a:?} {b:?}");
            checked += 1;
            on_front += usize::from(least > 0 && least < c.lift);
        }
        assert!(
            checked == 400 && on_front > 20,
            "{kind:?}: {on_front} on the front"
        );
    }
}

#[test]
fn lines_from_outside_keep_their_level_and_side_canyons_rise_upstream() {
    // (The wide test canyon's lines of `A_SIDE` all come from outside: the
    // side canyons are the narrow one's.)
    let (mut all_lifted, mut all_part_way) = (0usize, 0usize);
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        let walls::Made { courses, lifts, .. } = f.made();
        let down = joints(&courses);
        // A point is from outside where it or a point upstream of it lies
        // where `P` is 0.
        let col = |p: &walls::WallPoint| (p.x.floor() as i32, p.z.floor() as i32);
        let mut outside: Vec<Vec<bool>> = courses
            .iter()
            .map(|co| {
                let mut seen = false;
                co.pts
                    .iter()
                    .map(|p| {
                        let (x, z) = col(p);
                        seen |= c.lift_at(x, z) == 0;
                        seen
                    })
                    .collect()
            })
            .collect();
        loop {
            let mut changed = false;
            for a in 0..courses.len() {
                let Some((b, k)) = down[a] else { continue };
                if outside[a][courses[a].pts.len() - 1] && !outside[b][k] {
                    for v in &mut outside[b][k..] {
                        *v = true;
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let (mut deep_outside, mut lifted, mut part_way) = (0usize, 0usize, 0usize);
        for (i, co) in courses.iter().enumerate() {
            let u = &lifts.u[i];
            for (k, p) in co.pts.iter().enumerate() {
                let (x, z) = col(p);
                let lift = c.lift_at(x, z);
                if co.trunk || outside[i][k] {
                    assert_eq!(u[k], 0, "{kind:?}: {:?} lifted at {x} {z}", co.key);
                    if lift > 0 {
                        assert_eq!(f.ground(x, z), f.g(x, z), "{kind:?}: {x} {z} off its level");
                        deep_outside += usize::from(lift >= c.lift / 2);
                    }
                    continue;
                }
                // On the lifted land: under the land's lift, never more than
                // upstream, and growing upstream by `g` a block at most.
                assert!(u[k] <= i64::from(c.lift), "{kind:?}: {:?}", co.key);
                if let Some(q) = co.pts.get(k + 1) {
                    let d = ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt();
                    let grow = (side_slope(c.steep, 2.0 * co.hw[k]) * 256.0 * d).floor() as i64;
                    assert!(u[k] >= u[k + 1], "{kind:?}: {:?} rises downstream", co.key);
                    assert!(
                        u[k] - u[k + 1] <= grow,
                        "{kind:?}: {:?} grows too fast",
                        co.key
                    );
                }
                lifted += usize::from(u[k] > 0);
                part_way += usize::from(u[k] > 0 && u[k] < i64::from(lift));
            }
        }
        eprintln!(
            "{kind:?}: {deep_outside} points from outside deep in the lift, {lifted} lifted, \
             {part_way} of them part of the way (a side canyon); joins {} shared, {} near; \
             bound 4 {} columns fixed, {} linked",
            lifts.shared, lifts.near, lifts.fixed, lifts.linked
        );
        assert!(deep_outside > 500, "{kind:?}: {deep_outside} deep");
        all_lifted += lifted;
        all_part_way += part_way;
        // The trunk all along the stretch, and its floor `F` across, as 1b
        // pinned it.
        let walls = f.walls();
        let trunk: Vec<walls::WallPoint> = walls
            .pieces()
            .iter()
            .filter(|p| p.trunk)
            .flat_map(|p| walls.points_of(p).iter().copied())
            .collect();
        for s in &c.stretch {
            let near = trunk
                .iter()
                .map(|q| ((q.x - s[0]).powi(2) + (q.z - s[1]).powi(2)).sqrt())
                .fold(f64::MAX, f64::min);
            assert!(
                near <= 400.0,
                "{kind:?}: the trunk {near:.0} from the stretch"
            );
        }
        let mut floor = 0;
        for p in walls.pieces().iter().filter(|p| p.trunk) {
            let pts = walls.points_of(p);
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
            if len < 1.0 {
                continue;
            }
            let (nx, nz) = (-(b.z - a.z) / len, (b.x - a.x) / len);
            for q in pts {
                for side in [-0.9, 0.9] {
                    let (x, z) = (
                        (q.x + nx * side * c.floor).floor() as i32,
                        (q.z + nz * side * c.floor).floor() as i32,
                    );
                    if c.lift_at(x, z) < c.lift / 2 {
                        continue;
                    }
                    assert_eq!(f.ground(x, z), f.g(x, z), "{kind:?}: {x} {z} off the floor");
                    floor += 1;
                }
            }
        }
        assert!(floor > 200, "{kind:?}: {floor} columns of the floor");
    }
    assert!(
        all_lifted > 200 && all_part_way > 100,
        "{all_lifted} points lifted, {all_part_way} of them part of the way"
    );
}

/// A cap far over any lift a canyon gives (a million blocks): it holds only a
/// line that runs into no other in the land drawn, and bounds 2 to 4 hold the
/// rest.
const RELAXED: i32 = 1 << 28;

#[test]
fn no_line_could_be_lifted_more() {
    // Every point's `u` is the least of its four bounds, worked out again here
    // from the lines (and 0 where that is under 0): never over one, and one
    // more breaks one. The trunk keeps its level by decision. Then the search
    // again with bound 1 out of the way, where bounds 2 to 4 do all the
    // holding: it is exact for any cap.
    let (mut by, mut relaxed_by) = ([0usize; 4], [0usize; 4]);
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        // `every` holds every line drawn, at `u = 0`, a piece for each
        // in the order of the courses.
        let walls::Made {
            every,
            courses,
            lifts,
            ..
        } = f.made();
        let least_lift = |p: &walls::WallPoint, r: f64| {
            let mut b1 = i64::MAX;
            for z in (p.z - r).floor() as i32..=(p.z + r).ceil() as i32 {
                for x in (p.x - r).floor() as i32..=(p.x + r).ceil() as i32 {
                    b1 = b1.min(i64::from(c.lift_at(x, z)));
                }
            }
            b1
        };
        let (checked, walls_checked) =
            check_bounds(kind, &f, &every, &courses, &lifts, least_lift, &mut by);
        eprintln!(
            "{kind:?}: {checked} points and {walls_checked} least walls; the bound that holds \
             a lifted one (1 to 4), both kinds so far: {by:?}"
        );
        // The wide test canyon holds 810 points since its walls became as steep
        // as the narrow one's (§12.21.2, 2026-12-22): its margin is half as wide.
        assert!(checked > 500, "{kind:?}: {checked} points");
        assert!(
            walls_checked > 10_000,
            "{kind:?}: {walls_checked} least walls"
        );
        let relaxed = lift::search(&courses, c.steep, |_, _| RELAXED, &every, |x, z| f.g(x, z));
        let (checked, _) = check_bounds(
            kind,
            &f,
            &every,
            &courses,
            &relaxed,
            |_, _| i64::from(RELAXED),
            &mut relaxed_by,
        );
        eprintln!(
            "{kind:?} without bound 1: {checked} points; the bound that holds a lifted \
             one, both kinds so far: {relaxed_by:?}"
        );
    }
    assert!(
        by.iter().all(|n| *n > 10),
        "every bound holds some point: {by:?}"
    );
    assert!(
        relaxed_by[1..].iter().all(|n| *n > 10),
        "without bound 1, every other bound holds some point: {relaxed_by:?}"
    );
}

/// Each point's `u` in `lifts` against its four bounds worked out again,
/// bound 1 by `b1` from the point and the half side of its square; counts in
/// `by` the lifted points each bound holds. How many points, and how many
/// least walls it checked.
fn check_bounds(
    kind: Kind,
    f: &Fixture,
    every: &walls::Walls,
    courses: &[Course],
    lifts: &Lifts,
    b1: impl Fn(&walls::WallPoint, f64) -> i64,
    by: &mut [usize; 4],
) -> (usize, usize) {
    let c = f.canyon();
    let down = joints(courses);
    assert_eq!(down, lifts.down, "{kind:?}: the joints");
    let mut ups: Vec<Vec<(usize, usize)>> = vec![Vec::new(); courses.len()];
    for (a, d) in down.iter().enumerate() {
        if let Some((b, _)) = d {
            ups[*b].push((a, courses[a].pts.len() - 1));
        }
    }
    let dist = |p: &walls::WallPoint, q: &walls::WallPoint| {
        ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt()
    };
    let (mut checked, mut walls_checked) = (0usize, 0usize);
    for (i, co) in courses.iter().enumerate() {
        if co.trunk {
            continue;
        }
        let u = &lifts.u[i];
        let len = co.pts.len();
        for k in 0..len {
            let p = co.pts[k];
            // 1: the least lift over the channel and the segments either
            // side.
            let mut r = co.hw[k];
            let mut s = 0.0f64;
            if k > 0 {
                r = r.max(co.hw[k - 1]);
                s = s.max(dist(&co.pts[k - 1], &p));
            }
            if k + 1 < len {
                r = r.max(co.hw[k + 1]);
                s = s.max(dist(&p, &co.pts[k + 1]));
            }
            let b1 = b1(&p, r + s + 1.0);
            // 2: no point upstream lower.
            let mut b2 = i64::MAX;
            if k > 0 {
                b2 = u[k - 1];
            }
            for &(a, last) in &ups[i] {
                if down[a] == Some((i, k)) {
                    b2 = b2.min(lifts.u[a][last]);
                }
            }
            // 3: the point downstream, and what may grow over the way.
            let next = if k + 1 < len {
                Some((i, k + 1))
            } else {
                down[i]
            };
            let b3 = next.map_or(i64::MAX, |(j, m)| {
                let d = dist(&p, &courses[j].pts[m]);
                lifts.u[j][m] + (side_slope(c.steep, 2.0 * co.hw[k]) * 256.0 * d).floor() as i64
            });
            // 4: across the floor, every other line's term over the
            // column's own ground, its lift the lower of the two ends of
            // the segment its nearest point lies on. (And where the
            // search skips a line by its least wall, that is no more
            // than its wall.)
            let mut b4 = i64::MAX;
            let (a, b) = (co.pts[k.saturating_sub(1)], co.pts[(k + 1).min(len - 1)]);
            let (tx, tz) = (b.x - a.x, b.z - a.z);
            let tl = (tx * tx + tz * tz).sqrt();
            if tl > 0.0 {
                let (nx, nz) = (-tz / tl, tx / tl);
                let reach = p.f.floor() as i32;
                for s in -reach..=reach {
                    let (x, z) = (
                        (p.x + nx * f64::from(s)).floor() as i32,
                        (p.z + nz * f64::from(s)).floor() as i32,
                    );
                    let g = f.g(x, z);
                    let t = every.tilt(x, z);
                    for &w in every.listed(x, z) {
                        let r = w as usize;
                        if r == i {
                            continue;
                        }
                        let (n, m, along) = every.near_at(w, f64::from(x), f64::from(z));
                        let pts = &courses[r].pts;
                        let m1 = (m + 1).min(pts.len() - 1);
                        let v = lifts.u[r][m].min(lifts.u[r][m1]);
                        let over = if n.d <= n.f {
                            v
                        } else {
                            let bed = pts[m].l + (pts[m1].l - pts[m].l) * along;
                            let wall = every.wall(t, bed + v as f64, n.d - n.f);
                            if let Some(least) = every.least_wall(w, x, z) {
                                assert!(least <= wall as f64, "{kind:?}: {x} {z} line {r}");
                                walls_checked += 1;
                            }
                            v.max(wall.min(i64::from(i32::MAX)) - i64::from(g))
                        };
                        b4 = b4.min(over);
                    }
                }
            }
            let least = b1.min(b2).min(b3).min(b4).max(0);
            assert_eq!(
                u[k], least,
                "{kind:?}: {:?} point {k} at {} {}: bounds {b1} {b2} {b3} {b4}",
                co.key, p.x, p.z
            );
            checked += 1;
            if u[k] > 0 {
                for (n, b) in [b1, b2, b3, b4].into_iter().enumerate() {
                    by[n] += usize::from(b == u[k]);
                }
            }
        }
    }
    (checked, walls_checked)
}

#[test]
fn the_least_lift_finds_a_dip_inside_a_rectangle() {
    // `P` with a dip at every other inner point of its lattice, 0 on the
    // lattice's edge as beyond it: a rectangle's least lies inside it, on a
    // line of the lattice, where its corners do not show it.
    let (w, h) = (6usize, 6usize);
    let p: Vec<u16> = (0..w * h)
        .map(|k| {
            let (i, j) = (k % w, k / w);
            if i == 0 || j == 0 || i == w - 1 || j == h - 1 {
                0
            } else if (i + j) % 2 == 0 {
                20_000
            } else {
                60_000
            }
        })
        .collect();
    let (x0, z0) = (-2 * P_STEP, 4 * P_STEP);
    let c = Canyon {
        kind: Kind::Narrow,
        lift: 256 * 200,
        steep: 4.0,
        floor: 20.0,
        half: 3_000.0,
        start: (0, 0),
        nodes: 1,
        stretch: Vec::new(),
        area: 0,
        joins: 0,
        bottom: None,
        field: PField::new(x0, z0, w, h, p),
    };
    let span = (w as i32 - 1) * P_STEP;
    let (mut checked, mut inside) = (0, 0);
    for k in 0..300i64 {
        let r = |s: i64| crate::worldgen::map::hashing::hash(78, k, s) as i64;
        let x = x0 - 20 + r(0).rem_euclid(i64::from(span + 40)) as i32;
        let z = z0 - 20 + r(1).rem_euclid(i64::from(span + 40)) as i32;
        let (dx, dz) = (r(2).rem_euclid(260) as i32, r(3).rem_euclid(260) as i32);
        let (a, b) = ([x, z], [x + dx, z + dz]);
        let mut least = i32::MAX;
        for zz in a[1]..=b[1] {
            for xx in a[0]..=b[0] {
                least = least.min(c.lift_at(xx, zz));
            }
        }
        assert_eq!(c.min_lift_in(a, b), least, "{a:?} {b:?}");
        let corners =
            [(a[0], a[1]), (b[0], a[1]), (a[0], b[1]), (b[0], b[1])].map(|(x, z)| c.lift_at(x, z));
        checked += 1;
        inside += usize::from(least < *corners.iter().min().unwrap());
    }
    assert!(
        checked == 300 && inside > 30,
        "{inside} rectangles whose least lies inside"
    );
}
