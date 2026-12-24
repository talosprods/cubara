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
use super::summits::{hills_weight, summit, summit_weight, Summit, CELL, HILLS, RADIUS, SUMMIT};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn game(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, Maps::steep_of_the_game(seed, LandRules::DECIDED))
        .with_rules(LandRules::DECIDED)
}

/// The first `count` summits of `maps` round the origin whose land is all land: the
/// middle and eight places at its foot.
fn summits_on_land(maps: &Maps, count: usize) -> Vec<Summit> {
    let mut cells: Vec<(i64, i64)> = (-8..8).flat_map(|j| (-8..8).map(move |i| (i, j))).collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    let land = |x: f64, z: f64| maps.land().sample(x, z).0 > 0.02;
    cells
        .into_iter()
        .filter_map(|(i, j)| summit(maps.seed(), i, j))
        .filter(|s| {
            let r = s.radius * 1.5;
            let foot = [-1.0, 0.0, 1.0].map(|a| [-1.0, 0.0, 1.0].map(|b| (a, b)));
            (foot.as_flattened().iter()).all(|&(a, b)| land(s.x + a * r, s.z + b * r))
        })
        .take(count)
        .collect()
}

/// The highest ground of a summit at 32 blocks, and where.
fn top_of(maps: &Maps, s: &Summit) -> (f64, i32, i32) {
    let r = s.radius as i32 / 2;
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
/// the summit that weighs most of all, not of those the short cut happens to look at.
#[test]
fn a_summit_has_no_seam_where_a_cell_ends() {
    let mut outside = 0;
    for seed in SEEDS {
        for k in 0..4000i64 {
            // Places spread over a summit, whose own cell need not be theirs.
            let h = hash(seed + 9, k, 1);
            let (i, j) = (k % 20 - 10, k / 20 % 20 - 10);
            let Some(s) = summit(seed, i, j) else {
                continue;
            };
            let reach = 2.0 * s.radius;
            let x = s.x + (2.0 * lo01(h) - 1.0) * reach;
            let z = s.z + (2.0 * hi01(h) - 1.0) * reach;
            let cell = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
            let weight = summit_weight(seed, x, z);
            outside += usize::from(cell != (i, j) && weight > 0.0);
            // One block on, over any border: the weight goes on smoothly.
            for (dx, dz) in [(1.0, 0.0), (0.0, 1.0)] {
                let next = summit_weight(seed, x + dx, z + dz);
                assert!(
                    (next - weight).abs() < 0.003,
                    "seed {seed}: from {weight} to {next} in one block at ({x}, {z})"
                );
            }
        }
        // And along every border of the cells, where the short cut changes its mind.
        for k in 0..40_000i64 {
            let along = (k % 4000) as f64 * 75.0 - 150_000.0;
            for half in [0.0, 0.5] {
                let line = ((k / 4000 - 5) as f64 + half) * CELL;
                let step = |a: f64, b: f64| (a - b).abs();
                assert!(
                    step(
                        summit_weight(seed, line - 0.5, along),
                        summit_weight(seed, line + 0.5, along)
                    ) < 0.003
                        && step(
                            summit_weight(seed, along, line - 0.5),
                            summit_weight(seed, along, line + 0.5)
                        ) < 0.003,
                    "seed {seed}: a seam on the line {line} at {along}"
                );
            }
        }
    }
    assert!(
        outside > 100,
        "{outside} places in a cell beside the summit's own"
    );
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
            let (peak, hills) = (summit_weight(seed, x, z), hills_weight(seed, x, z));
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
            let on = summit_weight(seed, x, z) > 0.0;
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
    for seed in SEEDS {
        let maps = Maps::for_the_game(seed);
        let plain = Maps::with_rules(seed, LandRules::DECIDED);
        for s in summits_on_land(&maps, 3) {
            let (top, x, z) = top_of(&maps, &s);
            let before = top_of(&plain, &s).0;
            let reach = 2 * RADIUS[1] as i32;
            let view = maps.view_lod(8, [x - reach, z - reach], [x + reach, z + reach]);
            let ground = |x: i32, z: i32| f64::from(view.ground_lod(x, z)) / 256.0;
            let around = super::tests_ranges::circle(32);
            let mut foot: Vec<f64> = (around.iter())
                .map(|&(dx, dz)| {
                    let d = 1.4 * s.radius;
                    ground((s.x + d * dx) as i32, (s.z + d * dz) as i32)
                })
                .collect();
            foot.sort_by(f64::total_cmp);
            let rise = top - foot[16];
            eprintln!(
                "seed {seed} {s:?}: top {top:.0} (without {before:.0}), {rise:.0} over its foot"
            );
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
/// away now and then"): 600 blocks of it cost at most [`DUG`] to take away, in all.
#[test]
fn a_summit_has_a_way_up() {
    const DUG: i32 = 24;
    let mut most = vec![];
    for seed in SEEDS {
        let maps = Maps::for_the_game(seed);
        for s in summits_on_land(&maps, 3) {
            let found = dug_on_the_way(&maps, &s, 600);
            eprintln!("seed {seed} {s:?}: down 600, {found:?} blocks to dig");
            most.push(found.expect("600 blocks lower ground within 1,600"));
        }
    }
    assert!(
        most.len() >= 6 && most.iter().all(|&n| n <= DUG),
        "{most:?}"
    );
}

/// The first `count` squares of 4 km in the ranges of `maps`, young ones or old ones, on
/// land and 20 km apart: as a summit's middle and radius.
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
            let radius = 4_000.0;
            out.push(Summit { x, z, radius });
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
            let clear = summit_weight(seed, x, z) == 0.0 && maps.land().sample(x, z).0 > 0.05;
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
    summits_on_land(&Maps::with_rules(seed, LandRules::DECIDED), count)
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
        for j in -20..20 {
            for i in -20..20 {
                let s = summit(seed, i, j).map_or([0.0; 3], |s| [s.x, s.z, s.radius]);
                for v in s {
                    pin = (pin ^ v.to_bits()).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }
    assert_eq!(pin, 0x3fd2_ab0d_c5fe_e3dd, "{pin:#018x}");
}
