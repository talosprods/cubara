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

/// The map levels the game asks its rivers at (`lod_level`): 3 under the blocks and the
/// near quads, 2 and 1 under the far ones.
const GAME_LEVELS: [usize; 3] = [1, 2, 3];

/// Whether lake `l` is looked at on map level `level`: on its own level and the next always,
/// two or three levels finer (thousands of nodes round one lake) every eighth lake by its id.
fn looked_at(l: &Lake, level: usize) -> bool {
    level >= l.level as usize
        && (level - l.level as usize <= 1 || l.r <= 300.0 || l.id.is_multiple_of(8))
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
    (a.x - b.x).abs() <= 0.01 && (a.z - b.z).abs() <= 0.01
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

/// The lakes a player meets a river's joints at: wet, left by the canyons' guard, up to 300
/// blocks in radius (those of map levels 1 and 2).
fn small_lakes(gen: &WorldGen) -> Vec<Lake> {
    wet_lakes(gen)
        .into_iter()
        .filter(|l| l.r <= 300.0 && !meets(gen, l, 0.0))
        .collect()
}

/// The most a river's bed steps up going downstream across a joint (where one line ends and
/// the next begins) within 400 blocks outside lake `l`'s outline, on the lines of map level
/// `level`, 1/256 block (0 or less: none rises). `None`: no joint lies there.
fn worst_step(hy: &hydro::Hydro, near: &mut hydro::Near, l: &Lake, level: usize) -> Option<i32> {
    let e = LAKE_REACH * l.r + 400.0;
    hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, near);
    let all = ends(near);
    let mut worst = None;
    for (_, end) in &all {
        if !(0.0..=400.0).contains(&l.sdf(end.x, end.z)) {
            continue;
        }
        for (start, _) in &all {
            if joined(end, start) {
                worst = Some(worst.unwrap_or(i32::MIN).max(start.bed - end.bed));
            }
        }
    }
    worst
}

/// The joints round the small lakes of one seed, on the lines a column reads (map level 3):
/// `[lakes, with a joint, stepping over a quarter block, over 1 block, over 3 blocks]` and
/// the worst step, 1/256 block.
fn steps_of_seed(seed: u64, hy: impl Fn(&WorldGen) -> hydro::Hydro) -> ([usize; 5], i32) {
    let gen = WorldGen::new(seed);
    let hy = hy(&gen);
    let mut near = hydro::Near::default();
    let (mut row, mut worst) = ([0usize; 5], 0i32);
    for l in small_lakes(&gen) {
        row[0] += 1;
        let Some(step) = worst_step(&hy, &mut near, &l, 3) else {
            continue;
        };
        row[1] += 1;
        row[2] += usize::from(step > 64);
        row[3] += usize::from(step > 256);
        row[4] += usize::from(step > 768);
        worst = worst.max(step);
        if step > 256 {
            println!(
                "seed {seed}: lake {:x} of level {} at ({:.0}, {:.0}) r {:.0}: {:.2} blocks",
                l.id,
                l.level,
                l.x,
                l.z,
                l.r,
                f64::from(step) / 256.0
            );
        }
    }
    println!(
        "| {seed} | {} | {} | {} | {} | {} | {:.2} |",
        row[0],
        row[1],
        row[2],
        row[3],
        row[4],
        f64::from(worst) / 256.0
    );
    (row, worst)
}

const STEPS_HEAD: &str = "| Seed | Small lakes | With a joint within 400 blocks | Step over 1/4 block | Over 1 block | Over 3 blocks | Worst |\n|---|---|---|---|---|---|---|";

/// **No river steps up into a lake across a joint** (issue #599): round every small lake of
/// five seeds (wet, left by the guard, up to 300 blocks in radius), on the lines a column
/// reads (map level 3), no joint within 400 blocks of the outline has the bed of the
/// downstream line's first point more than a block over the upstream line's last. The raise
/// at a lake's level (`Hydro::remember`) once held only the line that enters the lake, so the
/// line upstream of it, ending lower, stepped up at the joint: 33 of 558 lakes of seeds 1000
/// to 3000 by more than a block, 4 by more than three, the worst 9.4 blocks.
#[test]
fn no_river_rises_downstream_across_a_joint_near_a_lake() {
    println!("{STEPS_HEAD}");
    let (mut sum, mut worst) = ([0usize; 5], 0i32);
    for seed in [1000u64, 2000, 3000, 4000, 5000] {
        let (row, w) = steps_of_seed(seed, |gen| hydro::Hydro::new(gen.maps().clone()));
        assert!(
            row[1] >= 50,
            "seed {seed}: only {} lakes with a joint",
            row[1]
        );
        for (s, v) in sum.iter_mut().zip(row) {
            *s += v;
        }
        worst = worst.max(w);
    }
    println!(
        "| all | {} | {} | {} | {} | {} | {:.2} |",
        sum[0],
        sum[1],
        sum[2],
        sum[3],
        sum[4],
        f64::from(worst) / 256.0
    );
    assert_eq!(
        sum[3], 0,
        "a river's bed steps up by more than a block across a joint near a lake"
    );
}

/// The same joints with the lines as they were before the rule (`Hydro::walking(0)`): the
/// numbers before, for the table (a finder).
#[test]
#[ignore = "a measurement; prints its table"]
fn the_joint_steps_per_lake_before_the_rule() {
    println!("{STEPS_HEAD}");
    for seed in [1000u64, 2000, 3000, 4000, 5000] {
        steps_of_seed(seed, |gen| hydro::Hydro::new(gen.maps().clone()).walking(0));
    }
}

/// The line that starts where `last` ends (the next line down the river), as the query
/// `hy` draws it on map level `level`: its points, if there is one.
fn next_line(
    hy: &hydro::Hydro,
    near: &mut hydro::Near,
    last: &hydro::PiecePoint,
    level: usize,
) -> Option<Vec<hydro::PiecePoint>> {
    hy.near_area_of_level(
        [last.x - 1.0, last.z - 1.0],
        [last.x + 1.0, last.z + 1.0],
        level,
        near,
    );
    near.pieces()
        .find(|(_, p)| p.len() >= 2 && joined(last, &p[0]))
        .map(|(_, p)| p.to_vec())
}

/// **A river in a valley beside a perched lake is not raised** (issue #599): a line takes a
/// lake's level only when its river runs into that lake. Against the same lines drawn
/// without the rule (`Hydro::walking(0)`), on every map level the game asks its rivers at:
/// every line that ends within four spacings of a lake's outline has, at every point, the
/// higher of its own bed and the level of the lake its river enters, found here by following
/// the river line by line to a shore (as far as the rule looks: `LAKE_WALK` lines, or until
/// the river has fallen `LAKE_DIP`); a line whose river enters none is the line it was. Not
/// vacuous: lines that end within four spacings of a lake that stands over their bed, head
/// for it and do not run into it are counted (the lines a rule by distance and heading
/// raised, the worst 52 blocks), and so are the lines the rule does raise. Two seeds here
/// (81,478 lines, 2,047 raised, 6,384 beside a perched lake); seen green on five (188,166
/// lines, 5,650 raised, 13,232 beside a perched lake).
#[test]
fn a_river_in_a_valley_beside_a_perched_lake_is_not_raised() {
    use crate::worldgen::map::SPACING;
    let (mut judged, mut raised, mut valley) = (0usize, 0usize, 0usize);
    for seed in [1000u64, 2000] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let old = hy.clone().walking(0);
        let (mut near, mut was) = (hydro::Near::default(), hydro::Near::default());
        let (mut step, mut step_was) = (hydro::Near::default(), hydro::Near::default());
        for l in wet_lakes(&gen) {
            for level in GAME_LEVELS {
                if !looked_at(&l, level) || (l.r > 300.0 && !l.id.is_multiple_of(8)) {
                    continue;
                }
                let sp = SPACING[level];
                let e = LAKE_REACH * l.r + 5.0 * sp;
                let (min, max) = ([l.x - e, l.z - e], [l.x + e, l.z + e]);
                hy.near_area_of_level(min, max, level, &mut near);
                old.near_area_of_level(min, max, level, &mut was);
                assert_eq!(near.len(), was.len(), "the rule moves beds, not lines");
                let top = hydro::bed_height(l.h);
                for ((_, pts), (_, old_pts)) in near.pieces().zip(was.pieces()) {
                    let (start, end) = (pts[0], pts[pts.len() - 1]);
                    let old_end = old_pts[old_pts.len() - 1];
                    if pts.len() < 2 || !(0.0..=4.0 * sp).contains(&l.sdf(end.x, end.z)) {
                        continue;
                    }
                    let heads =
                        (end.x - start.x) * (l.x - end.x) + (end.z - start.z) * (l.z - end.z) > 0.0;
                    let beside = heads && top > old_end.bed + 256;
                    if pts == old_pts && !beside {
                        judged += 1;
                        continue;
                    }
                    // Down the river, line by line, to the first shore: the lake a line
                    // ends on the shore of stands at the bed of its last point.
                    let shore = |p: &hydro::PiecePoint, lakes: &[Lake]| {
                        lakes
                            .iter()
                            .find(|m| {
                                m.sdf(p.x, p.z).abs() < 1.5 && p.bed == hydro::bed_height(m.h)
                            })
                            .copied()
                    };
                    let mut into = shore(&end, near.lakes());
                    let (mut last, mut fallen) = (end, 0);
                    for _ in 0..hydro::LAKE_WALK {
                        if into.is_some() || fallen > hydro::LAKE_DIP {
                            break;
                        }
                        let Some(next) = next_line(&hy, &mut step, &last, level) else {
                            break;
                        };
                        let before = next_line(&old, &mut step_was, &last, level)
                            .expect("the same lines without the rule");
                        last = next[next.len() - 1];
                        // The lakes at the line's end, not those at its start.
                        hy.near_area_of_level(
                            [last.x - 2.0, last.z - 2.0],
                            [last.x + 2.0, last.z + 2.0],
                            level,
                            &mut step,
                        );
                        into = shore(&last, step.lakes());
                        fallen = old_end.bed - before[before.len() - 1].bed;
                    }
                    judged += 1;
                    let level_of = into.map_or(i32::MIN, |m| hydro::bed_height(m.h));
                    for (p, o) in pts.iter().zip(old_pts.iter()) {
                        assert!(
                            (p.x, p.z) == (o.x, o.z) && p.bed == o.bed.max(level_of),
                            "seed {seed} level {level}: lake {:x}: the line that ends at ({:.0}, {:.0}) has a bed of {} at ({:.0}, {:.0}), its own is {} and the lake its river enters stands at {:?}",
                            l.id, end.x, end.z, p.bed, p.x, p.z, o.bed, into.map(|m| hydro::bed_height(m.h))
                        );
                    }
                    raised += usize::from(pts != old_pts);
                    // Beside a perched lake: it ends near the lake, under its water,
                    // heading for it, and its river does not run into a lake.
                    if beside && into.is_none() {
                        valley += 1;
                        assert_eq!(
                            end.bed, old_end.bed,
                            "seed {seed} level {level}: a river beside lake {:x} is raised at ({:.0}, {:.0})",
                            l.id, end.x, end.z
                        );
                    }
                }
            }
        }
        println!("seed {seed}: {judged} lines judged so far, {raised} raised, {valley} beside a perched lake");
    }
    assert!(raised > 0, "no line takes the level of the lake ahead");
    assert!(valley >= 10, "only {valley} lines beside a perched lake");
}

/// The same joints by how many nodes down its river a line looks for its lake (a finder).
#[test]
#[ignore = "a measurement; prints its table"]
fn the_joint_steps_by_the_walk() {
    for walk in [16usize, 32, 64] {
        println!("walk {walk}\n{STEPS_HEAD}");
        for seed in [1000u64, 2000, 3000] {
            steps_of_seed(seed, |gen| {
                hydro::Hydro::new(gen.maps().clone()).walking(walk)
            });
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
            .map(|l| (((l.x - x) * (l.x - x) + (l.z - z) * (l.z - z)).sqrt(), l))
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

/// A wall on flat land along one line of surface heights: a rise or fall of 6 blocks or
/// more within 4 columns, with less than 3 blocks between the lowest and the highest of the
/// 48 columns on either side. Returns the index before the wall and its width.
fn walls_on(h: &[i32]) -> Vec<(usize, usize)> {
    let flat = |s: &[i32]| s.iter().max().unwrap() - s.iter().min().unwrap() < 3;
    let mut found = Vec::new();
    let mut i = 48;
    while i + 4 + 48 < h.len() {
        let hit = (1..=4).find(|w| (h[i + w] - h[i]).abs() >= 6);
        match hit {
            Some(w) if flat(&h[i - 47..=i]) && flat(&h[i + w..i + w + 48]) => {
                found.push((i, w));
                i += w + 48;
            }
            _ => i += 1,
        }
    }
    found
}

/// The cliff of `ordinary-near-500` (#602's pictures): the columns north of the stand, in
/// the game's world and in the same world without lakes, and what lies round them.
#[test]
#[ignore = "a finder; prints places"]
fn the_wall_north_of_a_stand() {
    let seed = crate::DEFAULT_SEED;
    let game = WorldGen::new(seed);
    let bare = WorldGen::with_maps(seed, Maps::with_canyons(super::maps_seed(seed)));
    let hy = hydro::Hydro::new(game.maps().clone());
    let mut near = hydro::Near::default();
    hy.near_area([117500.0, 47300.0], [118700.0, 48100.0], 0, &mut near);
    for l in near.lakes() {
        println!("LAKE {l:?} top {}", hydro::bed_height(l.h) as f64 / 256.0);
    }
    println!("POOLS {}", near.pools().len());
    for p in near.pools().iter().take(40) {
        println!("POOL {p:?}");
    }
    for (piece, pts) in near.pieces() {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        if (a.x - 118133.0).abs() < 400.0 && (a.z - 47700.0).abs() < 400.0 {
            println!(
                "LINE level {} node ({}, {}) arm {}: ({:.0}, {:.0}) bed {:.1} state {} hw {:.1} -> ({:.0}, {:.0}) bed {:.1} state {} hw {:.1}; {} points",
                piece.level, piece.gx, piece.gz, piece.arm,
                a.x, a.z, f64::from(a.bed) / 256.0, a.state, a.half_width,
                b.x, b.z, f64::from(b.bed) / 256.0, b.state, b.half_width,
                pts.len()
            );
        }
    }
    for x in [118053, 118133, 118213] {
        for z in (47452..47960).step_by(2) {
            let (g, b) = (game.ground_at(x, z), bare.ground_at(x, z));
            println!(
                "COL {x} {z}: game {} water {:?} flow {} dry {} plain {} | no lakes {} water {:?} flow {} dry {}",
                g.surface, g.water, g.flow, g.dry_bed, game.height_without_rivers(x, z),
                b.surface, b.water, b.flow, b.dry_bed
            );
        }
    }
}

/// The tops (the ground the sky sees, pits of caves included) in front of the stand of
/// `ordinary-near-500`, as surface minus top per column, 2 blocks apart, in the game's world
/// and without lakes.
#[test]
#[ignore = "a finder; prints places"]
fn the_wall_in_front_of_the_stand_by_its_tops() {
    let seed = crate::DEFAULT_SEED;
    let game = WorldGen::new(seed);
    let bare = WorldGen::with_maps(seed, Maps::with_canyons(super::maps_seed(seed)));
    for (name, gen) in [("game", &game), ("no lakes", &bare)] {
        println!("TOPS {name}: stand at (118133, 47452); a row per z, x from 118073 to 118193; depth of the pit, '.' none");
        for z in (47446..47530).step_by(2) {
            let row: String = (118073..118195)
                .step_by(2)
                .map(|x| {
                    let c = gen.column(x, z);
                    match c.surface - c.top {
                        0 => '.',
                        d @ 1..=9 => char::from(b'0' + d as u8),
                        _ => '#',
                    }
                })
                .collect();
            let c = gen.column(118133, z);
            println!(
                "TOPS {name} z {z}: {row} surface {} top {} water {:?}",
                c.surface, c.top, c.water_top
            );
        }
    }
}

/// How often a wall stands on flat low land (`walls_on`), over the tops (the ground the sky
/// sees, so the pit a cave opens counts): 100 places of 1 km x 1 km of the game's seed, on
/// lines 16 blocks apart both ways. A wall is a pit's when the columns at its foot stand
/// under their surface.
#[test]
#[ignore = "a measurement; prints its table"]
fn the_walls_on_flat_low_land_counted() {
    let seed = crate::DEFAULT_SEED;
    let game = WorldGen::new(seed);
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 33) % 400_000) as i32 - 200_000
    };
    // [any wall, a cave's pit, the surface's own, a pit 16 columns or more across]
    let mut places = [0usize; 4];
    let mut walls = [0usize; 4];
    let mut done = 0;
    while done < 100 {
        let (x0, z0) = (next(), next());
        let mid = game.maps().ground(x0 + 500, z0 + 500) / 256;
        if !(2..=80).contains(&mid) {
            continue;
        }
        done += 1;
        let mut here = [0usize; 4];
        let mut first: Option<(i32, i32, i32, usize)> = None;
        for along_x in [true, false] {
            for line in (0..1000).step_by(16) {
                let at = |i: usize| {
                    if along_x {
                        (x0 + i as i32, z0 + line)
                    } else {
                        (x0 + line, z0 + i as i32)
                    }
                };
                let c: Vec<_> = (0..1000).map(|i| game.column(at(i).0, at(i).1)).collect();
                let h: Vec<i32> = c.iter().map(|c| c.top).collect();
                for (i, w) in walls_on(&h) {
                    let foot = if h[i] < h[i + w] { i } else { i + w };
                    let pit = c[foot].top < c[foot].surface;
                    // How many columns of the line the pit is across, from the foot.
                    let mut across = 0;
                    if pit {
                        let (mut a, mut b) = (foot, foot);
                        while a > 0 && c[a - 1].top < c[a - 1].surface {
                            a -= 1;
                        }
                        while b + 1 < 1000 && c[b + 1].top < c[b + 1].surface {
                            b += 1;
                        }
                        across = b - a + 1;
                    }
                    here[0] += 1;
                    here[1] += usize::from(pit);
                    here[2] += usize::from(!pit);
                    here[3] += usize::from(across >= 16);
                    if first.is_none() {
                        first = Some((at(i).0, at(i).1, h[i + w] - h[i], across));
                    }
                }
            }
        }
        for k in 0..4 {
            walls[k] += here[k];
            places[k] += usize::from(here[k] > 0);
        }
        println!(
            "PLACE ({x0}, {z0}) ground {mid}: walls {} a pit's {} the surface's {} pits 16 across {}; first {first:?}",
            here[0], here[1], here[2], here[3]
        );
    }
    println!("| | Any wall | A cave's pit | The surface's own | A pit 16 columns or more across |");
    println!("|---|---|---|---|---|");
    println!(
        "| Places of 100 | {} | {} | {} | {} |",
        places[0], places[1], places[2], places[3]
    );
    println!(
        "| Walls met on the lines | {} | {} | {} | {} |",
        walls[0], walls[1], walls[2], walls[3]
    );
}

/// The pits of caves on flat low land, whatever their floor: over the same 100 places, on
/// lines 16 blocks apart one way, the columns whose top stands 6 blocks or more under their
/// surface while the surface itself moves less than 3 blocks over the 48 columns either side.
#[test]
#[ignore = "a measurement; prints its table"]
fn the_pits_on_flat_low_land_counted() {
    let game = WorldGen::new(crate::DEFAULT_SEED);
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 33) % 400_000) as i32 - 200_000
    };
    let (mut places, mut runs, mut deep, mut all, mut done) = (0, 0, 0usize, 0usize, 0);
    let mut widths: Vec<usize> = Vec::new();
    let mut depths: Vec<i32> = Vec::new();
    while done < 100 {
        let (x0, z0) = (next(), next());
        let mid = game.maps().ground(x0 + 500, z0 + 500) / 256;
        if !(2..=80).contains(&mid) {
            continue;
        }
        done += 1;
        let mut here = 0;
        for line in (0..1000).step_by(16) {
            let c: Vec<_> = (0..1000).map(|i| game.column(x0 + i, z0 + line)).collect();
            all += c.len();
            let mut i = 48;
            while i + 48 < c.len() {
                if c[i].surface - c[i].top < 6 {
                    i += 1;
                    continue;
                }
                let mut j = i;
                let mut most = 0;
                while j + 48 < c.len() && c[j].surface - c[j].top >= 6 {
                    most = most.max(c[j].surface - c[j].top);
                    j += 1;
                }
                let s: Vec<i32> = c[i - 48..j + 48].iter().map(|c| c.surface).collect();
                if s.iter().max().unwrap() - s.iter().min().unwrap() < 3 + (j - i) as i32 / 16 {
                    here += 1;
                    deep += j - i;
                    widths.push(j - i);
                    depths.push(most);
                }
                i = j + 1;
            }
        }
        runs += here;
        places += usize::from(here > 0);
    }
    widths.sort_unstable();
    depths.sort_unstable();
    let mid = |v: &[i32]| v.get(v.len() / 2).copied().unwrap_or(0);
    println!(
        "PITS: {places} of 100 places hold one; {runs} crossings on 6,300 lines of 1,000 columns; {deep} of {all} columns 6 or more under their surface; across: median {} most {}; deepest column of a crossing: median {} most {}",
        widths.get(widths.len() / 2).copied().unwrap_or(0),
        widths.last().copied().unwrap_or(0),
        mid(&depths),
        depths.last().copied().unwrap_or(0)
    );
}

/// The one wall of the surface's own that `the_walls_on_flat_low_land_counted` met, at
/// (93986, 174853): what stands there.
#[test]
#[ignore = "a finder; prints places"]
fn the_wall_of_the_surface_at_one_place() {
    let seed = crate::DEFAULT_SEED;
    let game = WorldGen::new(seed);
    let plain = WorldGen::with_maps(seed, Maps::with_lakes(super::maps_seed(seed)));
    let (x0, z0) = (93986, 174853);
    let hy = hydro::Hydro::new(game.maps().clone());
    let mut near = hydro::Near::default();
    let (fx, fz) = (f64::from(x0), f64::from(z0));
    hy.near_area(
        [fx - 600.0, fz - 600.0],
        [fx + 600.0, fz + 600.0],
        0,
        &mut near,
    );
    for l in near.lakes() {
        println!(
            "LAKE {l:?} top {}",
            f64::from(hydro::bed_height(l.h)) / 256.0
        );
    }
    println!("POOLS {}", near.pools().len());
    for (piece, pts) in near.pieces() {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        if (a.x - fx).abs() < 150.0 && (a.z - fz).abs() < 150.0 {
            println!(
                "LINE level {} arm {}: ({:.0}, {:.0}) bed {:.1} state {} hw {:.1} -> ({:.0}, {:.0}) bed {:.1}",
                piece.level, piece.arm, a.x, a.z, f64::from(a.bed) / 256.0, a.state, a.half_width,
                b.x, b.z, f64::from(b.bed) / 256.0
            );
        }
    }
    for x in x0 - 40..x0 + 48 {
        let g = game.ground_at(x, z0);
        println!(
            "COL {x}: surface {} water {:?} flow {} dry {} cover {:?} before rivers {} carved {} lifted {} | no canyons {}",
            g.surface, g.water, g.flow, g.dry_bed, g.cover,
            game.height_without_rivers(x, z0),
            game.carved_at(x, z0).0.div_euclid(256),
            game.lifted_at(x, z0),
            plain.ground_at(x, z0).surface
        );
    }
    for z in (z0 - 96..z0 + 100).step_by(8) {
        let row: Vec<String> = (x0 - 96..x0 + 100)
            .step_by(8)
            .map(|x| format!("{:3}", game.ground_at(x, z).surface))
            .collect();
        println!("MAP z {z}: {}", row.join(" "));
    }
}
