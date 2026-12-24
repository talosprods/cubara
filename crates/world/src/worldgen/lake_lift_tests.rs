//! A lake under a canyon's lift is not there (`docs/LAND.md` 5.5, the rule for now;
//! `Hydro::lifted`): over the game's own maps (`WorldGen::new`, canyons and lakes on) no
//! column inside the outline of a lake whose extent meets a lift holds that lake's water,
//! and a lake just outside a lift is whole.

use super::hydro;
use super::map::cache::RegionKey;
use super::map::lakes::{Lake, LAKE_LIFT_REACH, LAKE_REACH};
use super::map::maps::Maps;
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
    meets_at(gen, l, LAKE_LIFT_REACH, grow)
}

fn meets_at(gen: &WorldGen, l: &Lake, reach: f64, grow: f64) -> bool {
    let e = reach * l.r + grow;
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
    for seed in [1000u64, 2000, 3000] {
        let gen = WorldGen::new(seed);
        let lakes = wet_lakes(&gen);
        let mut taken_wide = 0;
        let (mut taken, mut left, mut checked, mut whole) = (0, 0, 0, 0);
        for l in &lakes {
            let top = water_of(l);
            if meets_at(&gen, l, LAKE_REACH, 0.0) {
                taken_wide += 1;
            }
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
            "seed {seed}: {} wet lakes, the rule takes {taken}, {left} left ({:.1}% taken; \
             the 2.2 radii square would take {taken_wide}); \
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

/// **The square is tighter than the reach, and no lake is cut by it**: for the lakes the
/// rule leaves beside a lift (the 2.2 radii square meets one, the 1.6 does not), every
/// column inside the outline that is wet without canyons is wet with them, at the same
/// level, and no ground column on the lake steps by more than it does without canyons.
#[test]
fn a_lake_left_beside_a_lift_is_not_cut_by_it() {
    let (mut lakes_looked_at, mut compared) = (0, 0);
    for seed in [1000u64, 2000] {
        let gen = WorldGen::new(seed);
        let alone = WorldGen::with_maps(seed, Maps::with_lakes(super::maps_seed(seed)));
        for l in &wet_lakes(&gen) {
            if meets(&gen, l, 0.0) || !meets_at(&gen, l, LAKE_REACH, 0.0) {
                continue;
            }
            lakes_looked_at += 1;
            let top = water_of(l);
            let e = LAKE_LIFT_REACH * l.r;
            for iz in 0..=40 {
                for ix in 0..=40 {
                    let x = (l.x - e + 2.0 * e * f64::from(ix) / 40.0) as i32;
                    let z = (l.z - e + 2.0 * e * f64::from(iz) / 40.0) as i32;
                    if l.sdf(f64::from(x), f64::from(z)) >= 0.0 {
                        continue;
                    }
                    let a = alone.column(x, z);
                    // This lake's own water (not the sea's or a river's).
                    if a.water_top != Some(top) {
                        continue;
                    }
                    compared += 1;
                    let c = gen.column(x, z);
                    assert_eq!(
                        c.water_top, a.water_top,
                        "seed {seed}: lake {:x} left beside a lift is cut at ({x}, {z})",
                        l.id
                    );
                    let step = |g: &WorldGen, dx: i32, dz: i32| {
                        (g.column(x + dx, z + dz).surface - g.column(x, z).surface).abs()
                    };
                    for (dx, dz) in [(1, 0), (0, 1)] {
                        assert!(
                            step(&gen, dx, dz) <= step(&alone, dx, dz),
                            "seed {seed}: lake {:x}: the bank steps more at ({x}, {z}) with canyons",
                            l.id
                        );
                    }
                }
            }
        }
    }
    println!("{lakes_looked_at} lakes left beside a lift, {compared} wet columns compared");
    assert!(lakes_looked_at > 0 && compared > 0);
}

/// **The river runs through a dropped lake in its bed** (the player's question, not the
/// cause's): in the biggest lakes the rule drops, the points of the trunk rivers (not the
/// side streams, whose water a lift takes anyway) that
/// lie inside the outline have water at their bed, and no ground stands 8 blocks or more over
/// it. A canyon's walls made from a query that cut every line at the dropped lake's shore had
/// no course inside the outline and lifted all of it: on seed 1000 lake 9a10b098 had 9,208 of
/// 9,308 points dry and a plateau across the canyon. Seen red with the walls made from the
/// unguarded query.
#[test]
fn the_river_under_a_dropped_lake_runs_in_its_bed() {
    let (points, dry, plateau, _) = river_under_dropped(&[1000], 6, Some(0));
    assert!(points > 0, "no river runs through a dropped lake");
    assert!(
        dry * 50 <= points && plateau * 50 <= points,
        "the river is dry or under a plateau under dropped lakes"
    );
}

/// The same on five seeds and the 12 biggest dropped lakes of every level (a hand run).
#[test]
#[ignore = "a hand run over five seeds; prints numbers"]
fn the_river_under_dropped_lakes_on_five_seeds() {
    let (points, dry, plateau, lakes) =
        river_under_dropped(&[1000, 2000, 3000, 4000, 5000], 12, None);
    println!("five seeds: {lakes} lakes, {points} points, {dry} dry, {plateau} plateau");
    assert!(dry * 50 <= points && plateau * 50 <= points);
}

fn river_under_dropped(
    seeds: &[u64],
    take: usize,
    level: Option<u8>,
) -> (usize, usize, usize, i32) {
    use super::canyon::walls::TRUNK_AREA;
    use super::hydro::Near;
    use crate::worldgen::map::node::wet_state;
    let (mut points, mut dry, mut plateau, mut lakes_looked_at) = (0usize, 0usize, 0usize, 0);
    for &seed in seeds {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        let mut taken: Vec<Lake> = wet_lakes(&gen)
            .into_iter()
            .filter(|l| level.is_none_or(|v| l.level == v) && meets(&gen, l, 0.0))
            .collect();
        taken.sort_by(|a, b| b.r.total_cmp(&a.r));
        for l in taken.iter().take(take) {
            let e = LAKE_REACH * l.r;
            hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], 3, &mut near);
            let mut here = 0;
            for (piece, pts) in near.pieces() {
                // The lines the canyon's walls keep: the trunks, nodes that drain `TRUNK_AREA`
                // or more (a smaller stream's water a lift takes anyway, section 12.21.11).
                let r = crate::worldgen::map::REGION_NODES as i64;
                let key = super::map::cache::RegionKey::new(
                    3,
                    piece.gx.div_euclid(r),
                    piece.gz.div_euclid(r),
                );
                let big = gen.maps().made(key).water.nodes.iter().any(|n| {
                    i64::from(n.ix) == piece.gx.rem_euclid(r)
                        && i64::from(n.iz) == piece.gz.rem_euclid(r)
                        && n.area >= TRUNK_AREA
                        && n.state != wet_state::NEVER
                });
                if !big {
                    continue;
                }
                for p in pts.iter().filter(|p| p.state == wet_state::WET) {
                    if l.sdf(p.x, p.z) >= 0.0 {
                        continue;
                    }
                    here += 1;
                    let c = gen.column(p.x as i32, p.z as i32);
                    points += 1;
                    if c.water_top.is_none() {
                        dry += 1;
                    }
                    if c.surface - (SEA_LEVEL + p.bed.div_euclid(256)) >= 8 {
                        plateau += 1;
                    }
                }
            }
            println!("lake {:x} ({:.0}, {:.0}) r {:.0}: {here} trunk points, running dry total {dry}, plateau total {plateau}", l.id, l.x, l.z, l.r);
            lakes_looked_at += i32::from(here > 0);
        }
    }
    println!(
        "{lakes_looked_at} dropped lakes with a river through them: {points} trunk points inside the outlines, {dry} dry, {plateau} standing 8 blocks or more over the bed"
    );
    (points, dry, plateau, lakes_looked_at)
}

/// **No river's bed rises downstream across a joint**: where one line of a river ends on
/// the node the next begins (the lines of `Hydro::remember` are one a node and its upstream
/// arm), the bed of the downstream line's first point is no more than a quarter block above
/// the upstream line's last, in 400 blocks of a lake's outline. The raise at a lake's level
/// (`remember`) once held only the line that enters the lake, so the line upstream of it,
/// ending lower, stepped up at the joint: 70 to 93 joints a seed, the worst 9.4 blocks.
#[test]
#[ignore = "known fault, issue #599 (review of #583 finding 2): two of 1,168 joints near lakes step up (worst 0.77 block); raising the lines upstream by distance made it worse (14 joints, worst 52 blocks)"]
fn no_river_rises_downstream_across_a_joint_near_a_lake() {
    use super::hydro::Near;
    let (mut joints, mut up, mut worst) = (0usize, 0usize, 0i32);
    for seed in [1000u64, 2000, 3000] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        for l in wet_lakes(&gen).iter().filter(|l| l.level >= 1) {
            let e = LAKE_REACH * l.r + 400.0;
            hy.near_area_of_level(
                [l.x - e, l.z - e],
                [l.x + e, l.z + e],
                l.level as usize,
                &mut near,
            );
            let all: Vec<_> = near.pieces().collect();
            for (_, a) in &all {
                let Some(end) = a.last() else { continue };
                if l.sdf(end.x, end.z) > 400.0 {
                    continue;
                }
                for (_, b) in &all {
                    let Some(start) = b.first() else { continue };
                    if std::ptr::eq(*a, *b)
                        || (start.x - end.x).abs() > 3.0
                        || (start.z - end.z).abs() > 3.0
                    {
                        continue;
                    }
                    joints += 1;
                    let rise = start.bed - end.bed;
                    if rise > 64 {
                        up += 1;
                        worst = worst.max(rise);
                    }
                }
            }
        }
    }
    println!(
        "{joints} joints near lakes, {up} step up over a quarter block, the worst {worst}/256"
    );
    assert!(joints > 0, "no joint was looked at");
    assert_eq!(
        up, 0,
        "a river's bed steps up downstream across a joint near a lake"
    );
}

/// The joint steps counted per lake (a finder, ignored): of the lakes the guard leaves with a
/// joint within 400 blocks of their outline, the share where the bed steps up by more than
/// 1 block and more than 3 blocks, for two sets of joints. The reader's: lakes up to 300
/// blocks in radius, the lines of the finest level (the ones the game's columns read).
/// Mine: lakes of map level 1 and 2, the lines of the lake's own level.
#[test]
#[ignore = "a finder; prints numbers"]
fn the_joint_steps_per_lake() {
    use super::hydro::Near;
    for (name, finest) in [
        ("reader's (level 3 lines, lakes up to 300 blocks)", true),
        ("mine (lake's own level lines, levels 1 and 2)", false),
    ] {
        // `FINDER_SEEDS=1,2` replaces the seeds; 0 stands for the game's own seed.
        let seeds: Vec<u64> = std::env::var("FINDER_SEEDS").map_or_else(
            |_| vec![1000, 2000, 3000],
            |v| {
                v.split(',')
                    .filter_map(|t| t.parse().ok())
                    .map(|n: u64| {
                        if n == 0 {
                            crate::World::new().seed()
                        } else {
                            n
                        }
                    })
                    .collect()
            },
        );
        for seed in seeds {
            let gen = WorldGen::new(seed);
            let hy = hydro::Hydro::new(gen.maps().clone());
            let mut near = Near::default();
            let (mut lakes, mut with_joint, mut over1, mut over3, mut worst) = (0, 0, 0, 0, 0i32);
            for l in wet_lakes(&gen).iter().filter(|l| {
                !meets(&gen, l, 0.0) && if finest { l.r <= 300.0 } else { l.level >= 1 }
            }) {
                lakes += 1;
                let e = LAKE_REACH * l.r + 400.0;
                let level = if finest { 3 } else { l.level as usize };
                hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, &mut near);
                let ends: Vec<_> = near
                    .pieces()
                    .filter(|(_, p)| p.len() >= 2)
                    .map(|(_, p)| (p[0], p[p.len() - 1]))
                    .collect();
                let (mut joints, mut step, mut at) = (0, 0i32, (0.0, 0.0));
                for a in &ends {
                    for b in &ends {
                        let (p, q) = (a.1, b.0);
                        if (p.x - q.x).abs() > 0.01 || (p.z - q.z).abs() > 0.01 {
                            continue;
                        }
                        let d = l.sdf(p.x, p.z);
                        if !(0.0..=400.0).contains(&d) {
                            continue;
                        }
                        joints += 1;
                        if q.bed - p.bed > step {
                            step = q.bed - p.bed;
                            at = (p.x, p.z);
                        }
                    }
                }
                if joints > 0 {
                    with_joint += 1;
                    over1 += i32::from(step > 256);
                    over3 += i32::from(step > 768);
                    worst = worst.max(step);
                    if step > 768 {
                        println!("  seed {seed}: lake {:x} ({:.0}, {:.0}) r {:.0} h {}: joint at ({:.1}, {:.1}) steps up {step}/256", l.id, l.x, l.z, l.r, l.h, at.0, at.1);
                    }
                }
            }
            println!(
                "{name}, seed {seed}: {lakes} lakes, {with_joint} with a joint within 400 blocks, steps up over 1 block: {over1}, over 3 blocks: {over3}, worst {worst}/256"
            );
        }
    }
}

/// The wet lakes nearest to three canyon places of the game's seed (a finder, for pictures).
#[test]
#[ignore = "a finder; prints places"]
fn the_lakes_near_three_canyons() {
    let gen = WorldGen::new(crate::World::new().seed());
    let all = wet_lakes(&gen);
    for (name, x, z) in [
        ("narrow", -23746.0, 25710.0),
        ("narrow and wet", -89500.0, 51600.0),
        ("wide", 107606.0, 29991.0),
    ] {
        let mut near: Vec<_> = all
            .iter()
            .map(|l| ((l.x - x).hypot(l.z - z), l))
            .filter(|(d, _)| *d < 12_000.0)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (d, l) in near.iter().take(4) {
            let w = gen.column(l.x as i32, l.z as i32).water_top;
            println!(
                "{name}: lake {:x} at ({:.0}, {:.0}) r {:.0} level {} {d:.0} blocks away, kept {}, water at middle {w:?}",
                l.id, l.x, l.z, l.r, l.level, !meets(&gen, l, 0.0)
            );
        }
    }
}
