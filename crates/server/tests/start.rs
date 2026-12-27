//! **Where a new player of a world with lands begins** (`cubara_world::start`,
//! `docs/BIOMES.md` §12): the hard conditions over many worlds, the first look, who
//! keeps their own, and a server and a client that agree.
//!
//! The conditions are written out here again, not asked of the search.

use std::path::Path;
use std::sync::Arc;

use cubara_server::headless::{Config, Session};
use cubara_server::Server;
use cubara_voxel::{Angle, BiomeRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::climate::climate;
use cubara_world::wood::Wood;
use cubara_world::{World, SEA_LEVEL};

fn assets() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// A server over a new world of `seed` with the lands and their trees, and the names of
/// the lands.
fn server(seed: u64) -> (Server, BiomeRegistry) {
    let blocks = cubara_server::assets::load_block_registry();
    let trees = cubara_server::assets::load_structure_registry();
    let lands = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).expect("biomes");
    let surfaces = Surfaces::load(&assets(), &blocks).expect("surfaces");
    let wood = Wood::of_the_lands(&blocks, &lands, &trees.in_a_wood()).expect("the lands' trees");
    let world = World::with_seed(seed)
        .with_biomes(Arc::new(surfaces))
        .with_wood(wood);
    let mut s = Server::over(world);
    s.open(Path::new("cubara-nonexistent-start-test"));
    (s, lands)
}

fn column(s: &Server) -> [i32; 3] {
    let who = s.local.expect("a local player");
    s.sim.get(who).expect("the player").pos.floor_block()
}

/// Water at the second step only: allowed, and counted.
const FARTHER: &str = "water within two minutes only";

/// What is wrong with the start of `seed`, or nothing.
fn faults(seed: u64) -> Vec<&'static str> {
    let (s, lands) = server(seed);
    // What the search cost: within its budget, but for the batch it ends in.
    let mut spent = cubara_world::start::Spent::default();
    let terrain = s.terrain.expect("assets are loaded");
    cubara_world::start::find_spending(&s.world.untouched(), &lands, terrain, &mut spent);
    println!(
        "seed {seed}: {} regions, {} asked",
        spent.regions(),
        spent.asked
    );
    let [x, feet, z] = column(&s);
    let (world, gen) = (&s.world, s.world.worldgen());
    let here = world.column(x, z);
    let surface = here.surface;
    let c = climate(world.maps(), x, z);
    let t = c.t_at(surface);
    let land = lands.all()[usize::from(gen.biome_at(x, z).expect("a land").0)]
        .name
        .clone();
    let ground = gen.surfaces().expect("lands").get(gen.surface_at(x, z));
    let level = [(4, 2), (8, 4), (24, 10)].iter().all(|&(off, most)| {
        [
            [off, 0],
            [-off, 0],
            [0, off],
            [0, -off],
            [off, off],
            [-off, off],
            [off, -off],
            [-off, -off],
        ]
        .iter()
        .all(|[dx, dz]| (world.column(x + dx, z + dz).surface - surface).abs() <= most)
    });
    // Nothing in the face: the ground the player looks over is no higher than their feet.
    let who = s.local.expect("a local player");
    let player = s.sim.get(who).expect("the player");
    let look = player.look_dir_f32();
    let flat = (look.x * look.x + look.z * look.z).sqrt();
    let [dx, dz] = [look.x, look.z].map(|v| (v / flat * 256.0).round() as i32);
    let step_ahead =
        (1..=20).any(|d| world.column(x + dx * d / 256, z + dz * d / 256).surface > surface);
    let tipped = look.y > -0.04 || look.y < -0.13;
    // How far the nearest water is, ring after ring of columns eight apart.
    let wet = |i: i32, j: i32| world.column(x + i * 8, z + j * 8).water_top.is_some();
    let water = (0..=65)
        .find(|&r| (-r..=r).any(|d| wet(d, -r) || wet(d, r) || wet(-r, d) || wet(r, d)))
        .map(|r| r * 8);
    if water.is_none_or(|d| d > 260) {
        println!("seed {seed}: the nearest water is {water:?} blocks off");
    }
    [
        // The budget ends a search only once it holds something, so the regions run
        // past it on a long walk: the worst of seeds 0 to 199 asked 256.
        (spent.regions() > 300 || spent.asked > 96, "over the budget"),
        (feet != surface + 2, "not on the surface"),
        (here.water_top.is_some() || surface < SEA_LEVEL + 2, "wet"),
        (
            (surface + 1..=surface + 32).any(|y| world.is_solid_at(x, y, z, terrain)),
            "under something",
        ),
        (gen.trunk_within(x, z, 6).is_some(), "not in the open"),
        (!level, "not level"),
        (step_ahead, "a step in the face"),
        (tipped, "not looking level"),
        (
            land == "cubara:desert" || land == "cubara:swamp",
            "in the desert or the swamp",
        ),
        (ground.rock || !ground.turf, "no grass underfoot"),
        (!(800..=2000).contains(&t) || c.wet < 350, "not temperate"),
        (t - c.amp > 100, "no winter"),
        (!(1400..=2600).contains(&(t + c.amp)), "no pleasant summer"),
        (gen.trunk_within(x, z, 240).is_none(), "no tree near"),
        (water.is_none_or(|d| d > 520), "no water near"),
        (water.is_some_and(|d| d > 260 && d <= 520), FARTHER),
    ]
    .into_iter()
    .filter_map(|(wrong, what)| wrong.then_some(what))
    .collect()
}

/// The faults of the starts of `seeds`, four worlds at a time.
fn all_faults(seeds: std::ops::Range<u64>) -> Vec<(u64, Vec<&'static str>)> {
    let seeds: Vec<u64> = seeds.collect();
    let mut wrong: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|k| {
                let seeds = &seeds;
                scope.spawn(move || {
                    seeds
                        .iter()
                        .skip(k)
                        .step_by(4)
                        .map(|&seed| (seed, faults(seed)))
                        .filter(|(_, wrong)| !wrong.is_empty())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a start"))
            .collect()
    });
    wrong.sort();
    wrong
}

#[test]
fn every_start_meets_the_hard_conditions() {
    assert_eq!(all_faults(1..5), vec![]);
}

/// The same over two hundred worlds: run for the pull request (`--ignored`), too slow
/// for every run.
#[test]
#[ignore = "two hundred worlds"]
fn every_start_meets_the_hard_conditions_on_200_seeds() {
    // All of them; where the budget ends before a place with water within a minute's
    // walk, within two.
    let mut wrong = all_faults(0..200);
    let farther = vec![FARTHER];
    let second = wrong.iter().filter(|(_, what)| *what == farther).count();
    println!("{second} of 200 starts have water within 520 blocks only");
    wrong.retain(|(_, what)| *what != farther);
    assert_eq!(wrong, vec![]);
    assert!(
        second <= 20,
        "{second} starts without water within a minute"
    );
}

#[test]
fn a_new_player_looks_at_the_view_and_a_joiner_agrees() {
    let (s, _) = server(3);
    let (yaw, pitch) = s.world_look().expect("a look");
    let who = s.local.expect("a local player");
    let player = *s.sim.get(who).expect("the player");
    assert_eq!((player.yaw(), player.pitch()), (yaw, pitch));
    assert!(pitch.raw() < 0, "not looking down: {pitch:?}");
    assert_eq!(yaw.raw() as u32 % (1 << 28), 0, "one of sixteen ways");

    // Another server of the same world, and somebody who joins it.
    let (other, _) = server(3);
    assert_eq!(other.world_spawn(), s.world_spawn());
    let mut host = Session::around(other, &Config::default());
    let _link = host.attach();
    let ids = host.server.sim.player_ids();
    let joined = *host.server.sim.get(ids[ids.len() - 1]).expect("the joiner");
    assert_eq!((joined.yaw(), joined.pitch()), (yaw, pitch));
    assert_eq!(joined.pos, player.pos);
}

#[test]
fn a_player_who_returns_keeps_their_own_look() {
    let dir = std::env::temp_dir().join(format!("cubara-start-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut s, _) = server(3);
    let (yaw, _) = s.world_look().expect("a look");
    let own = (
        yaw.wrapping_add(Angle::QUARTER_TURN),
        Angle::from_raw(12_345),
    );
    let who = s.local.expect("a local player");
    s.sim.player_mut(who).look_toward(own.0, own.1);
    assert!(s.save_to(&dir).is_some());
    let (mut again, _) = server(3);
    assert!(again.load_from(&dir));
    let who = again.local.expect("a local player");
    let player = again.sim.get(who).expect("the player");
    assert_eq!((player.yaw(), player.pitch()), own);
    let _ = std::fs::remove_dir_all(&dir);
}
