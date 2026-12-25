//! What the server keeps of the water decides nothing (`docs/WATER_FLOW.md` §6.4, T18).

use cubara_voxel::FixedVec3;

use super::*;

const TOP: i32 = 400;

/// A server with a floor over four chunks high in the air, and somebody on it.
fn with_a_floor() -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new(
        "cubara-nonexistent-fluid-cache-fixture",
    ));
    let who = s.local.expect("a local client");
    s.sim.player_mut(who).pos = FixedVec3::from_blocks(0, TOP, 0);
    let stone = s.terrain().stone;
    for k in 0..21 * 21 {
        s.set_block([k % 21 - 10, TOP - 1, k / 21 - 10], stone);
    }
    s
}

/// A pour, dug and built round for eight seconds, with a chunk that somebody else changed
/// put in half way and a save of a second and a half before loaded.
struct Flood {
    s: Server,
    cap: usize,
    shard: crate::shard::Shard,
    saved: std::path::PathBuf,
    dice: u64,
    /// How many chunks' codes were worked out in all.
    built: usize,
}

impl Flood {
    /// The same for whoever keeps `cap` chunks.
    fn keeping(cap: usize) -> Self {
        // The same floor with a wall and a second spring on it, as another machine left it.
        let mut other = with_a_floor();
        let blocks = other.terrain();
        for z in 0..8 {
            other.set_block([3, TOP, z], blocks.stone);
        }
        other.set_block([6, TOP, 6], blocks.water);
        let mut s = with_a_floor();
        s.fluids.cache.cap = cap;
        s.set_block([-2, TOP, -1], blocks.water);
        let name = format!("cubara-fluid-cache-{cap}-{}", std::process::id());
        Self {
            s,
            cap,
            shard: other.extract_shard(&[ChunkCoord::from_block(3, TOP, 3)]),
            saved: std::env::temp_dir().join(name),
            dice: 11,
            built: 0,
        }
    }

    fn step(&mut self, tick: u64) {
        let s = &mut self.s;
        if tick % 20 == 10 {
            // Water made to run round what is put there and through what is dug.
            let mixed = self.dice.wrapping_mul(6_364_136_223_846_793_005);
            self.dice = mixed.wrapping_add(1);
            let across = |shift: u32| (self.dice >> shift) as i32 % 15 - 7;
            let [x, z] = [across(40), across(50)];
            let (y, block) = match (self.dice >> 60) % 3 {
                0 => (TOP - 1, BlockId::AIR),
                1 => (TOP, s.terrain().stone),
                _ => (TOP, BlockId::AIR),
            };
            s.set_block([x, y, z], block);
        }
        match tick {
            200 => s.install_shard(&self.shard),
            240 => drop(s.save_to(&self.saved).expect("saved")),
            330 => {
                assert!(s.load_from(&self.saved), "it loads");
                std::fs::remove_dir_all(&self.saved).ok();
                s.fluids.cache.cap = self.cap;
            }
            _ => {}
        }
        s.sim.tick += 1;
        s.tick_world();
        self.built += s.fluid_tick().built;
        assert!(s.fluids.cache.chunks.len() <= self.cap);
    }
}

/// T18: with next to nothing kept, a little or everything, the water is the same on every
/// tick. Only the work differs.
#[test]
fn the_cache_never_changes_a_tick() {
    let mut all = Flood::keeping(usize::MAX);
    let mut others = [0, 2].map(Flood::keeping);
    let mut changed = 0;
    for tick in 0..500 {
        all.step(tick);
        changed += all.s.fluid_tick().changed;
        for other in &mut others {
            other.step(tick);
            let [ours, theirs] = [&all.s.world, &other.s.world];
            assert!(
                ours.edits().eq(theirs.edits()) && ours.fluids() == theirs.fluids(),
                "with {} chunks kept it differs from tick {tick} on",
                other.cap
            );
        }
    }
    assert!(changed > 300, "only {changed} blocks changed");
    for other in &others {
        let [few, many] = [all.built, other.built];
        assert!(many > 4 * few, "{many} chunks worked out, and {few}");
    }
}

/// Lets the water run until none waits. How many chunks were worked out in all, and at most
/// on one tick.
fn run_out(s: &mut Server) -> (usize, usize) {
    let (mut built, mut most) = (0, 0);
    while s.world.fluids().next_due().is_some() {
        s.sim.tick += 1;
        s.tick_world();
        built += s.fluid_tick().built;
        most = most.max(s.fluid_tick().built);
    }
    (built, most)
}

/// What is kept of a chunk has read the chunks beside it. So water turns to a hole in the next
/// chunk, dug while that chunk was not kept, or in the copy of it that another machine sent.
#[test]
fn water_turns_to_a_hole_in_the_chunk_beside_it() {
    let hole = [1, TOP - 1, 0];
    let next_chunk = chunk_of(hole);
    // It falls from high over the floor, so that nobody writes near the floor but the water.
    let spring = [-3, TOP + 8, 0];
    let floor = || {
        let mut s = with_a_floor();
        let stone = s.terrain().stone;
        s.set_block([hole[0], hole[1] - 1, hole[2]], stone);
        s
    };
    let pour = |s: &mut Server| {
        let water = s.terrain().water;
        s.set_block(spring, water);
        run_out(s);
    };
    let on_the_floor = |s: &Server| -> Vec<BlockId> {
        let cells = (0..25 * 25).map(|k| [k % 25 - 12, TOP, k / 25 - 12]);
        let block = |[x, y, z]: [i32; 3]| s.world.block_at(x, y, z, s.terrain());
        cells.map(block).collect()
    };
    let mut holed = floor();
    holed.set_block(hole, BlockId::AIR);
    let sent = holed.extract_shard(&[next_chunk]);
    pour(&mut holed);

    let mut dug = floor();
    pour(&mut dug);
    assert_ne!(
        on_the_floor(&dug),
        on_the_floor(&holed),
        "it turns to no hole"
    );
    let was_kept = dug.fluids.cache.chunks.remove(&next_chunk);
    assert!(was_kept.is_some(), "nobody read the chunk");
    dug.set_block(hole, BlockId::AIR);
    run_out(&mut dug);
    assert_eq!(on_the_floor(&dug), on_the_floor(&holed), "dug");

    let mut given = floor();
    pour(&mut given);
    given.set_block(spring, BlockId::AIR);
    run_out(&mut given);
    given.install_shard(&sent);
    pour(&mut given);
    assert_eq!(on_the_floor(&given), on_the_floor(&holed), "sent");
}

/// A new world has nothing of what was kept of the last one: water falls where that had a
/// floor.
#[test]
fn a_new_world_forgets_the_water_of_the_last() {
    let mut s = with_a_floor();
    let pour = |s: &mut Server| {
        let water = s.terrain().water;
        s.set_block([0, TOP, 0], water);
    };
    let under = |s: &Server| s.world.block_at(0, TOP - 1, 0, s.terrain());
    pour(&mut s);
    run_out(&mut s);
    // The same land, so that only the floor is not there.
    s.new_world(s.world.seed());
    assert_eq!(under(&s), BlockId::AIR, "the floor went with its world");
    let who = s.local.expect("a local client");
    s.sim.player_mut(who).pos = FixedVec3::from_blocks(0, TOP, 0);
    pour(&mut s);
    for _ in 0..fluid::FLUID_TICK {
        s.sim.tick += 1;
        s.tick_world();
    }
    assert_ne!(under(&s), BlockId::AIR, "it lies on a floor that is gone");
}

/// Water poured where eight chunks meet needs all eight a step later. Each is worked out
/// once, and no two of them on one tick.
#[test]
fn a_pour_works_out_its_chunks_one_a_tick() {
    let mut s = with_a_floor();
    let water = s.terrain().water;
    s.set_block([0, TOP, 0], water);
    let (built, most) = run_out(&mut s);
    let kept = s.fluids.cache.chunks.len();
    assert_eq!((built, most), (kept, 1), "{kept} chunks are kept");
    assert!(kept >= 8, "{kept} chunks");
}

#[test]
fn the_chunks_read_longest_ago_go_first() {
    let s = with_a_floor();
    let mut cache = Cache::new(2);
    let make = || s.world.fluid_cells(ChunkCoord::new(0, 25, 0), s.terrain());
    for (x, tick) in [(1, 5), (2, 6), (3, 7), (1, 8)] {
        cache.keep(ChunkCoord::new(x, 25, 0), tick, make);
    }
    cache.trim();
    let kept: Vec<i32> = cache.chunks.keys().map(|c| c.x).collect();
    assert_eq!((kept, cache.built), (vec![1, 3], 3));
}
