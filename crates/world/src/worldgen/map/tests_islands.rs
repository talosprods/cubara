//! The islands of the decided land: the shelf off their beaches, their
//! streams, their size, and what asking for them costs (#614).

use super::hashing::{hash, hi01};
use super::land::{IslandKind, ISLAND_LEVEL};
use super::maps::Maps;
use super::tests_land::mouths_of;
use super::*;

const ISLES: LandRules = LandRules {
    islands: true,
    ..LandRules::DECIDED
};

/// Blocks of sea floor in one unit of the field.
const PER_FIELD: f64 = 130.0 * 1000.0 * 0.04;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Coast {
    Mainland,
    Lone,
    Group,
}

/// Beaches facing east, each a land place and the sea one step east of it,
/// found along rows of `half` blocks round the origin, by kind of coast.
fn beaches(f: &LandField, half: f64, rows: u64, seed: u64) -> Vec<(Coast, (f64, f64))> {
    let mut out = vec![];
    for r in 0..rows {
        let z = -half + (hi01(hash(seed, r as i64, 7)) * 2.0 * half).floor();
        let mut x = -half;
        let mut prev = f.sample(x, z).0 >= 0.0;
        while x < half {
            x += 29.0;
            let land = f.sample(x, z).0 >= 0.0;
            if prev && !land {
                // The shore between the last dry place and the first wet one.
                let (mut dry, mut wet) = (x - 29.0, x);
                for _ in 0..12 {
                    let mid = 0.5 * (dry + wet);
                    if f.sample(mid, z).0 >= 0.0 {
                        dry = mid;
                    } else {
                        wet = mid;
                    }
                }
                let kind = if f.seas(dry, z).0 >= 0.0 {
                    Coast::Mainland
                } else {
                    match f.on_island(ISLAND_LEVEL, dry - 0.5, z) {
                        Some(IslandKind::Lone) => Coast::Lone,
                        _ => Coast::Group,
                    }
                };
                // The sea must go on for 16 blocks, or the beach is a spit.
                if (1..=16).all(|d| f.sample(wet + f64::from(d), z).0 < 0.0) {
                    out.push((kind, (wet, z)));
                }
            }
            prev = land;
        }
    }
    out
}

/// The east beaches of lone islands: from the middle of each island of the
/// cells round the origin, east to the first wet place.
fn lone_beaches(f: &LandField, cells: i64, count: usize) -> Vec<(Coast, (f64, f64))> {
    let mut out = vec![];
    for j in -cells..cells {
        for i in -cells..cells {
            let Some(isle) = f.island(i, j) else { continue };
            let mut x = isle.x;
            while f.sample(x, isle.z).0 >= 0.0 && x < isle.x + 4.0 * isle.radius {
                x += 1.0;
            }
            if f.sample(x, isle.z).0 < 0.0
                && (1..=16).all(|d| f.sample(x + f64::from(d), isle.z).0 < 0.0)
            {
                out.push((Coast::Lone, (x, isle.z)));
            }
            if out.len() >= count {
                return out;
            }
        }
    }
    out
}

/// The east beaches of the islands of groups: a grid of places looked at for
/// one on such an island, and from it east to the first wet place.
pub(super) fn group_beaches(f: &LandField, half: f64, count: usize) -> Vec<(Coast, (f64, f64))> {
    let mut out: Vec<(Coast, (f64, f64))> = vec![];
    let mut z = -half;
    while z < half {
        let mut x = -half;
        while x < half {
            if f.on_island(ISLAND_LEVEL, x, z) == Some(IslandKind::Group)
                && out
                    .last()
                    .is_none_or(|l| (l.1 .0 - x).abs() + (l.1 .1 - z).abs() > 1500.0)
            {
                let mut e = x;
                while f.sample(e, z).0 >= 0.0 && e < x + 3000.0 {
                    e += 1.0;
                }
                if f.sample(e, z).0 < 0.0 && (1..=16).all(|d| f.sample(e + f64::from(d), z).0 < 0.0)
                {
                    out.push((Coast::Group, (e, z)));
                }
            }
            x += 200.0;
        }
        if out.len() >= count {
            break;
        }
        z += 200.0;
    }
    out
}

fn depth(f: &LandField, x: f64, z: f64) -> f64 {
    -f.sample(x, z).0 * PER_FIELD
}

#[test]
fn the_sea_off_every_kind_of_beach_is_a_shelf() {
    // Four, eight and sixteen blocks off a beach the floor lies as on a
    // mainland coast, where the median is under a block at four: a swimmer
    // walks down. Before, a group island's beach fell 75 to 98 blocks at four.
    let found = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let found = &found;
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                let mut all = beaches(&f, 20_000.0, 400, seed);
                all.extend(lone_beaches(&f, 12, 20));
                all.extend(group_beaches(&f, 80_000.0, 25));
                for (kind, (x, z)) in all {
                    let d = [4.0, 8.0, 16.0].map(|d| depth(&f, x + d - 1.0, z));
                    found.lock().unwrap().push((kind, seed, x, z, d));
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    for kind in [Coast::Mainland, Coast::Lone, Coast::Group] {
        let mut mine: Vec<_> = found.iter().filter(|b| b.0 == kind).collect();
        mine.sort_by(|a, b| a.4[0].total_cmp(&b.4[0]));
        eprintln!(
            "{kind:?}: {} beaches; at 4 blocks median {:.2}, worst {:?}",
            mine.len(),
            mine.get(mine.len() / 2).map_or(0.0, |b| b.4[0]),
            mine.last()
        );
        assert!(mine.len() >= 15, "{kind:?}: only {} beaches", mine.len());
        let col = |k: usize| {
            let mut v: Vec<f64> = mine.iter().map(|b| b.4[k]).collect();
            v.sort_by(|a, b| a.total_cmp(b));
            (v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1])
        };
        let (c4, c8, c16) = (col(0), col(1), col(2));
        eprintln!("{kind:?}: (median, p90, max) at 4 {c4:?}, 8 {c8:?}, 16 {c16:?}");
        // A lone island's shelf is the steepest of the coasts that were
        // right: 55 at the worst, at four blocks. A fall of 95 is not a shelf.
        assert!(
            c4.0 < 20.0,
            "{kind:?}: median {:.1} blocks down at 4 off",
            c4.0
        );
        assert!(
            c4.2 < 60.0 && c8.2 < 125.0 && c16.2 < 260.0,
            "{kind:?}: the deepest at 4, 8 and 16 off: {:.0}, {:.0}, {:.0}",
            c4.2,
            c8.2,
            c16.2
        );
    }
}

#[test]
fn every_stream_of_an_island_ends_in_the_sea() {
    // The end of an island's stream lies on the shore, on every map level that
    // sees islands: before, the shore was put on a straight line between two
    // field values, and the field jumps at an island's outline, so the lines
    // ended 12 blocks inland at the median, and 36 at the worst, on level 3.
    let found = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let found = &found;
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                let mut places: Vec<(f64, f64)> = group_beaches(&f, 80_000.0, 12)
                    .into_iter()
                    .map(|b| b.1)
                    .collect();
                places.extend(lone_beaches(&f, 12, 6).into_iter().map(|b| b.1));
                let mut b = RegionBuilder::new(seed, RangeSteepness::new(seed).with_rules(ISLES))
                    .with_rules(ISLES);
                for level in [2usize, 3] {
                    for &p in &places {
                        for m in mouths_of(&mut b, level, p, true) {
                            found.lock().unwrap().push((level, seed, m.0, m.2));
                        }
                    }
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    for level in [2usize, 3] {
        let mut gaps: Vec<f64> = found.iter().filter(|m| m.0 == level).map(|m| m.3).collect();
        gaps.sort_by(|a, b| a.total_cmp(b));
        eprintln!(
            "map level {level}: {} island streams, gap median {:.1}, worst {:.1}",
            gaps.len(),
            gaps.get(gaps.len() / 2).copied().unwrap_or(0.0),
            gaps.last().copied().unwrap_or(0.0)
        );
        let mut worst: Vec<_> = found.iter().filter(|m| m.0 == level).collect();
        worst.sort_by(|a, b| a.3.total_cmp(&b.3));
        eprintln!("worst: {:?}", &worst[worst.len().saturating_sub(5)..]);
        assert!(
            gaps.len() >= 10,
            "map level {level}: {} streams",
            gaps.len()
        );
        assert!(
            gaps.last().is_some_and(|g| *g <= 4.0),
            "map level {level}: a stream ends {:?} blocks from the sea",
            gaps.last()
        );
    }
}

/// The islands of groups in a square of `half` blocks round `(cx, cz)`, on a
/// grid of `step` blocks: for each, the cells it covers (4-connected) and the
/// highest value of the field on it.
fn group_islands_in(
    f: &LandField,
    (cx, cz): (f64, f64),
    half: f64,
    step: f64,
) -> Vec<(usize, f64, (f64, f64))> {
    let n = (2.0 * half / step) as usize;
    let at = |i: usize, j: usize| (cx - half + i as f64 * step, cz - half + j as f64 * step);
    let dry: Vec<Option<f64>> = (0..n * n)
        .map(|k| {
            let (x, z) = at(k % n, k / n);
            (f.on_island(ISLAND_LEVEL, x, z) == Some(IslandKind::Group)).then(|| f.sample(x, z).0)
        })
        .collect();
    let mut seen = vec![false; n * n];
    let mut out = vec![];
    for s in 0..n * n {
        if dry[s].is_none() || seen[s] {
            continue;
        }
        let (mut stack, mut cells, mut peak, mut top) = (vec![s], 0, 0.0f64, (0.0, 0.0));
        let mut rim = false;
        seen[s] = true;
        while let Some(k) = stack.pop() {
            cells += 1;
            if dry[k].unwrap_or(0.0) >= peak {
                peak = dry[k].unwrap_or(0.0);
                top = at(k % n, k / n);
            }
            let (i, j) = (k % n, k / n);
            rim |= i == 0 || j == 0 || i + 1 == n || j + 1 == n;
            for (a, b) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (u, v) = (i as i64 + a, j as i64 + b);
                if u < 0 || v < 0 || u >= n as i64 || v >= n as i64 {
                    continue;
                }
                let m = v as usize * n + u as usize;
                if dry[m].is_some() && !seen[m] {
                    seen[m] = true;
                    stack.push(m);
                }
            }
        }
        // An island the window cuts is not looked at.
        if !rim {
            out.push((cells, peak, top));
        }
    }
    out
}

#[test]
fn no_island_of_a_group_is_a_needle() {
    // An island has a least size: what is smaller is a shoal. Before, a few
    // blocks across stood on a spike some 90 blocks high. The least is 16
    // blocks across both ways.
    let all = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let all = &all;
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                for b in group_beaches(&f, 80_000.0, 12) {
                    let mut found = group_islands_in(&f, b.1, 1500.0, 6.0);
                    all.lock()
                        .unwrap()
                        .extend(found.drain(..).map(|i| (i.0, i.1, i.2, seed)));
                }
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    eprintln!(
        "{} islands; the lowest (cells, peak, place, seed): {:?}",
        all.len(),
        &all[..all.len().min(6)]
    );
    assert!(all.len() >= 30, "{} islands looked at", all.len());
    // The field on an island is its height: one a few millionths over the
    // water's edge is a pebble that the ground makes a spike (before, 1e-7 and
    // 6e-5 on these seeds).
    assert!(
        all[0].1 >= 1e-4,
        "an island whose highest field is {}: {:?}",
        all[0].1,
        all[0]
    );
}

/// What asking for an island costs, printed: a ground fit on an island, a
/// chunk column (16 by 16) at a group island's beach, and a region of map
/// level 3 with island in it. `cargo test --release -p cubara-world --lib
/// island_costs -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn island_costs() {
    use std::time::Instant;
    let seed = 2000;
    let maps: std::sync::Arc<Maps> = Maps::with_rules(seed, ISLES);
    let f = LandField::with_rules(seed, ISLES);
    let places: Vec<(f64, f64)> = group_beaches(&f, 80_000.0, 5)
        .into_iter()
        .map(|b| b.1)
        .collect();
    let (mut fit, mut fits, mut col, mut cols) = (0.0, 0, 0.0, 0);
    for &(x, z) in &places {
        let t = Instant::now();
        for k in 0..200 {
            let (a, b) = (
                x - 60.0 + f64::from(k % 20) * 3.0,
                z - 60.0 + f64::from(k / 20) * 3.0,
            );
            std::hint::black_box(maps.ground(a as i32, b as i32));
        }
        fit += t.elapsed().as_secs_f64() / 200.0;
        fits += 1;
        let t = Instant::now();
        for i in 0..16 {
            for j in 0..16 {
                std::hint::black_box(maps.ground(x as i32 - 32 + i, z as i32 - 8 + j));
            }
        }
        col += t.elapsed().as_secs_f64();
        cols += 1;
    }
    let r = REGION_NODES as f64 * SPACING[3];
    let mut b =
        RegionBuilder::new(seed, RangeSteepness::new(seed).with_rules(ISLES)).with_rules(ISLES);
    let t = Instant::now();
    for &(x, z) in &places {
        std::hint::black_box(b.region(3, (x / r).floor() as i64, (z / r).floor() as i64));
    }
    let reg = t.elapsed().as_secs_f64() / places.len() as f64;
    eprintln!(
        "COSTS ground fit {:.1} us, chunk column at a beach {:.2} ms, level-3 region with island {:.1} ms",
        fit / f64::from(fits) * 1e6,
        col / f64::from(cols) * 1e3,
        reg * 1e3
    );
}

#[test]
fn a_chunk_column_at_a_beach_decides_a_few_cells() {
    // Whether an island may stand for the land near it is decided once for a
    // world-aligned cell of 32 blocks and kept: a column of 16 by 16 blocks
    // at a beach touches at most four cells, each 128 reads of the field,
    // where it was 128 reads for each of the 256 places.
    let mut worst = 0;
    for seed in [1000u64, 2000, 3000] {
        for (_, (x, z)) in group_beaches(&LandField::with_rules(seed, ISLES), 80_000.0, 6) {
            let f = LandField::with_rules(seed, ISLES);
            for i in 0..16 {
                for j in 0..16 {
                    f.sample(x - 8.0 + f64::from(i), z - 8.0 + f64::from(j));
                }
            }
            worst = worst.max(f.cells_decided());
            assert!(
                f.cells_decided() >= 1,
                "seed {seed} at {x}, {z}: no cell decided"
            );
        }
    }
    eprintln!("a column decides at most {worst} cells");
    assert!((1..=4).contains(&worst), "{worst} cells decided");
}

#[test]
#[ignore = "a diagnosis"]
fn diag_two_windows() {
    for seed in [1000u64, 2000, 3000] {
        let mut b = super::tests_land::decided(seed);
        for (level, rx, rz) in super::tests_land::isle_sites(seed) {
            let a = b.region(level, rx, rz);
            let c = b.build(level, rx, rz, MARGIN[level] + 8);
            let bad = a
                .water
                .nodes
                .iter()
                .zip(c.water.nodes.iter())
                .filter(|(p, q)| p != q)
                .count();
            let node_bad = a.to_bytes() != c.to_bytes();
            eprintln!("DIAG seed {seed} level {level} region {rx} {rz}: {} water nodes differ of {}, nodes differ {node_bad}", bad, a.water.nodes.len());
        }
    }
}
