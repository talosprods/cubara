//! Digging where the generator's own water is (`docs/WATER_FLOW.md` §9: T12, T13, T21): a
//! hole in a river's bank and one under its bed, a trench from the sea and from a lake, a
//! cave under a river, a dam, and holes anywhere. What is dug fills, what is put back
//! drains, and the land is as it was.

use cubara_world::fluid::{chunks_read, FluidCells, Window, READS, STILL};
use cubara_world::places::rings;
use cubara_world::DEFAULT_SEED;

use super::*;

const SIDES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// Whose land is dug in, each time by the water nearest its origin ([`Rig::by_the`]): no
/// place is written down here, or the next change of the land would leave it dry.
const SEEDS: [u64; 2] = [DEFAULT_SEED, 1];
/// And for the hunt.
const HUNT: [u64; 6] = [DEFAULT_SEED, 1, 2, 99, 0xCAFE, 639];

/// A shore: the last column of water, the way to the dry land beside it, and the height
/// of the water's top block.
#[derive(Clone, Copy, Debug)]
struct Shore {
    at: [i32; 2],
    side: [i32; 2],
    top: i32,
}

impl Shore {
    /// The cell `steps` onto the land and `down` under the water's top.
    fn cell(&self, steps: i32, down: i32) -> Cell {
        let [x, z] = self.at;
        let [dx, dz] = self.side;
        [x + dx * steps, self.top - down, z + dz * steps]
    }

    /// The row of the first `blocks` blocks of land, level with the water's top.
    fn trench(&self, blocks: i32) -> Vec<Cell> {
        (1..=blocks).map(|k| self.cell(k, 0)).collect()
    }
}

/// How many blocks of whole ground lie behind a shore that a trench is dug into.
const GROUND: i32 = 11;

/// Numbers that look like chance and are the same on every machine.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: i32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((self.0 >> 33) % n as u64) as i32
    }
}

impl Rig {
    /// A world of this seed as it was generated.
    fn of_seed(seed: u64) -> Self {
        Rig::over(World::with_seed(seed))
    }

    fn generated(&self) -> World {
        World::with_maps(self.s.world.seed(), Arc::clone(self.s.world.maps()))
    }

    /// Shores with [`GROUND`] blocks of whole ground behind them, outward from the one
    /// nearest the origin and 200 blocks apart.
    fn shores(&self, of: Water, count: usize) -> Vec<Shore> {
        let found = self.shores_with(GROUND, of, count);
        assert_eq!(found.len(), count, "too few shores of {of:?}");
        found
    }

    /// The same with so much ground behind them, or fewer where there are no more.
    fn shores_with(&self, ground: i32, of: Water, count: usize) -> Vec<Shore> {
        let world = &self.s.world;
        let from = self.by_the(of);
        let mut found: Vec<Shore> = Vec::new();
        for (dx, dz) in rings(12, 120) {
            if found.len() == count {
                break;
            }
            let [x, z] = [from[0] + dx, from[1] + dz];
            let far = |s: &Shore| (s.at[0] - x).abs().max((s.at[1] - z).abs()) > 200;
            if world.column(x, z).water_top.is_some() && found.iter().all(far) {
                let shore = |&side| self.shore([x, z], side, ground);
                let mut all = SIDES.iter().filter_map(shore);
                found.extend(all.find(|s| Water::of(world.column(s.at[0], s.at[1])) == Some(of)));
            }
        }
        found
    }

    /// The shore on the way from the wet column `at` to `side`, if so many blocks of whole
    /// ground are behind it.
    fn shore(&self, [x, z]: [i32; 2], side: [i32; 2], ground: i32) -> Option<Shore> {
        let world = &self.s.world;
        let along = |k: i32| [x + side[0] * k, z + side[1] * k];
        let wet = |k: i32| world.column(along(k)[0], along(k)[1]).water_top;
        let last = (0..40).find(|&k| wet(k + 1).is_none())?;
        let shore = Shore {
            at: along(last),
            side,
            top: wet(last)?,
        };
        // Ground round every block that is dug, but for the river's own side.
        let solid = |[x, y, z]: Cell| world.is_solid_at(x, y, z, self.blocks);
        let [ax, az] = [side[1], side[0]];
        let whole = (1..=ground).all(|k| {
            let [x, y, z] = shore.cell(k, 0);
            solid([x, y, z])
                && solid([x, y - 1, z])
                && solid([x + ax, y, z + az])
                && solid([x - ax, y, z - az])
        });
        whole.then_some(shore)
    }

    /// Whether the river steps down a block right beside this shore's last column.
    fn steps_down(&self, shore: &Shore) -> bool {
        let [x, z] = shore.at;
        let beside = SIDES.map(|[dx, dz]| self.s.world.column(x + dx, z + dz).water_top);
        beside.into_iter().flatten().any(|top| top < shore.top)
    }

    /// Asks every cell of the chunks near `cells` what the rule makes of it, from the
    /// world as it is and nothing the server kept.
    fn assert_at_rest(&self, name: &str, cells: impl IntoIterator<Item = Cell>) {
        let world = &self.s.world;
        let chunk_of = |[x, y, z]: Cell| ChunkCoord::from_block(x, y, z);
        let mut chunks = BTreeSet::new();
        for [x, y, z] in cells {
            for k in 0..8 {
                let far = |bit: i32, by: i32| if k >> bit & 1 == 0 { -by } else { by };
                chunks.insert(chunk_of([
                    x + far(0, READS),
                    y + far(1, 1),
                    z + far(2, READS),
                ]));
            }
        }
        let mut fresh: BTreeMap<ChunkCoord, Box<FluidCells>> = BTreeMap::new();
        for chunk in chunks {
            let all: Vec<(ChunkCoord, Cell)> = (0..cubara_voxel::Chunk::VOLUME)
                .map(|i| (chunk, chunk.block_at_index(i as u16)))
                .collect();
            for near in chunks_read(chunk, &all) {
                let make = || world.fluid_cells(near, self.blocks);
                fresh.entry(near).or_insert_with(make);
            }
            let view = Window::round(chunk, |c| fresh.get(&c).map(|kept| &**kept));
            for &(_, p) in &all {
                for stratum in [Stratum::Standing, Stratum::Moving] {
                    let change = view.ask(stratum, p);
                    assert_eq!(change, None, "{name}: {p:?} is not at rest");
                }
            }
        }
    }

    /// Digs `holes` out and puts stone in `walls`, lets the water come to rest, and gives
    /// the water there is then that the generator did not make.
    fn dig(&mut self, name: &str, holes: &[Cell], walls: &[Cell]) -> BTreeMap<Cell, FluidState> {
        let first = holes.iter().chain(walls).next().expect("something to dig");
        self.stand(self.who, [first[0], first[1] + 3, first[2]]);
        for &p in holes {
            self.put(p, BlockId::AIR);
        }
        for &p in walls {
            self.put(p, self.blocks.stone);
        }
        let ticks = self.settle();
        assert!(self.s.world.fluids().is_empty(), "{name}: some of it waits");
        let made = self.generated();
        let mut water = self.poured();
        water.retain(|&[x, y, z], _| self.at([x, y, z]) != made.block_at(x, y, z, self.blocks));
        println!("{name}: {} blocks of water in {ticks} ticks", water.len());
        let touched = holes.iter().chain(walls).copied();
        self.assert_at_rest(name, touched.chain(water.keys().copied()));
        water
    }

    /// Fills `holes` with what was there and takes `walls` out, lets the water come to
    /// rest, and holds the world against the generator's. Gives the cells of still water
    /// that stay away, and what is there instead: one comes back between two others, by the
    /// classic rule, and so none in a narrow inlet. No other cell may stay away. They are
    /// filled by hand then, so that whoever digs next begins on whole land.
    fn put_back(
        &mut self,
        name: &str,
        holes: &[Cell],
        walls: &[Cell],
    ) -> Vec<(Cell, Option<FluidState>)> {
        let (made, blocks) = (self.generated(), self.blocks);
        for &p in walls {
            self.put(p, BlockId::AIR);
        }
        for &[x, y, z] in holes {
            let was = made.block_at(x, y, z, blocks);
            if !blocks.is_water(was) {
                self.put([x, y, z], was);
            }
        }
        self.settle();
        let differ = |world: &World| -> Vec<Cell> {
            let edits = world.edits();
            let other = edits.filter(|&(p, b)| b != made.block_at(p[0], p[1], p[2], blocks));
            other.map(|(p, _)| p).collect()
        };
        let mut away = Vec::new();
        for p in differ(&self.s.world) {
            let [x, y, z] = p;
            let chunk = ChunkCoord::from_block(x, y, z);
            let still = made.fluid_cells(chunk, blocks).gen(p) == STILL;
            assert!(still, "{name}: {p:?} is not as it was");
            // Counted here and not asked of the rule, which may be what is wrong.
            let others = SIDES.map(|[dx, dz]| self.at([x + dx, y, z + dz]));
            let others = others.iter().filter(|&&b| b == blocks.water).count();
            let below = self.at([x, y - 1, z]);
            let runs_off = below == BlockId::AIR || blocks.moving_water.contains(&below);
            assert!(
                others < 2 || runs_off,
                "{name}: {p:?} stays away between {others} others"
            );
            away.push((p, self.state(p)));
        }
        if !away.is_empty() {
            for &(p, _) in &away {
                self.put(p, blocks.water);
            }
            self.settle();
            assert_eq!(differ(&self.s.world), [] as [Cell; 0], "{name}");
        }
        away
    }
}

/// What the owner is to see: a trench dug from a river's bank fills by itself, block after
/// block from the river, one to seven of them by how full the river is; and it is dry
/// again once the bank is closed. Only right beside a step of the river nothing comes: water
/// runs to the nearest drop (`docs/WATER_FLOW.md` §4.3), and there that is the river's own.
#[test]
fn a_trench_dug_in_a_rivers_bank_fills_and_drains() {
    for seed in SEEDS {
        let mut rig = Rig::of_seed(seed);
        let shores = rig.shores(Water::River, 6);
        let level = shores.iter().filter(|shore| !rig.steps_down(shore)).count();
        assert!(
            level >= 3,
            "seed {seed}: {level} banks by a level river only"
        );
        for shore in shores {
            let name = format!("seed {seed}, a bank at {shore:?}");
            let trench = shore.trench(GROUND - 1);
            let water = rig.dig(&name, &trench, &[]);
            let filled = trench.iter().take_while(|p| water.contains_key(*p)).count();
            let expected = if rig.steps_down(&shore) { 0..=0 } else { 1..=7 };
            assert!(expected.contains(&filled), "{name}: {filled} blocks filled");
            assert_eq!(filled, water.len(), "{name}: water in {water:?}");
            // Lower with every block, down to the last there is.
            let levels: Vec<_> = trench[..filled].iter().map(|p| water[p]).collect();
            let first = 8 - filled as u8;
            let expected: Vec<_> = (first..=7).map(FluidState::Flowing).collect();
            assert_eq!(levels, expected, "{name}");
            // The first block closed is enough: the rest drains.
            let [x, y, z] = trench[0];
            let was = rig.generated().block_at(x, y, z, rig.blocks);
            rig.put(trench[0], was);
            rig.settle();
            assert!(
                rig.poured().is_empty(),
                "{name}: {:?} is left",
                rig.poured()
            );
            assert_eq!(rig.put_back(&name, &trench, &[]), [], "{name}");
        }
    }
}

/// T42 on the game's own coasts and lakes: water that stands runs seven blocks into a
/// trench and makes no source in it, however often it is dug.
#[test]
fn a_trench_from_the_sea_or_a_lake_takes_seven_blocks() {
    for seed in SEEDS {
        let mut rig = Rig::of_seed(seed);
        let shores = [Water::Sea, Water::Lake].map(|of| rig.shores(of, 3));
        for shore in shores.into_iter().flatten() {
            let name = format!("seed {seed}, {shore:?}");
            let trench = shore.trench(GROUND - 1);
            let water = rig.dig(&name, &trench, &[]);
            let expected: BTreeMap<Cell, FluidState> = trench
                .iter()
                .copied()
                .zip((1..=7).map(FluidState::Flowing))
                .collect();
            assert_eq!(water, expected, "{name}");
            assert_eq!(rig.put_back(&name, &trench, &[]), [], "{name}");
        }
    }
}

/// T13 on real land: a shaft under a river or the sea fills to its bottom and a room at its
/// end gets a floor of water; what lies over it stays; and it drains once it is plugged.
#[test]
fn a_shaft_under_the_water_fills_and_drains_when_plugged() {
    let mut dug = 0;
    for (of, seed) in [(Water::River, SEEDS[0]), (Water::Sea, SEEDS[1])] {
        let mut rig = Rig::of_seed(seed);
        for shore in rig.shores(of, 5) {
            let name = format!("seed {seed}, under {shore:?}");
            let [x, z] = shore.at;
            let bed = rig.s.world.column(x, z).surface;
            let whole = (0..25 * 9).all(|k| {
                let [dx, dz, down] = [k % 5 - 2, k / 5 % 5 - 2, k / 25];
                let world = &rig.s.world;
                world.is_solid_at(x + dx, bed - down, z + dz, rig.blocks) || down == 0
            });
            if !whole {
                continue;
            }
            dug += 1;
            let holes: Vec<Cell> = (0..6).map(|down| [x, bed - down, z]).collect();
            let room = (0..9).map(|k| [x + k % 3 - 1, bed - 6, z + k / 3 - 1]);
            let holes: Vec<Cell> = holes.into_iter().chain(room).collect();
            let water = rig.dig(&name, &holes, &[]);
            for down in 0..=6 {
                let cell = water.get(&[x, bed - down, z]);
                assert_eq!(cell, Some(&FluidState::Falling), "{name}: {down} down");
            }
            for p in &holes[6..] {
                assert!(water.contains_key(p), "{name}: {p:?} is dry");
            }
            let over = rig.at([x, bed + 1, z]);
            assert_eq!(over, rig.blocks.water, "{name}: what lay over it is gone");
            rig.put([x, bed, z], rig.blocks.stone);
            rig.settle();
            assert!(
                rig.poured().is_empty(),
                "{name}: {:?} is left",
                rig.poured()
            );
            assert_eq!(rig.put_back(&name, &holes, &[]), [], "{name}");
        }
    }
    assert!(dug >= 4, "whole ground under {dug} places only");
}

impl Rig {
    /// Ways through the bed of a river down to a cave, outward from the river nearest the
    /// origin and 100 blocks apart: of each the blocks that are to be dug, from the bed on.
    fn shafts_to_caves(&self, count: usize) -> Vec<Vec<Cell>> {
        const DEEPEST: usize = 30;
        let world = &self.s.world;
        let from = self.by_the(Water::River);
        let mut found: Vec<Vec<Cell>> = Vec::new();
        // Out to 1,920 blocks: where the land is steep a river has few caves under it.
        for (dx, dz) in rings(8, 240) {
            let [x, z] = [from[0] + dx, from[1] + dz];
            let far = |s: &Vec<Cell>| (s[0][0] - x).abs().max((s[0][2] - z).abs()) > 100;
            let own = world.column(x, z);
            if Water::of(own) != Some(Water::River) || !found.iter().all(far) {
                continue;
            }
            let down = (0..DEEPEST as i32).map(|k| [x, own.surface - k, z]);
            let shaft: Vec<Cell> = down
                .take_while(|&[x, y, z]| world.is_solid_at(x, y, z, self.blocks))
                .collect();
            if shaft.len() < DEEPEST {
                found.push(shaft);
            }
            if found.len() == count {
                return found;
            }
        }
        panic!("only {} caves under the rivers round {from:?}", found.len());
    }
}

/// With the caves along the cracks (`docs/CAVES.md` §4.7) one under a river is dry, until
/// somebody digs down to it through the bed: the water falls onto its floor and runs on from
/// there. It is dry again once the bed is closed.
#[test]
fn a_cave_under_a_river_is_dry_until_it_is_dug_open() {
    let seed = SEEDS[0];
    let mut rig = Rig::over(World::with_seed(seed).with_cracks());
    for shaft in rig.shafts_to_caves(3) {
        let name = format!("seed {seed}, {} down from {:?}", shaft.len(), shaft[0]);
        let [x, lowest, z] = shaft[shaft.len() - 1];
        let under = (1..).map(|k| [x, lowest - k, z]);
        let cave: Vec<Cell> = under.take_while(|&p| rig.at(p) == BlockId::AIR).collect();
        assert!(!cave.is_empty(), "{name}: water in the cave");
        rig.assert_at_rest(&name, [shaft[0], cave[0]]);
        let water = rig.dig(&name, &shaft, &[]);
        for p in shaft.iter().chain(&cave) {
            assert_eq!(water.get(p), Some(&FluidState::Falling), "{name}: {p:?}");
        }
        let floor = cave[cave.len() - 1][1];
        let runs_on = water.keys().filter(|p| p[1] <= floor).count() > 1;
        assert!(runs_on, "{name}: it stands on the floor in a pillar");
        rig.put(shaft[0], rig.blocks.stone);
        rig.settle();
        let left = rig.poured();
        assert!(left.is_empty(), "{name}: {left:?} is left");
        assert_eq!(rig.put_back(&name, &shaft, &[]), [], "{name}");
    }
}

/// T12 on real rivers: a dam from bank to bank, built and taken out, leaves the river as
/// it was generated, though nobody pours any water.
#[test]
fn a_dam_across_a_river_leaves_no_mark() {
    let mut rig = Rig::of_seed(SEEDS[0]);
    let mut built = 0;
    for shore in rig.shores(Water::River, 8) {
        let name = format!("a dam from {shore:?}");
        let made = rig.generated();
        let mut dam = Vec::new();
        for k in 0..40 {
            let [x, _, z] = shore.cell(-k, 0);
            let own = made.column(x, z);
            let Some(top) = own.water_top else {
                break;
            };
            dam.extend((own.surface + 1..=top).map(|y| [x, y, z]));
        }
        built += dam.len();
        rig.dig(&name, &[], &dam);
        assert_eq!(rig.put_back(&name, &[], &dam), [], "{name}");
    }
    assert!(built >= 20, "only {built} blocks of dam");
}

impl Rig {
    /// Digs a dozen boxes out or walls them up round `shore`, wherever the dice say: the
    /// water comes to rest, every cell of it is what the rule says, and once it is all put
    /// back the land is the generator's, but for the cells of still water that this gives.
    /// Gives also how many cells of water were walled up.
    fn dig_anywhere(
        &mut self,
        name: &str,
        shore: &Shore,
        dice: &mut Dice,
    ) -> (usize, Vec<(Cell, Option<FluidState>)>) {
        let (mut holes, mut walls) = (BTreeSet::new(), BTreeSet::new());
        for _ in 0..12 {
            let [x, y, z] = shore.cell(dice.below(12) - 4, dice.below(10) - 3);
            let across = dice.below(9) - 4;
            let from = [x + across * shore.side[1], y, z + across * shore.side[0]];
            let size = [(); 3].map(|()| 1 + dice.below(3));
            let of = if dice.below(3) == 0 {
                &mut walls
            } else {
                &mut holes
            };
            for k in 0..size[0] * size[1] * size[2] {
                let [i, j] = [k % size[0], k / size[0] % size[1]];
                of.insert([from[0] + i, from[1] + j, from[2] + k / (size[0] * size[1])]);
            }
        }
        // Only solid ground is dug out, and only open air or water walled up. No tree is
        // touched: its leaves would fall.
        let registry = self.s.blocks_registry.clone().expect("assets");
        let of_a_tree = |p: &Cell| {
            let name = registry.name_of(self.at(*p)).unwrap_or("");
            name.ends_with("_log") || name.ends_with("_leaves")
        };
        let solid = |p: &Cell| self.s.world.is_solid_at(p[0], p[1], p[2], self.blocks);
        let holes = holes.into_iter().filter(|p| solid(p) && !of_a_tree(p));
        let holes: Vec<Cell> = holes.collect();
        let walls: Vec<Cell> = walls.into_iter().filter(|p| !solid(p)).collect();
        let wet = walls.iter().filter(|&&p| self.blocks.is_water(self.at(p)));
        let wet = wet.count();
        self.dig(name, &holes, &walls);
        (wet, self.put_back(name, &holes, &walls))
    }
}

/// Holes and walls anywhere near water, many at once, on flat banks and steep ones.
#[test]
fn digging_anywhere_near_water_leaves_no_mark() {
    let mut dice = Dice(7);
    for (of, seed) in [(Water::River, SEEDS[0]), (Water::Sea, SEEDS[1])] {
        let mut rig = Rig::of_seed(seed);
        let shores = rig.shores_with(1, of, 4);
        assert_eq!(shores.len(), 4, "too few shores");
        let mut walled_up = 0;
        for (shore, time) in shores.iter().flat_map(|s| (0..6).map(move |k| (s, k))) {
            let name = format!("seed {seed}, dig {time} at {shore:?}");
            let (wet, away) = rig.dig_anywhere(&name, shore, &mut dice);
            println!("{name}: {wet} wet, {} stay away", away.len());
            walled_up += wet;
        }
        assert!(
            walled_up >= 10,
            "by the {of:?}: {walled_up} cells of water walled up are too few to tell"
        );
    }
}

/// The same at as many places as there is time for, by hand:
/// `CUBARA_DIG_PLACES=100 cargo test --release -p cubara-server --test fluids hunt_for_a_mark
/// -- --ignored --nocapture`.
#[test]
#[ignore = "a hunt over many places, by hand"]
fn hunt_for_a_mark() {
    let places = std::env::var("CUBARA_DIG_PLACES").map_or(10, |n| n.parse().expect("a number"));
    let mut dice = Dice(places as u64);
    for seed in HUNT {
        let mut rig = Rig::of_seed(seed);
        for of in [Water::River, Water::Lake, Water::Sea] {
            let shores = rig.shores_with(1, of, places);
            println!("seed {seed}: {} places of {of:?}", shores.len());
            for shore in shores {
                let name = format!("seed {seed}, digging at {shore:?} of {of:?}");
                let (_, away) = rig.dig_anywhere(&name, &shore, &mut dice);
                if !away.is_empty() {
                    println!("{name}: still water stays away: {away:?}");
                }
            }
        }
    }
}
