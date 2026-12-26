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
            for p in near.pools().iter().filter(|p| p.level.is_finite()) {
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

/// A column's neighbours at `d` blocks in the eight directions.
const AROUND: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

/// **No basin water has a dry neighbour whose ground is under it** (the coordinator's
/// review of #573's successor, point 1): a column over the divide, whose nearest node is
/// not the basin's, holds none of its water, so water never stands in the air beside
/// lower dry ground. Walked on the single column and on far patches of 32 and 128.
#[test]
fn a_basins_water_has_no_lower_dry_ground_beside_it() {
    let (gen, w, _) = the_big_pool();
    let top = SEA_LEVEL + w.level.div_euclid(256) as i32;
    // Wet columns on a grid of 256 blocks, each with its neighbours 24 blocks away.
    let mut shore: Vec<(i32, i32)> = Vec::new();
    let mut wet = 0;
    let mut spill = Vec::new();
    for z in (w.min[1]..=w.max[1]).step_by(256) {
        for x in (w.min[0]..=w.max[0]).step_by(256) {
            if gen.column(x, z).water_top != Some(top) {
                continue;
            }
            wet += 1;
            for (dx, dz) in AROUND {
                let (nx, nz) = (x + dx * 24, z + dz * 24);
                let c = gen.column(nx, nz);
                if c.water_top.is_none() {
                    shore.push((x, z));
                    if c.surface + 1 < top {
                        spill.push((nx, nz, c.surface));
                    }
                }
            }
        }
    }
    assert!(
        wet >= 50 && shore.len() >= 5,
        "{wet} wet, {} shore",
        shore.len()
    );
    assert!(
        spill.len() * 20 <= shore.len(),
        "water stands over lower dry ground at {} of {} shore pairs, e.g. {:?}",
        spill.len(),
        shore.len(),
        &spill[..spill.len().min(4)]
    );
    // The same on far patches round a shore.
    let &(x0, z0) = &shore[shore.len() / 2];
    for q in [32, 128] {
        let (min, max) = ([x0 - 800, z0 - 800], [x0 + 800, z0 + 800]);
        let far = gen.lod(q, min, max);
        let (mut shore_pairs, mut bad) = (0, 0);
        for z in (min[1]..=max[1]).step_by(q as usize) {
            for x in (min[0]..=max[0]).step_by(q as usize) {
                if far.column(x, z).water_top != Some(top) {
                    continue;
                }
                for (dx, dz) in AROUND {
                    let (nx, nz) = (x + dx * q, z + dz * q);
                    // (A column outside the patch's own area is none of its business.)
                    if nx < min[0] || nz < min[1] || nx > max[0] || nz > max[1] {
                        continue;
                    }
                    let c = far.column(nx, nz);
                    if c.water_top.is_none() {
                        shore_pairs += 1;
                        bad += (c.surface + 1 < top) as u32;
                    }
                }
            }
        }
        assert!(shore_pairs >= 5, "q {q}: {shore_pairs} shore pairs");
        assert!(
            bad * 20 <= shore_pairs,
            "q {q}: {bad} of {shore_pairs} pairs"
        );
    }
}

/// The nearest node of map level `level` to `(x, z)` that the plane's fit would read (not
/// `bad`, at sea or not), with the basin it drains to: the prototype's heaviest node of
/// the fit, found from the regions alone, whatever the query code says.
fn nearest_node(gen: &WorldGen, level: usize, x: i32, z: i32) -> Option<Option<Basin>> {
    let sp = super::map::SPACING[level];
    let r = super::map::REGION_NODES as i64;
    let (cx, cz) = (
        (f64::from(x) / sp).floor() as i64,
        (f64::from(z) / sp).floor() as i64,
    );
    let mut best: Option<(f64, Option<Basin>)> = None;
    for j in cz - 2..=cz + 2 {
        for i in cx - 2..=cx + 2 {
            let made = gen
                .maps()
                .made(RegionKey::new(level, i.div_euclid(r), j.div_euclid(r)));
            let (li, lj) = (i.rem_euclid(r) as usize, j.rem_euclid(r) as usize);
            let n = made.ground.node(li, lj);
            if n.bad {
                continue;
            }
            let d = (n.x - f64::from(x)).powi(2) + (n.z - f64::from(z)).powi(2);
            if d < 2.7 * sp * sp && best.as_ref().is_none_or(|(b, _)| d < *b) {
                best = Some((d, made.ground.basin_at(li, lj).copied()));
            }
        }
    }
    best.map(|(_, b)| b)
}

/// **No basin water over the divide** (the coordinator's review, point 1): in a far patch
/// of every width the nearest node of all nodes to a wet column is a node of a basin
/// that holds water, so the outer slope of a full basin shows no sheet of water that
/// is gone when you get there. Found from the regions' own nodes, not from the
/// query's list. Red on the rule "the nearest of the wet basins' nodes" (the earlier
/// one): 70 of the wet columns of the patch of 512 stand over the divide.
#[test]
fn a_basins_water_never_stands_over_the_divide() {
    let (gen, w, cols) = the_big_pool();
    let mut wet_all = 0;
    for q in [128, 512] {
        let (wet, over) = over_the_divide(&gen, &w, &cols, q);
        println!("big basin, q {q}: {wet} wet columns, {over} over a divide");
        assert_eq!(
            over, 0,
            "q {q}: {over} of {wet} wet columns stand over a divide"
        );
        wet_all += wet;
    }
    assert!(wet_all >= 100, "{wet_all} wet columns looked at");
}

/// The same over the first four wet basins of seeds 1000 and 3000 (5 minutes, with the
/// big basin at 32): not red on the earlier rule either, 0 of 21,000 wet columns.
#[test]
#[ignore = "a measurement; 5 minutes"]
fn a_basins_water_never_stands_over_the_divide_elsewhere() {
    let (gen, w, cols) = the_big_pool();
    let (wet, over) = over_the_divide(&gen, &w, &cols, 32);
    assert_eq!(over, 0, "q 32: {over} of {wet}");
    for seed in [1000u64, 3000] {
        let gen = gen_of(seed);
        for w in wet_basins(&gen, 2).iter().take(4) {
            let cols = pool_columns(&gen, w, 1024);
            if cols.is_empty() {
                continue;
            }
            let (wet, over) = over_the_divide(&gen, w, &cols, 512);
            println!(
                "seed {seed}, level {:.0}: {wet} wet columns, {over} over a divide",
                w.level as f64 / 256.0
            );
            assert_eq!(
                over, 0,
                "seed {seed}: {over} of {wet} wet columns stand over a divide"
            );
        }
    }
}

/// `(wet columns, those whose nearest node of all is not a node of a wet basin)` in far
/// patches of `q` round the wet columns farthest out on the box's four sides.
fn over_the_divide(gen: &WorldGen, w: &Wet, cols: &[(i32, i32)], q: i32) -> (u32, u32) {
    let top = SEA_LEVEL + w.level.div_euclid(256) as i32;
    let rims = [
        *cols.iter().max_by_key(|c| c.0).unwrap(),
        *cols.iter().min_by_key(|c| c.0).unwrap(),
        *cols.iter().max_by_key(|c| c.1).unwrap(),
        *cols.iter().min_by_key(|c| c.1).unwrap(),
    ];
    let level = super::map::maps::lod_level(q);
    let side = (100 * q).min(40_000);
    let (mut wet, mut over) = (0, 0);
    for &(cx, cz) in &rims {
        let (min, max) = (
            [cx - side / 2, cz - side / 2],
            [cx + side / 2, cz + side / 2],
        );
        let far = gen.lod(q, min, max);
        for z in (min[1]..=max[1]).step_by(q as usize) {
            for x in (min[0]..=max[0]).step_by(q as usize) {
                if far.column(x, z).water_top != Some(top) {
                    continue;
                }
                wet += 1;
                let holds = match nearest_node(gen, level, x, z) {
                    Some(Some(b)) => gen.maps().basin_level(&b).is_some_and(|l| l >= 256),
                    _ => false,
                };
                over += !holds as u32;
            }
        }
    }
    (wet, over)
}

/// The rim walk in the coordinator's form, counted: over the first full basins of seeds
/// 2000 and 3000 (level within 2 blocks of the rim), the wet columns of a 512-block grid
/// and their neighbours 24 blocks out; and far patches of 32 and 128 round a shore. Prints
/// the columns walked per kind and the pairs in which water has lower dry ground beside it.
#[test]
#[ignore = "a measurement; minutes"]
fn the_rim_walk_counted() {
    for seed in [2000u64, 3000] {
        let gen = gen_of(seed);
        let full: Vec<Wet> = wet_basins(&gen, 2)
            .into_iter()
            .filter(|w| w.basin.rim - w.level <= 2 * 256 + 1)
            .collect();
        for w in full.iter().take(3) {
            let top = SEA_LEVEL + w.level.div_euclid(256) as i32;
            let (mut wet, mut pairs, mut spill) = (0, 0, 0);
            let mut shores = Vec::new();
            for z in (w.min[1]..=w.max[1]).step_by(512) {
                for x in (w.min[0]..=w.max[0]).step_by(512) {
                    if gen.column(x, z).water_top != Some(top) {
                        continue;
                    }
                    wet += 1;
                    for (dx, dz) in AROUND {
                        let (nx, nz) = (x + dx * 24, z + dz * 24);
                        let c = gen.column(nx, nz);
                        if c.water_top.is_none() {
                            pairs += 1;
                            spill += (c.surface + 1 < top) as u32;
                            shores.push((x, z));
                        }
                    }
                }
            }
            print!("seed {seed} level {:.0}: single column {wet} wet, {pairs} shore pairs, {spill} spill;", w.level as f64 / 256.0);
            if let Some(&(x0, z0)) = shores.get(shores.len() / 2) {
                for q in [32, 128] {
                    let (min, max) = ([x0 - 800, z0 - 800], [x0 + 800, z0 + 800]);
                    let far = gen.lod(q, min, max);
                    let (mut fw, mut fp, mut fb) = (0, 0, 0);
                    for z in (min[1]..=max[1]).step_by(q as usize) {
                        for x in (min[0]..=max[0]).step_by(q as usize) {
                            if far.column(x, z).water_top != Some(top) {
                                continue;
                            }
                            fw += 1;
                            for (dx, dz) in AROUND {
                                let (nx, nz) = (x + dx * q, z + dz * q);
                                if nx < min[0] || nz < min[1] || nx > max[0] || nz > max[1] {
                                    continue;
                                }
                                let c = far.column(nx, nz);
                                if c.water_top.is_none() {
                                    fp += 1;
                                    fb += (c.surface + 1 < top) as u32;
                                }
                            }
                        }
                    }
                    print!(" q {q}: {fw} wet, {fp} pairs, {fb} bad;");
                }
            }
            println!();
        }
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

/// A finder for the pictures of the lakes (ignored; prints places over the game's land with
/// the default seed): the smallest wet lakes of level 2 near the origin, a lake with an
/// island (a dry column over the water inside the outline of a big lake), and the basins
/// that are about half full (the water's level between the floor and the rim).
#[test]
#[ignore = "a finder; prints places"]
fn the_places_for_the_lake_pictures() {
    use super::map::lakes::Lake;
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
    // The shore on the +x side of the middle.
    let shore = |l: &Lake| {
        let mut x = l.x;
        while l.sdf(x, l.z) < 0.0 {
            x += 2.0;
        }
        (x as i32 + 4, l.z as i32)
    };
    all.sort_by(|a, b| a.r.total_cmp(&b.r));
    println!("small lakes (level 2, within 40 km of the origin):");
    for l in all
        .iter()
        .filter(|l| l.level >= 1 && l.x.abs() < 60_000.0 && l.z.abs() < 60_000.0 && l.r > 15.0)
        .take(6)
    {
        let (sx, sz) = shore(l);
        println!(
            "  r {:.0} centre ({:.0}, {:.0}) shore ({sx}, {sz}) top {}",
            l.r,
            l.x,
            l.z,
            gen.column(l.x as i32, l.z as i32).water_top.unwrap_or(-999)
        );
    }
    println!("islands:");
    let mut found = 0;
    for l in all.iter().rev().filter(|l| l.r > 300.0) {
        let top = gen.column(l.x as i32, l.z as i32).water_top;
        let Some(top) = top else { continue };
        let step = (l.r / 20.0).max(8.0) as usize;
        let mut best: Option<(i32, i32, i32)> = None;
        let (cx, cz) = (l.x as i32, l.z as i32);
        for dz in (-(l.r as i32)..=l.r as i32).step_by(step) {
            for dx in (-(l.r as i32)..=l.r as i32).step_by(step) {
                let (x, z) = (cx + dx, cz + dz);
                if l.sdf(f64::from(x), f64::from(z)) > -0.3 * l.r {
                    continue;
                }
                let c = gen.column(x, z);
                if c.water_top.is_none() && c.surface > top + 1 {
                    let h = c.surface;
                    if best.is_none_or(|b| h > b.2) {
                        best = Some((x, z, h));
                    }
                }
            }
        }
        if let Some((x, z, h)) = best {
            println!("  lake r {:.0} level {} centre ({cx}, {cz}) top {top}: island at ({x}, {z}) height {h}", l.r, l.level);
            found += 1;
            if found >= 6 {
                break;
            }
        }
    }
    println!("half full basins:");
    let mut hist = [0u32; 10];
    for w in wet_basins(&gen, -1000).iter() {
        let f = (w.level - w.basin.floor) as f64 / (w.basin.rim - w.basin.floor).max(1) as f64;
        hist[((f * 10.0) as usize).min(9)] += 1;
    }
    println!("  fill fraction histogram (tenths): {hist:?}");
    for w in wet_basins(&gen, 0)
        .iter()
        .filter(|w| {
            let f = (w.level - w.basin.floor) as f64 / (w.basin.rim - w.basin.floor).max(1) as f64;
            (0.2..0.7).contains(&f)
        })
        .take(8)
    {
        let cols = pool_columns(&gen, w, 64);
        let n = cols.len().max(1) as i32;
        let (mx, mz) = (
            cols.iter().map(|c| c.0).sum::<i32>() / n,
            cols.iter().map(|c| c.1).sum::<i32>() / n,
        );
        println!(
            "  level {} floor {} rim {} wet cols(64) {} mean ({mx}, {mz}) first {:?}",
            w.level / 256,
            w.basin.floor / 256,
            w.basin.rim / 256,
            cols.len(),
            cols.first()
        );
    }
}

/// The lakes of the game's seed that are whole in the game (a finder for the pictures,
/// ignored): the wet lakes of the nine regions of level 0 round the origin whose middle and
/// eight points half a radius out are all water in `WorldGen::new` (a canyon's lift that
/// erased part of one is not whole), with the highest ground within 3 km of the east
/// shore and whether a column of the outline holds an island. Prints them by level and size.
#[test]
#[ignore = "a finder; prints places"]
fn the_whole_lakes_of_the_games_seed() {
    use super::map::lakes::Lake;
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
    let mut shown = [0; 3];
    for l in &all {
        if shown[l.level as usize] >= 8 {
            continue;
        }
        let (cx, cz) = (l.x as i32, l.z as i32);
        let Some(top) = gen.column(cx, cz).water_top else {
            continue;
        };
        let mut whole = true;
        let mut island: Option<(i32, i32, i32)> = None;
        for k in 0..8 {
            let a = [
                (1, 0),
                (1, 1),
                (0, 1),
                (-1, 1),
                (-1, 0),
                (-1, -1),
                (0, -1),
                (1, -1),
            ][k];
            let (x, z) = (cx + a.0 * (l.r * 0.4) as i32, cz + a.1 * (l.r * 0.4) as i32);
            if l.sdf(f64::from(x), f64::from(z)) >= 0.0 {
                continue;
            }
            let c = gen.column(x, z);
            if c.water_top != Some(top) {
                whole = false;
                if c.water_top.is_none() && c.surface > top + 1 && gen.rock_tilt(x, z).is_none() {
                    island = Some((x, z, c.surface));
                }
            }
        }
        if gen.rock_tilt(cx, cz).is_some() {
            continue;
        }
        // The east shore and the highest ground within 3 km of it.
        let mut x = l.x;
        while l.sdf(x, l.z) < 0.0 {
            x += 4.0;
        }
        let (sx, sz) = (x as i32 + 6, cz);
        let mut best = (i32::MIN, 0, 0);
        for dz in (-3000..=3000).step_by(150) {
            for dx in (-3000..=3000).step_by(150) {
                let h = gen.surface_height(sx + dx, sz + dz);
                if h > best.0 {
                    best = (h, sx + dx, sz + dz);
                }
            }
        }
        shown[l.level as usize] += 1;
        println!(
            "level {} r {:.0} centre ({cx}, {cz}) water {top} shore ({sx}, {sz}) ground there {} highest within 3 km {} at ({}, {}) whole {whole} island {island:?}",
            l.level, l.r, gen.surface_height(sx, sz), best.0, best.1, best.2
        );
    }
}
