//! The properties of the maps (`docs/PHASE3_ARCHITECTURE.md` §12.11, issue #350
//! part 1), each over three seeds, and the pinned fingerprints that make three
//! operating systems prove they agree bit for bit.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use super::basin::{pass_height, Basin};
use super::check::{basin_ways, downhill, sites};
use super::gradient::{clamp01, gradient_noise};
use super::steepness::{COAST_RAMP_KM, PLAIN};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

/// Ranges and old mountains, as the prototype's `relief` made them: much
/// steeper than the plain land, so the margins are tried where they are needed
/// most (they were proven with ranges, not on plains). A test double: the real
/// ranges are #351's.
#[derive(Clone, Copy)]
struct RangesForTest {
    seed: u64,
}

impl RangesForTest {
    const OLD: [f64; 4] = [0.012, 0.040, 0.12, 0.30];
    const YOUNG: [f64; 4] = [0.050, 0.165, 0.44, 0.88];

    fn smooth(x: f64) -> f64 {
        let t = clamp01(x);
        t * t * (3.0 - 2.0 * t)
    }

    /// (range weight, youth, plain roughness, local variation)
    fn relief(&self, x: f64, z: f64) -> (f64, f64, f64, f64) {
        let (s, qx, qz) = (self.seed, x / 1000.0, z / 1000.0);
        let wx = qx + 28.0 * gradient_noise(s + 31, qx / 110.0, qz / 110.0);
        let wz = qz + 28.0 * gradient_noise(s + 32, qx / 110.0, qz / 110.0);
        let (rx, rz) = (0.8 * wx - 0.6 * wz, 0.6 * wx + 0.8 * wz);
        let r = gradient_noise(s + 33, rx / 190.0, rz / 190.0)
            + 0.30 * gradient_noise(s + 34, wx / 62.0, wz / 62.0)
            + 0.12 * gradient_noise(s + 35, rx / 21.0, rz / 21.0)
            + 0.05 * gradient_noise(s + 36, wx / 8.0, wz / 8.0);
        let m = Self::smooth((1.0 - r.abs() / 0.27) * 1.25)
            * Self::smooth((gradient_noise(s + 37, rx / 430.0, rz / 430.0) + 0.25) / 0.4);
        let age = Self::smooth((gradient_noise(s + 38, rx / 520.0, rz / 520.0) + 0.28) / 0.5);
        let h = 0.5 + 0.5 * gradient_noise(s + 41, rx / 95.0, rz / 95.0);
        let v = 0.72 + 0.56 * (0.5 + 0.5 * gradient_noise(s + 42, wx / 26.0, wz / 26.0));
        (m, age, 0.45 + 1.5 * h * h, v)
    }
}

impl Steepness for RangesForTest {
    fn steep(&self, level: usize, x: f64, z: f64, coast: f64) -> f64 {
        let (m, age, hill, v) = self.relief(x, z);
        let plain = PLAIN[level] * hill;
        let range = (Self::OLD[level] + age * (Self::YOUNG[level] - Self::OLD[level])) * v;
        let s = plain + m * (range - plain).max(0.0);
        s * (0.25 + 0.75 * clamp01(coast * 130.0 / COAST_RAMP_KM[level]))
    }

    fn allows_basin(&self, x: f64, z: f64) -> bool {
        self.relief(x, z).0 <= 0.12
    }
}

fn plain(seed: u64) -> RegionBuilder<PlainSteepness> {
    RegionBuilder::new(seed, PlainSteepness::new(seed))
}

fn ranges(seed: u64) -> RegionBuilder<RangesForTest> {
    RegionBuilder::new(seed, RangesForTest { seed })
}

/// Region `(rx, rz)` of `level` made from the used margin and from `extra`
/// nodes more: the two must be the same bytes.
fn windows_differ<S: Steepness>(
    b: &mut RegionBuilder<S>,
    level: usize,
    rx: i64,
    rz: i64,
    margin_a: usize,
    margin_b: usize,
) -> bool {
    let a = b.build(level, rx, rz, margin_a);
    let c = b.build(level, rx, rz, margin_b);
    a.to_bytes() != c.to_bytes()
}

fn same_nodes_from_two_windows<S: Steepness>(make: impl Fn(u64) -> RegionBuilder<S>) {
    for seed in SEEDS {
        let mut b = make(seed);
        for (level, rx, rz) in sites(&mut b) {
            assert!(
                !windows_differ(&mut b, level, rx, rz, MARGIN[level], MARGIN[level] + 8),
                "seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other nodes"
            );
        }
    }
}

#[test]
fn the_same_nodes_from_two_windows() {
    same_nodes_from_two_windows(plain);
}

#[test]
fn the_same_nodes_from_two_windows_in_ranges() {
    same_nodes_from_two_windows(ranges);
}

/// The test above can only fail if a window that is too small really does give
/// other nodes: with the margin cut well below what is needed, it must.
#[test]
fn a_window_without_its_margin_gives_other_nodes() {
    let too_small = [4usize, 3, 2, 2];
    for level in 0..LEVELS {
        let mut differed = false;
        for seed in SEEDS {
            let mut b = ranges(seed);
            for (l, rx, rz) in sites(&mut b) {
                if l == level {
                    differed |= windows_differ(&mut b, l, rx, rz, too_small[l], MARGIN[l]);
                }
            }
        }
        assert!(
            differed,
            "map level {level}: a margin of {} nodes made no difference",
            too_small[level]
        );
    }
}

#[test]
fn every_node_is_lower_than_the_one_above_it() {
    let mut land = 0;
    for seed in SEEDS {
        let mut b = plain(seed);
        for (level, rx, rz) in sites(&mut b) {
            let r = REGION_NODES as i64;
            let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
            land += report.land;
            assert_eq!(
                report.uphill, 0,
                "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
            );
            assert_eq!(
                report.stuck, 0,
                "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
            );
            assert_eq!(
                report.looped, 0,
                "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
            );
        }
    }
    assert!(land > 50_000, "the sites must hold land: {land}");
}

#[test]
fn every_node_is_lower_than_the_one_above_it_in_ranges() {
    for seed in SEEDS {
        let mut b = ranges(seed);
        for (level, rx, rz) in sites(&mut b) {
            let r = REGION_NODES as i64;
            let report = downhill(&mut b, level, (rx * r, rz * r, rx * r + r, rz * r + r));
            assert_eq!(
                report.uphill + report.stuck + report.looped,
                0,
                "seed {seed}, level {level}, region {rx} {rz}: {report:?}"
            );
        }
    }
}

/// Where the rim of the coarsest map once let the land outside in on map level 1:
/// found by looking at about 700 basins on each of three seeds with the rim
/// allowance at zero, so these are the basins the property is most likely to
/// catch a change in (the seed, the level-0 region, and how far under its rim the
/// way in ran then: 5.4, 3.1 and 9.0 blocks).
const BASINS_THAT_LET_THE_OUTSIDE_IN: [(u64, (i64, i64)); 3] =
    [(4000, (-1, 0)), (4000, (-1, -1)), (5000, (-2, -1))];

#[test]
fn no_basin_floor_reaches_the_sea_below_its_rim() {
    let mut seen = 0;
    let mut check = |seed: u64, regions: &[(i64, i64)], limit: usize| {
        let mut b = plain(seed);
        let ways = basin_ways(&mut b, 1, regions, limit);
        for way in &ways {
            assert!(way.floor < 0.0, "a floor below the sea was asked for: {way:?}");
            assert!(
                way.below_rim() <= 0.0,
                "seed {seed}: the land outside gets in {:.2} blocks under the rim: {way:?}",
                way.below_rim()
            );
            assert!(way.spill > 0.0, "seed {seed}: a way in below sea level: {way:?}");
        }
        seen += ways.len();
    };
    for seed in SEEDS {
        check(seed, &[(0, 0), (-1, 0), (0, -1), (-1, -1)], 12);
    }
    for (seed, region) in BASINS_THAT_LET_THE_OUTSIDE_IN {
        check(seed, &[region], usize::MAX);
    }
    assert!(seen >= 60, "the test must see basins: {seen}");
}

#[test]
fn a_basin_deepens_in_order_and_leaves_its_rim_alone() {
    for k in 0..200u64 {
        let h = hashing::hash(7, k as i64, 3);
        let base = (hashing::lo01(h) * 80.0 * 256.0) as i64 + 30 * 256;
        let rim = base + 6 * 256 + (hashing::hi01(h) * 90.0 * 256.0) as i64;
        let mut b = Basin::started(h | 1, base);
        b.rim = rim;
        b.set_floor();
        assert!(b.floor <= base);
        assert_eq!(b.deepen(rim), rim);
        assert_eq!(b.deepen(rim + 5000), rim + 5000);
        assert_eq!(b.deepen(base), b.floor);
        let mut last = i64::MIN;
        for h in (base - 256..rim + 256).step_by(37) {
            let d = b.deepen(h);
            assert!(
                d >= last,
                "the order of the heights is kept: {h} -> {d} after {last}"
            );
            last = d;
        }
    }
}

#[test]
fn a_pass_is_at_least_the_higher_node_and_grows_with_the_cost() {
    for (a, b) in [(100i64, 400i64), (0, 0), (5000, 5200), (3000, 3000)] {
        // A cost that at least bridges the two heights, as an edge of a climb does.
        let mut last = i64::MIN;
        for cost in [(a - b).abs() as f64 / 256.0 + 0.5, 3.0, 9.0, 40.0] {
            let p = pass_height(a, b, cost);
            assert!(p >= a.max(b), "{p} under {a} {b}");
            assert!(p >= last, "a dearer edge has a lower pass");
            last = p;
        }
    }
}

#[test]
fn the_sea_share_is_the_one_the_constant_gives() {
    for seed in SEEDS {
        let field = LandField::new(seed);
        let (mut sea, mut total) = (0, 0);
        for j in -50..50 {
            for i in -50..50 {
                total += 1;
                // 60 km apart: 6,000 km on a side.
                if field.sample(i as f64 * 60_000.0, j as f64 * 60_000.0).0 < 0.0 {
                    sea += 1;
                }
            }
        }
        let share = sea as f64 / total as f64;
        assert!((0.38..0.52).contains(&share), "seed {seed}: {share}");
    }
}

#[test]
fn an_inland_sea_exists_where_the_rule_puts_one() {
    // On the real rule (the whole disc of 180 km around the centre on land) a
    // sea almost never comes up, which is why this forces one: a smaller disc (about 100 km).
    for seed in SEEDS {
        let field = LandField::with_inland_disc(seed, 6);
        let found = (-12..12)
            .flat_map(|j| (-12..12).map(move |i| (i, j)))
            .find_map(|(i, j)| field.inland_sea(i, j).map(|s| (i, j, s)));
        let (i, j, sea) = found.expect("a cell with the rule's conditions");
        let (x, z) = (sea.cx * 1000.0, sea.cz * 1000.0);
        let (c, inland) = field.sample(x, z);
        assert!(
            c < 0.0 && inland,
            "seed {seed}: the centre of {i} {j} is not an inland sea: {c}"
        );
        // Its floor: deeper than the sea.
        assert!(c < -0.01, "{c}");
        // Its rim is land (cut towards the sea, but above it).
        let (rim, _) = field.sample(x + 2.0 * sea.radius * 1000.0, z);
        assert!(rim > 0.0, "seed {seed}: the rim is not land: {rim}");
        // A function of its cell alone: a fresh field says the same.
        let fresh = LandField::with_inland_disc(seed, 6);
        assert_eq!(fresh.inland_sea(i, j), Some(sea));
        assert_eq!(fresh.sample(x, z), (c, inland));
    }
}

/// The fingerprints of regions of seed 1000, one per map level at each of three
/// places. Fixed here so that the three systems of the CI prove they agree bit
/// for bit; a change is a change of every world, and says so (`WORLDGEN_VERSION`).
/// Region fingerprints are FNV-1a of `Region::to_bytes`.
const PINNED: [(usize, i64, i64, u64); 12] = [
    // Near a coast.
    (0, 0, 0, 0xf2f1_0063_a4a5_3453),
    (1, 0, 0, 0xc7e7_8dd9_5773_79d3),
    (2, 0, 0, 0xc4a5_45ad_3b13_3dee),
    (3, 0, 0, 0x8644_b12f_5a9b_6379),
    // Well inland.
    (0, -1, 0, 0x766b_4a82_96b0_b21d),
    (1, -1, 0, 0x943b_b890_aeba_1ac0),
    (2, -1, 1, 0xe97d_1183_55a9_3a4e),
    (3, -8, 15, 0x16d6_896e_e543_892b),
    // At the first closed basin.
    (0, 0, 0, 0xf2f1_0063_a4a5_3453),
    (1, 0, 0, 0xc7e7_8dd9_5773_79d3),
    (2, 5, 5, 0x352f_f495_117e_9f01),
    (3, 42, 41, 0x59e7_6fc9_cfe8_0a0d),
];

#[test]
fn a_region_of_each_map_level_is_the_same_on_every_system() {
    let mut b = plain(1000);
    let found = sites(&mut b);
    assert_eq!(found.len(), PINNED.len());
    for (&(level, rx, rz), pinned) in found.iter().zip(PINNED) {
        assert_eq!(
            (level, rx, rz),
            (pinned.0, pinned.1, pinned.2),
            "the places moved"
        );
        let f = b.region(level, rx, rz).fingerprint();
        assert_eq!(f, pinned.3, "map level {level} region {rx} {rz}: {f:#018x}");
    }
}

#[test]
fn a_region_is_the_same_whatever_was_made_before_it() {
    // Purity: a builder that made other regions first, and one that did not.
    let mut warm = plain(2000);
    let found = sites(&mut warm);
    let mut cold = plain(2000);
    for &(level, rx, rz) in found.iter().rev() {
        assert_eq!(
            cold.region(level, rx, rz).to_bytes(),
            warm.region(level, rx, rz).to_bytes(),
            "map level {level} region {rx} {rz}"
        );
    }
}

#[test]
#[ignore]
fn debug_stuck() {
    let mut b = ranges(3000);
    let (level, rx, rz) = (3usize, 61i64, 3i64);
    let r = REGION_NODES as i64;
    let mut shown = 0;
    for z in rz * r - 8..rz * r + r + 8 {
        for x in rx * r - 8..rx * r + r + 8 {
            let n = b.node(level, x, z);
            if (n.flags & flag::BAD != 0
                || (n.down >= 8 && n.flags & (flag::SINK | flag::END | flag::SEA) == 0))
                && shown < 6
            {
                shown += 1;
                eprintln!(
                    "stuck {x} {z}: flags {} down {} h {} s {} area {} basin {} pos {:.1} {:.1}",
                    n.flags,
                    n.down,
                    n.key >> 20,
                    n.key & 0xfffff,
                    n.area,
                    n.basin,
                    n.x,
                    n.z
                );
                for d in 0..8 {
                    let m = b.node(level, x + node::DX[d], z + node::DZ[d]);
                    eprintln!(
                        "   d{d}: flags {} down {} h {} s {} area {}",
                        m.flags,
                        m.down,
                        m.key >> 20,
                        m.key & 0xfffff,
                        m.area
                    );
                }
            }
        }
    }
}
