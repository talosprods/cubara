//! Every world starts somewhere temperate (#361 decision 5; `PROPOSAL_CLIMATE.md`
//! §2.2: *"Spawn is always temperate and near water, so nobody starts in a
//! desert or on an ice field"*; the water half is #356's).
//!
//! Temperate is the climate's own rule, `Climate::is_temperate`: an annual mean
//! of 8 to 20 °C at the ground the player stands on and a humidity of at least
//! 350 per-mille. These tests ask it of the column `world_spawn` puts a player
//! on, not of the point its search started from.

use cubara_server::Server;
use cubara_world::climate::{climate, ClimateRules};

fn world_with_seed(seed: u64) -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-temperate-fixture"));
    s.new_world(seed);
    s
}

/// Where a seed's world starts, and the climate there.
struct Start {
    /// The column, `(x, z)`.
    at: (i32, i32),
    /// The ground the player stands on.
    ground: i32,
    /// The annual mean at that ground, centi-°C: `t_at(ground)`.
    t: i32,
    /// The humidity, per-mille.
    wet: i32,
    temperate: bool,
}

fn start(seed: u64) -> Start {
    let s = world_with_seed(seed);
    let spawn = s.world_spawn().expect("a spawn");
    let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
    let (x, feet, z) = (b(spawn.x), b(spawn.y), b(spawn.z));
    let ground = s.world.surface_height(x, z);
    assert_eq!(feet, ground + 2, "seed {seed}: not standing on the ground");
    let c = climate(s.world.maps(), x, z);
    Start {
        at: (x, z),
        ground,
        t: c.t_at(ground),
        wet: c.wet,
        temperate: c.is_temperate(ground),
    }
}

/// The starts of `seeds`, over four threads, in the order given.
fn starts(seeds: &[u64]) -> Vec<(u64, Start)> {
    let mut out: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|t| {
                scope.spawn(move || {
                    seeds
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| k % 4 == t)
                        .map(|(k, &seed)| (k, seed, start(seed)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    out.sort_by_key(|(k, _, _)| *k);
    out.into_iter().map(|(_, seed, s)| (seed, s)).collect()
}

/// The annual mean at sea level at a seed's origin: the noise alone, no region
/// made, so the seeds a test is for can be chosen by rule.
fn origin_t_sl(seed: u64) -> i32 {
    ClimateRules::BIOMES.t_sl(cubara_world::maps_seed(seed), 0.0, 0.0)
}

/// **Every start is temperate**, on the worlds where that is work: the default
/// world (its start before #361 was too dry, humidity 317), the first four seeds
/// whose origin is polar at sea level (under 0 °C) and the first four whose
/// origin is tropical (over 22 °C), chosen by rule from the noise, seeds 0 to 3
/// as they come, and seed 639, the one of 1,000 whose nearest temperate land
/// lies past the 64 km of land alone (75 km off, from a desert). Seen red with
/// the climate taken out of the search (the default world starts at humidity
/// 317), with the reach back at 64 km (seed 639), and with the check of the
/// column found round the candidate turned round.
/// Those numbers are of #361's climate. The game's has its zones half as far apart
/// since the ten lands (#365); the seeds chosen by rule are other ones, the rest are kept.
///
/// The 1,000 seeds of the issue's line are
/// `every_spawn_is_temperate_on_1000_seeds` below, run once for the pull request
/// (a world is about a second and a half of map making): `--ignored`.
#[test]
fn every_spawn_is_temperate() {
    let polar: Vec<u64> = (0..).filter(|&s| origin_t_sl(s) < 0).take(4).collect();
    let tropical: Vec<u64> = (0..).filter(|&s| origin_t_sl(s) > 2200).take(4).collect();
    let mut seeds: Vec<u64> = std::iter::once(cubara_world::DEFAULT_SEED)
        .chain(polar)
        .chain(tropical)
        .chain(0..4)
        .chain([639])
        .collect();
    let mut once = std::collections::BTreeSet::new();
    seeds.retain(|&s| once.insert(s));
    for (
        seed,
        Start {
            at: (x, z),
            ground,
            t,
            wet,
            temperate,
        },
    ) in starts(&seeds)
    {
        println!("seed {seed}: start ({x}, {z}) ground {ground}, {t} centi-°C, humidity {wet}");
        assert!(
            temperate,
            "seed {seed}: the start ({x}, {z}) on ground {ground} is {t} centi-°C at humidity {wet}"
        );
    }
}

/// The issue's line: 1,000 seeds, every start temperate. Run once for the pull
/// request (four threads, about seven minutes on the M3): `cargo test -p
/// cubara-server --test temperate -- --ignored --nocapture`.
#[test]
#[ignore = "1,000 worlds; run once for the pull request: --ignored"]
fn every_spawn_is_temperate_on_1000_seeds() {
    let seeds: Vec<u64> = (0..1000).collect();
    let all = starts(&seeds);
    let mut not = Vec::new();
    let (mut far, mut t_min, mut t_max, mut wet_min) = (0, i32::MAX, i32::MIN, i32::MAX);
    for (
        seed,
        Start {
            at: (x, z),
            ground,
            t,
            wet,
            temperate,
        },
    ) in &all
    {
        println!("START seed {seed} ({x}, {z}) ground {ground} t {t} wet {wet}");
        if !temperate {
            not.push(*seed);
        }
        far = far.max(x.abs().max(z.abs()));
        t_min = t_min.min(*t);
        t_max = t_max.max(*t);
        wet_min = wet_min.min(*wet);
    }
    println!(
        "TEMPERATE {} of {}; farthest start {far} blocks out (the larger of |x| and |z|); t {t_min} to {t_max}; humidity from {wet_min}",
        all.len() - not.len(),
        all.len()
    );
    assert!(not.is_empty(), "not temperate: {not:?}");
}
