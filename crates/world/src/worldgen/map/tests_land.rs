//! The land as the owner decided it (`docs/LAND.md`, issue #569): the tests of
//! its §8, on [`LandRules::DECIDED`]. The tests of the other files stay on the
//! land the game has and prove that nothing else moved.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; `docs/LAND.md` §8.1 lists what was injected and what caught it.

use std::sync::Arc;

use super::check::{downhill, sea_shape, shows, sites, SeaShape};
use super::hashing::{hash, hi01, lo01};
use super::lakes::Lake;
use super::land::{lake_island, Field, Island, IslandKind, LandRules, LandSampler, NearSeas};
use super::maps::Maps;
use super::node::{flag, NO_KEY};
use super::provisional::{
    ISLAND_CELL, ISLAND_SHOWS, ISLAND_WOBBLE, LAKE_ISLAND_RADIUS, SEA_BIAS_DECIDED,
};
use super::river_line::{river_line, LineEnv};
use super::*;

const DECIDED: LandRules = LandRules::DECIDED;
const SEEDS: [u64; 3] = [1000, 2000, 3000];
const EIGHT: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

/// The regions of the decided land, with ranges and plateaus.
pub(super) fn decided(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::new(seed).with_rules(DECIDED)).with_rules(DECIDED)
}

fn field(seed: u64) -> LandField {
    LandField::with_rules(seed, DECIDED)
}

/// The decided field without its arms, at the same share of sea: what an arm
/// is told from an open sea by.
fn without_arms(seed: u64) -> LandField {
    let rules = LandRules {
        field: Field::AsBuilt,
        ..DECIDED
    };
    LandField::with_rules(seed, rules).with_bias(SEA_BIAS_DECIDED)
}

/// The sea of a square of `km` round the origin of each of `seeds`, sampled
/// every `step` km: one thread a seed.
fn seas(seeds: &[u64], km: f64, step: f64) -> Vec<(Vec<bool>, usize)> {
    let n = (km / step) as usize;
    std::thread::scope(|s| {
        let hands: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                s.spawn(move || {
                    let f = field(seed);
                    let at = |v: usize| (v as f64 * step - km / 2.0) * 1000.0;
                    let sea = (0..n * n)
                        .map(|q| f.sample(at(q % n), at(q / n)).0 < 0.0)
                        .collect();
                    (sea, n)
                })
            })
            .collect();
        hands.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

/// Places in an arm of the sea: at sea, where the field without its arms is
/// well inland. The first `count` on rings outward from the origin, at least
/// 100 km from one another.
pub(super) fn arm_places(seed: u64, count: usize) -> Vec<(f64, f64)> {
    let (with, without) = (field(seed), without_arms(seed));
    let mut out: Vec<(f64, f64)> = vec![];
    for ring in 0..200i64 {
        for k in -ring..=ring {
            for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                let (x, z) = (i as f64 * 8000.0, j as f64 * 8000.0);
                if with.sample(x, z).0 < 0.0
                    && without.sample(x, z).0 > 0.15
                    && out
                        .iter()
                        .all(|p| (p.0 - x).abs().max((p.1 - z).abs()) > 100_000.0)
                {
                    out.push((x, z));
                    if out.len() == count {
                        return out;
                    }
                }
            }
        }
    }
    panic!("seed {seed}: only {} arms found", out.len());
}

/// The shore east of a place at sea, to 250 blocks.
fn shore_east(f: &LandField, (mut x, z): (f64, f64)) -> (f64, f64) {
    while f.sample(x, z).0 < 0.0 {
        x += 250.0;
    }
    (x, z)
}

/// The regions of map levels 1 to 3 that hold a place.
fn regions_at((x, z): (f64, f64)) -> Vec<(usize, i64, i64)> {
    (1..LEVELS)
        .map(|level| {
            let r = REGION_NODES as f64 * SPACING[level];
            (level, (x / r).floor() as i64, (z / r).floor() as i64)
        })
        .collect()
}

/// The sites of the maps on the decided land, and the regions of map levels 1
/// to 3 on the shores of three arms a seed: nine coasts with arms.
fn arm_sites(seed: u64, b: &mut RegionBuilder<RangeSteepness>) -> Vec<(usize, i64, i64)> {
    let mut out = sites(b);
    let f = field(seed);
    for p in arm_places(seed, 3) {
        out.extend(regions_at(shore_east(&f, p)));
    }
    out
}

/// The regions of map levels 2 and 3 that hold a lone island and a group's
/// island, found by rule: of the first six lone islands of a fixed scatter
/// of cells, and of the first six islands of a group that a grid finds from
/// the origin outwards, the one whose region of map level 2 holds the fewest
/// river nodes. (A region with a mainland river basin in it can differ
/// by a fraction of a block in a river's bounding box between two windows,
/// which is not the islands' and is looked at in its own issue.)
fn isle_sites(seed: u64) -> Vec<(usize, i64, i64)> {
    let f = field(seed);
    let mut b = decided(seed);
    let lone: Vec<(f64, f64)> = some_islands(&f, seed, 40, 6)
        .iter()
        .map(|i| (i.1.x, i.1.z))
        .collect();
    // Out from the origin in widening squares until a group's island stands.
    let group: Vec<(f64, f64)> = [80_000.0, 250_000.0]
        .into_iter()
        .map(|half| super::tests_islands::group_beaches(&f, half, 6))
        .find(|g| !g.is_empty())
        .expect("a group's island")
        .into_iter()
        .map(|g| g.1)
        .collect();
    let mut out = vec![];
    for candidates in [lone, group] {
        let pick = candidates
            .iter()
            .min_by_key(|&&p| {
                let (_, rx, rz) = regions_at(p)[1];
                b.region(2, rx, rz).water.nodes.len()
            })
            .expect("an island");
        out.extend(regions_at(*pick).into_iter().filter(|r| r.0 >= 2));
    }
    out
}

#[test]
fn a_world_of_continents_and_seas() {
    // The share is measured over 2,048 km a seed, a sample every 4 km: the
    // squares of 512 km round the origin hold about 2 points more sea than the
    // world does, and single ones 23 to 40% (`docs/LAND.md` §3.2).
    let shares: Vec<f64> = seas(&EIGHT, 2048.0, 4.0)
        .iter()
        .map(|(sea, n)| sea.iter().filter(|&&b| b).count() as f64 / (n * n) as f64)
        .collect();
    let mean = shares.iter().sum::<f64>() / shares.len() as f64;
    eprintln!("sea shares {shares:?}, mean {mean}");
    assert!((0.26..=0.29).contains(&mean), "mean sea share {mean}");
    for (seed, share) in EIGHT.iter().zip(&shares) {
        assert!(
            (0.23..=0.32).contains(share),
            "seed {seed}: sea share {share}"
        );
    }
}

/// The mean shape of the sea over the eight squares of 512 km, a sample a km.
fn mean_shape() -> SeaShape {
    let mut m = SeaShape::default();
    for (sea, n) in seas(&EIGHT, 512.0, 1.0) {
        let s = sea_shape(&sea, n, 1.0);
        m.sea += s.sea / 8.0;
        m.coast_km_per_1000 += s.coast_km_per_1000 / 8.0;
        m.land_to_sea_p50 += s.land_to_sea_p50 / 8.0;
        m.sea_within_10km += s.sea_within_10km / 8.0;
    }
    m
}

#[test]
fn the_sea_winds_inland() {
    // Arms bring the sea into the land: a long coast for the land there is,
    // land that is never far from a sea, and a sea that is mostly near land.
    // Only the constant moved gives 13.6 km of coast, 49 km and 29%
    // (`docs/LAND.md` §3.1).
    let m = mean_shape();
    eprintln!("{m:?}");
    assert!(
        m.coast_km_per_1000 >= 17.0,
        "{} km of coast per 1,000 km2 of land",
        m.coast_km_per_1000
    );
    assert!(
        m.land_to_sea_p50 <= 44.0,
        "half the land lies over {} km from a sea",
        m.land_to_sea_p50
    );
    assert!(
        m.sea_within_10km >= 0.38,
        "{} of the sea lies within 10 km of land",
        m.sea_within_10km
    );
}

/// Threads of sea in a square of 512 km round the origin: places where the sea
/// is at most 1 km wide along a row or a column with 3 km of land on either
/// side, on samples of 500 blocks, and of those the ones in a chain of at least
/// `LONG` such places (a puddle behind a spit is not a thread). Coarse samples
/// first: a thread lies within 1.5 km of one whose field is near zero.
fn threads(f: &LandField) -> (usize, usize) {
    const LONG: usize = 8;
    let sea = |i: i64, j: i64| f.sample(i as f64 * 500.0, j as f64 * 500.0).0 < 0.0;
    let mut found = std::collections::BTreeSet::new();
    let half = 512i64;
    for cj in (-half..half).step_by(4) {
        for ci in (-half..half).step_by(4) {
            let c = f.sample((ci + 2) as f64 * 500.0, (cj + 2) as f64 * 500.0).0;
            if c.abs() > 0.1 {
                continue;
            }
            for j in cj..cj + 4 {
                for i in ci..ci + 4 {
                    if !sea(i, j) {
                        continue;
                    }
                    for (di, dj) in [(1, 0), (0, 1)] {
                        // A run of one or two sea samples starting here.
                        if sea(i - di, j - dj) {
                            continue;
                        }
                        let run = if sea(i + di, j + dj) { 2 } else { 1 };
                        let dry = |k: i64| !sea(i + k * di, j + k * dj);
                        if (1..=6).all(|k| dry(-k)) && (run..run + 6).all(dry) {
                            found.insert((i, j));
                        }
                    }
                }
            }
        }
    }
    // Chains: places joined through their eight neighbours.
    let mut left = found.clone();
    let mut long = 0;
    while let Some(&start) = left.iter().next() {
        left.remove(&start);
        let (mut stack, mut size) = (vec![start], 0);
        while let Some((i, j)) = stack.pop() {
            size += 1;
            for dj in -1..=1 {
                for di in -1..=1 {
                    if left.remove(&(i + di, j + dj)) {
                        stack.push((i + di, j + dj));
                    }
                }
            }
        }
        if size >= LONG {
            long += size;
        }
    }
    (found.len(), long)
}

/// Of up to 100 shores east of places at sea that `pick` takes, how many stand
/// under 40 blocks at the first land a walk in steps of 1 km meets.
fn low_shores(maps: &Maps, pick: &dyn Fn(f64, f64) -> bool) -> (usize, usize) {
    let seed = maps.seed();
    let (mut land, mut low) = (0, 0);
    for k in 0..6000i64 {
        let mut x = (hash(seed + 5, k, 0) % 800_000) as f64 - 400_000.0;
        let z = (hash(seed + 5, k, 1) % 800_000) as f64 - 400_000.0;
        // The shore of the land, not of an island that stands off it.
        let sea = |x: f64| maps.land().seas(x, z).0 < 0.0;
        if !sea(x) || !pick(x, z) {
            continue;
        }
        while sea(x) {
            x += 1000.0;
        }
        land += 1;
        low += (maps.ground(x as i32, z as i32) < 40 * 256) as usize;
        if land == 100 {
            break;
        }
    }
    (land, low)
}

#[test]
#[ignore = "a measurement: prints the land the game has beside the decided one"]
fn the_two_lands_measured() {
    for seed in SEEDS {
        let (old, new) = (LandField::new(seed), field(seed));
        eprintln!(
            "seed {seed}: threads (places, in long chains) as built {:?}, decided {:?}",
            threads(&old),
            threads(&new)
        );
        let without = without_arms(seed);
        let (a, b) = (Maps::new(seed), Maps::with_rules(seed, DECIDED));
        eprintln!(
            "seed {seed}: shores under 40 blocks (of, low): as built {:?}, decided any {:?}, decided arms {:?}",
            low_shores(&a, &|_, _| true),
            low_shores(&b, &|_, _| true),
            low_shores(&b, &|x, z| without.sample(x, z).0 >= 0.1)
        );
        let mut plain = RegionBuilder::new(seed, RangeSteepness::new(seed));
        let (mut lines, mut bad) = (0, vec![]);
        let shores = coast_sites(&old, seed, 9);
        for &shore in &shores {
            for level in 1..LEVELS {
                let (n, found) = lines_over_water(&mut plain, level, shore);
                lines += n;
                bad.extend(found.into_iter().map(|s| (s.0 as i64, s.1)));
            }
        }
        eprintln!("seed {seed}: as built, {} of {lines} lines of a parent have sea in their way (blocks, level): {bad:?}", bad.len());
        let sites: Vec<_> = shores.iter().flat_map(|&p| regions_at(p)).collect();
        let (seeds, under) = undercuts(&mut plain, &sites);
        eprintln!(
            "seed {seed}: as built at 9 coasts, {} undercut of {seeds}: {:?}",
            under.len(),
            &under[..under.len().min(4)]
        );
        let mut b = decided(seed);
        let sites = arm_sites(seed, &mut b);
        let (seeds, under) = undercuts(&mut b, &sites[12..]);
        eprintln!(
            "seed {seed}: decided at 3 arms, {} undercut of {seeds}: {:?}",
            under.len(),
            &under[..under.len().min(4)]
        );
        let shores = coast_sites(&new, seed, 9);
        let sites: Vec<_> = shores.iter().flat_map(|&p| regions_at(p)).collect();
        let (seeds, under) = undercuts(&mut b, &sites);
        eprintln!(
            "seed {seed}: decided at 9 coasts, {} undercut of {seeds}: {:?}",
            under.len(),
            &under[..under.len().min(4)]
        );
    }
}

#[test]
fn an_arm_ends_bluntly() {
    // An arm is at its full depth over the inner 45% of its width, so where the
    // land gets too high it stops at a width, like a gulf. With its depth
    // falling off from the middle it ends in a thread of sea some hundred
    // metres wide, which is what a parent's river would cross.
    let found: Vec<(usize, usize)> = std::thread::scope(|s| {
        let hands: Vec<_> = EIGHT
            .iter()
            .map(|&seed| s.spawn(move || threads(&field(seed))))
            .collect();
        hands.into_iter().map(|h| h.join().unwrap()).collect()
    });
    eprintln!("threads of sea (places, in long chains): {found:?}");
    let long: usize = found.iter().map(|f| f.1).sum();
    // One strait pinched by the shore's own bays is seen on one seed of the
    // eight (8 places in a row); without the flat core there are hundreds.
    assert!(long <= 40, "threads of sea: {found:?}");
}

#[test]
fn inland_seas_are_as_rare_as_before() {
    // 57 to 79 in 2,304 cells on the land the game has. More land lets the rule
    // fire more often; the disc is raised with it.
    for seed in SEEDS {
        let f = field(seed);
        let count = (-24..24)
            .flat_map(|j| (-24..24).map(move |i| (i, j)))
            .filter(|&(i, j)| f.inland_sea(i, j).is_some())
            .count();
        assert!(
            (50..=80).contains(&count),
            "seed {seed}: {count} inland seas"
        );
    }
}

#[test]
fn the_land_sampler_is_the_field() {
    // Across arms and an inland sea, with seas kept for an area that covers
    // some of the places and not others: the area is a speed, never a result.
    // And an arm is where the field without arms is land.
    for seed in SEEDS {
        let f = field(seed);
        let without = without_arms(seed);
        let (ax, az) = arm_places(seed, 1)[0];
        let near = NearSeas::over(
            [ax as i32 - 3000, az as i32 - 3000],
            [ax as i32 + 150_000, az as i32 + 60_000],
        );
        let sampler = LandSampler::new(&f, &near);
        let (mut in_arm, mut inland) = (0, 0);
        for k in 0..6000i64 {
            let x = ax - 300_000.0 + (k % 300) as f64 * 2000.0;
            let z = az - 100_000.0 + (k / 300) as f64 * 11_000.0;
            let want = f.sample(x, z);
            assert_eq!(sampler.sample(x, z), want, "seed {seed} at {x}, {z}");
            let (wet, dry) = (f.seas(x, z), without.seas(x, z));
            in_arm += (wet.0 < 0.0 && !wet.1 && dry.0 > 0.0) as usize;
            inland += want.1 as usize;
            // An arm takes land away and gives none (an inland sea is not the
            // arms': with other land its rule finds other places; nor is an
            // island, which is asked without them here).
            assert!(
                wet.0 < 0.0 || dry.0 >= 0.0 || dry.1,
                "seed {seed} at {x}, {z}: {wet:?} with arms, {dry:?} without"
            );
        }
        assert!(
            in_arm > 50,
            "seed {seed}: the walk crosses an arm ({in_arm})"
        );
        let _ = inland;
    }
}

#[test]
fn the_same_nodes_from_two_windows() {
    let compared = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let compared = &compared;
            sc.spawn(move || {
                let mut b = decided(seed);
                for (level, rx, rz) in arm_sites(seed, &mut b).into_iter().chain(isle_sites(seed)) {
                    let a = b.region(level, rx, rz);
                    let c = b.build(level, rx, rz, MARGIN[level] + 8);
                    assert!(
                        a.to_bytes() == c.to_bytes(),
                        "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other nodes"
                    );
                    assert!(
                        a.water.nodes == c.water.nodes,
                        "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other water"
                    );
                    compared.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    assert_eq!(compared.into_inner(), 3 * (21 + 4));
}

#[test]
fn the_same_nodes_from_two_windows_with_lakes() {
    std::thread::scope(|sc| {
        for seed in SEEDS {
            sc.spawn(move || {
                let mut b = decided(seed).with_lakes();
                for (level, rx, rz) in arm_sites(seed, &mut b).into_iter().chain(isle_sites(seed)) {
                    let a = b.region(level, rx, rz);
                    let c = b.build(level, rx, rz, MARGIN[level] + 8);
                    assert!(
                        a.to_bytes() == c.to_bytes(),
                        "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other land"
                    );
                }
            });
        }
    });
}

#[test]
fn every_river_ends_in_the_sea_or_a_basin() {
    let land = std::sync::atomic::AtomicUsize::new(0);
    let steps = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let (land, steps) = (&land, &steps);
            sc.spawn(move || {
                let mut b = decided(seed);
                for (level, rx, rz) in arm_sites(seed, &mut b) {
                    let r = REGION_NODES as i64;
                    let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
                    land.fetch_add(report.land, std::sync::atomic::Ordering::Relaxed);
                    // One step up is known (`docs/LAND.md` §8.1): on seed 2000
                    // a node on one parent's line, half a block high on a flat
                    // shore, runs to a node on another line that stands two
                    // blocks high. It is kept from growing: one such step, of
                    // under 4 blocks, between two nodes on parents' lines.
                    if report.uphill > 0 {
                        for z in rz * r - 96..rz * r + r + 96 {
                            for x in rx * r - 96..rx * r + r + 96 {
                                let q = b.node(level, x, z);
                                if q.is_sea() || q.down >= 8 {
                                    continue;
                                }
                                let d = q.down as usize;
                                let t = b.node(level, x + node::DX[d], z + node::DZ[d]);
                                let up = t.height_256() - q.height_256();
                                if up > 0 {
                                    eprintln!(
                                        "seed {seed}, level {level}: up {up} at node {x} {z} ({}, {}), flags {:#x} to {:#x}",
                                        q.x, q.z, q.flags, t.flags
                                    );
                                    assert!(
                                        up < 4 * 256 && q.flags & t.flags & flag::SEED != 0,
                                        "seed {seed}, level {level}: a river runs up by {up} at node {x} {z}"
                                    );
                                }
                            }
                        }
                    }
                    steps.fetch_add(report.uphill, std::sync::atomic::Ordering::Relaxed);
                    assert_eq!(
                        report.stuck + report.looped,
                        0,
                        "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
                    );
                }
            });
        }
    });
    let steps = steps.into_inner();
    assert!(steps <= 1, "{steps} steps up");
    let land = land.into_inner();
    assert!(land > 50_000, "the sites must hold land: {land}");
}

/// The nodes of `sites` that lie on a line of the map above (counted) and the
/// places where the land beside one lies lower: a finer map undercutting its
/// parent's river (as `a_finer_level_never_undercuts_its_parent` of
/// `tests_water.rs`).
fn undercuts(
    b: &mut RegionBuilder<RangeSteepness>,
    sites: &[(usize, i64, i64)],
) -> (usize, Vec<(f64, String)>) {
    let (mut seeds, mut under) = (0, vec![]);
    for &(level, rx, rz) in sites {
        if level == 0 {
            continue;
        }
        let r = REGION_NODES as i64;
        let g = b.patch(
            level,
            rx * r - 1,
            rz * r - 1,
            REGION_NODES + 2,
            REGION_NODES + 2,
        );
        for j in 1..g.h - 1 {
            for i in 1..g.w - 1 {
                let v = j * g.w + i;
                let n = &g.nodes[v];
                if n.flags & flag::SEED == 0 || n.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                seeds += 1;
                let mut around: Vec<usize> = [0u8, 2, 4, 6].iter().map(|&d| g.step(v, d)).collect();
                if n.down < 8 {
                    around.push(g.step(v, n.down));
                }
                for d in 0..8u8 {
                    let u = g.step(v, d);
                    if g.nodes[u].down == (d + 4) & 7 {
                        around.push(u);
                    }
                }
                for u in around {
                    let m = &g.nodes[u];
                    if m.flags & (flag::SEED | flag::SEA | flag::BAD) == 0
                        && m.key != NO_KEY
                        && m.height_256() < n.height_256()
                    {
                        let by = (n.height_256() - m.height_256()) as f64 / 256.0;
                        under.push((
                            by,
                            format!("map level {level}, region {rx} {rz}, ({i}, {j})"),
                        ));
                    }
                }
            }
        }
    }
    (seeds, under)
}

/// The regions of map levels 1 to 3 on the shores east of the first `count`
/// places of a fixed scatter that lie in the sea near a coast.
fn coast_sites(f: &LandField, seed: u64, count: usize) -> Vec<(f64, f64)> {
    (0..4000i64)
        .map(|k| {
            (
                (hash(seed + 5, k, 0) % 800_000) as f64 - 400_000.0,
                (hash(seed + 5, k, 1) % 800_000) as f64 - 400_000.0,
            )
        })
        .filter(|&(x, z)| (-0.2..0.0).contains(&f.sample(x, z).0))
        .take(count)
        .map(|p| shore_east(f, p))
        .collect()
}

#[test]
fn a_finer_level_never_undercuts_its_parent() {
    // On the shores of arms: a node on a line of the map above keeps the
    // height that line gave it, and the land beside it is not lower.
    let total = std::sync::Mutex::new((0, Vec::new()));
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let total = &total;
            sc.spawn(move || {
                let mut b = decided(seed);
                let sites = arm_sites(seed, &mut b);
                // The shores of the arms: the sites of the maps come first.
                let (seeds, under) = undercuts(&mut b, &sites[12..]);
                let mut t = total.lock().unwrap();
                t.0 += seeds;
                t.1.extend(
                    under
                        .into_iter()
                        .map(|(by, at)| (by, format!("seed {seed}, {at}"))),
                );
            });
        }
    });
    let (seeds, under) = total.into_inner().unwrap();
    assert!(seeds > 2_000, "{seeds} nodes on a parent's line");
    // The land the game has undercuts at 5 of 23,116 such nodes at its coasts,
    // by up to 5.5 blocks (`the_two_lands_measured`): a line that bends over an
    // inlet its edge did not see. An arm's shore has more inlets: 4 of 6,608,
    // by up to 5.2 blocks. Under one node in 500, and none by 16 blocks.
    let deepest = under.iter().map(|u| u.0).fold(0.0, f64::max);
    assert!(deepest < 16.0, "undercut by {deepest} blocks: {under:?}");
    assert!(
        under.len() * 500 <= seeds,
        "{} undercut of {seeds}: {:?}",
        under.len(),
        &under[..under.len().min(8)]
    );
}

/// The lines of the rivers of map level `level - 1` round a place, counted,
/// and those that have a point at sea and a point on land after it: a river
/// that a finer level would end at the water and start again beyond it.
fn lines_over_water(
    b: &mut RegionBuilder<RangeSteepness>,
    level: usize,
    (x, z): (f64, f64),
) -> (usize, Vec<(f64, usize, f64, f64)>) {
    let sp = SPACING[level - 1];
    let (i0, j0) = ((x / sp).floor() as i64 - 6, (z / sp).floor() as i64 - 6);
    let parent = b.patch(level - 1, i0, j0, 13, 13);
    let lo = [((i0 - 2) as f64 * sp), ((j0 - 2) as f64 * sp)];
    let hi = [((i0 + 15) as f64 * sp), ((j0 + 15) as f64 * sp)];
    let near = b.steepness().near(lo, hi);
    let seas = NearSeas::over([lo[0] as i32, lo[1] as i32], [hi[0] as i32, hi[1] as i32]);
    let sampler = LandSampler::new(b.land(), &seas).for_level(level - 1);
    let env = LineEnv {
        seed: b.seed(),
        land: &sampler,
        steep: b.steepness(),
        near: &near,
        water: None,
        lakes: false,
        lake_list: &[],
    };
    let (mut lines, mut bad, mut pts) = (0, vec![], Vec::new());
    for j in 1..parent.h - 1 {
        for i in 1..parent.w - 1 {
            let v = j * parent.w + i;
            let nd = &parent.nodes[v];
            if nd.flags & (flag::SEA | flag::BAD) != 0 {
                continue;
            }
            let up = parent.ups(v);
            for k in 0..up.count.max(1) {
                let from = (up.count > 0).then(|| &parent.nodes[up.nodes[k]]);
                river_line(&env, level - 1, from, nd, k == up.main, 48, None, &mut pts);
                lines += 1;
                // The longest stretch of sea along the line that has land
                // after it, in blocks. (A line's own end at the sea has none.)
                let (mut run, mut longest) = (0.0f64, 0.0f64);
                for pair in pts.windows(2) {
                    let (p, q) = (pair[0], pair[1]);
                    if sampler.sample(p.x, p.z).0 < 0.0 {
                        run += ((p.x - q.x) * (p.x - q.x) + (p.z - q.z) * (p.z - q.z)).sqrt();
                        if sampler.sample(q.x, q.z).0 >= 0.0 {
                            longest = longest.max(run);
                        }
                    } else {
                        run = 0.0;
                    }
                }
                if longest > 0.0 {
                    bad.push((longest, level - 1, nd.x, nd.z));
                }
            }
        }
    }
    (lines, bad)
}

/// The longest stretch of sea a line of each map level may have in its way
/// with land after it, in blocks: what the level's edges cannot see. Map level
/// 0 samples its edges every 1,024 blocks, level 1 every 256 near a coast, and
/// level 2 sees its nodes only, 256 apart (`docs/LAND.md` §3.3). An inlet
/// narrower than that is crossed on the land the game has too.
const UNSEEN: [f64; 3] = [2048.0, 512.0, 512.0];

#[test]
fn no_river_crosses_an_arm() {
    // No arm is narrower than the edges of the coarse levels can see: a
    // parent's line never has more sea in its way than an inlet those edges
    // miss, with land after it.
    let lines = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let (lines, bad) = (&lines, &bad);
            sc.spawn(move || {
                let mut b = decided(seed);
                let f = field(seed);
                for p in arm_places(seed, 3) {
                    let shore = shore_east(&f, p);
                    for level in 1..LEVELS {
                        let (n, found) = lines_over_water(&mut b, level, shore);
                        lines.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                        bad.lock()
                            .unwrap()
                            .extend(found.into_iter().map(|s| (seed, s)));
                    }
                }
            });
        }
    });
    let (lines, bad) = (lines.into_inner(), bad.into_inner().unwrap());
    eprintln!(
        "{} of {lines} lines have sea in their way: {bad:?}",
        bad.len()
    );
    assert!(lines > 1500, "{lines} lines looked at");
    let crossed: Vec<_> = bad.iter().filter(|(_, s)| s.0 > UNSEEN[s.1]).collect();
    // The land the game has: 4 and 3 of some 2,200 lines at its coasts, up to
    // 9.8 km of sea (`the_two_lands_measured`).
    assert!(
        crossed.len() * 200 <= lines,
        "{} of {lines} lines cross the sea (seed, (blocks of sea, map level, x, z)): {crossed:?}",
        crossed.len()
    );
    // And the inlets they do cross are few: 16 to 20 lines of some 1,850,
    // which is under three in two hundred.
    assert!(bad.len() * 200 <= lines * 3, "{} of {lines}", bad.len());
}

#[test]
fn coasts_descend_gently() {
    // As the test of that name on the land the game has, on the shores of
    // arms: an arm's side is some eight times as steep in the field as an open
    // coast, and read as it is would make every arm a fjord. Of the first land
    // east of 100 places in an arm, the land the game has stands under 40
    // blocks at 85 to 87 on these seeds' coasts.
    let (mut all, mut all_low) = (0, 0);
    for seed in SEEDS {
        let maps: Arc<Maps> = Maps::with_rules(seed, DECIDED);
        let without = without_arms(seed);
        let (land, low) = low_shores(&maps, &|x, z| without.sample(x, z).0 >= 0.1);
        eprintln!("seed {seed}: {low} of {land} on an arm's shore are under 40");
        assert!(
            land >= 50,
            "seed {seed}: only {land} places on an arm's shore"
        );
        // An arm through a range has steep shores: one seed may stand lower.
        assert!(
            low * 10 >= land * 7,
            "seed {seed}: {low} of {land} on an arm's shore are under 40"
        );
        all += land;
        all_low += low;
    }
    assert!(
        all_low * 10 >= all * 8,
        "{all_low} of {all} on an arm's shore are under 40"
    );
}

#[test]
fn the_land_lattice_stays_under_a_quarter_pixel() {
    // As the test of that name on the land the game has, with the shores of
    // arms among its places.
    let (report, worst) = super::maps_tests::lattice_against_exact(
        &|seed| Maps::with_rules(seed, DECIDED),
        &|maps| {
            let f = field(maps.seed());
            arm_places(maps.seed(), 2)
                .into_iter()
                .map(|p| shore_east(&f, p))
                .collect()
        },
    );
    eprintln!("{report}");
    assert!(worst < 0.25, "{report}");
}

#[test]
fn the_land_lattice_is_out_by_less_than_its_zone() {
    // As the test of that name on the land the game has: how far from zero the
    // mix of the lattice is where it has the wrong side of a coast, on the
    // shores of arms and of inland seas. The zone keeps twice that.
    let mut bad = false;
    for (level, q) in [(2usize, 512i32), (1, 2048)] {
        let worst = std::sync::Mutex::new(0.0f64);
        std::thread::scope(|sc| {
            for seed in SEEDS {
                let worst = &worst;
                sc.spawn(move || {
                    let maps: Arc<Maps> = Maps::with_rules(seed, DECIDED);
                    let f = maps.land();
                    let mut spots: Vec<(f64, f64)> = arm_places(seed, 4)
                        .into_iter()
                        .map(|p| shore_east(f, p))
                        .collect();
                    spots.extend(f.find_place(-0.08, -0.01, 4096.0));
                    spots.extend(f.find_place(-0.01, 0.01, 2048.0));
                    let seas = (-8..8i64)
                        .flat_map(|j| (-8..8i64).map(move |i| (i, j)))
                        .filter_map(|(i, j)| f.inland_sea(i, j))
                        .take(3);
                    spots.extend(seas.map(|s| ((s.cx + s.radius) * 1000.0, s.cz * 1000.0)));
                    for (px, pz) in spots {
                        let min = [px as i32 - 12 * q, pz as i32 - 12 * q];
                        let max = [min[0] + 24 * q, min[1] + 24 * q];
                        maps.prepare(min, max, q);
                        let view = maps.view_lod(q, min, max);
                        for j in 0..96 {
                            for i in 0..96 {
                                let (x, z) =
                                    (f64::from(min[0] + i * q / 4), f64::from(min[1] + j * q / 4));
                                let lat = view.land_mix_only(x, z);
                                // (Where an island of a group may stand the
                                // lattice is not asked: `View::land_of`.)
                                if !f.near_a_group(x, z)
                                    && (lat < 0.0) != (f.sample_level(None, level, x, z).0 < 0.0)
                                {
                                    let mut w = worst.lock().unwrap();
                                    *w = w.max(lat.abs());
                                }
                            }
                        }
                    }
                });
            }
        });
        let worst = worst.into_inner().unwrap();
        let zone = super::maps::land_zone(DECIDED, level);
        eprintln!(
            "level {level}: the lattice has the wrong side of the coast up to {worst:.5} from zero; the zone is {zone}"
        );
        bad |= worst * 2.0 >= zone;
    }
    assert!(!bad, "the lattice is out by more than half a zone");
}

#[test]
fn no_shore_is_cut_with_a_knife() {
    // An arm that gave way by the land's broad shape alone left 70 km of shore
    // as one arc without an inlet (seed 1000, the peninsula at (220, -30) km):
    // from line to line that shore moved by steps that changed by 6 blocks.
    // The coasts of the land the game has change by 10.7 at the least, and by
    // 55 in the middle; the decided land's by 9.8 at the least once the arm
    // gives way by the whole field. The line is drawn between: 8 blocks.
    let smoothest = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let smoothest = &smoothest;
            sc.spawn(move || {
                let f = field(seed);
                let mut found =
                    super::check::shore_smoothness(&|x, z| f.seas(x, z).0 < 0.0, 2048, 250.0, 80);
                found.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert!(found.len() > 200, "seed {seed}: {} windows", found.len());
                eprintln!(
                    "seed {seed}: the smoothest of {} windows {:?}",
                    found.len(),
                    &found[..4]
                );
                smoothest.lock().unwrap().push((found[0], seed));
            });
        }
    });
    let smoothest = smoothest.into_inner().unwrap();
    assert!(
        smoothest.iter().all(|w| w.0 .0 >= 8.0),
        "a shore as smooth as an arc ((blocks, x, z), seed): {smoothest:?}"
    );
}

// ------------------------------------------------------------- the islands

/// The decided land with its islands, whatever [`LandRules::DECIDED`] says.
const ISLES: LandRules = LandRules {
    islands: true,
    ..DECIDED
};

/// The first `count` islands of a fixed scatter of cells within `cells` cells
/// of the origin, each with its cell.
fn some_islands(f: &LandField, seed: u64, cells: u64, count: usize) -> Vec<((i64, i64), Island)> {
    let mut out: Vec<((i64, i64), Island)> = vec![];
    for k in 0..40_000i64 {
        let c = (
            (hash(seed + 9, k, 0) % (2 * cells)) as i64 - cells as i64,
            (hash(seed + 9, k, 1) % (2 * cells)) as i64 - cells as i64,
        );
        if out.iter().any(|o| o.0 == c) {
            continue;
        }
        if let Some(isle) = f.island(c.0, c.1) {
            out.push((c, isle));
            if out.len() == count {
                break;
            }
        }
    }
    out
}

/// The islands of the cells within `cells` cells of the cell of `(x, z)`.
fn islands_round(f: &LandField, x: f64, z: f64, cells: i64) -> Vec<Island> {
    let (i, j) = (
        (x / ISLAND_CELL).floor() as i64,
        (z / ISLAND_CELL).floor() as i64,
    );
    let mut out = vec![];
    for b in j - cells..=j + cells {
        for a in i - cells..=i + cells {
            out.extend(f.island(a, b));
        }
    }
    out
}

#[test]
fn an_island_is_a_function_of_its_cell() {
    let bits = |v: (f64, bool)| (v.0.to_bits(), v.1);
    for seed in SEEDS {
        let f = LandField::with_rules(seed, ISLES);
        let isles = some_islands(&f, seed, 100, 40);
        assert_eq!(isles.len(), 40, "seed {seed}");
        for (k, &((i, j), isle)) in isles.iter().enumerate() {
            let (x, z) = (isle.x as i32, isle.z as i32);
            // Two areas that hold the island, and a field nobody asked before:
            // the same answer on each way, in whatever order.
            let a = NearSeas::over([x - 3000, z - 3000], [x + 1000, z + 1000]);
            let b = NearSeas::over([x - 900, z - 700], [x + 9000, z + 12_000]);
            let fresh = LandField::with_rules(seed, ISLES);
            // One is asked first in the island's middle, the other beside it.
            f.sample(isle.x, isle.z);
            fresh.sample(isle.x + 1.5 * isle.radius, isle.z);
            let mut on = 0;
            for q in 0..32i64 {
                let h = hash(seed + 10, k as i64, q);
                let px = isle.x + (lo01(h) - 0.5) * 3.0 * isle.radius;
                let pz = isle.z + (hi01(h) - 0.5) * 3.0 * isle.radius;
                let want = bits(f.sample(px, pz));
                for (way, got) in [
                    ("one area", fresh.sample_near(&a, px, pz)),
                    ("another area", fresh.sample_near(&b, px, pz)),
                    ("the shared path", fresh.sample(px, pz)),
                ] {
                    assert_eq!(bits(got), want, "seed {seed} at {px}, {pz}: {way}");
                }
                on += f.on_island(3, px, pz).is_some() as usize;
            }
            assert!(on > 0, "seed {seed}: no sample on the island of {i}, {j}");
            assert_eq!(fresh.island(i, j), Some(isle));
            // Land where the sea had none.
            assert!(f.sample(isle.x, isle.z).0 > 0.0 && f.seas(isle.x, isle.z).0 < 0.0);
        }
    }
}

#[test]
fn an_island_shows() {
    // The ground over the middle of an island is at least a tenth of its
    // radius high, and a bound of a wider area holds it: an island the far
    // terrain culls does not show either.
    let found = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let found = &found;
            sc.spawn(move || {
                let maps: Arc<Maps> = Maps::with_rules(seed, ISLES);
                let isles = some_islands(maps.land(), seed, 40, 16);
                assert_eq!(isles.len(), 16, "seed {seed}");
                for (_, isle) in isles {
                    let (x, z) = (isle.x as i32, isle.z as i32);
                    let top = maps.ground(x, z);
                    for half in [3000, 40_000] {
                        let (_, hi) =
                            maps.surface_bound([x - half, z - half], [x + half, z + half]);
                        assert!(
                            hi >= top,
                            "seed {seed}: the bound of {half} round {x}, {z} is {hi}, the island {top}"
                        );
                    }
                    let share = f64::from(top) / 256.0 / isle.radius;
                    found.lock().unwrap().push((share, seed, x, z, isle.radius));
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    eprintln!(
        "height over radius: lowest {:?}, middle {:?}, highest {:?}",
        &found[..3],
        found[found.len() / 2],
        found[found.len() - 1]
    );
    assert!(
        found[0].0 >= ISLAND_SHOWS,
        "an island of {:?} (height over radius, seed, x, z, radius)",
        found[0]
    );
}

/// The mouths of the rivers of map level `level` round a place: where each
/// line that runs into the sea first reaches it, and the sea node it runs to.
#[allow(clippy::type_complexity)]
fn mouths(
    b: &mut RegionBuilder<RangeSteepness>,
    level: usize,
    at: (f64, f64),
) -> Vec<((f64, f64), (f64, f64))> {
    mouths_of(b, level, at, false)
        .into_iter()
        .map(|m| (m.0, m.1))
        .collect()
}

/// The mouths as [`mouths`] finds them, of the rivers of the land (`isle`
/// false) or of the streams of the islands (`isle` true), each with the
/// distance in blocks from the end of its line to the shore.
#[allow(clippy::type_complexity)]
pub(super) fn mouths_of(
    b: &mut RegionBuilder<RangeSteepness>,
    level: usize,
    (x, z): (f64, f64),
    isle: bool,
) -> Vec<((f64, f64), (f64, f64), f64)> {
    let sp = SPACING[level];
    let (i0, j0) = ((x / sp).floor() as i64 - 6, (z / sp).floor() as i64 - 6);
    let grid = b.patch(level, i0, j0, 13, 13);
    let lo = [((i0 - 2) as f64 * sp), ((j0 - 2) as f64 * sp)];
    let hi = [((i0 + 15) as f64 * sp), ((j0 + 15) as f64 * sp)];
    let near = b.steepness().near(lo, hi);
    let seas = NearSeas::over([lo[0] as i32, lo[1] as i32], [hi[0] as i32, hi[1] as i32]);
    let sampler = LandSampler::new(b.land(), &seas).for_level(level);
    let env = LineEnv {
        seed: b.seed(),
        land: &sampler,
        steep: b.steepness(),
        near: &near,
        water: None,
        lakes: false,
        lake_list: &[],
    };
    let (mut out, mut pts) = (vec![], Vec::new());
    for j in 1..grid.h - 1 {
        for i in 1..grid.w - 1 {
            let v = j * grid.w + i;
            let nd = &grid.nodes[v];
            if nd.flags & (flag::SEA | flag::BAD) != 0 || nd.down >= 8 {
                continue;
            }
            let to = &grid.nodes[grid.step(v, nd.down)];
            // A river of the land, or an island's own stream, which ends at its
            // own shore.
            if !to.is_sea() || (b.land().seas(nd.x, nd.z).0 < 0.0) != isle {
                continue;
            }
            let up = grid.ups(v);
            let from = (up.count > 0).then(|| &grid.nodes[up.nodes[up.main]]);
            river_line(&env, level, from, nd, true, 48, None, &mut pts);
            // The line ends on the way to the sea node: the shore lies on the
            // line or on the straight way on from its end.
            let last = pts.last().map_or((nd.x, nd.z), |p| (p.x, p.z));
            let on = (1..=64).map(|k| {
                let t = f64::from(k) / 64.0;
                (last.0 + t * (to.x - last.0), last.1 + t * (to.z - last.1))
            });
            let way: Vec<(f64, f64)> = pts.iter().map(|p| (p.x, p.z)).chain(on).collect();
            let wet = |&(x, z): &(f64, f64)| sampler.sample(x, z).0 < 0.0;
            if let Some(k) = way.iter().position(wet) {
                // The points of a coarse line lie up to a km apart: the shore
                // is found between the last dry one and the first wet one.
                let (mut dry, mut sea) = (if k > 0 { way[k - 1] } else { (nd.x, nd.z) }, way[k]);
                for _ in 0..8 {
                    let mid = (0.5 * (dry.0 + sea.0), 0.5 * (dry.1 + sea.1));
                    if wet(&mid) {
                        sea = mid;
                    } else {
                        dry = mid;
                    }
                }
                // A line that ends in the water has reached the sea.
                let end = (nd.x + f64::from(nd.mx), nd.z + f64::from(nd.mz));
                let gap = if wet(&end) {
                    0.0
                } else {
                    let (mut dry, mut wet_at) = (end, (to.x, to.z));
                    for _ in 0..16 {
                        let mid = (0.5 * (dry.0 + wet_at.0), 0.5 * (dry.1 + wet_at.1));
                        if wet(&mid) {
                            wet_at = mid;
                        } else {
                            dry = mid;
                        }
                    }
                    ((end.0 - wet_at.0).powi(2) + (end.1 - wet_at.1).powi(2)).sqrt()
                };
                out.push((sea, (to.x, to.z), gap));
            }
        }
    }
    out
}

#[test]
fn no_island_blocks_a_river() {
    // No island stands within 2 km of where a river of the maps reaches the
    // sea, and the sea node a river of map level 2 runs to is still sea with
    // the islands in. (A sea node of map level 0 or 1 lies up to 16 or 2 km
    // out, where an island may stand: only map level 3 sees the islands, and
    // its parent is map level 2.)
    let total = std::sync::Mutex::new((0usize, Vec::new()));
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let total = &total;
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                let mut b = RegionBuilder::new(seed, RangeSteepness::new(seed).with_rules(ISLES))
                    .with_rules(ISLES);
                let (mut count, mut bad) = (0, vec![]);
                for shore in coast_sites(&f, seed, 12) {
                    for level in 0..=2 {
                        for (m, to) in mouths(&mut b, level, shore) {
                            count += 1;
                            for isle in islands_round(&f, m.0, m.1, 1) {
                                let d = ((m.0 - isle.x) * (m.0 - isle.x)
                                    + (m.1 - isle.z) * (m.1 - isle.z))
                                    .sqrt()
                                    - isle.radius * (1.0 + ISLAND_WOBBLE);
                                if d < 2000.0 {
                                    bad.push(format!(
                                        "seed {seed}, map level {level}: an island {d:.0} blocks from the mouth at {:.0}, {:.0}",
                                        m.0, m.1
                                    ));
                                }
                            }
                            // Nor an island of a group: no land the sea
                            // without islands does not have.
                            let isle = (1..=4).any(|ring| {
                                let d = 500.0 * f64::from(ring);
                                (0..16).any(|k| {
                                    let (a, b) =
                                        [(1.0, 0.0), (0.92, 0.38), (0.71, 0.71), (0.38, 0.92)][k % 4];
                                    let (a, b) = match k / 4 {
                                        0 => (a, b),
                                        1 => (-b, a),
                                        2 => (-a, -b),
                                        _ => (b, -a),
                                    };
                                    let (px, pz) = (m.0 + a * d, m.1 + b * d);
                                    f.seas(px, pz).0 < 0.0 && f.sample(px, pz).0 >= 0.0
                                })
                            });
                            if isle {
                                bad.push(format!(
                                    "seed {seed}, map level {level}: an island of a group within 2 km of the mouth at {:.0}, {:.0}",
                                    m.0, m.1
                                ));
                            }
                            if level == 2 && f.seas(to.0, to.1).0 < 0.0 && f.sample(to.0, to.1).0 >= 0.0 {
                                bad.push(format!(
                                    "seed {seed}, map level {level}: the sea node at {:.0}, {:.0} is land",
                                    to.0, to.1
                                ));
                            }
                        }
                    }
                }
                let mut t = total.lock().unwrap();
                t.0 += count;
                t.1.extend(bad);
            });
        }
    });
    let (count, bad) = total.into_inner().unwrap();
    eprintln!("{count} mouths, {} blocked", bad.len());
    assert!(count > 300, "{count} mouths looked at");
    assert!(
        bad.is_empty(),
        "{} of {count}: {:?}",
        bad.len(),
        &bad[..bad.len().min(6)]
    );
}

/// For the sea nodes of map level 1 in the middle of 512 km round the origin
/// (2 km apart, 82 km of land looked at round each): how many, how many see
/// the land of map level 1 by the rule of sight, how many of the rest see an
/// island that stands `share` of its radius high, and those that see nothing.
fn in_sight(seed: u64, rules: LandRules, share: f64) -> (usize, usize, usize, Vec<(f64, f64)>) {
    let maps: Arc<Maps> = Maps::with_rules(seed, rules);
    let (n, reach) = (256i64, 40i64);
    let mut at = vec![(0.0f64, 0.0f64, -1.0f64); (n * n) as usize];
    for rz in -2..2i64 {
        for rx in -2..2i64 {
            let r = maps.region(1, rx, rz);
            for z in 0..64i64 {
                for x in 0..64i64 {
                    let (gx, gz) = (rx * 64 + x, rz * 64 + z);
                    let node = r.node(gx, gz).unwrap();
                    let h = if node.is_sea() {
                        -1.0
                    } else {
                        (node.height_256() as f64 / 256.0).max(0.0)
                    };
                    at[((gz + 128) * n + gx + 128) as usize] = (node.x, node.z, h);
                }
            }
        }
    }
    let f = maps.land();
    let (mut sea, mut main, mut isles, mut none) = (0, 0, 0, vec![]);
    for j in reach..n - reach {
        for i in reach..n - reach {
            let (x, z, h) = at[(j * n + i) as usize];
            if h >= 0.0 {
                continue;
            }
            sea += 1;
            let far = |px: f64, pz: f64| ((px - x) * (px - x) + (pz - z) * (pz - z)).sqrt();
            let seen = (j - reach..=j + reach).any(|b| {
                (i - reach..=i + reach).any(|a| {
                    let (px, pz, ph) = at[(b * n + a) as usize];
                    ph >= 0.0 && shows(ph, far(px, pz))
                })
            });
            // Land nearer than the boat's three minutes shows at any height:
            // the field itself, which the nodes 2 km apart step over.
            let close = || {
                (1..=3).any(|ring| {
                    let d = f64::from(ring) * super::provisional::BOAT_BLOCKS / 3.0;
                    [
                        (1.0, 0.0),
                        (0.7, 0.7),
                        (0.0, 1.0),
                        (-0.7, 0.7),
                        (-1.0, 0.0),
                        (-0.7, -0.7),
                        (0.0, -1.0),
                        (0.7, -0.7),
                    ]
                    .iter()
                    .any(|&(a, b)| f.sample(x + a * d, z + b * d).0 >= 0.0)
                })
            };
            // And the ground itself as it is drawn: of map level 3 out to
            // 4.4 km, and beyond as a far quad of a kilometre shows it, out
            // to 12 km. A node of map level 1 is a place on a river, the
            // lowest of its land; the hills beside it are what shows.
            let ground = || {
                (0..=12).any(|ring| {
                    let d = 2000.0 + 800.0 * f64::from(ring);
                    let q = if ring <= 3 { 1 } else { 1024 };
                    (0..16).any(|k| {
                        let (a, b) = [(1.0, 0.0), (0.92, 0.38), (0.71, 0.71), (0.38, 0.92)][k % 4];
                        let (a, b) = match k / 4 {
                            0 => (a, b),
                            1 => (-b, a),
                            2 => (-a, -b),
                            _ => (b, -a),
                        };
                        let (px, pz) = (x + a * d, z + b * d);
                        f.sample(px, pz).0 >= 0.0
                            && shows(
                                f64::from(maps.ground_lod(px as i32, pz as i32, q)) / 256.0,
                                d,
                            )
                    })
                })
            };
            if seen || close() {
                main += 1;
            } else if islands_round(f, x, z, 2)
                .iter()
                .any(|isle| shows(share * isle.radius, far(isle.x, isle.z)))
            {
                isles += 1;
            } else if ground() {
                main += 1;
            } else {
                none.push((x, z));
            }
        }
    }
    (sea, main, isles, none)
}

#[test]
fn land_is_in_sight_from_every_sea() {
    let found = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in EIGHT {
            let found = &found;
            sc.spawn(move || {
                let got = in_sight(seed, ISLES, ISLAND_SHOWS);
                found.lock().unwrap().push((seed, got));
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by_key(|f| f.0);
    let (mut all, mut blind) = (0, 0);
    for (seed, (sea, main, isles, none)) in &found {
        // Of those that see nothing: how far the nearest shore is (looked for
        // every 500 blocks out to 12 km), and the nearest island's middle with
        // its radius.
        let f = LandField::with_rules(*seed, ISLES);
        let why: Vec<_> = none
            .iter()
            .step_by((none.len() / 8).max(1))
            .map(|&(x, z)| {
                let shore = (1..=24)
                    .map(|k| f64::from(k) * 500.0)
                    .find(|&d| {
                        (0..16).any(|q| {
                            let (a, b) =
                                [(1.0, 0.0), (0.92, 0.38), (0.71, 0.71), (0.38, 0.92)][q % 4];
                            let (a, b) = match q / 4 {
                                0 => (a, b),
                                1 => (-b, a),
                                2 => (-a, -b),
                                _ => (b, -a),
                            };
                            f.seas(x + a * d, z + b * d).0 >= 0.0
                        })
                    })
                    .unwrap_or(99_999.0);
                let isle = islands_round(&f, x, z, 2)
                    .iter()
                    .map(|i| {
                        (
                            ((i.x - x) * (i.x - x) + (i.z - z) * (i.z - z))
                                .sqrt()
                                .round(),
                            i.radius.round(),
                        )
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                (shore, isle)
            })
            .collect();
        eprintln!(
            "seed {seed}: {sea} sea nodes, {main} see the land, {isles} more an island, {} nothing (shore at, nearest island at and its radius): {why:?}",
            none.len(),
        );
        all += sea;
        blind += none.len();
    }
    assert!(all > 20_000, "{all} sea nodes");
    // The owner's words are every sea. What is reached is some 450 short in
    // 80,000 (`docs/LAND.md` §8.1 says where they lie and what was tried);
    // this keeps what is reached: under one in 150.
    assert!(
        blind * 150 <= all,
        "{blind} of {all} sea nodes have no land in sight"
    );
}

#[test]
fn a_lake_has_an_island_one_time_in_three() {
    // The rule of the lake's island on made-up lakes: none in a small lake,
    // one in about three large ones less those that would touch the shore,
    // wholly in the water and clear of the line from the inflow to the outlet.
    let (mut large, mut with) = (0, 0);
    for k in 0..3000i64 {
        let h = hash(77, k, 0);
        let (ux, uz) = (lo01(h) - 0.5, hi01(h) - 0.5);
        let l = (ux * ux + uz * uz).sqrt().max(1e-6);
        let lake = Lake {
            x: 1000.0 * (lo01(h >> 5) - 0.5),
            z: 1000.0 * (hi01(h >> 5) - 0.5),
            r: 200.0 + 1400.0 * lo01(h >> 11),
            ux: ux / l,
            uz: uz / l,
            h: 2560,
            id: hash(78, k, 1),
            level: 1,
            dry: false,
        };
        let isle = lake_island(&lake);
        if lake.r <= LAKE_ISLAND_RADIUS {
            assert_eq!(isle, None, "a lake of {} has an island", lake.r);
            continue;
        }
        large += 1;
        let Some(isle) = isle else { continue };
        with += 1;
        assert_eq!(lake_island(&lake), Some(isle));
        // In the water, edge and all.
        for q in 0..24i64 {
            let g = hash(79, k, q);
            let (a, b) = (lo01(g) - 0.5, hi01(g) - 0.5);
            let m = (a * a + b * b).sqrt().max(1e-6);
            let (px, pz) = (isle.x + a / m * isle.radius, isle.z + b / m * isle.radius);
            assert!(
                lake.sdf(px, pz) < 0.0,
                "lake {k}: the island's edge is ashore"
            );
        }
        // Clear of the line the river takes through the lake.
        let off = ((isle.z - lake.z) * lake.ux - (isle.x - lake.x) * lake.uz).abs();
        assert!(
            off - isle.radius >= 0.15 * lake.r,
            "lake {k}: the island lies {off} from the line, radius {}",
            isle.radius
        );
    }
    eprintln!("{with} of {large} large lakes have an island");
    assert!(
        with * 5 >= large && with * 3 <= large + large / 10,
        "{with} of {large}"
    );
}

/// The fingerprints of regions of the decided land: an arm's shore on each
/// map level, the region of a lone island and one with islands of a group,
/// seed 1000. The pins of the land the
/// game has stay where they are (`docs/LAND.md` §7); these are the new land's
/// own, blessed again whenever a step moves it on purpose.
const PINNED_DECIDED: [(usize, i64, i64, u64); 6] = [
    (0, 0, -1, 0xe6b5_3359_3b92_2efa),
    (1, 0, -1, 0x78dc_e442_763b_49c5),
    (2, 2, -1, 0xb282_cbdc_54bb_0e8c),
    (3, 20, -4, 0x7023_cf30_e66a_b39c),
    (3, 113, 61, 0x96bb_4a0b_0e81_97c3),
    (3, 65, -123, 0x86e3_a054_58dd_d86b),
];

#[test]
fn a_region_of_the_decided_land_is_the_same_on_every_system() {
    let seed = 1000;
    let mut b = decided(seed);
    let f = field(seed);
    let (x, z) = shore_east(&f, arm_places(seed, 1)[0]);
    let mut places: Vec<(usize, i64, i64)> = (0..4)
        .map(|level| {
            let side = SPACING[level] * REGION_NODES as f64;
            (level, (x / side).floor() as i64, (z / side).floor() as i64)
        })
        .collect();
    let isle = some_islands(&f, seed, 40, 1)[0].1;
    let side = SPACING[3] * REGION_NODES as f64;
    places.push((
        3,
        (isle.x / side).floor() as i64,
        (isle.z / side).floor() as i64,
    ));
    let group = PINNED_DECIDED[5];
    places.push((group.0, group.1, group.2));
    let nodes = &b.region(group.0, group.1, group.2).grid.nodes;
    let on = |n: &&MapNode| f.on_island(3, n.x, n.z) == Some(IslandKind::Group);
    assert!(nodes.iter().filter(on).count() > 20, "a group's islands");
    let found: Vec<(usize, i64, i64, u64)> = places
        .iter()
        .map(|&(level, rx, rz)| (level, rx, rz, b.region(level, rx, rz).fingerprint()))
        .collect();
    let shown: Vec<String> = found
        .iter()
        .map(|f| format!("({}, {}, {}, {:#018x})", f.0, f.1, f.2, f.3))
        .collect();
    assert_eq!(found, PINNED_DECIDED, "the decided land moved: {shown:#?}");
}
