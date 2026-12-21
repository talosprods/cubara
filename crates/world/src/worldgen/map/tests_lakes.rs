//! Lakes in the climb (`docs/PHASE3_ARCHITECTURE.md` §12.18, issue #353 part 2),
//! the risky stretch first: cheaper edges across lakes must leave the climb's
//! order strict, must not depend on the window, and must only lower the land.
//!
//! Switched off, the maps are bit for bit the maps of before: every existing pin
//! (the water's `WATER_PINS`, the region pins) runs with `lakes: false` and
//! passes unchanged.

use super::check::sites;
use super::lakes::Lake;
use super::node::{flag, DX, DZ, KEY_SHIFT, NO_KEY};
use super::*;

const SEEDS: [u64; 2] = [1000, 2000];

fn plain(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed)).without_water()
}

fn lakey(seed: u64) -> RegionBuilder<RangeSteepness> {
    plain(seed).with_lakes()
}

/// The largest lake of map level 0 among the nine regions round the origin, and
/// the regions of every level at five places in and round it: its middle, and
/// half a radius off along and across the way its river comes from. A window of
/// map level 3 (120 nodes of 32 blocks) lies wholly inside a lake of 3,600 blocks
/// radius there: no line of the parent need cross it.
fn lake_sites(b: &mut RegionBuilder<RangeSteepness>) -> (Lake, Vec<(usize, i64, i64)>) {
    let mut best: Option<Lake> = None;
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in &b.region(0, rx, rz).grid.lakes {
                if l.level == 0 && best.is_none_or(|m| l.r > m.r) {
                    best = Some(*l);
                }
            }
        }
    }
    let l = best.expect("a lake of map level 0");
    let mut out = vec![];
    for (dx, dz) in [(0.0, 0.0), (0.5, 0.0), (-0.5, 0.0), (0.0, 0.5), (0.0, -0.5)] {
        let x = l.x + l.r * (dx * l.ux - dz * l.uz);
        let z = l.z + l.r * (dx * l.uz + dz * l.ux);
        for (level, sp) in SPACING.iter().enumerate() {
            let size = REGION_NODES as f64 * sp;
            let site = (level, (x / size).floor() as i64, (z / size).floor() as i64);
            if !out.contains(&site) {
                out.push(site);
            }
        }
    }
    (l, out)
}

fn window_of(level: usize, rx: i64, rz: i64) -> Window {
    Window::of_region(level, rx, rz, MARGIN[level])
}

/// What one seed's sites give, with and without lakes: `(level, grid without,
/// grid with)` of the windows, run on one thread to a seed.
/// A site's level with its window made without and with lakes.
type Pair = (usize, NodeGrid, NodeGrid);

fn windows(seed: u64) -> Vec<Pair> {
    let mut a = plain(seed);
    let mut b = lakey(seed);
    let mut all = sites(&mut a);
    all.extend(lake_sites(&mut b).1);
    all.into_iter()
        .map(|(level, rx, rz)| {
            let w = window_of(level, rx, rz);
            (level, a.window(&w), b.window(&w))
        })
        .collect()
}

fn all_windows() -> Vec<(u64, Vec<Pair>)> {
    std::thread::scope(|s| {
        let t: Vec<_> = SEEDS
            .into_iter()
            .map(|seed| s.spawn(move || (seed, windows(seed))))
            .collect();
        t.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

/// Whether node `(i, j)` of a window lies in the region (the margin is cut away:
/// the rim of a window has too few neighbours to be a climb of its own).
fn inside(g: &NodeGrid, level: usize, i: i64, j: i64) -> bool {
    let m = MARGIN[level] as i64;
    i >= m && j >= m && i < g.w as i64 - m && j < g.h as i64 - m
}

/// The receivers of a grid whose height is not below the node's own: `(checked,
/// equal heights, higher receivers)`, counting only the nodes whose receiver lies in
/// the grid.
fn order(g: &NodeGrid, level: usize) -> (usize, usize, usize) {
    let (mut checked, mut equal, mut higher) = (0, 0, 0);
    for v in 0..g.nodes.len() {
        let nd = &g.nodes[v];
        if nd.flags & (flag::SEA | flag::END) != 0 || nd.key == NO_KEY || nd.down >= 8 {
            continue;
        }
        let (i, j) = ((v % g.w) as i64, (v / g.w) as i64);
        let (x, z) = (i + DX[nd.down as usize], j + DZ[nd.down as usize]);
        if !inside(g, level, i, j) || !inside(g, level, x, z) {
            continue;
        }
        let u = &g.nodes[z as usize * g.w + x as usize];
        checked += 1;
        if nd.key >> KEY_SHIFT == u.key >> KEY_SHIFT {
            equal += 1;
        } else if nd.key < u.key {
            higher += 1;
            eprintln!("higher receiver: level {level} node ({i}, {j}) flags {} key {} -> ({x}, {z}) flags {} key {}, dn {}", nd.flags, nd.key >> KEY_SHIFT, u.flags, u.key >> KEY_SHIFT, nd.down);
        }
    }
    (checked, equal, higher)
}

/// The cycles that the ways down from every 7th node run into: `(cycles of
/// nodes that are not all seeds, cycles of seeds only)`. A parent's line seeds its
/// cells with a way down of their own, and two seeds on a bend can point at each
/// other (§12.12, a repair of the seeds, the same without lakes): that is not the
/// climb's, which has no loop.
fn cycles(g: &NodeGrid, level: usize) -> (usize, usize) {
    let go = |v: usize| -> Option<usize> {
        let nd = &g.nodes[v];
        if nd.flags & (flag::SEA | flag::END) != 0 || nd.key == NO_KEY || nd.down >= 8 {
            return None;
        }
        let (i, j) = ((v % g.w) as i64, (v / g.w) as i64);
        let (x, z) = (i + DX[nd.down as usize], j + DZ[nd.down as usize]);
        inside(g, level, x, z).then(|| z as usize * g.w + x as usize)
    };
    let mut seen = std::collections::BTreeSet::new();
    let (mut bad, mut seeds) = (0, 0);
    for start in (0..g.nodes.len()).step_by(7) {
        if !inside(g, level, (start % g.w) as i64, (start / g.w) as i64) {
            continue;
        }
        let mut v = start;
        let mut left = false;
        for _ in 0..=g.nodes.len() {
            match go(v) {
                Some(u) => v = u,
                None => {
                    left = true;
                    break;
                }
            }
        }
        if left {
            continue;
        }
        // `v` is on a cycle: walk it once.
        let mut members = vec![v];
        let mut u = go(v).unwrap();
        while u != v {
            members.push(u);
            u = go(u).unwrap();
        }
        let first = *members.iter().min().unwrap();
        if !seen.insert(first) {
            continue;
        }
        if members.iter().all(|&m| g.nodes[m].flags & flag::SEED != 0) {
            seeds += 1;
        } else {
            bad += 1;
        }
    }
    (bad, seeds)
}

#[test]
fn the_climb_stays_strict_with_lakes() {
    // The order is what makes a loop impossible: with lakes on no receiver is
    // higher than its node and there is no loop, as without them. The equal keys
    // (a level stretch of a parent's line, §12.17) and the receivers higher than
    // their node are counted for both and compared.
    let (mut without, mut with) = ((0, 0, 0), (0, 0, 0));
    let mut lakes = 0;
    let mut seed_loops = (0, 0);
    for (seed, per_level) in all_windows() {
        for (level, a, b) in &per_level {
            lakes += b.lakes.len();
            let (ca, cb) = (cycles(a, *level), cycles(b, *level));
            assert_eq!(
                ca.0, 0,
                "seed {seed} level {level}: a loop without lakes (cycles of non-seeds)"
            );
            assert_eq!(cb.0, 0, "seed {seed} level {level}: a loop WITH lakes");
            seed_loops = (seed_loops.0 + ca.1, seed_loops.1 + cb.1);
            for (t, g) in [(&mut without, a), (&mut with, b)] {
                let o = order(g, *level);
                (t.0, t.1, t.2) = (t.0 + o.0, t.1 + o.1, t.2 + o.2);
            }
        }
    }
    eprintln!("without lakes {without:?}, with {with:?} (receivers checked, equal keys, higher receivers); {lakes} lakes; cycles of seeds only: {} without, {} with", seed_loops.0, seed_loops.1);
    assert!(
        with.0 > 20_000 && lakes > 20,
        "{} nodes, {lakes} lakes",
        with.0
    );
    assert!(
        with.2 <= without.2,
        "{} receivers higher than their node with lakes, {} without",
        with.2,
        without.2
    );
}

#[test]
fn a_lake_only_lowers_the_land_of_its_own_level() {
    // Cheaper edges can only make the climb cheaper: on map level 0, which climbs
    // from nothing, no node ends higher than it did without lakes. The finer levels
    // climb from the parent's lines, whose heights the lakes moved, so there the
    // nodes can rise as well as fall. What moves is printed per level: lakes, the
    // share of nodes that change, how many of them up, the drop in blocks.
    let mut per: [(usize, usize, usize, usize, Vec<i64>); 4] = Default::default();
    type Mover = (i64, f64, f64, u8, u8, Option<(f64, u8, f64)>);
    let mut biggest: [[Mover; 2]; 4] = [[(0, 0.0, 0.0, 0, 0, None); 2]; 4];
    for (seed, per_level) in all_windows() {
        for (level, a, b) in &per_level {
            assert!(a.lakes.is_empty(), "lakes without the switch");
            let t = &mut per[*level];
            t.0 += b.lakes.len();
            for (na, nb) in a.nodes.iter().zip(&b.nodes) {
                if na.key == NO_KEY || nb.key == NO_KEY {
                    continue;
                }
                t.1 += 1;
                let (ha, hb) = (na.key >> KEY_SHIFT, nb.key >> KEY_SHIFT);
                if *level == 0 {
                    assert!(
                        hb <= ha,
                        "seed {seed}: a node of level 0 rose by {}",
                        hb - ha
                    );
                }
                if hb != ha {
                    let big = &mut biggest[*level];
                    for (k, d) in [(0, ha - hb), (1, hb - ha)] {
                        if d > big[k].0 {
                            // The nearest lake of the grid, as a share of its radius.
                            let near = b
                                .lakes
                                .iter()
                                .map(|l| {
                                    (
                                        ((l.x - nb.x).powi(2) + (l.z - nb.z).powi(2)).sqrt() / l.r,
                                        l.level,
                                        l.r,
                                    )
                                })
                                .min_by(|p, q| p.0.total_cmp(&q.0));
                            big[k] = (d, nb.x, nb.z, na.flags, nb.flags, near);
                        }
                    }
                    t.2 += 1;
                    t.3 += usize::from(hb > ha);
                    t.4.push(ha - hb);
                }
            }
        }
    }
    for (level, t) in per.iter_mut().enumerate() {
        t.4.sort_unstable();
        let at = |p: usize| {
            t.4.get((t.4.len().max(1) - 1) * p / 100)
                .copied()
                .unwrap_or(0) as f64
                / 256.0
        };
        eprintln!(
            "level {level}: {} lakes; {} of {} nodes change ({:.2}%), {} up; drop in blocks p1 {:.2}, median {:.2}, p99 {:.2}, largest {:.2}",
            t.0, t.2, t.1, 100.0 * t.2 as f64 / t.1.max(1) as f64, t.3, at(1), at(50), at(99), at(100)
        );
    }
    for (level, big) in biggest.iter().enumerate() {
        for (k, name) in ["largest drop", "largest rise"].iter().enumerate() {
            let m = &big[k];
            eprintln!("level {level} {name}: {:.1} blocks at ({:.0}, {:.0}), flags {} -> {}, nearest lake (distance in radii, level, radius) {:?}", m.0 as f64 / 256.0, m.1, m.2, m.3, m.4, m.5);
        }
    }
    let (lakes, moved) = per.iter().fold((0, 0), |a, t| (a.0 + t.0, a.1 + t.2));
    assert!(
        lakes > 20 && moved > 0,
        "{lakes} lakes, {moved} nodes moved"
    );
}

#[test]
fn the_same_nodes_from_two_windows_with_lakes() {
    // A region made from a window of the margin in use and from one of 8 nodes
    // more has the same nodes with lakes on (the margin of `MARGIN` is enough for
    // the cheaper edges, or this says which one it is not enough for).
    let mut compared = 0usize;
    for seed in SEEDS {
        let mut b = lakey(seed);
        let mut a = plain(seed);
        let mut all = sites(&mut a);
        all.extend(lake_sites(&mut b).1);
        for (level, rx, rz) in all {
            let r = b.region(level, rx, rz);
            let c = b.build(level, rx, rz, MARGIN[level] + 8);
            let mut bad = 0;
            for (k, (n1, n2)) in r.grid.nodes.iter().zip(&c.grid.nodes).enumerate() {
                if (n1.key, n1.down, n1.area, n1.flags) != (n2.key, n2.down, n2.area, n2.flags) {
                    if bad < 6 {
                        eprintln!(
                            "seed {seed} level {level} region {rx} {rz} node ({}, {}): key {} / {}, down {} / {}, area {} / {}, flags {} / {}; lakes in the two lists: {} / {}",
                            k % 64, k / 64, n1.key >> KEY_SHIFT, n2.key >> KEY_SHIFT, n1.down, n2.down, n1.area, n2.area, n1.flags, n2.flags,
                            r.grid.lakes.len(), c.grid.lakes.len()
                        );
                    }
                    bad += 1;
                }
                compared += 1;
            }
            assert_eq!(
                bad, 0,
                "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other land"
            );
        }
    }
    assert!(compared > 40_000, "{compared} nodes compared");
}

#[test]
fn a_lake_is_one_lake() {
    // The record of a lake is the same on every level that lists it, and listed
    // once; every node of a finer level inside its outline is flagged. On map level
    // 2 and 3 (256 and 32 blocks a node; the blocks are made from level 3) every
    // node inside stands at the lake's water level or lower. On level 1 (2,048
    // blocks a node: a lake covers two or three of them) a node close to the shore
    // can stand a few blocks over it, when its only way down is across the shore;
    // counted and printed, not asserted.
    let mut per = [(0usize, 0usize, 0i64, 0usize); 4]; // inside, over, highest, deep over
    let mut records = 0usize;
    for seed in SEEDS {
        let mut b = lakey(seed);
        let (lake, all) = lake_sites(&mut b);
        for (level, rx, rz) in all {
            let r = b.region(level, rx, rz);
            let listed: Vec<_> = r.grid.lakes.iter().filter(|l| l.id == lake.id).collect();
            assert!(
                listed.len() <= 1,
                "seed {seed}, level {level}: listed twice"
            );
            if let Some(l) = listed.first() {
                assert_eq!(**l, lake, "seed {seed}, level {level}: another record");
                records += 1;
            }
            if level == 0 {
                continue;
            }
            assert!(
                !listed.is_empty() || r.grid.nodes.iter().all(|n| lake.sdf(n.x, n.z) >= 0.0),
                "seed {seed}, level {level}: a lake that covers nodes of the region is not listed"
            );
            for nd in &r.grid.nodes {
                if nd.flags & flag::SEA != 0 || nd.key == NO_KEY || lake.sdf(nd.x, nd.z) >= 0.0 {
                    continue;
                }
                let t = &mut per[level];
                t.0 += 1;
                assert!(
                    nd.flags & flag::LAKE != 0,
                    "seed {seed}, level {level}: a node inside, unflagged"
                );
                let over = (nd.key >> KEY_SHIFT) - lake.h;
                if over > 0 {
                    t.1 += 1;
                    t.2 = t.2.max(over);
                    // Deeper than a fifth of the radius under the shore.
                    t.3 += usize::from(lake.sdf(nd.x, nd.z) < -0.2 * lake.r);
                }
            }
        }
    }
    for (level, t) in per.iter().enumerate().skip(1) {
        eprintln!(
            "level {level}: {} nodes inside the largest lakes, {} over the water (highest {:.2} blocks), {} of them deeper than 0.2 r",
            t.0, t.1, t.2 as f64 / 256.0, t.3
        );
    }
    eprintln!("{records} records equal");
    assert!(
        per[3].0 > 500 && records >= 8,
        "{} nodes inside, {records} records",
        per[3].0
    );
    assert_eq!(
        per[2].1 + per[3].1,
        0,
        "nodes of map levels 2 and 3 over the water of a lake"
    );
}

#[test]
fn lakes_take_the_height_of_their_outlet() {
    // On the finer levels a river that leaves a lake leaves it at the lake's water
    // level or lower, never higher; and the lake's own node stands at its level.
    let mut per = [(0usize, 0usize, 0usize, 0usize, 0i64); 4]; // outlets, at, lower, higher, highest
    for seed in SEEDS {
        let mut b = lakey(seed);
        let (lake, all) = lake_sites(&mut b);
        let own = b.region(
            0,
            (lake.x / (64.0 * SPACING[0])).floor() as i64,
            (lake.z / (64.0 * SPACING[0])).floor() as i64,
        );
        let centre = own
            .grid
            .nodes
            .iter()
            .find(|n| n.x == lake.x && n.z == lake.z)
            .expect("the lake's node");
        assert_eq!(
            centre.key >> KEY_SHIFT,
            lake.h,
            "seed {seed}: the lake is not at its own node's height"
        );
        for (level, rx, rz) in all {
            if level == 0 {
                continue;
            }
            let g = b.patch(level, rx * 64 - 1, rz * 64 - 1, 66, 66);
            for v in 0..g.nodes.len() {
                let nd = &g.nodes[v];
                if lake.sdf(nd.x, nd.z) >= 0.0
                    || nd.flags & (flag::SEA | flag::END) != 0
                    || nd.down >= 8
                    || nd.key == NO_KEY
                {
                    continue;
                }
                let (i, j) = ((v % g.w) as i64, (v / g.w) as i64);
                let (x, z) = (i + DX[nd.down as usize], j + DZ[nd.down as usize]);
                if x < 0 || z < 0 || x >= g.w as i64 || z >= g.h as i64 {
                    continue;
                }
                let u = &g.nodes[z as usize * g.w + x as usize];
                if u.key == NO_KEY || lake.sdf(u.x, u.z) < 0.0 {
                    continue;
                }
                // `nd` is inside, its receiver `u` is outside: the outlet.
                let h = u.key >> KEY_SHIFT;
                let t = &mut per[level];
                t.0 += 1;
                match h.cmp(&lake.h) {
                    std::cmp::Ordering::Equal => t.1 += 1,
                    std::cmp::Ordering::Less => t.2 += 1,
                    std::cmp::Ordering::Greater => {
                        eprintln!("outlet over: level {level} node ({i}, {j}) flags {} key {} sdf {} -> ({x}, {z}) flags {} key {} sdf {}", nd.flags, nd.key >> KEY_SHIFT, lake.sdf(nd.x, nd.z), u.flags, h, lake.sdf(u.x, u.z));
                        t.3 += 1;
                        t.4 = t.4.max(h - lake.h);
                    }
                }
            }
        }
    }
    for (level, t) in per.iter().enumerate().skip(1) {
        eprintln!(
            "level {level}: {} outlets: {} at the water level, {} lower, {} higher (by up to {:.2} blocks)",
            t.0, t.1, t.2, t.3, t.4 as f64 / 256.0
        );
    }
    let exits = per[3].0;
    assert_eq!(
        per[3].3, 0,
        "a river of map level 3 leaves a lake above its water"
    );
    assert!(exits > 0, "no outlet met");
}
