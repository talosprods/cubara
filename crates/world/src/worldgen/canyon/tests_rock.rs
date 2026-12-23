//! The colours of a canyon's rock (§12.21.9): stone in other colours, the
//! block of its band's colour wherever a canyon lifts the land.

use super::tests_walls::fixture;
use super::*;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::rock::Stack;
use crate::worldgen::ores::OreGen;
use crate::worldgen::{OreSet, TerrainBlocks, WorldGen, CONTINENT_SEED_MIX, SEA_LEVEL};
use cubara_voxel::{rock, BlockId, Chunk};

const SEED: u64 = 4000;

/// Blocks in which every colour of the rock is a block of its own.
fn blocks() -> TerrainBlocks {
    TerrainBlocks {
        oak: None,
        ores: OreSet::EMPTY,
        grass: BlockId(1),
        soil: BlockId(2),
        stone: BlockId(3),
        water: BlockId(4),
        rock: std::array::from_fn(|k| BlockId(10 + k as u16)),
    }
}

/// The colour the rule gives the block `(x, y, z)` of a column of tilt
/// `tilt`, said here again: the stack's at the block's middle height.
fn wears(stack: &Stack, tilt: i64, y: i32) -> usize {
    stack.colour_at(i64::from(y - SEA_LEVEL) * 256 + 128 - tilt)
}

/// **Where a canyon lifts the land, stone is the rock of its band's colour**,
/// at every block of the wall and under it: the colour of the stack at the
/// block's middle height under the column's tilt, the same from a job's patch
/// and for the block alone, and never plain stone. Each wall shows several
/// colours, and across a range the tilt moves them.
#[test]
fn a_canyons_stone_is_the_rock_of_its_bands_colour() {
    let blocks = blocks();
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture(kind);
        let (gen, walls, c) = (f.gen(), f.walls(), f.canyon());
        let stack = Stack::new(f.maps.seed(), false);
        let (mut rock_blocks, mut tilted, mut moved) = (0, 0, 0);
        let (mut columns, mut bands) = (0u32, 0u32);
        let mut seen = [0u32; rock::COLOURS];
        for [px, pz] in f.wall_points(24) {
            let tile = gen.tiled([px - 4, pz - 4], [px + 4, pz + 4]);
            for (x, z) in [(px, pz), (px + 3, pz - 2), (px - 4, pz + 4)] {
                assert_ne!(c.lift_at(x, z), 0, "{kind:?}: a wall point on lifted land");
                let tilt = walls.tilt(x, z);
                tilted += u32::from(tilt != 0);
                let top = gen.surface_height(x, z);
                columns += 1;
                bands += 1
                    + (top - 89..=top)
                        .filter(|&y| wears(&stack, tilt, y) != wears(&stack, tilt, y - 1))
                        .count() as u32;
                for y in top - 90..=top {
                    let alone = gen.block_at(x, y, z, blocks);
                    assert_eq!(
                        tile.block_at(x, y, z, blocks),
                        alone,
                        "{kind:?} ({x}, {y}, {z})"
                    );
                    let Some(block) = alone else { continue };
                    if [blocks.grass, blocks.soil, blocks.water].contains(&block) {
                        continue;
                    }
                    let colour = wears(&stack, tilt, y);
                    assert_eq!(block, blocks.rock[colour], "{kind:?} ({x}, {y}, {z})");
                    assert_eq!(gen.rock_colour(x, y, z), Some(colour));
                    rock_blocks += 1;
                    seen[colour] += 1;
                    moved += u32::from(colour != wears(&stack, 0, y));
                }
            }
        }
        let colours = seen.iter().filter(|n| **n > 0).count();
        eprintln!("{kind:?}: {rock_blocks} blocks of rock, by colour {seen:?}, {tilted} of 72 columns tilted, {moved} blocks the tilt recoloured");
        assert!(
            rock_blocks > 4_000,
            "{kind:?}: {rock_blocks} blocks of rock"
        );
        assert!(colours >= 3, "{kind:?}: {colours} colours on the walls");
        // The owner's word on the picture with one colour a layer was that it
        // is too flat: 90 blocks of wall wear five bands or so, not three.
        let shown = f64::from(bands) / f64::from(columns);
        eprintln!("{kind:?}: {shown:.2} bands in 90 blocks of wall");
        assert!(shown >= 4.5, "{kind:?}: {shown} bands in 90 blocks of wall");
        // The wide canyon lies on plain land, where the rock is level; the
        // narrow one crosses a range, whose folds tilt it.
        if kind == Kind::Narrow {
            assert!(tilted > 0 && moved > 0, "no column's tilt moved a band");
        }
    }
}

/// **A chunk holds the same rock** as the blocks asked one by one: level 0's
/// `generate` does not go through `block_at`. And a coarse chunk over a wall
/// holds rock in more than one colour, and no plain stone where every column
/// under it is the canyon's.
#[test]
fn a_chunk_over_a_wall_holds_the_rock() {
    let blocks = blocks();
    let f = fixture(Kind::Narrow);
    let gen = f.gen();
    let n = Chunk::SIZE as i32;
    let mut rock_blocks = 0;
    for [px, pz] in f.wall_points(4) {
        let top = gen.surface_height(px, pz);
        let origin = [
            px.div_euclid(n) * n,
            (top - 8).div_euclid(n) * n,
            pz.div_euclid(n) * n,
        ];
        let chunk = gen.generate(origin, 1, blocks);
        for ly in 0..n {
            for lz in 0..n {
                for lx in 0..n {
                    let (x, y, z) = (origin[0] + lx, origin[1] + ly, origin[2] + lz);
                    let block = chunk.get(lx as usize, ly as usize, lz as usize);
                    let alone = gen.block_at(x, y, z, blocks).unwrap_or(BlockId::AIR);
                    assert_eq!(block, alone, "({x}, {y}, {z})");
                    rock_blocks += u32::from(blocks.rock.contains(&block));
                }
            }
        }
        // A coarse chunk of cells 4 wide round the same point.
        let step = 4;
        let wide = n * step;
        let origin = [
            px.div_euclid(wide) * wide,
            (top - 16).div_euclid(wide) * wide,
            pz.div_euclid(wide) * wide,
        ];
        let lifted = (0..=1).all(|i| {
            (0..=1).all(|j| {
                f.canyon()
                    .lift_at(origin[0] + i * (wide - 1), origin[2] + j * (wide - 1))
                    != 0
            })
        });
        let coarse = gen.generate(origin, step, blocks);
        let mut colours = std::collections::BTreeSet::new();
        for ly in 0..n as usize {
            for lz in 0..n as usize {
                for lx in 0..n as usize {
                    let block = coarse.get(lx, ly, lz);
                    if blocks.rock.contains(&block) {
                        colours.insert(block.0);
                    }
                    assert!(
                        !(lifted && block == blocks.stone),
                        "plain stone in a canyon's coarse chunk"
                    );
                }
            }
        }
        assert!(lifted, "a coarse chunk on lifted land at ({px}, {pz})");
        assert!(
            colours.len() >= 2,
            "a coarse chunk over a wall in {} colours",
            colours.len()
        );
    }
    assert!(
        rock_blocks > 1_000,
        "{rock_blocks} blocks of rock in the chunks"
    );
}

/// **A canyon's rock holds the ores stone holds**: at every block under its
/// walls an ore of stone is there exactly where it would be if all rock were
/// stone, and the rest wears its band's colour. The same from a job's chunk.
#[test]
fn a_canyons_rock_holds_the_ores_of_stone() {
    let iron = BlockId(30);
    let mut coloured = blocks();
    coloured.ores.push(OreGen {
        block: iron,
        replaces: coloured.stone,
        max_y: i32::MAX,
        threshold_milli: 700,
        freq_milli: 350,
        seed_mix: 1,
    });
    let stone = TerrainBlocks {
        rock: TerrainBlocks::plain_rock(coloured.stone),
        ..coloured
    };
    let f = fixture(Kind::Narrow);
    let gen = f.gen();
    let n = Chunk::SIZE as i32;
    let (mut ores, mut rocks) = (0, 0);
    for [px, pz] in f.wall_points(6) {
        let top = gen.surface_height(px, pz);
        let origin = [px, top - 40, pz].map(|v| v.div_euclid(n) * n);
        let (chunk, want) = (
            gen.generate(origin, 1, coloured),
            gen.generate(origin, 1, stone),
        );
        for i in 0..Chunk::SIZE.pow(3) {
            let at = [i % 16, i / 16 % 16, i / 256];
            let [x, y, z] = std::array::from_fn(|a| origin[a] + at[a] as i32);
            let (have, want) = (
                chunk.get(at[0], at[1], at[2]),
                want.get(at[0], at[1], at[2]),
            );
            let alone = gen.block_at(x, y, z, coloured).unwrap_or(BlockId::AIR);
            assert_eq!(have, alone, "({x}, {y}, {z})");
            if want == coloured.stone {
                let colour = gen.rock_colour(x, y, z);
                let rock = colour.map_or(coloured.stone, |c| coloured.rock[c]);
                assert_eq!(have, rock, "({x}, {y}, {z})");
                rocks += u32::from(colour.is_some());
            } else {
                assert_eq!(have, want, "({x}, {y}, {z})");
                ores += u32::from(have == iron && gen.rock_colour(x, y, z).is_some());
            }
        }
    }
    eprintln!("{ores} blocks of ore in {rocks} of rock");
    assert!(ores > 100 && rocks > 10_000, "{ores} ores, {rocks} rocks");
}

/// **A coarse cell of a wall wears the colour of its own height**: under the
/// cell that holds the top, a cell of rock is one of the colours level 0
/// wears in the rows the cell covers, at every width the voxels are drawn at.
/// Where none of a cell's columns shows a riser in its rows it takes what
/// another height of the wall shows, soil or stone, but not that height's
/// colour.
#[test]
fn a_coarse_cell_wears_the_colour_of_its_own_height() {
    let blocks = blocks();
    let n = Chunk::SIZE as i32;
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture(kind);
        let gen = f.gen();
        for step in [2, 4, 8] {
            let (mut cells, wide) = (0, n * step);
            for [px, pz] in f.wall_points(8) {
                let top = gen.surface_height(px, pz);
                let origin = [px, top - wide / 2, pz].map(|v| v.div_euclid(wide) * wide);
                let chunk = gen.generate(origin, step, blocks);
                for i in 0..Chunk::SIZE.pow(3) {
                    let at = [i % 16, i / 16 % 16, i / 256];
                    let block = chunk.get(at[0], at[1], at[2]);
                    let under =
                        at[1] + 1 < 16 && chunk.get(at[0], at[1] + 1, at[2]) != BlockId::AIR;
                    if !under || !blocks.rock.contains(&block) {
                        continue;
                    }
                    let [x, y, z] = std::array::from_fn(|a| origin[a] + at[a] as i32 * step);
                    let colours: Vec<_> = (y..y + step)
                        .filter_map(|row| gen.rock_colour(x, row, z))
                        .map(|colour| blocks.rock[colour])
                        .collect();
                    assert!(
                        colours.contains(&block),
                        "{kind:?}, cells of {step}: {block:?} at ({x}, {y}, {z}), where level 0 has {colours:?}"
                    );
                    cells += 1;
                }
            }
            eprintln!("{kind:?}: {cells} cells of rock {step} wide");
            assert!(cells > 1_000, "{kind:?}: {cells} cells of {step}");
        }
    }
}

/// **Outside a canyon's lifted land rock is stone**, right up to its edge, and
/// in a world without canyons everywhere: no block of rock is ever placed
/// there, and the same columns hold the same stone as before.
#[test]
fn outside_a_canyon_rock_is_stone() {
    let blocks = blocks();
    // The column's blocks from its top down 40: none of rock, from a job's
    // patch and for the block alone; how many are stone.
    let stone_under = |gen: &WorldGen, x: i32, z: i32| {
        let top = gen.surface_height(x, z);
        let tile = gen.tiled([x - 2, z - 2], [x + 2, z + 2]);
        let mut stone = 0;
        for y in top - 40..=top {
            assert_eq!(gen.rock_colour(x, y, z), None, "({x}, {y}, {z})");
            assert_eq!(tile.rock_colour(x, y, z), None, "({x}, {y}, {z}) of a tile");
            let block = gen.block_at(x, y, z, blocks);
            assert_eq!(tile.block_at(x, y, z, blocks), block, "({x}, {y}, {z})");
            assert!(
                !block.is_some_and(|b| blocks.rock.contains(&b)),
                "rock at ({x}, {y}, {z})"
            );
            stone += u32::from(block == Some(blocks.stone));
        }
        stone
    };
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture(kind);
        let (gen, c) = (f.gen(), f.canyon());
        let plain = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::new(SEED));
        // Without canyons, the walls' own columns are stone.
        let mut stone = 0;
        for [x, z] in f.wall_points(12) {
            stone += stone_under(&plain, x, z);
        }
        assert!(
            stone > 100,
            "{kind:?}: {stone} blocks of stone under the plain land"
        );
        // With them, the columns round the lifted land's rectangle, and the
        // unlifted ones inside it.
        let (min, max) = c.lifted_area();
        let (mut outside, mut stone) = (0, 0);
        for k in 0..40 {
            let x = min[0] - 2 + (max[0] - min[0] + 4) * k / 39;
            let z = min[1] - 2 + (max[1] - min[1] + 4) * k / 39;
            for (x, z) in [
                (x, min[1] - 2),
                (x, max[1] + 2),
                (min[0] - 2, z),
                (max[0] + 2, z),
                (x, min[1] + 3),
                (min[0] + 3, z),
            ] {
                if c.lift_at(x, z) != 0 || f.plan.canyons.iter().any(|o| o.lift_at(x, z) != 0) {
                    continue;
                }
                outside += 1;
                stone += stone_under(&gen, x, z);
            }
        }
        assert!(
            outside > 100 && stone > 500,
            "{kind:?}: {outside} columns outside, {stone} blocks of stone"
        );
    }
}

/// What the rock's colour costs a chunk of nothing but rock inside a wall:
/// the tilt asked for every block against once a column. A measurement.
#[test]
#[ignore = "a measurement: cargo test --release -p cubara-world what_the_tilt_costs -- --ignored --nocapture"]
fn what_the_tilt_costs_a_chunk_of_rock() {
    use std::hint::black_box;
    use std::time::Instant;
    const SIDE: i32 = Chunk::SIZE as i32;
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture(kind);
        let gen = f.gen();
        let stack = Stack::new(f.maps.seed(), false);
        let (mut each, mut column, mut chunk) = (f64::MAX, f64::MAX, f64::MAX);
        for [px, pz] in f.wall_points(6) {
            let (cx, cz) = (px.div_euclid(SIDE), pz.div_euclid(SIDE));
            let (x0, z0) = (cx * SIDE, cz * SIDE);
            // A tile of its own for each run: a tile keeps what it worked out.
            let tile = || gen.tiled([x0, z0], [x0 + SIDE - 1, z0 + SIDE - 1]);
            let y0 = (gen.surface_height(px, pz) - 100).div_euclid(SIDE) * SIDE;
            let columns = || (z0..z0 + SIDE).flat_map(|z| (x0..x0 + SIDE).map(move |x| (x, z)));
            for _ in 0..200 {
                let (one, two) = (tile(), tile());
                let t = Instant::now();
                for (x, z) in columns() {
                    for y in y0..y0 + SIDE {
                        black_box(one.rock_colour(x, y, z));
                    }
                }
                each = each.min(t.elapsed().as_secs_f64() * 1e6);
                let t = Instant::now();
                for (x, z) in columns() {
                    let tilt = two.rock_tilt(x, z);
                    for y in y0..y0 + SIDE {
                        black_box(tilt.map(|tilt| wears(&stack, tilt, y)));
                    }
                }
                column = column.min(t.elapsed().as_secs_f64() * 1e6);
                let t = Instant::now();
                black_box(gen.generate([x0, y0, z0], 1, blocks()));
                chunk = chunk.min(t.elapsed().as_secs_f64() * 1e6);
            }
        }
        println!("{kind:?}: a chunk of rock, tilt for every block {each:.0} us, once a column {column:.0} us, the whole chunk {chunk:.0} us");
    }
}
