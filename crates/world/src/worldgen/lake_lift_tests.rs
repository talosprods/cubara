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

/// Issue #602 (a), a finder: the lines that start at their own bed again after a line that
/// left a lake held at its level, with their places, on the three map levels the game asks
/// (3 round the small lakes), on the game's seed and five more.
#[test]
#[ignore = "a finder; prints places"]
fn the_held_lines_out_found() {
    use crate::worldgen::map::SPACING;
    println!(
        "| Seed | Level | Pairs | With a held line out | Over 1/4 | Over 1 | Over 3 | Worst |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for seed in [crate::DEFAULT_SEED, 1000, 2000, 3000, 4000, 5000] {
        let gen = WorldGen::new(seed);
        let hy = hydro::Hydro::new(gen.maps().clone());
        let mut near = hydro::Near::default();
        let mut found: Vec<(i32, usize, Lake, [f64; 2], i32)> = Vec::new();
        let mut rows = [[0usize; 5]; 4];
        for l in wet_lakes(&gen) {
            for level in GAME_LEVELS {
                if !looked_at(&l, level) || (level == 3 && l.r > 300.0) {
                    continue;
                }
                rows[level][0] += 1;
                let e = LAKE_REACH * l.r + 8.0 * SPACING[level];
                hy.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, &mut near);
                let lines = ends(&near);
                let top = hydro::bed_height(l.h);
                let mut out: Option<(i32, [f64; 2], i32)> = None;
                for (first, last) in &lines {
                    if first.bed != top || l.sdf(first.x, first.z).abs() >= 1.5 {
                        continue;
                    }
                    for (start, _) in &lines {
                        if joined(last, start) {
                            let step = (start.bed - last.bed).max(0);
                            if out.is_none_or(|o| step > o.0) {
                                out = Some((step, [start.x, start.z], last.bed));
                            }
                        }
                    }
                }
                let Some((step, at, before)) = out else {
                    continue;
                };
                let r = &mut rows[level];
                r[1] += 1;
                r[2] += usize::from(step > 64);
                r[3] += usize::from(step > 256);
                r[4] += usize::from(step > 768);
                found.push((step, level, l, at, before));
            }
        }
        for level in GAME_LEVELS {
            let r = rows[level];
            let worst = found
                .iter()
                .filter(|f| f.1 == level)
                .map(|f| f.0)
                .max()
                .unwrap_or(0);
            println!(
                "| {seed} | {level} | {} | {} | {} | {} | {} | {:.2} |",
                r[0],
                r[1],
                r[2],
                r[3],
                r[4],
                f64::from(worst) / 256.0
            );
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        for level in GAME_LEVELS {
            let of: Vec<_> = found.iter().filter(|f| f.1 == level && f.0 > 256).collect();
            // The three worst and the one in the middle of those over a block.
            let mut pick: Vec<usize> = (0..of.len().min(3)).collect();
            if of.len() > 3 {
                pick.push(of.len() / 2);
            }
            for i in pick {
                let (step, _, l, at, before) = of[i];
                println!(
                    "PLACE seed {seed} level {level} rank {i}/{}: step {:.2} at ({:.0}, {:.0}), bed {:.2} -> {:.2}; lake {:x} of level {} at ({:.0}, {:.0}) r {:.0} top {:.2} ground there {}",
                    of.len(),
                    f64::from(*step) / 256.0,
                    at[0],
                    at[1],
                    f64::from(*before) / 256.0,
                    f64::from(before + step) / 256.0,
                    l.id,
                    l.level,
                    l.x,
                    l.z,
                    l.r,
                    f64::from(hydro::bed_height(l.h)) / 256.0,
                    gen.maps().ground(at[0] as i32, at[1] as i32) / 256,
                );
            }
        }
    }
}

/// A finder for pictures (#602): the stands on the ground from which both a joint and its
/// lake's middle are in sight, 500 to 800 blocks away (inside the blocks) and 1,500 to 2,500
/// (on the far terrain), on the game's seed.
#[test]
#[ignore = "a finder; prints places"]
fn the_stands_in_sight_of_a_joint_found() {
    let gen = WorldGen::new(crate::DEFAULT_SEED);
    let ground = |x: f64, z: f64| f64::from(gen.maps().ground(x as i32, z as i32)) / 256.0;
    // The least room between the line of sight and the ground, past the first 48 blocks.
    let room = |from: [f64; 3], to: [f64; 3]| {
        let len = ((to[0] - from[0]).powi(2) + (to[2] - from[2]).powi(2)).sqrt();
        let steps = (len / 8.0) as usize;
        let mut least = f64::MAX;
        for i in 6..steps {
            let t = i as f64 / steps as f64;
            let at = [0, 1, 2].map(|k| from[k] + (to[k] - from[k]) * t);
            least = least.min(at[1] - ground(at[0], at[2]));
        }
        least
    };
    for (name, joint, lake, top) in [
        ("worst", [-56836.0, -7236.0], [-56926.0, -7372.0], 285.03),
        ("ordinary", [118133.0, 47952.0], [117931.0, 47781.0], 24.11),
    ] {
        let to_joint = [joint[0], ground(joint[0], joint[1]) + 1.0, joint[1]];
        let to_lake = [lake[0], top, lake[1]];
        for (what, radii) in [
            ("near", [500.0, 650.0, 800.0]),
            ("far", [1500.0, 2000.0, 2500.0]),
        ] {
            let mut found = Vec::new();
            for r in radii {
                for b in 0..32 {
                    let a = f64::from(b) * std::f64::consts::TAU / 32.0;
                    let (x, z) = (
                        (joint[0] + r * a.cos()).floor(),
                        (joint[1] + r * a.sin()).floor(),
                    );
                    let eye = [x + 0.5, ground(x, z) + 2.6, z + 0.5];
                    let least = room(eye, to_joint).min(room(eye, to_lake));
                    found.push((least, r, b, eye));
                }
            }
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (least, r, b, eye) in found.iter().take(4) {
                println!(
                    "STAND {name} {what}: room {least:.1} from {r:.0} blocks, bearing {b}/32: --stand {:.0},{:.0} (eye {:.1}); the joint at ({:.0}, {:.1}, {:.0})",
                    eye[0] - 0.5,
                    eye[2] - 0.5,
                    eye[1],
                    to_joint[0],
                    to_joint[1],
                    to_joint[2]
                );
            }
        }
    }
}
