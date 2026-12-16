//! The rock layers in the maps (`docs/PHASE3_ARCHITECTURE.md` §12.15, issue #519),
//! each over three seeds.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use super::check::downhill;
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn plain(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::new(seed))
}

fn uniform(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::new(seed).with_uniform_rock())
}

fn rocky(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::new(seed).with_rock())
}

/// Regions of map level `level` in the mountains of `seed`: the first `count`
/// places of a coarse lattice round the origin where the range weight is high.
fn mountain_regions(seed: u64, level: usize, count: usize) -> Vec<(i64, i64)> {
    let s = RangeSteepness::new(seed);
    let near = s.near([0.0, 0.0], [0.0, 0.0]);
    let size = (REGION_NODES as f64 * SPACING[level]) as i64;
    let mut out: Vec<(i64, i64)> = vec![];
    'scan: for ring in 0..200i64 {
        for k in -ring..=ring {
            for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                let (x, z) = ((i * 6000) as f64, (j * 6000) as f64);
                if s.range_weight(&near, x, z) > 0.8 && s.ring_weight(&near, x, z) < 0.05 {
                    let r = ((x as i64).div_euclid(size), (z as i64).div_euclid(size));
                    if !out.contains(&r) {
                        out.push(r);
                        if out.len() == count {
                            break 'scan;
                        }
                    }
                }
            }
        }
    }
    out
}

#[test]
fn hardness_one_is_the_old_world() {
    // All layers hardness 1, the rock code on, a tilt everywhere there is a range:
    // the regions are the plain ones to the last byte (integers: no 1/256 off).
    for seed in SEEDS {
        let (mut a, mut b) = (plain(seed), uniform(seed));
        for level in [2usize, 3] {
            for (rx, rz) in mountain_regions(seed, level, 3) {
                assert_eq!(
                    a.region(level, rx, rz).to_bytes(),
                    b.region(level, rx, rz).to_bytes(),
                    "seed {seed}, map level {level}, region {rx} {rz}"
                );
            }
        }
    }
}

#[test]
fn the_rock_changes_the_mountains() {
    // The proof above can only fail if the rock changes something: with the real
    // layers the same regions are other bytes.
    let mut changed = 0;
    for seed in SEEDS {
        let (mut a, mut b) = (plain(seed), rocky(seed));
        for (rx, rz) in mountain_regions(seed, 3, 3) {
            changed += (a.region(3, rx, rz).to_bytes() != b.region(3, rx, rz).to_bytes()) as i32;
        }
    }
    assert!(changed >= 6, "{changed} of 9 regions changed");
}

#[test]
fn the_same_nodes_from_two_windows_with_rock() {
    for seed in SEEDS {
        let mut b = rocky(seed);
        for level in [2usize, 3] {
            for (rx, rz) in mountain_regions(seed, level, 3) {
                let m = MARGIN[level];
                let x = b.build(level, rx, rz, m);
                let y = b.build(level, rx, rz, m + 8);
                assert!(
                    x.to_bytes() == y.to_bytes(),
                    "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other nodes"
                );
            }
        }
    }
}

#[test]
fn every_node_is_lower_than_the_one_above_it_with_rock() {
    for seed in SEEDS {
        let mut b = rocky(seed);
        for level in [2usize, 3] {
            for (rx, rz) in mountain_regions(seed, level, 2) {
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

/// The test above can only fail if a window that is too small really does give
/// other nodes: with the margin cut to 12, the rock's mountains must differ.
#[test]
fn a_window_of_12_nodes_is_not_enough_with_rock() {
    let mut differed = [0usize; 2];
    for seed in SEEDS {
        let mut b = rocky(seed);
        for (i, level) in [2usize, 3].into_iter().enumerate() {
            for (rx, rz) in mountain_regions(seed, level, 4) {
                let x = b.build(level, rx, rz, 12);
                let y = b.build(level, rx, rz, MARGIN[level] + 8);
                differed[i] += (x.to_bytes() != y.to_bytes()) as usize;
            }
        }
    }
    eprintln!("regions that a window of 12 gets wrong, map levels 2 and 3: {differed:?}");
    assert!(differed[0] > 0 && differed[1] > 0, "{differed:?}");
}

/// Which margin the faults need on map level 3: the regions of the mountains,
/// built from windows of 24 to 48 nodes and compared with one of 56.
#[test]
#[ignore = "an experiment: prints the margin the faults need"]
fn what_margin_the_faults_need() {
    for seed in SEEDS {
        let mut b = rocky(seed);
        for level in [2usize, 3] {
            for (rx, rz) in mountain_regions(seed, level, 6) {
                let want = b.build(level, rx, rz, 56).to_bytes();
                let wrong: Vec<usize> = [16usize, 20, 24, 28, 32, 40, 48]
                    .into_iter()
                    .filter(|&m| b.build(level, rx, rz, m).to_bytes() != want)
                    .collect();
                eprintln!(
                    "seed {seed} level {level} region {rx} {rz}: windows that differ {wrong:?}"
                );
            }
        }
    }
}
