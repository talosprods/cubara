//! The islands of the decided land: the shelf off their beaches, their
//! streams, their size, and what asking for them costs (#614).

use super::hashing::{hash, hi01};
use super::land::{shelf, IslandKind, EXACT, ISLAND_LEVEL};
use super::provisional::{SHELF_END, SHELF_WIDE};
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

/// The beaches of the three kinds of coast on three seeds, each with its field.
fn every_kind_of_beach(look: impl Fn(&LandField, u64, Coast, (f64, f64)) + Sync) {
    let look = &look;
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                let mut all = beaches(&f, 20_000.0, 400, seed);
                all.extend(lone_beaches(&f, 12, 20));
                all.extend(group_beaches(&f, 80_000.0, 25));
                for (kind, at) in all {
                    look(&f, seed, kind, at);
                }
            });
        }
    });
}

#[test]
fn the_sea_off_every_kind_of_beach_is_a_shelf() {
    // Off an island's beach, a lone one's or one of a group, the floor goes
    // down as on a coast of the mainland, which is measured here beside them:
    // the middle one no steeper than nine in ten of the mainland's, and nine in
    // ten no steeper than its steepest. Before, a lone island's floor fell 7
    // blocks at four off in the middle and 27 at one in ten; a group's stood 5
    // blocks under the water's edge at once.
    const OFF: [f64; 3] = [4.0, 8.0, 16.0];
    let found = std::sync::Mutex::new(vec![]);
    every_kind_of_beach(|f, seed, kind, (x, z)| {
        let d = OFF.map(|d| depth(f, x + d - 1.0, z));
        found.lock().unwrap().push((kind, seed, x, z, d));
    });
    let found = found.into_inner().unwrap();
    // The median, one in ten and the deepest of a kind of coast.
    let of = |kind: Coast, k: usize| {
        let mut v: Vec<_> = found.iter().filter(|b| b.0 == kind).collect();
        assert!(v.len() >= 15, "{kind:?}: only {} beaches", v.len());
        v.sort_by(|a, b| a.4[k].total_cmp(&b.4[k]));
        let worst = v[v.len() - 1];
        eprintln!(
            "{kind:?}, {} beaches, {} blocks off: median {:.2}, p90 {:.2}, worst {:.2} (seed {}, {:.0}, {:.0})",
            v.len(),
            OFF[k],
            v[v.len() / 2].4[k],
            v[v.len() * 9 / 10].4[k],
            worst.4[k],
            worst.1,
            worst.2,
            worst.3
        );
        (v[v.len() / 2].4[k], v[v.len() * 9 / 10].4[k], worst.4[k])
    };
    let mut wrong = vec![];
    for (k, off) in OFF.into_iter().enumerate() {
        let coast = of(Coast::Mainland, k);
        for kind in [Coast::Lone, Coast::Group] {
            let isle = of(kind, k);
            // The worst of an island is a block for each block out at most.
            if isle.0 > coast.1 || isle.1 > coast.2 || isle.2 > off {
                wrong.push((kind, off, isle, coast));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "steeper than a coast of the mainland (kind, blocks off, its and the mainland's median, p90 and worst): {wrong:.2?}"
    );
}

#[test]
fn the_floor_off_an_island_goes_down_without_a_jump() {
    // From the beach out to the sea floor: where the floor falls most within a
    // block, the block is halved again and again, and a floor that only is
    // steep there falls less and less. A jump stays.
    let found = std::sync::Mutex::new(vec![]);
    every_kind_of_beach(|f, seed, kind, (x, z)| {
        if kind == Coast::Mainland {
            return;
        }
        // Out to where the floor is the sea's own.
        let at = |d: f64| depth(f, x + d, z).max(0.0);
        let (mut most, mut from) = (0.0f64, 0.0);
        for k in 0..SHELF_END as i32 {
            let fall = (at(f64::from(k + 1)) - at(f64::from(k))).abs();
            if fall > most {
                (most, from) = (fall, f64::from(k));
            }
        }
        let (mut a, mut b) = (from, from + 1.0);
        for _ in 0..14 {
            let mid = 0.5 * (a + b);
            if (at(mid) - at(a)).abs() > (at(b) - at(mid)).abs() {
                b = mid;
            } else {
                a = mid;
            }
        }
        // (Deep down the sea's field stops early and steps by itself, with or
        // without an island: that is not the shelf's.)
        let sea = |d: f64| f.seas(x + d, z).0 * PER_FIELD;
        let jump = (at(b) - at(a)).abs() - (sea(b) - sea(a)).abs();
        found
            .lock()
            .unwrap()
            .push((jump, most, from, kind, seed, x, z));
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut steep: Vec<f64> = found.iter().map(|f| f.1).collect();
    steep.sort_by(|a, b| a.total_cmp(b));
    eprintln!(
        "{} beaches; the steepest block of each: median {:.1}, worst {:.1}; the largest jumps {:.2?}",
        found.len(),
        steep[steep.len() / 2],
        steep[steep.len() - 1],
        &found[..4]
    );
    let jumps = found.iter().filter(|f| f.0 > 0.5).count();
    assert!(
        jumps == 0,
        "{jumps} of {} floors jump, the worst (jump, fall in its block, blocks off, coast, seed, x, z): {:.2?}",
        found.len(),
        found[0]
    );
}

/// The open sea's own floor steps where it is deeper than the field is read
/// exactly, so how deep it is down there must not show on the shelf.
#[test]
fn what_lies_deep_does_not_come_up_to_the_shelf() {
    let (deep, deeper) = (-EXACT - 0.01, -EXACT - 0.4);
    for off in 0..=(2.0 * SHELF_WIDE) as i32 {
        let off = f64::from(off);
        assert_eq!(shelf(deep, off), shelf(deeper, off), "{off} blocks off");
    }
    for c in [deep, deeper] {
        assert_eq!(shelf(c, 0.0), 0.0, "the shore is at the water");
        assert!(
            (shelf(c, SHELF_END) - c).abs() < 1e-12,
            "the sea's own floor"
        );
    }
}

#[test]
fn no_island_far_out_at_sea_steps() {
    // Far out the sea's field stops early and steps by itself, by hundreds of
    // blocks of depth. The islands of groups that stand there must not step
    // with it: neither their ground nor the shelf round them, which a walk
    // straight across each looks for. A cliff in the field stays a cliff however
    // short the step is made.
    let found = std::sync::Mutex::new(vec![]);
    let walked = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let (found, walked) = (&found, &walked);
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                let mut walks = 0;
                for k in 0..1_000_000i64 {
                    let at = |v: i64| (v - 500) as f64 * 400.0;
                    let (x, z) = (at(k % 1000), at(k / 1000));
                    if walks == 60 {
                        break;
                    }
                    if f.on_island(ISLAND_LEVEL, x, z) != Some(IslandKind::Group)
                        || f.seas(x, z).0 > -0.3
                    {
                        continue;
                    }
                    walks += 1;
                    let ground = |d: f64| f.sample(x + d, z).0;
                    let mut last = ground(-600.0);
                    for d in -300..300 {
                        let (from, to) = (f64::from(d) * 2.0, f64::from(d + 1) * 2.0);
                        let next = ground(to);
                        // On the island or down to 100 blocks of water.
                        if last.max(next) > -0.02 && (next - last).abs() * PER_FIELD > 5.0 {
                            let (mut a, mut b) = (from, to);
                            for _ in 0..14 {
                                let mid = 0.5 * (a + b);
                                if (ground(mid) - ground(a)).abs() > (ground(b) - ground(mid)).abs()
                                {
                                    b = mid;
                                } else {
                                    a = mid;
                                }
                            }
                            let step = (ground(b) - ground(a)).abs() * PER_FIELD;
                            found.lock().unwrap().push((step, seed, x + a, z));
                        }
                        last = next;
                    }
                }
                eprintln!("seed {seed}: {walks} walks across islands far out");
                walked.fetch_add(walks, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    let walked = walked.into_inner();
    assert!(walked >= 30, "only {walked} islands far out");
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let steps = found.iter().filter(|f| f.0 > 0.5).count();
    assert!(
        steps == 0,
        "{steps} steps, the largest (blocks, seed, x, z): {:.1?}",
        &found[..steps.min(4)]
    );
}

/// How wide an island is at its widest: twice the most that lies between a
/// place on it and the water in the nearest of sixteen directions, looked for
/// block by block. `at` is a place on it far from its shore, on a grid of
/// `step`; wider than 80 blocks is not told apart.
fn across(f: &LandField, at: (f64, f64), step: f64) -> f64 {
    const EIGHTH: [(f64, f64); 4] = [(1.0, 0.0), (0.92, 0.38), (0.71, 0.71), (0.38, 0.92)];
    let clear = |x: f64, z: f64| {
        let round = |d: f64| {
            EIGHTH.iter().all(|&(a, b)| {
                [(a, b), (-b, a), (-a, -b), (b, -a)]
                    .iter()
                    .all(|&(u, v)| f.sample(x + u * d, z + v * d).0 >= 0.0)
            })
        };
        (0..=40).take_while(|&d| round(f64::from(d))).count() as f64
    };
    let n = step as i32;
    (-n..=n)
        .flat_map(|i| (-n..=n).map(move |j| (i, j)))
        .map(|(i, j)| 2.0 * clear(at.0 + f64::from(i), at.1 + f64::from(j)))
        .fold(0.0, f64::max)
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

/// An island of a group on a grid ([`group_islands_in`]).
struct Found {
    /// How many cells of the grid it covers.
    cells: usize,
    /// The highest value of the field on it.
    peak: f64,
    /// The place on it with the most of the island round it.
    inner: (f64, f64),
}

/// The islands of groups in a square of `half` blocks round `(cx, cz)`, on a
/// grid of `step` blocks: what hangs together along its rows and columns.
fn group_islands_in(f: &LandField, (cx, cz): (f64, f64), half: f64, step: f64) -> Vec<Found> {
    let n = (2.0 * half / step) as usize;
    let at = |i: usize, j: usize| (cx - half + i as f64 * step, cz - half + j as f64 * step);
    let dry: Vec<Option<f64>> = (0..n * n)
        .map(|k| {
            let (x, z) = at(k % n, k / n);
            (f.on_island(ISLAND_LEVEL, x, z) == Some(IslandKind::Group)).then(|| f.sample(x, z).0)
        })
        .collect();
    // How many cells each lies from the nearest wet one, along the grid's rows,
    // columns and diagonals.
    let mut deep = vec![0u32; n * n];
    for back in [false, true] {
        for k in 0..n * n {
            let k = if back { n * n - 1 - k } else { k };
            let (i, j) = (k % n, k / n);
            if dry[k].is_none() || i == 0 || j == 0 || i + 1 == n || j + 1 == n {
                continue;
            }
            let near = if back {
                [k + 1, k + n, k + n + 1, k + n - 1]
            } else {
                [k - 1, k - n, k - n - 1, k - n + 1]
            };
            let least = near.iter().map(|&m| deep[m]).min().unwrap_or(0) + 1;
            deep[k] = if back { deep[k].min(least) } else { least };
        }
    }
    let mut seen = vec![false; n * n];
    let mut out = vec![];
    for s in 0..n * n {
        if dry[s].is_none() || seen[s] {
            continue;
        }
        let (mut stack, mut cells, mut peak) = (vec![s], 0, 0.0f64);
        let (mut rim, mut inner) = (false, s);
        seen[s] = true;
        while let Some(k) = stack.pop() {
            cells += 1;
            if deep[k] > deep[inner] {
                inner = k;
            }
            peak = peak.max(dry[k].unwrap_or(0.0));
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
            out.push(Found {
                cells,
                peak,
                inner: at(inner % n, inner / n),
            });
        }
    }
    out
}

#[test]
fn no_island_of_a_group_is_a_needle() {
    // An island has a least size, 32 blocks across: what is smaller is a
    // shoal. Before, a few blocks across stood on a spike some 90 blocks high.
    const STEP: f64 = 6.0;
    let all = std::sync::Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for seed in [1000u64, 2000, 3000] {
            let all = &all;
            sc.spawn(move || {
                let f = LandField::with_rules(seed, ISLES);
                for b in group_beaches(&f, 80_000.0, 12) {
                    for isle in group_islands_in(&f, b.1, 1500.0, STEP) {
                        let wide = across(&f, isle.inner, STEP);
                        all.lock().unwrap().push((wide, isle, seed));
                    }
                }
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    assert!(all.len() >= 30, "{} islands looked at", all.len());
    let small = all.iter().filter(|i| i.0 < 32.0).count();
    // The size in blocks: the widest circle the island holds.
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (wide, isle, seed) = &all[0];
    eprintln!(
        "{} islands, {small} under 32 blocks across, the narrowest {wide}",
        all.len()
    );
    assert!(
        *wide >= 32.0,
        "{small} of {} islands are under 32 blocks across, the narrowest {wide}: seed {seed} at {:?}, {} cells of {STEP}",
        all.len(),
        isle.inner,
        isle.cells
    );
    // The field on an island is its height: one a few millionths over the
    // water's edge is a pebble that the ground makes a spike (before, 1e-7 and
    // 6e-5 on these seeds).
    all.sort_by(|a, b| a.1.peak.total_cmp(&b.1.peak));
    let (_, isle, seed) = &all[0];
    eprintln!("the lowest stands {:.1e} high in the field", isle.peak);
    assert!(
        isle.peak >= 1e-4,
        "an island whose highest field is {}: seed {seed} at {:?}",
        isle.peak,
        isle.inner
    );
}

#[test]
fn a_chunk_column_at_a_beach_decides_a_few_cells() {
    // Whether an island may stand for the land near it is decided once for a
    // world-aligned cell of 32 blocks and kept: a column of 16 by 16 blocks
    // at a beach touches at most four cells, each 128 reads of the field,
    // where it was 128 reads for each of the 256 places.
    let mut worst = (0, 0);
    for seed in [1000u64, 2000, 3000] {
        for (_, (x, z)) in group_beaches(&LandField::with_rules(seed, ISLES), 80_000.0, 6) {
            let f = LandField::with_rules(seed, ISLES);
            for i in 0..16 {
                for j in 0..16 {
                    f.sample(x - 8.0 + f64::from(i), z - 8.0 + f64::from(j));
                }
            }
            let (stands, clears) = f.cells_decided();
            assert!(
                stands >= 1 && clears >= 1,
                "seed {seed} at {x}, {z}: nothing decided"
            );
            worst = (worst.0.max(stands), worst.1.max(clears));
        }
    }
    eprintln!("a column decides at most {worst:?} cells and corners");
    assert!(
        worst.0 <= 6 && worst.1 <= 12,
        "{worst:?} cells and corners decided"
    );
}
