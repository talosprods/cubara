//! Lakes in the blocks (`docs/PHASE3_ARCHITECTURE.md` section 12.19 item 10 and
//! 12.20, issue #353 part 2 and #354 decision 6): the water of a lake in the
//! columns and its floor, one rule for the single column, the tile and the
//! coarse cells, and the bound that holds them.
//!
//! Every test runs over the game's land with the lakes switched on
//! (`Maps::with_lakes`), the only maps that have any.

use super::map::cache::RegionKey;
use super::map::lakes::Lake;
use super::map::maps::Maps;
use super::{hydro, WorldGen, CONTINENT_SEED_MIX, SEA_LEVEL};

/// A generator over lake maps of `maps_seed`.
fn lake_gen(maps_seed: u64) -> WorldGen {
    WorldGen::with_maps(maps_seed ^ CONTINENT_SEED_MIX, Maps::with_lakes(maps_seed))
}

/// The lakes of map level 0 round the origin of `gen`'s maps, widest first.
fn level_0_lakes(gen: &WorldGen) -> Vec<Lake> {
    let mut all: Vec<Lake> = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in gen.maps().made(RegionKey::new(0, rx, rz)).lakes.iter() {
                if l.level == 0 && !all.iter().any(|m| m.id == l.id) {
                    all.push(*l);
                }
            }
        }
    }
    all.sort_by(|a, b| b.r.total_cmp(&a.r));
    all
}

/// Columns inside the outline of `l`, on a grid of `step` blocks over its
/// middle part, whose plane is over the sea (the sea beats a lake).
fn inside(gen: &WorldGen, l: &Lake, step: i32, depth: f64) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let r = (l.r * 1.6) as i32;
    let (cx, cz) = (l.x as i32, l.z as i32);
    let mut z = cz - r;
    while z <= cz + r {
        let mut x = cx - r;
        while x <= cx + r {
            if l.sdf(f64::from(x), f64::from(z)) < -depth && gen.maps().ground(x, z) >= 0 {
                out.push((x, z));
            }
            x += step;
        }
        z += step;
    }
    out
}

#[test]
fn a_lake_is_water_over_its_floor_in_the_columns() {
    let gen = lake_gen(1000);
    let l = *level_0_lakes(&gen)
        .iter()
        .find(|l| !l.dry)
        .expect("a lake that holds water");
    let top = hydro::lake_top(&l).expect("it holds water");
    let top_block = top.div_euclid(256);
    let cols = inside(&gen, &l, 97, 1.0);
    assert!(cols.len() > 200, "{} columns inside", cols.len());
    let mut deepest = 0;
    for &(x, z) in &cols {
        let c = gen.column(x, z);
        assert_eq!(
            c.water_top,
            Some(SEA_LEVEL + top_block),
            "({x}, {z}): the lake's water"
        );
        let floor = hydro::lake_ground(&l, f64::from(x), f64::from(z)).expect("inside");
        let expect = (floor.floor() as i32).min(top_block - 1);
        assert_eq!(c.surface, SEA_LEVEL + expect, "({x}, {z}): the floor");
        assert!(
            c.surface < SEA_LEVEL + top_block,
            "the floor is under the water"
        );
        deepest = deepest.max(top_block + SEA_LEVEL - c.surface);
    }
    assert!(deepest >= 20, "a big lake has deep water: {deepest}");
}

#[test]
fn a_dry_lake_is_bare_flat_ground_without_water() {
    // The dry lakes of the levels round the origin of a few seeds.
    let mut seen = 0;
    for seed in [1000u64, 2000, 3000] {
        let gen = lake_gen(seed);
        for level in 0..3 {
            for rz in -1..=1 {
                for rx in -1..=1 {
                    for l in gen.maps().made(RegionKey::new(level, rx, rz)).lakes.iter() {
                        if !l.dry || l.level as usize != level || l.r < 200.0 || seen >= 6 {
                            continue;
                        }
                        let cols = inside(&gen, l, ((l.r / 6.0) as i32).max(5), 2.0);
                        if cols.is_empty() {
                            continue;
                        }
                        seen += 1;
                        let top = hydro::bed_height(l.h).div_euclid(256);
                        // (But where its floor has sunk into a cave.)
                        for (x, z) in cols.into_iter().filter(|&(x, z)| !gen.has_sunk(x, z)) {
                            let c = gen.column(x, z);
                            assert_eq!(c.water_top, None, "seed {seed}: a dry lake holds no water");
                            assert_eq!(
                                c.surface,
                                SEA_LEVEL + top,
                                "seed {seed}: flat at its height"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(seen >= 2, "dry lakes looked at: {seen}");
}

#[test]
fn the_column_the_tile_and_the_lone_column_agree_at_a_lake() {
    let gen = lake_gen(1000);
    let l = level_0_lakes(&gen)[0];
    // A strip across the shore, east of the middle of the lake: inside, the bank and
    // the land beyond it.
    let (x0, z0) = (l.x as i32 + (l.r * 0.5) as i32, l.z as i32 - 40);
    let (min, max) = ([x0, z0], [x0 + 2400, z0 + 80]);
    let tiled = gen.tiled(min, max);
    let (mut wet, mut checked) = (0, 0);
    for z in (z0..=z0 + 80).step_by(7) {
        for x in (x0..=x0 + 2400).step_by(13) {
            let (a, b) = (gen.column(x, z), tiled.column(x, z));
            assert_eq!(
                (a.surface, a.water_top, a.fill16),
                (b.surface, b.water_top, b.fill16),
                "({x}, {z})"
            );
            wet += a.water_top.is_some() as u32;
            checked += 1;
        }
    }
    assert!(wet > 50 && wet < checked, "{wet} wet of {checked}");
}

#[test]
fn the_bank_at_a_shore_is_over_the_water_and_climbs_from_it() {
    let gen = lake_gen(1000);
    let l = *level_0_lakes(&gen).iter().find(|l| !l.dry).unwrap();
    let top = hydro::bed_height(l.h);
    let top_block = top.div_euclid(256);
    let (mut near, mut checked, mut worst_step) = (0, 0, 0);
    // Rays out from the middle: every direction of a 25 x 25 square of integer steps.
    for k in 0..25 * 25 {
        let (ix, iz) = (f64::from(k % 25 - 12), f64::from(k / 25 - 12));
        if ix == 0.0 && iz == 0.0 {
            continue;
        }
        let norm = (ix * ix + iz * iz).sqrt();
        let (dx, dz) = (ix / norm, iz / norm);
        // Walk out from the middle to the shore, then 40 blocks beyond.
        let mut x = l.x;
        let mut z = l.z;
        let mut d = l.sdf(x, z);
        let mut guard = 0;
        while d < 0.0 && guard < 20_000 {
            x += dx * 4.0;
            z += dz * 4.0;
            d = l.sdf(x, z);
            guard += 1;
        }
        let mut last: Option<i32> = None;
        for s in 0..40 {
            let (px, pz) = (
                (x + dx * f64::from(s)) as i32,
                (z + dz * f64::from(s)) as i32,
            );
            if gen.maps().ground(px, pz) < 0 {
                break;
            }
            let c = gen.column(px, pz);
            if let Some(w) = c.water_top {
                // Water beside the shore is a river's (it ends at the lake's level) or
                // the lake's own: never a hole under the lake's top (was `w >= SEA_LEVEL`,
                // which no column fails).
                assert!(
                    w + 1 >= SEA_LEVEL + top_block,
                    "({px}, {pz}) water {w} under the lake's {}",
                    SEA_LEVEL + top_block
                );
            } else {
                near += 1;
                // Dry ground in reach of the shore stands at the water or over it.
                if l.sdf(f64::from(px), f64::from(pz)) < 14.0
                    && l.sdf(f64::from(px), f64::from(pz)) > 0.0
                {
                    assert!(
                        c.surface >= SEA_LEVEL + top_block,
                        "({px}, {pz}) {} under the water {}",
                        c.surface,
                        SEA_LEVEL + top_block
                    );
                }
            }
            if let Some(p) = last {
                worst_step = worst_step.max((c.surface - p).abs());
            }
            last = Some(c.surface);
            checked += 1;
        }
    }
    assert!(checked > 5_000 && near > 1_000, "{checked} {near}");
    println!("the largest step of the ground between two columns beyond the shore: {worst_step}");
    assert!(worst_step <= 6, "a wall at the shore: {worst_step}");
}

#[test]
fn a_cell_in_a_lake_is_a_lakes_cell_whole() {
    let gen = lake_gen(1000);
    let l = *level_0_lakes(&gen).iter().find(|l| !l.dry).unwrap();
    let top = hydro::bed_height(l.h).div_euclid(256);
    // The middle of the lake: every cell of 4 to 16 is the lake's, at its top.
    for w in [4, 8, 16] {
        let (x0, z0) = ((l.x as i32 / w) * w, (l.z as i32 / w) * w);
        let tiled = gen.tiled([x0 - 40, z0 - 40], [x0 + 40, z0 + 40]);
        assert_eq!(tiled.river_cell(x0, z0, w), Some(SEA_LEVEL + top), "w {w}");
        assert_eq!(
            gen.river_cell(x0, z0, w),
            Some(SEA_LEVEL + top),
            "w {w}, no tile"
        );
    }
    // Well outside it, none.
    let far = (l.x + 4.0 * l.r) as i32;
    assert_ne!(
        gen.river_cell(far, l.z as i32, 8),
        Some(SEA_LEVEL + top),
        "a cell 4 radii out is not the lake's water"
    );
}

#[test]
fn the_bound_holds_a_lakes_floor_and_water() {
    let gen = lake_gen(1000);
    let l = *level_0_lakes(&gen).iter().find(|l| !l.dry).unwrap();
    let mut worst_low = i32::MAX;
    for (side, step) in [(63, 9), (255, 29), (1023, 97), (4095, 331)] {
        // Squares round the middle and on the shore of the lake.
        for (ox, oz) in [(0.0, 0.0), (0.7, 0.0), (-0.7, 0.2), (0.0, 0.9)] {
            let min = [
                (l.x + ox * l.r) as i32 - side / 2,
                (l.z + oz * l.r) as i32 - side / 2,
            ];
            let max = [min[0] + side, min[1] + side];
            let (lo, hi) = gen.maps().surface_bound(min, max);
            let (mut z, mut cols) = (min[1], 0);
            while z <= max[1] {
                let mut x = min[0];
                while x <= max[0] {
                    let c = gen.column(x, z);
                    // (the surface block is the floor of the ground: it lies in a block over it)
                    let g = (c.surface - SEA_LEVEL + 1) * 256 - 1;
                    assert!(
                        g >= lo,
                        "side {side}: ({x}, {z}) ground {g} under the bound {lo}"
                    );
                    if let Some(w) = c.water_top {
                        assert!(
                            (w - SEA_LEVEL) * 256 <= hi,
                            "side {side}: ({x}, {z}) water {w} over the bound {hi}"
                        );
                    }
                    worst_low = worst_low.min(g - lo);
                    cols += 1;
                    x += step;
                }
                z += step;
            }
            assert!(cols > 20);
        }
    }
    println!("the closest a column came to the bound's low side: {worst_low}/256");
}

/// **A lake far away is a lake** (the lakes' half of #355): a far patch of quads
/// wider than a tile's lattice reads the lakes of its map level once for the patch
/// and its columns inside a lake are the lake's, water and floor, to the bit the
/// columns the voxels have. A lake's water over its floor is what the far quad
/// draws as water at the lake's top; without it the lake was bare ground at the
/// water's height, no water and no pit.
#[test]
fn a_far_patch_has_the_lake_in_its_columns() {
    let gen = lake_gen(1000);
    let l = *level_0_lakes(&gen).iter().find(|l| !l.dry).unwrap();
    let top_block = hydro::lake_top(&l).unwrap().div_euclid(256);
    for q in [32, 64, 128, 512, 2048] {
        let (cx, cz) = (
            (l.x as i32).div_euclid(q) * q,
            (l.z as i32).div_euclid(q) * q,
        );
        let side = (512.max(2 * q)).min(1024);
        let (min, max) = (
            [cx - side / 2, cz - side / 2],
            [cx + side / 2, cz + side / 2],
        );
        let far = gen.lod(q, min, max);
        let mut wet = 0;
        for z in (min[1]..=max[1]).step_by(37) {
            for x in (min[0]..=max[0]).step_by(37) {
                if l.sdf(f64::from(x), f64::from(z)) >= -1.0 || gen.maps().ground(x, z) < 0 {
                    continue;
                }
                let (a, b) = (far.column(x, z), gen.column(x, z));
                assert_eq!(a.water_top, Some(SEA_LEVEL + top_block), "q {q} ({x}, {z})");
                assert_eq!(
                    (a.surface, a.water_top, a.fill16),
                    (b.surface, b.water_top, b.fill16),
                    "q {q} ({x}, {z})"
                );
                wet += 1;
            }
        }
        assert!(wet >= 4, "q {q}: {wet} wet columns");
    }
    // Over land well away from every lake the patch holds none and asks for none.
    let far = gen.lod(64, [60_000, 60_000], [60_500, 60_500]);
    assert!(far.column(60_100, 60_100).water_top.is_none());
}

/// **Where the lakes of the game's own seed are** (`--ignored --nocapture`): the
/// wet lakes of map levels 0 to 2 in the nine regions of level 0 round the origin,
/// widest first, each with a shore column on the side of its middle, the highest
/// ground within 3 km of that column, and the river that runs into it with the most
/// water. What the pictures of the lakes are taken from.
#[test]
#[ignore = "a finder; prints places"]
fn the_lakes_of_the_games_seed() {
    let seed = crate::World::new().seed();
    let gen = WorldGen::new(seed);
    let mut all: Vec<Lake> = Vec::new();
    for level in 0..3 {
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in gen.maps().made(RegionKey::new(level, rx, rz)).lakes.iter() {
                    if !l.dry && l.level as usize == level && !all.iter().any(|m| m.id == l.id) {
                        all.push(*l);
                    }
                }
            }
        }
    }
    all.sort_by(|a, b| b.r.total_cmp(&a.r));
    println!("seed {seed}: {} wet lakes", all.len());
    let hydro = hydro::Hydro::new(gen.maps().clone());
    for l in all.iter().take(24) {
        // The shore on the +x side of the middle, along the lake's z.
        let mut x = l.x;
        while l.sdf(x, l.z) < 0.0 {
            x += 4.0;
        }
        let (sx, sz) = (x as i32 + 6, l.z as i32);
        let mut best = (i32::MIN, 0, 0);
        for dz in (-3000..=3000).step_by(100) {
            for dx in (-3000..=3000).step_by(100) {
                let (px, pz) = (sx + dx, sz + dz);
                let g = gen.maps().ground(px, pz).div_euclid(256);
                if g > best.0 && l.sdf(f64::from(px), f64::from(pz)) > 0.0 {
                    best = (g, px, pz);
                }
            }
        }
        // The widest river that ends on this lake's shore.
        let mut near = hydro::Near::default();
        let e = 1.5 * l.r;
        hydro.near_area([l.x - e, l.z - e], [l.x + e, l.z + e], 0, &mut near);
        let mut inflow = (0i64, 0.0, 0.0);
        for (_, pts) in near.pieces() {
            let b = pts[pts.len() - 1];
            if l.sdf(b.x, b.z).abs() < 0.5 && b.q > inflow.0 {
                inflow = (b.q, b.x, b.z);
            }
        }
        println!(
            "level {} r {:6.0} top {:3} centre ({:8.0}, {:8.0}) shore ({sx}, {sz}) \
             ground there {} highest within 3 km {} at ({}, {}) inflow {} at ({:.0}, {:.0})",
            l.level,
            l.r,
            hydro::bed_height(l.h).div_euclid(256),
            l.x,
            l.z,
            gen.maps().ground(sx, sz).div_euclid(256),
            best.0,
            best.1,
            best.2,
            inflow.0,
            inflow.1,
            inflow.2
        );
    }
}

/// **The bound over a square wider than 16 km** (the branch that lowers the low side
/// by the deepest floor outright, `Maps::lakes_widen`): a square of 20,000 blocks
/// round a wet lake of map level 2 has a floor and a top that hold that lake's
/// water and its floor (the coordinator's review of #577).
#[test]
fn the_bound_of_a_wide_square_holds_a_level_2_lake() {
    let gen = lake_gen(1000);
    let mut seen = 0;
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in gen.maps().made(RegionKey::new(2, rx, rz)).lakes.iter() {
                if l.level != 2
                    || l.dry
                    || seen >= 3
                    || gen.maps().ground(l.x as i32, l.z as i32) < 0
                {
                    continue;
                }
                seen += 1;
                let (cx, cz) = (l.x as i32, l.z as i32);
                let (min, max) = ([cx - 10_000, cz - 10_000], [cx + 10_000, cz + 10_000]);
                let (lo, hi) = gen.maps().surface_bound(min, max);
                let top = hydro::lake_top(l).unwrap();
                assert!(hi >= top, "the bound's top {hi} is under the water {top}");
                let floor = hydro::lake_ground(l, l.x, l.z).map(|g| (g * 256.0) as i32);
                if let Some(f) = floor {
                    assert!(lo <= f, "the bound's bottom {lo} is over the floor {f}");
                }
                let c = gen.column(cx, cz);
                assert!(
                    (c.surface - SEA_LEVEL + 1) * 256 > lo,
                    "the column's surface is under the bound's bottom"
                );
            }
        }
    }
    assert!(seen >= 1, "no wet lake of map level 2 round the origin");
}
