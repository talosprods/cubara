//! The rock layers in the world, and how still they lie round a canyon
//! (`docs/ROCK_LAYERS.md` §2, §3 and §7, PR 4).

use cubara_voxel::rock::ROCKS;
use cubara_voxel::{BlockId, BlockRegistry, Chunk};

use super::calm::{Calms, FADE, SHUT, WHOLE};
use super::tests_walls::{fixture, fixture_with_layers, Fixture};
use super::Kind;
use crate::mesh::mesh_node;
use crate::node::NodeKey;
use crate::worldgen::layers::{Bed, Corners, Squares};
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::rock::fault;
use crate::worldgen::rocks::CELLS_ASKED;
use crate::worldgen::tests::DEFAULT_TEST_SEED;
use crate::worldgen::{places, rock_height, OreSet, TerrainBlocks, WorldGen, DISTANT_CAVE_DEPTH};
use crate::{maps_seed, World};

const ROCK: u16 = 10;
const ORE: u16 = 50;

/// Rock `k` is block `10 + k` and its ore block `50 + k`, so that a block names
/// both.
fn blocks() -> TerrainBlocks {
    TerrainBlocks {
        oak: None,
        ores: OreSet::EMPTY,
        grass: BlockId(1),
        soil: BlockId(2),
        stone: BlockId(3),
        water: BlockId(4),
        moving_water: TerrainBlocks::STILL_WATER,
        plant: BlockId::AIR,
        other_plants: [BlockId::AIR; 5],
        torches: TerrainBlocks::NO_TORCHES,
        rock: std::array::from_fn(|k| BlockId(ROCK + k as u16)),
        ore: std::array::from_fn(|k| BlockId(ORE + k as u16)),
        loose: TerrainBlocks::no_loose(BlockId(2)),
    }
}

/// The rock of a block of the layers, of an ore the rock it lies in.
fn rock_of(block: BlockId) -> Option<usize> {
    let rocks = ROCKS.len() as u16;
    let of = |first: u16| (first..first + rocks).contains(&block.0);
    let first = [ORE, ROCK].into_iter().find(|&first| of(first))?;
    Some(usize::from(block.0 - first))
}

/// The bed of a block and its height in the stack.
fn bed_at(maps: &Maps, calms: &Calms, block: [i32; 3]) -> (Bed, i64) {
    let layers = maps.rock_layers().expect("a world with layers");
    Corners::over(layers, calms.clone(), block, block).bed_at(block)
}

const WAYS: [[i32; 2]; 8] = [
    [256, 0],
    [181, 181],
    [0, 256],
    [-181, 181],
    [-256, 0],
    [-181, -181],
    [0, -256],
    [181, -181],
];

/// Tunnels of 1,000 blocks: from the middle of a wall into the rock behind it, the
/// ways on which they come out of the canyon's reach (whole 624 blocks behind the
/// walls' cells, and those go on up to the rim).
fn tunnels(f: &Fixture, walls: usize) -> Vec<Vec<[i32; 3]>> {
    let gen = f.gen();
    let mut tunnels = Vec::new();
    for [x, z] in f.wall_points(walls) {
        let y = gen.surface_height(x, z);
        for [dx, dz] in WAYS {
            let at = |d: i32| [x + dx * d / 256, y, z + dz * d / 256];
            let [ex, _, ez] = at(1000);
            let calms = f.maps.calms([ex, ez], [ex, ez]);
            if calms.is_free() || calms.wind(at(1000)).folds == WHOLE {
                tunnels.push((0..=1000).map(at).collect());
            }
        }
    }
    tunnels
}

/// **A canyon's walls climb the beds a player sees in them**: on every bare wall
/// the rock changes where a cliff begins and where it ends, and nowhere inside a
/// band of the stack the walls climb.
#[test]
fn a_canyons_wall_changes_rock_at_the_edges_of_its_cliffs() {
    let blocks = blocks();
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        let (gen, walls) = (f.gen(), f.walls());
        let climb = gen.rock().expect("a world with canyons");
        let stack = climb.stack();
        let (mut cliffs, mut edges, mut rows) = (0, 0, 0);
        for [px, pz] in f.wall_points(30) {
            for (dx, dz) in [(0, 0), (3, 0), (0, 5), (-6, 7)] {
                let (x, z) = (px + dx, pz + dz);
                if walls.listed(x, z).is_empty() {
                    continue;
                }
                let top = gen.surface_height(x, z);
                // The height in the stack the wall is climbed at here.
                let height = |y: i32| rock_height(y) - walls.tilt(x, z);
                let rock = |y: i32| {
                    let block = gen.block_at(x, y, z, blocks);
                    block.and_then(rock_of)
                };
                for y in top - 90..top {
                    let (Some(under), Some(over)) = (rock(y), rock(y + 1)) else {
                        continue;
                    };
                    rows += 1;
                    let (low, high) = (height(y), height(y + 1));
                    if stack.band_at(low).0 == stack.band_at(high).0 {
                        assert_eq!(under, over, "{kind:?}: {x} {y} {z}, inside a band");
                    } else {
                        edges += 1;
                    }
                    if stack.hard_layer_at(low) != stack.hard_layer_at(high) {
                        assert_ne!(under, over, "{kind:?}: {x} {y} {z}, a cliff's edge");
                        cliffs += 1;
                    }
                }
            }
        }
        eprintln!("{kind:?}: {cliffs} edges of cliffs, {edges} of bands, in {rows} rows");
        assert!(cliffs > 60 && edges > cliffs, "{kind:?}: {cliffs}, {edges}");
    }
}

/// **No bed jumps on the way out of a canyon.** Along a tunnel of 1,000 blocks from a
/// wall, in which the straight beds bend away and begin to fold, the height in the
/// stack changes by at most 2 blocks a block more than the folds do there of
/// themselves (those reach 4); so it does in a shaft down from the floor. A fault is
/// a jump of its own, and its place is left out.
#[test]
fn no_bed_jumps_on_the_way_out_of_a_canyon() {
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        let seed = f.maps.seed();
        let throw = |[x, _, z]: [i32; 3]| fault(seed, f64::from(x), f64::from(z), 32.0).1;
        let (mut steps, mut faults, mut worst) = (0, 0, 0);
        let mut follow = |path: &[[i32; 3]], up: i64| {
            let ends = [path[0], path[path.len() - 1]];
            let end = |a: usize| [ends[0][a].min(ends[1][a]), ends[0][a].max(ends[1][a])];
            let ([x0, x1], [z0, z1]) = (end(0), end(2));
            let calms = f.maps.calms([x0, z0], [x1, z1]);
            let folds = |place| calms.wind(place).folds;
            assert_eq!([folds(ends[0]), folds(ends[1])], [0, WHOLE], "{ends:?}");
            let steps_in = |calms: &Calms| -> Vec<i64> {
                let heights = path.iter().map(|&place| bed_at(&f.maps, calms, place).1);
                let heights: Vec<_> = heights.collect();
                heights.windows(2).map(|h| h[1] - h[0] - up).collect()
            };
            // Of the folds' own steps as much is there as of the folds.
            let (here, free) = (steps_in(&calms), steps_in(&Calms::default()));
            for (k, at) in path.windows(2).enumerate() {
                let own = i64::from(folds(at[0]).max(folds(at[1]))) * free[k].abs();
                let step = here[k].abs() - own / i64::from(WHOLE);
                if (throw(at[1]) - throw(at[0])).abs() > 0.25 {
                    faults += 1;
                    continue;
                }
                steps += 1;
                worst = worst.max(step);
                assert!(step <= 512, "{kind:?}: {step} of 256 between {at:?}");
            }
        };
        for tunnel in tunnels(&f, 40) {
            follow(&tunnel, 0);
        }
        for [x, z] in f.floor_points(6) {
            let floor = f.gen().surface_height(x, z);
            let shaft: Vec<_> = (0..=1000).map(|d| [x, floor - d, z]).collect();
            follow(&shaft, -256);
        }
        eprintln!("{kind:?}: {steps} steps, {faults} at a fault, {worst} of 256 at most");
        assert!(steps > 14_000, "{kind:?}: {steps}");
        assert!(faults * 20 < steps, "{kind:?}: {faults}");
    }
}

/// **The winding comes in by the distance to the walls**, not to the land the canyon
/// lifts: none within [`SHUT`] blocks of a cell that lists a wall, whole [`FADE`]
/// farther, and never less on the way out than nearer by.
#[test]
fn the_folds_are_as_whole_as_the_walls_are_far() {
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        let walls = f.walls();
        // The nearest cell of 64 that lists a wall, looked for one by one.
        let nearest = |x: i32, z: i32| {
            let cell = [x, z].map(|v| v.div_euclid(64));
            let mut least = i64::MAX;
            for j in cell[1] - 12..=cell[1] + 12 {
                for i in cell[0] - 12..=cell[0] + 12 {
                    if !walls.listed(i * 64, j * 64).is_empty() {
                        let away = |v: i32, i: i32| (i * 64 - v).max(v - i * 64 - 64).max(0);
                        let (dx, dz) = (i64::from(away(x, i)), i64::from(away(z, j)));
                        least = least.min(dx * dx + dz * dz);
                    }
                }
            }
            least.isqrt()
        };
        let (mut still, mut between, mut whole) = (0, 0, 0);
        for [x, z] in f.wall_points(12) {
            for d in (0..2000).step_by(71) {
                for [dx, dz] in WAYS {
                    let place = [x + dx * d / 256, 100, z + dz * d / 256];
                    let calms = f.maps.calms([place[0], place[2]], [place[0], place[2]]);
                    let folds = calms.wind(place).folds;
                    let far = nearest(place[0], place[2]);
                    // Between the corners the distance is mixed: within a cell of
                    // the true one.
                    match far {
                        0 => assert_eq!(folds, 0, "{place:?}"),
                        _ if far >= i64::from(SHUT + FADE + 32) => {
                            assert_eq!(folds, WHOLE, "{place:?}, {far} away");
                            whole += 1;
                        }
                        _ => {
                            let share = |far: i64| {
                                let t = (far - i64::from(SHUT)).clamp(0, i64::from(FADE)) as f64
                                    / f64::from(FADE);
                                t * t * (3.0 - 2.0 * t)
                            };
                            let is = f64::from(folds) / f64::from(WHOLE);
                            let (least, most) = (share(far - 32), share(far + 32));
                            assert!(least <= is && is <= most, "{place:?}: {is}, {far} away");
                            between += 1;
                        }
                    }
                    still += usize::from(folds == 0);
                }
            }
        }
        eprintln!("{kind:?}: {still} still, {between} between, {whole} whole");
        assert!(still > 100 && between > 300 && whole > 50, "{kind:?}");
    }
}

/// The nodes of a level that hold the walls of a canyon, and those of plain land,
/// each with its generator.
fn nodes(level: u32) -> Vec<(WorldGen, NodeKey)> {
    let wide = 16 << level;
    let holding = |gen: &WorldGen, x: i32, z: i32| {
        let y = gen.surface_height(x, z);
        NodeKey::new(level, [x, y, z].map(|v: i32| v.div_euclid(wide)))
    };
    let mut nodes = Vec::new();
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        for [x, z] in f.wall_points(8) {
            // On the wall, and where the rock begins to wind.
            nodes.extend([0, 400].map(|by| (f.gen(), holding(&f.gen(), x + by, z))));
        }
    }
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    nodes.extend((0..6).map(|k| (gen.clone(), holding(&gen, 1789 * k, -2741 * k))));
    nodes
}

/// **A coarse cell wears the rock of a real block**: the one that holds the cell's
/// top wears the rock of the top block of one of its columns, or, where that lies
/// farther off than the cell is wide, the rock at its own height: a cell half way down
/// a cliff once wore the rock of the rim, and one over a cave's mouth that of its floor,
/// specks of another colour in every band of a canyon's wall. One of a wall wears a rock
/// that lies in its rows in one of its columns. Never an ore.
#[test]
fn a_coarse_cell_wears_the_rock_of_a_real_block() {
    let blocks = blocks();
    let (mut tops, mut sides) = (0, 0);
    for level in 1..=3 {
        for (gen, node) in nodes(level) {
            let [ox, oy, oz] = node.world_origin();
            let (step, v) = (node.extent_chunks(), node.cell_height_blocks());
            let made = gen.generate_aniso([ox, oy, oz], step, v, blocks);
            let ground = gen.node_ground(ox, oz, step);
            let [nx, ny, nz] = made.dims();
            let wide = 16 * step - 1;
            let maps = gen.maps();
            let calms = maps.calms([ox, oz], [ox + wide, oz + wide]);
            let layers = maps.rock_layers().expect("a world with layers");
            let node = ([ox, oy, oz], [ox + wide, oy + wide, oz + wide]);
            let mut corners = Corners::over(layers, calms, node.0, node.1);
            for (i, k) in (0..nx * nz).map(|c| (c % nx, c / nx)) {
                let (x, z) = (ox + i as i32 * step, oz + k as i32 * step);
                let top = ground.cell(k * nx + i).top;
                let columns = || (0..step * step).map(|c| (x + c % step, z + c / step));
                for j in 0..ny {
                    let y = oy + j as i32 * v;
                    let block = made.get(i, j, k);
                    assert!(block.0 < ORE, "ore in a cell of {step} at {x} {y} {z}");
                    let Some(rock) = rock_of(block) else {
                        continue;
                    };
                    if y > top || y + v <= top - 8 {
                        continue;
                    }
                    let mut real = Vec::new();
                    if top < y + v {
                        for (cx, cz) in columns() {
                            let shown = gen.column(cx, cz).top;
                            if (shown - top).abs() <= step {
                                let block = gen.block_at(cx, shown, cz, blocks);
                                real.extend(block.and_then(rock_of));
                            } else {
                                let (bed, _) = corners.bed_at([cx, top, cz]);
                                real.push(usize::from(bed.rock));
                            }
                        }
                        tops += 1;
                    } else {
                        for (cx, cz) in columns() {
                            let rocks = (y..y + v).map(|row| corners.bed_at([cx, row, cz]).0.rock);
                            real.extend(rocks.map(usize::from));
                        }
                        sides += 1;
                    }
                    assert!(
                        real.contains(&rock),
                        "level {level}: {rock} at {x} {y} {z}, where level 0 has {real:?}"
                    );
                }
            }
        }
    }
    eprintln!("{tops} tops, {sides} cells under them");
    assert!(tops > 2_000 && sides > 2_000, "{tops}, {sides}");
}

/// **No cell that cannot be seen is asked for its rock**: a coarse node deep in the
/// ground asks nothing, and one at the surface asks for an eighth of its cells: a
/// skin of the ground, the caves' walls, and the node's own sides.
#[test]
fn no_unseen_cell_is_asked_for_its_rock() {
    let blocks = blocks();
    let asked = |gen: &WorldGen, node: NodeKey| {
        let before = CELLS_ASKED.get();
        let (step, v) = (node.extent_chunks(), node.cell_height_blocks());
        let made = gen.generate_aniso(node.world_origin(), step, v, blocks);
        (CELLS_ASKED.get() - before, made)
    };
    for level in 1..=3 {
        let (mut all, mut cells) = (0, 0);
        for (gen, node) in nodes(level) {
            let [x, y, z] = node.pos;
            let (count, made) = asked(&gen, node);
            let [nx, ny, nz] = made.dims();
            all += count;
            cells += (nx * ny * nz) as u32;
            // Under the lowest ground of all, with room to spare.
            let deep = NodeKey::new(level, [x, y - 40, z]);
            let (count, made) = asked(&gen, deep);
            assert_eq!(count, 0, "level {level}: {deep:?}");
            assert_eq!(made.get(3, 5, 7), blocks.stone);
        }
        eprintln!("level {level}: {all} asked of {cells}");
        assert!(
            all > 1_000 && all * 6 < cells,
            "level {level}: {all} of {cells}"
        );
    }
}

/// **No face shows a cell nobody asked for its rock**: such a cell is plain stone,
/// and no face of a coarse node is, as built or in the middle of its morph. But for
/// one kind: a node's side deeper than a cave opens at its level, which is drawn in
/// case a finer node beside it has a cave there.
#[test]
fn no_face_of_a_coarse_node_is_plain_stone() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("blocks");
    let blocks = TerrainBlocks::from_registry(&registry);
    // Plain stone's texture is 1, and every other 0.
    let layer_of = |name: &str| u32::from(name == "stone");
    // How many triangles a node has, and how many of them of plain stone.
    let worn = |world: &World, node: NodeKey| {
        let [ox, oy, oz] = node.world_origin();
        let wide = 16 * node.extent_chunks();
        let world = world.tiled_for(node);
        let ground = world.worldgen.node_ground(ox, oz, wide / 16);
        let mesh = mesh_node(&world, &registry, &layer_of, node, blocks);
        let mesh = mesh.map(|mesh| mesh.mesh).unwrap_or_default();
        let triangles = mesh.indices.chunks(3);
        let bare = triangles.clone().filter(|corners| {
            let corners = [0, 1, 2].map(|k| mesh.vertices[corners[k] as usize]);
            let at = corners.map(|v| [v.x(), v.y(), v.z()].map(|v| v as i32));
            let low = |a: usize| at.iter().map(|at| at[a]).min().expect("corners");
            let high = |a: usize| at.iter().map(|at| at[a]).max().expect("corners");
            let side = (0..3).any(|a| low(a) == high(a) && [0, wide].contains(&low(a)));
            // The highest ground over any cell the triangle touches.
            let cells = |a: usize| (low(a) * 16 / wide).min(15)..=(high(a) * 16 / wide).min(15);
            let over = cells(2).flat_map(|k| cells(0).map(move |i| (k * 16 + i) as usize));
            let peaks = over.map(|at| ground.cell(at).columns.last().expect("a column").top);
            let deep = oy + high(1) <= peaks.max().expect("cells") - DISTANT_CAVE_DEPTH + 1;
            corners[0].tex_layer() == 1 && !(side && deep)
        });
        (triangles.len(), bare.count())
    };
    // Without the layers there is plain stone to be seen: in the walls of the pits of the
    // picture tests' land. (The game's own land had such pits too, before its caves lay
    // along cracks.)
    let old = World::over_test_land(DEFAULT_TEST_SEED);
    let pits = places::pits(&old.worldgen, 4);
    assert_eq!(pits.len(), 4);
    for level in 1..=3 {
        let mut all_of_them = 0;
        for (gen, node) in nodes(level) {
            let world = World::with_maps(gen.seed(), gen.maps().clone());
            let (all, bare) = worn(&world, node);
            assert_eq!(bare, 0, "level {level}: {node:?}, of {all}");
            all_of_them += all;
        }
        assert!(all_of_them > 10_000, "level {level}: {all_of_them}");
        let wide = 16 << level;
        let plain = pits.iter().map(|&(x, z)| {
            let at = [x, old.column(x, z).top, z].map(|v| v.div_euclid(wide));
            worn(&old, NodeKey::new(level, at)).1
        });
        let plain: Vec<usize> = plain.collect();
        eprintln!("level {level}: {plain:?} triangles of plain stone at the pits");
        assert!(plain.iter().sum::<usize>() > 0, "level {level}: {plain:?}");
    }
}

/// **The layers move no ground**: with them every block is what it is without, but
/// for stone, which is a rock or its ore. So no ore lies in the soil, though the
/// rule for the clusters alone would have it there.
#[test]
fn no_ore_lies_in_the_soil() {
    let blocks = blocks();
    let layered = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let plain = WorldGen::with_maps(1000, Maps::with_canyons(maps_seed(1000)));
    let layers = layered.maps().rock_layers().expect("layers");
    let (mut ores, mut lost, mut stones) = (0, 0, 0);
    for k in 0..150 {
        let (x, z) = (k % 15 * 211 - 1500, k / 15 * 307 - 1500);
        let top = plain.surface_height(x, z);
        let origin = [x, top - 6, z].map(|v| v.div_euclid(16) * 16);
        let (with, without) = [&layered, &plain]
            .map(|gen| gen.generate(origin, 1, blocks))
            .into();
        let (mut beds, mut ore) = ([Bed::default(); Chunk::VOLUME], [false; Chunk::VOLUME]);
        let calms = layered
            .maps()
            .calms([origin[0], origin[2]], [origin[0] + 15, origin[2] + 15]);
        let mut open = layered.open().expect("a world with layers");
        layers.fill_with_ore(calms, origin, &mut open, &mut beds, &mut ore);
        for (i, ore) in ore.into_iter().enumerate() {
            let at = [i % 16, i / 16 % 16, i / 256];
            let (with, without) = (
                with.get(at[0], at[1], at[2]),
                without.get(at[0], at[1], at[2]),
            );
            if without == blocks.stone {
                stones += 1;
                assert!(rock_of(with).is_some(), "{with:?} at {at:?} of {origin:?}");
                ores += usize::from(with.0 >= ORE);
            } else {
                assert_eq!(with, without, "{at:?} of {origin:?}");
                lost += usize::from(ore && blocks.is_solid(without));
            }
        }
    }
    eprintln!("{ores} of ore in {stones} of stone, {lost} that would lie in the soil");
    assert!(ores > 100 && lost > 20, "{ores}, {lost}");
}

/// **A chunk is its blocks**: at a canyon's wall, where the winding comes in, far
/// down and out on the plain, each block asked alone is the chunk's, whether a job's
/// generator is asked or the world's own.
#[test]
fn a_chunk_of_layers_is_its_blocks() {
    let blocks = blocks();
    let (mut ores, mut rocks) = (0, std::collections::BTreeSet::new());
    let mut look = |gen: &WorldGen, place: [i32; 3]| {
        let origin = place.map(|v| v.div_euclid(16) * 16);
        let job = gen.tiled(
            [origin[0] - 40, origin[2] - 40],
            [origin[0] + 56, origin[2] + 56],
        );
        let chunk = gen.generate(origin, 1, blocks);
        for i in 0..Chunk::VOLUME {
            let at = [i % 16, i / 16 % 16, i / 256];
            let block = chunk.get(at[0], at[1], at[2]);
            assert_ne!(block, blocks.stone, "every stone is a rock");
            ores += usize::from(block.0 >= ORE);
            rocks.extend(rock_of(block));
            if i % 5 == 0 {
                let [x, y, z] = std::array::from_fn(|a| origin[a] + at[a] as i32);
                for gen in [gen, &job] {
                    let alone = gen.block_at(x, y, z, blocks).unwrap_or(BlockId::AIR);
                    assert_eq!(block, alone, "{x} {y} {z}");
                }
            }
        }
    };
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        let gen = f.gen();
        for [x, z] in f.wall_points(5) {
            for (aside, under) in [(0, 8), (0, 300), (60, 8), (250, 30), (900, 60)] {
                let top = gen.surface_height(x + aside, z);
                look(&gen, [x + aside, top - under, z]);
            }
        }
    }
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    for k in 0..8 {
        look(&gen, [1789 * k, 60 - 40 * k, -2741 * k]);
    }
    assert!(ores > 50, "{ores} blocks of ore");
    assert_eq!(rocks.len(), ROCKS.len(), "every rock is somewhere");
}

/// **A lone block's ore makes nothing on the tick.** It asks how far the open is, up
/// to 800 blocks off, and how the canyons near still the rock; whoever prepared the
/// node that holds it has made all of that.
#[test]
fn a_lone_block_of_a_prepared_node_makes_no_region() {
    let blocks = blocks();
    let places: Vec<_> = [Kind::Wide, Kind::Narrow]
        .into_iter()
        .flat_map(|kind| {
            let f = fixture(kind);
            let gen = f.gen();
            let [x, z] = f.wall_points(1)[0];
            // On the wall, where the folds come in, and where only the roll does.
            [0, 500, 3_000].map(|by| [x + by, gen.surface_height(x + by, z), z])
        })
        .chain([[2056, 40, -9000]])
        .collect();
    let mut waited = 0;
    for [x, y, z] in places {
        let make = || {
            let maps = Maps::with_layers(4000);
            WorldGen::with_maps(maps_seed(4000), maps)
        };
        let world = crate::World::with_maps(maps_seed(4000), make().maps().clone());
        let maps = world.maps();
        for under in [4, 60, 200] {
            let node = NodeKey::new(0, [x, y - under, z].map(|v: i32| v.div_euclid(16)));
            world.prepare_node(node);
            assert!(maps.ready([x, z], [x, z], 1));
            assert_eq!(maps.made_by_others(), 0, "the worker made them by the list");
            let origin = node.world_origin();
            for i in (0..Chunk::VOLUME as i32).step_by(31) {
                let at = [i % 16, i / 16 % 16, i / 256];
                world.block_at(
                    origin[0] + at[0],
                    origin[1] + at[1],
                    origin[2] + at[2],
                    blocks,
                );
            }
            assert_eq!(maps.made_by_others(), 0, "{node:?}");
        }
        // The ground alone, as far as its ore reads it, is not all it waits for.
        if walls_reach(&make(), [x, z]) {
            let gen = make();
            let maps = gen.maps();
            let (lo, hi) = Squares::area([x, z], [x, z]);
            maps.prepare_land(lo, hi, 16);
            assert!(maps.land_ready(lo, hi, 1), "{x} {z}");
            assert!(!maps.ready([x, z], [x, z], 1), "{x} {z}");
            waited += 1;
        }
        // Not prepared, the same block does make them: the check can fail.
        // (No `surface_height` before it: the lakes' guard asks for the canyon plans with it,
        // and the walls' regions come with them, so the block after it would make none.)
        let cold = make();
        assert_eq!(cold.maps().made_by_others(), 0);
        cold.block_at(x, y - 60, z, blocks);
        assert!(cold.maps().made_by_others() > 0, "{x} {y} {z}");
    }
    assert!(waited >= 4, "{waited} places near walls");
}

/// Whether the walls of a canyon still the folds at a column.
fn walls_reach(gen: &WorldGen, at: [i32; 2]) -> bool {
    let calms = gen.maps().calms(at, at);
    !calms.is_free() && calms.wind([at[0], 100, at[1]]).folds < WHOLE
}
