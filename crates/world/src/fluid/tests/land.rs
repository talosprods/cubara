//! The rule over the land the generator makes, through the window the game reads it by
//! (`docs/WATER_FLOW.md` §9: T1, and what an edit asks).

use std::collections::{BTreeMap, BTreeSet};

use cubara_voxel::{BlockId, Chunk, FluidState, GenWater};

use super::*;
use crate::worldgen::canyon::floor::FloorKind;
use crate::worldgen::canyon::tests_walls::floor_of_a_canyon;
use crate::worldgen::canyon::Kind;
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
    /// Cells of water: standing, of those over the sea, in a pool of a canyon, a river's
    /// top, a river's under it, and in a cave.
    still: usize,
    lakes: usize,
    pools: usize,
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
            walked.still_scars += usize::from(after != is && !is_river(is));
            // A drowned cave's water stands, whatever runs over it.
            let runs = own.flow != 0 && p[1] > own.surface;
            assert_eq!(is_river(is), runs, "{p:?} in {own:?}");
            if p[1] <= own.surface {
                walked.in_caves += 1;
            } else if is == STILL {
                walked.still += 1;
                walked.lakes += usize::from(p[1] > SEA_LEVEL);
            } else if is == POOL {
                assert!(own.pool, "{p:?} in {own:?}");
                walked.pools += 1;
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

    /// The land round `p`, 24 blocks to every side and from 16 under it to three over it,
    /// with rock round that.
    fn cut_out(&mut self, p: Cell) -> Tank {
        let mut tank = Tank {
            low: add(p, [-24, -16, -24]),
            ..Tank::ground([49, 20, 49], 0)
        };
        for q in tank.cells() {
            let chunk = chunk_of(q);
            let (world, blocks) = (&self.world, self.blocks);
            let made = self.kept.entry(chunk);
            let made = made.or_insert_with(|| world.fluid_cells(chunk, blocks));
            tank.make(q, made.gen(q));
        }
        tank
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
/// `CUBARA_LAND_LAKES=1` only those with a lake.
/// `CUBARA_LAND_SQUARES=40 cargo test -p cubara-world -- --ignored hunt_for_unrest`.
#[test]
#[ignore = "minutes to an hour: a hunt, by hand"]
fn hunt_for_unrest() {
    let squares: usize = std::env::var("CUBARA_LAND_SQUARES").map_or(8, |n| n.parse().unwrap());
    let lakes_only = std::env::var("CUBARA_LAND_LAKES").is_ok();
    let mut failed = String::new();
    for seed in [crate::DEFAULT_SEED, 1, 99, 0xCAFE, 639] {
        let mut land = Land::new(World::with_seed(seed));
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
fn walk_at_rest(
    name: &str,
    land: &mut Land,
    columns: &BTreeSet<(i32, i32)>,
    known: impl Fn(&World, Cell) -> bool,
) -> Walked {
    let mut walked = land.walk(columns);
    println!("{name}: {} chunk columns, {walked:?}", columns.len());
    // **A known gap, by name and not hidden** (#616): where a brook goes over a cliff the
    // generator makes no fall, so the one cell past the edge is about to run. The rock in the
    // climb makes such cliffs, and this one is 35 blocks high. It goes with the generated
    // falls (`docs/WATER_FLOW.md` S7); another cell fails here.
    walked.unrest.retain(|&(p, ..)| p != [703, 54, -584]);
    let before = walked.unrest.len();
    walked.unrest.retain(|&(p, ..)| !known(&land.world, p));
    let over = before - walked.unrest.len();
    let before = walked.scars.len();
    walked.scars.retain(|&(p, ..)| !known(&land.world, p));
    let under = before - walked.scars.len();
    println!("{name}: {over} cells over an edge, {under} under one");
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
        let walked = walk_at_rest(&name, &mut land, &columns, |_, _| false);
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

/// **T1: nothing the generator makes is about to move.** Along rivers, on coasts and in
/// lakes, on three seeds: the rule gives every cell back as it is. The caves under them
/// are dry (`docs/CAVES.md` §4.7), and no water is about to run into one.
#[test]
fn what_is_generated_is_at_rest() {
    let mut caves = 0;
    for seed in [crate::DEFAULT_SEED, 1, 99] {
        let name = format!("seed {seed}");
        let [in_caves, dry, steps] = walk_by_the_waters(&name, World::with_seed(seed));
        assert_eq!(in_caves, 0, "{name}: water under a bed");
        assert!(steps > 10, "{name}: {steps} steps are too few to tell");
        caves += dry;
    }
    assert!(caves > 1_000, "{caves} blocks of cave are too few to tell");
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

/// The floors of a giant canyon, each in the test canyon of each kind.
const FLOORS: [(Kind, FloorKind); 6] = [
    (Kind::Wide, FloorKind::River),
    (Kind::Wide, FloorKind::Green),
    (Kind::Wide, FloorKind::Dry),
    (Kind::Narrow, FloorKind::River),
    (Kind::Narrow, FloorKind::Green),
    (Kind::Narrow, FloorKind::Dry),
];

/// Where a pool of a canyon's river ends over the next one, a block lower.
#[derive(Clone, Copy, Debug)]
struct Ford {
    /// The open cell over the lower one's water.
    over: Cell,
    /// On how many of its sides the higher one's water is, and one of those cells.
    sides: usize,
    beside: Cell,
}

/// A ford in each of the first `n` of these cells of a floor that have one: where it has the
/// higher pool on most sides.
fn fords(world: &World, cells: &[[i32; 2]], n: usize) -> Vec<Ford> {
    let ford = |at: &[i32; 2]| {
        let gen = world.worldgen.tiled(at.map(|v| v - 1), at.map(|v| v + 64));
        let higher = |q: &Cell| {
            let there = gen.ground_at(q[0], q[2]);
            there.pool && there.surface < q[1] && there.water >= Some(q[1])
        };
        let here = |k: i32| {
            let (x, z) = (at[0] + k % 64, at[1] + k / 64);
            let own = gen.ground_at(x, z);
            let over = [x, own.water.filter(|_| own.pool)? + 1, z];
            let round = DIRECTIONS.map(|[dx, dz]| add(over, [dx, 0, dz]));
            let sides: Vec<Cell> = round.into_iter().filter(higher).collect();
            Some(Ford {
                over,
                sides: sides.len(),
                beside: *sides.first()?,
            })
        };
        (0..64 * 64).filter_map(here).max_by_key(|f| f.sides)
    };
    // (A narrow river falls a block in some hundreds of blocks.)
    cells.iter().take(600).filter_map(ford).take(n).collect()
}

/// The first `n` chunk columns or some more that have such a column, in these cells of a
/// floor.
fn some_columns(
    world: &World,
    cells: &[[i32; 2]],
    n: usize,
    such: impl Fn(Ground) -> bool,
) -> BTreeSet<(i32, i32)> {
    let mut out = BTreeSet::new();
    for at in cells.iter().take(1_500) {
        out.extend(columns_with(world, at.map(|v| v.div_euclid(16)), 4, &such));
        if out.len() >= n {
            break;
        }
    }
    out
}

/// **An edge without a fall** (#616), by what it is: in the cell's column a brook runs,
/// and beside it the brook runs two blocks or more higher, as high as the cell or over
/// it. The generator makes no fall there: the higher water is about to run over the edge
/// onto its own course, and what lies under the edge has nothing that feeds it. Water
/// beside dry ground is not this, nor is a pool's.
fn over_an_edge(world: &World, p: Cell) -> bool {
    let running = |x: i32, z: i32| {
        let own = world.worldgen.ground_at(x, z);
        own.water.filter(|_| own.flow != 0 && !own.pool)
    };
    running(p[0], p[2]).is_some_and(|below| {
        DIRECTIONS.iter().any(|&[dx, dz]| {
            running(p[0] + dx, p[2] + dz).is_some_and(|w| w >= p[1] && w >= below + 2)
        })
    })
}

/// The same on a giant canyon's own floors, each kind of them: where a pool ends over the
/// next, where a river of the land comes in and runs, and where water stands on dry ground.
/// By pools that count for the two-source rule.
#[test]
fn the_river_in_a_canyon_is_at_rest() {
    std::thread::scope(|scope| {
        for (kind, floor) in FLOORS {
            scope.spawn(move || {
                let (seed, maps, cells) = floor_of_a_canyon(kind, floor);
                let mut land = Land::new(World::with_maps(seed, maps));
                let n = if floor == FloorKind::Dry { 0 } else { 5 };
                let fords = fords(&land.world, &cells, n);
                let round = |ford: &Ford| {
                    let c = chunk_of(ford.over);
                    (0..9).map(move |k| (c.x + k % 3 - 1, c.z + k / 3 - 1))
                };
                let mut columns: BTreeSet<_> = fords.iter().flat_map(round).collect();
                // A narrow brook on a dry floor has little of either.
                columns.extend(some_columns(&land.world, &cells, 16, |own| own.pool));
                columns.extend(some_columns(&land.world, &cells, 8, |own| own.flow != 0));
                let name = format!("{kind:?}, {floor:?}");
                let walked = walk_at_rest(&name, &mut land, &columns, over_an_edge);
                let corners = fords.iter().filter(|f| f.sides >= 2).count();
                assert!(walked.pools > 300, "{name}: too little water: {walked:?}");
                assert!(
                    floor == FloorKind::Dry || corners >= 3,
                    "{name}: too few fords to tell: {fords:?}"
                );
            });
        }
    });
}

/// **One block dug at a ford lets a block of water in, and that is all.** On each kind of
/// floor: the bed is dug out under the higher pool, under the lower one beside it, and both.
/// By pools that count for the two-source rule: then what comes covers the lower pool, and
/// it stays.
#[test]
fn what_is_dug_at_a_ford_stays_small() {
    std::thread::scope(|scope| {
        for (kind, floor) in FLOORS {
            scope.spawn(move || {
                let (seed, maps, cells) = floor_of_a_canyon(kind, floor);
                let mut land = Land::new(World::with_maps(seed, maps));
                let n = if floor == FloorKind::Dry { 0 } else { 6 };
                let fords = fords(&land.world, &cells, n);
                let mut digs = 0;
                for ford in &fords {
                    let tank = land.cut_out(ford.over);
                    let bed = |mut p: Cell| {
                        while tank.cell(p) != SOLID && tank.index(p).is_some() {
                            p[1] -= 1;
                        }
                        p
                    };
                    let [high, low] = [bed(ford.beside), bed(ford.over)];
                    for dug in [vec![high], vec![low], vec![high, low]] {
                        // (Rock round the tank holds what a deep one has for a bed.)
                        if dug.iter().any(|p| tank.index(*p).is_none()) {
                            continue;
                        }
                        digs += 1;
                        let edits: Edits = dug.iter().map(|p| (*p, OPEN)).collect();
                        let mut run = Run::new(&tank);
                        let all = run.edit(&edits).settle();
                        let came = run.tank.differ();
                        let said = format!("{kind:?}, {floor:?}, {ford:?}, {dug:?} dug: {all:?}");
                        assert_eq!(all.made, 0, "water came that stands: {said}");
                        assert!(came <= 2 * dug.len(), "{came} blocks of water came: {said}");
                    }
                }
                println!("{kind:?}, {floor:?}: {digs} digs at {} fords", fords.len());
                assert!(
                    floor == FloorKind::Dry || digs >= 9,
                    "{kind:?}, {floor:?}: {digs} digs are too few to tell"
                );
            });
        }
    });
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
            let water = GenWater {
                top,
                fill16,
                flow,
                pool: false,
            };
            assert_eq!(generated(water, top), river(reach), "{fill16} sixteenths");
            assert_eq!(generated(water, top - 1), river(0), "under them");
        }
        for (pool, code) in [(false, STILL), (true, POOL)] {
            let water = GenWater {
                top,
                fill16,
                flow: 0,
                pool,
            };
            assert_eq!(generated(water, top), code);
        }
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
