//! The water of the maps (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353), each
//! property over three seeds.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use super::node::{flag, wet_state, NodeGrid, DX, DZ};
use super::water::{downstream, QEND, QSTART};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn ranges(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed))
}

fn rocky(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed).with_rock())
}

/// The three kinds of land the properties run on: plain ranges, and ranges with
/// rock layers.
fn lands() -> [(&'static str, fn(u64) -> RegionBuilder<RangeSteepness>); 2] {
    [("ranges", ranges), ("rock", rocky)]
}

/// The nodes of region `(rx, rz)` and the ring of nodes round it, with their water.
fn ring(b: &mut RegionBuilder<RangeSteepness>, level: usize, rx: i64, rz: i64) -> NodeGrid {
    let r = REGION_NODES as i64;
    b.patch(
        level,
        rx * r - 1,
        rz * r - 1,
        REGION_NODES + 2,
        REGION_NODES + 2,
    )
}

/// FNV-1a over the water of a region: for every node its water (zero unless wet)
/// as eight bytes and its state as one. What a pin below was taken from the
/// prototype's own dump with.
fn water_hash(region: &Region) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for j in 0..REGION_NODES as i16 {
        for i in 0..REGION_NODES as i16 {
            let (q, s) = region.water.get(i, j).map_or((0, 0), |n| (n.q, n.state));
            for b in q.to_le_bytes().into_iter().chain([s]) {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// `(seed, map level, rx, rz, hash)`: the prototype's water, region by region, on
/// its own climate (`worldmap dumpw`, `ENGINE=ranges FIXES=1`; hashed as
/// [`water_hash`] does). The same three places per seed as the pins of the maps
/// themselves, every map level.
const PROTOTYPE_PINS: [(u64, usize, i64, i64, u64); 23] = [
    (1000, 0, 0, 0, 0x33eabbff4eef6744),
    (1000, 1, 0, 0, 0xa56cb44eefc9fb3a),
    (1000, 2, 0, 0, 0x9f18e6eac8c5b715),
    (1000, 3, 0, 0, 0xc1931beaa10438dc),
    (1000, 0, -1, 0, 0xaa7729cc89f870e8),
    (1000, 1, -1, 0, 0x09f0180f97051fd0),
    (1000, 2, -1, 1, 0xca470d28a0bd34a5),
    (1000, 3, -8, 15, 0x0364f684defca485),
    (1000, 1, 7, 1, 0xf913a07c534b72ce),
    (1000, 2, 59, 9, 0x2857514b489b8a30),
    (1000, 3, 473, 77, 0x56f5de791bb6360e),
    (2000, 2, 0, 0, 0xc2f57d38ba895cce),
    (2000, 3, 7, 0, 0xb42c159d338e7734),
    (2000, 2, -2, 2, 0x55bdce6ac6358764),
    (2000, 3, -16, 23, 0x9f224c02745c0e8d),
    (2000, 2, 30, 3, 0x3be8f2e63c85021c),
    (2000, 3, 244, 28, 0x07136123eb8483af),
    (3000, 2, 0, 0, 0x3c04724aa876b99d),
    (3000, 3, 0, 0, 0x3d2584367d0c6fe3),
    (3000, 2, -3, -1, 0xf80695286c7b50db),
    (3000, 3, -24, -8, 0xe3c7bb37d35b7eff),
    (3000, 2, 7, 0, 0x2edb3621ffccdcba),
    (3000, 3, 61, 3, 0xe53479fbcf68f836),
];

#[test]
fn the_water_is_the_prototypes_on_the_prototypes_climate() {
    // The same numbers as the prototype's, node for node, in 23 regions of three
    // seeds and all four map levels (levels 0 and 1 of seed 1000 only, for the time), wet or dried up: the accumulation, the dry
    // land's loss, the hysteresis, the parent's water along its lines, the
    // order of the arms. (The climate is the prototype's own here, so that a
    // difference could only be the water's.)
    for (seed, level, rx, rz, want) in PROTOTYPE_PINS {
        let mut b = ranges(seed).with_prototype_climate();
        let got = water_hash(&b.region(level, rx, rz));
        assert_eq!(
            got, want,
            "seed {seed}, map level {level}, region {rx} {rz}: {got:#018x}"
        );
    }
}
