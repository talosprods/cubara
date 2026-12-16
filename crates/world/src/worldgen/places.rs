//! Places for the tests to stand on, **found by rule from the generator**, never
//! written down as coordinates: the maps put the sea, the mountains and the
//! cliffs wherever the seed says, so a test that wants dry land, a steep
//! flank or a coast asks for one and gets the nearest to the origin, in a fixed
//! order (rings of a lattice outward), the same on every machine.

use super::{WorldGen, SEA_LEVEL};

/// Columns of the lattice `step` blocks apart, in rings out from the origin
/// (up to `rings`), each ring in a fixed order.
pub(crate) fn rings(step: i32, rings: i32) -> impl Iterator<Item = (i32, i32)> {
    (0..=rings).flat_map(move |r| {
        (-r..=r).flat_map(move |k| {
            let cells = if r == 0 {
                vec![(0, 0)]
            } else {
                vec![(k, -r), (k, r), (-r, k), (r, k)]
            };
            cells
                .into_iter()
                .map(move |(i, j)| (i * step, j * step))
                .collect::<Vec<_>>()
        })
    })
}

/// How much the ground varies within 64 blocks of a column: the highest and
/// lowest of a 5 x 5 lattice of 16, apart.
pub(crate) fn relief(gen: &WorldGen, x: i32, z: i32) -> i32 {
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for dz in (-32..=32).step_by(16) {
        for dx in (-32..=32).step_by(16) {
            let h = gen.surface_height(x + dx, z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    hi - lo
}

/// Whether a column and the ground round it (a 64-block lattice of 9) is dry
/// land, `margin` above the sea.
pub(crate) fn is_inland(gen: &WorldGen, x: i32, z: i32, margin: i32) -> bool {
    (-64..=64).step_by(64).all(|dz| {
        (-64..=64)
            .step_by(64)
            .all(|dx| gen.surface_height(x + dx, z + dz) >= SEA_LEVEL + margin)
    })
}

/// The dry land nearest the origin that lies inland (a lattice of 64 blocks):
/// where a test that wants "ordinary ground" stands.
pub(crate) fn dry_land(gen: &WorldGen) -> (i32, i32) {
    rings(64, 4000)
        .find(|&(x, z)| is_inland(gen, x, z, 6))
        .expect("the seed has dry land")
}

/// The first place, nearest the origin on a lattice of `step`, whose ground
/// varies by at least `relief` within 64 blocks and which lies inland.
pub(crate) fn steep_place(gen: &WorldGen, step: i32, min_relief: i32) -> Option<(i32, i32)> {
    rings(step, 20_000 / step.max(1))
        .find(|&(x, z)| is_inland(gen, x, z, 6) && relief(gen, x, z) >= min_relief)
}

/// The first place, nearest the origin on a lattice of `step`, within `reach`
/// blocks of a coast: dry land beside sea (a column under the sea level
/// within `reach`).
pub(crate) fn shore(gen: &WorldGen, step: i32) -> (i32, i32) {
    rings(step, 4000)
        .find(|&(x, z)| {
            gen.surface_height(x, z) >= SEA_LEVEL
                && gen.surface_height(x, z) <= SEA_LEVEL + 12
                && [(32, 0), (-32, 0), (0, 32), (0, -32)]
                    .iter()
                    .any(|&(dx, dz)| gen.surface_height(x + dx, z + dz) < SEA_LEVEL)
        })
        .expect("the seed has a shore")
}
