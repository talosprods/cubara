//! A deterministic digest of world state (`ARCHITECTURE.md` Rule 1, issue #90).
//!
//! `ARCHITECTURE.md` names the intended enforcement directly: a replay test
//! that runs a fixed input script twice -- once single-threaded, once with
//! several worker threads -- and compares a hash of the resulting state.
//! [`WorldHash`] is that hash. It covers, in a fixed order, the tick number,
//! the RNG state, the player's state, and every chunk in an explicitly given
//! region's *contents* (not which chunks happen to be resident -- that's a
//! streaming/rendering concern, not part of world state).
//!
//! **Algorithm: FNV-1a**, written in-crate rather than reached for from
//! `std::hash::Hasher` -- `DefaultHasher`'s algorithm is explicitly not
//! stability-guaranteed across compiler versions, which would make a pinned
//! constant (below, and eventually a save file's own integrity check)
//! meaningless. Same reasoning as [`crate::WorldRng`]'s hand-written PCG32.
//! The constants match the 64-bit FNV-1a standard, and the encoding matches
//! the precedent already in `cubara_world::worldgen`'s own cross-platform
//! block-array hash test: `z`-outer/`y`-mid/`x`-inner voxel order, each
//! value's little-endian bytes fed in one at a time.

use cubara_voxel::{BlockId, Chunk, ChunkCoord, ItemStack, ItemState};
use cubara_world::fluid::{Stratum, Waiting};
use cubara_world::{TerrainBlocks, World};

use crate::crafting::Crafting;
use crate::inventory::Inventory;
use crate::player::Player;
use crate::Sim;

const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

/// A running FNV-1a digest. `write_*` methods feed it in the fixed order
/// this module's own functions use; nothing here reads a `HashMap` or any
/// other unordered structure (Rule 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WorldHash(u64);

impl WorldHash {
    fn new() -> Self {
        Self(FNV_OFFSET_BASIS)
    }

    fn write_u8(&mut self, b: u8) {
        self.0 ^= b as u64;
        self.0 = self.0.wrapping_mul(FNV_PRIME);
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u8(b);
        }
    }

    fn write_bool(&mut self, v: bool) {
        self.write_u8(v as u8);
    }

    fn write_i32(&mut self, v: i32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_i16(&mut self, v: i16) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_u16(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_i64(&mut self, v: i64) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    /// Fold an independently-computed digest into this one. What lets
    /// [`hash_region`] combine each chunk's own digest into a running total
    /// in a fixed, *position*-determined order -- called once per chunk, in
    /// ascending-`ChunkCoord` order, never in whatever order a worker
    /// thread happened to finish (the merge-order bug class issue #83
    /// fixed elsewhere; this is what keeps it from recurring here).
    fn write_hash(&mut self, other: WorldHash) {
        self.write_u64(other.0);
    }

    /// The raw 64-bit digest.
    pub fn value(&self) -> u64 {
        self.0
    }

    fn write_sim(&mut self, sim: &Sim) {
        self.write_u64(sim.tick);
        self.write_u64(sim.rng.state);
        self.write_u64(sim.rng.inc);
        // Every player, in `PlayerId` order (block 2.10). The count goes first
        // so that a world of two players cannot hash like a world of one whose
        // fields happen to concatenate the same way -- the same
        // present-or-not discipline `write_inventory` uses on slots.
        //
        // The id is folded with each player, not only their state: two worlds
        // where the same two people swapped bodies are different worlds, and
        // without the id they would hash alike.
        self.write_u64(sim.player_count() as u64);
        self.write_u64(sim.next_player_id());
        for (id, p) in sim.players() {
            self.write_u64(id.0);
            self.write_player(p);
        }
    }

    fn write_player(&mut self, p: &Player) {
        // **All integers.** A hash folding raw f32 bits is a hash that can
        // differ between compilers, which would make the toolchain pin
        // load-bearing for correctness rather than for lints
        // (`docs/RESEARCH_MULTIPLAYER.md` §3.5). Positions moved to `Fixed` in
        // block 2.x; yaw and pitch were the other half, and are `Angle` now.
        // Nothing in this function is a float any more.
        self.write_i64(p.pos.x.raw());
        self.write_i64(p.pos.y.raw());
        self.write_i64(p.pos.z.raw());
        self.write_i64(p.velocity.x.raw());
        self.write_i64(p.velocity.y.raw());
        self.write_i64(p.velocity.z.raw());
        self.write_bool(p.on_ground);
        // Spectating is player state: a flag, and the camera only when there is
        // one, so a world nobody spectates in hashes as it always did.
        self.write_bool(p.spectating.is_some());
        if let Some(c) = &p.spectating {
            self.write_i64(c.pos.x.raw());
            self.write_i64(c.pos.y.raw());
            self.write_i64(c.pos.z.raw());
            self.write_i32(c.yaw.raw());
            self.write_i32(c.pitch.raw());
        }
        self.write_bool(p.creative);
        self.write_i32(p.yaw.raw());
        self.write_i32(p.pitch.raw());
        // World state (§13.5): two worlds differing only in how hurt the player
        // is are different worlds, and the gate's survival replay has to see
        // damage happen. `fall_distance` is deliberately absent -- it is
        // transient and derived, and is not saved either.
        self.write_u8(p.health);
        self.write_u32(p.ticks_since_damage);
        // Breath (issue #343) is world state as health is: two worlds that
        // differ only in how long a player has left under water are
        // different worlds. Always written, full or not, so the digest's
        // shape does not depend on where anybody is.
        self.write_i16(p.breath);
        self.write_inventory(&p.inventory);
        self.write_crafting(&p.crafting);
    }

    /// Every slot in index order, present-or-not first so an empty slot is
    /// distinct from a slot holding zero of something (which cannot exist --
    /// `ItemStack` rejects a zero count -- but the encoding should not depend
    /// on that staying true).
    ///
    /// `ItemState` is written as a discriminant byte plus its payload rather
    /// than only the payload: without the byte, a stateless item and a tool at
    /// zero remaining would hash identically, and those are very different
    /// worlds.
    /// The grid's nine cells and the cursor, in index order. `width` is
    /// included because the same cells mean different things in a 2x2 and a
    /// 3x3 -- a bench-open state and an inventory-open state with identical
    /// contents are different worlds.
    fn write_crafting(&mut self, c: &Crafting) {
        self.write_u8(c.width() as u8);
        for i in 0..cubara_voxel::MAX_GRID * cubara_voxel::MAX_GRID {
            self.write_stack(c.cell(i));
        }
        self.write_stack(c.held());
    }

    fn write_stack(&mut self, slot: Option<ItemStack>) {
        self.write_bool(slot.is_some());
        let Some(stack) = slot else { return };
        self.write_u16(stack.item().0);
        self.write_u8(stack.count());
        match stack.state() {
            ItemState::None => self.write_u8(0),
            ItemState::Durability { remaining } => {
                self.write_u8(1);
                self.write_u16(remaining);
            }
        }
    }

    fn write_inventory(&mut self, inv: &Inventory) {
        self.write_u8(inv.selected_slot());
        for slot in inv.slots() {
            self.write_stack(slot);
        }
    }

    /// One chunk's contents: its coordinate, then every voxel's [`BlockId`]
    /// in `z`-outer/`y`-mid/`x`-inner order (matching
    /// `cubara_world::worldgen`'s own cross-platform hash precedent). A
    /// chunk that generated to nothing (fully air) is written as absent --
    /// distinct from a present-but-different chunk at the same coordinate.
    fn write_chunk(&mut self, coord: ChunkCoord, chunk: Option<&Chunk>) {
        self.write_i32(coord.x);
        self.write_i32(coord.y);
        self.write_i32(coord.z);
        self.write_bool(chunk.is_some());
        let Some(chunk) = chunk else { return };
        for z in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for x in 0..Chunk::SIZE {
                    let BlockId(id) = chunk.get(x, y, z);
                    self.write_u16(id);
                }
            }
        }
    }

    /// The combined hash of `sim`'s own state and every chunk in `region`'s
    /// contents (generated fresh from `world` + `blocks`, not read from any
    /// residency/streaming state -- there is none here, deliberately: which
    /// chunks a renderer happens to have resident is not part of world
    /// state). `region` need not be pre-sorted; the fixed ascending-
    /// `ChunkCoord` order this method hashes in is this function's own
    /// guarantee, not a caller contract.
    ///
    /// `thread_count` workers split `region` into contiguous slices and
    /// each compute their chunks' digests independently, but every chunk's
    /// digest is folded into the total via [`Self::write_hash`] in the same
    /// ascending-`ChunkCoord` order regardless of how the work was split --
    /// so the result is the same whether `thread_count` is 1 or many,
    /// exactly what `world_hash_is_independent_of_worker_count` and the
    /// replay fixture's own single- vs multi-threaded test assert.
    pub fn compute(
        sim: &Sim,
        world: &World,
        region: &[ChunkCoord],
        blocks: TerrainBlocks,
        thread_count: usize,
    ) -> WorldHash {
        let mut total = WorldHash::new();
        total.write_sim(sim);
        total.write_hash(hash_region(world, region, blocks, thread_count));
        total.write_block_entities(world);
        total.write_due(world);
        total.write_fluids(world);
        total.write_entities(sim);
        total
    }

    /// Fold in every entity, **in `EntityKey` order** (`PHASE2_ARCHITECTURE.md`
    /// §10.2 rule 3).
    ///
    /// `Entities::sorted` is what guarantees the order; hashing the raw query
    /// would make this depend on `hecs` archetype layout, which is exactly the
    /// Rule 1 violation §10.2 exists to prevent.
    ///
    /// The `EntityKey` itself is hashed, not just the contents: two worlds where
    /// the same items were dropped in a different sequence *are* different
    /// worlds, and the next key each would hand out differs.
    fn write_entities(&mut self, sim: &Sim) {
        for (key, d) in sim.entities.sorted() {
            self.write_u64(key.0);
            self.write_u16(d.stack.item().0);
            self.write_u8(d.stack.count());
            self.write_i64(d.pos.x.raw());
            self.write_i64(d.pos.y.raw());
            self.write_i64(d.pos.z.raw());
            self.write_u32(d.age);
        }
    }

    /// Fold in the world's list of what will happen, in the order of the
    /// places (`docs/SEASONS.md` §8.1).
    fn write_due(&mut self, world: &World) {
        // Only when there is something due, so a world with nothing on the list
        // hashes as it did before the list existed.
        if world.due().is_empty() {
            return;
        }
        self.write_u64(world.due().len() as u64);
        for (pos, moment, what) in world.due().iter() {
            self.write_i32(pos[0]);
            self.write_i32(pos[1]);
            self.write_i32(pos[2]);
            self.write_u64(moment);
            self.write_u8(what as u8);
        }
    }

    /// Fold in the cells the water's rule still has to ask (`docs/WATER_FLOW.md` §6.6):
    /// all of them, not those of the hashed chunks alone, for water runs farther from a
    /// player than that. Water at rest leaves a hash as it was before water could move.
    fn write_fluids(&mut self, world: &World) {
        for Waiting { stratum, due, at } in world.fluids().waiting() {
            self.write_u8(match (stratum, due) {
                (Stratum::Moving, Some(_)) => 1,
                (Stratum::Standing, Some(_)) => 2,
                (Stratum::Moving, None) => 3,
                (Stratum::Standing, None) => 4,
            });
            self.write_u64(due.unwrap_or(0));
            for v in at {
                self.write_i32(v);
            }
        }
    }

    /// Fold in every block entity, in position order (`PHASE2_ARCHITECTURE.md`
    /// §7).
    ///
    /// A running furnace is world state: two worlds that differ only in how far
    /// along a smelt is are genuinely different worlds, and the replay test has
    /// to be able to see that. `World::block_entities` iterates a `BTreeMap`,
    /// so the order is the positions' own, not a hash seed's.
    ///
    /// Folded once at the end rather than per chunk, because the chunk hashes
    /// are computed on a worker pool and this must not depend on how that work
    /// was sliced -- the same reasoning behind `hash_region`'s per-chunk
    /// digests.
    fn write_block_entities(&mut self, world: &World) {
        for (pos, e) in world.block_entities() {
            self.write_i32(pos[0]);
            self.write_i32(pos[1]);
            self.write_i32(pos[2]);
            let f = match e {
                cubara_world::BlockEntity::Furnace(f) => f,
                cubara_world::BlockEntity::Chest(c) => {
                    // A chest: a tag byte of its own, then every place in
                    // order, an empty one marked as a furnace's slot is. A world
                    // with no chest hashes as it always did.
                    self.write_u8(0xC5);
                    for place in c.places {
                        match place {
                            Some(p) => {
                                self.write_u16(p.item.0);
                                self.write_u8(p.count);
                                // Only when worn, as a furnace's wear.
                                if let Some(w) = p.wear {
                                    self.write_u16(w);
                                }
                            }
                            None => {
                                self.write_u16(u16::MAX);
                                self.write_u8(0);
                            }
                        }
                    }
                    continue;
                }
            };
            for slot in [f.input, f.fuel, f.output] {
                match slot {
                    Some((id, count)) => {
                        self.write_u16(id.0);
                        self.write_u8(count);
                    }
                    // A distinct marker rather than skipping: an empty slot and
                    // a missing one must not hash alike.
                    None => {
                        self.write_u16(u16::MAX);
                        self.write_u8(0);
                    }
                }
            }
            self.write_u32(f.burning);
            self.write_u32(f.progress);
            // Only when worn, so a world with no worn tool in a furnace hashes
            // exactly as it always did.
            for wear in [f.input_wear, f.fuel_wear].into_iter().flatten() {
                self.write_u16(wear);
            }
        }
    }
}

/// See [`WorldHash::compute`]'s doc comment -- this is its chunk-hashing
/// half, split out because the fixture's own multi-threading test calls it
/// directly (it doesn't need `sim` at all, just `world` + a region).
pub fn hash_region(
    world: &World,
    region: &[ChunkCoord],
    blocks: TerrainBlocks,
    thread_count: usize,
) -> WorldHash {
    let mut region = region.to_vec();
    region.sort(); // the ascending-ChunkCoord order the whole hash promises

    let thread_count = thread_count.max(1);
    let slice_len = region.len().div_ceil(thread_count).max(1);

    // One fresh digest *per chunk*, not per slice: a chunk's own digest
    // must come out identical no matter which worker computed it or how
    // many chunks that worker was given, so `thread_count` only changes
    // how the work is distributed, never the values being folded together
    // below. (A per-*slice* digest -- one FNV-1a run continued across every
    // chunk a worker happens to own -- would NOT have this property: FNV-1a
    // isn't associative across arbitrarily-sized sub-ranges, so 1 slice of
    // N chunks and N slices of 1 chunk each would legitimately hash
    // differently. This was caught by `world_hash_is_independent_of_worker_count`
    // failing against an earlier, per-slice version of this function.)
    let per_chunk: Vec<WorldHash> = std::thread::scope(|scope| {
        region
            .chunks(slice_len)
            .map(|slice| {
                scope.spawn(move || {
                    slice
                        .iter()
                        .map(|&coord| {
                            let mut h = WorldHash::new();
                            h.write_chunk(coord, world.chunk_at(coord, blocks).as_ref());
                            h
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|handle| handle.join().expect("chunk-hash worker thread panicked"))
            .collect()
    });

    // Slices are contiguous, already-sorted ranges of `region`, and results
    // are collected by joining each spawned handle in spawn order (not
    // completion order) -- so `per_chunk` is in ascending-`ChunkCoord`
    // order regardless of `thread_count` or actual thread scheduling. This
    // fold is the one place a #83-style bug (folding in completion order
    // instead) could sneak back in.
    let mut total = WorldHash::new();
    for h in per_chunk {
        total.write_hash(h);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Player;
    use cubara_voxel::Angle;

    fn blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: None,
            ores: cubara_world::OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    fn region() -> Vec<ChunkCoord> {
        (-1..=1)
            .flat_map(|x| {
                (0..=1).flat_map(move |y| (-1..=1).map(move |z| ChunkCoord::new(x, y, z)))
            })
            .collect()
    }

    #[test]
    fn identical_sims_and_worlds_hash_equal() {
        let world = World::with_seed(1);
        let sim = Sim::new(
            1,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        let a = WorldHash::compute(&sim, &world, &region(), blocks(), 1);
        let b = WorldHash::compute(&sim, &world, &region(), blocks(), 1);
        assert_eq!(a, b);
    }

    #[test]
    fn a_different_tick_count_changes_the_hash() {
        let world = World::with_seed(1);
        let mut a = Sim::new(
            1,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        let b = Sim::new(
            1,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        a.tick += 1;
        assert_ne!(
            WorldHash::compute(&a, &world, &region(), blocks(), 1),
            WorldHash::compute(&b, &world, &region(), blocks(), 1),
        );
    }

    #[test]
    fn an_edit_changes_the_hash() {
        let sim = Sim::new(
            1,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        // A seed whose origin is dry land, so that (0, 0, 0) is under ground
        // (#350: a seed's origin may be under the sea, with the seabed
        // thousands of blocks down).
        let seed = (1u64..)
            .find(|&s| World::with_seed(s).surface_height(0, 0) > 8)
            .expect("a seed with land at the origin");
        let mut world = World::with_seed(seed);
        // (0, 0, 0) is deep underground -- already solid stone -- so
        // *placing* there (`true`) would be a no-op on content; break it
        // instead, which unconditionally turns solid stone into air.
        assert!(
            world.is_solid_at(0, 0, 0, blocks()),
            "test assumes this cell starts solid"
        );
        let before = WorldHash::compute(&sim, &world, &region(), blocks(), 1);
        world.set_block(0, 0, 0, BlockId::AIR);
        let after = WorldHash::compute(&sim, &world, &region(), blocks(), 1);
        assert_ne!(before, after);
    }

    /// Two worlds of which one still has water to ask are two worlds: which cell, on
    /// which tick, by which half of the rule, and whether it waits for somebody.
    #[test]
    fn a_cell_of_water_that_waits_changes_the_hash() {
        let sim = Sim::new(
            1,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        // Far from every chunk that is hashed.
        let at = [9_000, 5, -7_000];
        let waits = |stratum, due, at| Some(Waiting { stratum, due, at });
        let mut seen = Vec::new();
        for waiting in [
            None,
            waits(Stratum::Moving, Some(9), at),
            waits(Stratum::Standing, Some(9), at),
            waits(Stratum::Moving, Some(10), at),
            waits(Stratum::Moving, Some(9), [at[0], at[1] + 1, at[2]]),
            waits(Stratum::Moving, None, at),
            waits(Stratum::Standing, None, at),
        ] {
            let mut world = World::with_seed(1);
            if let Some(waiting) = waiting {
                world.fluids_mut().wait(waiting);
            }
            let hash = WorldHash::compute(&sim, &world, &region(), blocks(), 1);
            assert!(!seen.contains(&hash), "{waiting:?} hashes as another");
            seen.push(hash);
        }
    }

    #[test]
    fn region_order_in_the_caller_does_not_matter() {
        let world = World::with_seed(2);
        let sim = Sim::new(
            2,
            Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
        );
        let forward = region();
        let mut reversed = forward.clone();
        reversed.reverse();
        assert_eq!(
            WorldHash::compute(&sim, &world, &forward, blocks(), 1),
            WorldHash::compute(&sim, &world, &reversed, blocks(), 1),
        );
    }

    #[test]
    fn world_hash_is_independent_of_worker_count() {
        let world = World::with_seed(3);
        let big_region: Vec<ChunkCoord> = (-3..=3)
            .flat_map(|x| {
                (0..=1).flat_map(move |y| (-3..=3).map(move |z| ChunkCoord::new(x, y, z)))
            })
            .collect();
        let one = hash_region(&world, &big_region, blocks(), 1);
        let many = hash_region(&world, &big_region, blocks(), 8);
        assert_eq!(
            one, many,
            "chunk-hash result must not depend on worker count"
        );
    }
}
