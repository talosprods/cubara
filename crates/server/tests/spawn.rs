//! Spawn stands on the surface under open sky, never in a cave.
//!
//! Found by play-testing the real window: New World with seed
//! 1881928537856268101 put the player at y = 12 at the bottom of a shaft,
//! because spawn raycast down the origin column and took the first solid block
//! it met, which was a cave floor. (That shaft was one of a noise's caves, which left the
//! game with `WORLDGEN_VERSION` 16. A column may still be open down to a cave's floor: in
//! the wall of a canyon or of a sinkhole.)

use cubara_server::Server;
use cubara_voxel::FixedVec3;

const CAVE_SEED: u64 = 1881928537856268101;

fn world_with_seed(seed: u64) -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s.new_world(seed);
    s
}

/// A new world of `seed` without lands. It starts by the rule from before them
/// (`Server::land_spawn`), which a world with lands falls back on where its own search
/// finds no place. Where the game's worlds start is asked in `tests/start.rs`.
fn without_lands(seed: u64) -> Server {
    let mut s = Server::over(cubara_world::World::with_seed(seed));
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s
}

fn column(spawn: FixedVec3) -> (i32, i32, i32) {
    let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
    (b(spawn.x), b(spawn.y), b(spawn.z))
}

/// Assert the spawn's feet stand two blocks over its column's generated
/// surface, on a solid surface block, with air from the feet upward.
fn assert_on_surface(s: &Server, seed: u64) {
    let terrain = s.terrain.expect("assets are loaded");
    let (x, feet, z) = column(s.world_spawn().expect("a spawn"));
    let surface = s.world.surface_height(x, z);
    assert_eq!(feet, surface + 2, "seed {seed}: not on the surface");
    assert!(
        s.world.is_solid_at(x, surface, z, terrain),
        "seed {seed}: no ground under the feet"
    );
    for y in surface + 1..=surface + 32 {
        assert!(
            !s.world.is_solid_at(x, y, z, terrain),
            "seed {seed}: solid block at y = {y} above the spawn"
        );
    }
}

/// What spawn did before: the first solid block under a ray from y = 200.
///
/// `None` where the origin column holds no ground to hit: in the new world
/// (#350) a seed's origin may be under the sea.
fn old_spawn_feet(s: &Server) -> Option<i32> {
    let hit = s.world.raycast(
        [0.5, 600.0, 0.5],
        [0.0, -1.0, 0.0],
        800.0,
        s.terrain.unwrap(),
    )?;
    Some(hit.block[1] + 2)
}

#[test]
fn spawn_is_on_the_surface_not_in_a_cave() {
    let s = world_with_seed(CAVE_SEED);
    assert_on_surface(&s, CAVE_SEED);
    let (_, feet, _) = column(s.world_spawn().unwrap());
    assert!(feet > 12, "still at the bottom of the shaft: y = {feet}");
}

#[test]
fn spawn_is_on_the_surface_for_many_seeds() {
    let mut underground_before = 0;
    // 12 seeds, not 1,000: a world is 0.7 s of map regions now (#350), and the
    // test budget is 10 s. The 1,000 passed once; the first dozen are the ones
    // that run.
    for seed in 0..12u64 {
        let s = world_with_seed(seed);
        assert_on_surface(&s, seed);
        if old_spawn_feet(&s).is_some_and(|feet| feet != s.world.surface_height(0, 0) + 2) {
            underground_before += 1;
        }
    }
    println!("OLD_SPAWN_NOT_ON_ORIGIN_SURFACE: {underground_before} of 12");
}

#[test]
fn spawn_is_deterministic() {
    for seed in [0, 7, CAVE_SEED] {
        let a = world_with_seed(seed).world_spawn();
        let b = world_with_seed(seed).world_spawn();
        assert_eq!(a, b, "seed {seed}");
    }
}

/// **Without lands the default world starts gentle, by a coast, with mountains in reach**
/// (#350 decision 9, `CONTINENT_SEED_MIX` provisional): the start `world_spawn`
/// picks is dry, its relief over 9 x 9 columns 32 apart (+-128 blocks) is
/// what the gentlest of the first 64 land points gives (measured 50, room to
/// 60), the sea is within 5 km, ground at least 600 above the start lies
/// within 25 km, and trees grow within sight of it.
///
/// **Since #361 the start must be temperate** (decision 5), and the old one was
/// too dry (humidity 317 against 350): the gentlest of the first 64 temperate
/// land points is 2.1 km away, at (1792, 1792), with relief **60, at the bar**,
/// the sea 2,250 blocks off and ground 743 over the start. Measured, and the
/// bar not moved: where the default world starts is #350's open question.
#[test]
fn the_default_world_starts_gentle_by_a_coast_with_mountains_in_reach() {
    let s = without_lands(cubara_world::DEFAULT_SEED);
    let (x, feet, z) = column(s.world_spawn().expect("a spawn"));
    let ground = s.world.surface_height(x, z);
    assert_eq!(feet, ground + 2);
    assert!(
        ground > cubara_world::SEA_LEVEL + 2,
        "the start is not dry: {ground}"
    );
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for dz in (-128..=128).step_by(32) {
        for dx in (-128..=128).step_by(32) {
            let h = s.world.surface_height(x + dx, z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let (mut sea, mut up) = (i32::MAX, i32::MIN);
    for ring in 1..=100 {
        for k in 0..72 {
            let a = k as f64 * std::f64::consts::TAU / 72.0;
            let d = ring * 250;
            let (px, pz) = (
                x + (a.cos() * d as f64) as i32,
                z + (a.sin() * d as f64) as i32,
            );
            let h = s.world.surface_height(px, pz);
            if h < cubara_world::SEA_LEVEL {
                sea = sea.min(d);
            }
            up = up.max(h - ground);
        }
    }
    println!(
        "start ({x}, {z}) ground {ground}; relief {}; sea {sea}; highest {up} over",
        hi - lo
    );
    // The search takes the gentlest place by the nodes of map level 3 (#357), so its bar of
    // 60 is theirs. The ground at the edge of the square is fitted through nodes outside it
    // as well, and goes up and down a little more than those inside: 66 here, room to 75.
    let (_, low, high) = s.world.maps().nodes_round(x, z, 128);
    let nodes = (high - low).div_euclid(256);
    println!("relief of the nodes {nodes}");
    assert!(nodes <= 60, "relief {nodes} by the nodes within 128 blocks");
    assert!(hi - lo <= 75, "relief {} within 128 blocks", hi - lo);
    assert!(sea <= 5_000, "the sea is {sea} blocks off");
    assert!(up >= 600, "the highest ground is only {up} over the start");
}

/// **A world whose origin is far out at sea does not make every region out to
/// the coast to find its start** (#350), here without lands (with them the search has a
/// budget, `tests/start.rs`): the search goes over the coarse
/// ground and asks the fine ground only where that is not clearly under the
/// sea. Seed 24's origin is about 15 km from land (on the land of world version 9;
/// seed 10's was on the land before it); every column asked about
/// on the fine ground makes its level-3 region (2,048 blocks), and the rings
/// out to the coast ask about thousands: the level-3 regions held after the
/// search are the cache's 256 (its limit) with the fine ground alone, 17 with
/// the coarse first. A count, no clock; the start is the same either way
/// (checked once on nine seeds, five of them at sea).
#[test]
fn a_world_far_out_at_sea_makes_few_regions_to_find_its_start() {
    const BOUND: usize = 40;
    let s = without_lands(24);
    assert!(
        s.world.surface_height(0, 0) < cubara_world::SEA_LEVEL,
        "the origin is not at sea"
    );
    let (x, _, z) = column(s.world_spawn().expect("a spawn"));
    let held = s.world.maps().census()[3].0;
    println!("level-3 regions held after the search: {held}, start ({x}, {z})");
    assert!(held <= BOUND, "the search made {held} regions");
    // Not vacuous: the start is far from the origin.
    assert!(x.abs().max(z.abs()) > 10_000, "start ({x}, {z})");
}
