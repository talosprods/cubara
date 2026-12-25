//! `--bench edits`, its other lines: what running water costs a tick
//! (`docs/WATER_FLOW.md` §8, T25).
//!
//! No GPU and no window, as in [`tick_cost`](crate::tick_cost): a [`Server`] is
//! ticked, and a second world is written from what one client is told, a mesh job's
//! snapshot held, as the game's own client writes it. On the game's land, at the gate's
//! places ([`eyes`]):
//!
//! - **a flood**: a hundred springs on the pass, beside which somebody walks. It keeps
//!   the budget full, so its ticks are the dearest there are;
//! - **a river's bank**, the one nearest the valley's floor: a block of it dug every
//!   quarter second, each of which lets water in: what a player at play does;
//! - **dry ground**, from the peak on: the same digging where no water is, for what it
//!   costs to find that out.
//!
//! And what the codes of a chunk cost to work out, which is what a tick pays for each one
//! that is not kept.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cubara_server::{FluidTick, Server};
use cubara_voxel::{BlockId, ChunkCoord, FixedVec3};
use cubara_world::eyes::{self, Landscape, Spot};
use cubara_world::fluid::FLUID_TICK;
use cubara_world::{World, WorldGen, SEA_LEVEL};

/// Rounds a run is measured; the one that took least is reported, as in
/// [`tick_cost`](crate::tick_cost).
const ROUNDS: usize = 3;

type Cell = [i32; 3];

/// One run's measurement.
#[derive(Clone, Debug, Default)]
struct FluidCost {
    name: &'static str,
    /// Every call of `Server::tick_world`.
    ticks: Vec<Duration>,
    /// Every call of `Server::set_block`.
    edits: Vec<Duration>,
    /// Writing a tick's news into the client's world.
    told: Vec<Duration>,
    /// The most of everything one tick of the water did.
    most: FluidTick,
    built: usize,
    changed: usize,
}

/// The mean, the 99th of a hundred and the longest, in milliseconds.
fn spread(times: &[Duration]) -> String {
    let mut ms: Vec<f64> = times.iter().map(|t| t.as_secs_f64() * 1e3).collect();
    ms.sort_by(f64::total_cmp);
    let Some(&longest) = ms.last() else {
        return "none".to_string();
    };
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    let p99 = ms[(ms.len() * 99 / 100).min(ms.len() - 1)];
    format!("{mean:.3} ms, p99 {p99:.3}, longest {longest:.3}")
}

impl FluidCost {
    fn line(&self) -> String {
        format!(
            "FLUIDS: {}: a tick {} | an edit {} | a client's share {} | at most {} moving and {} \
             standing cells asked and {} chunks worked out a tick, {} kept | {} blocks changed and \
             {} chunks worked out in {} ticks",
            self.name,
            spread(&self.ticks),
            spread(&self.edits),
            spread(&self.told),
            self.most.asked_moving,
            self.most.asked_standing,
            self.most.built,
            self.most.kept,
            self.changed,
            self.built,
            self.ticks.len(),
        )
    }

    fn took(&self) -> Duration {
        self.ticks.iter().sum()
    }
}

/// What is done in a run: blocks written before it, one more every step of the water,
/// and where somebody walks, a tenth of a block a tick.
struct Script {
    name: &'static str,
    /// The land it is done to, untouched.
    land: Arc<World>,
    first: Vec<(Cell, BlockId)>,
    then: Vec<(Cell, BlockId)>,
    walks_from: Cell,
}

/// A server that found no save.
fn a_server() -> Server {
    let mut server = Server::new();
    server.open(std::path::Path::new(
        "cubara-nonexistent-fluid-cost-fixture",
    ));
    server
}

/// `land` as nobody has touched it, over the same maps: those are worked out once, and not
/// for every run.
fn untouched(land: &World) -> Arc<World> {
    let maps = Arc::clone(land.maps());
    Arc::new(World::with_maps(land.seed(), maps))
}

fn run(script: &Script, ticks: usize) -> FluidCost {
    let mut server = a_server();
    server.world = untouched(&script.land);
    let who = server.local.expect("a local client");
    let mut client = untouched(&script.land);
    let mut cost = FluidCost {
        name: script.name,
        ..FluidCost::default()
    };
    let [x, y, z] = script.walks_from;
    // Whoever is there sees the land, so the maps have it already.
    for (dx, dz) in (0..40 * 40).map(|k| (k % 40 - 16, k / 40 - 20)) {
        std::hint::black_box(client.column(x + 16 * dx, z + 16 * dz));
    }
    let feet = FixedVec3::from_blocks(x, y, z);
    server.sim.player_mut(who).pos = feet;
    server.refresh_views();
    server.drain_effects_for(who);
    for &(p, block) in &script.first {
        server.set_block(p, block);
    }
    let mut then = script.then.iter();
    for tick in 0..ticks {
        if (tick as u64).is_multiple_of(FLUID_TICK) {
            if let Some(&(p, block)) = then.next() {
                let started = Instant::now();
                server.set_block(p, block);
                cost.edits.push(started.elapsed());
            }
        }
        let walked = FixedVec3::from_f32([tick as f32 / 10.0, 0.0, 0.0]);
        server.sim.player_mut(who).pos = feet + walked;
        server.sim.tick += 1;
        let started = Instant::now();
        server.tick_world();
        cost.ticks.push(started.elapsed());
        let did = server.fluid_tick();
        cost.most.asked_moving = cost.most.asked_moving.max(did.asked_moving);
        cost.most.asked_standing = cost.most.asked_standing.max(did.asked_standing);
        cost.most.built = cost.most.built.max(did.built);
        cost.most.kept = cost.most.kept.max(did.kept);
        cost.built += did.built;
        cost.changed += did.changed;

        let news = server.drain_effects_for(who);
        let held = client.snapshot();
        let started = Instant::now();
        for (p, block) in news.iter().flat_map(|e| e.edits()) {
            Arc::make_mut(&mut client).set_block(p[0], p[1], p[2], block);
        }
        cost.told.push(started.elapsed());
        drop(held);
    }
    cost
}

/// A column of the river nearest to `from`, on a lattice of sixteen blocks outward.
fn river_near(gen: &WorldGen, from: Spot) -> (i32, i32) {
    let ring = |r: i32| (-r..=r).flat_map(move |k| [[k, -r], [k, r], [-r, k], [r, k]]);
    let lattice = (0..500).flat_map(ring);
    lattice
        .map(|[i, j]| (from.x + 16 * i, from.z + 16 * j))
        .find(|&(x, z)| of_a_river(gen, x, z).is_some())
        .expect("a river")
}

/// The top of the water in the column, where that stands over the sea.
fn of_a_river(gen: &WorldGen, x: i32, z: i32) -> Option<i32> {
    gen.column(x, z).water_top.filter(|&top| top > SEA_LEVEL)
}

/// The three runs over the land of the game's own seed, at the places `find` names: a pass
/// for the flood, a valley with a river near it, and a peak where it is dry.
fn scripts(find: impl FnOnce(&WorldGen) -> Landscape) -> Vec<Script> {
    let server = a_server();
    let blocks = server.terrain();
    let gen = WorldGen::with_maps(server.world.seed(), Arc::clone(server.world.maps()));
    let top = |x: i32, z: i32| gen.column(x, z).surface;

    let land = find(&gen);

    let Spot { x, z, .. } = land.pass;
    let springs = (0..100).map(|k| [x + k % 10 * 4 - 20, z + k / 10 * 4 - 20]);
    let flood = Script {
        name: "a flood",
        land: Arc::clone(&server.world),
        first: springs
            .map(|[x, z]| ([x, top(x, z) + 1, z], blocks.water))
            .collect(),
        then: Vec::new(),
        walks_from: [x - 30, top(x - 30, z) + 1, z],
    };

    // The blocks of ground beside a river and level with its top.
    let (rx, rz) = river_near(&gen, land.valley);
    let mut bank = BTreeSet::new();
    for (x, z) in (0..128 * 128).map(|k| (rx + k % 128 - 64, rz + k / 128 - 64)) {
        let Some(t) = of_a_river(&gen, x, z) else {
            continue;
        };
        for [bx, bz] in [[x + 1, z], [x - 1, z], [x, z + 1], [x, z - 1]] {
            let beside = gen.column(bx, bz);
            if beside.water_top.is_none() && beside.surface >= t {
                bank.insert([bx, t, bz]);
            }
        }
    }
    let dug = |cells: Vec<Cell>| cells.into_iter().map(|p| (p, BlockId::AIR)).collect();
    let river = Script {
        name: "a river's bank",
        land: Arc::clone(&server.world),
        first: Vec::new(),
        // One in seven, so that what runs into one hole is not in the next yet.
        then: dug(bank.into_iter().step_by(7).collect()),
        walks_from: [rx - 30, top(rx, rz) + 3, rz],
    };

    let Spot { x, z, .. } = land.peak;
    let dry = Script {
        name: "dry ground",
        land: Arc::clone(&server.world),
        first: Vec::new(),
        then: dug((0..200).map(|k| [x + k, top(x + k, z), z]).collect()),
        walks_from: [x, top(x, z) + 1, z],
    };
    vec![flood, river, dry]
}

/// What the codes of the 7 x 7 x 7 chunks round each run's walker cost, one by one.
fn codes(scripts: &[Script]) -> String {
    let blocks = a_server().terrain();
    let mut took = Vec::new();
    for script in scripts {
        let [x, y, z] = script.walks_from;
        let home = ChunkCoord::from_block(x, y, z);
        for k in 0..7 * 7 * 7 {
            let [dx, dy, dz] = [k % 7 - 3, k / 7 % 7 - 3, k / 49 - 3];
            let chunk = ChunkCoord::new(home.x + dx, home.y + dy, home.z + dz);
            let started = Instant::now();
            std::hint::black_box(script.land.fluid_cells(chunk, blocks));
            took.push(started.elapsed());
        }
    }
    format!("FLUIDS: the codes of a chunk: {}", spread(&took))
}

/// The line of every run, `ticks` ticks each, and that of a chunk's codes.
pub fn measure(ticks: usize) -> Vec<String> {
    let scripts = scripts(eyes::resolve);
    let best = |script: &Script| {
        let rounds = (0..ROUNDS).map(|_| run(script, ticks));
        rounds.min_by_key(FluidCost::took).expect("a round").line()
    };
    let mut lines: Vec<String> = scripts.iter().map(best).collect();
    lines.push(codes(&scripts));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Places within half a kilometre of the origin. The gate's own are looked for over 32
    /// kilometres, and a test need not wait for the maps of all that.
    fn close_by(gen: &WorldGen) -> Landscape {
        let lattice = (0..33 * 33).map(|k| [(k % 33 - 16) * 32, (k / 33 - 16) * 32]);
        let spots = lattice.map(|[x, z]| {
            let surface = gen.column(x, z).surface;
            Spot { x, z, surface }
        });
        let spots: Vec<Spot> = spots.collect();
        let highest = spots.iter().max_by_key(|s| s.surface).expect("land");
        let lowest = spots.iter().min_by_key(|s| s.surface).expect("land");
        Landscape {
            peak: *highest,
            second_peak: *highest,
            valley: *lowest,
            pass: spots[spots.len() / 2],
            flight_y: 0,
        }
    }

    /// The runs measure what they say: the flood fills the budget and changes blocks, the
    /// river's bank lets water in, and on dry ground nothing is asked.
    #[test]
    fn each_run_does_what_it_is_named_for() {
        let runs: Result<[Script; 3], _> = scripts(close_by).try_into();
        let [flood, river, dry] = runs.ok().expect("three");
        let flood = run(&flood, 60);
        assert_eq!(flood.most.asked_moving, cubara_world::fluid::FLUID_BUDGET);
        assert!(
            flood.changed > 100,
            "no more than its springs: {}",
            flood.line()
        );
        assert_eq!(flood.ticks.len(), 60);
        let river = run(&river, 60);
        assert!(
            river.changed >= 2 && river.edits.len() == 4,
            "{}",
            river.line()
        );
        let dry = run(&dry, 60);
        assert_eq!((dry.most, dry.changed), (FluidTick::default(), 0));
        assert_eq!(dry.edits.len(), 4);
    }

    #[test]
    fn the_line_names_the_mean_the_99th_and_the_longest() {
        let ms = |v: u64| Duration::from_millis(v);
        let cost = FluidCost {
            name: "a test",
            ticks: (1..=100).map(ms).collect(),
            ..FluidCost::default()
        };
        let line = cost.line();
        assert!(
            line.contains("a tick 50.500 ms, p99 100.000, longest 100.000"),
            "{line}"
        );
        assert!(
            line.contains("an edit none") && line.contains("in 100 ticks"),
            "{line}"
        );
    }
}
