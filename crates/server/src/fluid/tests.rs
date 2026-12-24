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

/// Water poured where eight chunks meet needs all eight a step later. Each is worked out
/// once, and no two of them on one tick.
#[test]
fn a_pour_works_out_its_chunks_one_a_tick() {
    let mut s = with_a_floor();
    let water = s.terrain().water;
    s.set_block([0, TOP, 0], water);
    let (mut built, mut most) = (0, 0);
    while s.world.fluids().next_due().is_some() {
        s.sim.tick += 1;
        s.tick_world();
        built += s.fluid_tick().built;
        most = most.max(s.fluid_tick().built);
    }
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
