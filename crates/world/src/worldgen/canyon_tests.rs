//! The canyon trial's checks (#535 canyons).

use super::*;

/// Over one wide and one narrow canyon's box: no column carries water more
/// than 2 above the ground next to it (a map river's water that kept its old
/// height over ground a canyon lowered). The canyon's own river is a block
/// under its floor and does not count.
#[test]
fn no_map_water_stands_over_lowered_ground() {
    let gen = WorldGen::new(crate::world::DEFAULT_SEED);
    let table = gen.maps().canyon_table([-6000, -6000], [6000, 24000]);
    assert!(table.iter().any(|c| !c.narrow) && table.iter().any(|c| c.narrow));
    let mut checked = 0;
    for narrow in [false, true] {
        let c = table
            .iter()
            .filter(|c| c.narrow == narrow)
            .max_by(|a, b| a.depth.total_cmp(&b.depth))
            .unwrap();
        let p = c.points[2];
        let (lo, hi) = (
            [p[0] as i32 - 700, p[1] as i32 - 700],
            [p[0] as i32 + 700, p[1] as i32 + 700],
        );
        let tile = gen.tiled(lo, hi);
        let (mut water, mut bad, mut own) = (0, 0, 0);
        for z in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let g = tile.ground_at(x, z);
                let Some(top) = g.water else { continue };
                // The canyon's own river is its floor's, a block under it.
                if tile.canyon_river(x, z).is_some() {
                    own += 1;
                    continue;
                }
                water += 1;
                let low = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .map(|&(dx, dz)| tile.ground_at(x + dx, z + dz).surface)
                    .min()
                    .unwrap();
                if top > low + 2 {
                    bad += 1;
                }
            }
        }
        eprintln!(
            "{}: {own} columns of its own river, {water} of other water, {bad} standing more than 2 above the ground beside",
            if narrow { "narrow" } else { "wide" }
        );
        assert_eq!(
            bad,
            0,
            "{} canyon: water over lowered ground",
            if narrow { "narrow" } else { "wide" }
        );
        assert!(own > 100, "the canyon's own river is in the box");
        checked += water;
    }
    let _ = checked;
}

/// The share of bare rock among the tops of a wide canyon's wall, per width of
/// the top (1 is level 0's column; 2 to 8 the cells of the coarse levels; 16
/// and 32 the far quads): every reader of a column's material reads the same
/// flag, so the shares agree within a few per cent. Printed per width.
#[test]
fn every_level_reads_the_same_bare_rock() {
    let gen = WorldGen::new(crate::world::DEFAULT_SEED);
    let table = gen.maps().canyon_table([-6000, -6000], [6000, 24000]);
    let c = table
        .iter()
        .filter(|c| !c.narrow)
        .max_by(|a, b| a.depth.total_cmp(&b.depth))
        .unwrap();
    let p = c.points[2];
    let (lo, hi) = (
        [p[0] as i32 - 640, p[1] as i32 - 640],
        [p[0] as i32 + 640, p[1] as i32 + 640],
    );
    let tile = gen.tiled(lo, hi);
    let mut shares = Vec::new();
    for w in [1, 2, 4, 8, 16, 32] {
        let (mut wall, mut stone) = (0u32, 0u32);
        let mut z = lo[1].div_euclid(w) * w;
        while z < hi[1] {
            let mut x = lo[0].div_euclid(w) * w;
            while x < hi[0] {
                let g = tile.ground_at(x + w / 2, z + w / 2);
                let ctop = f64::from(g.surface - SEA_LEVEL);
                // A wall: well under the land of the line, above its floor.
                if ctop < p[3] - 40.0 && ctop > p[2] + 20.0 && g.water.is_none() {
                    wall += 1;
                    let n = w.min(4);
                    let top = tile.column(x + w / 2, z + w / 2).top;
                    if tile.top_layer(x, z, w, n, top) == GroundLayer::Stone {
                        stone += 1;
                    }
                }
                x += w;
            }
            z += w;
        }
        let share = f64::from(stone) / f64::from(wall.max(1));
        eprintln!(
            "width {w}: {wall} wall tops, {:.1}% bare rock",
            100.0 * share
        );
        assert!(wall > 50, "width {w}: {wall} wall tops");
        shares.push(share);
    }
    let (lo_s, hi_s) = shares
        .iter()
        .fold((1.0f64, 0.0f64), |a, &s| (a.0.min(s), a.1.max(s)));
    assert!(hi_s - lo_s < 0.06, "the levels disagree: {shares:?}");
}

/// Merged with the far-land speed work (the tour branch): a far patch's
/// generator -- a tile for quads up to 16, a view that keeps its fits for the
/// wider ones on map level 3 -- must give the ground of `surface_height` (the
/// maps' ground for the wider quads, which have no river) at 2,000 columns over a wide canyon's box. A memory keyed without the canyon
/// would show here, as a column on the old plain ground.
#[test]
fn a_far_patch_reads_the_canyon_like_surface_height() {
    let gen = WorldGen::new(crate::world::DEFAULT_SEED);
    let table = gen.maps().canyon_table([-6000, -6000], [6000, 24000]);
    let c = table
        .iter()
        .filter(|c| !c.narrow)
        .max_by(|a, b| a.depth.total_cmp(&b.depth))
        .unwrap();
    let p = c.points[2];
    let (lo, hi) = (
        [p[0] as i32 - 640, p[1] as i32 - 640],
        [p[0] as i32 + 640, p[1] as i32 + 640],
    );
    for q in [16, 32, 128] {
        let far = gen.lod(q, lo, hi);
        let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ q as u64;
        let mut below = 0;
        for _ in 0..2000 {
            let mut next = || {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) as i32
            };
            let x = lo[0] + next().rem_euclid(hi[0] - lo[0] + 1);
            let z = lo[1] + next().rem_euclid(hi[1] - lo[1] + 1);
            // A tile (quad 16) is the ground itself, the canyon's own river
            // included. The wider quads are the maps' ground with the canyon
            // in it and no river (theirs to draw, #355): `Maps::ground`.
            let a = far.surface_height(x, z);
            let b = if q <= 16 {
                gen.surface_height(x, z)
            } else {
                SEA_LEVEL + gen.maps().ground(x, z).div_euclid(256)
            };
            assert_eq!(a, b, "quad {q}: column {x} {z}: far {a}, surface_height {b}");
            if f64::from(b - SEA_LEVEL) < p[3] - 40.0 {
                below += 1;
            }
        }
        eprintln!("quad {q}: 2000 columns equal, {below} of them well below the land of the line");
        assert!(below > 100, "the box holds the canyon");
    }
}
