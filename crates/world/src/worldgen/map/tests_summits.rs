//! The summits that stand alone and the patches of steep hills (`summits.rs`,
//! `docs/MOUNTAINS.md` §8.1, issue #357).
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use super::check::downhill;
use super::hashing::{hash, hi01, lo01};
use super::maps::{Maps, View};
use super::summits::{
    hills_weight, Summit, CELL, FLANK, GENTLE, HILLS, KINDS, OFF_RANGES, OFF_THE_START, ON_LAND,
    STEEPEST,
};
use super::tests_ranges::plateaus;
use super::*;
use crate::worldgen::{maps_seed, WorldGen, SEA_LEVEL};

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn steep(seed: u64) -> RangeSteepness {
    Maps::steep_of_the_game(seed, LandRules::DECIDED)
}

fn game(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, steep(seed)).with_rules(LandRules::DECIDED)
}

/// The first `count` summits of `maps` round the origin that are of a kind `of` and whose
/// land is all land: the middle and eight places at its foot.
fn some_on_land(maps: &Maps, of: impl Fn(usize) -> bool, count: usize) -> Vec<Summit> {
    let mut cells: Vec<(i64, i64)> = (-8..8).flat_map(|j| (-8..8).map(move |i| (i, j))).collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    let land = |x: f64, z: f64| maps.land().sample(x, z).0 > 0.02;
    cells
        .into_iter()
        .filter_map(|(i, j)| maps.steepness().summit(i, j))
        .filter(|s| {
            let r = s.foot * 1.2;
            let foot = [-1.0, 0.0, 1.0].map(|a| [-1.0, 0.0, 1.0].map(|b| (a, b)));
            of(s.kind) && (foot.as_flattened().iter()).all(|&(a, b)| land(s.x + a * r, s.z + b * r))
        })
        .take(count)
        .collect()
}

/// Two summits of each kind, each in another world: with its seed and its maps.
pub(super) fn of_each_kind() -> Vec<(u64, Arc<Maps>, Summit)> {
    let maps = SEEDS.map(Maps::for_the_game);
    let mut out = vec![];
    for k in 0..KINDS.len() {
        for w in [k % 3, (k + 1) % 3] {
            let found = some_on_land(&maps[w], |of| of == k, 1);
            let s = *found.first().expect("a summit of every kind");
            out.push((SEEDS[w], maps[w].clone(), s));
        }
    }
    out
}

fn length(x: f64, z: f64) -> f64 {
    (x * x + z * z).sqrt()
}

/// The highest ground within `r` blocks of `(x, z)` along both axes, at 32 blocks, and where.
pub(super) fn top_near(maps: &Maps, (x, z): (f64, f64), r: i32) -> (f64, i32, i32) {
    let (x0, z0) = (x as i32 - r, z as i32 - r);
    let view = maps.view_lod(1, [x0, z0], [x0 + 2 * r, z0 + 2 * r]);
    let mut top = (f64::MIN, 0, 0);
    for z in (z0..=z0 + 2 * r).step_by(32) {
        for x in (x0..=x0 + 2 * r).step_by(32) {
            let h = f64::from(view.ground_lod(x, z)) / 256.0;
            if h > top.0 {
                top = (h, x, z);
            }
        }
    }
    top
}

/// **A summit is one mountain, whichever cell a place lies in**: a place is carried by the
/// summit that carries it highest of all, not of those the short cut happens to look at, and
/// an area's memory gives what the shared path gives. And it goes on smoothly.
///
/// A summit's middle lies 3.6 km or more inside its cell, so few reach over a side of it:
/// they are looked for, and most of the places tried lie past that side.
#[test]
fn a_summit_has_no_seam_where_a_cell_ends() {
    let (mut outside, mut over) = (0, 0);
    for seed in SEEDS {
        let steep = steep(seed);
        let elsewhere = steep.near([0.0, 0.0], [0.0, 0.0]);
        for (i, j) in (-20..20).flat_map(|j| (-20..20).map(move |i| (i, j))) {
            let Some(s) = steep.summit(i, j) else {
                continue;
            };
            let reach = 1.5 * s.foot;
            let two = |k: i64| {
                let h = hash(seed + 9, 256 * i + k, j);
                (2.0 * lo01(h) - 1.0, 2.0 * hi01(h) - 1.0)
            };
            let mut places: Vec<(f64, f64)> = (0..2)
                .map(two)
                .map(|(a, b)| (s.x + a * reach, s.z + b * reach))
                .collect();
            let [west, north] = [i, j].map(|cell| cell as f64 * CELL);
            // Each side, by how far off it is, and the way out over it.
            for (side, (off, dx, dz)) in [
                (s.x - west, -1.0, 0.0),
                (west + CELL - s.x, 1.0, 0.0),
                (s.z - north, 0.0, -1.0),
                (north + CELL - s.z, 0.0, 1.0),
            ]
            .into_iter()
            .enumerate()
            {
                if off < reach {
                    over += 1;
                    places.extend((0..24).map(|k| {
                        let (a, b) = two(2 + 24 * side as i64 + k);
                        let out = off + a.abs() * (reach - off);
                        let along = b * s.foot;
                        (s.x + dx * out + dz * along, s.z + dz * out + dx * along)
                    }));
                }
            }
            for (x, z) in places {
                let cell = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
                let most = (-2..=2)
                    .flat_map(|b| (-2..=2).map(move |a| (cell.0 + a, cell.1 + b)))
                    .filter_map(|(i, j)| steep.summit(i, j))
                    .map(|s| s.high * s.form(seed, x, z).0)
                    .fold(0.0, f64::max);
                let near = steep.near([x, z], [x, z]);
                for near in [&near, &elsewhere] {
                    let lift = steep.lift(near, 3, x, z);
                    assert_eq!(lift, most, "seed {seed} at ({x}, {z})");
                }
                outside += usize::from(cell != (i, j) && most > 0.0);
                for (dx, dz) in [(1.0, 0.0), (0.0, 1.0)] {
                    let next = steep.lift(&near, 3, x + dx, z + dz);
                    assert!(
                        (next - most).abs() < STEEPEST,
                        "seed {seed}: from {most} to {next} in one block at ({x}, {z})"
                    );
                }
            }
        }
    }
    eprintln!("{outside} places in a cell beside the summit's own, past {over} sides");
    assert!(
        outside > 100,
        "{outside} places in a cell beside the summit's own"
    );
}

/// **A summit's foot runs out into the land**: where its reach ends nothing is left of its
/// form, whichever way one goes from its top. What it still had there would be a step in the
/// land all along that circle.
#[test]
fn a_summits_foot_is_not_cut_off() {
    let mut asked = 0;
    for seed in SEEDS {
        let steep = steep(seed);
        for (i, j) in (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j))) {
            let Some(s) = steep.summit(i, j) else {
                continue;
            };
            // How far out it may carry a place, to half a block.
            let (mut within, mut beyond) = (s.foot, 0.5 * CELL);
            while beyond - within > 0.5 {
                let middle = 0.5 * (within + beyond);
                if s.reaches(s.x + middle, s.z, 0.0) {
                    within = middle;
                } else {
                    beyond = middle;
                }
            }
            assert!(within > s.foot && beyond < 0.5 * CELL, "{within} of {s:?}");
            for k in 0..720i64 {
                let h = hash(seed + 9, 1_024 * i + k, j);
                let (a, b) = (2.0 * lo01(h) - 1.0, 2.0 * hi01(h) - 1.0);
                let r = length(a, b).max(1e-3);
                let (x, z) = (s.x + a / r * within, s.z + b / r * within);
                let left = s.high * s.form(seed, x, z).0;
                assert_eq!(left, 0.0, "seed {seed}: blocks at ({x}, {z}) of {s:?}");
                asked += 1;
            }
        }
    }
    eprintln!("{asked} places where a summit's reach ends");
    assert!(asked > 100_000, "{asked}");
}

/// **No two summits side by side are alike**: another kind in each of the eight cells round
/// one, and the kinds differ in what one sees from far.
#[test]
fn summits_side_by_side_are_never_alike() {
    for (a, one) in KINDS.iter().enumerate() {
        for other in &KINDS[..a] {
            let taller = (one.high / other.high).max(other.high / one.high);
            assert!(
                taller > 1.3
                    || one.ridges.len() != other.ridges.len()
                    || one.second.is_some() != other.second.is_some()
                    || (one.ridges[0].reach / other.ridges[0].reach - 1.0).abs() > 0.2,
                "{one:?} and {other:?}"
            );
        }
    }
    let mut seen = [0; KINDS.len()];
    for seed in SEEDS {
        let steep = steep(seed);
        let kind = |i: i64, j: i64| steep.summit(i, j).map(|s| s.kind);
        for (i, j) in (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j))) {
            let Some(here) = kind(i, j) else {
                continue;
            };
            seen[here] += 1;
            for (a, b) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                let beside = kind(i + a, j + b);
                assert_ne!(
                    beside,
                    Some(here),
                    "seed {seed}: cell {i} {j} and {a} {b} on"
                );
            }
        }
    }
    eprintln!("of each kind: {seen:?}");
    assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
}

/// How far from the top of `s` the form has come down to the share `up` of its height, in the
/// direction `(c, s)`.
fn down_to(seed: u64, s: &Summit, (dx, dz): (f64, f64), up: f64) -> f64 {
    (0..4_000)
        .map(|k| 4.0 * f64::from(k))
        .find(|d| s.form(seed, s.x + d * dx, s.z + d * dz).0 <= up)
        .expect("a foot")
}

/// **A summit is a peak** (the owner: "a clear peak in the distance"): a point and no flat
/// top, flanks that are hollow and 30 to 50 degrees in the upper third, a foot some two and a
/// half times its height out, and as many ridges as its kind says, which all other outlines
/// than the hollows between them. Forty of each kind.
#[test]
fn a_summit_is_a_peak() {
    let round = super::tests_ranges::circle(128);
    for (k, kind) in KINDS.iter().enumerate() {
        let (mut upper, mut lower, mut foot, mut ridges, mut n) = (0.0, 0.0, 0.0, 0, 0);
        for (seed, (i, j)) in (0..4u64).flat_map(|s| {
            let cells = (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j)));
            cells.map(move |cell| (1000 * s + 1000, cell))
        }) {
            let Some(place) = Summit::tried(seed, i, j).next().filter(|p| p.kind == k) else {
                continue;
            };
            if n == 40 {
                break;
            }
            n += 1;
            let s = Summit::at(seed, place, 0.0);
            assert_eq!(s.form(seed, s.x, s.z), (1.0, 1.0), "its top is its middle");
            let to = |up: f64| round.iter().map(move |&way| down_to(seed, &s, way, up));
            // Every way it falls at once: 16 blocks off it is 6 blocks lower or more.
            for &(dx, dz) in &round {
                let beside = s.form(seed, s.x + 16.0 * dx, s.z + 16.0 * dz).0;
                // (The bend of the form takes up to about half of those 16 blocks
                // back where it folds towards the top.)
                let drop = s.high * (1.0 - beside);
                assert!(drop > 4.0, "{s:?}: a flat top, {drop} in 16 blocks");
            }
            let mean = |d: Vec<f64>| d.iter().sum::<f64>() / d.len() as f64;
            let (third, two) = (mean(to(2.0 / 3.0).collect()), mean(to(1.0 / 3.0).collect()));
            let out: Vec<f64> = to(0.0).collect();
            upper += s.high / 3.0 / third;
            lower += s.high / 3.0 / (mean(out.clone()) - two);
            foot += mean(out) / s.high;
            // A ridge: a way out in which it stands higher, halfway down, than 15 degrees
            // to both sides.
            let half: Vec<f64> = to(0.5).collect();
            let at = |q: usize| half[q % half.len()];
            ridges += (0..half.len())
                .filter(|&q| (1..=4).all(|b| at(q) > at(q + b) && at(q) >= at(q + half.len() - b)))
                .count();
        }
        let n = f64::from(n);
        let (upper, lower, foot) = (upper / n, lower / n, foot / n);
        let ridges = ridges as f64 / n;
        eprintln!(
            "kind {k}: {:.0} degrees in the upper third, {:.0} in the lower, foot {foot:.2} heights out, {ridges:.1} ridges",
            upper.atan() * 57.3,
            lower.atan() * 57.3
        );
        assert_eq!(n, 40.0);
        assert!(
            (0.58..1.2).contains(&upper) && upper > 2.0 * lower,
            "kind {k}"
        );
        assert!((2.0..3.4).contains(&foot), "kind {k}: {foot}");
        assert!(
            (ridges - kind.ridges.len() as f64).abs() < 1.0,
            "kind {k}: {ridges}"
        );
    }
}

/// **A summit stands where it is one**: on land, off the ranges and the plateaus, clear of
/// where a world starts. And **one is never far**: from nine in ten places of such land.
#[test]
fn a_summit_has_room_and_is_never_far() {
    let (mut close, mut all) = (0, 0);
    for seed in SEEDS {
        let maps = Maps::with_rules(seed, LandRules::DECIDED);
        let steep = maps.steepness();
        let off = |x: f64, z: f64| {
            let near = steep.near([x, z], [x, z]);
            (
                maps.land().seas(x, z).0,
                steep.range_weight(&near, x, z),
                steep.ring_weight(&near, x, z),
            )
        };
        for (i, j) in (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j))) {
            let Some(s) = steep.summit(i, j) else {
                continue;
            };
            let (land, range, ring) = off(s.x, s.z);
            assert!(
                land >= ON_LAND
                    && (range <= OFF_RANGES || steep.on_a_crest(s.x, s.z))
                    && ring == 0.0
                    && length(s.x, s.z) >= OFF_THE_START,
                "seed {seed} {s:?}: land {land}, range {range}, ring {ring}"
            );
        }
        for k in 0..4_000i64 {
            let h = hash(seed + 9, k, 5);
            let (x, z) = ((lo01(h) - 0.5) * 4e5, (hi01(h) - 0.5) * 4e5);
            let (land, range, ring) = off(x, z);
            if land < ON_LAND || range > OFF_RANGES || ring > 0.0 {
                continue;
            }
            let cell = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
            let near = (-1..=1)
                .flat_map(|b| (-1..=1).map(move |a| (cell.0 + a, cell.1 + b)))
                .filter_map(|(i, j)| steep.summit(i, j))
                .any(|s| length(s.x - x, s.z - z) < 20_000.0);
            all += 1;
            close += i32::from(near);
        }
    }
    eprintln!("a summit within 20 km of {close} of {all} places");
    assert!(all > 4_000 && close * 10 >= all * 9, "{close} of {all}");
}

/// **No summit stands on a plateau**: neither on the ring of mountains round one, nor
/// inside it, where the land is a floor. A place tried there is passed over. (Plateaus are
/// rare, so these are the cells round some of them.)
#[test]
fn no_summit_stands_on_a_plateau() {
    let (mut on_a_ring, mut inside) = (0, 0);
    for seed in SEEDS {
        let steep = steep(seed);
        // How much of the ring lies at a place, and how much of the floor.
        let on = |x: f64, z: f64| {
            let near = steep.near([x, z], [x, z]);
            steep.ring(&near, x / 1000.0, z / 1000.0)
        };
        for (_, p) in plateaus(&steep, 4) {
            // (One is up to twice as long as wide, and its edge is rough.)
            let cells = |middle: f64| {
                let [from, to] = [-2.6, 2.6].map(|far| (middle + far * p.radius) * 1000.0 / CELL);
                from.floor() as i64..=to.floor() as i64
            };
            for (i, j) in cells(p.cz).flat_map(|j| cells(p.cx).map(move |i| (i, j))) {
                for at in Summit::tried(seed, i, j) {
                    let (ring, floor) = on(at.x, at.z);
                    on_a_ring += u32::from(ring > 0.0);
                    inside += u32::from(ring == 0.0 && floor > 0.0);
                }
                if let Some(s) = steep.summit(i, j) {
                    assert_eq!(on(s.x, s.z), (0.0, 0.0), "seed {seed}: {s:?}");
                }
            }
        }
    }
    eprintln!("places tried for a summit: {on_a_ring} on a plateau's ring, {inside} on its floor");
    assert!(on_a_ring > 100 && inside > 100, "{on_a_ring}, {inside}");
}

/// **A cell with room for a summit has one**, though the first place tried in it may be sea,
/// a range or a plateau: of the cells that are half open land, nine in ten. (Where all of
/// a cell is open the first place is as good as the next.)
#[test]
fn a_cell_with_room_has_its_summit() {
    const SIDE: i64 = 8;
    let (mut with, mut half) = (0, 0);
    for seed in SEEDS {
        let maps = Maps::with_rules(seed, LandRules::DECIDED);
        let steep = maps.steepness();
        let near = steep.near([-12.0 * CELL; 2], [12.0 * CELL; 2]);
        // As far from the sea as a foot lies out.
        let dry = |x: f64, z: f64| {
            let round = [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
            let land = |(a, b): (f64, f64)| maps.land().seas(x + a * 2e3, z + b * 2e3).0;
            round.into_iter().all(|to| land(to) >= ON_LAND)
        };
        let open = |x: f64, z: f64| {
            (steep.range_weight(&near, x, z) <= OFF_RANGES || steep.on_a_crest(x, z))
                && !steep.on_a_plateau(&near, x, z)
                && dry(x, z)
        };
        for (i, j) in (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j))) {
            // (Those round the start try three times as many.)
            if [i, j].iter().all(|cell| (-1..=0).contains(cell)) {
                continue;
            }
            // Over the part of the cell a summit's middle may lie in.
            let at = |cell: i64, k: i64| {
                (cell as f64 + 0.15 + 0.7 * (k as f64 + 0.5) / SIDE as f64) * CELL
            };
            let places = (0..SIDE * SIDE).map(|k| (at(i, k % SIDE), at(j, k / SIDE)));
            let room = places.filter(|&(x, z)| open(x, z)).count() as i64;
            if (SIDE * SIDE * 2 / 5..=SIDE * SIDE * 3 / 5).contains(&room) {
                half += 1;
                with += i32::from(steep.summit(i, j).is_some());
            }
        }
    }
    eprintln!("a summit in {with} of {half} cells that are half open land");
    assert!(half > 40 && with * 10 >= half * 9, "{with} of {half}");
}

/// **There is a goal in the distance** (the owner: you walk for hours and see "no clear
/// peak"): from half of the open places in the hills a summit that stands alone is seen
/// clear against the sky, in every world tried. It stands clear when the skyline falls 2
/// degrees or more on both sides of its top, within 15 degrees, before anything higher:
/// what `examples/landmarks.rs` counts over more places and on finer ground.
#[test]
fn a_summit_stands_clear_from_the_hills() {
    const HALF: i32 = 32 * 1024;
    const SEEN: f64 = 26_000.0;
    let worlds = [
        SEEDS[0],
        SEEDS[1],
        SEEDS[2],
        crate::worldgen::maps_seed(crate::DEFAULT_SEED),
    ];
    let count = |seed: u64| {
        let maps = Maps::for_the_game(seed);
        let far = HALF + SEEN as i32 + 512;
        let view = maps.view_lod(512, [-far; 2], [far; 2]);
        let ground = |x: f64, z: f64| f64::from(view.ground_lod(x as i32, z as i32)) / 256.0;
        // The top of each summit that a place can see.
        let cells = (f64::from(far) / CELL).ceil() as i64;
        let tops: Vec<[f64; 3]> = (-cells..cells)
            .flat_map(|j| (-cells..cells).map(move |i| (i, j)))
            .filter_map(|(i, j)| maps.steepness().summit(i, j))
            .filter(|s| s.x.abs().max(s.z.abs()) < f64::from(far) - 2_100.0)
            .map(|s| {
                let at = |k: i32| f64::from(k) * 256.0;
                (-8..=8)
                    .flat_map(|b| (-8..=8).map(move |a| [s.x + at(a), s.z + at(b)]))
                    .map(|[x, z]| [x, z, ground(x, z)])
                    .max_by(|a, b| a[2].total_cmp(&b[2]))
                    .expect("a grid")
            })
            .collect();
        let (mut hills, mut sees) = (0, 0);
        for k in 0..400i64 {
            let h = hash(seed + 9, k, 7);
            let at = |v: f64| (2.0 * v - 1.0) * f64::from(HALF);
            let (x, z) = (at(lo01(h)), at(hi01(h)));
            let eye = ground(x, z) + 2.6;
            if eye < 6.0 || hills == 60 {
                continue;
            }
            // The highest the ground stands over the eye that way, as a slope.
            let skyline = |[c, s]: [f64; 2]| {
                let (mut best, mut d) = (-1.0f64, 128.0);
                while d < SEEN {
                    best = best.max((ground(x + d * c, z + d * s).max(0.0) - eye) / d);
                    d *= 1.05;
                }
                best
            };
            let round = super::tests_ranges::circle(32);
            let around = |d: f64| {
                round
                    .iter()
                    .map(move |&(c, s)| ground(x + d * c, z + d * s))
            };
            let low = around(1_000.0).chain(around(500.0)).fold(eye, f64::min);
            let high = around(1_000.0).chain(around(500.0)).fold(eye, f64::max);
            let mean = round.iter().map(|&(c, s)| skyline([c, s])).sum::<f64>() / 32.0;
            // Hills, and one sees out: the skyline 5 degrees up at the most.
            if high - low < 60.0 || mean > 0.0875 {
                continue;
            }
            hills += 1;
            sees += usize::from(tops.iter().any(|&[tx, tz, top]| {
                let (dx, dz) = (tx - x, tz - z);
                let d = length(dx, dz);
                let up = (top - eye) / d;
                if !(2_000.0..SEEN).contains(&d) || up < skyline([dx / d, dz / d]) - 0.002 {
                    return false;
                }
                // The sines and cosines of 0 to 15 degrees, one degree turned on each time.
                let mut degrees = [(0.0f64, 1.0f64); 16];
                for k in 1..16 {
                    let ((s, c), one) = (
                        degrees[k - 1],
                        (0.017_452_406_437_283_5, 0.999_847_695_156_391_2),
                    );
                    degrees[k] = (s * one.1 + c * one.0, c * one.1 - s * one.0);
                }
                // 2 degrees down on both sides, looked for degree by degree.
                [1.0, -1.0].iter().all(|side| {
                    let beside = (1..=15usize).map(|k| {
                        let (s, c) = (side * degrees[k].0, degrees[k].1);
                        skyline([(dx * c - dz * s) / d, (dz * c + dx * s) / d])
                    });
                    let mut lower = beside.take_while(|&s| s <= up + 0.002);
                    lower.any(|s| up - s >= 0.035)
                })
            }));
        }
        (seed, hills, sees)
    };
    let counted: Vec<(u64, usize, usize)> = std::thread::scope(|scope| {
        let all = worlds.map(|seed| scope.spawn(move || count(seed)));
        all.map(|one| one.join().expect("a count")).into()
    });
    eprintln!("seed, open places in the hills, a summit clear from: {counted:?}");
    for (seed, hills, sees) in counted {
        assert!(
            hills >= 40 && sees * 2 >= hills,
            "seed {seed}: {sees} of {hills}"
        );
    }
}

/// **A world starts gentle**: no steep hills and no summit within 2 km of the middle of the
/// map, and the steep hills whole again from 5 km on.
#[test]
fn a_world_starts_gentle() {
    let mut without = 0;
    for seed in 0..200u64 {
        let steep = steep(seed);
        for k in 0..100i64 {
            let h = hash(seed + 9, k, 6);
            let turned = [2.0 * lo01(h) - 1.0, 2.0 * hi01(h) - 1.0];
            let r = length(turned[0], turned[1]).max(1e-3);
            let at = |d: f64| (turned[0] / r * d, turned[1] / r * d);
            let (x, z) = at(k as f64 / 100.0 * GENTLE[0]);
            assert_eq!(hills_weight(seed, x, z), 0.0, "seed {seed} at ({x}, {z})");
            let near = steep.near([x, z], [x, z]);
            let peak = steep.summit_weight(&near, x, z);
            assert!(peak < 0.05, "seed {seed} at ({x}, {z}): {peak}");
            let (x, z) = at(GENTLE[1] + 100.0 * k as f64);
            without += usize::from(hills_weight(seed, x, z) == 1.0);
        }
    }
    // As much of the land from 5 km on as everywhere.
    eprintln!("steep hills whole at {without} of 20,000 places from 5 km on");
    assert!(without > 1_000, "{without}");
}

/// Steep hills raise the climb and nothing else does, and off a summit it is never lowered:
/// where neither lies the steepness is that of the ranges to the bit. A summit's flank is its
/// own, whatever land it stands on: gentle beside its form, on map levels 1 and 2 alike, so
/// that every level comes to its top at the same height.
#[test]
fn steep_hills_add_steepness_and_a_flank_is_the_summits_own() {
    let (mut raised, mut same, mut flanks) = ([0; LEVELS], 0, 0);
    for seed in SEEDS {
        let (with, without) = (
            RangeSteepness::new(seed).with_summits(),
            RangeSteepness::new(seed),
        );
        let near = with.near([0.0, 0.0], [0.0, 0.0]);
        for k in 0..20_000i64 {
            let h = hash(seed + 9, k, 2);
            let (x, z) = ((lo01(h) - 0.5) * 4e5, (hi01(h) - 0.5) * 4e5);
            let (peak, hills) = (with.summit_weight(&near, x, z), hills_weight(seed, x, z));
            assert_eq!(peak > 0.0, with.lift(&near, 1, x, z) > 0.0);
            assert_eq!(with.lift(&near, 0, x, z), 0.0, "map level 0 is too coarse");
            for level in 0..LEVELS {
                let a = with.steep(&near, level, x, z, 0.5);
                let b = without.steep(&near, level, x, z, 0.5);
                assert!(a <= super::steepness::TOP[level], "level {level}: {a}");
                if peak > 0.12 && level > 0 {
                    let share = a / FLANK[level];
                    assert!(
                        // (On map level 3 a flank's steepness goes with the summit's
                        // height, up to 1.2 times that of 1,000 blocks.)
                        (if level == 3 {
                            0.05..=1.3 * 1.2
                        } else {
                            // (Near its top a flank keeps `AT_THE_TOP` of its
                            // steepness, and less in a hollow.)
                            0.1..=1.3
                        })
                        .contains(&share),
                        "level {level}: {a} on a flank"
                    );
                    flanks += 1;
                    continue;
                }
                if peak > 0.0 && level > 0 {
                    continue;
                }
                assert!(a >= b, "level {level} at ({x}, {z}): {a} under {b}");
                // At the shore a quarter is left of what they ask, as of every steepness.
                let [low, before] = [&with, &without].map(|s| s.steep(&near, level, x, z, 0.0));
                assert!(
                    low <= before.max(0.25 * HILLS[level]),
                    "level {level} at the shore: {low}, {before} without"
                );
                if HILLS[level] * hills == 0.0 {
                    assert_eq!(a.to_bits(), b.to_bits(), "level {level} at ({x}, {z})");
                    same += 1;
                }
                raised[level] += usize::from(a > b);
            }
        }
    }
    eprintln!("raised, per map level: {raised:?} of 60,000; the same: {same}; flanks {flanks}");
    assert!(raised[0] == 0 && raised[1] == 0 && flanks > 1_000);
    assert!(raised[2] > 5_000 && raised[3] > 5_000);
}

/// A closed basin starts nowhere on a summit, and elsewhere where it did.
#[test]
fn a_basin_does_not_start_on_a_summit() {
    let mut denied = 0;
    for seed in SEEDS {
        let (with, without) = (
            RangeSteepness::new(seed).with_summits(),
            RangeSteepness::new(seed),
        );
        let near = with.near([0.0, 0.0], [0.0, 0.0]);
        for k in 0..20_000i64 {
            let h = hash(seed + 9, k, 4);
            let (x, z) = ((lo01(h) - 0.5) * 4e5, (hi01(h) - 0.5) * 4e5);
            let on = with.lifts_within(&near, x, z, 0.0);
            let before = without.allows_basin(&near, x, z);
            assert_eq!(
                with.allows_basin(&near, x, z),
                before && !on,
                "seed {seed} at ({x}, {z}), on a summit: {on}"
            );
            denied += usize::from(before && on);
        }
    }
    assert!(denied > 300, "{denied} places on a summit");
}

/// **A summit is a goal**: from its foot it rises hundreds of blocks over the land
/// round it, where the same land without it has nothing. And **the voxels reach it**:
/// nowhere on it does the ground rise 1,024 blocks within 1,152 (#385).
#[test]
fn a_summit_stands_high_over_the_land_round_it() {
    let mut rises = vec![];
    let plain = SEEDS.map(|seed| Maps::with_rules(seed, LandRules::DECIDED));
    for (seed, maps, s) in of_each_kind() {
        let plain = plain.iter().find(|m| m.seed() == seed).expect("a seed");
        let (top, x, z) = top_near(&maps, (s.x, s.z), s.foot as i32 / 4);
        let before = top_near(plain, (s.x, s.z), s.foot as i32 / 4).0;
        let reach = 2 * s.foot as i32 + 3_300;
        let view = maps.view_lod(8, [x - reach, z - reach], [x + reach, z + reach]);
        let ground = |x: i32, z: i32| f64::from(view.ground_lod(x, z)) / 256.0;
        let around = super::tests_ranges::circle(32);
        let mut foot: Vec<f64> = (around.iter())
            .map(|&(dx, dz)| {
                let d = 1.3 * s.foot;
                ground((s.x + d * dx) as i32, (s.z + d * dz) as i32)
            })
            .collect();
        foot.sort_by(f64::total_cmp);
        let rise = top - foot[16];
        eprintln!("seed {seed} {s:?}: top {top:.0} (without {before:.0}), {rise:.0} over its foot");
        // (On a range's crest the land without it is a mountain already: there the
        // rise over its own foot, below, is what says it stands high.)
        assert!(
            maps.steepness().on_a_crest(s.x, s.z) || top > before + 300.0,
            "seed {seed} {s:?}: {before} to {top}"
        );
        rises.push(rise);
        let mut most = 0.0f64;
        for a in -8..=8 {
            for b in -8..=8 {
                let (x, z) = (x + a * 256, z + b * 256);
                for &(dx, dz) in &around {
                    let (ox, oz) = ((1152.0 * dx) as i32, (1152.0 * dz) as i32);
                    most = most.max((ground(x + ox, z + oz) - ground(x, z)).abs());
                }
            }
        }
        assert!(
            most < 1024.0,
            "seed {seed} {s:?}: {most} blocks within 1,152"
        );
    }
    rises.sort_by(f64::total_cmp);
    assert!(rises.len() >= 6, "{rises:?}");
    assert!(
        rises[0] > 400.0 && rises[rises.len() / 2] > 800.0,
        "{rises:?}"
    );
}

/// How far the ground falls within 1,152 blocks of a place on the summit `s`, at the most, with
/// the canyons and down to the sea: asked at every 80th block of its upper part, on map level 2.
/// `None` where no place there stands 1,024 blocks over the sea: it cannot fall so far.
fn falls_within_the_voxels_reach(maps: &Maps, s: &Summit) -> Option<i32> {
    let (cx, cz) = (s.x as i32, s.z as i32);
    let ground =
        |view: &View, x: i32, z: i32| maps.canyon_ground(view.ground_lod(x, z), x, z).max(0) / 256;
    let places = || (-12..=12).flat_map(|a| (-12..=12).map(move |b| (cx + 80 * a, cz + 80 * b)));
    let view = |reach: i32| maps.view_lod(512, [cx - reach, cz - reach], [cx + reach, cz + reach]);
    let near = view(960);
    if places().all(|(x, z)| ground(&near, x, z) < 1_024) {
        return None;
    }
    let view = view(960 + 1_152 + 64);
    let ground = |x: i32, z: i32| ground(&view, x, z);
    let around = super::tests_ranges::circle(32);
    let round = |x: i32, z: i32| {
        let at = |&(dx, dz): &(f64, f64)| ((1152.0 * dx) as i32 + x, (1152.0 * dz) as i32 + z);
        let lowest = around.iter().map(at).map(|(x, z)| ground(x, z)).min();
        ground(x, z) - lowest.expect("a circle")
    };
    places().map(|(x, z)| round(x, z)).max()
}

/// **Few summits fall further than the voxels reach** (#385, `docs/MOUNTAINS.md` §5.5): they hold
/// 1,024 blocks over the player and 1,152 round him, and from the foot of such a summit its top
/// lies over that. It is most often one that a canyon beside it lifts by hundreds of blocks and
/// its foot by less. The far terrain draws the rest of it, coarser
/// (`a_top_over_the_box_is_drawn_by_the_far_terrain`, in the renderer).
#[test]
fn few_summits_fall_further_than_the_voxels_reach() {
    let of_seed = |seed: u64| {
        let maps = Maps::for_the_game(seed);
        let near = (-2..3).flat_map(|j| (-2..3).map(move |i| (i, j)));
        let summits = near.filter_map(|(i, j)| maps.steepness().summit(i, j));
        summits
            .map(|s| falls_within_the_voxels_reach(&maps, &s))
            .collect::<Vec<_>>()
    };
    // The furthest found among 1,952 summits of 20 worlds, by the blocks 1,154.
    let furthest = || {
        let maps = Maps::for_the_game(17_000);
        let cell = |v: f64| (v / CELL).floor() as i64;
        let round = [-1, 0, 1].map(|di| [-1, 0, 1].map(|dj| (di, dj)));
        let near = (round.as_flattened().iter()).filter_map(|&(di, dj)| {
            maps.steepness()
                .summit(cell(11_383.0) + di, cell(-111_445.0) + dj)
        });
        let its = near.min_by(|a, b| {
            let d = |s: &Summit| length(s.x - 11_383.0, s.z + 111_445.0);
            d(a).total_cmp(&d(b))
        });
        falls_within_the_voxels_reach(&maps, &its.expect("a summit there"))
    };
    let (mut falls, furthest) = std::thread::scope(|scope| {
        let of_seed = &of_seed;
        let asked = SEEDS.map(|seed| scope.spawn(move || of_seed(seed)));
        let furthest = scope.spawn(furthest).join().expect("the furthest");
        let falls = asked.map(|one| one.join().expect("a seed's summits"));
        (falls.concat(), furthest)
    });
    falls.sort_unstable();
    let over = falls.iter().filter(|&&f| f >= Some(1_024)).count();
    let high = falls.iter().flatten().count();
    eprintln!(
        "{} summits, {high} of them high enough, {over} over: {falls:?}; the furthest {furthest:?}",
        falls.len()
    );
    assert!(falls.len() > 40 && high > 10, "{falls:?}");
    assert!(over <= 1, "{over} of {}: {falls:?}", falls.len());
    assert!(
        furthest.is_some_and(|f| (1_024..1_300).contains(&f)),
        "{furthest:?}"
    );
}

/// How far from a top [`dug_on_the_way`] looks for a way down, blocks.
const WAY: i32 = 1_600;

/// The blocks a walker digs over the `ground` (blocks above the sea) to come `down` blocks lower
/// from `top` ([`top_near`]), at the least: over columns that differ by one block at most he
/// walks, and what they differ more he takes away. The same way leads up. Asked at every fourth
/// column, with four blocks between them; `None` when no ground within [`WAY`] lies that low.
fn dug_on_the_way(
    ground: impl Fn(i32, i32) -> i32,
    (top, tx, tz): (f64, i32, i32),
    down: i32,
) -> Option<i32> {
    const STEP: i32 = 4;
    const HALF: i32 = WAY / STEP;
    const SIDE: i32 = 2 * HALF + 1;
    let mut heights = vec![i32::MIN; (SIDE * SIDE) as usize];
    let mut ground = |i: i32| {
        let height = &mut heights[i as usize];
        if *height == i32::MIN {
            *height = ground(tx + (i % SIDE - HALF) * STEP, tz + (i / SIDE - HALF) * STEP);
        }
        *height
    };
    // The least dug on the way to every column, the least first.
    let mut dug = vec![i32::MAX; (SIDE * SIDE) as usize];
    let mut next = BinaryHeap::from([Reverse((0, HALF * SIDE + HALF))]);
    while let Some(Reverse((spent, i))) = next.pop() {
        let (a, b, h) = (i % SIDE, i / SIDE, ground(i));
        if h < top as i32 - down {
            return Some(spent);
        }
        if a == 0 || b == 0 || a == SIDE - 1 || b == SIDE - 1 || dug[i as usize] < spent {
            continue;
        }
        for n in [i - 1, i + 1, i - SIDE, i + SIDE] {
            let all = spent + ((ground(n) - h).abs() - STEP).max(0);
            if all < dug[n as usize] {
                dug[n as usize] = all;
                next.push(Reverse((all, n)));
            }
        }
    }
    None
}

/// [`dug_on_the_way`] over the maps' own ground.
fn dug_by_the_maps(maps: &Maps, top: (f64, i32, i32), down: i32) -> Option<i32> {
    let [min, max] = [-WAY, WAY].map(|r| [top.1 + r, top.2 + r]);
    let tile = maps.view(3, min, max).tile(min, max);
    dug_on_the_way(|x, z| tile.ground(x, z) / 256, top, down)
}

/// **A summit has a way up** (the owner: a way you find or make "by taking a few blocks
/// away now and then"): the upper three fifths of it cost at most [`DUG`] to take away, in all.
/// By the maps, and by the blocks the game puts there, where the rivers have cut their valleys:
/// with walls along those (`tests_flanks.rs`) one of the ten cost 244.
#[test]
fn a_summit_has_a_way_up() {
    const DUG: i32 = 24;
    let summits = of_each_kind();
    let dug = |(seed, maps, s): &(u64, Arc<Maps>, Summit)| {
        let top = top_near(maps, (s.x, s.z), s.foot as i32 / 4);
        let down = (0.6 * s.high) as i32;
        let [min, max] = [-WAY, WAY].map(|r| [top.1 + r, top.2 + r]);
        let gen = WorldGen::with_maps(maps_seed(*seed), maps.clone()).tiled(min, max);
        let by_maps = dug_by_the_maps(maps, top, down);
        let by_blocks = dug_on_the_way(|x, z| gen.surface_height(x, z) - SEA_LEVEL, top, down);
        eprintln!("seed {seed} {s:?}: {by_maps:?} blocks to dig, {by_blocks:?} by the blocks");
        [by_maps, by_blocks].map(|dug| dug.expect("lower ground on the way"))
    };
    let most = std::thread::scope(|scope| {
        let asked: Vec<_> = summits.iter().map(|s| scope.spawn(|| dug(s))).collect();
        let said = asked.into_iter().map(|one| one.join().expect("a summit"));
        said.collect::<Vec<_>>()
    });
    assert!(
        most.len() >= 6 && most.iter().flatten().all(|&n| n <= DUG),
        "{most:?}"
    );
}

/// The first `count` squares of 4 km in the ranges of `maps`, young ones or old ones, on
/// land and 20 km apart: their middles.
fn ranges(maps: &Maps, young: bool, count: usize) -> Vec<(f64, f64)> {
    let steep = maps.steepness();
    let near = steep.near([0.0, 0.0], [0.0, 0.0]);
    let mut cells: Vec<(i64, i64)> = (-40..=40)
        .flat_map(|j| (-40..=40).map(move |i| (i, j)))
        .collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    let mut out: Vec<(f64, f64)> = vec![];
    for (i, j) in cells {
        let (x, z) = (i as f64 * 6_000.0, j as f64 * 6_000.0);
        let (weight, age) = steep.range_and_age(&near, x, z);
        let of_age = if young { age > 0.8 } else { age < 0.2 };
        if weight < 0.9 || !of_age || steep.ring_weight(&near, x, z) > 0.05 {
            continue;
        }
        let land = [-1.0, 1.0].iter().all(|a| {
            [-1.0, 1.0]
                .iter()
                .all(|b| maps.land().sample(x + a * 3e3, z + b * 3e3).0 > 0.02)
        });
        let apart = |s: &(f64, f64)| (s.0 - x).abs().max((s.1 - z).abs()) >= 20_000.0;
        if land && out.iter().all(apart) {
            out.push((x, z));
            if out.len() == count {
                break;
            }
        }
    }
    out
}

/// What `ask` says of each of the first `count` ranges of a seed ([`ranges`]), young ones or
/// old ones, seed after seed; the seeds are asked side by side.
fn of_ranges<T: Send>(
    young: bool,
    count: usize,
    ask: impl Fn(&Maps, (f64, f64)) -> T + Sync,
) -> Vec<T> {
    let of_seed = |seed: u64| {
        let maps = Maps::for_the_game(seed);
        let all = ranges(&maps, young, count);
        all.into_iter().map(|at| ask(&maps, at)).collect::<Vec<_>>()
    };
    let all = std::thread::scope(|scope| {
        let of_seed = &of_seed;
        let asked = SEEDS.map(|seed| scope.spawn(move || of_seed(seed)));
        asked.map(|one| one.join().expect("a seed's ranges"))
    });
    all.into_iter().flatten().collect()
}

/// **A range has walls, and few** (`docs/LAND.md` §6.2, `docs/MOUNTAINS.md` §8), on the
/// game's own maps: of the young ranges at most 14% is over 45 degrees and 3% over 60, and
/// at least 3% is a cliff. The old ones have next to none.
///
/// The young ones' limits were 12% and 2.5% over six squares: a guess of ours from before the
/// owner asked for young ranges that are properly steep and for hills that suddenly are. Over
/// thirty squares they have 13.2% and 2.2%. What must hold is that one can always get up, and
/// that is [`a_range_has_a_way_up`]'s.
#[test]
fn a_range_has_few_walls() {
    for (young, count) in [(true, 10), (false, 2)] {
        let shares = of_ranges(young, count, |maps, (x, z)| {
            let at = (x as i32, z as i32);
            let shares = super::tests_rock::steep_shares(maps, at, [1.0, 3f64.sqrt()]);
            eprintln!("young {young}, {at:?}: {shares:.4?} over 45 and 60");
            shares
        });
        let n = shares.len() as f64;
        let [a, b] = [0, 1].map(|k| shares.iter().map(|s| s[k]).sum::<f64>() / n);
        eprintln!("young {young}, {n} in all: {a:.4} over 45, {b:.4} over 60");
        let well = if young {
            shares.len() == 30 && (0.03..=0.14).contains(&a) && b <= 0.03
        } else {
            shares.len() >= 4 && a <= 0.03 && b <= 0.005
        };
        assert!(
            well,
            "young {young}, {n} in all: {a} over 45 degrees, {b} over 60"
        );
    }
}

/// **A range has a way up** (`docs/LAND.md` step 5): no wall of rock closes it. The last 600
/// blocks of height of a young one cost at most 16 blocks to take away, and in nine of ten
/// none: every step of the way is a block at most. An old one costs none over 200.
#[test]
fn a_range_has_a_way_up() {
    for (young, count, down, most) in [(true, 10, 600, 16), (false, 2, 200, 0)] {
        let dug: Vec<i32> = of_ranges(young, count, |maps, at| {
            let found = dug_by_the_maps(maps, top_near(maps, at, 1_700), down);
            eprintln!("young {young} {at:?}: down {down}, {found:?} blocks to dig");
            found
        })
        .into_iter()
        .flatten()
        .collect();
        let without = dug.iter().filter(|&&n| n == 0).count();
        // (Some stand on high land: no ground within reach lies that much lower.)
        assert!(dug.len() >= 2 * count, "young {young}: {dug:?}");
        assert!(dug.iter().all(|&n| n <= most), "young {young}: {dug:?}");
        assert!(without * 10 >= dug.len() * 9, "young {young}: {dug:?}");
    }
}

/// **Steep hills come now and then**: they lie on a tenth to a quarter of the land, and
/// there the ground is steeper than the same ground without them, and steep: over the
/// middle 600 blocks of a patch it climbs one block in three along an axis, in the half of
/// them. (One in six where the steep hills are half as steep.)
#[test]
fn hills_are_steep_in_patches() {
    let (mut inside, mut all) = (0, 0);
    let (mut steeper, mut slopes, mut patches) = (vec![], vec![], 0);
    for seed in SEEDS {
        let steep = steep(seed);
        let near = steep.near([-1e5, -1e5], [1e5, 1e5]);
        let (maps, plain) = (
            Maps::for_the_game(seed),
            Maps::with_rules(seed, LandRules::DECIDED),
        );
        for k in 0..20_000i64 {
            let h = hash(seed + 9, k, 3);
            let (x, z) = ((lo01(h) - 0.5) * 2e5, (hi01(h) - 0.5) * 2e5);
            let weight = hills_weight(seed, x, z);
            all += 1;
            inside += usize::from(weight > 0.5);
            let clear =
                steep.summit_weight(&near, x, z) == 0.0 && maps.land().sample(x, z).0 > 0.05;
            if weight < 0.95 || !clear || patches >= 24 * all / 20_000 + 8 {
                continue;
            }
            patches += 1;
            // The mean slope over 600 blocks, both ways.
            let slope = |maps: &Arc<Maps>| {
                let (x, z) = (x as i32 - 300, z as i32 - 300);
                let view = maps.view_lod(1, [x, z], [x + 616, z + 616]);
                let g = |x: i32, z: i32| f64::from(view.ground_lod(x, z)) / 256.0;
                let mut sum = 0.0;
                for a in (0..600).step_by(40) {
                    for b in (0..600).step_by(40) {
                        let here = g(x + a, z + b);
                        sum += (g(x + a + 16, z + b) - here).abs();
                        sum += (g(x + a, z + b + 16) - here).abs();
                    }
                }
                sum / (2.0 * 225.0 * 16.0)
            };
            let steep = slope(&maps);
            steeper.push(steep / slope(&plain).max(1e-3));
            slopes.push(steep);
        }
    }
    steeper.sort_by(f64::total_cmp);
    slopes.sort_by(f64::total_cmp);
    let share = inside as f64 / all as f64;
    eprintln!("steep hills on {share:.3} of the land; {patches} patches, steeper by {steeper:.1?}");
    eprintln!("the mean slope along an axis in the patches: {slopes:.2?}");
    assert!((0.10..0.25).contains(&share), "{share}");
    assert!(patches >= 30 && steeper[patches / 2] > 1.8, "{steeper:?}");
    assert!(slopes[patches / 2] > 0.25, "{slopes:.2?}");
}

/// The regions of a map level that hold the first summits of `seed`.
fn summit_regions(seed: u64, level: usize, count: usize) -> Vec<(i64, i64)> {
    let size = REGION_NODES as f64 * SPACING[level];
    some_on_land(&Maps::with_rules(seed, LandRules::DECIDED), |_| true, count)
        .iter()
        .map(|s| ((s.x / size).floor() as i64, (s.z / size).floor() as i64))
        .collect()
}

#[test]
fn the_same_nodes_from_two_windows_with_summits() {
    for seed in SEEDS {
        let mut b = game(seed);
        for level in [1usize, 2, 3] {
            for (rx, rz) in summit_regions(seed, level, 2) {
                let m = MARGIN[level];
                assert!(
                    b.build(level, rx, rz, m).to_bytes() == b.build(level, rx, rz, m + 8).to_bytes(),
                    "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other nodes"
                );
            }
        }
    }
}

#[test]
fn every_node_is_lower_than_the_one_above_it_with_summits() {
    for seed in SEEDS {
        let mut b = game(seed);
        for level in [1usize, 2, 3] {
            for (rx, rz) in summit_regions(seed, level, 1) {
                let r = REGION_NODES as i64;
                let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
                assert_eq!(
                    (report.uphill, report.stuck, report.looped),
                    (0, 0, 0),
                    "seed {seed}, map level {level}, region {rx} {rz}: {report:?}"
                );
            }
        }
    }
}

/// The summits are the same on every system: their places and sizes pinned.
#[test]
fn the_summits_are_the_same_on_every_system() {
    let mut pin = 0xcbf2_9ce4_8422_2325u64;
    for seed in SEEDS {
        let steep = steep(seed);
        for j in -20..20 {
            for i in -20..20 {
                // Its place, its size, and its form off its ridges and its top.
                let of = |s: Summit| {
                    let (up, crest) = s.form(seed, s.x + 0.3 * s.foot, s.z - 0.2 * s.foot);
                    [s.x, s.z, s.high, up, crest]
                };
                for v in steep.summit(i, j).map_or([0.0; 5], of) {
                    pin = (pin ^ v.to_bits()).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }
    assert_eq!(pin, 0x12f5_5da5_a247_ccec, "{pin:#018x}");
}
