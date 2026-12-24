//! The land as the owner decided it (`docs/LAND.md`, issue #569): the tests of
//! its §8, on [`LandRules::DECIDED`]. The tests of the other files stay on the
//! land the game has and prove that nothing else moved.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; `docs/LAND.md` §8.1 lists what was injected and what caught it.

use std::sync::Arc;

use super::check::{downhill, sea_shape, sites, SeaShape};
use super::hashing::hash;
use super::land::{Field, LandRules, LandSampler, NearSeas};
use super::maps::Maps;
use super::node::{flag, NO_KEY};
use super::provisional::SEA_BIAS_DECIDED;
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
        if maps.land_field(x, z).0 >= 0.0 || !pick(x, z) {
            continue;
        }
        while maps.land_field(x, z).0 < 0.0 {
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
    assert!(long <= 16, "threads of sea: {found:?}");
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
            let dry = without.sample(x, z);
            in_arm += (want.0 < 0.0 && !want.1 && dry.0 > 0.0) as usize;
            inland += want.1 as usize;
            // An arm takes land away and gives none (an inland sea is not the
            // arms': with other land its rule finds other places).
            assert!(
                want.0 < 0.0 || dry.0 >= 0.0 || dry.1,
                "seed {seed} at {x}, {z}: {want:?} with arms, {dry:?} without"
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
                for (level, rx, rz) in arm_sites(seed, &mut b) {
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
    assert_eq!(compared.into_inner(), 3 * 21);
}

#[test]
fn the_same_nodes_from_two_windows_with_lakes() {
    std::thread::scope(|sc| {
        for seed in SEEDS {
            sc.spawn(move || {
                let mut b = decided(seed).with_lakes();
                for (level, rx, rz) in arm_sites(seed, &mut b) {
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
    std::thread::scope(|sc| {
        for seed in SEEDS {
            let land = &land;
            sc.spawn(move || {
                let mut b = decided(seed);
                for (level, rx, rz) in arm_sites(seed, &mut b) {
                    let r = REGION_NODES as i64;
                    let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
                    land.fetch_add(report.land, std::sync::atomic::Ordering::Relaxed);
                    assert_eq!(
                        report.uphill + report.stuck + report.looped,
                        0,
                        "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
                    );
                }
            });
        }
    });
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
    // And the inlets they do cross are few: under one line in a hundred.
    assert!(bad.len() * 100 <= lines, "{} of {lines}", bad.len());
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
