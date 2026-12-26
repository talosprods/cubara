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
                    a.region(level, rx, rz).to_bytes_without_tilt(),
                    b.region(level, rx, rz).to_bytes_without_tilt(),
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

/// The shares of the mountain columns (range weight over 0.5) of a 6 km square whose
/// ground is steeper than each of `tans` over four blocks, asked at every 20th block.
pub(super) fn steep_shares<const K: usize>(
    maps: &super::maps::Maps,
    at: (i32, i32),
    tans: [f64; K],
) -> [f64; K] {
    const HALF: i32 = 3_000;
    const STEP: usize = 20;
    let (min, max) = ([at.0 - HALF, at.1 - HALF], [at.0 + HALF, at.1 + HALF]);
    let near = maps
        .steepness()
        .near(min.map(f64::from), max.map(f64::from));
    let view = maps.view(3, min, max.map(|v| v + 4));
    let g = |x: i32, z: i32| f64::from(view.ground_fit(x, z)) / 256.0;
    let (mut mountain, mut over) = (0u32, [0u32; K]);
    for z in (min[1]..max[1]).step_by(STEP) {
        for x in (min[0]..max[0]).step_by(STEP) {
            let range = maps.steepness();
            if range.range_weight(&near, f64::from(x), f64::from(z)) <= 0.5 {
                continue;
            }
            mountain += 1;
            let here = g(x, z);
            let (dx, dz) = (g(x + 4, z) - here, g(x, z + 4) - here);
            let slope = (dx * dx + dz * dz).sqrt() / 4.0;
            for (over, tan) in over.iter_mut().zip(tans) {
                *over += u32::from(slope > tan);
            }
        }
    }
    over.map(|n| f64::from(n) / f64::from(mountain.max(1)))
}

#[test]
fn cliffs_exist() {
    // In the mountains of each seed the share of columns over 45 degrees is at
    // least twice what it is without rock (the prototype, on its three squares:
    // 6.2, 0.1 and 0.0% before; 18.9, 13.8 and 11.9% after). An old range has
    // hardly any with rock either, and all of seed 3000's near the origin are
    // old: how many there are is asked of the three seeds together.
    let mut all = 0.0;
    for seed in SEEDS {
        let size = (REGION_NODES as f64 * SPACING[3]) as i32;
        let (plain, rock) = (
            super::maps::Maps::new(seed),
            super::maps::Maps::with_rock(seed),
        );
        let (mut a, mut b) = (0.0, 0.0);
        for (rx, rz) in mountain_regions(seed, 3, 2) {
            let at = (rx as i32 * size + size / 2, rz as i32 * size + size / 2);
            let [[was], [is]] = [&plain, &rock].map(|maps| steep_shares(maps, at, [1.0]));
            eprintln!("seed {seed} at {at:?}: over 45 degrees {was:.4} -> {is:.4}");
            (a, b) = (a + was / 2.0, b + is / 2.0);
        }
        assert!(b > 2.0 * a, "seed {seed}: {a} -> {b}");
        all += b / SEEDS.len() as f64;
    }
    assert!(all > 0.02, "{all} of the mountains over 45 degrees");
}

/// Fingerprints of regions with rock, pinned: integer climb, integer layers, only
/// `+ - * /`, `sqrt` and `floor` in the floats, so every system gets the same
/// bytes. (Rock regions carry the tilts; plain ones do not.)
#[test]
fn rock_regions_are_the_same_on_every_system() {
    let mut got = vec![];
    for seed in SEEDS {
        for level in [2usize, 3] {
            let (rx, rz) = mountain_regions(seed, level, 1)[0];
            got.push(rocky(seed).region(level, rx, rz).fingerprint());
        }
    }
    // Pinned anew for #357: the climb's hardest layers went from 2.8 to 2.2.
    let want: [u64; 6] = [
        0x7b2a0d8b14b917f3,
        0x2acb522eb4c0a62a,
        0x84b93a84a549d70f,
        0x92afac970e9fe412,
        0x650b237692d0712a,
        0xfdde1abf39c3fc3f,
    ];
    assert_eq!(got, want);
}

#[test]
fn the_folds_on_a_coarse_lattice_move_the_ground_by_less_than_a_block_and_a_tile_agrees() {
    // The fold of the tilt is made at the corners of 16-block cells and mixed
    // between (§12.15). The fit with the exact fold is the reference.
    let (mut worst, mut tile_off) = (0i32, 0u32);
    for seed in SEEDS {
        let (rx, rz) = mountain_regions(seed, 3, 1)[0];
        let size = (REGION_NODES as f64 * SPACING[3]) as i32;
        let (x0, z0) = (rx as i32 * size + size / 4, rz as i32 * size + size / 4);
        let maps = super::maps::Maps::with_rock(seed);
        let view = maps.view(3, [x0, z0], [x0 + 300, z0 + 300]);
        let tile = view.tile([x0, z0], [x0 + 300, z0 + 300]);
        for k in 0..2000i32 {
            let (x, z) = (x0 + (k % 50) * 6 + 1, z0 + (k / 50) * 7 + 2);
            worst = worst.max(
                (view.ground_fit(x - x.rem_euclid(4), z - z.rem_euclid(4))
                    - view.ground_fit_exact_fold(x - x.rem_euclid(4), z - z.rem_euclid(4)))
                .abs(),
            );
            tile_off += (tile.ground(x, z) != view.ground(x, z)) as u32;
        }
    }
    eprintln!("coarse fold: worst {worst} of 256 per block, tile off at {tile_off}");
    assert!(worst < 256, "the ground moved by {worst}/256 block");
    assert_eq!(tile_off, 0);
}

/// **The land keeps its height where a fault runs under it.** A fault throws the rock by up to
/// 300 blocks within 50, and the ground is fitted in the layers of the rock (§12.15): with the
/// nodes beyond the fault read in their own side's layers, level land beside a river had a
/// trench of up to 50 blocks along the fault, and beside that a ridge of up to 80. So nowhere
/// does the ground stand clear of all the nodes that it is made of.
#[test]
fn the_land_keeps_its_height_across_a_fault() {
    // Where it stood out most, and three giant canyons that a fault runs under.
    const PLACES: [(u64, [i32; 2]); 6] = [
        (crate::DEFAULT_SEED, [-69_428, 113_112]),
        (crate::DEFAULT_SEED, [102_756, 182_605]),
        (crate::DEFAULT_SEED, [181_800, 104_244]),
        (1, [-112_652, -10_122]),
        (2, [-33_015, 90_590]),
        (3, [-77_856, 110_769]),
    ];
    let mut out = vec![];
    for (world, [x0, z0]) in PLACES {
        let maps = maps::Maps::for_the_game(crate::worldgen::maps_seed(world));
        let view = maps.view(3, [x0 - 96, z0 - 96], [x0 + 96, z0 + 96]);
        let (mut under, mut over) = ((0.0f64, [0; 2]), (0.0f64, [0; 2]));
        for (x, z) in (-24..=24).flat_map(|i| (-24..=24).map(move |j| (x0 + 4 * i, z0 + 4 * j))) {
            let ground = f64::from(view.ground_fit(x, z)) / 256.0;
            let [low, high] = view.nodes_round(x, z);
            if low - ground > under.0 {
                under = (low - ground, [x, z]);
            }
            if ground - high > over.0 {
                over = (ground - high, [x, z]);
            }
        }
        println!(
            "world {world} {x0} {z0}: under every node {under:.1?}, over every node {over:.1?}"
        );
        out.extend(
            [under, over]
                .iter()
                .filter(|(by, _)| *by > 1.5)
                .map(|&o| (world, o)),
        );
    }
    assert!(
        out.is_empty(),
        "the ground stands clear of its nodes: {out:.1?}"
    );
}

/// **A node at sea carries the tilt of its rock, as the land beside it does.** The
/// plane through the nodes of a coast is fitted in the layers (§12.15): a node at sea
/// without a tilt reads there as land as high as the tilt, and the coast stood up in
/// pillars of 100 to 300 blocks (seen in a flight, 2026-12-17). So every node, at sea
/// or not, has the tilt the rock has at its own place: in the regions of the
/// mountains, where the folds are.
#[test]
fn a_node_at_sea_carries_the_tilt_of_its_rock() {
    let mut places = vec![];
    for seed in SEEDS {
        places.extend(
            mountain_regions(seed, 2, 6)
                .into_iter()
                .map(|r| (seed, 2, r)),
        );
    }
    let (mut sea, mut tilted) = (vec![], vec![]);
    for (seed, level, (rx, rz)) in places {
        let s = RangeSteepness::new(seed).with_rock();
        let region = rocky(seed).region(level, rx, rz);
        let (mut at_sea, mut with_tilt) = (0, 0);
        for n in &region.grid.nodes {
            let near = s.near([n.x, n.z], [n.x, n.z]);
            let rock = s.node(&near, level, n.x, n.z, 1.0).1;
            let is_sea = n.is_sea();
            assert_eq!(
                n.tilt, rock,
                "seed {seed}, level {level}, node {:.1} {:.1}, at sea {is_sea}",
                n.x, n.z
            );
            at_sea += is_sea as usize;
            with_tilt += (is_sea && rock.abs() > 8 * 256) as usize;
        }
        sea.push(at_sea);
        tilted.push(with_tilt);
    }
    println!("nodes at sea per region {sea:?}, tilted by more than 8 blocks {tilted:?}");
    assert!(
        tilted.iter().sum::<usize>() > 1_000,
        "too few nodes at sea with a tilt to lose: {tilted:?} of {sea:?}"
    );
}
