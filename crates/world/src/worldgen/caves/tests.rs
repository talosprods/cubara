//! The caves along the cracks, in the blocks (`docs/CAVES.md` §4.6, §4.7 and §6, step
//! 2). Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use std::collections::BTreeMap;

use super::*;
use crate::node::NodeKey;
use crate::worldgen::canyon::tests_walls::fixture_with_layers;
use crate::worldgen::canyon::Kind;
use crate::worldgen::cracks::{Line, Piece};
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::lakes::Lake;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::tests::{worlds, DEFAULT_TEST_SEED};
use crate::World;

fn blocks() -> TerrainBlocks {
    TerrainBlocks {
        oak: None,
        ores: OreSet::EMPTY,
        grass: BlockId(1),
        soil: BlockId(2),
        stone: BlockId(3),
        rock: TerrainBlocks::plain_rock(BlockId(3)),
        ore: TerrainBlocks::plain_rock(BlockId(3)),
        plant: BlockId::AIR,
        water: BlockId(4),
        moving_water: TerrainBlocks::STILL_WATER,
    }
}

/// The places round some others, 64 blocks apart: three by three each.
fn round(places: impl IntoIterator<Item = (i32, i32)>) -> Vec<[i32; 2]> {
    let nine =
        |(x, z): (i32, i32)| (0..9).map(move |k| [x + (k % 3 - 1) * 64, z + (k / 3 - 1) * 64]);
    places.into_iter().flat_map(nine).collect()
}

/// Dry ground: the nearest there is, and the nearest steep slope and cliff.
fn on_land(gen: &WorldGen) -> Vec<[i32; 2]> {
    let steep = places::steep_place(gen, 128, 40);
    let cliff = places::cliff(gen, 32, 40, 5);
    round(
        [places::dry_land(gen)]
            .into_iter()
            .chain(steep)
            .chain(cliff),
    )
}

/// The game's land, and the same with the rock layers on: [`worlds`], but for the
/// seed of the second, whose nearest coast lies thirty kilometres off.
fn near_a_coast() -> [(&'static str, WorldGen); 2] {
    let rock = Maps::with_rock(maps_seed(DEFAULT_TEST_SEED));
    [
        ("game", WorldGen::new(DEFAULT_TEST_SEED)),
        ("rock", WorldGen::with_maps(DEFAULT_TEST_SEED, rock)),
    ]
}

/// From a coast out to sea.
fn at_sea(gen: &WorldGen) -> Vec<[i32; 2]> {
    let (x, z) = places::coast(gen, 400);
    let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .find(|(dx, dz)| gen.surface_height(x + dx * 400, z + dz * 400) < SEA_LEVEL - 3)
        .expect("a coast has sea one way");
    round((0..4).map(|k| (x + dx * k * 150, z + dz * k * 150)))
}

/// Where a passage goes by right under the bed of a river, in a world with the caves:
/// so few that they have to be looked for.
fn under_a_river(gen: &WorldGen) -> Vec<[i32; 2]> {
    let cracks = gen.cracks.as_ref().expect("a world with cracks");
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut at = Vec::new();
    for (x, z) in places::rings(1_024, 12) {
        let first = [x, z].map(f64::from);
        hydro.near_area(first, first.map(|v| v + 1_024.0), 0, &mut near);
        for point in near.pieces().flat_map(|(_, points)| points) {
            if point.state != 1 || point.half_width < 2.0 {
                continue;
            }
            let [x, z] = [point.x, point.z].map(|v| v.floor() as i32);
            let bed = gen.surface_height(x, z);
            let pieces = gen.cracks_over(cracks, [x, bed - 7, z], [x, bed, z]);
            if (bed - 7..=bed).any(|y| pieces.shape(x, y, z, &|| WHOLE)) {
                at.push([x, z]);
            }
            if at.len() == 6 {
                return at;
            }
        }
    }
    at
}

/// Where a passage goes by right under the bed of a lake that stands over the sea, in a
/// world with the caves.
fn under_a_lake(gen: &WorldGen) -> Vec<[i32; 2]> {
    let cracks = gen.cracks.as_ref().expect("a world with cracks");
    let key = |(x, z): (i32, i32)| RegionKey::new(0, x.into(), z.into());
    let regions = places::rings(1, 1).map(|at| gen.maps().made(key(at)));
    let lakes: Vec<Lake> = regions.flat_map(|region| region.lakes.to_vec()).collect();
    let mut at = Vec::new();
    for (k, lake) in lakes.iter().enumerate() {
        // (A lake stands in the list of every region that it reaches.)
        if lake.dry || lakes[..k].iter().any(|other| other.id == lake.id) {
            continue;
        }
        let far = (lake.r / 16.0) as i32;
        for (dx, dz) in places::rings(16, far) {
            let (x, z) = (lake.x as i32 + dx, lake.z as i32 + dz);
            let own = gen.ground_at(x, z);
            if own.flow != 0 || own.water <= Some(SEA_LEVEL) {
                continue;
            }
            let bed = own.surface;
            let pieces = gen.cracks_over(cracks, [x, bed - 7, z], [x, bed, z]);
            if (bed - 7..=bed).any(|y| pieces.shape(x, y, z, &|| WHOLE)) {
                at.push([x, z]);
                break;
            }
        }
        if at.len() == 6 {
            break;
        }
    }
    at
}

/// In a world with the cracks, columns of a canyon's walls that a passage opens to the
/// sky: the first in each square of 64 blocks round some points of the walls that has
/// one, looked for as they are asked.
fn open_walls(gen: &WorldGen, points: Vec<[i32; 2]>) -> impl Iterator<Item = [i32; 2]> + '_ {
    let near = move |[x, z]: [i32; 2]| {
        let gen = gen.tiled([x - 33, z - 33], [x + 32, z + 32]);
        let mut columns = (0..64 * 64).map(|k| [x - 32 + k % 64, z - 32 + k / 64]);
        columns.find(|&[x, z]| {
            let column = gen.column(x, z);
            column.top < column.surface
        })
    };
    points.into_iter().filter_map(near)
}

/// What water a wet column has: the sea's (0), a river's (1) or a lake's (2).
fn water_of(own: Ground) -> usize {
    match own.flow {
        0 if own.water > Some(SEA_LEVEL) => 2,
        0 => 0,
        _ => 1,
    }
}

/// What is done with a column: the generator of a job over its square, the column, its
/// ground, and the rows that the cracks hollow out, from forty under the surface up to
/// it.
type Each<'a> = &'a mut dyn FnMut(&WorldGen, [i32; 2], Ground, &[i32]);

/// **The columns of the 64 by 64 blocks round a place that the shape of the cracks
/// alone hollows out**, whatever lies over them.
fn over_columns(gen: &WorldGen, [x, z]: [i32; 2], each: Each) {
    const DEPTH: i32 = 40;
    let (first, last) = ([x - 32, z - 32], [x + 31, z + 31]);
    let tile = gen.tiled(first.map(|v| v - 2), last.map(|v| v + 2));
    let columns = || (0..64 * 64).map(move |k| [first[0] + k % 64, first[1] + k / 64]);
    let surface = |[x, z]: [i32; 2]| tile.ground_at(x, z).surface;
    let low = columns().map(surface).min().expect("a square") - DEPTH;
    let high = columns().map(surface).max().expect("a square");
    let cracks = tile.cracks.as_ref().expect("a world with cracks");
    let pieces = tile.cracks_over(cracks, [first[0], low, first[1]], [last[0], high, last[1]]);
    for [x, z] in columns() {
        let own = tile.ground_at(x, z);
        let is_hollow = |y: &i32| pieces.shape(x, *y, z, &|| WHOLE);
        let rows: Vec<i32> = (own.surface - DEPTH..=own.surface)
            .filter(is_hollow)
            .collect();
        if !rows.is_empty() {
            each(&tile, [x, z], own, &rows);
        }
    }
}

/// **The roof**: eight blocks of ground lie over every cave, and right under them it is
/// open, all of it. In a canyon's bare wall a passage is as high as it is anywhere, and
/// two blocks lie over it or none.
#[test]
fn the_roof_holds() {
    // On land, what the roof keeps shut of the rows that are hollow by the shape, and
    // what is open right under it; in a wall, columns of passages with rock over them
    // and with none.
    let mut seen = [[0; 2]; 2];
    let mut look = |gen: &WorldGen, at: [i32; 2]| {
        over_columns(gen, at, &mut |tile, [x, z], own, rows| {
            let beside = tile.beside(x, z);
            // (What water does to a cave is the next tests'.)
            let is_wet = |ground: Ground| ground.water.is_some() || ground.in_a_river();
            if is_wet(own) || (0..4).any(|d| is_wet(beside(d))) {
                return;
            }
            let is_open = |y: i32| tile.level0(x, y, z, own, &beside) == Level0::Air;
            if own.cover == Cover::Bare {
                let last = rows[rows.len() - 1];
                let has_none = own.surface - last < 2;
                assert!(rows.iter().all(|&y| is_open(y)), "({x}, {z}): {rows:?}");
                for y in last + 1..=own.surface {
                    assert_eq!(is_open(y), has_none, "({x}, {y}, {z}) over {last}");
                }
                seen[1][usize::from(has_none)] += 1;
                return;
            }
            for &y in rows {
                let over = own.surface - y;
                assert_eq!(is_open(y), over >= 8, "({x}, {y}, {z}), {over} under");
                if over <= 8 {
                    seen[0][usize::from(over == 8)] += 1;
                }
            }
        });
    };
    for (_, gen) in worlds() {
        let places = on_land(&gen);
        let gen = gen.with_cracks();
        places.into_iter().for_each(|at| look(&gen, at));
    }
    let canyon = fixture_with_layers(Kind::Wide);
    let gen = canyon.gen().with_cracks();
    let walls = canyon.wall_points(12);
    walls.into_iter().for_each(|at| look(&gen, at));
    println!("shut by the roof and open under it, a wall's under rock and under none: {seen:?}");
    assert!(seen.iter().flatten().all(|&n| n > 60), "{seen:?}");
}

/// **Nothing opens under water**: eight blocks of rock lie under the bed of the sea,
/// of a river and of a lake, whatever runs there.
#[test]
fn no_cave_under_a_bed() {
    for (name, gen) in near_a_coast() {
        let sea = at_sea(&gen);
        let gen = gen.with_cracks();
        let places = [sea, under_a_river(&gen), under_a_lake(&gen)].concat();
        let mut held = [0; 3];
        for at in places {
            over_columns(&gen, at, &mut |tile, [x, z], own, rows| {
                if own.water.is_none() {
                    return;
                }
                let beside = tile.beside(x, z);
                for &y in rows.iter().filter(|&&y| own.surface - y < 8) {
                    let cell = tile.level0(x, y, z, own, &beside);
                    assert_eq!(cell, Level0::Ground, "{name}: ({x}, {y}, {z})");
                    held[water_of(own)] += 1;
                }
            });
        }
        println!("{name}: kept shut under the sea, a river and a lake: {held:?}");
        // (Only the game's own land has lakes.)
        let kinds = if gen.maps().has_lakes() { 3 } else { 2 };
        assert!(held[..kinds].iter().all(|&n| n > 50), "{name}: {held:?}");
    }
}

/// **No water stands beside a cave, over it or under it**: what the shape hollows out
/// next to a sea's, a river's or a lake's water at its own height stays rock. On the land
/// beside them, and on the floor of a canyon.
#[test]
fn no_water_stands_beside_a_cave() {
    let mut open = 0;
    let mut look = |name: &str, gen: &WorldGen, at: [i32; 2]| {
        over_columns(gen, at, &mut |tile, [x, z], own, rows| {
            let beside = tile.beside(x, z);
            for &y in rows {
                let cell = tile.level0(x, y, z, own, &beside);
                assert_ne!(cell, Level0::Water, "{name}: ({x}, {y}, {z})");
                if cell != Level0::Air {
                    continue;
                }
                open += 1;
                let round = [
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                    [0, 1, 0],
                    [0, -1, 0],
                ];
                for [dx, dy, dz] in round {
                    let [x, y, z] = [x + dx, y + dy, z + dz];
                    let there = tile.level0(x, y, z, tile.ground_at(x, z), &tile.beside(x, z));
                    assert_ne!(there, Level0::Water, "{name}: ({x}, {y}, {z})");
                }
            }
        });
    };
    for (name, gen) in near_a_coast() {
        let sea: Vec<_> = at_sea(&gen).into_iter().step_by(3).collect();
        let gen = gen.with_cracks();
        let places = [sea, under_a_river(&gen), under_a_lake(&gen)].concat();
        places.into_iter().for_each(|at| look(name, &gen, at));
    }
    let canyon = fixture_with_layers(Kind::Narrow);
    let gen = canyon.gen().with_cracks();
    let floor = canyon.floor_points(8);
    floor.into_iter().for_each(|at| look("canyon", &gen, at));
    println!("{open} open blocks near water");
    assert!(open > 10_000, "{open} open blocks");
}

/// **The seal and the roof on ground made by hand**: a block that the cracks hollow
/// out, in columns of every kind. So that no kind is missed that the land round the
/// tests' places does not have.
#[test]
fn the_seal_holds_water_from_a_cave() {
    let gen = WorldGen::new(3).with_cracks();
    let [low, _] = places::gallery(&gen).expect("a gallery in a square kilometre");
    // And one over the sea's level, where the same water is a lake's.
    let cracks = gen.cracks.as_ref().expect("a world with cracks");
    let (min, max) = ([-500, SEA_LEVEL + 8, -500], [500, SEA_LEVEL + 80, 500]);
    let pieces = gen.cracks_over(cracks, min, max);
    let high = pieces.pieces().find_map(|(_, piece)| {
        let Piece::Passage { line, .. } = piece else {
            return None;
        };
        let [x, z] = line.at(line.length() / 2).map(|v| v.div_euclid(16) as i32);
        let y = piece.rows(x, z, WHOLE).start;
        (y > min[1]).then_some([x, y, z])
    });
    for at in [low.map(|v| v.floor() as i32), high.expect("a passage")] {
        holds_water_from(&gen, at);
    }
}

/// That at one block, which the cracks hollow out.
fn holds_water_from(gen: &WorldGen, [x, y, z]: [i32; 3]) {
    let dry = |surface| Ground::dry_or_sea(surface, None, 0);
    let bare = |surface| Ground {
        cover: Cover::Bare,
        ..dry(surface)
    };
    let sea = |bed, top| Ground::dry_or_sea(bed, Some(top), 0);
    let river = |bed, top| Ground::dry_or_sea(bed, Some(top), 3);
    let cell = |own, there| {
        let sides = [[there, dry(y + 30)], [dry(y + 30), there]];
        // From whichever side it stands.
        let cells = sides.map(|[a, b]| gen.level0(x, y, z, own, &|d| if d < 2 { a } else { b }));
        assert_eq!(cells[0], cells[1]);
        cells[0]
    };
    for (own, there, is, what) in [
        (dry(y + 30), dry(y + 30), Level0::Air, "deep"),
        (
            dry(y + 8),
            dry(y - 9),
            Level0::Air,
            "right under the roof, a cliff beside",
        ),
        (dry(y + 7), dry(y - 9), Level0::Ground, "in the roof"),
        (bare(y + 7), dry(y - 9), Level0::Air, "in a bare wall"),
        (bare(y), dry(y - 9), Level0::Air, "its surface"),
        (
            Ground {
                cover: Cover::Bare,
                ..sea(y + 1, y + 40)
            },
            sea(y + 1, y + 40),
            Level0::Ground,
            "in a bare bed",
        ),
        (
            dry(y + 30),
            sea(y - 5, y + 3),
            Level0::Sealed,
            "the sea beside it",
        ),
        (
            dry(y + 30),
            sea(y - 5, y),
            Level0::Sealed,
            "its topmost block",
        ),
        (
            dry(y + 30),
            sea(y - 5, y - 1),
            Level0::Air,
            "the sea under it",
        ),
        (dry(y + 30), sea(y, y + 20), Level0::Air, "a bed beside it"),
        (
            sea(y + 8, y + 40),
            sea(y + 8, y + 40),
            Level0::Air,
            "under a sea",
        ),
        (
            sea(y + 7, y + 40),
            sea(y + 8, y + 40),
            Level0::Ground,
            "in its bed",
        ),
        (
            sea(y + 8, y + 40),
            sea(y - 1, y + 40),
            Level0::Sealed,
            "a bed's cliff",
        ),
        (
            bare(y + 9),
            river(y - 5, y + 3),
            Level0::Sealed,
            "a river beside it",
        ),
        (
            bare(y + 3),
            river(y - 2, y - 1),
            Level0::Ground,
            "at a river's edge",
        ),
        (
            bare(y + 4),
            river(y - 2, y - 1),
            Level0::Air,
            "over a river",
        ),
        (
            river(y + 8, y + 9),
            river(y + 8, y + 9),
            Level0::Air,
            "under a river",
        ),
    ] {
        assert_eq!(cell(own, there), is, "{what}");
    }
}

/// **A cave under the sea or a lake is air**: their water stands on its bed and nowhere
/// else.
#[test]
fn a_cave_under_the_sea_is_air() {
    for (name, gen) in near_a_coast() {
        let sea = at_sea(&gen);
        let gen = gen.with_cracks();
        let mut air = [0; 3];
        for at in [sea, under_a_lake(&gen)].concat() {
            over_columns(&gen, at, &mut |tile, [x, z], own, rows| {
                if own.water.is_none() || own.flow != 0 {
                    return;
                }
                for y in rows.iter().copied().filter(|y| own.surface - y >= 8) {
                    let block = tile.block_at(x, y, z, blocks());
                    assert_ne!(block, Some(blocks().water), "{name}: ({x}, {y}, {z})");
                    air[water_of(own)] += u32::from(block.is_none());
                }
            });
        }
        println!("{name}: blocks of cave under the sea, a river and a lake: {air:?}");
        assert!(air[0] > 1_000, "{name}: {air:?}");
        assert!(air[2] > 1_000 || !gen.maps().has_lakes(), "{name}: {air:?}");
    }
}

/// **The ground is whole, and it is the same ground**: with the caves along the
/// cracks every column's top is its surface, and that is where it is without them.
/// Only in a canyon's bare wall a passage opens columns, down to its floor. (Where the
/// land sank into a cave is another test's: `the_ground_is_whole_but_for_sinkholes`.)
#[test]
fn the_ground_is_whole() {
    let (mut pits, mut opened) = (0, 0);
    let mut same = |[without, with]: &[WorldGen; 2], at: [i32; 2]| {
        let (first, last) = (at.map(|v| v - 32), at.map(|v| v + 31));
        let [without, with] = [without, with].map(|gen| gen.tiled(first, last));
        for k in 0..64 * 64 {
            let [x, z] = [first[0] + k % 64, first[1] + k / 64];
            if with.has_sunk(x, z) {
                continue;
            }
            let [a, b] = [&without, &with].map(|gen| gen.column(x, z));
            assert_eq!((b.surface, b.cover), (a.surface, a.cover), "({x}, {z})");
            pits += u32::from(a.top != a.surface);
            if b.top != b.surface {
                assert_eq!(b.cover, Cover::Bare, "({x}, {z}) has a hole in it");
                let is_solid = |y: i32| with.solid_on(x, y, z, b.surface);
                assert!(is_solid(b.top), "({x}, {z}) stands on no floor");
                assert!(!(b.top + 1..=b.surface).any(is_solid), "({x}, {z})");
                opened += 1;
            }
        }
    };
    let pair = |gen: WorldGen| [gen.clone(), gen.with_cracks()];
    let land = WorldGen::new(DEFAULT_TEST_SEED);
    let (places, land) = (on_land(&land), pair(land));
    places.into_iter().for_each(|at| same(&land, at));
    let canyon = fixture_with_layers(Kind::Wide);
    let (walls, pair) = (canyon.wall_points(12), pair(canyon.gen()));
    walls.into_iter().for_each(|at| same(&pair, at));
    println!("{pits} pits in the land without them, {opened} columns of walls opened");
    assert!(pits > 100 && opened > 60, "{pits} pits, {opened} opened");
}

/// **A block is cave, or it is not, whoever asks**: the chunk it lies in, the block
/// alone from a generator that has kept nothing yet and from one that has, a job over
/// more than the chunk, and every question of whether it is solid.
#[test]
fn a_block_is_cave_from_every_question() {
    let blocks = blocks();
    let look = |name: &str, gen: &WorldGen, origin: [i32; 3]| -> u32 {
        let chunk = gen.generate(origin, 1, blocks);
        let alone = WorldGen::with_maps(gen.seed(), gen.maps().clone());
        let near = gen
            .tiled(
                [origin[0] - 9, origin[2] - 9],
                [origin[0] + 24, origin[2] + 24],
            )
            .over_caves(origin.map(|v| v - 9), origin.map(|v| v + 24));
        let cracks = gen.cracks.as_ref().expect("a world with cracks");
        let under = [origin[0], origin[1] - 1, origin[2]];
        let pieces = gen.cracks_over(cracks, under, origin.map(|v| v + 15));
        let mut caves = 0;
        // One in three, from the last to the first: no two in the order of a chunk.
        for k in (0..4_096).rev().step_by(3) {
            let at = [k % 16, k / 16 % 16, k / 256];
            let [x, y, z] = [0, 1, 2].map(|a| origin[a] + at[a] as i32);
            let here = chunk.get(at[0], at[1], at[2]);
            let block = (here != BlockId::AIR).then_some(here);
            let is_solid = block.is_some_and(|block| block != blocks.water);
            let what = || format!("{name}: ({x}, {y}, {z})");
            assert_eq!(alone.block_at(x, y, z, blocks), block, "{}", what());
            assert_eq!(gen.block_at(x, y, z, blocks), block, "{}", what());
            assert_eq!(near.block_at(x, y, z, blocks), block, "{}", what());
            assert_eq!(alone.is_solid(x, y, z), is_solid, "{}", what());
            let surface = gen.surface_height(x, z);
            assert_eq!(gen.solid_on(x, y, z, surface), is_solid, "{}", what());
            // And nothing under the ground is hollow but along a crack: a passage, or
            // the last block over one.
            if y <= surface && !is_solid {
                let is_hollow = |y: i32| pieces.shape(x, y, z, &|| WHOLE);
                assert!(
                    is_hollow(y) || y == surface && is_hollow(y - 1),
                    "{}",
                    what()
                );
                caves += 1;
            }
        }
        caves
    };
    let mut caves = 0;
    for (name, gen) in near_a_coast() {
        let [land, sea] = [on_land(&gen)[4], at_sea(&gen)[13]];
        let gen = gen.with_cracks();
        let river = under_a_river(&gen)[0];
        let cracks = gen.cracks.as_ref().expect("a world with cracks");
        for [x, z] in [land, sea, river] {
            let ground = gen.surface_height(x, z);
            let (min, max) = ([x - 90, ground - 70, z - 90], [x + 90, ground, z + 90]);
            let pieces = gen.cracks_over(cracks, min, max);
            // The chunks in the middle of the pieces, as far as they lie in that box.
            let middle = |reach: &Reach| {
                [0, 1, 2].map(|a| (reach.min[a] + reach.max[a]).div_euclid(2) & !15)
            };
            let is_in = |at: &[i32; 3]| (0..3).all(|a| min[a] <= at[a] && at[a] + 15 <= max[a]);
            let chunks: Vec<_> = pieces.pieces().map(|(reach, _)| middle(reach)).collect();
            let chunks: Vec<_> = chunks.into_iter().filter(is_in).collect();
            assert!(!chunks.is_empty(), "{name}: no cave round ({x}, {z})");
            for &origin in chunks.iter().step_by(chunks.len().div_ceil(2)) {
                caves += look(name, &gen, origin);
            }
        }
    }
    // Where a passage opens a canyon's wall, from its floor up to the last of its roof.
    let canyon = fixture_with_layers(Kind::Wide);
    let gen = canyon.gen().with_cracks();
    let mut opened = 0;
    for [x, z] in open_walls(&gen, canyon.wall_points(24)).take(2) {
        let column = gen.column(x, z);
        for y in (column.top..=column.surface).step_by(15) {
            opened += look("canyon", &gen, [x, y, z].map(|v| v & !15));
        }
    }
    // And where the land sank into one: its floor, and up its wall.
    let gen = WorldGen::new(DEFAULT_TEST_SEED).with_cracks();
    let mut sunk = 0;
    for hole in gen.sinkholes([-1_024; 2], [1_023; 2]).iter().take(3) {
        let [x, z] = hole.mouth.map(|v| v.div_euclid(16) as i32);
        for y in [hole.floor, hole.floor + 16] {
            sunk += look("a sinkhole", &gen, [x, y, z].map(|v| v & !15));
        }
    }
    println!("{caves} blocks of cave, {opened} at two mouths and {sunk} in three sinkholes");
    assert!(
        caves > 400 && opened > 100 && sunk > 100,
        "{caves}, {opened}, {sunk}"
    );
}

/// **Every level stands where the blocks do**: over a wall that a passage opens, the
/// top of a coarse cell is the rule over tops that are found block by block. So does a
/// far quad as long as it has the ground of the blocks; a wider one draws the wall whole.
#[test]
fn every_level_stands_in_an_open_wall() {
    let canyon = fixture_with_layers(Kind::Wide);
    let gen = canyon.gen().with_cracks();
    let (mut lower, mut walls) = ([0; 3], 0);
    for (seen, [x, z]) in open_walls(&gen, canyon.wall_points(96)).enumerate() {
        // Six, and then on until a passage has lowered a cell of every level.
        if seen >= 6 && lower.iter().all(|&n| n > 0) {
            break;
        }
        walls += 1;
        let surface = |x: i32, z: i32| gen.surface_height(x, z);
        let top = |x: i32, z: i32| {
            let surface = surface(x, z);
            let mut rows = (0..PIT_FLOOR_SEARCH).map(|down| surface - down);
            rows.find(|&y| gen.is_solid(x, y, z)).expect("a floor")
        };
        for (level, lower) in (1..).zip(&mut lower) {
            let w = 1 << level;
            let node = [x, z].map(|v| v.div_euclid(16 * w) * 16 * w);
            let cell = [x, z].map(|v| v.div_euclid(w) * w);
            let [i, j] = [0, 1].map(|a| ((cell[a] - node[a]) / w) as usize);
            let is = gen.node_ground(node[0], node[1], w).tops[j * 16 + i];
            let of = |height: &dyn Fn(i32, i32) -> i32| {
                WorldGen::top_over(&|x, z| height(x, z), cell[0], cell[1], w, w)
            };
            assert_eq!(is, of(&top), "level {level}: the cell at {cell:?}");
            *lower += u32::from(is < of(&surface));
        }
        let (first, last) = ([x - 16, z - 16], [x + 16, z + 16]);
        let [near, wide] = [16, 32].map(|quad| gen.lod(quad, first, last));
        for (x, z) in (0..33 * 33).map(|k| (first[0] + k % 33, first[1] + k / 33)) {
            assert_eq!(near.column(x, z).top, top(x, z), "({x}, {z})");
            let column = wide.column(x, z);
            assert_eq!(column.top, column.surface, "({x}, {z}) from afar");
        }
    }
    println!("cells of 2, 4 and 8 that a passage lowers, in {walls} open walls: {lower:?}");
    assert!(lower.iter().all(|&n| n > 0), "{lower:?}");
}

/// **A coarse node draws no cave** (§8.6): under its tops it is all rock, where the
/// blocks have caves right under the ground.
#[test]
fn no_coarse_node_draws_a_cave() {
    let blocks = blocks();
    let mut under = [0; 2];
    for (name, gen) in worlds() {
        let places: Vec<_> = on_land(&gen).into_iter().step_by(3).collect();
        // The noise's caves in the first of them, which show that the count sees one.
        let noise = (under[1] == 0).then(|| gen.clone());
        let gen: Vec<_> = [gen.with_cracks()].into_iter().chain(noise).collect();
        for [x, z] in places {
            let ground = gen[0].surface_height(x, z);
            for level in 1..=3 {
                let chunk = cubara_voxel::ChunkCoord::from_block(x, ground - 9, z);
                let node = NodeKey::containing(chunk, level);
                let (origin, w) = (node.world_origin(), node.extent_chunks());
                let rows = node.cell_height_blocks();
                for (which, gen) in gen.iter().enumerate() {
                    let tops = gen.node_ground(origin[0], origin[2], w).tops;
                    let drawn = gen.generate_aniso(origin, w, rows, blocks);
                    let [wide, high, _] = drawn.dims();
                    for (cell, top) in tops.iter().enumerate() {
                        let whole = (top + 1 - origin[1]).div_euclid(rows).clamp(0, high as i32);
                        for row in 0..whole as usize {
                            let block = drawn.get(cell % wide, row, cell / wide);
                            under[which] += u32::from(block == BlockId::AIR);
                        }
                    }
                }
                assert_eq!(under[0], 0, "{name}: {node:?}");
            }
        }
    }
    assert!(under[1] > 0, "{under:?}");
}

/// **The valleys that are made ready are all that a job reads**, wherever it lies: for
/// the box of its own blocks, and for the box round any block it asks alone.
#[test]
fn every_valley_a_job_reads_is_made_ready() {
    let network = Network::new(8);
    for k in 0..4_000 {
        let min = [
            k * 37 % 1_024 - 512,
            k * 7 % 256 - 128,
            k * 101 % 1_024 - 512,
        ];
        let max = min.map(|v| v + [15, 33][k as usize % 2]);
        let [first, last] = valleys_round([min[0], min[2]], [max[0], max[2]]);
        // The boxes of the blocks at two of its corners.
        let min = [0, 1, 2].map(|a| min[a].div_euclid(LONE_BOX[a]) * LONE_BOX[a]);
        let max = [0, 1, 2].map(|a| (max[a].div_euclid(LONE_BOX[a]) + 1) * LONE_BOX[a] - 1);
        let valley = |square: [i32; 2]| {
            let is_ready = (0..2).all(|a| (first[a]..=last[a]).contains(&square[a]));
            assert!(
                is_ready,
                "{min:?}: {square:?}, not from {first:?} to {last:?}"
            );
            40
        };
        network.over(&valley, min, max);
    }
}

/// **Nothing is made in the middle of a job**: making it ready makes what the valleys
/// are read from that its caves go by.
#[test]
fn a_prepared_job_finds_its_valleys_made() {
    let blocks = blocks();
    // The maps' regions and the canyons' cells all have an edge at the origin. Nodes
    // so far from it that the land round them ends before it, and near enough to read
    // valleys beyond: on either side of it, along x and along z.
    for (level, [x, z]) in [(0, [9, -10]), (1, [-6, 5])] {
        let node = NodeKey::new(level, [x, -2 >> level, z]);
        let world = World::with_seed(21).with_cracks();
        world.prepare_node(node);
        assert_eq!(world.maps().made_by_others(), 0);
        let job = world.snapshot().tiled_for(node);
        job.node_at(node, blocks);
        assert_eq!(world.maps().made_by_others(), 0, "{node:?}");
    }
    // Not prepared, the same job does make them.
    let cold = World::with_seed(21).with_cracks();
    let node = NodeKey::new(0, [0, -2, 0]);
    cold.snapshot().tiled_for(node).node_at(node, blocks);
    assert!(cold.maps().made_by_others() > 0, "nothing had to be made");
}

/// **Nor where a passage opens a canyon's wall**, which every level reads the valleys
/// for: what that wall is made from has all of those round it, in the next regions too.
#[test]
fn a_canyons_wall_brings_the_valleys_round_it() {
    let canyon = fixture_with_layers(Kind::Wide);
    let maps = Maps::with_layers(canyon.gen().maps().seed()).with_cracks();
    let region = |at: [i32; 2]| at.map(|v| v.div_euclid(2_048));
    let mut beyond = 0;
    for at in canyon.wall_points(24) {
        maps.prepare(at, at, 8);
        let [first, last] = valleys_round(at, at);
        for x in first[0]..=last[0] {
            for z in first[1]..=last[1] {
                maps.valley_level([x, z]);
                assert_eq!(maps.made_by_others(), 0, "{at:?}: the valley {:?}", [x, z]);
                beyond += i32::from(region([x, z].map(|v| v * VALLEY_SQUARE)) != region(at));
            }
        }
    }
    println!("{beyond} valleys in another region than the wall");
    assert!(beyond > 20, "{beyond}");
}

/// **The maps of a world with the cracks are those of the land without them**, with
/// everything that land has; and every generator made over them has the caves.
#[test]
fn the_maps_say_whether_a_world_has_cracks() {
    // (And whether the rock shapes its heights.)
    let kinds = [
        (Maps::new(9), false),
        (Maps::with_lakes(9), false),
        (Maps::with_canyons(9), false),
        (Maps::with_layers(9), true),
        (Maps::with_rock(9), true),
    ];
    for (maps, has_rock) in kinds {
        let with = maps.with_cracks();
        assert!(with.has_cracks() && !maps.has_cracks());
        let lands = |maps: &Maps| {
            let layers = maps.layers().is_some();
            (maps.seed(), maps.has_lakes(), maps.has_canyons(), layers)
        };
        assert_eq!(lands(&with), lands(&maps));
        // In one region of the finest maps, which is all this has to make.
        let heights = |maps: &Maps| {
            let along = (0..200).map(|k| maps.ground(100 + k * 9, 1_900 - k * 9));
            let heights: Vec<_> = along.collect();
            (maps.surface_bound([100; 2], [1_900; 2]), heights)
        };
        if has_rock {
            assert_eq!(heights(&with), heights(&maps));
        }
        let seed = 9 ^ maps_seed(0);
        let gen = WorldGen::with_maps(seed, with.clone());
        assert!(gen.cracks.is_some() && gen.lod(64, [0; 2], [64; 2]).cracks.is_some());
        assert!(WorldGen::with_maps(seed, maps).cracks.is_none());
        // Asked twice it is still that world.
        assert!(gen.with_cracks().maps().has_cracks());
    }
}

/// The passages of an area, joined into caves: what one can walk through without digging.
#[derive(Default)]
struct Systems {
    /// The nodes with a passage, by place and floor.
    nodes: BTreeMap<[i64; 3], usize>,
    /// Of each node, and of each stretch that the land cuts off at both its ends: the one
    /// it hangs under, itself for the first of a cave.
    parent: Vec<usize>,
    /// Of a cave's first: its blocks of passage, and its passages less its nodes (0 and
    /// more: it has a loop).
    long: Vec<f64>,
    loops: Vec<i32>,
    /// How many passages end at a node.
    ends: Vec<usize>,
    /// The stretches of passage under the land: what each hangs under, and its length.
    stretches: Vec<(usize, f64)>,
}

impl Systems {
    fn add(&mut self) -> usize {
        self.parent.push(self.parent.len());
        self.long.push(0.0);
        self.loops.push(-1);
        self.ends.push(0);
        self.parent.len() - 1
    }

    fn cave(&self, mut id: usize) -> usize {
        while self.parent[id] != id {
            id = self.parent[id];
        }
        id
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.cave(a), self.cave(b));
        self.loops[a] += 1;
        if a != b {
            // The longer one takes the other in, so that no way up gets long.
            let (a, b) = if self.long[a] < self.long[b] {
                (b, a)
            } else {
                (a, b)
            };
            self.parent[b] = a;
            self.long[a] += self.long[b];
            self.loops[a] += self.loops[b];
        }
    }

    /// Lays a passage under the land: each stretch of it that has its roof.
    fn lay(&mut self, line: &Line, floors: [i32; 2], top: &dyn Fn([i32; 2]) -> i32) {
        let blocks = line.length() as f64 / 16.0;
        let steps = (blocks / 4.0) as i64;
        let each = blocks / (steps + 1) as f64;
        let ends = [0, 1].map(|end| {
            let [x, z] = line.points[3 * end];
            let key = [x, z, floors[end].into()];
            if !self.nodes.contains_key(&key) {
                let id = self.add();
                self.nodes.insert(key, id);
            }
            self.nodes[&key]
        });
        let mut here = None;
        for k in 0..=steps {
            let at = line.at(line.length() * k / steps);
            let floor = floors[0] + ((floors[1] - floors[0]) as i64 * k / steps) as i32;
            if floor + 1 + CAVE_ROOF > top(at.map(|v| v.div_euclid(16) as i32)) {
                here = None;
                continue;
            }
            let id = here.unwrap_or_else(|| {
                let id = if k == 0 { ends[0] } else { self.add() };
                self.ends[id] += 1;
                self.stretches.push((id, 0.0));
                id
            });
            here = Some(id);
            self.stretches.last_mut().expect("this one").1 += each;
            let cave = self.cave(id);
            self.long[cave] += each;
        }
        if let Some(id) = here {
            self.ends[ends[1]] += 1;
            self.join(id, ends[1]);
        }
    }
}

/// **A cave is as long as the design promises** (`docs/CAVES.md` §5): the passages of the
/// main levels that lie under the land, joined where they meet, in the sixteen square
/// kilometres round the origin. Most of them are a walk of minutes, a few go on for far
/// longer, and some have a loop. (The bounds lie round what this land has. §5 counted
/// four times as much of it, and its longest caves are longer.)
#[test]
fn systems_are_as_long_as_the_sum_says() {
    const HALF: i32 = 2_048;
    let gen = WorldGen::new(DEFAULT_TEST_SEED).with_cracks();
    let net = &gen.cracks.as_ref().expect("a world with cracks").net;
    let valley = |square: [i32; 2]| gen.valley_level(square);
    let cracks = net.over(&valley, [-HALF, -200, -HALF], [HALF - 1, 900, HALF - 1]);
    // (Without the beds of its rivers, which are narrow.)
    let land = WorldGen::new(DEFAULT_TEST_SEED);
    let top = |[x, z]: [i32; 2]| land.height_without_rivers(x, z);
    let mut caves = Systems::default();
    for (_, piece) in cracks.pieces() {
        let Piece::Passage { line, floors, .. } = piece else {
            continue;
        };
        let middle = line.at(line.length() / 2);
        let square = middle.map(|v| v.div_euclid(16 * i64::from(VALLEY_SQUARE)) as i32);
        // (A floor lies up to three blocks over or under its storey's.)
        let floor = floors[0].max(floors[1]) - STOREY_BASE + STOREY / 2;
        let storey = STOREY_BASE + floor.div_euclid(STOREY) * STOREY;
        if storey >= valley(square) - 48 {
            caves.lay(line, *floors, &top);
        }
    }
    let km2 = (2.0 * f64::from(HALF) / 1_000.0).powi(2);
    let mut passage: Vec<(f64, f64, bool)> = Vec::new();
    for &(id, long) in &caves.stretches {
        let cave = caves.cave(id);
        passage.push((caves.long[cave], long, caves.loops[cave] >= 0));
    }
    passage.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all: f64 = passage.iter().map(|p| p.1).sum();
    // Of how long a cave so great a part of all passage lies at the most.
    let part = |share: f64| {
        let mut seen = 0.0;
        let last = passage.iter().find(|p| {
            seen += p.1;
            seen >= share * all
        });
        last.expect("a cave").0
    };
    let lengths = [0.25, 0.5, 0.75, 0.9].map(part);
    let looped: f64 = passage.iter().filter(|p| p.2).map(|p| p.1).sum();
    let ends = |is_one: &dyn Fn(usize) -> bool| {
        let nodes = caves.nodes.values().map(|&id| caves.ends[id]);
        let with = nodes.clone().filter(|&n| n > 0).count();
        nodes.filter(|&n| is_one(n)).count() as f64 / with as f64
    };
    let shares = [
        ends(&|n| n == 1),
        ends(&|n| n == 2),
        ends(&|n| n > 2),
        looped / all,
    ];
    let each = all / 1_000.0 / km2;
    println!("{each:.1} km of passage a km2, in caves of {lengths:.0?}");
    println!("dead ends, nodes that lead on, where more meet, and with a loop: {shares:.2?}");
    for (is, [least, most]) in lengths.into_iter().zip([
        [260.0, 360.0],
        [750.0, 1_050.0],
        [1_700.0, 2_300.0],
        [4_300.0, 6_000.0],
    ]) {
        assert!((least..most).contains(&is), "{lengths:.0?}");
    }
    for (is, sum) in shares.into_iter().zip([0.44, 0.38, 0.17, 0.32]) {
        assert!((is - sum).abs() < 0.08, "{shares:.2?}");
    }
    assert!((22.0..33.0).contains(&each), "{each:.1}");
}
