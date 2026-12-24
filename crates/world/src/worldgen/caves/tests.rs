//! The caves along the cracks, in the blocks (`docs/CAVES.md` §4.6, §4.7 and §6, step
//! 2). Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use super::*;
use crate::node::NodeKey;
use crate::worldgen::canyon::tests_walls::{fixture_with_layers, Fixture};
use crate::worldgen::canyon::Kind;
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::maps::Maps;
use crate::worldgen::tests::{worlds, DEFAULT_TEST_SEED};
use crate::{far, World};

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

/// **Nothing opens under water**: eight blocks of rock lie under the bed of the sea
/// and of a river, whatever runs there.
#[test]
fn no_cave_under_a_bed() {
    for (name, gen) in near_a_coast() {
        let sea = at_sea(&gen);
        let gen = gen.with_cracks();
        let places = [sea, under_a_river(&gen)].concat();
        let mut held = [0; 2];
        for at in places {
            over_columns(&gen, at, &mut |tile, [x, z], own, rows| {
                if own.water.is_none() {
                    return;
                }
                let beside = tile.beside(x, z);
                for &y in rows.iter().filter(|&&y| own.surface - y < 8) {
                    let cell = tile.level0(x, y, z, own, &beside);
                    assert_eq!(cell, Level0::Ground, "{name}: ({x}, {y}, {z})");
                    held[usize::from(own.flow != 0)] += 1;
                }
            });
        }
        println!("{name}: kept shut under the sea and under a river: {held:?}");
        assert!(held.iter().all(|&n| n > 50), "{name}: {held:?}");
    }
}

/// **No water stands beside a cave, over it or under it**: what the shape hollows out
/// next to a sea's or a river's water at its own height stays rock. On the land beside
/// them, and on the floor of a canyon.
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
        let sea: Vec<_> = at_sea(&gen).into_iter().step_by(2).collect();
        let gen = gen.with_cracks();
        let places = [sea, under_a_river(&gen)].concat();
        places.into_iter().for_each(|at| look(name, &gen, at));
    }
    let canyon = fixture_with_layers(Kind::Narrow);
    let gen = canyon.gen().with_cracks();
    let floor = canyon.floor_points(12);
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
    let [at, _] = places::gallery(&gen).expect("a gallery in a square kilometre");
    let [x, y, z] = at.map(|v| v.floor() as i32);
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

/// **A cave under the sea is air**: the sea stands on its bed and nowhere else.
#[test]
fn a_cave_under_the_sea_is_air() {
    for (name, gen) in near_a_coast() {
        let places = at_sea(&gen);
        let gen = gen.with_cracks();
        let mut air = 0;
        for at in places {
            over_columns(&gen, at, &mut |tile, [x, z], own, rows| {
                if own.water.is_none() || own.flow != 0 {
                    return;
                }
                for y in rows.iter().copied().filter(|y| own.surface - y >= 8) {
                    let block = tile.block_at(x, y, z, blocks());
                    assert_ne!(block, Some(blocks().water), "{name}: ({x}, {y}, {z})");
                    air += u32::from(block.is_none());
                }
            });
        }
        assert!(air > 1_000, "{name}: {air} blocks of cave under the sea");
    }
}

/// **The ground is whole, and it is the same ground**: with the caves along the
/// cracks every column's top is its surface, and that is where it is without them.
/// Only in a canyon's bare wall a passage opens columns, down to its floor.
#[test]
fn the_ground_is_whole() {
    let (mut pits, mut opened) = (0, 0);
    let mut same = |[without, with]: &[WorldGen; 2], at: [i32; 2]| {
        let (first, last) = (at.map(|v| v - 32), at.map(|v| v + 31));
        let [without, with] = [without, with].map(|gen| gen.tiled(first, last));
        for k in 0..64 * 64 {
            let [x, z] = [first[0] + k % 64, first[1] + k / 64];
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
        // From the last block to the first: no two in the order of a chunk.
        for k in (0..4_096).rev() {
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
    println!("{caves} blocks of cave, and {opened} at two mouths");
    assert!(caves > 1_000 && opened > 100, "{caves}, {opened}");
}

/// **Every level stands where the blocks do**: over a wall that a passage opens, the
/// top of a coarse cell is the rule over tops that are found block by block. So does a
/// far quad as long as it has the ground of the blocks; a wider one draws the wall whole.
#[test]
fn every_level_stands_in_an_open_wall() {
    let canyon = fixture_with_layers(Kind::Wide);
    let gen = canyon.gen().with_cracks();
    let mut lower = [0; 3];
    for [x, z] in open_walls(&gen, canyon.wall_points(24)).take(6) {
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
    println!("cells of 2, 4 and 8 that a passage lowers: {lower:?}");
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
/// for: at such a place whose box of pieces comes nearer to the edge of a region than
/// the land of a node does.
#[test]
fn an_open_wall_finds_its_valleys_made() {
    let blocks = blocks();
    let canyon = fixture_with_layers(Kind::Wide);
    let gen = canyon.gen().with_cracks();
    let near_an_edge = |&[x, z]: &[i32; 2]| {
        let to_edge = |v: i32| v.rem_euclid(2_048).min(2_047 - v.rem_euclid(2_048));
        (130..READS).contains(&to_edge(x)) || (130..READS).contains(&to_edge(z))
    };
    let mut points = canyon.wall_points(24);
    points.retain(near_an_edge);
    let place = open_walls(&gen, points).find(near_an_edge);
    let [x, z] = place.expect("an open wall near an edge");
    let cold = || Maps::with_layers(gen.maps().seed()).with_cracks();
    let maps = cold();
    let world = World::with_maps(gen.seed(), maps.clone());
    let chunk = cubara_voxel::ChunkCoord::from_block(x, gen.surface_height(x, z), z);
    for level in [2, 3] {
        let node = NodeKey::containing(chunk, level);
        world.prepare_node(node);
        world.snapshot().tiled_for(node).node_at(node, blocks);
        assert_eq!(maps.made_by_others(), 0, "{node:?}");
    }
    let wide = |v: i32| v.div_euclid(16 * far::PATCH_QUADS as i32);
    let patch = far::PatchKey::new(4, wide(x), wide(z));
    let maps = cold();
    let far = WorldGen::with_maps(gen.seed(), maps.clone());
    far::prepare(&far, patch);
    far::generate(&far, patch);
    assert_eq!(maps.made_by_others(), 0, "{patch:?}");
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
