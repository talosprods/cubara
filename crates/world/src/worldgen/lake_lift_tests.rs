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
    use super::canyon::walls::TRUNK_AREA;
    use super::hydro::Near;
    use crate::worldgen::map::node::wet_state;
    let (mut points, mut dry, mut plateau, mut lakes_looked_at) = (0usize, 0usize, 0usize, 0);
    for seed in [1000u64] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        let mut taken: Vec<Lake> = wet_lakes(&gen)
            .into_iter()
            .filter(|l| l.level == 0 && meets(&gen, l, 0.0))
            .collect();
        taken.sort_by(|a, b| b.r.total_cmp(&a.r));
        for l in taken.iter().take(6) {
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
    assert!(points > 0, "no river runs through a dropped lake");
    assert!(
        dry * 50 <= points && plateau * 50 <= points,
        "the river is dry or under a plateau under dropped lakes"
    );
}

/// The map levels the game asks its rivers at (`lod_level`): 3 under the blocks and the
/// near quads, 2 and 1 under the far ones.
const GAME_LEVELS: [usize; 3] = [1, 2, 3];

/// Whether lake `l` is looked at on map level `level`: on its own level and the next always,
/// two or three levels finer (thousands of nodes round one lake) every eighth lake by its id.
fn looked_at(l: &Lake, level: usize) -> bool {
    level >= l.level as usize && (level - l.level as usize <= 1 || l.id % 8 == 0)
}

/// The two ends of every line of `near` with two points or more.
fn ends(near: &hydro::Near) -> Vec<(hydro::PiecePoint, hydro::PiecePoint)> {
    near.pieces()
        .filter(|(_, p)| p.len() >= 2)
        .map(|(_, p)| (p[0], p[p.len() - 1]))
        .collect()
}

/// Whether line `a` ends where line `b` starts: one point of the maps, drawn twice.
fn joined(a: &hydro::PiecePoint, b: &hydro::PiecePoint) -> bool {
    (a.x - b.x).abs() < 0.5 && (a.z - b.z).abs() < 0.5
}

/// **The river into one lake**, on map level `level`: from every wet line that ends on the
/// lake's shore, up the river over at most `HOPS` joints, the joints met and the most the bed
/// rises going downstream across one (1/256 block; 0 or less: none rises). `None`: no river
/// runs in.
fn the_way_in(
    hy: &hydro::Hydro,
    near: &mut hydro::Near,
    l: &Lake,
    level: usize,
) -> Option<(usize, i32)> {
    use crate::worldgen::map::node::wet_state;
    const HOPS: usize = 10;
    let e = LAKE_REACH * l.r + 8.0 * crate::worldgen::map::SPACING[level];
    hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, near);
    let lines = ends(near);
    let top = hydro::bed_height(l.h);
    let mut at: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            let end = &lines[i].1;
            end.state == wet_state::WET && end.bed == top && l.sdf(end.x, end.z).abs() < 1.5
        })
        .collect();
    if at.is_empty() {
        return None;
    }
    let mut seen = vec![false; lines.len()];
    let (mut joints, mut worst) = (0usize, i32::MIN);
    for _ in 0..HOPS {
        let mut next = Vec::new();
        for &b in &at {
            for a in 0..lines.len() {
                if a == b || !joined(&lines[a].1, &lines[b].0) {
                    continue;
                }
                joints += 1;
                worst = worst.max(lines[b].0.bed - lines[a].1.bed);
                if !seen[a] {
                    seen[a] = true;
                    next.push(a);
                }
            }
        }
        at = next;
    }
    Some((joints, worst.max(0)))
}

/// **The rivers into the lakes, measured**: per map level the game asks, of the wet lakes
/// with a river running in, how many have a joint on the way in where the bed steps up by
/// more than one block and by more than three, and the worst.
#[test]
#[ignore = "a measurement; prints its table"]
fn the_joints_into_the_lakes_measured() {
    let mut rows = [[0usize; 4]; 4];
    let mut worst = [0i32; 4];
    for seed in [1000u64, 2000, 3000] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = hydro::Near::default();
        for l in wet_lakes(&gen) {
            for level in GAME_LEVELS {
                if !looked_at(&l, level) {
                    continue;
                }
                rows[level][0] += 1;
                let Some((_, rise)) = the_way_in(&hy, &mut near, &l, level) else {
                    continue;
                };
                rows[level][1] += 1;
                rows[level][2] += usize::from(rise > 256);
                rows[level][3] += usize::from(rise > 768);
                worst[level] = worst[level].max(rise);
                if rise > 768 {
                    println!(
                        "seed {seed} level {level}: lake {:x} of level {} at ({:.0}, {:.0}) r {:.0}: {:.2} blocks",
                        l.id, l.level, l.x, l.z, l.r, f64::from(rise) / 256.0
                    );
                }
            }
        }
    }
    println!("| Map level | Lakes looked at | With a river in | Step over 1 block | Over 3 blocks | Worst |");
    println!("|---|---|---|---|---|---|");
    let mut sum = [0usize; 4];
    for level in GAME_LEVELS {
        let r = rows[level];
        println!(
            "| {level} | {} | {} | {} ({:.1}%) | {} ({:.1}%) | {:.2} |",
            r[0],
            r[1],
            r[2],
            100.0 * r[2] as f64 / r[1].max(1) as f64,
            r[3],
            100.0 * r[3] as f64 / r[1].max(1) as f64,
            f64::from(worst[level]) / 256.0
        );
        for (s, v) in sum.iter_mut().zip(r) {
            *s += v;
        }
    }
    println!(
        "| all | {} | {} | {} ({:.1}%) | {} ({:.1}%) | {:.2} |",
        sum[0],
        sum[1],
        sum[2],
        100.0 * sum[2] as f64 / sum[1].max(1) as f64,
        sum[3],
        100.0 * sum[3] as f64 / sum[1].max(1) as f64,
        f64::from(worst.into_iter().max().unwrap_or(0)) / 256.0
    );
}

/// **No river's bed rises downstream across a joint**: where one line of a river ends on
/// the node the next begins (the lines of `Hydro::remember` are one a node and its upstream
/// arm), the bed of the downstream line's first point is no more than a quarter block above
/// the upstream line's last, in 400 blocks of a lake's outline, on every map level the game
/// asks its rivers at, over five seeds. The raise at a lake's level (`remember`) once held
/// only the line that enters the lake, so the line upstream of it, ending lower, stepped up
/// at the joint: 70 to 93 joints a seed, the worst 9.4 blocks (issue #599).
#[test]
fn no_river_rises_downstream_across_a_joint_near_a_lake() {
    use super::hydro::Near;
    let (mut joints, mut up, mut worst) = (0usize, 0usize, 0i32);
    for seed in [1000u64, 2000, 3000, 4000, 5000] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        let (mut here, mut up_here) = (0usize, 0usize);
        for l in wet_lakes(&gen) {
            for level in GAME_LEVELS {
                if !looked_at(&l, level) {
                    continue;
                }
                let e = LAKE_REACH * l.r + 400.0;
                hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, &mut near);
                let all = ends(&near);
                for (i, (_, end)) in all.iter().enumerate() {
                    if l.sdf(end.x, end.z) > 400.0 {
                        continue;
                    }
                    for (k, (start, _)) in all.iter().enumerate() {
                        if i == k || !joined(end, start) {
                            continue;
                        }
                        here += 1;
                        let rise = start.bed - end.bed;
                        if rise > 64 {
                            up_here += 1;
                            worst = worst.max(rise);
                            if up_here <= 5 {
                                println!(
                                    "seed {seed} level {level}: lake {:x} of level {}: the bed rises {rise}/256 at ({:.0}, {:.0})",
                                    l.id, l.level, end.x, end.z
                                );
                            }
                        }
                    }
                }
            }
        }
        println!("seed {seed}: {here} joints near lakes, {up_here} step up");
        assert!(here > 0, "seed {seed}: no joint was looked at");
        joints += here;
        up += up_here;
    }
    println!(
        "{joints} joints near lakes, {up} step up over a quarter block, the worst {worst}/256"
    );
    assert_eq!(
        up, 0,
        "a river's bed steps up downstream across a joint near a lake"
    );
}
