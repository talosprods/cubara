//! Lakes in the climb (`docs/PHASE3_ARCHITECTURE.md` §12.18, issue #353 part 2),
//! the risky stretch first: cheaper edges across lakes must leave the climb's
//! order strict, must not depend on the window, and must only lower the land.
//!
//! Switched off, the maps are bit for bit the maps of before: every existing pin
//! (`PROTOTYPE_PINS`, the region pins) runs with `lakes: false` and passes
//! unchanged.

use super::check::sites;
use super::node::{flag, DX, DZ, KEY_SHIFT, NO_KEY};
use super::*;

const SEEDS: [u64; 2] = [1000, 2000];

fn plain(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed)).without_water()
}

fn lakey(seed: u64) -> RegionBuilder<RangeSteepness> {
    plain(seed).with_lakes()
}

fn window_of(level: usize, rx: i64, rz: i64) -> Window {
    Window::of_region(level, rx, rz, MARGIN[level])
}

/// What one seed's sites give, with and without lakes: `(level, grid without,
/// grid with)` of the windows, run on one thread to a seed.
fn windows(seed: u64) -> Vec<(usize, NodeGrid, NodeGrid)> {
    let mut a = plain(seed);
    let mut b = lakey(seed);
    sites(&mut a)
        .into_iter()
        .map(|(level, rx, rz)| {
            let w = window_of(level, rx, rz);
            (level, a.window(&w), b.window(&w))
        })
        .collect()
}

fn all_windows() -> Vec<(u64, Vec<(usize, NodeGrid, NodeGrid)>)> {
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

/// The receivers of a grid whose key is not below the node's own: `(checked,
/// equal keys, higher receivers)`, counting only the nodes whose receiver lies in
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
        if nd.key == u.key {
            equal += 1;
        } else if nd.key < u.key {
            higher += 1;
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
        for (level, rx, rz) in sites(&mut a) {
            let r = b.region(level, rx, rz);
            let c = b.build(level, rx, rz, MARGIN[level] + 8);
            for (k, (n1, n2)) in r.grid.nodes.iter().zip(&c.grid.nodes).enumerate() {
                assert!(
                    (n1.key, n1.down, n1.area, n1.flags) == (n2.key, n2.down, n2.area, n2.flags),
                    "seed {seed}, map level {level}, region {rx} {rz}, node {k}: a larger window gave other land"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 40_000, "{compared} nodes compared");
}
