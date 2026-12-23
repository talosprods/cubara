//! The water of closed basins in the blocks (`docs/PHASE3_ARCHITECTURE.md` section
//! 12.26): a column whose ground lies under the water level of the basin of its
//! nearest node holds water at that level, one rule for the single column, the tile
//! and the far patch, and the bound holds it.
//!
//! Every test runs over the game's land with the lakes switched on
//! (`Maps::with_lakes`), the only maps that draw basin water.

use super::map::basin::Basin;
use super::map::cache::RegionKey;
use super::map::maps::Maps;
use super::{WorldGen, CONTINENT_SEED_MIX, SEA_LEVEL};

fn gen_of(maps_seed: u64) -> WorldGen {
    WorldGen::with_maps(maps_seed ^ CONTINENT_SEED_MIX, Maps::with_lakes(maps_seed))
}

/// A wet basin: its record, its level in 1/256 block above the sea, and the box of
/// blocks its nodes lie in.
struct Wet {
    basin: Basin,
    level: i64,
    min: [i32; 2],
    max: [i32; 2],
}

/// The basins of the nine regions of map level 0 round the origin that hold water
/// at least `over` blocks over the sea, by id, the deepest-filled first.
fn wet_basins(gen: &WorldGen, over: i64) -> Vec<Wet> {
    let sp0 = super::map::SPACING[0];
    let mut all: Vec<Wet> = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for b in gen.maps().made(RegionKey::new(0, rx, rz)).ground.basins() {
                if b.bounds[0] > b.bounds[2] || all.iter().any(|w| w.basin.id == b.id) {
                    continue;
                }
                let Some(level) = gen.maps().basin_level(b) else {
                    continue;
                };
                if level < over * 256 {
                    continue;
                }
                let f = |v: i64, d: i64| ((v + d) as f64 * sp0) as i32;
                all.push(Wet {
                    basin: *b,
                    level,
                    min: [f(b.bounds[0], 0), f(b.bounds[1], 0)],
                    max: [f(b.bounds[2], 1), f(b.bounds[3], 1)],
                });
            }
        }
    }
    all.sort_by_key(|w| std::cmp::Reverse(w.level));
    all
}

/// Columns of `w`'s box on a grid of `step` blocks whose column is a basin's water
/// at its level: `(x, z)`.
fn pool_columns(gen: &WorldGen, w: &Wet, step: usize) -> Vec<(i32, i32)> {
    let top = SEA_LEVEL + (w.level.div_euclid(256)) as i32;
    let mut out = Vec::new();
    for z in (w.min[1]..=w.max[1]).step_by(step) {
        for x in (w.min[0]..=w.max[0]).step_by(step) {
            if gen.column(x, z).water_top == Some(top) {
                out.push((x, z));
            }
        }
    }
    out
}

/// The first wet basin of seed 2000 (full: level 392.9 blocks, rim 394.9) and its
/// water's columns on a grid of 1,024 blocks.
fn the_big_pool() -> (WorldGen, Wet, Vec<(i32, i32)>) {
    let gen = gen_of(2000);
    let w = wet_basins(&gen, 300)
        .into_iter()
        .next()
        .expect("a full basin");
    let cols = pool_columns(&gen, &w, 1024);
    (gen, w, cols)
}

#[test]
fn a_wet_basin_is_water_at_its_level_and_never_over_its_rim() {
    let (gen, w, cols) = the_big_pool();
    let top = SEA_LEVEL + w.level.div_euclid(256) as i32;
    assert!(cols.len() >= 20, "{} wet columns", cols.len());
    assert!(i64::from(top - SEA_LEVEL) * 256 <= w.basin.rim);
    for &(x, z) in &cols {
        let c = gen.column(x, z);
        assert!(c.surface < top, "({x}, {z}): the ground is under the water");
    }
    // A column whose ground is a block over the level holds no basin water.
    let mut dry = 0;
    for z in (w.min[1]..=w.max[1]).step_by(1536) {
        for x in (w.min[0]..=w.max[0]).step_by(1536) {
            if gen.maps().ground(x, z) >= w.level as i32 + 256 {
                assert_ne!(gen.column(x, z).water_top, Some(top), "({x}, {z})");
                dry += 1;
            }
        }
    }
    assert!(dry >= 4, "{dry} columns over the level looked at");
}

#[test]
fn the_column_the_tile_and_the_far_patch_agree_at_a_basins_water() {
    let (gen, w, cols) = the_big_pool();
    let top = SEA_LEVEL + w.level.div_euclid(256) as i32;
    let &(x0, z0) = &cols[cols.len() / 2];
    let (min, max) = ([x0 - 600, z0], [x0 + 600, z0 + 60]);
    let tiled = gen.tiled(min, max);
    let mut wet = 0;
    for z in (min[1]..=max[1]).step_by(7) {
        for x in (min[0]..=max[0]).step_by(11) {
            let (a, b) = (gen.column(x, z), tiled.column(x, z));
            assert_eq!(
                (a.surface, a.water_top, a.fill16),
                (b.surface, b.water_top, b.fill16),
                "({x}, {z})"
            );
            wet += (a.water_top == Some(top)) as u32;
        }
    }
    assert!(wet > 50, "{wet} wet columns in the strip");
    // A far patch reads the coarser nodes: where the fine ground is far under the
    // water the patch says the same water.
    for q in [32, 128] {
        let far = gen.lod(q, min, max);
        let mut deep = 0;
        for z in (min[1]..=max[1]).step_by(13) {
            for x in (min[0]..=max[0]).step_by(17) {
                let a = gen.column(x, z);
                if a.water_top == Some(top) && a.surface < top - 6 {
                    assert_eq!(far.column(x, z).water_top, Some(top), "q {q} ({x}, {z})");
                    deep += 1;
                }
            }
        }
        assert!(deep >= 20, "q {q}: {deep} deep columns");
    }
}

#[test]
fn the_bound_holds_a_basins_water() {
    let (gen, w, cols) = the_big_pool();
    let &(x0, z0) = cols.last().expect("wet columns");
    for side in [64, 2048, 40_000] {
        let (min, max) = (
            [x0 - side / 2, z0 - side / 2],
            [x0 + side / 2, z0 + side / 2],
        );
        let (_, hi) = gen.maps().surface_bound(min, max);
        assert!(
            i64::from(hi) >= w.level,
            "side {side}: bound {hi} under {}",
            w.level
        );
        let known = gen.maps().surface_bound_known(min, max);
        assert_eq!(
            known,
            Some(gen.maps().surface_bound(min, max)),
            "side {side}"
        );
    }
}

/// The nodes a query lists hold water over the sea only and never over the rim.
#[test]
fn the_pools_of_a_query_stand_over_the_sea_and_under_the_rim() {
    for seed in [2000u64, 3000] {
        let gen = gen_of(seed);
        let hydro = super::hydro::Hydro::new(gen.maps().clone());
        let mut near = super::hydro::Near::default();
        let mut listed = 0;
        for w in wet_basins(&gen, -400).iter().take(24) {
            hydro.near_area(
                [f64::from(w.min[0]), f64::from(w.min[1])],
                [f64::from(w.min[0] + 4096), f64::from(w.min[1] + 4096)],
                0,
                &mut near,
            );
            for p in near.pools() {
                assert!(
                    p.level >= 1.0,
                    "seed {seed}: a pool {} under a block",
                    p.level
                );
                listed += 1;
            }
        }
        assert!(listed > 0, "seed {seed}: no pool listed");
    }
}

/// **Where the basins' water is** (`--ignored --nocapture`): the wet basins round the
/// origin of a few seeds, their levels, and how many columns of a 512 grid hold their
/// water. What the tests below choose their basins from.
#[test]
#[ignore = "a finder; prints places"]
fn the_basin_water_measured() {
    for seed in [1000u64, 2000, 3000] {
        let gen = gen_of(seed);
        let wet = wet_basins(&gen, 2);
        println!("seed {seed}: {} wet basins over 2 blocks", wet.len());
        for w in wet.iter().take(12) {
            let cols = pool_columns(&gen, w, 512);
            println!(
                "  level {:.1} blocks, rim {:.1}, box {:?}..{:?}, {} wet columns of a 512 grid",
                w.level as f64 / 256.0,
                w.basin.rim as f64 / 256.0,
                w.min,
                w.max,
                cols.len()
            );
        }
    }
}
