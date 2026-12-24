//! Water is in the world and is not solid (block 3.1b, issue #340): nobody
//! spawns under it, a ray passes through it, and a block placed into it
//! replaces it.

use cubara_server::{Action, Server};
use cubara_sim::{Player, PlayerId};
use cubara_voxel::{Angle, FixedVec3};
use cubara_world::SEA_LEVEL;

fn world_with_seed(seed: u64) -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-water-fixture"));
    s.new_world(seed);
    s
}

/// Whether the sea covers a seed's origin: the land field alone says so, no
/// region is made.
fn origin_in_the_sea(seed: u64) -> bool {
    cubara_world::map::maps::Maps::for_the_game(cubara_world::maps_seed(seed))
        .land_field(0.0, 0.0)
        .0
        < 0.0
}

/// Issue #340 decision 7: the spawn column holds no water and no water
/// stands in the cells the player stands in. Water is not solid, so a seabed
/// is "a solid surface under open sky" by every older test here.
///
/// Over 200 seeds when a world was free; a world is 2.4 s of map making now
/// (#350), so the worlds it is for, chosen by rule from the land field: the
/// first 8 seeds whose origin is under the sea and the first 4 whose origin
/// is land, over 4 threads.
#[test]
fn spawn_is_never_under_water() {
    let sea: Vec<u64> = (0..).filter(|&s| origin_in_the_sea(s)).take(8).collect();
    let land: Vec<u64> = (0..).filter(|&s| !origin_in_the_sea(s)).take(4).collect();
    let seeds: Vec<u64> = sea.iter().chain(&land).copied().collect();
    let beside_the_sea: u32 = std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(3)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut wet_origins = 0;
                    for &seed in chunk {
                        let s = world_with_seed(seed);
                        let terrain = s.terrain.expect("assets are loaded");
                        let spawn = s.world_spawn().expect("a spawn");
                        let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
                        let (x, feet, z) = (b(spawn.x), b(spawn.y), b(spawn.z));
                        let column = s.world.column(x, z);
                        assert_eq!(
                            column.water_top, None,
                            "seed {seed}: spawn at ({x}, {feet}, {z}) is in a column of water"
                        );
                        for y in feet - 1..=feet + 1 {
                            assert_ne!(
                                s.world.block_at(x, y, z, terrain),
                                terrain.water,
                                "seed {seed}: water at the spawn, y = {y}"
                            );
                        }
                        wet_origins += s.world.column(0, 0).water_top.is_some() as u32;
                    }
                    wet_origins
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    assert!(
        beside_the_sea >= 8,
        "the origin is under water in only {beside_the_sea} of 12 worlds: too few to tell"
    );
}

/// #350 decision 8: spawn is on land. Not in the sea and not on a seabed: the
/// column it stands in is dry and its surface at or above the sea, wherever the
/// nearest land is (the walk goes out to 64 km).
///
/// The cases the rings exist for, chosen by rule: the default seed and the first
/// eleven seeds whose origin is in the sea (the land field alone says so, no
/// region is made to find them). The same check over seeds 0 to 199 passed once,
/// and takes 140 s: it is in the PR text, not in the run.
#[test]
fn spawn_is_on_land() {
    let in_the_sea = origin_in_the_sea;
    let seeds: Vec<u64> = std::iter::once(cubara_world::DEFAULT_SEED)
        .chain((0..).filter(|&s| in_the_sea(s)).take(11))
        .collect();
    for seed in seeds {
        let s = world_with_seed(seed);
        let spawn = s.world_spawn().expect("a spawn");
        let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
        let (x, z) = (b(spawn.x), b(spawn.z));
        let column = s.world.column(x, z);
        assert_eq!(
            column.water_top, None,
            "seed {seed}: spawn at ({x}, {z}) is wet"
        );
        assert!(
            column.surface >= cubara_world::SEA_LEVEL,
            "seed {seed}: spawn at ({x}, {z}) stands on a surface of {}",
            column.surface
        );
    }
}

/// A column of water two or three blocks deep over a whole seabed, nearest
/// the origin first, as `(x, surface, z)`.
///
/// The sea is far from the origin now (#350): walk square rings of 256 blocks
/// out to the first wet column, then back toward the origin in steps of two
/// blocks until the shore, and take the first shallow column on the way. Next
/// wet column of the ring walk if that finds none.
fn shallow_water(s: &Server) -> (i32, i32, i32) {
    let terrain = s.terrain.expect("assets are loaded");
    let shallow = |x: i32, z: i32| {
        let column = s.world.column(x, z);
        let depth = SEA_LEVEL - column.surface;
        (column.water_top == Some(SEA_LEVEL)
            && (2..=3).contains(&depth)
            && column.top == column.surface
            && s.world.is_solid_at(x, column.surface, z, terrain))
        .then_some((x, column.surface, z))
    };
    for ring in 0..=256i32 {
        for lz in -ring..=ring {
            for lx in -ring..=ring {
                if lx.abs().max(lz.abs()) != ring {
                    continue;
                }
                let (wx, wz) = (lx * 256, lz * 256);
                if s.world.column(wx, wz).water_top.is_none() {
                    continue;
                }
                let len = ((wx as f64).hypot(wz as f64)).max(1.0);
                for k in 0..256 {
                    let t = k as f64 * 2.0;
                    let (x, z) = (
                        wx - (wx as f64 / len * t).round() as i32,
                        wz - (wz as f64 / len * t).round() as i32,
                    );
                    if let Some(found) = shallow(x, z) {
                        return found;
                    }
                }
            }
        }
    }
    panic!("no shallow water within 65 km of the origin");
}

/// A player hovering over the water at `(x, z)`, looking straight down.
fn looking_down_at(s: &mut Server, x: i32, z: i32) -> PlayerId {
    let eye = FixedVec3::new(
        cubara_voxel::Fixed::from_f32(x as f32 + 0.5),
        cubara_voxel::Fixed::from_f32(SEA_LEVEL as f32 + 1.5),
        cubara_voxel::Fixed::from_f32(z as f32 + 0.5),
    );
    let who = s
        .sim
        .join(Player::new(eye, Angle::ZERO, Angle::from_turns(-0.25)));
    s.open_view(who);
    let dir = s.sim.player_mut(who).look_dir_f32().to_array();
    assert!(dir[1] < -0.99, "looking down: {dir:?}");
    who
}

#[test]
fn rays_pass_through_water() {
    let mut s = world_with_seed(3);
    let terrain = s.terrain.expect("assets are loaded");
    let (x, surface, z) = shallow_water(&s);
    for y in surface + 1..=SEA_LEVEL {
        assert_eq!(s.world.block_at(x, y, z, terrain), terrain.water);
        assert!(!s.world.is_solid_at(x, y, z, terrain), "water is not solid");
    }
    let who = looking_down_at(&mut s, x, z);
    let origin = s.sim.player_mut(who).pos.to_f32();
    let dir = s.sim.player_mut(who).look_dir_f32().to_array();
    let hit = s
        .world
        .raycast(origin, dir, cubara_sim::REACH, terrain)
        .expect("the seabed is within reach");
    assert_eq!(
        hit.block,
        [x, surface, z],
        "the ray stops at the seabed, not at the water over it"
    );
    assert_eq!(hit.normal, [0, 1, 0]);
}

#[test]
fn a_block_placed_into_water_replaces_it() {
    let mut s = world_with_seed(3);
    let terrain = s.terrain.expect("assets are loaded");
    let (x, surface, z) = shallow_water(&s);
    let who = looking_down_at(&mut s, x, z);
    // A block higher than the hover: nobody places a block where they stand.
    s.sim.player_mut(who).pos.y += cubara_voxel::Fixed::from_blocks(1);
    let items = s.items.as_ref().expect("assets").clone();
    let cobble = items.id_of("cubara:cobble").expect("cobble is an item");
    let stack = items.new_stack(cobble, 1).expect("a stack");
    let slot = s.sim.player(who).inventory.selected_slot() as usize;
    s.sim.player_mut(who).inventory.set_slot(slot, Some(stack));

    let target = [x, surface + 1, z];
    assert_eq!(
        s.world.block_at(target[0], target[1], target[2], terrain),
        terrain.water,
        "water over the seabed before the click"
    );
    s.apply_as(who, Action::Place);

    let registry = s.blocks_registry.as_deref().expect("assets");
    let placed = s.world.block_at(target[0], target[1], target[2], terrain);
    assert_eq!(
        registry.name_of(placed),
        Some("cubara:cobble"),
        "the block went into the water cell in front of the seabed"
    );
    assert!(s
        .world
        .is_solid_at(target[0], target[1], target[2], terrain));
    if surface + 2 <= SEA_LEVEL {
        assert_eq!(
            s.world.block_at(x, surface + 2, z, terrain),
            terrain.water,
            "the water above it stays"
        );
    }
    // Water is never what a click breaks: the ray now stops at the cobble.
    let origin = s.sim.player_mut(who).pos.to_f32();
    let dir = s.sim.player_mut(who).look_dir_f32().to_array();
    let hit = s
        .world
        .raycast(origin, dir, cubara_sim::REACH, terrain)
        .expect("the cobble is within reach");
    assert_eq!(hit.block, target);
}
