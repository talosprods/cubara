//! Water that runs, on the server (`docs/WATER_FLOW.md` §9, "Running"): what wakes it,
//! where it runs, what the clients are told of it, and that a save loses none of it.

mod land;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use cubara_server::view::ClientView;
use cubara_server::{Action, Effect, Server};
use cubara_sim::{InputFrame, Player, PlayerId, PlayerInputs};
use cubara_voxel::{Angle, BlockId, ChunkCoord, FixedVec3, FluidState, ItemStack, ItemState};
use cubara_world::fluid::{
    dependents, near_a_player, Stratum, FLUID_BUDGET, FLUID_RADIUS_H, FLUID_RADIUS_V, FLUID_TICK,
    PARK_CAP, STANDING_CAP,
};
use cubara_world::places;
use cubara_world::{TerrainBlocks, World, WorldGen};

type Cell = [i32; 3];

/// High over any land the generator can make ([`Rig::over`] holds it to that), where the
/// only water is what a test pours.
const HIGH: i32 = 4_160;

/// A world with the game's own blocks and somebody in it.
struct Rig {
    s: Server,
    who: PlayerId,
    blocks: TerrainBlocks,
}

impl Rig {
    fn new() -> Self {
        Self::over(World::new())
    }

    fn over(world: World) -> Self {
        assert!(HIGH > WorldGen::surface_range().1, "land at {HIGH}");
        let mut s = Server::over(world);
        s.open(std::path::Path::new("cubara-nonexistent-fluids-fixture"));
        let who = s.local.expect("a local client");
        let blocks = s.terrain();
        let mut rig = Rig { s, who, blocks };
        rig.stand(rig.who, [0, HIGH, 0]);
        rig
    }

    /// Puts somebody's feet in the block `at`. Nobody falls: these tests move nobody. What
    /// waited for him there is woken by the next tick.
    fn stand(&mut self, who: PlayerId, at: Cell) {
        self.s.sim.player_mut(who).pos = FixedVec3::from_blocks(at[0], at[1], at[2]);
    }

    /// Somebody else who watches, standing in the block `at`.
    fn join(&mut self, at: Cell) -> PlayerId {
        let pos = FixedVec3::from_blocks(at[0], at[1], at[2]);
        let who = self.s.sim.join(Player::new(pos, Angle::ZERO, Angle::ZERO));
        self.s.open_view(who);
        who
    }

    fn put(&mut self, at: Cell, block: BlockId) {
        self.s.set_block(at, block);
    }

    /// Stone under every block of `y` from `lo` to `hi`, both included.
    fn floor(&mut self, y: i32, lo: [i32; 2], hi: [i32; 2]) {
        for z in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                self.put([x, y - 1, z], self.blocks.stone);
            }
        }
    }

    fn at(&self, [x, y, z]: Cell) -> BlockId {
        self.s.world.block_at(x, y, z, self.blocks)
    }

    fn state(&self, at: Cell) -> Option<FluidState> {
        let registry = self.s.blocks_registry.as_deref().expect("assets");
        registry.fluid_state(self.at(at))
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.s.sim.tick += 1;
            self.s.tick_world();
        }
    }

    /// Lets the water run until none has anything to do near anybody; how long that took.
    fn settle(&mut self) -> u64 {
        for ticks in 0..60_000 {
            if self.s.world.fluids().next_due().is_none() {
                return ticks;
            }
            self.run(1);
        }
        panic!("the water still runs after a quarter of an hour");
    }

    /// Every block of water that is an edit.
    fn poured(&self) -> BTreeMap<Cell, FluidState> {
        let registry = self.s.blocks_registry.as_deref().expect("assets");
        let edits = self.s.world.edits();
        edits
            .filter_map(|(p, block)| Some((p, registry.fluid_state(block)?)))
            .collect()
    }
}

/// What one client's world holds, from what it is told alone.
struct Replica {
    who: PlayerId,
    world: World,
}

impl Replica {
    fn of(rig: &Rig, who: PlayerId) -> Self {
        let world = World::with_seed(rig.s.world.seed());
        Self { who, world }
    }

    fn hear(&mut self, rig: &mut Rig) {
        for told in rig.s.drain_effects_for(self.who) {
            for (p, block) in told.edits() {
                self.world.set_block(p[0], p[1], p[2], block);
            }
        }
    }

    fn assert_is_the_servers(&self, rig: &Rig) {
        let theirs: Vec<_> = self.world.edits().collect();
        let ours: Vec<_> = rig.s.world.edits().collect();
        assert!(
            theirs == ours,
            "{:?} has {} edits, the server {}",
            self.who,
            theirs.len(),
            ours.len()
        );
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cubara-fluids-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    dir
}

/// What the player sees: water poured on a floor runs seven blocks to every side, one
/// block every quarter of a second, and is gone again some time after its source is. Two
/// who watch see the same.
#[test]
fn water_poured_on_a_floor_spreads_and_drains() {
    let mut rig = Rig::new();
    rig.floor(HIGH, [-9, -9], [9, 9]);
    let other = rig.join([-30, HIGH, 30]);
    let mut clients = [Replica::of(&rig, rig.who), Replica::of(&rig, other)];

    rig.put([0, HIGH, 0], rig.blocks.water);
    rig.run(FLUID_TICK - 1);
    assert_eq!(rig.poured().len(), 1, "nothing runs before its time");
    for ring in 1..=7usize {
        rig.run(if ring == 1 { 1 } else { FLUID_TICK });
        assert_eq!(rig.poured().len(), 1 + 2 * ring * (ring + 1), "ring {ring}");
        assert_eq!(
            rig.state([ring as i32, HIGH, 0]),
            Some(FluidState::Flowing(ring as u8))
        );
    }
    rig.settle();
    assert_eq!(rig.poured().len(), 113);
    for client in &mut clients {
        client.hear(&mut rig);
        client.assert_is_the_servers(&rig);
        assert!(client.world.fluids().is_empty(), "a client runs no water");
    }

    rig.put([0, HIGH, 0], BlockId::AIR);
    let took = rig.settle();
    assert!(rig.poured().is_empty(), "{:?} is left", rig.poured());
    println!("gone in {took} ticks");
    for client in &mut clients {
        client.hear(&mut rig);
        client.assert_is_the_servers(&rig);
    }
}

/// Flat dry land with no pit in it, the nearest to the origin: where water that falls on it
/// comes to rest near by. On a slope it runs on from step to step, out of where it runs.
fn flat_land(world: &World) -> [i32; 2] {
    let gen = WorldGen::with_maps(world.seed(), Arc::clone(world.maps()));
    let round = |far: i32, step: i32| {
        let row = move || (-far..=far).step_by(step as usize);
        row().flat_map(move |dx| row().map(move |dz| (dx, dz)))
    };
    let is_whole = |x: i32, z: i32| {
        let column = gen.column(x, z);
        column.water_top.is_none() && column.top == column.surface
    };
    let (x, z) = places::rings(64, 400)
        .filter(|&(x, z)| places::is_inland(&gen, x, z, 6))
        .filter(|&(x, z)| round(64, 64).all(|(dx, dz)| places::relief(&gen, x + dx, z + dz) <= 4))
        .find(|&(x, z)| round(32, 4).all(|(dx, dz)| is_whole(x + dx, z + dz)))
        .expect("flat land");
    [x, z]
}

/// T21: water that has drained leaves nothing behind. Every block is the generator's
/// again, and a save and a load forget that there ever was any.
#[test]
fn a_drained_flood_is_the_generated_world_again() {
    let mut rig = Rig::new();
    // Off a small ledge, so that it falls to the land below.
    let [x, z] = flat_land(&rig.s.world);
    let ledge = rig.s.world.column(x, z).top + 24;
    let source = [x + 1, ledge, z + 1];
    rig.stand(rig.who, [x, ledge, z]);
    rig.floor(ledge, [x, z], [x + 2, z + 2]);
    let before = rig.s.world.edit_count();
    rig.put(source, rig.blocks.water);
    rig.run(40 * FLUID_TICK);
    let most = rig.poured().len();
    println!("round [{x}, {z}]: {most} blocks ran");
    assert!(most > 100, "only {most} blocks ran");
    rig.put(source, BlockId::AIR);
    rig.settle();
    assert!(rig.s.world.fluids().is_empty(), "some of it waits");
    let untouched = World::with_seed(rig.s.world.seed());
    let floor = |p: Cell| p[1] == ledge - 1;
    for (p, block) in rig.s.world.edits().filter(|&(p, _)| !floor(p)) {
        let made = untouched.block_at(p[0], p[1], p[2], rig.blocks);
        assert_eq!(block, made, "{p:?} is not as it was");
    }
    let kept = rig.s.world.edit_count();
    assert!(kept > before + 100, "{kept}: a drained block stays an edit");

    let dir = scratch("drained");
    rig.s.save_to(&dir).expect("saved");
    let mut back = Server::new();
    assert!(back.open(&dir), "it loads");
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(
        back.world.edit_count(),
        before,
        "the floor and nothing else"
    );
}

/// A pour whose water runs over the edge of where water runs at all, so that some of it
/// waits for somebody to come, some stands and some still moves.
fn half_way() -> Rig {
    let mut rig = Rig::new();
    let edge = 16 * FLUID_RADIUS_H;
    rig.floor(HIGH, [edge - 4, -9], [edge + 24, 9]);
    rig.put([edge + 12, HIGH, 0], rig.blocks.water);
    // On the last column where it runs: what stands beside it waits as well.
    rig.put([edge + 15, HIGH, 2], rig.blocks.water);
    rig.run(5 * FLUID_TICK + 7);
    rig
}

/// T19: a flow saved half way runs on after the load as it would have without: the same
/// world on every tick, also when he comes nearer and what waited goes on.
#[test]
fn a_flow_saved_mid_way_is_the_same_tick_for_tick() {
    let mut rig = half_way();
    let waiting: Vec<_> = rig.s.world.fluids().waiting().collect();
    for stratum in [Stratum::Moving, Stratum::Standing] {
        let parked = |w: &&cubara_world::fluid::Waiting| w.due.is_none() && w.stratum == stratum;
        assert!(
            waiting.iter().find(parked).is_some(),
            "no {stratum:?} waits: {waiting:?}"
        );
    }
    assert!(
        waiting.iter().any(|w| w.due.is_some()),
        "nothing runs: {waiting:?}"
    );

    let dir = scratch("half-way");
    rig.s.save_to(&dir).expect("saved");
    let mut s = Server::new();
    assert!(s.open(&dir), "it loads");
    std::fs::remove_dir_all(&dir).ok();
    let mut back = Rig { s, ..Rig::new() };
    let mut moved = 0;
    for tick in 0..900 {
        if tick % 300 == 0 {
            assert_eq!(rig.s.hash(), back.s.hash(), "tick {tick}");
        }
        assert_eq!(rig.s.world.fluids(), back.s.world.fluids(), "tick {tick}");
        assert!(rig.s.world.edits().eq(back.s.world.edits()), "tick {tick}");
        if tick == 300 {
            for rig in [&mut rig, &mut back] {
                rig.stand(rig.who, [40, HIGH, 0]);
            }
        }
        for rig in [&mut rig, &mut back] {
            rig.run(1);
        }
        moved += rig.s.fluid_tick().changed;
    }
    assert!(moved > 50, "only {moved} blocks changed after the save");
    assert!(rig.s.world.fluids().is_empty(), "it has settled");
}

/// Whether everything that reads the block `p` is asked, a step after now.
fn asks_round(rig: &Rig, p: Cell) -> bool {
    let due = Some(rig.s.sim.tick + FLUID_TICK);
    let waiting: BTreeSet<(Stratum, Cell)> = rig
        .s
        .world
        .fluids()
        .waiting()
        .filter(|w| w.due == due)
        .map(|w| (w.stratum, w.at))
        .collect();
    let mut all = Vec::new();
    dependents(p, true, |q| all.push((Stratum::Moving, q)), |_| {});
    dependents(p, true, |_| {}, |q| all.push((Stratum::Standing, q)));
    all.iter().all(|asked| waiting.contains(asked))
}

/// T20: whoever changes a block has the water round it asked: a hand that breaks or
/// places, a leaf that falls, a sapling that loses its ground, a command.
#[test]
fn every_edit_path_schedules_the_reach() {
    let mut rig = Rig::new();
    let registry = rig.s.blocks_registry.clone().expect("assets");
    let block = |name: &str| {
        registry
            .id_of(name)
            .unwrap_or_else(|| panic!("no block {name}"))
    };
    rig.floor(HIGH, [-9, -9], [9, 9]);
    rig.put([-3, HIGH, 0], rig.blocks.water);
    rig.settle();
    let quiet = |rig: &mut Rig, what: &str, p: Cell, edit: &mut dyn FnMut(&mut Rig)| {
        rig.settle();
        assert!(!asks_round(rig, p), "{what}: it is asked already");
        edit(rig);
        assert!(
            asks_round(rig, p),
            "{what}: not all that reads {p:?} is asked"
        );
    };

    quiet(&mut rig, "a break", [3, HIGH - 1, 0], &mut |rig| {
        rig.s.break_at([3, HIGH - 1, 0]);
    });
    // He looks straight down at the floor and places what he holds on it.
    let who = rig.who;
    quiet(&mut rig, "a placement", [1, HIGH, 0], &mut |rig| {
        let items = rig.s.items.as_ref().expect("assets");
        let stone = items.id_of("cubara:stone").expect("stone is an item");
        let stack = ItemStack::new(stone, 1, ItemState::None, items.max_stack(stone));
        let player = rig.s.sim.player_mut(who);
        *player = Player::new(
            FixedVec3::from_f32([1.5, HIGH as f32 + 3.0, 0.5]),
            Angle::ZERO,
            Angle::from_radians(-1.55),
        );
        player.inventory.set_slot(0, stack.ok());
        rig.s.apply_as(who, Action::Place);
        assert_eq!(rig.at([1, HIGH, 0]), rig.blocks.stone, "he placed it");
    });
    // A leaf with no trunk goes when its moment comes.
    let leaf = [0, HIGH + 1, 3];
    rig.put([0, HIGH, 3], block("cubara:stone"));
    let log = [0, HIGH + 2, 3];
    rig.put(log, block("cubara:oak_log"));
    rig.put(leaf, block("cubara:oak_leaves"));
    rig.settle();
    rig.s.break_at(log);
    let (moment, _) = rig
        .s
        .world
        .due()
        .get(leaf)
        .expect("the leaf is due to fall");
    rig.settle();
    assert!(moment > rig.s.sim.tick, "it still hangs");
    rig.s.sim.tick = moment - 1;
    quiet(&mut rig, "a fall", leaf, &mut |rig| {
        // Its own tick's clock is the one that counts.
        rig.run(1);
        assert_eq!(rig.at(leaf), BlockId::AIR, "it fell");
    });
    // A sapling whose ground is dug away comes off.
    let sapling = [2, HIGH + 1, 2];
    rig.put([2, HIGH, 2], block("cubara:grass"));
    rig.put(sapling, block("cubara:oak_sapling"));
    quiet(&mut rig, "a sapling", sapling, &mut |rig| {
        rig.s.break_at([2, HIGH, 2]);
        assert_eq!(rig.at(sapling), BlockId::AIR, "it came off");
    });
}

/// An edit matters as far off as water looks for a drop: a hole dug on dry ground, up to five
/// blocks from a stream that runs the other way, turns it.
#[test]
fn a_hole_dug_on_dry_ground_turns_a_stream() {
    let mut rig = Rig::new();
    rig.floor(HIGH, [-10, -10], [10, 10]);
    // Every hole has a bottom, or the water would fall to the land far below.
    rig.floor(HIGH - 1, [-5, 0], [5, 0]);
    let hole = |x: i32| [x, HIGH - 1, 0];
    let [west, east] = [-1, 1].map(|x| [x, HIGH, 0]);
    rig.put(hole(5), BlockId::AIR);
    rig.put([0, HIGH, 0], rig.blocks.water);
    for far in 1..=5 {
        rig.settle();
        assert_eq!(rig.at(west), BlockId::AIR, "it runs east");
        rig.put(hole(-far), BlockId::AIR);
        rig.settle();
        assert_ne!(rig.at(west), BlockId::AIR, "a hole {far} blocks off");
        let dry = rig.at(east) == BlockId::AIR;
        assert_eq!(dry, far < 5, "to both when they are as near: {far}");
        rig.put(hole(-far), rig.blocks.stone);
    }
}

/// Digging where no water is asks nothing and works nothing out: in dry land, high in
/// the air, and in the rock far from any.
#[test]
fn an_edit_far_from_water_asks_nothing() {
    let mut rig = Rig::new();
    let dry = |x: i32| {
        let near = (-6..=6).flat_map(|dx| (-6..=6).map(move |dz| [x + dx, dz]));
        let mut columns = near.map(|[x, z]| rig.s.world.column(x, z));
        columns.all(|c| c.water_top.is_none())
    };
    let x = (0..4000).step_by(16).find(|&x| dry(x)).expect("dry land");
    let ground = rig.s.world.column(x, 0).surface;
    for y in [HIGH + 50, ground, ground - 1, ground - 20, -60] {
        rig.put([x, y, 0], BlockId::AIR);
        rig.put([x, y, 0], rig.blocks.stone);
        assert!(rig.s.world.fluids().is_empty(), "at height {y}");
    }
    // A flood poured there wakes it as anywhere.
    rig.put([x, HIGH + 50, 3], rig.blocks.water);
    assert!(!rig.s.world.fluids().is_empty());
    rig.settle_or_park();
    let beside = [x, HIGH + 50, 0];
    rig.put(beside, rig.blocks.stone);
    assert!(asks_round(&rig, beside), "poured water is near");
}

impl Rig {
    /// Lets time pass until nothing is due, or a while.
    fn settle_or_park(&mut self) {
        for _ in 0..600 {
            self.run(1);
        }
    }
}

/// T22: water that falls out of where water runs stops there and costs nothing, and goes
/// on when he comes nearer, to the ground: a floor, for on a slope it would run on.
#[test]
fn a_column_falling_out_of_the_region_parks_and_resumes() {
    let mut rig = Rig::new();
    let top = HIGH + 480;
    let (x, z) = (0, 0);
    rig.floor(HIGH, [-9, -9], [9, 9]);
    rig.stand(rig.who, [x, top, z]);
    rig.put([x, top, z], rig.blocks.water);
    let lowest = |rig: &Rig| rig.poured().keys().map(|p| p[1]).min().expect("water");
    let mut feet = top;
    let mut stops = Vec::new();
    loop {
        rig.settle();
        let is = lowest(&rig);
        if rig.s.world.fluids().is_empty() {
            break;
        }
        // The last chunk that is awake, and not a block further.
        let last = (feet.div_euclid(16) - FLUID_RADIUS_V) * 16;
        assert_eq!(is, last, "he stands at {feet}");
        stops.push(is);
        rig.run(300);
        assert_eq!(
            rig.s.fluid_tick().asked_moving,
            0,
            "water that waits is not asked"
        );
        assert_eq!(lowest(&rig), is);
        feet = is;
        rig.stand(rig.who, [x, feet, z]);
        rig.run(1);
    }
    assert!(stops.len() >= 2, "it stopped at {stops:?} only");
    // To the ground, and seven blocks over it to every side.
    assert_eq!(lowest(&rig), HIGH);
    for y in HIGH..top {
        assert_eq!(rig.state([x, y, z]), Some(FluidState::Falling), "at {y}");
    }
    assert_eq!(rig.state([7, HIGH, z]), Some(FluidState::Flowing(7)));
}

/// T39: water at rest is at rest: a fall, its pool and a sheet, looked at for ten seconds.
/// Nobody is told of anything, no column's top moves, and nothing is asked.
#[test]
fn a_settled_flow_moves_no_column_top() {
    let mut rig = Rig::new();
    rig.floor(HIGH, [-4, -4], [4, 4]);
    rig.floor(HIGH - 12, [-14, -14], [14, 14]);
    rig.put([0, HIGH, 0], rig.blocks.water);
    rig.settle();
    let water = rig.poured();
    let falls = water
        .values()
        .filter(|s| **s == FluidState::Falling)
        .count();
    assert!(
        falls >= 12 && water.len() > 200,
        "{falls} falling of {}",
        water.len()
    );
    rig.s.drain_effects_for(rig.who);
    for _ in 0..600 {
        rig.run(1);
        assert_eq!(rig.s.fluid_tick(), Default::default());
    }
    let told = rig.s.drain_effects_for(rig.who);
    let edits: usize = told.iter().map(|e| e.edits().count()).sum();
    assert_eq!(edits, 0, "somebody was told of water at rest");
    assert!(water == rig.poured());
}

/// T41, his half: somebody who saw a pool, was away while it drained and comes back sees
/// it gone.
#[test]
fn a_client_out_of_view_while_a_flood_drained_sees_it_gone() {
    let mut rig = Rig::new();
    rig.floor(HIGH, [-9, -9], [9, 9]);
    let other = rig.join([20, HIGH, 0]);
    let mut client = Replica::of(&rig, other);
    rig.put([0, HIGH, 0], rig.blocks.water);
    rig.settle();
    client.hear(&mut rig);
    client.assert_is_the_servers(&rig);

    rig.stand(other, [20 + 16 * 200, HIGH, 0]);
    rig.run(1);
    rig.put([0, HIGH, 0], BlockId::AIR);
    rig.settle();
    client.hear(&mut rig);
    let still = client.world.block_at(3, HIGH, 0, rig.blocks);
    assert!(rig.blocks.is_water(still), "he was told of it far away");

    rig.stand(other, [20, HIGH, 0]);
    rig.run(1);
    client.hear(&mut rig);
    client.assert_is_the_servers(&rig);
    assert_eq!(client.world.block_at(3, HIGH, 0, rig.blocks), BlockId::AIR);
}

/// T43: wherever water runs round somebody, he is told of it.
#[test]
fn no_water_moves_where_a_near_client_is_not_told() {
    let him = ChunkCoord::new(-3, 7, 12);
    let mut view = ClientView::default();
    view.recentre(him);
    let mut awake = 0;
    for dx in -20..=20 {
        for dy in -20..=20 {
            for dz in -20..=20 {
                let chunk = ChunkCoord::new(him.x + dx, him.y + dy, him.z + dz);
                if near_a_player(&[him], chunk).is_some() {
                    awake += 1;
                    assert!(view.contains(chunk), "{chunk:?} is awake and not seen");
                }
            }
        }
    }
    let across = (2 * FLUID_RADIUS_H + 1) * (2 * FLUID_RADIUS_H + 1);
    assert_eq!(awake, across * (2 * FLUID_RADIUS_V + 1));
}

/// A flood beside a walking player: no tick asks more than its budget, a chunk is worked out
/// a few times at most, and he walks as he would with no water there.
#[test]
fn a_flood_beside_a_walking_player_keeps_to_its_budget() {
    let walk = |flood: bool| {
        let mut rig = Rig::new();
        rig.floor(HIGH, [-40, -12], [40, 12]);
        // His path lies apart: what runs off the floor falls beside it.
        rig.floor(HIGH, [-40, 16], [40, 18]);
        // Looking along it, to the east.
        let start = FixedVec3::from_blocks(-38, HIGH + 2, 17);
        *rig.s.sim.player_mut(rig.who) = Player::new(start, Angle::QUARTER_TURN, Angle::ZERO);
        for k in 0..if flood { 27 * 3 } else { 0 } {
            rig.put([k % 27 * 3 - 39, HIGH, k / 27 * 8 - 8], rig.blocks.water);
        }
        let ahead = InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        };
        let (mut steps, mut most, mut built, mut changed) = (Vec::new(), 0, 0, 0);
        for _ in 0..600 {
            rig.s.tick_sim_all(&PlayerInputs::one(rig.who, ahead));
            rig.s.tick_world();
            let did = rig.s.fluid_tick();
            assert!(did.asked_moving <= FLUID_BUDGET && did.asked_standing <= STANDING_CAP);
            most = most.max(did.asked_moving);
            built += did.built;
            changed += did.changed;
            steps.push(rig.s.sim.player(rig.who).pos);
        }
        println!("flood {flood}: {most} asked at most, {built} chunks, {changed} changes");
        (steps, most, built, changed)
    };
    let (dry, ..) = walk(false);
    let (wet, most, built, changed) = walk(true);
    let [from, to] = [dry[0], dry[599]].map(|p| [p.x, p.z].map(|v| v.floor_block()));
    assert!(to[0] > from[0] + 20, "he walked from {from:?} to {to:?}");
    assert!(dry == wet, "the flood moved him");
    assert_eq!(most, FLUID_BUDGET, "too small a flood to tell");
    assert!(
        changed > 2_000 && built < 600,
        "{changed} changes, {built} chunks"
    );
}

/// A server with nobody on it moves no water, and loses none of what was to move, though it
/// is more than is woken in a tick: the first who comes sets all of it going.
#[test]
fn water_waits_for_somebody() {
    let pour = |rig: &mut Rig| {
        rig.floor(HIGH, [-32, -32], [32, 32]);
        for k in 0..36 {
            let [x, z] = [k % 6 * 10 - 25, k / 6 * 10 - 25];
            rig.put([x, HIGH, z], rig.blocks.water);
        }
    };
    let mut rig = Rig::new();
    pour(&mut rig);
    rig.s.go_headless();
    rig.run(200);
    assert_eq!(rig.poured().len(), 36);
    let fluids = rig.s.world.fluids();
    assert!(fluids.next_due().is_none(), "all of it waits");
    assert!(fluids.waiting().count() > PARK_CAP, "too little to tell");

    let edits = |told: Vec<Effect>| told.iter().map(|e| e.edits().count()).sum::<usize>();
    let other = rig.join([5, HIGH, 5]);
    rig.s.drain_effects_for(other);
    rig.run(1);
    rig.settle();
    let mut watched = Rig::new();
    pour(&mut watched);
    watched.settle();
    let water = rig.poured();
    assert!(
        water == watched.poured(),
        "not what somebody would have seen"
    );
    assert!(water.len() > 2_000, "{} blocks", water.len());
    assert!(edits(rig.s.drain_effects_for(other)) >= water.len() - 36);
}
