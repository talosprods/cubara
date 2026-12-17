//! The ranges and plateau rings of [`RangeSteepness`] (`docs/PHASE3_ARCHITECTURE.md`
//! §12.4, issue #351 decisions 1, 2 and 12), each over three seeds.
//!
//! The ranges are the prototype's, value for value: the oracle comparison that
//! proves it is run outside the tests (a dump of every site against the
//! prototype's) and its result is pinned here as fingerprints. The plateau rings
//! are not comparable (a function of their cell here, a table there), so they are
//! pinned by what they must be: on land, flat inside, the same from any side.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use super::check::{downhill, sites};
use super::node::flag;
use super::steepness::{Plateau, RangeNear};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

/// The memory of a computation that covers one place only: every other place
/// takes the shared path, and must give the same answer.
fn near(s: &RangeSteepness) -> RangeNear {
    s.near([0.0, 0.0], [0.0, 0.0])
}

fn builder(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::new(seed))
}

/// The first `count` plateaus of `seed` in the cells around the origin, nearest
/// cell first, with the cell they came from.
fn plateaus(s: &RangeSteepness, count: usize) -> Vec<((i64, i64), Plateau)> {
    let mut cells: Vec<(i64, i64)> = (-6..6).flat_map(|j| (-6..6).map(move |i| (i, j))).collect();
    cells.sort_by_key(|&(i, j)| (i * i + j * j, j, i));
    cells
        .into_iter()
        .filter_map(|c| s.plateau(c.0, c.1).map(|p| (c, p)))
        .take(count)
        .collect()
}

/// `n` unit vectors round the circle, counter-clockwise from east, by halving
/// the angle between the four axes with `sqrt` alone (no trigonometry in this
/// module). `n` is 4 times a power of two.
fn circle(n: usize) -> Vec<(f64, f64)> {
    let mut points: Vec<(f64, f64)> = vec![(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    while points.len() < n {
        let mut next = Vec::with_capacity(points.len() * 2);
        for (k, &a) in points.iter().enumerate() {
            let b = points[(k + 1) % points.len()];
            let (mx, mz) = (a.0 + b.0, a.1 + b.1);
            let l = (mx * mx + mz * mz).sqrt();
            next.push(a);
            next.push((mx / l, mz / l));
        }
        points = next;
    }
    assert_eq!(points.len(), n);
    points
}

/// The place on the ring of `p` in direction `dir` (a unit vector): where the ring's
/// weight is highest along the ray from the centre, in blocks.
fn ring_point(s: &RangeSteepness, p: &Plateau, dir: (f64, f64)) -> (f64, f64) {
    let (dx, dz) = dir;
    let reach = 1.8 * p.radius * 1000.0;
    let here = s.near(
        [p.cx * 1000.0 - reach, p.cz * 1000.0 - reach],
        [p.cx * 1000.0 + reach, p.cz * 1000.0 + reach],
    );
    let mut best = (0.0, p.cx * 1000.0, p.cz * 1000.0);
    let mut d = 0.5 * p.radius;
    while d < 1.7 * p.radius {
        let (x, z) = ((p.cx + d * dx) * 1000.0, (p.cz + d * dz) * 1000.0);
        let w = s.ring_weight(&here, x, z);
        if w > best.0 {
            best = (w, x, z);
        }
        d += 0.05;
    }
    assert!(
        best.0 > 0.99,
        "no ring found in direction {dir:?}: {best:?}"
    );
    (best.1, best.2)
}

/// The regions of every map level around a place, in blocks.
fn regions_at(x: f64, z: f64) -> Vec<(usize, i64, i64)> {
    SPACING
        .iter()
        .enumerate()
        .map(|(level, sp)| {
            let r = REGION_NODES as f64 * sp;
            (level, (x / r).floor() as i64, (z / r).floor() as i64)
        })
        .collect()
}

/// The sites of the maps (a coast, inland, a basin) and, on every seed, the
/// regions the rings of the first two plateaus run through, in two directions each.
fn ranges_and_ring_sites(
    seed: u64,
    b: &mut RegionBuilder<RangeSteepness>,
) -> Vec<(usize, i64, i64)> {
    let mut out = sites(b);
    let s = RangeSteepness::new(seed);
    for (_, p) in plateaus(&s, 2) {
        for dir in [(1.0, 0.0), (-1.0, 0.0)] {
            let (x, z) = ring_point(&s, &p, dir);
            out.extend(regions_at(x, z));
        }
    }
    out
}

#[test]
fn the_same_nodes_from_two_windows_with_ranges_and_rings() {
    for seed in SEEDS {
        let mut b = builder(seed);
        for (level, rx, rz) in ranges_and_ring_sites(seed, &mut b) {
            let a = b.build(level, rx, rz, MARGIN[level]);
            let c = b.build(level, rx, rz, MARGIN[level] + 8);
            assert!(
                a.to_bytes() == c.to_bytes(),
                "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other nodes"
            );
        }
    }
}

/// Map level 3 regions beside a plateau's ring that a window of the plain land's
/// 16 nodes gets wrong: found by building 96 ring regions on three seeds with 12 to
/// 32 nodes of margin and comparing each with 40 (16 differs in three of them,
/// 20 in one; 24 in none). As `(seed, region x, region z)`.
const RING_REGIONS_THAT_NEED_THE_MARGIN: [(u64, i64, i64); 3] =
    [(2000, -176, 289), (1000, -151, -299), (2000, 362, 100)];

#[test]
fn a_ring_needs_a_margin_of_more_than_16_nodes_on_map_level_3() {
    let mut short = 0;
    for (seed, rx, rz) in RING_REGIONS_THAT_NEED_THE_MARGIN {
        let mut b = builder(seed);
        let used = b.build(3, rx, rz, MARGIN[3]).to_bytes();
        assert!(
            used == b.build(3, rx, rz, 40).to_bytes(),
            "seed {seed} region {rx} {rz}: the used margin of {} nodes is not enough",
            MARGIN[3]
        );
        short += (b.build(3, rx, rz, 16).to_bytes() != used) as usize;
    }
    assert!(
        short >= 2,
        "a margin of 16 was enough in all but {short} of the regions"
    );
}

/// What a ring's steepness is: the table's `BAND` times the local variation
/// (0.72 to 1.28), or a range's if that is steeper, at the ring's edge.
#[test]
fn a_ring_is_as_steep_as_the_table_says() {
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        for (_, p) in plateaus(&s, 4) {
            for k in 0..8 {
                let (x, z) = ring_point(&s, &p, circle(8)[k]);
                for level in 0..LEVELS {
                    let v = s.steep(&near(&s), level, x, z, 1.0);
                    let top = 1.28 * steepness::BAND[level].max(steepness::YOUNG[level]);
                    assert!(
                        v >= 0.99 * 0.72 * steepness::BAND[level] && v <= top + 1e-12,
                        "seed {seed} level {level}: {v} not within 0.72 to 1.28 of {}",
                        steepness::BAND[level]
                    );
                }
            }
        }
    }
}

#[test]
fn every_node_is_lower_than_the_one_above_it_with_ranges_and_rings() {
    let mut land = 0;
    for seed in SEEDS {
        let mut b = builder(seed);
        for (level, rx, rz) in ranges_and_ring_sites(seed, &mut b) {
            let r = REGION_NODES as i64;
            let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
            land += report.land;
            assert_eq!(
                report.uphill + report.stuck + report.looped,
                0,
                "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
            );
        }
    }
    assert!(land > 50_000, "the sites must hold land: {land}");
}

/// The fingerprints of regions of the ranges alone (the prototype's `relief`
/// with its plateau table empty), seed 1000: one per map level at each of the
/// three places of [`sites`] under the ranges. Each of these regions was
/// compared with the prototype's dump byte for byte when they were pinned (the
/// pull request says how); a change is a change of every world.
const PINNED_RANGES: [(usize, i64, i64, u64); 12] = [
    (0, 0, 0, 0x21e8301d3d9b6875),
    (1, 0, 0, 0x0ec7f6a622de9449),
    (2, 0, 0, 0x9ee180021bc8ae8d),
    (3, 0, 0, 0x90b8b683ee06d830),
    (0, -1, 0, 0x5d93c02a30af1fbc),
    (1, -1, 0, 0x0e4b5c9ed81ebb16),
    (2, -1, 1, 0x9151a9643429b7e1),
    (3, -8, 15, 0x3aec0c443a3a84ed),
    (0, 0, 0, 0x21e8301d3d9b6875),
    (1, 7, 1, 0xc4e5fbde158feb15),
    (2, 59, 9, 0x3afb3a35af53e455),
    (3, 473, 77, 0x3714a6363d8e91a9),
];

#[test]
fn a_region_of_ranges_is_the_same_on_every_system() {
    let mut b = RegionBuilder::new(1000, RangeSteepness::ranges_only(1000));
    let found = sites(&mut b);
    assert_eq!(found.len(), PINNED_RANGES.len());
    for (&(level, rx, rz), pinned) in found.iter().zip(PINNED_RANGES) {
        assert_eq!(
            (level, rx, rz),
            (pinned.0, pinned.1, pinned.2),
            "the places moved"
        );
        let f = b.region(level, rx, rz).fingerprint();
        assert_eq!(f, pinned.3, "map level {level} region {rx} {rz}: {f:#018x}");
    }
}

/// Ranges are places where the land may be steeper, never gentler; a plateau's
/// ring too. And plain land where neither is.
#[test]
fn ranges_and_rings_only_add_steepness() {
    for seed in SEEDS {
        let full = RangeSteepness::new(seed);
        let ranges = RangeSteepness::ranges_only(seed);
        let plain = PlainSteepness::new(seed);
        let (mut steeper, mut rings, mut equal) = (0, 0, 0);
        for k in 0..4000i64 {
            let h = hashing::hash(seed + 5, k, 1);
            let (x, z) = (
                (hashing::lo01(h) - 0.5) * 2_000_000.0,
                (hashing::hi01(h) - 0.5) * 2_000_000.0,
            );
            for level in 0..LEVELS {
                let (a, b, c) = (
                    plain.steep(&(), level, x, z, 0.3),
                    ranges.steep(&near(&ranges), level, x, z, 0.3),
                    full.steep(&near(&full), level, x, z, 0.3),
                );
                assert!(
                    b >= a,
                    "seed {seed} {x} {z}: a range is gentler than plain land"
                );
                assert!(
                    c >= a,
                    "seed {seed} {x} {z}: a plateau is gentler than plain land"
                );
                if level == 0 {
                    steeper += (b > a) as usize;
                    rings += (c > b) as usize;
                    equal += (b == a) as usize;
                }
            }
        }
        assert!(
            steeper > 400,
            "seed {seed}: ranges cover too little: {steeper}"
        );
        assert!(
            equal > 400,
            "seed {seed}: plain land covers too little: {equal}"
        );
        assert!(rings > 0, "seed {seed}: no ring in 4,000 places");
    }
}

/// The range's level is the table's: where the range weight is one and the age
/// is full, the steepness is the young value times the variation (0.72..1.28).
#[test]
fn a_young_range_is_as_steep_as_the_table_says() {
    for seed in SEEDS {
        let s = RangeSteepness::ranges_only(seed);
        let (mut found, mut hi) = (0, 0.0f64);
        for k in 0..200_000i64 {
            let h = hashing::hash(seed + 6, k, 2);
            let (x, z) = (
                (hashing::lo01(h) - 0.5) * 3_000_000.0,
                (hashing::hi01(h) - 0.5) * 3_000_000.0,
            );
            if s.range_weight(&near(&s), x, z) > 0.999 {
                found += 1;
                for level in 0..LEVELS {
                    let v = s.steep(&near(&s), level, x, z, 1.0);
                    assert!(
                        v >= 0.99 * 0.72 * steepness::OLD[level]
                            && v <= 1.28 * steepness::YOUNG[level] + 1e-12,
                        "seed {seed}: {v} outside the table of level {level}"
                    );
                    if level == 0 {
                        hi = hi.max(v / steepness::YOUNG[0]);
                    }
                }
            }
        }
        assert!(found > 100, "seed {seed}: {found} range places");
        assert!(
            hi > 1.0,
            "seed {seed}: no young range reaches its table: {hi}"
        );
    }
}

#[test]
fn a_basin_does_not_start_in_a_range_or_on_a_ring() {
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        let (mut denied, mut allowed) = (0, 0);
        for k in 0..20_000i64 {
            let h = hashing::hash(seed + 7, k, 3);
            let (x, z) = (
                (hashing::lo01(h) - 0.5) * 1_000_000.0,
                (hashing::hi01(h) - 0.5) * 1_000_000.0,
            );
            let ok = s.allows_basin(&near(&s), x, z);
            if s.range_weight(&near(&s), x, z) > 0.12 || s.ring_weight(&near(&s), x, z) > 0.05 {
                assert!(!ok, "seed {seed}: a basin may start in a range at {x} {z}");
                denied += 1;
            } else {
                assert!(ok);
                allowed += 1;
            }
        }
        assert!(denied > 500 && allowed > 5000, "{denied} {allowed}");
    }
}

#[test]
fn a_plateau_ring_lies_on_land() {
    let mut seen = 0;
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        let field = LandField::new(seed);
        for (_, p) in plateaus(&s, 6) {
            for &dir in &circle(32) {
                let (x, z) = ring_point(&s, &p, dir);
                let c = field.sample(x, z).0;
                assert!(
                    c > 0.0,
                    "seed {seed}: the ring is in the sea at {x} {z}: {c}"
                );
                seen += 1;
            }
        }
    }
    assert!(seen >= 3 * 6 * 32, "the test must see plateaus: {seen}");
}

#[test]
fn a_plateau_is_a_function_of_its_cell() {
    for seed in SEEDS {
        let first = RangeSteepness::new(seed);
        // A second object that has been asked about far-away places first.
        let warm = RangeSteepness::new(seed);
        for k in 0..50 {
            let _ = warm.steep(
                &near(&warm),
                0,
                k as f64 * 400_000.0,
                -k as f64 * 300_000.0,
                0.3,
            );
        }
        let mut found = 0;
        for j in -8..8 {
            for i in -8..8 {
                let (a, b) = (first.plateau(i, j), warm.plateau(i, j));
                assert_eq!(a, b, "seed {seed}: cell {i} {j}");
                found += a.is_some() as usize;
            }
        }
        // Not a table: the cells far outside the prototype's table of 4,700 km
        // have them too.
        let far = (200..216)
            .filter(|&i| first.plateau(i, -300).is_some())
            .count();
        assert!(found > 8, "seed {seed}: {found} plateaus in 256 cells");
        assert!(far > 0, "seed {seed}: no plateau 46,000 km out");
        // The same ring from any side: the steepness at one place does not depend
        // on which cell asked first.
        let mut order: Vec<(f64, f64)> = vec![];
        for (_, p) in plateaus(&first, 3) {
            for k in 0..8 {
                order.push(ring_point(&first, &p, circle(8)[k]));
            }
        }
        let forward: Vec<f64> = order
            .iter()
            .map(|&(x, z)| first.steep(&near(&first), 1, x, z, 0.4))
            .collect();
        let cold = RangeSteepness::new(seed);
        let backward: Vec<f64> = order
            .iter()
            .rev()
            .map(|&(x, z)| cold.steep(&near(&cold), 1, x, z, 0.4))
            .collect();
        for (f, b) in forward.iter().zip(backward.iter().rev()) {
            assert_eq!(f.to_bits(), b.to_bits(), "seed {seed}");
        }
    }
}

/// A ring that runs across the border of two 230 km cells has no seam: the
/// plateau of one cell is read from the other.
#[test]
fn a_ring_has_no_seam_where_it_crosses_a_cell_border() {
    let mut crossings = 0;
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        for (_, p) in plateaus(&s, 40) {
            // Walk the ring in steps of 200 blocks; at each step the neighbour
            // must differ by no more than the ring's slope allows (1 per 6.5 km,
            // at most 1.5 times that for the smoothstep).
            let mut last: Option<(f64, f64, (i64, i64))> = None;
            for &dir in &circle(512) {
                let (x, z) = ring_point(&s, &p, dir);
                let cell = (
                    (x / 1000.0 / steepness::PLATEAU_CELL_KM).floor() as i64,
                    (z / 1000.0 / steepness::PLATEAU_CELL_KM).floor() as i64,
                );
                let w = s.ring_weight(&near(&s), x, z);
                if let Some((_, lw, lc)) = last {
                    if lc != cell {
                        crossings += 1;
                        assert!(
                            (w - lw).abs() < 0.05,
                            "seed {seed}: the ring jumps {lw} -> {w} at a cell border"
                        );
                    }
                }
                last = Some((x, w, cell));
            }
        }
    }
    assert!(crossings > 0, "no ring crossed a cell border");
}

/// The inside of a plateau is flat: the nodes of map level 3 (32 blocks apart)
/// inside the ring differ by at most 120 blocks in any square of 512 blocks.
/// The plateau's height is recorded, not asserted (it is no longer a design
/// number).
#[test]
fn a_plateau_is_flat_inside() {
    let mut squares = 0;
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        let mut b = builder(seed);
        for (_, p) in plateaus(&s, 2) {
            let mut heights = vec![];
            // The centre, and three places half way out.
            for (fx, fz) in [(0.0, 0.0), (0.45, 0.0), (-0.3, 0.3), (0.0, -0.45)] {
                let (x, z) = (
                    (p.cx + fx * p.radius) * 1000.0,
                    (p.cz + fz * p.radius) * 1000.0,
                );
                // Inside means clear of the ring.
                assert_eq!(
                    s.ring_weight(&near(&s), x, z),
                    0.0,
                    "seed {seed}: not inside {fx} {fz}"
                );
                let r = REGION_NODES as f64 * SPACING[3];
                let region = b.region(3, (x / r).floor() as i64, (z / r).floor() as i64);
                let g = &region.grid;
                if g.nodes
                    .iter()
                    .any(|n| n.flags & (flag::SEA | flag::BAD) != 0)
                {
                    continue; // an inland sea: not land to measure
                }
                let n = REGION_NODES;
                let at = |i: usize, j: usize| g.height_256(j * n + i) as f64 / 256.0;
                // Squares of 512 blocks: 16 nodes a side, the nodes at 32 blocks.
                let mut worst = 0.0f64;
                for j0 in (0..n - 16).step_by(4) {
                    for i0 in (0..n - 16).step_by(4) {
                        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
                        for j in j0..=j0 + 15 {
                            for i in i0..=i0 + 15 {
                                lo = lo.min(at(i, j));
                                hi = hi.max(at(i, j));
                            }
                        }
                        worst = worst.max(hi - lo);
                        squares += 1;
                    }
                }
                assert!(
                    worst <= 120.0,
                    "seed {seed}: relief {worst} in 512 blocks inside a plateau"
                );
                heights.push(at(n / 2, n / 2));
            }
            eprintln!(
                "seed {seed}: plateau at {:.0} {:.0} km, radius {:.1} km, height at the places measured {:?}",
                p.cx, p.cz, p.radius, heights
            );
        }
    }
    assert!(squares > 1000, "the test must see plateaus: {squares}");
}

/// The first three plateaus of each seed (nearest cell first), as the bits of centre
/// and radius in km: a change here moves every plateau of every world.
const PINNED_PLATEAUS: [(u64, (i64, i64), [u64; 3]); 9] = [
    (
        1000,
        (0, -2),
        [0x4061865ccc7dc000, 0xc075708429606000, 0x403b8eadc4340000],
    ),
    (
        1000,
        (1, -2),
        [0x40750572aa39e000, 0xc0786faaa2cca000, 0x40384219c8a10000],
    ),
    (
        1000,
        (0, 3),
        [0x4060ed4ae780c000, 0x40873987c64c2001, 0x404050f7e8ae8000],
    ),
    (
        2000,
        (1, -1),
        [0x4078193780235fff, 0xc0655b436dc44000, 0x403c88ce0a900000],
    ),
    (
        2000,
        (2, 1),
        [0x40827ae6e6ab7000, 0x4073a9bf4923e000, 0x4042611b38ee0000],
    ),
    (
        2000,
        (-2, 2),
        [0xc0766c0f07b14000, 0x4081a3755b6a8001, 0x403f8c59e3c40000],
    ),
    (
        3000,
        (2, 0),
        [0x4082de1b2e324001, 0x4055d39077448001, 0x404156a20a9e0000],
    ),
    (
        3000,
        (-2, -1),
        [0xc0797b887463e000, 0xc066e0a049cd8001, 0x4040ff73a8128000],
    ),
    (
        3000,
        (2, -1),
        [0x4080a786ebfc1000, 0xc05ea1cd68800002, 0x4040905456238000],
    ),
];

#[test]
fn the_plateaus_are_the_same_on_every_system() {
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        let found = plateaus(&s, 3);
        let pinned: Vec<_> = PINNED_PLATEAUS.iter().filter(|p| p.0 == seed).collect();
        assert_eq!(found.len(), pinned.len());
        for ((cell, p), pin) in found.iter().zip(pinned) {
            assert_eq!(*cell, pin.1, "seed {seed}");
            let bits = [p.cx.to_bits(), p.cz.to_bits(), p.radius.to_bits()];
            assert_eq!(bits, pin.2, "seed {seed} cell {cell:?}: {p:?}");
        }
    }
}

/// What a computation remembers is a speed and never a result: the same steepness
/// from a memory over the places asked, one that covers one place only, and one
/// made for somewhere else.
#[test]
fn a_remembered_area_never_changes_an_answer() {
    for seed in SEEDS {
        let s = RangeSteepness::new(seed);
        let wide = s.near([-600_000.0, -600_000.0], [600_000.0, 600_000.0]);
        let little = near(&s);
        let elsewhere = s.near([9_000_000.0, 0.0], [9_500_000.0, 500_000.0]);
        let mut rings = 0;
        for k in 0..6000i64 {
            let h = hashing::hash(seed + 8, k, 4);
            // Inside the wide memory for most, outside it for a quarter.
            let span = if k % 4 == 0 { 2_000_000.0 } else { 1_000_000.0 };
            let (x, z) = (
                (hashing::lo01(h) - 0.5) * span,
                (hashing::hi01(h) - 0.5) * span,
            );
            for level in [0, 2] {
                let a = s.steep(&wide, level, x, z, 0.3);
                assert_eq!(a.to_bits(), s.steep(&little, level, x, z, 0.3).to_bits());
                assert_eq!(a.to_bits(), s.steep(&elsewhere, level, x, z, 0.3).to_bits());
            }
            rings += (s.ring_weight(&wide, x, z) > 0.0) as usize;
        }
        assert!(rings > 20, "seed {seed}: the test must see rings: {rings}");
    }
}

/// One reading of the land gives what two readings gave: the steepness of
/// every level and the fold, to the bit, on the ribbons of the ranges and off
/// them (where the fold is 0 before the rest of the relief is read).
#[test]
fn one_reading_of_the_land_gives_the_steepness_and_the_fold_of_two() {
    let (mut on, mut off) = (0, 0);
    for seed in SEEDS {
        for s in [
            RangeSteepness::new(seed),
            RangeSteepness::new(seed).with_rock(),
        ] {
            let n = near(&s);
            for k in 0..600 {
                let (x, z) = (
                    (k * 7919 % 4001) as f64 * 997.0 - 2_000_000.0,
                    (k * 104_729 % 3989) as f64 * 1013.0 - 2_000_000.0,
                );
                let relief = s.relief_at(&n, x, z);
                for level in 0..LEVELS {
                    for coast in [0.0, 0.004, 0.3] {
                        assert_eq!(
                            s.steep_from(&n, &relief, level, x, z, coast).to_bits(),
                            s.steep(&n, level, x, z, coast).to_bits(),
                            "steep {seed} {k} level {level}"
                        );
                    }
                    assert_eq!(
                        s.fold_from(&relief, level, x, z).to_bits(),
                        s.fold(&n, level, x, z).to_bits(),
                        "fold {seed} {k} level {level}"
                    );
                }
                if s.range_weight(&n, x, z) > 0.0 {
                    on += 1;
                } else {
                    off += 1;
                }
            }
        }
    }
    assert!(on > 100 && off > 100, "{on} places on a range, {off} off");
}
