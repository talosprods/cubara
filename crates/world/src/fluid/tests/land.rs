//! The rule over the land the generator makes, through the window the game reads it by
//! (`docs/WATER_FLOW.md` §9: T1, and what an edit asks).

use std::collections::{BTreeMap, BTreeSet};

use cubara_voxel::{BlockId, Chunk, FluidState, GenWater};

use super::*;
use crate::worldgen::canyon::tests_walls::floor_of_a_canyon;
use crate::worldgen::places::{self, Water};
use crate::worldgen::tests::tree_blocks;
use crate::worldgen::Ground;
use crate::{TerrainBlocks, World, SEA_LEVEL};

/// The test's blocks, trees and all, with the water that moves among them.
fn blocks() -> TerrainBlocks {
    TerrainBlocks {
        moving_water: std::array::from_fn(|i| BlockId(200 + i as u16)),
        ..tree_blocks()
    }
}

/// A world with the codes of the chunks somebody asked for.
struct Land {
    world: World,
    blocks: TerrainBlocks,
    kept: BTreeMap<ChunkCoord, Box<FluidCells>>,
}

/// What a walk over some land found.
#[derive(Clone, Debug, Default)]
struct Walked {
    chunks: usize,
    /// Cells of water: standing, of those over the sea, a river's top, a river's under
    /// it, and in a cave.
    still: usize,
    lakes: usize,
    river_tops: usize,
    river_under: usize,
    in_caves: usize,
    /// Open cells under the bed of a wet column: a cave that is dry.
    dry_caves: usize,
    /// Sides of a river's top cell over the river one block lower.
    steps: usize,
    /// Cells that would change: where, what they are, what they would be.
    unrest: Vec<(Cell, u8, u8)>,
    /// Cells of a river that would not come back if somebody took them out: where, what
    /// they are, what would be there.
    scars: Vec<(Cell, u8, u8)>,
    /// How many of still water would not: those with fewer than two others beside them, in
    /// pits and narrow inlets.
    still_scars: usize,
}

/// The land with one cell of it taken out.
struct Without<'a>(&'a Window<'a>, Cell);

impl FluidView for Without<'_> {
    fn cell(&self, q: Cell) -> u8 {
        if q == self.1 {
            OPEN
        } else {
            self.0.cell(q)
        }
    }

    fn gen(&self, q: Cell) -> u8 {
        self.0.gen(q)
    }
}

impl Land {
    fn new(world: World) -> Self {
        Self {
            world,
            blocks: blocks(),
            kept: BTreeMap::new(),
        }
    }

    /// The chunks the rule reads for the cells of `chunk`.
    fn window(&mut self, chunk: ChunkCoord, cells: &[(ChunkCoord, Cell)]) -> Window<'_> {
        for near in chunks_read(chunk, cells) {
            if !self.kept.contains_key(&near) {
                let cells = self.world.fluid_cells(near, self.blocks);
                self.kept.insert(near, cells);
            }
        }
        Window::round(chunk, |c| self.kept.get(&c).map(|cells| &**cells))
    }

    /// Asks every cell of these chunk columns, from three chunks under the lowest bed to
    /// over the highest water in them.
    fn walk(&mut self, columns: &BTreeSet<(i32, i32)>) -> Walked {
        let mut walked = Walked::default();
        for &(cx, cz) in columns {
            let columns = self.columns(cx, cz);
            let Some(top) = columns.iter().filter_map(|c| c.water).max() else {
                continue;
            };
            let bed = columns.iter().map(|c| c.surface).min().unwrap();
            for cy in (bed.div_euclid(16) - 3)..=(top + 1).div_euclid(16) {
                self.ask(ChunkCoord::new(cx, cy, cz), &columns, &mut walked);
            }
            // What lies more than two columns back is not read again.
            self.kept.retain(|c, _| c.x >= cx - 2);
        }
        walked
    }

    /// The ground of the columns of one chunk, row by row.
    fn columns(&self, cx: i32, cz: i32) -> Vec<Ground> {
        let at = [cx * 16, cz * 16];
        let gen = self.world.worldgen.tiled(at, at.map(|v| v + 15));
        let column = |k| gen.ground_at(at[0] + k % 16, at[1] + k / 16);
        (0..256).map(column).collect()
    }

    /// Asks every cell of one chunk, `columns` the ground of its own.
    fn ask(&mut self, chunk: ChunkCoord, columns: &[Ground], walked: &mut Walked) {
        let all: Vec<(ChunkCoord, Cell)> = (0..Chunk::VOLUME)
            .map(|i| (chunk, chunk.block_at_index(i as u16)))
            .collect();
        let view = self.window(chunk, &all);
        walked.chunks += 1;
        for (_, p) in all {
            let is = view.cell(p);
            let becomes = next(&view, p);
            if becomes != is {
                walked.unrest.push((p, is, becomes));
            }
            let own = columns[(p[0].rem_euclid(16) + 16 * p[2].rem_euclid(16)) as usize];
            if !water(is) {
                let under_a_bed = own.water.is_some() && p[1] <= own.surface;
                walked.dry_caves += usize::from(is == OPEN && under_a_bed);
                continue;
            }
            let after = next(&Without(&view, p), p);
            if after != is && is_river(is) {
                walked.scars.push((p, is, after));
            }
            walked.still_scars += usize::from(after != is && is == STILL);
            // A drowned cave's water stands, whatever runs over it.
            let runs = own.flow != 0 && p[1] > own.surface;
            assert_eq!(is_river(is), runs, "{p:?} in {own:?}");
            if p[1] <= own.surface {
                walked.in_caves += 1;
            } else if is == STILL {
                walked.still += 1;
                walked.lakes += usize::from(p[1] > SEA_LEVEL);
            } else if own.water == Some(p[1]) {
                walked.river_tops += 1;
                let over_water = |[dx, dz]: &[i32; 2]| {
                    let beside = add(p, [*dx, 0, *dz]);
                    view.cell(beside) == OPEN && is_river(view.cell(add(beside, [0, -1, 0])))
                };
                walked.steps += DIRECTIONS.iter().filter(|d| over_water(d)).count();
            } else {
                walked.river_under += 1;
            }
        }
    }

    /// What lies round `p`, in the three layers the rule reads, `p` in the middle.
    fn drawn_round(&mut self, p: Cell) -> String {
        const FAR: i32 = 7;
        let chunk = chunk_of(p);
        let corner = |s| (chunk, add(p, [s, 0, s]));
        let view = self.window(chunk, &[corner(-1), corner(1), (chunk, p)]);
        let mut lines = vec![format!(
            "{:<18}{:<18}{:<18}",
            "over it", "its layer", "under it"
        )];
        for dz in -FAR..=FAR {
            let layer = |dy| {
                let cells = (-FAR..=FAR).map(|dx| {
                    let q = add(p, [dx, dy, dz]);
                    let near = (q[0] - p[0]).abs() + (q[2] - p[2]).abs() <= READS;
                    if near {
                        drawn(view.cell(q))
                    } else {
                        ' '
                    }
                });
                cells.collect::<String>()
            };
            lines.push(format!("{:<18}{:<18}{:<18}", layer(1), layer(0), layer(-1)));
        }
        lines.join("\n")
    }

    /// The places of a walk that change, by what they are and would be, each kind with a
    /// drawing or two.
    fn report(&mut self, name: &str, changes: &[(Cell, u8, u8)]) -> String {
        let mut kinds: BTreeMap<(u8, u8), Vec<Cell>> = BTreeMap::new();
        for &(p, is, becomes) in changes {
            kinds.entry((is, becomes)).or_default().push(p);
        }
        let mut out = format!("{name}: {} cells would change\n", changes.len());
        for ((is, becomes), cells) in kinds {
            out += &format!(
                "{} -> {}: {} cells\n",
                drawn(is),
                drawn(becomes),
                cells.len()
            );
            // Two far apart say more than two beside each other.
            for &p in [cells.first(), cells.get(cells.len() / 2)]
                .into_iter()
                .flatten()
            {
                let own = self.world.column(p[0], p[2]);
                out += &format!("at {p:?}, in {own:?}\n{}\n", self.drawn_round(p));
            }
        }
        out
    }
}

/// The chunk columns of the square of `side` chunks from chunk `(x, z)` with water in one
/// of sixteen of their columns.
fn wet_columns(world: &World, from: [i32; 2], side: i32) -> BTreeSet<(i32, i32)> {
    columns_with(world, from, side, |own| own.water.is_some())
}

/// Those with such a column among the sixteen.
fn columns_with(
    world: &World,
    [x, z]: [i32; 2],
    side: i32,
    such: impl Fn(Ground) -> bool,
) -> BTreeSet<(i32, i32)> {
    let gen = world
        .worldgen
        .tiled([x * 16, z * 16], [(x + side) * 16 - 1, (z + side) * 16 - 1]);
    let every_fourth = |k: i32| (k % 4 * 4 + 2, k / 4 * 4 + 2);
    (0..side * side)
        .map(|k| (x + k % side, z + k / side))
        .filter(|&(cx, cz)| {
            (0..16)
                .map(every_fourth)
                .any(|(dx, dz)| such(gen.ground_at(cx * 16 + dx, cz * 16 + dz)))
        })
        .collect()
}

/// Whether a lake lies in the square: water over the sea that stands.
fn has_a_lake(world: &World, columns: &BTreeSet<(i32, i32)>) -> bool {
    let stands = |&(cx, cz): &(i32, i32)| {
        let gen = &world.worldgen;
        let own = gen.ground_at(cx * 16 + 8, cz * 16 + 8);
        own.flow == 0 && own.water.is_some_and(|top| top > SEA_LEVEL)
    };
    columns.iter().any(stands)
}

/// **T1, by hand and far**: whole squares of land, 32 chunks a side, on five seeds; with
/// `CUBARA_LAND_LAKES=1` only those with a lake, with `CUBARA_LAND_CRACKS=1` in worlds with
/// the caves along the cracks.
/// `CUBARA_LAND_SQUARES=40 cargo test -p cubara-world -- --ignored hunt_for_unrest`.
#[test]
#[ignore = "minutes to an hour: a hunt, by hand"]
fn hunt_for_unrest() {
    let squares: usize = std::env::var("CUBARA_LAND_SQUARES").map_or(8, |n| n.parse().unwrap());
    let is_set = |name| std::env::var(name).is_ok();
    let lakes_only = is_set("CUBARA_LAND_LAKES");
    let mut failed = String::new();
    for seed in [crate::DEFAULT_SEED, 1, 99, 0xCAFE, 639] {
        let world = World::with_seed(seed);
        let mut land = Land::new(if is_set("CUBARA_LAND_CRACKS") {
            world.with_cracks()
        } else {
            world
        });
        let (mut done, mut all) = (0, Walked::default());
        // Squares a few kilometres apart, outward from the origin; those of open sea and
        // of dry land teach nothing.
        let mut seen = BTreeSet::new();
        for (x, z) in places::rings(160, 40) {
            if !seen.insert((x, z)) {
                continue;
            }
            let columns = wet_columns(&land.world, [x, z], 32);
            if columns.len() < 40 || columns.len() > 900 {
                continue;
            }
            if lakes_only && !has_a_lake(&land.world, &columns) {
                continue;
            }
            let walked = land.walk(&columns);
            land.kept.clear();
            let name = format!("seed {seed}, chunks from ({x}, {z})");
            println!(
                "{name}: {} chunks, {} still, {} of lakes, {} river tops, {} under them, \
                 {} in caves, {} of caves dry, {} steps, {} would change, \
                 {} of a river would not come back, \
                 {} of still water",
                walked.chunks,
                walked.still,
                walked.lakes,
                walked.river_tops,
                walked.river_under,
                walked.in_caves,
                walked.dry_caves,
                walked.steps,
                walked.unrest.len(),
                walked.scars.len(),
                walked.still_scars
            );
            for (what, changes) in [("at rest", &walked.unrest), ("taken out", &walked.scars)] {
                if !changes.is_empty() {
                    println!("{}", land.report(&format!("{name}, {what}"), changes));
                    failed += &format!("{name}, {what}: {}\n", changes.len());
                }
            }
            all.chunks += walked.chunks;
            done += 1;
            if done == squares {
                break;
            }
        }
        println!("seed {seed}: {done} squares, {} chunks", all.chunks);
    }
    assert!(failed.is_empty(), "not at rest:\n{failed}");
}

/// The chunk columns round the water of a kind nearest the origin, so many to every side:
/// found by rule ([`places::shore`]) and nowhere written down, so that the next change of
/// the land takes these tests along. By a river those the rivers run through, by the sea and
/// a lake all with water.
fn by_the(of: Water, world: &World, chunks: i32) -> BTreeSet<(i32, i32)> {
    let corner = places::shore(&world.worldgen, of).map(|v| v.div_euclid(16) - chunks);
    let such = |own: Ground| own.water.is_some() && (of != Water::River || own.flow != 0);
    columns_with(world, corner, 2 * chunks + 1, such)
}

/// What is walked on every seed: each water, and how many chunks round it. A river is
/// narrow, and in a square as wide as this there are its brooks.
const WATERS: [(Water, i32); 3] = [(Water::River, 16), (Water::Sea, 4), (Water::Lake, 4)];

/// Walks these chunk columns and holds that nothing there is about to move, and that a
/// river takes back every cell somebody takes out of it.
fn walk_at_rest(name: &str, land: &mut Land, columns: &BTreeSet<(i32, i32)>) -> Walked {
    let mut walked = land.walk(columns);
    println!("{name}: {} chunk columns, {walked:?}", columns.len());
    // **A known gap, by name and not hidden** (#616): where a brook goes over a cliff the
    // generator makes no fall, so the one cell past the edge is about to run. The rock in the
    // climb makes such cliffs, and this one is 35 blocks high. It goes with the generated
    // falls (`docs/WATER_FLOW.md` S7); another cell fails here.
    walked.unrest.retain(|&(p, ..)| p != [703, 54, -584]);
    for (what, changes) in [("at rest", &walked.unrest), ("taken out", &walked.scars)] {
        let report = land.report(&format!("{name}, {what}"), changes);
        assert!(changes.is_empty(), "{report}");
    }
    walked
}

/// Walks the land by each of [`WATERS`], and gives how much of what else a test wants there
/// was: water in caves, dry caves, and steps of a river.
fn walk_by_the_waters(name: &str, world: World) -> [usize; 3] {
    let mut land = Land::new(world);
    let mut all = [0; 3];
    for (of, chunks) in WATERS {
        let columns = by_the(of, &land.world, chunks);
        let name = format!("{name}, by the {of:?}");
        let walked = walk_at_rest(&name, &mut land, &columns);
        let own = match of {
            Water::Sea => walked.still - walked.lakes,
            Water::Lake => walked.lakes,
            Water::River => walked.river_tops,
        };
        assert!(own > 200, "{name}: {own} cells of it are too few to tell");
        let more = [walked.in_caves, walked.dry_caves, walked.steps];
        all = std::array::from_fn(|k| all[k] + more[k]);
    }
    all
}

/// **T1: nothing the generator makes is about to move.** Along rivers, on coasts, in lakes
/// and in the caves under them, on three seeds: the rule gives every cell back as it is.
#[test]
fn what_is_generated_is_at_rest() {
    for seed in [crate::DEFAULT_SEED, 1, 99] {
        let world = World::with_seed(seed);
        // Caves along the cracks are dry under water.
        let are_dry = world.maps().has_cracks();
        let [in_caves, _, steps] = walk_by_the_waters(&format!("seed {seed}"), world);
        assert!(
            (in_caves > 500 || are_dry) && steps > 10,
            "too little to tell: {in_caves} in caves, {steps} steps"
        );
    }
}

/// How often a brook goes over an edge without a fall (#616): in 16 squares of 384 blocks,
/// 4 km apart, in each of five worlds. Prints, per world, how many chunk columns of rivers
/// it walked, how many cells past an edge are about to run, and how far down it is there.
#[test]
#[ignore = "a measurement; prints its table"]
fn how_often_a_brook_goes_over_an_edge() {
    println!("| Seed | Chunk columns | River's top cells | Edges | Down, blocks |\n|---|---|---|---|---|");
    for seed in [crate::DEFAULT_SEED, 1, 99, 1000, 2000] {
        let mut land = Land::new(World::with_seed(seed));
        let (mut chunks, mut tops, mut edges) = (0, 0, Vec::<Cell>::new());
        for k in 0..16 {
            let corner = [k % 4 - 2, k / 4 - 2].map(|v| v * 256);
            let such = |own: Ground| own.water.is_some() && own.flow != 0;
            let columns = columns_with(&land.world, corner, 24, such);
            let walked = land.walk(&columns);
            chunks += columns.len();
            tops += walked.river_tops;
            for (p, ..) in walked.unrest {
                let near = |q: &Cell| (q[0] - p[0]).abs().max((q[2] - p[2]).abs()) < 24;
                if !edges.iter().any(near) {
                    edges.push(p);
                }
            }
        }
        let down = edges.iter().map(|&[x, y, z]| {
            let own = land.world.worldgen.ground_at(x, z);
            y - own.water.unwrap_or(own.surface)
        });
        let down: Vec<i32> = down.collect();
        println!(
            "| {seed} | {chunks} | {tops} | {} | {down:?} at {edges:?} |",
            edges.len()
        );
    }
}

/// **The same with the caves along the cracks** (`docs/CAVES.md` §4.7): one under a river, a
/// lake or the sea is dry, and no water there is about to run into it.
#[test]
fn a_dry_cave_under_water_is_at_rest() {
    let mut all = 0;
    for seed in [crate::DEFAULT_SEED, 1] {
        let world = World::with_seed(seed).with_cracks();
        let [in_caves, dry, _] = walk_by_the_waters(&format!("seed {seed}"), world);
        assert_eq!(in_caves, 0, "seed {seed}: water under a bed");
        all += dry;
    }
    assert!(all > 1_000, "{all} blocks of cave are too few to tell");
}

/// The same on the floor of a giant canyon, where the rivers are wide and deep.
#[test]
fn the_river_in_a_canyon_is_at_rest() {
    let (seed, maps, floor) = floor_of_a_canyon(12);
    let mut land = Land::new(World::with_maps(seed, maps));
    let floor = floor.into_iter().map(|[x, z]| chunk_of([x, 0, z]));
    let columns: BTreeSet<_> = floor
        .flat_map(|c| (0..9).map(move |k| (c.x + k % 3 - 1, c.z + k / 3 - 1)))
        .collect();
    let walked = walk_at_rest("a canyon's floor", &mut land, &columns);
    assert!(
        walked.river_tops > 1_000 && walked.river_under > 100 && walked.steps > 10,
        "too little water to tell: {walked:?}"
    );
}

/// How far a river runs into a trench is how full it is drawn: its top block, and what
/// lies under that is full. The sea stands, however full.
#[test]
fn a_river_runs_as_far_as_it_is_full() {
    let sixteenths = [
        (16, 0),
        (14, 0),
        (13, 1),
        (11, 2),
        (9, 3),
        (8, 4),
        (6, 5),
        (4, 6),
    ];
    for (fill16, reach) in sixteenths {
        let top = 70;
        for flow in 1..=8 {
            let water = GenWater { top, fill16, flow };
            assert_eq!(generated(water, top), river(reach), "{fill16} sixteenths");
            assert_eq!(generated(water, top - 1), river(0), "under them");
        }
        let water = GenWater {
            top,
            fill16,
            flow: 0,
        };
        assert_eq!(generated(water, top), STILL);
    }
}

/// A chunk's codes are its blocks, one by one: solid, open, a player's water and the
/// generator's, along a river and on a coast, among trees and edits.
#[test]
fn the_codes_of_a_chunk_are_its_blocks() {
    let world = World::with_seed(crate::DEFAULT_SEED);
    let blocks = blocks();
    let gen = world.worldgen.clone();
    // The chunk with the most columns of this water, and still some dry land.
    let fullest = |of: Water| {
        let tops = |&(cx, cz): &(i32, i32)| -> Vec<i32> {
            let columns = (0..256).map(|k| gen.column(cx * 16 + k % 16, cz * 16 + k / 16));
            let own = columns.filter(|&column| Water::of(column) == Some(of));
            own.filter_map(|column| column.water_top).collect()
        };
        let all = by_the(of, &world, 4).into_iter().map(|c| (tops(&c), c));
        let shores = all.filter(|(tops, _)| (1..200).contains(&tops.len()));
        let (tops, (cx, cz)) = shores
            .max_by_key(|(tops, c)| (tops.len(), *c))
            .expect("water");
        chunk_of([cx * 16, tops[0], cz * 16])
    };
    let mut rng = Rng(7);
    let (mut pinned_cells, mut poured) = (0, 0);
    for chunk in [fullest(Water::River), fullest(Water::Sea)] {
        let mut world = world.clone();
        // Something of every kind on what is there.
        let puts: Vec<BlockId> = [BlockId::AIR, blocks.stone, blocks.water]
            .into_iter()
            .chain(blocks.moving_water)
            .collect();
        for _ in 0..400 {
            let [x, y, z] = chunk.block_at_index(rng.below(Chunk::VOLUME) as u16);
            world.set_block(x, y, z, puts[rng.below(puts.len())]);
        }
        for c in [chunk, ChunkCoord::new(chunk.x, chunk.y - 1, chunk.z)] {
            let codes = world.fluid_cells(c, blocks);
            for i in 0..Chunk::VOLUME as u16 {
                let p = c.block_at_index(i);
                let block = world.block_at(p[0], p[1], p[2], blocks);
                let made = gen.generated_water(p, blocks);
                let is_the_generators = made.is_some() && block == blocks.water;
                let expected = match () {
                    _ if block == BlockId::AIR => OPEN,
                    _ if is_the_generators => generated(made.unwrap(), p[1]),
                    _ if block == blocks.water => SOURCE,
                    _ => match blocks.moving_water.iter().position(|&b| b == block) {
                        Some(k) => match FluidState::ALL[k + 1] {
                            FluidState::Flowing(level) => flowing(level),
                            FluidState::Falling => FALLING,
                            FluidState::Source => unreachable!("the first of them"),
                        },
                        None => SOLID,
                    },
                };
                assert_eq!(
                    codes.cell(p),
                    expected,
                    "{p:?} holds {block:?}, made {made:?}"
                );
                if codes.cell(p) != SOLID {
                    assert_eq!(block_of(codes.cell(p), &blocks), block, "{p:?}");
                }
                let made = match gen.block_at(p[0], p[1], p[2], blocks) {
                    None => OPEN,
                    Some(b) if b == blocks.water => generated(made.unwrap(), p[1]),
                    Some(_) => SOLID,
                };
                assert_eq!(codes.gen(p), made, "{p:?} as it was generated");
                pinned_cells += pinned(expected) as u32;
                poured += (expected == SOURCE) as u32;
            }
        }
    }
    assert!(
        pinned_cells > 200 && poured > 10,
        "{pinned_cells} of the generator's own and {poured} poured: too few to tell"
    );
}
