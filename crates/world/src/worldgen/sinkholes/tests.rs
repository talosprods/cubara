//! The sinkholes (`docs/CAVES.md` §4.6, step 4). Each test has been seen to fail with the
//! code it guards broken on purpose; the pull request lists what was injected and what
//! caught it.

use std::collections::{BTreeMap, VecDeque};

use super::*;
use crate::node::NodeKey;
use crate::worldgen::canyon::tests_walls::fixture;
use crate::worldgen::canyon::Kind;
use crate::worldgen::map::hashing::hash;
use crate::worldgen::map::maps::{Maps, VALLEY_SQUARE};
use crate::worldgen::tests::{tree_blocks, DEFAULT_TEST_SEED};
use crate::World;

/// The land that most of these look at: so many blocks a side, round the origin.
const SIDE: i32 = 4_096;

/// The game's land, and the sinkholes in it.
fn land() -> (WorldGen, Vec<Sinkhole>) {
    let gen = WorldGen::new(DEFAULT_TEST_SEED);
    let holes = gen.sinkholes([-SIDE / 2; 2], [SIDE / 2 - 1; 2]);
    (gen, holes)
}

/// The columns that a sinkhole may reach, and so many more on every side.
fn round(hole: &Sinkhole, more: i32) -> [[i32; 2]; 2] {
    let at = column_of(hole.mouth);
    [at.map(|v| v - REACH - more), at.map(|v| v + REACH + more)]
}

/// The place so far into the cave from the foot of the wall, and so far to the side.
fn within(hole: &Sinkhole, far: i64, aside: i64) -> Place {
    let ([x, z], [a, b]) = (hole.mouth, hole.into);
    [
        x + (a * far - b * aside) / UNIT,
        z + (b * far + a * aside) / UNIT,
    ]
}

fn columns([min, max]: [[i32; 2]; 2]) -> impl Iterator<Item = [i32; 2]> {
    (min[1]..=max[1]).flat_map(move |z| (min[0]..=max[0]).map(move |x| [x, z]))
}

/// **They are few, and no two of them meet**: some two to a square kilometre of land.
#[test]
fn sinkholes_are_few() {
    let (gen, holes) = land();
    let step = SIDE / 64;
    let is_dry = |k: &i32| {
        let [x, z] = [k % 64, k / 64].map(|v| v * step - SIDE / 2);
        gen.land_at(x, z).water.is_none()
    };
    let km2 = (0..64 * 64).filter(is_dry).count() as f64 * f64::from(step * step) / 1e6;
    let each = holes.len() as f64 / km2;
    println!(
        "{} sinkholes, {each:.2} to a square kilometre of land",
        holes.len()
    );
    assert!((1.5..2.5).contains(&each), "{each:.2}");
    for (k, hole) in holes.iter().enumerate() {
        for other in &holes[..k] {
            let far = apart2(hole.mouth, other.mouth).isqrt() / BLOCK;
            let what = || format!("{:?} and {:?}", hole.mouth, other.mouth);
            assert!(
                far > 2 * i64::from(REACH),
                "{far} blocks between {}",
                what()
            );
        }
    }
}

/// **None reaches farther than it says**, whatever its size and however it bends: what
/// asks for the sinkholes of an area would miss it there.
#[test]
fn a_sinkhole_keeps_to_its_reach() {
    let (_, holes) = land();
    let reach = i64::from(REACH);
    let mut farthest = 0;
    for (k, hole) in (0..).zip(holes.iter().cycle().take(120)) {
        // The largest there can be, bent and slanted every way.
        let turned = |which: i64, most: i64| {
            let h = hash(7, k, which);
            [-most, 0, most][one_of(h, 0, 3) as usize]
        };
        let shape = Shape {
            floor: FLOOR[1].into(),
            slope: SLOPE_RUN[1],
            wall: WALL_RUN[1].into(),
            sides: SIDE_RUN[1].into(),
            wide: WIDE_RUN[1].into(),
            bend: turned(0, BEND),
            skew: turned(1, SKEW),
            ..hole.shape
        };
        let hole = Sinkhole { shape, ..*hole };
        let every_other = || (-reach - 8..=reach + 8).step_by(2);
        for (x, z) in every_other().flat_map(|z| every_other().map(move |x| (x, z))) {
            let [i, j] = hole.mouth;
            if hole.left([i + x * BLOCK, j + z * BLOCK]) < UNIT {
                farthest = farthest.max((x * x + z * z).isqrt());
            }
        }
    }
    println!("the farthest that one reaches: {farthest} blocks of {REACH}");
    assert!((reach - 16..reach).contains(&farthest), "{farthest}");
}

/// **What asks for those that reach a column gets it**, from its farthest column too.
#[test]
fn a_sinkhole_is_found_from_its_farthest_column() {
    let (gen, holes) = land();
    let mut farthest = 0;
    for hole in &holes {
        let mouth = column_of(hole.mouth);
        let far = |[x, z]: [i32; 2]| (x - mouth[0]).abs().max((z - mouth[1]).abs());
        let in_it = columns(round(hole, 0)).filter(|&[x, z]| hole.left(middle(x, z)) < UNIT);
        let end = in_it.max_by_key(|&at| far(at)).expect("a column of it");
        farthest = farthest.max(far(end));
        let found = gen.sinkholes(end, end);
        let is_found = found.iter().any(|one| one.mouth == hole.mouth);
        assert!(is_found, "not from {end:?}: {hole:?}");
    }
    println!("the farthest column of one lies {farthest} blocks from its mouth");
    assert!(farthest > REACH / 2 + 4, "{farthest}");
}

/// **The land is the same land, but where it sank**: there it lies lower and nowhere
/// deeper than the far land allows for, with the land's grass on it or as bare rock, and
/// only in that rock a cave opens columns.
#[test]
fn the_ground_is_whole_but_for_sinkholes() {
    let (gen, holes) = land();
    let before = gen.without_caves();
    let (mut grass, mut rock, mut opened) = (0, 0, 0);
    for hole in &holes {
        let [min, max] = round(hole, 8);
        let [before, gen] = [&before, &gen].map(|gen| gen.tiled(min, max));
        let low = hole.floor - 1;
        for [x, z] in columns([min, max]) {
            let (was, is) = (before.ground_at(x, z), gen.ground_at(x, z));
            let column = gen.column(x, z);
            assert_eq!(gen.has_sunk(x, z), is.sunk);
            if !is.sunk {
                assert_eq!(is, was, "({x}, {z})");
                assert_eq!(column.top, is.surface, "({x}, {z}) has a hole in it");
                continue;
            }
            assert!(is.surface <= was.surface, "({x}, {z}) rose");
            assert!(is.surface >= low, "({x}, {z}) lies under the cave's floor");
            assert!(was.surface - is.surface <= DEEPEST, "({x}, {z})");
            let as_it_was = Ground {
                surface: was.surface,
                cover: was.cover,
                sunk: false,
                ..is
            };
            assert_eq!(as_it_was, was, "({x}, {z})");
            match is.cover {
                Cover::Land => {
                    assert_eq!(column.top, is.surface, "({x}, {z}) has a hole in it");
                    grass += 1;
                }
                Cover::Bare => rock += 1,
                cover => panic!("({x}, {z}) wears {cover:?}"),
            }
            if column.top < is.surface {
                let is_solid = |y: i32| gen.solid_on(x, y, z, is.surface);
                assert!(is_solid(column.top), "({x}, {z}) stands on no floor");
                let mut over = column.top + 1..=is.surface;
                assert!(!over.any(is_solid), "({x}, {z})");
                opened += 1;
            }
        }
    }
    println!("sunk with its grass on {grass}, as bare rock {rock}, and of that open {opened}");
    assert!(grass > 20 * holes.len() && rock > 20 * holes.len());
    assert!(opened > 5 * holes.len(), "{opened}");
}

/// **It lies well on the land**: grass all the way down the middle of its slope to the
/// level floor before the mouth, bare rock over the cave, and the land over the cave the highest, or nearly, with as much of it on
/// the one side as on the other.
#[test]
fn a_sinkhole_lies_well_on_the_land() {
    let (gen, holes) = land();
    let before = gen.without_caves();
    for hole in &holes {
        let [min, max] = round(hole, 0);
        let [before, gen] = [&before, &gen].map(|gen| gen.tiled(min, max));
        let at = |blocks: i64| column_of(hole.place(blocks * BLOCK, 0));
        for k in LEVEL / BLOCK + 1..=hole.slope_ends() / BLOCK {
            let [x, z] = at(k);
            let cover = gen.ground_at(x, z).cover;
            assert_eq!(cover, Cover::Land, "({x}, {z}): {hole:?}");
        }
        let is_rock = |k: i64| {
            let [x, z] = at(-k);
            gen.ground_at(x, z).cover == Cover::Bare
        };
        // (Where the rock stands out, the wall is before the mouth, on the floor.)
        assert!((-2..=8).any(is_rock), "no wall: {hole:?}");
        // The land before it sank, over the cave's floor.
        let over = |[x, z]: [i32; 2]| before.ground_at(x, z).surface + 1 - hole.floor;
        let [left, right] = hole.sides().map(|at| over(column_of(at)));
        let wall = over(at(-hole.shape.wall / BLOCK - 3));
        let end = over(at(hole.slope_ends() / BLOCK));
        let rim = [end, left, wall, right];
        assert!((left - right).abs() <= 6, "{rim:?}: {hole:?}");
        assert!(left.max(right) <= wall + 6, "{rim:?}: {hole:?}");
        assert!((13..=25).contains(&wall), "{rim:?}: {hole:?}");
        assert!((-9..=18).contains(&end), "{rim:?}: {hole:?}");
    }
}

/// **And it would on any land**, not only where a cave happens to lie under it: over every
/// node of the cracks, in ten directions. (Few of a land's saddles have a cave.)
#[test]
fn land_that_lies_ill_is_refused_whatever_lies_under_it() {
    let gen = WorldGen::new(DEFAULT_TEST_SEED);
    let net = &gen.cracks.as_ref().expect("a world with cracks").net;
    let land = gen.unsunk();
    let ways = TURNS.map(|(up, _)| [up, up.map(|v| -v)]).concat();
    let (mut asked, mut taken, mut too_deep) = (0, 0, 0);
    let nodes = net.nodes_near([-SIDE / 2; 2], [SIDE / 2 - 1; 2], 0);
    // (The last is deeper than any: there the land beside the mouth can lie too high.)
    let depths = [DEPTH[0], (DEPTH[0] + DEPTH[1]) / 2, DEPTH[1], DEEPEST - 2];
    for (depth, (node, mouth)) in depths
        .into_iter()
        .flat_map(|depth| nodes.iter().map(move |&node| (depth, node)))
    {
        let floor = land.top_at(mouth) + 1 - depth;
        let shape = Shape::of(net, node);
        for &up in &ways {
            asked += 1;
            let hole = Sinkhole {
                mouth,
                floor,
                up,
                into: up.map(|v| -v),
                shape,
            };
            let Some((_, hole)) = land.lies_for(hole) else {
                continue;
            };
            taken += 1;
            let over = |at: Place| land.top_at(at) + 1 - floor;
            let [left, right] = hole.sides().map(over);
            let wall = over(hole.place(-hole.shape.wall - 3 * BLOCK, 0));
            let what = || format!("{:?}: {hole:?}", [left, wall, right]);
            assert!((left - right).abs() <= TILT, "one side is high, {}", what());
            assert!(left.max(right) <= wall + TILT, "a low wall, {}", what());
            assert!((WALL[0]..=WALL[1]).contains(&wall), "{}", what());
            // And nowhere in it may the land sink deeper than the far land allows for.
            let is_deep = |[x, z]: [i32; 2]| {
                let at = middle(3 * x + 1, 3 * z + 1);
                hole.left(at) < UNIT && land.top_at(at) > floor - 1 + DEEPEST
            };
            let squares = round(&hole, 0).map(|at| at.map(|v| v.div_euclid(3)));
            if too_deep < 40 && columns(squares).any(is_deep) {
                too_deep += 1;
                assert!(
                    !land.sinks_well(&hole, &OnceCell::new()),
                    "too deep, {}",
                    what()
                );
            }
        }
    }
    println!("{taken} of {asked} lie well, {too_deep} of them too deep");
    assert!(taken.min(asked - taken) > 1_000, "{taken} of {asked}");
    assert!(too_deep >= 10, "{too_deep}");
}

/// **Its floor is dry land**: over the sea's level, however low the land lies, and as far
/// under the land as a sinkhole is deep. (Round the origin no cave lies ready for one so
/// near the sea, so the rule is asked by itself.)
#[test]
fn no_floor_lies_under_the_sea() {
    let [least, most] = DEPTH;
    for land in SEA_LEVEL - 20..SEA_LEVEL + 60 {
        let floors = floors_under(land);
        let is_right =
            |floor: i32| floor > SEA_LEVEL && (least..=most).contains(&(land + 1 - floor));
        assert!(floors.clone().all(is_right), "{land}: {floors:?}");
        if land > SEA_LEVEL + most {
            assert_eq!(floors.len() as i32, most - least + 1, "{land}: {floors:?}");
        }
    }
}

/// **It is dry**: its floor lies over the sea's level, and no water stands or runs in it
/// or right beside it.
#[test]
fn a_sinkhole_is_dry() {
    let (gen, holes) = land();
    for hole in holes {
        assert!(hole.floor > SEA_LEVEL, "{hole:?}");
        let [min, max] = round(&hole, 1);
        let gen = gen.tiled(min, max);
        for [x, z] in columns(round(&hole, 0)) {
            if !gen.has_sunk(x, z) {
                continue;
            }
            for [dx, dz] in GROUND_DIRECTIONS {
                let there = gen.ground_at(x + dx, z + dz);
                let is_wet = there.water.is_some() || there.in_a_river();
                assert!(!is_wet, "({x}, {z})");
            }
        }
    }
}

/// **Wet land is refused**: water standing, a river running or a lake's bank in what would
/// sink, right beside it, or farther off where the look round falls. No sinkhole of the tested land
/// lies near water, so a column of its own real ground is wetted by hand. (Farther off,
/// between the columns that are looked at, water is not seen.)
#[test]
fn a_sinkhole_with_wet_land_is_refused() {
    let (gen, holes) = land();
    let hole = holes[0];
    let [min, max] = round(&hole, 0);
    let before = gen.unsunk().tiled(min, max);
    let now = gen.tiled(min, max);
    let sunk = |x: i32, z: i32| now.has_sunk(x, z);
    let beside = |[x, z]: [i32; 2]| {
        GROUND_DIRECTIONS
            .iter()
            .any(|[dx, dz]| sunk(x + dx, z + dz))
    };
    let looked_at = |[x, z]: [i32; 2]| x % 4 == 0 && z % 4 == 0;
    // Away from the edge of the square, so that every neighbour lies in it.
    let inner = [min.map(|v| v + 1), max.map(|v| v - 1)];
    let first = |is: &dyn Fn([i32; 2]) -> bool| columns(inner).find(|&at| is(at)).expect("one");
    let cases = [
        ("in it", first(&|[x, z]| sunk(x, z)), false),
        (
            "right beside it",
            first(&|at @ [x, z]| !sunk(x, z) && beside(at) && !looked_at(at)),
            false,
        ),
        (
            "farther off, looked at",
            first(&|at @ [x, z]| !sunk(x, z) && !beside(at) && looked_at(at)),
            false,
        ),
        (
            "farther off, not looked at",
            first(&|at @ [x, z]| !sunk(x, z) && !beside(at) && !looked_at(at)),
            true,
        ),
    ];
    let dry = |x: i32, z: i32| before.ground_at(x, z);
    assert!(hole.lies_dry(dry, |_, _| false), "{hole:?}");
    for (name, wet, is_taken) in cases {
        for wetness in ["standing", "a river", "a bank"] {
            let ground = |x: i32, z: i32| {
                let own = before.ground_at(x, z);
                if [x, z] != wet {
                    own
                } else if wetness == "a river" {
                    Ground { flow: 1, ..own }
                } else if wetness == "a bank" {
                    let bank = Some(own.surface);
                    Ground { bank, ..own }
                } else {
                    let water = Some(own.surface + 1);
                    Ground { water, ..own }
                }
            };
            let taken = hole.lies_dry(ground, |_, _| false);
            assert_eq!(taken, is_taken, "{wetness} {name}");
        }
    }
}

/// **A person walks down into it, on into the cave, and out again**: from the land at the
/// end of the slope, and a hundred blocks of way under the ground. No step up or down is
/// more than one block, so whatever he walks he can walk back; and no shaft opens in the
/// floor before the cave.
#[test]
fn a_sinkhole_can_be_walked_in_and_out() {
    let (gen, holes) = land();
    for hole in holes {
        let gen = gen.tiled(round(&hole, PASSAGE)[0], round(&hole, PASSAGE)[1]);
        // Just beyond the end of the slope.
        let mut out = (0..).map(|k| column_of(hole.place(hole.slope_ends() / 2 + k * BLOCK, 0)));
        let start = out.find(|&[x, z]| !gen.has_sunk(x, z)).expect("an end");
        let ground = |x: i32, z: i32| gen.surface_height(x, z);
        // He keeps to the sinkhole and the cave.
        let is_near = |[x, _, z]: [i32; 3]| {
            let far = (x - start[0]).abs().max((z - start[1]).abs());
            far <= 4 || gen.has_sunk(x, z)
        };
        let is_open = |[x, y, z]: [i32; 3]| !gen.is_solid(x, y, z);
        let stands = |[x, y, z]: [i32; 3]| {
            !is_open([x, y - 1, z]) && is_open([x, y, z]) && is_open([x, y + 1, z])
        };
        let step = |[x, y, z]: [i32; 3], [dx, dz]: [i32; 2]| {
            [0, 1, -1].into_iter().find_map(|dy| {
                let to = [x + dx, y + dy, z + dz];
                let head = y.max(y + dy) + 1;
                let is_clear = is_open([x, head, z]) && is_open([to[0], head, to[2]]);
                (is_clear && stands(to)).then_some(to)
            })
        };
        let first = [start[0], ground(start[0], start[1]) + 1, start[1]];
        let mut under = BTreeMap::from([(first, 0)]);
        let mut next = VecDeque::from([first]);
        let mut longest = 0;
        while let Some(at) = next.pop_front() {
            let way = under[&at];
            longest = longest.max(way);
            if longest >= 100 {
                break;
            }
            for to in GROUND_DIRECTIONS.into_iter().filter_map(|d| step(at, d)) {
                let is_under = to[1] <= ground(to[0], to[2]);
                if (is_under || is_near(to)) && !under.contains_key(&to) {
                    under.insert(to, if is_under { way + 1 } else { 0 });
                    next.push_back(to);
                }
            }
        }
        assert!(
            longest >= 100,
            "{longest} blocks under the ground: {hole:?}"
        );
        let at = column_of(hole.mouth);
        for [x, z] in columns([at.map(|v| v - 3), at.map(|v| v + 3)]) {
            let is_floor = gen.is_solid(x, hole.floor - 1, z);
            assert!(is_floor, "a shaft at ({x}, {z}): {hole:?}");
        }
    }
}

/// **The cave has a mouth to walk into**, whatever the rock does round it: from the foot
/// of the wall three blocks in, two to either side of its middle, and three rows high.
#[test]
fn a_sinkholes_cave_has_a_mouth_to_walk_into() {
    let (gen, holes) = land();
    for hole in holes {
        let [min, max] = round(&hole, 0);
        let gen = gen.tiled(min, max);
        for (far, aside) in (0..=3).flat_map(|far| (-2..=2).map(move |aside| (far, aside))) {
            let [x, z] = column_of(within(&hole, far * BLOCK, aside * BLOCK));
            for y in hole.floor..hole.floor + 3 {
                let is_open = !gen.is_solid(x, y, z);
                assert!(is_open, "rock at ({x}, {y}, {z}): {hole:?}");
            }
        }
    }
}

/// **Who comes down looks into the cave**, and not at a hollow in the wall: from half way
/// down the slope he sees places in it as far behind the foot of the wall as its mouth
/// is wide.
#[test]
fn who_comes_down_a_sinkhole_looks_into_its_cave() {
    let (gen, holes) = land();
    let mut deep = Vec::new();
    for hole in &holes {
        let [min, max] = round(hole, 0);
        let gen = gen.tiled(min, max);
        let blocks = |at: Place| at.map(|v| v as f64 / BLOCK as f64);
        let at = hole.place(LEVEL + hole.shape.slope / 2, 0);
        let ([x, z], [i, j]) = (blocks(at), column_of(at));
        let eye = [x, f64::from(gen.surface_height(i, j)) + 2.62, z];
        let sees = |to: [f64; 3]| {
            (1..=400).all(|k| {
                let way = f64::from(k) / 400.0;
                let [x, y, z] = [0, 1, 2]
                    .map(|a| eye[a] + (to[a] - eye[a]) * way)
                    .map(|v| v.floor() as i32);
                !gen.is_solid(x, y, z)
            })
        };
        let is_seen = |far: &i64| {
            let sides = (-6..=6).map(|k| k * BLOCK / 2);
            let mut places = sides.flat_map(|aside| (0..6).map(move |row| (aside, row)));
            places.any(|(aside, row)| {
                let [x, z] = blocks(within(hole, far * BLOCK, aside));
                sees([x, f64::from(hole.floor + row) + 0.5, z])
            })
        };
        deep.push((0..=30).rev().find(is_seen).unwrap_or(-1));
    }
    println!("so many blocks into each: {deep:?}");
    assert!(deep.iter().all(|&far| far >= 8), "{deep:?}");
}

/// **The walls are rock in ledges and in cells, not columns each at its own height**: all
/// round, rock stands a whole number of ledges over the floor, and columns of one cell, three
/// each way, stand as high where the land did.
#[test]
fn a_sinkholes_walls_are_rock_in_ledges_and_cells() {
    let (gen, holes) = land();
    let before = gen.without_caves();
    for hole in &holes {
        let [min, max] = round(hole, 0);
        let before = before.tiled(min, max);
        let [high, first] = hole.shape.ledges;
        assert!((3..=5).contains(&high), "{high}");
        // The rock of the walls: bare, and not the floor before the mouth.
        let mut rock = BTreeMap::new();
        for [x, z] in columns([min, max]) {
            let land = before.ground_at(x, z).surface;
            let Some((surface, Cover::Bare)) = hole.sunk(x, z, land) else {
                continue;
            };
            if hole.left(middle(x, z)) >= UNIT / 8 {
                rock.insert([x, z], (i64::from(surface - (hole.floor - 1)), land));
            }
        }
        // (Chosen, not derived: a wall of some columns, not a stone here and there.)
        assert!(rock.len() >= 40, "{} columns of rock: {hole:?}", rock.len());
        for (at, &(rows, _)) in &rock {
            let is_ledge = rows == 0 || (rows - first).rem_euclid(high) == 0;
            assert!(is_ledge, "{rows} rows at {at:?}: {hole:?}");
        }
        for (&[x, z], &(rows, land)) in &rock {
            // (The next column of the same cell.)
            let next = rock.get(&[x, z + 1]).filter(|_| (z + 1).rem_euclid(3) != 0);
            let is_as_high = next.is_none_or(|&(next, its)| its != land || next == rows);
            assert!(is_as_high, "({x}, {z}): {rows} and {next:?}: {hole:?}");
        }
    }
}

/// **The land has sunk for whoever asks**: a job over all of it and one whose edge runs
/// through it, one column alone, and the far land as long as its ground is the blocks'.
/// A coarse level's cells stand by the same rule over the blocks' tops as everywhere.
#[test]
fn every_level_stands_in_a_sinkhole() {
    let (gen, holes) = land();
    let (mut lower, mut farthest) = ([0; 3], 0);
    for hole in holes.iter().step_by(2) {
        let [min, max] = round(hole, 16);
        let whole = gen.tiled(min, max);
        let at = column_of(hole.place(hole.slope_ends() / 2, 0));
        // Four jobs with a corner in it.
        let quarters = [
            [min, at],
            [[at[0] + 1, min[1]], [max[0], at[1]]],
            [[min[0], at[1] + 1], [at[0], max[1]]],
            [at.map(|v| v + 1), max],
        ];
        for [first, last] in quarters {
            let job = gen.tiled(first, last);
            for [x, z] in columns([first, last]) {
                assert_eq!(job.column(x, z), whole.column(x, z), "({x}, {z})");
            }
        }
        // And one that has no more of it than its farthest column.
        let mouth = column_of(hole.mouth);
        let far = |[x, z]: [i32; 2]| (x - mouth[0]).abs().max((z - mouth[1]).abs());
        let in_it = columns([min, max]).filter(|&[x, z]| whole.has_sunk(x, z));
        let end @ [x, z] = in_it.max_by_key(|&at| far(at)).expect("a column of it");
        assert_eq!(gen.tiled(end, end).column(x, z), whole.column(x, z));
        farthest = farthest.max(far(end));
        let alone = WorldGen::with_maps(gen.seed(), gen.maps().clone());
        let quads = [8, 16].map(|quad| gen.lod(quad, min, max));
        let wide = gen.lod(32, min, max);
        for [x, z] in columns([min, max]) {
            let column = whole.column(x, z);
            if (x + 3 * z) % 7 == 0 {
                assert_eq!(alone.column(x, z), column, "({x}, {z}) alone");
            }
            for far in &quads {
                assert_eq!(far.column(x, z).top, column.top, "({x}, {z}) from afar");
            }
            assert!(!wide.has_sunk(x, z), "({x}, {z}) from very far");
        }
        let was = |x: i32, z: i32| whole.land_at(x, z).surface;
        let top = |x: i32, z: i32| whole.column(x, z).top;
        for (level, lower) in (1..).zip(&mut lower) {
            let w = 1 << level;
            let side = 16 * w;
            let node = at.map(|v| v.div_euclid(side) * side);
            let tops = gen.node_ground(node[0], node[1], w).tops;
            for (k, &is) in (0..).zip(tops.iter()) {
                let cell = [node[0] + k % 16 * w, node[1] + k / 16 * w];
                if (0..2).any(|a| cell[a] < min[a] || cell[a] + w - 1 > max[a]) {
                    continue;
                }
                let of = |height: &dyn Fn(i32, i32) -> i32| {
                    WorldGen::top_over(&|x, z| height(x, z), cell[0], cell[1], w, w)
                };
                assert_eq!(is, of(&top), "level {level}: the cell at {cell:?}");
                *lower += u32::from(is < of(&was));
            }
        }
    }
    println!("cells of 2, 4 and 8 that lie lower in them: {lower:?}; {farthest} blocks far");
    assert!(lower.iter().all(|&n| n > 100), "{lower:?}");
    assert!(farthest > REACH / 2, "{farthest}");
}

/// **No tree stands in one**, in the way of who walks down and in front of the cave.
#[test]
fn no_tree_stands_in_a_sinkhole() {
    let (gen, holes) = land();
    let before = gen.without_caves();
    let mut none = 0;
    for hole in &holes {
        let [min, max] = round(hole, 0).map(|at| at.map(|v| v.div_euclid(16)));
        for [cx, cz] in columns([min, max]) {
            let site = |gen: &WorldGen| gen.tree_site(cx, cz, tree_blocks());
            if let Some(tree) = site(&gen) {
                assert!(!gen.has_sunk(tree.x, tree.z), "({}, {})", tree.x, tree.z);
            }
            let was = site(&before);
            none += u32::from(was.is_some_and(|tree| gen.has_sunk(tree.x, tree.z)));
        }
    }
    println!("{none} trees stood where the land sank");
    assert!(none > 5, "{none}");
}

/// **Nothing is made in the middle of a job**: making it ready decides the sinkholes that
/// can reach it and those beside them, with all the land that they look at. For a node of
/// every level and for a patch of the far land.
#[test]
fn a_prepared_job_finds_its_sinkholes_decided() {
    let (_, holes) = land();
    // The maps are made in regions of 2,048 blocks, one of whose corners is the origin.
    // Sinkholes so near an edge of theirs that what one looks at can lie beyond it.
    let near = |hole: &&Sinkhole| column_of(hole.mouth).iter().any(|v| v.abs() < 440);
    let (mut sunk, mut beyond) = ([0; 5], 0);
    for (k, hole) in holes.iter().filter(near).enumerate() {
        let world = World::with_seed(DEFAULT_TEST_SEED);
        let [x, z] = column_of(hole.mouth);
        let (gen, first, side) = if k % 5 < 4 {
            let chunk = cubara_voxel::ChunkCoord::from_block(x, hole.floor, z);
            let node = NodeKey::containing(chunk, (k % 5) as u32);
            world.prepare_node(node);
            let [x, _, z] = node.world_origin();
            let gen = world.snapshot().tiled_for(node).worldgen;
            (gen, [x, z], 16 * node.extent_chunks())
        } else {
            let first = [x, z].map(|v| v.div_euclid(256) * 256);
            let last = first.map(|v| v + 255);
            let gen = world.snapshot().worldgen;
            gen.prepare(first, last, 16);
            (gen.lod(16, first, last), first, 256)
        };
        for [x, z] in columns([first, first.map(|v| v + side - 1)]) {
            sunk[k % 5] += u32::from(gen.has_sunk(x, z));
        }
        assert_eq!(world.maps().made_by_others(), 0, "{k}: {hole:?}");
        beyond += 1;
    }
    println!("{beyond} jobs, by their kind so many columns that sank: {sunk:?}");
    assert!(sunk.iter().all(|&n| n > 0), "{sunk:?}");
}

/// **A node asks for the land round it once**, however many ways its slope could lie: at
/// most one question to the lines of the rivers for each, and none for a node that is
/// decided. So the first column that is asked alone near one pays for it, once, and those
/// after it do not.
#[test]
fn a_node_asks_for_the_land_round_it_once() {
    let gen = WorldGen::new(DEFAULT_TEST_SEED);
    let cracks = gen.cracks.as_ref().expect("a world with cracks");
    let (min, max) = ([-SIDE / 2; 2], [SIDE / 2 - 1; 2]);
    let (mut asked, mut fit) = (0, 0);
    for (node, _) in cracks.net.nodes_near(min, max, 0) {
        let before = gen.river_queries();
        fit += u32::from(gen.fits_sinkhole(cracks, node).is_some());
        let used = gen.river_queries() - before;
        assert!(used <= 1, "{node:?} asked for its rivers {used} times");
        asked += used;
    }
    println!("{asked} nodes asked for the land round them, {fit} of them are fit");
    assert!(fit > 30 && asked > u64::from(fit), "{fit} of {asked}");
    let holes = gen.sinkholes(min, max);
    let before = gen.river_queries();
    assert_eq!(gen.sinkholes(min, max), holes);
    assert_eq!(gen.river_queries(), before, "decided again");
}

/// **As far as a job can ask**, whatever jobs came before it: a block at its edge has the
/// caves of a box of 64 blocks worked out.
#[test]
fn a_job_finds_its_sinkholes_decided_after_others() {
    let gen = WorldGen::new(DEFAULT_TEST_SEED);
    for at in columns([[-12; 2], [12; 2]]) {
        let min = at.map(|v| 64 * v);
        let max = min.map(|v| v + 15);
        gen.prepare_sinkholes(min, max);
        let before = gen.maps().single_reads();
        gen.sinkholes(min.map(|v| v - 63), max.map(|v| v + 63));
        assert_eq!(gen.maps().single_reads(), before, "{min:?}");
    }
}

/// **A node that was looked at is not decided yet**: where the land is fit for a sinkhole
/// over two nodes beside each other, a job that decides the one looks at the other, and at
/// nothing beside that. So a job that comes a block nearer has it to decide.
#[test]
fn a_node_only_looked_at_is_decided_by_the_next_job() {
    let (all, _) = land();
    let cracks = all.cracks.as_ref().expect("a world with cracks");
    let (net, fits) = (&cracks.net, &cracks.sunk.nodes);
    let is_fit = |node| fits.peek(node).is_some_and(|fit| fit.is_some());
    let number = |node| net.sinking(node, 0);
    let nodes = net.nodes_near([-SIDE / 2; 2], [SIDE / 2 - 1; 2], 0);
    let nodes = nodes.into_iter().map(|(node, _)| node);
    // The one with the lower number is looked at for the other.
    let pairs = nodes.filter(|&node| is_fit(node)).flat_map(|node| {
        let beside = columns([[-1; 2], [1; 2]]).map(move |[i, j]| [node[0] + i, node[1] + j]);
        let others = beside.filter(|&other| is_fit(other) && number(node) < number(other));
        others.map(move |other| (node, other)).collect::<Vec<_>>()
    });
    let (mut pairs_found, mut looked_at) = (0, 0);
    for (node, other) in pairs {
        pairs_found += 1;
        let [at, there] = [node, other].map(|node| column_of(net.node(node)));
        let along = usize::from((there[1] - at[1]).abs() > (there[0] - at[0]).abs());
        let way = (there[along] - at[along]).signum();
        // A job from where the node lies one block too far, and one a block nearer.
        let mut first = [0, 1].map(|a| (at[a] + there[a]) / 2);
        first[along] = at[along] + way * (ASKS + 1);
        let mut next = first;
        next[along] -= way;
        // The same land, and nothing known of its sinkholes.
        let gen = WorldGen::with_maps(all.seed(), all.maps().clone());
        let cracks = gen.cracks.as_ref().expect("a world with cracks");
        let known = |node| cracks.sunk.nodes.peek(node).map(|fit| *fit);
        let is_decided = |node| sinkhole_by(net, node, known).is_some();
        gen.prepare_sinkholes(first, first);
        if known(node).is_none() || is_decided(node) {
            continue;
        }
        looked_at += 1;
        gen.prepare_sinkholes(next, next);
        for (near, _) in net.nodes_near(next, next, ASKS) {
            assert!(is_decided(near), "{near:?}, after {node:?} for {other:?}");
        }
    }
    println!("{pairs_found} pairs of nodes, and of those {looked_at} with one only looked at");
    assert!(looked_at > 0, "of {pairs_found} pairs none tells");
}

/// **With the valleys that those near it go by**, whose level is read in the middle of a
/// square of the land, farther off than any land that a node looks at. So a canyon can
/// lift none of that land and yet such a middle, and has to be made for it. (On maps
/// without rock layers: those make the canyons ready over a wider area.)
#[test]
fn the_valleys_of_a_jobs_sinkholes_are_made_ready() {
    let fixture = fixture(Kind::Wide);
    let (canyon, seed) = (fixture.canyon(), fixture.gen().seed());
    let valleys = |at: [i32; 2]| {
        let (min, max) = (at.map(|v| v - DECIDES), at.map(|v| v + DECIDES));
        columns(caves::valleys_round(min, max))
    };
    let goes_by_it = |at: &[i32; 2]| {
        valleys(*at).any(|square| {
            let [x, z] = square.map(|v| v * VALLEY_SQUARE + VALLEY_SQUARE / 2);
            canyon.lift_at(x, z) != 0
        })
    };
    // Places whose land ends one block before that which the canyon can lift.
    let (lo, hi) = canyon.lifted_area();
    let west = (lo[1]..hi[1]).step_by(64);
    let west = west.map(|z| [lo[0] - DECIDES - 1, z]).find(goes_by_it);
    let north = (lo[0]..hi[0]).step_by(64);
    let north = north.map(|x| [x, lo[1] - DECIDES - 1]).find(goes_by_it);
    for at in [west, north].map(|at| at.expect("a place beside the canyon")) {
        let gen = WorldGen::with_maps(seed, Maps::with_canyons(fixture.gen().maps().seed()));
        gen.prepare_sinkholes(at, at);
        for square in valleys(at) {
            gen.valley_level(square);
            let late = gen.maps().made_by_others();
            assert_eq!(late, 0, "{at:?}: the valley {square:?}");
        }
    }
}

/// The sinkholes and the land in them, bit for bit.
#[test]
fn the_sinkholes_are_the_same_on_every_system() {
    let (gen, holes) = land();
    let mut sum = 0;
    for hole in &holes {
        let shape = &hole.shape;
        let numbers = [
            [hole.floor.into(), shape.floor, shape.slope, shape.wall],
            [shape.sides, shape.wide, shape.bend, shape.skew],
            [shape.high.into(), shape.crags as i64, shape.end, 0],
        ];
        let places = [hole.mouth, hole.up, hole.into, shape.ledges];
        let numbers = numbers.iter().flatten().chain(places.iter().flatten());
        sum = numbers.fold(sum, |sum, &n| hash(sum, n, 1));
    }
    for hole in holes.iter().step_by(7) {
        let [min, max] = round(hole, 0);
        let gen = gen.tiled(min, max);
        for [x, z] in columns([min, max]) {
            let ground = gen.ground_at(x, z);
            let is_rock = i64::from(ground.cover == Cover::Bare);
            sum = hash(sum, ground.surface.into(), is_rock);
        }
    }
    // (41 of them, 0x49a2_3f2f_ba89_2b4f, before the mountains: #357, `WORLDGEN_VERSION` 18. The
    // caves they open and the land they lie in are others.)
    // (33 of them, 0x2a70_8f99_6298_41f9, before the ten lands: #365, `WORLDGEN_VERSION` 19.
    // Their climate draws the canyons' floors and the land round them.)
    assert_eq!((holes.len(), sum), (31, 0x2f12_2f9c_6513_fc8d), "{sum:#x}");
}
