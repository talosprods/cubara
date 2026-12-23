//! A lake under a canyon's lift is not there (`docs/LAND.md` 5.5, the rule for now;
//! `Hydro::lifted`): over the game's own maps (`WorldGen::new`, canyons and lakes on) no
//! column inside the outline of a lake whose extent meets a lift holds that lake's water,
//! and a lake just outside a lift is whole.

use super::hydro;
use super::map::cache::RegionKey;
use super::map::lakes::{Lake, LAKE_REACH};
use super::{WorldGen, SEA_LEVEL};

/// The wet lakes of map levels 0 to 2 round the origin, each once, whose middle stands
/// over the sea.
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

/// Whether a canyon's lift meets the square of the lake's extent, grown by `grow` blocks.
fn meets(gen: &WorldGen, l: &Lake, grow: f64) -> bool {
    let e = LAKE_REACH * l.r + grow;
    gen.maps().canyon_meets(
        [(l.x - e).floor() as i32, (l.z - e).floor() as i32],
        [(l.x + e).ceil() as i32, (l.z + e).ceil() as i32],
    )
}

/// The block height of the lake's water in a column's record.
fn water_of(l: &Lake) -> i32 {
    SEA_LEVEL + hydro::bed_height(l.h).div_euclid(256)
}

/// **The rule**, on the game's maps of five seeds: per seed, the lakes it takes, the
/// lakes left, the columns checked inside the taken ones (none holds that lake's water)
/// and the whole lakes beside a lift (their middle is water). Not vacuous: lakes are
/// taken and columns are checked on every seed, and some lake beside a lift is whole.
/// Seen red with `Hydro::lifted` returning false.
#[test]
fn a_lake_under_a_canyons_lift_holds_no_water_and_one_beside_it_is_whole() {
    let (mut taken_all, mut whole_all, mut checked_all) = (0, 0, 0);
    for seed in [1000u64, 2000, 3000, 4000, 5000] {
        let gen = WorldGen::new(seed);
        let lakes = wet_lakes(&gen);
        let (mut taken, mut left, mut checked, mut whole) = (0, 0, 0, 0);
        for l in &lakes {
            let top = water_of(l);
            if meets(&gen, l, 0.0) {
                taken += 1;
                // The river stays and runs through the place at the lake's level in its
                // own bed: its water flows (`flow` is not 0), the lake's stands still.
                // Columns inside the outline: the middle and a ring of points.
                for (fx, fz) in [(0.0, 0.0), (0.3, 0.0), (-0.3, 0.0), (0.0, 0.3), (0.0, -0.3)] {
                    let (x, z) = ((l.x + fx * l.r) as i32, (l.z + fz * l.r) as i32);
                    if l.sdf(f64::from(x), f64::from(z)) >= 0.0 {
                        continue;
                    }
                    checked += 1;
                    let c = gen.column(x, z);
                    assert!(
                        !(c.water_top == Some(top) && c.flow == 0),
                        "seed {seed}: ({x}, {z}) inside lake {:x} under a lift holds its water {top}",
                        l.id
                    );
                }
            } else {
                left += 1;
                // Just outside a lift (within 2 km of one): whole, the middle is water.
                if meets(&gen, l, 2000.0) {
                    let c = gen.column(l.x as i32, l.z as i32);
                    assert_eq!(c.water_top, Some(top), "seed {seed}: lake {:x}", l.id);
                    whole += 1;
                }
            }
        }
        println!(
            "seed {seed}: {} wet lakes, the rule takes {taken}, {left} left ({:.1}% taken); \
             {checked} columns inside taken lakes hold none of their water, {whole} whole lakes beside a lift",
            lakes.len(),
            100.0 * f64::from(taken) / lakes.len().max(1) as f64
        );
        assert!(taken > 0 && checked > 0, "seed {seed}: nothing taken");
        taken_all += taken;
        whole_all += whole;
        checked_all += checked;
    }
    assert!(whole_all > 0, "no lake beside a lift was looked at");
    println!("all: taken {taken_all}, checked {checked_all}, whole beside a lift {whole_all}");
}
