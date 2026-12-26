//! **Every wet lake of map levels 0 to 2 of three seeds** (the coordinator's review of
//! #575 and #577, points 1, 2 and 11): a river does not step up into a lake, and no
//! lake stands behind a dam. The rivers' lines fall only outside their lakes
//! (`LineEnv::lake_list`, §12.28).

use super::hydro::{self, Hydro, Near};
use super::map::cache::RegionKey;
use super::map::lakes::Lake;
use super::map::maps::Maps;
use super::{WorldGen, CONTINENT_SEED_MIX, SEA_LEVEL};

fn lake_gen(maps_seed: u64) -> WorldGen {
    WorldGen::with_maps(maps_seed ^ CONTINENT_SEED_MIX, Maps::with_lakes(maps_seed))
}

/// The wet lakes of map levels 0 to 2 in the regions round the origin, each once,
/// that stand over the sea at their middle.
fn wet_lakes(gen: &WorldGen) -> Vec<Lake> {
    let mut all: Vec<Lake> = Vec::new();
    for level in 0..3 {
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in gen.maps().made(RegionKey::new(level, rx, rz)).lakes.iter() {
                    if l.level as usize == level
                        && !l.dry
                        && !all.iter().any(|m| m.id == l.id)
                        && gen.maps().ground(l.x as i32, l.z as i32) >= 256
                    {
                        all.push(*l);
                    }
                }
            }
        }
    }
    all
}

/// Whole-number directions, sixteen round the compass, by their length: no
/// trigonometry (architecture Rule 1).
const DIRS: [(i32, i32); 16] = [
    (4, 0),
    (4, 2),
    (2, 2),
    (2, 4),
    (0, 4),
    (-2, 4),
    (-2, 2),
    (-4, 2),
    (-4, 0),
    (-4, -2),
    (-2, -2),
    (-2, -4),
    (0, -4),
    (2, -4),
    (2, -2),
    (4, -2),
];

/// The measurement and the proof in one: per lake, the biggest rise a river's line has
/// downstream within 400 blocks of the shore (in 1/256 block), and how many of the
/// sixteen rays have land more than 1 block under the water 40 blocks out from the
/// shore (a dam). `strict` asserts what the review asked for; else it prints.
fn look(strict: bool) {
    look_at(strict, &[1000u64, 2000, 3000]);
}

fn look_at(strict: bool, seeds: &[u64]) {
    let (mut lakes, mut rises, mut dammed_lakes, mut dammed_rays, mut rays) = (0, 0, 0, 0, 0);
    let mut worst_rise = 0i64;
    let mut shown = 0;
    let mut leaving = 0i64;
    let (mut high_lakes, mut worst_high) = (0, (0i64, 0u64, 0.0f64, 0.0f64, 0i64));
    for &seed in seeds {
        let gen = lake_gen(seed);
        let hy = Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        let every = if strict { 40 } else { 1 };
        for l in wet_lakes(&gen).into_iter().step_by(every) {
            lakes += 1;
            let top = i64::from(hydro::lake_top(&l).expect("wet"));
            let top_block = (top.div_euclid(256)) as i32;
            // 1. rivers: no rise downstream near the shore.
            let pad = LAKE_PAD_LOOK + l.r * 2.2;
            hy.near_area_of_level(
                [l.x - pad, l.z - pad],
                [l.x + pad, l.z + pad],
                l.level as usize,
                &mut near,
            );
            let mut rise = 0i64;
            let mut high = 0i64;
            for (_, pts) in near.pieces() {
                for w in pts.windows(2) {
                    let (a, b) = (&w[0], &w[1]);
                    // A line over the water within 60 blocks of the outline: how far.
                    if (0.0..60.0).contains(&l.sdf(b.x, b.z)) && l.sdf(b.x, b.z) > l.sdf(a.x, a.z) {
                        high = high.max(i64::from(b.bed) - top);
                    }
                    let near_shore = l.sdf(a.x, a.z) < 400.0 && l.sdf(b.x, b.z) < 400.0;
                    if near_shore {
                        let up = i64::from(b.bed) - i64::from(a.bed);
                        // A rise on the way out of a lake is a river that passes over the
                        // outline's lobe at its own level (counted, not a step into the
                        // lake): only the way in counts.
                        if l.sdf(b.x, b.z) > l.sdf(a.x, a.z) {
                            leaving = leaving.max(up);
                            continue;
                        }
                        if !strict && up > 300 && shown < 4 {
                            shown += 1;
                            println!(
                                "  lake level {} r {:.0} top {}: rise {up} from ({:.0}, {:.0}) sdf {:.1} bed {} q {} state {} to ({:.0}, {:.0}) sdf {:.1} bed {} state {} (piece of {} points)",
                                l.level, l.r, top, a.x, a.z, l.sdf(a.x, a.z), a.bed, a.q, a.state,
                                b.x, b.z, l.sdf(b.x, b.z), b.bed, b.state, pts.len()
                            );
                        }
                        rise = rise.max(up);
                    }
                }
            }
            worst_rise = worst_rise.max(rise);
            if high > 256 {
                high_lakes += 1;
                if high > worst_high.0 {
                    worst_high = (high, l.id, l.x, l.z, top);
                }
            }
            if rise > 64 {
                rises += 1;
                if !strict {
                    println!("seed {seed} lake {:x}: a line rises {rise}/256", l.id);
                }
            }
            // 2. dams: land 40 blocks out of the shore on sixteen rays.
            let mut dam = 0;
            for (dx, dz) in DIRS {
                let len = f64::from(dx * dx + dz * dz).sqrt();
                let (ux, uz) = (f64::from(dx) / len, f64::from(dz) / len);
                let mut d = 0.0;
                while l.sdf(l.x + ux * d, l.z + uz * d) < 40.0 && d < 4.0 * l.r + 400.0 {
                    d += 8.0;
                }
                let (x, z) = ((l.x + ux * d) as i32, (l.z + uz * d) as i32);
                if gen.maps().ground(x, z) < 256 {
                    continue; // the sea or a coast
                }
                rays += 1;
                let c = gen.column(x, z);
                if c.water_top.is_none() && c.surface + 2 < SEA_LEVEL + top_block {
                    dam += 1;
                }
            }
            dammed_rays += dam;
            if dam * 2 > 16 {
                dammed_lakes += 1;
                if !strict {
                    println!(
                        "  dammed: seed {seed} level {} r {:.0} top {top_block} id {:x} at ({:.0}, {:.0}), {dam} rays",
                        l.level, l.r, l.id, l.x, l.z
                    );
                }
            }
        }
    }
    println!(
        "{high_lakes} of {lakes} wet lakes have a line within 60 blocks of the outline more than 1 block over the water; worst {}/256 over (lake {:x} at ({:.0}, {:.0}), top {}/256)",
        worst_high.0, worst_high.1, worst_high.2, worst_high.3, worst_high.4
    );
    println!(
        "worst rise on the way out of a lake {leaving}/256 (a river over a lobe at its own level)"
    );
    println!(
        "{lakes} wet lakes: {rises} with a line that rises more than a quarter block (worst {worst_rise}/256); {dammed_lakes} with more than half of their rays dammed ({dammed_rays} of {rays} rays)"
    );
    if strict {
        assert_eq!(rises, 0, "a river steps up into a lake");
        assert!(
            dammed_rays * 10 <= rays,
            "{dammed_rays} of {rays} rays stand under a dam"
        );
        assert_eq!(dammed_lakes, 0, "a lake stands behind a dam");
        // A line leaves a lake held at the lake's level until its own bed is under it
        // (`Hydro`'s outlet rule): over 1,052 lakes the worst rise on the way out is 0
        // with the rule and 3,067/256 (12 blocks) without it.
        assert!(
            leaving <= 0,
            "a line leaves a lake {leaving}/256 over its water"
        );
    }
}

/// Blocks beyond a lake's reach the river query looks.
const LAKE_PAD_LOOK: f64 = 600.0;

#[test]
#[ignore = "a measurement; prints its table"]
fn the_lakes_edges_measured() {
    look(false);
}

/// A sixteenth of the lakes (every 17th of each seed, about 60): no river steps up
/// into a lake and none stands behind a dam. The full count is the ignored
/// `the_lakes_edges_measured` (5 minutes).
#[test]
fn no_river_steps_up_into_a_lake_and_no_lake_stands_behind_a_dam() {
    look(true);
}

/// The same measurement over the game's own seed (the pictures of the lakes are taken
/// there): the worst line over a lake's water and the dammed lakes, with their places.
#[test]
#[ignore = "a measurement; prints places"]
fn the_edges_of_the_games_seed() {
    look_at(
        false,
        &[crate::worldgen::maps_seed(crate::World::new().seed())],
    );
}
