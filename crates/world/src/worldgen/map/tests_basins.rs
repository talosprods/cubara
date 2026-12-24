//! The water level of a closed basin (`docs/PHASE3_ARCHITECTURE.md` section 12.23,
//! issue #353 part 3): the prototype's `blevel`, found among the nodes of map
//! level 1 that drain into the basin. The rule on constructed basins first, then
//! the same rule on the maps of the game.

use super::basin::{Basin, LEVEL_1_CELLS, LEVEL_UNDER_RIM};
use super::maps::Maps;
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

/// A basin with a rim at 100 blocks, `inflow` of water and `evap_ppm` lost per
/// cell, to read the rule off.
fn basin(inflow: i64, evap_ppm: i64) -> Basin {
    let mut b = Basin::started(7, 20 * 256);
    b.rim = 100 * 256;
    b.floor = -200 * 256;
    b.inflow = inflow;
    b.evap_ppm = evap_ppm;
    b
}

/// `n` node heights, the lowest at the floor, 10 blocks apart.
fn nodes(n: i64) -> Vec<i64> {
    (0..n).map(|k| -200 * 256 + k * 10 * 256).collect()
}

#[test]
fn a_basin_is_full_half_full_or_dry() {
    let evap = 400_000; // 0.4 per cell
    let one_node = evap * LEVEL_1_CELLS / 1_000_000; // what one node of lake loses
                                                     // Inflow under what one node loses: nothing to float.
    let mut h = nodes(40);
    assert_eq!(basin(one_node - 1, evap).level(&mut h), None, "dry");
    // Inflow for five nodes of lake: the level of the sixth lowest node (the
    // prototype's `v[need]`).
    let mut h = nodes(40);
    assert_eq!(
        basin(5 * one_node + 5, evap).level(&mut h),
        Some(-200 * 256 + 5 * 10 * 256),
        "half full"
    );
    // More than the basin holds: full, two blocks under the rim at most.
    let mut h = nodes(40);
    let full = basin(10_000 * one_node, evap).level(&mut h).unwrap();
    assert_eq!(
        full,
        100 * 256 - LEVEL_UNDER_RIM,
        "full: two blocks under the rim"
    );
}

#[test]
fn the_level_never_stands_over_the_rim() {
    let evap = 100_000;
    for inflow in [1i64, 10_000, 1_000_000, 100_000_000, 10_000_000_000] {
        // Nodes that lie above the rim (a basin's catchment can).
        let mut h: Vec<i64> = (0..80).map(|k| -300 * 256 + k * 8 * 256).collect();
        if let Some(l) = basin(inflow, evap).level(&mut h) {
            assert!(l <= 100 * 256 - LEVEL_UNDER_RIM, "inflow {inflow}: {l}");
        }
    }
}

#[test]
fn a_dry_basin_holds_no_water() {
    let mut h = nodes(40);
    // No inflow, no evaporation known, no node: dry in every case.
    assert_eq!(basin(0, 400_000).level(&mut h), None);
    assert_eq!(basin(1_000_000, 0).level(&mut h), None);
    assert_eq!(basin(1_000_000_000, 400_000).level(&mut []), None);
    // Started and never given water (maps made without water).
    assert_eq!(Basin::started(1, 0).level(&mut h), None);
}

#[test]
fn more_inflow_never_lowers_the_level_and_more_evaporation_never_raises_it() {
    let mut last = i64::MIN;
    for k in 0..40 {
        let mut h = nodes(40);
        let l = basin(k * 800_000, 400_000)
            .level(&mut h)
            .unwrap_or(i64::MIN);
        assert!(l >= last, "{k}: {l} after {last}");
        last = l;
    }
    let mut last = i64::MAX;
    for k in 1..40 {
        let mut h = nodes(40);
        let l = basin(8_000_000, k * 50_000)
            .level(&mut h)
            .unwrap_or(i64::MIN);
        assert!(l <= last, "{k}: {l} after {last}");
        last = l;
    }
}

#[test]
fn the_box_to_look_at_is_the_prototypes() {
    let mut b = basin(1, 1);
    assert_eq!(b.level_1_box(), None);
    b.include(3, -2);
    b.include(5, 0);
    // `patch(1, bb * 8 - 8, ..)`, `(bb + 3) * 8` nodes across.
    assert_eq!(b.level_1_box(), Some(([16, -24], [55, 15])));
}

/// The basins of the nine regions of map level 0 round the origin of `seed`.
fn basins_of(maps: &Maps) -> Vec<Basin> {
    let mut out: Vec<Basin> = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for b in &maps.region(0, rx, rz).grid.basins {
                if !out.iter().any(|o| o.id == b.id) {
                    out.push(*b);
                }
            }
        }
    }
    out
}

#[test]
#[ignore = "a measurement; prints what the basins of the game's maps are"]
fn the_basins_measured() {
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let list = basins_of(&maps);
        let (mut dry, mut under, mut wet) = (0, 0, 0);
        for b in &list {
            match maps.basin_level(b) {
                None => dry += 1,
                Some(l) if l < 0 => {
                    under += 1;
                    wet += 1;
                }
                Some(_) => wet += 1,
            }
        }
        println!(
            "seed {seed}: {} basins, {dry} dry, {wet} with water, {under} of them under the sea",
            list.len()
        );
    }
}

/// How many basins of a seed the tests below look at (each is some regions of map
/// level 1 made).
const LOOKED_AT: usize = 14;

#[test]
fn the_level_is_the_same_from_every_region_that_sees_the_basin() {
    use super::REGION_NODES;
    let r = REGION_NODES as i64;
    let mut under_the_rim = 0;
    for seed in SEEDS {
        let maps = Maps::new(seed);
        for b in basins_of(&maps).iter().take(LOOKED_AT) {
            let level = maps.basin_level(b);
            assert_eq!(
                level,
                maps.basin_level_uncached(b),
                "seed {seed}: the cache"
            );
            // The rim and the floor of the deepening hold.
            if let Some(l) = level {
                assert!(l <= b.rim - LEVEL_UNDER_RIM, "seed {seed}: over the rim");
                // (A shallow basin has its rim under its floor: nothing of it is wet.)
                assert!(
                    l >= b.floor.min(b.rim - LEVEL_UNDER_RIM),
                    "seed {seed}: under the floor"
                );
                under_the_rim += 1;
            }
            // The record is one record on map levels 1 and 2 as well.
            let ([x0, z0], [x1, z1]) = b.level_1_box().expect("a basin has nodes");
            let mut seen = 0;
            for rz in z0.div_euclid(r)..=z1.div_euclid(r) {
                for rx in x0.div_euclid(r)..=x1.div_euclid(r) {
                    for other in &maps.region(1, rx, rz).grid.basins {
                        if other.id == b.id {
                            assert_eq!(other, b, "seed {seed}: a basin is one record");
                            assert_eq!(maps.basin_level(other), level);
                            seen += 1;
                        }
                    }
                }
            }
            assert!(seen > 0, "seed {seed}: map level 1 does not know the basin");
        }
    }
    assert!(under_the_rim >= 10, "basins with water: {under_the_rim}");
}

/// A level that is not over the lowest node covers no node: a salt flat, not a lake of
/// no depth (the coordinator's review of #573).
#[test]
fn a_level_at_or_under_the_lowest_node_is_dry() {
    let mut b = basin(1_000_000_000, 100_000);
    b.rim = 100 * 256;
    let mut nodes: Vec<i64> = (1..=100).map(|i| 10_000 + i * 100).collect();
    assert!(b.level(&mut nodes.clone()).is_some());
    // The rim under the lowest node: the level is the rim's and covers none.
    b.rim = nodes[0] + 300;
    assert_eq!(b.level(&mut nodes), None);
}

/// Every level-0 region that lists a basin lists the same record (the fields the pins
/// hash, and the box and the water it feeds).
#[test]
fn a_basin_is_one_record_in_every_level_0_region() {
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let mut seen: std::collections::HashMap<u64, Basin> = Default::default();
        let mut twice = 0;
        for rz in -1..=1 {
            for rx in -1..=1 {
                for b in &maps.region(0, rx, rz).grid.basins {
                    if let Some(o) = seen.insert(b.id, *b) {
                        assert_eq!(o, *b, "seed {seed}: two records of one basin");
                        twice += 1;
                    }
                }
            }
        }
        println!("seed {seed}: {} basins, {twice} listed twice", seen.len());
    }
}

#[test]
fn a_basin_is_the_same_record_from_two_windows() {
    for seed in [1000, 2000] {
        let mut b = RegionBuilder::new(seed, RangeSteepness::ranges_only(seed));
        for (rx, rz) in [(0, 0), (-1, 0), (0, -1)] {
            let a = b.build(0, rx, rz, MARGIN[0]);
            let c = b.build(0, rx, rz, MARGIN[0] + 8);
            assert_eq!(
                a.grid.basins, c.grid.basins,
                "seed {seed}, region {rx} {rz}: the record moved with the window"
            );
            assert!(a
                .grid
                .basins
                .iter()
                .all(|k| k.inflow >= 0 && k.evap_ppm > 0));
        }
    }
}

#[test]
fn some_basins_stand_under_the_sea() {
    // A basin's floor is up to 400 blocks under the sea; with enough water its
    // lake stands under the sea too (section 12.19 item 10: the far box's lowest
    // water must take it in). Measured: none on seed 1000, three on 2000 and 3000.
    let mut under = 0;
    for seed in [2000u64, 3000] {
        let maps = Maps::new(seed);
        for b in basins_of(&maps) {
            if let Some(l) = maps.basin_level(&b) {
                assert!(l >= b.floor.min(b.rim - LEVEL_UNDER_RIM));
                under += (l < 0) as usize;
            }
        }
    }
    assert!(under >= 1, "no basin lake under the sea: {under}");
}
