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
use super::maps::Maps;
use super::summits::{
    hills_weight, Kind, Summit, CELL, GENTLE, HILLS, KINDS, OFF_RANGES, OFF_THE_START, ON_LAND,
    SUMMIT,
};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn steep(seed: u64) -> RangeSteepness {
    Maps::steep_of_the_game(seed, LandRules::DECIDED)
}

fn game(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, steep(seed)).with_rules(LandRules::DECIDED)
}

/// The first `count` summits of `maps` round the origin that are of a kind `of` and whose
/// land is all land: the middle and eight places at its foot.
fn some_on_land(maps: &Maps, of: impl Fn(&Kind) -> bool, count: usize) -> Vec<Summit> {
    let mut cells: Vec<(i64, i64)> = (-8..8).flat_map(|j| (-8..8).map(move |i| (i, j))).collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    let land = |x: f64, z: f64| maps.land().sample(x, z).0 > 0.02;
    cells
        .into_iter()
        .filter_map(|(i, j)| maps.steepness().summit(i, j))
        .filter(|s| {
            let r = s.kind.radius * 1.5;
            let foot = [-1.0, 0.0, 1.0].map(|a| [-1.0, 0.0, 1.0].map(|b| (a, b)));
            of(&s.kind)
                && (foot.as_flattened().iter()).all(|&(a, b)| land(s.x + a * r, s.z + b * r))
        })
        .take(count)
        .collect()
}

/// Two summits of each kind, each in another world: with its seed and its maps.
fn of_each_kind() -> Vec<(u64, Arc<Maps>, Summit)> {
    let maps = SEEDS.map(Maps::for_the_game);
    let mut out = vec![];
    for (k, kind) in KINDS.iter().enumerate() {
        for w in [k % 3, (k + 1) % 3] {
            let found = some_on_land(&maps[w], |of| of == kind, 1);
            let s = *found.first().expect("a summit of every kind");
            out.push((SEEDS[w], maps[w].clone(), s));
        }
    }
    out
}

/// The highest ground of a summit at 32 blocks, and where.
fn top_of(maps: &Maps, s: &Summit) -> (f64, i32, i32) {
    let r = s.kind.radius as i32 / 2;
    let (x0, z0) = (s.x as i32 - r, s.z as i32 - r);
    let view = maps.view_lod(1, [x0, z0], [x0 + 2 * r, z0 + 2 * r]);
    let mut top = (f64::MIN, 0, 0);
    for z in (z0..z0 + 2 * r).step_by(32) {
        for x in (x0..x0 + 2 * r).step_by(32) {
            let h = f64::from(view.ground_lod(x, z)) / 256.0;
            if h > top.0 {
                top = (h, x, z);
            }
        }
    }
    top
}

/// **A summit is one mountain, whichever cell a place lies in**: the weight is that of
/// the summit that weighs most of all, not of those the short cut happens to look at, and
/// an area's memory gives what the shared path gives. And it goes on smoothly.
#[test]
fn a_summit_has_no_seam_where_a_cell_ends() {
    let mut outside = 0;
    for seed in SEEDS {
        let steep = steep(seed);
        let elsewhere = steep.near([0.0, 0.0], [0.0, 0.0]);
        for k in 0..4000i64 {
            // Places spread over a summit, whose own cell need not be theirs.
            let h = hash(seed + 9, k, 1);
            let (i, j) = (k % 20 - 10, k / 20 % 20 - 10);
            let Some(s) = steep.summit(i, j) else {
                continue;
            };
            let reach = 2.0 * s.kind.radius;
            let x = s.x + (2.0 * lo01(h) - 1.0) * reach;
            let z = s.z + (2.0 * hi01(h) - 1.0) * reach;
            let cell = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
            let most = (-2..=2)
                .flat_map(|b| (-2..=2).map(move |a| (cell.0 + a, cell.1 + b)))
                .filter_map(|(i, j)| steep.summit(i, j))
                .map(|s| s.weight(seed, x, z))
                .fold(0.0, f64::max);
            let near = steep.near([x, z], [x, z]);
            for near in [&near, &elsewhere] {
                let weight = steep.summit_weight(near, x, z);
                assert_eq!(weight, most, "seed {seed} at ({x}, {z})");
            }
            outside += usize::from(cell != (i, j) && most > 0.0);
            for (dx, dz) in [(1.0, 0.0), (0.0, 1.0)] {
                let next = steep.summit_weight(&near, x + dx, z + dz);
                assert!(
                    (next - most).abs() < 0.003,
                    "seed {seed}: from {most} to {next} in one block at ({x}, {z})"
                );
            }
        }
    }
    assert!(
        outside > 100,
        "{outside} places in a cell beside the summit's own"
    );
}

/// **No two summits side by side are alike**: another kind in each of the eight cells round
/// one, and the kinds differ in what one sees from far.
#[test]
fn summits_side_by_side_are_never_alike() {
    for (a, one) in KINDS.iter().enumerate() {
        for other in &KINDS[..a] {
            let wider = (one.radius / other.radius).max(other.radius / one.radius);
            assert!(
                wider > 1.3 || (one.long - other.long).abs() >= 0.3 || one.steep != other.steep,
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
            for (a, k) in KINDS.iter().enumerate() {
                seen[a] += usize::from(*k == here);
            }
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

/// **A long summit is long**: along its crest it reaches as much further than across it as
/// its kind says, and a round one the same both ways (the mean of fifty of each: a noise
/// bends the foot of each its own way).
#[test]
fn a_long_summit_is_long() {
    for kind in KINDS {
        let (mut along, mut across, mut n) = (0.0, 0.0, 0);
        for (seed, (i, j)) in (0..4u64).flat_map(|s| {
            let cells = (-12..12).flat_map(|j| (-12..12).map(move |i| (i, j)));
            cells.map(move |cell| (1000 * s + 1000, cell))
        }) {
            let Some(s) = Summit::tried(seed, i, j).next().filter(|s| s.kind == kind) else {
                continue;
            };
            if n == 50 {
                break;
            }
            n += 1;
            // How far out it weighs a tenth of what its middle does.
            let reach = |[a, b]: [f64; 2]| {
                let at = |d: f64| s.weight(seed, s.x + a * d, s.z + b * d);
                (1..400)
                    .map(|k| 50.0 * f64::from(k))
                    .take_while(|&d| at(d) > 0.1 * kind.steep)
                    .last()
                    .unwrap_or(0.0)
            };
            let [ax, az] = s.along;
            along += reach([ax, az]) + reach([-ax, -az]);
            across += reach([-az, ax]) + reach([az, -ax]);
        }
        let long = along / across;
        eprintln!("{kind:?}: {long:.2} times as long as wide, over {n}");
        assert!(
            n == 50 && (long / kind.long - 1.0).abs() < 0.12,
            "{kind:?}: {long}"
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
                    && range <= OFF_RANGES
                    && ring == 0.0
                    && s.x.hypot(s.z) >= OFF_THE_START,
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
                .any(|s| (s.x - x).hypot(s.z - z) < 20_000.0);
            all += 1;
            close += i32::from(near);
        }
    }
    eprintln!("a summit within 20 km of {close} of {all} places");
    assert!(all > 4_000 && close * 10 >= all * 9, "{close} of {all}");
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
                let d = dx.hypot(dz);
                let up = (top - eye) / d;
                if !(2_000.0..SEEN).contains(&d) || up < skyline([dx / d, dz / d]) - 0.002 {
                    return false;
                }
                // 2 degrees down on both sides, looked for degree by degree.
                [1.0, -1.0].iter().all(|side| {
                    let beside = (1..=15).map(|k| {
                        let (s, c) = (side * f64::from(k)).to_radians().sin_cos();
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
            let r = turned[0].hypot(turned[1]).max(1e-3);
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

/// The land is raised by summits and steep hills and by nothing else, and never
/// lowered: where neither lies the steepness is that of the ranges to the bit.
#[test]
fn summits_and_steep_hills_only_add_steepness() {
    let (mut raised, mut same) = ([0; LEVELS], 0);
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
            for level in 0..LEVELS {
                let a = with.steep(&near, level, x, z, 0.5);
                let b = without.steep(&near, level, x, z, 0.5);
                assert!(a >= b, "level {level} at ({x}, {z}): {a} under {b}");
                assert!(a <= super::steepness::TOP[level], "level {level}: {a}");
                // At the shore a quarter is left of what they ask, as of every steepness.
                let [low, before] = [&with, &without].map(|s| s.steep(&near, level, x, z, 0.0));
                let most = 0.25 * SUMMIT[level].max(HILLS[level]);
                assert!(
                    low <= before.max(most),
                    "level {level} at the shore: {low}, {before} without"
                );
                let asks = SUMMIT[level] * peak > 0.0 || HILLS[level] * hills > 0.0;
                if !asks {
                    assert_eq!(a.to_bits(), b.to_bits(), "level {level} at ({x}, {z})");
                    same += 1;
                }
                raised[level] += usize::from(a > b);
            }
        }
    }
    eprintln!("raised, per map level: {raised:?} of 60,000; the same: {same}");
    assert_eq!(raised[0], 0);
    assert!(raised[1] > 300 && raised[2] > raised[1] && raised[3] > raised[1]);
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
            let on = with.summit_weight(&near, x, z) > 0.0;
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
        let (top, x, z) = top_of(&maps, &s);
        let before = top_of(plain, &s).0;
        let reach = 2 * s.kind.radius as i32 + 3_300;
        let view = maps.view_lod(8, [x - reach, z - reach], [x + reach, z + reach]);
        let ground = |x: i32, z: i32| f64::from(view.ground_lod(x, z)) / 256.0;
        let around = super::tests_ranges::circle(32);
        let mut foot: Vec<f64> = (around.iter())
            .map(|&(dx, dz)| {
                let d = 1.4 * s.kind.radius;
                ground((s.x + d * dx) as i32, (s.z + d * dz) as i32)
            })
            .collect();
        foot.sort_by(f64::total_cmp);
        let rise = top - foot[16];
        eprintln!("seed {seed} {s:?}: top {top:.0} (without {before:.0}), {rise:.0} over its foot");
        assert!(top > before + 300.0, "seed {seed} {s:?}: {before} to {top}");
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

/// The blocks a walker digs to come `down` blocks lower from the highest ground of `s`, at
/// the least: over columns that differ by one block at most he walks, and what they differ
/// more he takes away. The same way leads up. Asked at every fourth column, with four
/// blocks between them; `None` when no ground within 1,600 lies that low.
fn dug_on_the_way(maps: &Maps, s: &Summit, down: i32) -> Option<i32> {
    const STEP: i32 = 4;
    const HALF: i32 = 400;
    const SIDE: i32 = 2 * HALF + 1;
    let (top, tx, tz) = top_of(maps, s);
    let reach = HALF * STEP;
    let view = maps.view_lod(1, [tx - reach, tz - reach], [tx + reach, tz + reach]);
    let ground = |i: i32| {
        let (x, z) = (tx + (i % SIDE - HALF) * STEP, tz + (i / SIDE - HALF) * STEP);
        view.ground_lod(x, z) / 256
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

/// **A summit has a way up** (the owner: a way you find or make "by taking a few blocks
/// away now and then"): 500 blocks of it cost at most [`DUG`] to take away, in all.
#[test]
fn a_summit_has_a_way_up() {
    const DUG: i32 = 24;
    let mut most = vec![];
    for (seed, maps, s) in of_each_kind() {
        let found = dug_on_the_way(&maps, &s, 500);
        eprintln!("seed {seed} {s:?}: down 500, {found:?} blocks to dig");
        most.push(found.expect("500 blocks lower ground within 1,600"));
    }
    assert!(
        most.len() >= 6 && most.iter().all(|&n| n <= DUG),
        "{most:?}"
    );
}

/// The first `count` squares of 4 km in the ranges of `maps`, young ones or old ones, on
/// land and 20 km apart: as a summit's middle.
fn ranges(maps: &Maps, young: bool, count: usize) -> Vec<Summit> {
    let steep = maps.steepness();
    let near = steep.near([0.0, 0.0], [0.0, 0.0]);
    let mut cells: Vec<(i64, i64)> = (-40..=40)
        .flat_map(|j| (-40..=40).map(move |i| (i, j)))
        .collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    let mut out: Vec<Summit> = vec![];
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
        let apart = |s: &Summit| (s.x - x).abs().max((s.z - z).abs()) >= 20_000.0;
        if land && out.iter().all(apart) {
            let (kind, along) = (KINDS[0], [1.0, 0.0]);
            out.push(Summit { x, z, kind, along });
            if out.len() == count {
                break;
            }
        }
    }
    out
}

/// **A range has walls, and few** (`docs/LAND.md` §6.2, `docs/MOUNTAINS.md` §8), on the
/// game's own maps: of a young range at most 12% is over 45 degrees and 2.5% over 60, and
/// at least 3% is a cliff. An old one has next to none.
#[test]
fn a_range_has_few_walls() {
    for young in [true, false] {
        let mut shares = vec![];
        for seed in SEEDS {
            let maps = Maps::for_the_game(seed);
            for s in ranges(&maps, young, 2) {
                let at = (s.x as i32, s.z as i32);
                let [over_45, over_60] =
                    [1.0, 3f64.sqrt()].map(|tan| super::tests_rock::steep_share(&maps, at, tan));
                eprintln!("seed {seed}, young {young}, {at:?}: {over_45:.4} over 45, {over_60:.4} over 60");
                shares.push([over_45, over_60]);
            }
        }
        let n = shares.len() as f64;
        let [a, b] = [0, 1].map(|k| shares.iter().map(|s| s[k]).sum::<f64>() / n);
        let well = if young {
            (0.03..=0.12).contains(&a) && b <= 0.025
        } else {
            a <= 0.03 && b <= 0.005
        };
        assert!(
            shares.len() >= 4 && well,
            "young {young}: {a} over 45 degrees, {b} over 60"
        );
    }
}

/// **A range has a way up** (`docs/LAND.md` step 5): no wall of rock closes it. A young one
/// costs at most 16 blocks to take away over 600 of height, an old one none over 200.
#[test]
fn a_range_has_a_way_up() {
    let mut seen = 0;
    for seed in SEEDS {
        let maps = Maps::for_the_game(seed);
        for (young, down, most) in [(true, 600, 16), (false, 200, 0)] {
            for s in ranges(&maps, young, 2) {
                let found = dug_on_the_way(&maps, &s, down);
                eprintln!("seed {seed}, young {young} {s:?}: down {down}, {found:?} blocks to dig");
                assert!(
                    found.is_none_or(|n| n <= most),
                    "seed {seed} {s:?}: {found:?}"
                );
                seen += usize::from(found.is_some());
            }
        }
    }
    assert!(seen >= 6, "{seen} ranges with ground low enough");
}

/// **Steep hills come now and then**: they lie on a tenth to a quarter of the land,
/// and there the ground is steeper than the same ground without them.
#[test]
fn hills_are_steep_in_patches() {
    let (mut inside, mut all) = (0, 0);
    let (mut steeper, mut patches) = (vec![], 0);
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
            steeper.push(slope(&maps) / slope(&plain).max(1e-3));
        }
    }
    steeper.sort_by(f64::total_cmp);
    let share = inside as f64 / all as f64;
    eprintln!("steep hills on {share:.3} of the land; {patches} patches, steeper by {steeper:.1?}");
    assert!((0.10..0.25).contains(&share), "{share}");
    assert!(patches >= 30 && steeper[patches / 2] > 1.8, "{steeper:?}");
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
                let s = steep.summit(i, j);
                for v in s.map_or([0.0; 5], |s| {
                    [s.x, s.z, s.kind.radius, s.along[0], s.along[1]]
                }) {
                    pin = (pin ^ v.to_bits()).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }
    assert_eq!(pin, 0x3fd2_ab0d_c5fe_e3dd, "{pin:#018x}");
}
