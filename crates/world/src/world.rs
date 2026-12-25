//! Terrain generation + player edits.
//!
//! The base world is a deterministic function of position, so any chunk is
//! generated on demand from its [`ChunkCoord`] alone. On top of that sits a small
//! **edit overlay** — blocks the player has placed or broken — so
//! [`WorldSnapshot::chunk_at`] returns terrain *plus* edits.
//!
//! A [`World`] is a plain value that owns its overlay (`ARCHITECTURE.md` Rule 2):
//! there is no global, so a process can hold several worlds and tests are
//! independent of each other. Meshing workers read a world through a
//! [`WorldSnapshot`] rather than reaching for shared mutable state -- see
//! [`World::snapshot`] and [`World::set_block`] on what a snapshot shares with
//! the world it was taken from, and what an edit copies while one is held.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use cubara_voxel::{BlockId, Chunk, ChunkCoord, NodeChunk};

use crate::block_entity::{BlockEntities, BlockEntity, Chest, Furnace};
use crate::chunk_state::{ChunkStates, Woken};
use crate::due::DueList;
use crate::fluid::{self, FluidQueue};
use crate::node::NodeKey;
use crate::region::region_of;
use crate::worldgen::{TerrainBlocks, TreeSite, WorldGen};

/// The seed [`World::new`] uses -- a fixed constant, so callers that don't
/// need a *specific* seed (most tests, the benches, and the live game, which
/// has no "new game" seed picker yet) still get fully deterministic terrain
/// without threading a seed through call sites that have no business
/// choosing one. [`World::with_seed`] is the escape hatch for the ones that
/// do -- a future new-game flow, save/load (§7.2's `seed` header field), and
/// tests that want a specific, named seed.
#[allow(clippy::unusual_byte_groupings)] // grouped to spell "seed" / "coffee", not by nibble
pub const DEFAULT_SEED: u64 = 0x005E_ED00_00C0_FFEE;

/// How many chunk-layers above and below the player the simulation follows
/// (`PHASE2_ARCHITECTURE.md` §11.4).
///
/// The world has no height limit, so this band moves with the player exactly as
/// the horizontal radius does. Kept small for the same reason the horizontal one
/// is: simulation is the expensive part, and dormancy is what makes a big world
/// affordable.
const SIM_VERTICAL_CHUNK_RADIUS: i32 = 2;

/// The region an edit is filed under: save/load's region
/// ([`crate::region::region_of`], 32 chunks a side, 512 blocks), reused
/// rather than a second notion of "nearby" (issue #387 decision 3).
pub type RegionKey = (i32, i32, i32);

/// One chunk's edits: the block placed at each edited cell, by the cell's number
/// in its chunk ([`ChunkCoord::local_index`]), ascending.
///
/// A sorted list and not a map: a chunk has 4,096 cells at most, and this is what
/// an edit copies while a snapshot is held.
pub type ChunkEdits = Vec<(u16, BlockId)>;

/// One region's edits, by chunk, each chunk's behind its own `Arc`.
pub type RegionEdits = BTreeMap<ChunkCoord, Arc<ChunkEdits>>;

/// Every edit in the world, filed by region and by chunk, each region's and each
/// chunk's behind an `Arc` -- **structural sharing** (issue #387 decision 3).
///
/// A [`WorldSnapshot`] holds the same `Arc`s the [`World`] does. Editing while
/// one is held copies the outer map (one entry per edited region), the one
/// region's list of chunks, and the edits of the one chunk the edit lands in;
/// everything else stays shared. A region's edits used to be one map, and a
/// flood fills a region with a hundred thousand of them: every step of the water
/// copied them all, in the frame, for as long as a mesh job held a snapshot
/// (`docs/WATER_FLOW.md` §6.5).
///
/// Both maps are `BTreeMap`s and a chunk's list is sorted, so iteration is a
/// total order fixed by the positions alone (Rule 1): regions ascending, chunks
/// ascending within each, cells ascending within each. No region and no chunk is
/// filed empty, so two maps with the same edits are equal however they came by
/// them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditMap {
    regions: BTreeMap<RegionKey, Arc<RegionEdits>>,
}

impl EditMap {
    /// The region `pos` is filed under.
    pub fn region_key(pos: [i32; 3]) -> RegionKey {
        region_of(ChunkCoord::from_block(pos[0], pos[1], pos[2]))
    }

    /// The edits of `chunk`, or none.
    pub fn chunk(&self, chunk: ChunkCoord) -> &[(u16, BlockId)] {
        self.regions
            .get(&region_of(chunk))
            .and_then(|region| region.get(&chunk))
            .map_or(&[], |edits| edits.as_slice())
    }

    /// The edit at `pos`, if any.
    pub fn get(&self, pos: &[i32; 3]) -> Option<&BlockId> {
        let edits = self.chunk(ChunkCoord::from_block(pos[0], pos[1], pos[2]));
        let at = edits.binary_search_by_key(&ChunkCoord::local_index(*pos), |&(cell, _)| cell);
        at.ok().map(|at| &edits[at].1)
    }

    /// Record `block` at `pos`, copying what a snapshot still shares of its
    /// region and its chunk first. Returns what was there.
    pub fn insert(&mut self, pos: [i32; 3], block: BlockId) -> Option<BlockId> {
        let chunk = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
        let region = self.regions.entry(region_of(chunk)).or_default();
        let edits = Arc::make_mut(region).entry(chunk).or_default();
        let edits = Arc::make_mut(edits);
        let cell = ChunkCoord::local_index(pos);
        match edits.binary_search_by_key(&cell, |&(cell, _)| cell) {
            Ok(at) => Some(std::mem::replace(&mut edits[at].1, block)),
            Err(at) => {
                edits.insert(at, (cell, block));
                None
            }
        }
    }

    /// Take the edit at `pos` away: what is there is the generator's again.
    /// Returns what was there.
    pub fn remove(&mut self, pos: &[i32; 3]) -> Option<BlockId> {
        let was = *self.get(pos)?;
        let chunk = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
        if self.chunk(chunk).len() == 1 {
            self.clear_chunk(chunk);
            return Some(was);
        }
        let region = self.regions.get_mut(&region_of(chunk))?;
        let edits = Arc::make_mut(Arc::make_mut(region).get_mut(&chunk)?);
        let cell = ChunkCoord::local_index(*pos);
        edits.retain(|&(edited, _)| edited != cell);
        Some(was)
    }

    /// Take every edit of `chunk` away. Returns how many there were.
    pub fn clear_chunk(&mut self, chunk: ChunkCoord) -> usize {
        let edits = self.chunk(chunk).len();
        if edits > 0 {
            let key = region_of(chunk);
            let region = self.regions.get_mut(&key).map(Arc::make_mut);
            if let Some(region) = region {
                region.remove(&chunk);
                if region.is_empty() {
                    self.regions.remove(&key);
                }
            }
        }
        edits
    }

    /// How many edits there are, over every region.
    pub fn len(&self) -> usize {
        self.chunks().map(|(_, edits)| edits.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    /// Every edit: regions ascending, then chunks, then cells.
    pub fn iter(&self) -> impl Iterator<Item = ([i32; 3], BlockId)> + '_ {
        self.chunks()
            .flat_map(|(chunk, edits)| placed_edits(chunk, edits))
    }

    /// Every edited chunk with its edits: regions ascending, chunks ascending
    /// within each.
    pub fn chunks(&self) -> impl Iterator<Item = (ChunkCoord, &Arc<ChunkEdits>)> {
        let regions = self.regions.values();
        regions.flat_map(|region| region.iter().map(|(chunk, edits)| (*chunk, edits)))
    }

    /// Each region's map, with its key, ascending -- so a test can check
    /// which ones an edit copied (`Arc::ptr_eq`) and which it left shared.
    pub fn regions(&self) -> impl Iterator<Item = (RegionKey, &Arc<RegionEdits>)> {
        self.regions.iter().map(|(k, r)| (*k, r))
    }

    /// Every edited chunk in the box of chunks `lo..hi` (exclusive on every
    /// axis), in the order of [`chunks`](Self::chunks): those of one column from
    /// the lowest up, which is what daylight falls through. Only the regions the
    /// box overlaps are looked at, however many edits lie in others.
    pub fn chunks_in(
        &self,
        lo: ChunkCoord,
        hi: ChunkCoord,
    ) -> impl Iterator<Item = (ChunkCoord, &Arc<ChunkEdits>)> {
        let empty = lo.x >= hi.x || lo.y >= hi.y || lo.z >= hi.z;
        let first = region_of(lo);
        let last = region_of(ChunkCoord::new(hi.x - 1, hi.y - 1, hi.z - 1));
        let regions = &self.regions;
        let regions = (!empty)
            .then_some((first.0, i32::MIN, i32::MIN)..=(last.0, i32::MAX, i32::MAX))
            .into_iter()
            .flat_map(move |range| regions.range(range))
            .filter(move |(k, _)| {
                (first.1..=last.1).contains(&k.1) && (first.2..=last.2).contains(&k.2)
            });
        // Chunks are ordered by x first, so a region's are one range and a look at
        // the other two.
        let [from, to] = [lo.x, hi.x].map(|x| ChunkCoord::new(x, i32::MIN, i32::MIN));
        regions
            .flat_map(move |(_, region)| region.range(from..to))
            .filter(move |(c, _)| (lo.y..hi.y).contains(&c.y) && (lo.z..hi.z).contains(&c.z))
            .map(|(chunk, edits)| (*chunk, edits))
    }

    /// Whether any edit lies in the box of blocks `lo..hi` (exclusive on every
    /// axis).
    pub fn any_in_box(&self, lo: [i32; 3], hi: [i32; 3]) -> bool {
        self.in_box(lo, hi, |_| true).next().is_some()
    }

    /// The edits in that box whose block is `wanted`, chunk by chunk. The block is
    /// asked before the place: somebody looks for a few plants every frame, and a
    /// flood may fill the box.
    pub fn in_box<'a>(
        &'a self,
        lo: [i32; 3],
        hi: [i32; 3],
        wanted: impl Fn(BlockId) -> bool + Copy + 'a,
    ) -> impl Iterator<Item = ([i32; 3], BlockId)> + 'a {
        let first = ChunkCoord::from_block(lo[0], lo[1], lo[2]);
        let last = ChunkCoord::from_block(hi[0] - 1, hi[1] - 1, hi[2] - 1);
        let past = ChunkCoord::new(last.x + 1, last.y + 1, last.z + 1);
        self.chunks_in(first, past)
            .flat_map(move |(chunk, edits)| {
                let wanted = edits.iter().filter(move |&&(_, block)| wanted(block));
                wanted.map(move |&(cell, block)| (chunk.block_at_index(cell), block))
            })
            .filter(move |(p, _)| (0..3).all(|i| (lo[i]..hi[i]).contains(&p[i])))
    }
}

/// `chunk`'s `edits`, each at its place in the world.
pub fn placed_edits(
    chunk: ChunkCoord,
    edits: &[(u16, BlockId)],
) -> impl Iterator<Item = ([i32; 3], BlockId)> + '_ {
    let at = move |&(cell, block): &(u16, BlockId)| (chunk.block_at_index(cell), block);
    edits.iter().map(at)
}

/// What a reader of the world needs and nothing more: the terrain generator
/// and the edit overlay (issue #387 decision 2). Block entities and chunk
/// states are the simulation's, and nothing that meshes reads them.
///
/// **The one implementation of every read** (Rule 5): [`World`] derefs to the
/// snapshot of itself, so `world.node_at(..)` and `snapshot.node_at(..)` are
/// the same function on the same kind of value. A mesh job holds an
/// `Arc<WorldSnapshot>` taken by [`World::snapshot`]: a copy of the seed and a
/// reference count, whatever the world's history. It is immutable -- an edit
/// made after it was taken is not in it, by design: a job meshes the world
/// as it was when the node was requested, and the edit's own re-mesh
/// requests the node again with a newer snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldSnapshot {
    pub(crate) worldgen: WorldGen,
    /// Shared with the world this was taken from until the next edit to a
    /// region copies that region (see [`EditMap`]).
    edits: Arc<EditMap>,
}

/// Deterministic terrain source, overlaid with player [edits](World::set_block).
///
/// **What a clone costs**, as of issue #387: the block entities and chunk
/// states in full, the edit overlay by reference (one `Arc`), the seed, and a
/// bump of [`clone_generation`]. Before #387 it also copied every edit, and
/// `Arc::make_mut` in the tick paid that clone whenever a mesh job held the
/// `Arc<World>` -- which is why mesh jobs now hold a [`WorldSnapshot`]
/// instead, and why nothing should hold an `Arc<World>` across a tick.
/// [`clone_generation`] counts the clones so a bench can print them; it is a
/// field, not a static (Rule 2), and it is **not** part of equality or the
/// world hash -- how often a world happened to be copied is not world state.
///
/// [`clone_generation`]: Self::clone_generation
#[derive(Debug, Eq)]
pub struct World {
    /// The terrain and the edits -- what a reader sees. `World` derefs to
    /// it, so its methods are this type's.
    terrain: WorldSnapshot,
    /// Blocks that own state over time, by world position
    /// (`PHASE2_ARCHITECTURE.md` §7). `BTreeMap` for the same reason the
    /// edits are one; see [`crate::block_entity`] for why they live beside
    /// the edits rather than on the chunk.
    block_entities: BlockEntities,
    /// What will happen, and when (`docs/SEASONS.md` §8.1): the world's own
    /// list, not a chunk's. See [`crate::due`].
    due: DueList,
    /// The cells the water's rule still has to ask (`docs/WATER_FLOW.md` §6.1).
    /// Behind an `Arc`, as the edits are: a flood has tens of thousands.
    fluids: Arc<FluidQueue>,
    /// Where each chunk is in its simulation lifecycle
    /// (`PHASE2_ARCHITECTURE.md` §11). Sparse: a chunk with no entry is
    /// `Generated`, which is what an untouched chunk is.
    chunk_states: ChunkStates,
    /// How many clones separate this value from the `World::new` it descends
    /// from: a clone's is its source's plus one. Instrumentation for issue
    /// #387 -- see the type's doc comment.
    clone_generation: u64,
}

/// Hand-written so the clone can count itself; otherwise field by field what
/// `derive(Clone)` would do.
impl Clone for World {
    fn clone(&self) -> Self {
        Self {
            terrain: self.terrain.clone(),
            block_entities: self.block_entities.clone(),
            due: self.due.clone(),
            fluids: self.fluids.clone(),
            chunk_states: self.chunk_states.clone(),
            clone_generation: self.clone_generation + 1,
        }
    }
}

/// Everything but [`World::clone_generation`]: a world and its clone are the
/// same world.
impl PartialEq for World {
    fn eq(&self, other: &Self) -> bool {
        self.terrain == other.terrain
            && self.block_entities == other.block_entities
            && self.due == other.due
            && self.fluids == other.fluids
            && self.chunk_states == other.chunk_states
    }
}

/// Every read of terrain and edits is [`WorldSnapshot`]'s (Rule 5); a `World`
/// is one of those plus the state only the simulation owns.
impl Deref for World {
    type Target = WorldSnapshot;

    fn deref(&self) -> &WorldSnapshot {
        &self.terrain
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// An unedited world with the default seed (see [`DEFAULT_SEED`]).
    pub fn new() -> Self {
        Self::with_seed(DEFAULT_SEED)
    }

    /// An unedited world with a specific seed.
    pub fn with_seed(seed: u64) -> Self {
        Self::with_worldgen(WorldGen::new(seed))
    }

    /// An unedited world over the old land of the picture tests
    /// ([`WorldGen::over_test_land`]).
    #[cfg(feature = "test-land")]
    pub fn over_test_land(seed: u64) -> Self {
        Self::with_worldgen(WorldGen::over_test_land(seed))
    }

    /// An unedited world over `maps` of its seed, made elsewhere: the client's
    /// world shares the server's maps instead of making its own.
    pub fn with_maps(seed: u64, maps: Arc<crate::worldgen::map::maps::Maps>) -> Self {
        Self::with_worldgen(WorldGen::with_maps(seed, maps))
    }

    /// The land of the picture tests with the game's caves
    /// ([`WorldGen::with_cracks`]).
    #[cfg(feature = "test-land")]
    pub fn with_cracks(mut self) -> Self {
        self.terrain.worldgen = self.terrain.worldgen.with_cracks();
        self
    }

    fn with_worldgen(worldgen: WorldGen) -> Self {
        Self {
            terrain: WorldSnapshot {
                worldgen,
                edits: Arc::new(EditMap::default()),
            },
            block_entities: BlockEntities::new(),
            due: DueList::new(),
            fluids: Arc::default(),
            chunk_states: ChunkStates::new(),
            clone_generation: 0,
        }
    }

    /// The world as it is now, for a reader that outlives this call -- a mesh
    /// job on a worker thread. Costs a seed and a reference count, however
    /// many edits there are; see [`WorldSnapshot`].
    pub fn snapshot(&self) -> WorldSnapshot {
        self.terrain.clone()
    }

    /// How many times this world has been cloned along the way to this value
    /// (see the type's doc comment). A bench reads it before and after a run:
    /// the difference is the clones the run paid for.
    pub fn clone_generation(&self) -> u64 {
        self.clone_generation
    }

    /// An estimate of what a copy of the whole overlay weighs, in bytes: each
    /// edit's key and block (`12 + 2`), and each block entity's key and
    /// state. Chunk states are left out -- few, and not what #387 is about.
    /// Multiplied by [`clone_generation`](Self::clone_generation)'s rate, it
    /// is the `bytes/s` the benches print: what the tick used to copy per
    /// second, and what it would again if something held an `Arc<World>`.
    pub fn clone_bytes(&self) -> usize {
        const EDIT: usize = std::mem::size_of::<[i32; 3]>() + std::mem::size_of::<BlockId>();
        const ENTITY: usize = std::mem::size_of::<[i32; 3]>() + std::mem::size_of::<BlockEntity>();
        self.edit_count() * EDIT + self.block_entities.len() * ENTITY
    }

    /// Put `block` at world `(x, y, z)`, recording it in the edit overlay so
    /// future [`chunk_at`](WorldSnapshot::chunk_at) /
    /// [`is_solid_at`](WorldSnapshot::is_solid_at) reflect it. [`BlockId::AIR`]
    /// is a break. Returns the [`ChunkCoord`] that contains the block, so the
    /// caller can re-mesh it.
    ///
    /// **What this copies while a [`WorldSnapshot`] is held:** the outer map
    /// (one entry per edited region), the list of chunks of the one region the
    /// edit lands in, and the edits of its one chunk -- `Arc::make_mut` on each,
    /// so nothing is copied when no snapshot shares them (issue #387 decision
    /// 3). The snapshot keeps the old ones and does not see the edit.
    ///
    /// This took a `bool` until block 2.1c (#141). "Solid or not" was enough
    /// while breaking and placing were a debug affordance, but it cannot say
    /// *which* block -- so it could express neither "you broke an oak log, take
    /// an oak log" nor "place the stone you are holding", which is the loop
    /// block 2.1 exists to build.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, block: BlockId) -> ChunkCoord {
        Arc::make_mut(&mut self.terrain.edits).insert([x, y, z], block);
        ChunkCoord::from_block(x, y, z)
    }

    /// **An edit from outside the water's rule**: a block broken, placed, grown or
    /// commanded on tick `now`. Writes it as [`set_block`](Self::set_block) does, and
    /// has the water round it asked a step later whether it still stands and runs as it
    /// did (`docs/WATER_FLOW.md` §6.3).
    ///
    /// The rule itself writes with `set_block`, and so do loading and a client that is
    /// told of a change: what still waited comes with the world they copy.
    pub fn edit(
        &mut self,
        pos: [i32; 3],
        block: BlockId,
        now: u64,
        blocks: TerrainBlocks,
    ) -> ChunkCoord {
        let [x, y, z] = pos;
        if blocks.water_moves()
            && (blocks.is_water(block)
                || self.is_water_at(x, y, z, blocks)
                || self.water_may_be_near(pos, blocks))
        {
            self.fluids_mut().changed(pos, true, now);
        }
        self.set_block(x, y, z, block)
    }

    /// Turn every edit that is `from` into `to`; how many. For a save from
    /// before the two were told apart (`SEASONS.md` §8.4).
    pub fn rename_edits(&mut self, from: BlockId, to: BlockId) -> usize {
        let found: Vec<[i32; 3]> = self
            .edits()
            .filter(|&(_, block)| block == from)
            .map(|(pos, _)| pos)
            .collect();
        for pos in &found {
            self.set_block(pos[0], pos[1], pos[2], to);
        }
        found.len()
    }

    pub fn furnace_at(&self, pos: [i32; 3]) -> Option<&Furnace> {
        self.block_entities.get(&pos).and_then(BlockEntity::furnace)
    }

    /// The furnace at `pos`, for mutation. `None` for a chest.
    pub fn furnace_at_mut(&mut self, pos: [i32; 3]) -> Option<&mut Furnace> {
        match self.block_entities.get_mut(&pos) {
            Some(BlockEntity::Furnace(f)) => Some(f),
            _ => None,
        }
    }

    /// Whatever block entity stands at `pos`.
    pub fn block_entity_at(&self, pos: [i32; 3]) -> Option<&BlockEntity> {
        self.block_entities.get(&pos)
    }

    /// The chest at `pos`, if that is what stands there.
    pub fn chest_at(&self, pos: [i32; 3]) -> Option<&Chest> {
        self.block_entities.get(&pos).and_then(BlockEntity::chest)
    }

    /// The chest at `pos`, for mutation.
    pub fn chest_at_mut(&mut self, pos: [i32; 3]) -> Option<&mut Chest> {
        match self.block_entities.get_mut(&pos) {
            Some(BlockEntity::Chest(c)) => Some(c),
            _ => None,
        }
    }

    /// Give the block at `pos` a furnace's state. Called when one is placed.
    pub fn add_furnace(&mut self, pos: [i32; 3]) {
        let entry = self
            .block_entities
            .entry(pos)
            .or_insert_with(|| BlockEntity::Furnace(Furnace::default()));
        // One entity a position: a chest left behind by a block that was
        // replaced without being broken is not a furnace's.
        if entry.furnace().is_none() {
            *entry = BlockEntity::Furnace(Furnace::default());
        }
    }

    /// Give the block at `pos` an empty chest, unless it has one.
    pub fn add_chest(&mut self, pos: [i32; 3]) {
        let entry = self
            .block_entities
            .entry(pos)
            .or_insert_with(|| BlockEntity::Chest(Chest::default()));
        if entry.chest().is_none() {
            *entry = BlockEntity::Chest(Chest::default());
        }
    }

    /// Set the block entity at `pos` to exactly `furnace`, creating it if it is
    /// not there.
    ///
    /// **This is replication, not gameplay.** A client applying a
    /// `BlockEntity` message from the server (`RESEARCH_MULTIPLAYER.md` §8.3)
    /// is told what the furnace *is*, not what happened to it — it has no
    /// recipe book, no fuel table and no business deriving it. Nothing on the
    /// authoritative side should call this; that side goes through
    /// [`add_furnace`](Self::add_furnace) and [`furnace_at_mut`](Self::furnace_at_mut),
    /// which is where the rules live.
    pub fn put_furnace(&mut self, pos: [i32; 3], furnace: Furnace) {
        self.block_entities
            .insert(pos, BlockEntity::Furnace(furnace));
    }

    /// [`put_furnace`](Self::put_furnace) for whatever the server says stands
    /// at `pos`.
    pub fn put_block_entity(&mut self, pos: [i32; 3], entity: BlockEntity) {
        self.block_entities.insert(pos, entity);
    }

    /// Drop the block entity at `pos`, if any. Called when the block is broken;
    /// the caller spills what was in it.
    pub fn remove_block_entity(&mut self, pos: [i32; 3]) -> Option<BlockEntity> {
        self.block_entities.remove(&pos)
    }

    /// Every block entity, in position order. The order is load-bearing: it
    /// feeds the world-state hash (Rule 1).
    pub fn block_entities(&self) -> impl Iterator<Item = (&[i32; 3], &BlockEntity)> {
        self.block_entities.iter()
    }

    /// Every block-entity position, in order — what a tick loop iterates so it
    /// can mutate them one at a time without holding a borrow on the map.
    pub fn block_entity_positions(&self) -> Vec<[i32; 3]> {
        self.block_entities.keys().copied().collect()
    }

    /// The positions of the furnaces only, in order: the one kind of block
    /// entity that changes over time. A chest is passed over here by one
    /// comparison, so a world of a thousand chests ticks as one of none.
    pub fn furnace_positions(&self) -> Vec<[i32; 3]> {
        self.block_entities
            .iter()
            .filter(|(_, e)| matches!(e, BlockEntity::Furnace(_)))
            .map(|(p, _)| *p)
            .collect()
    }

    /// The list of what will happen (`SEASONS.md` §8.1).
    pub fn due(&self) -> &DueList {
        &self.due
    }

    /// The list, for mutation: the server is the only writer.
    pub fn due_mut(&mut self) -> &mut DueList {
        &mut self.due
    }

    /// The cells the water's rule still has to ask.
    pub fn fluids(&self) -> &FluidQueue {
        &self.fluids
    }

    /// Those cells, for mutation: the server is the only one that runs the water.
    pub fn fluids_mut(&mut self) -> &mut FluidQueue {
        Arc::make_mut(&mut self.fluids)
    }

    /// The chunk lifecycle table (§11).
    ///
    pub fn chunk_states(&self) -> &ChunkStates {
        &self.chunk_states
    }

    /// Bring the simulation radius up to date around `centre` at tick `now`.
    ///
    /// Chunks inside `radius` become Active; chunks outside it go Dormant,
    /// remembering `now`. Returns the chunks that just woke and how long each
    /// slept, so the caller can catch their contents up (§11.3) -- this type
    /// owns the lifecycle, not what lives inside a chunk.
    ///
    /// **Only chunks that already have a state, plus the ones now in range, are
    /// considered.** Walking every chunk that has ever existed would make the
    /// cost grow with explored area rather than with the radius, which is the
    /// opposite of what dormancy is for.
    pub fn update_simulation_radius(
        &mut self,
        centre: ChunkCoord,
        radius: i32,
        now: u64,
    ) -> Vec<Woken> {
        self.keep_simulating(&simulation_box(centre, radius), now)
    }

    /// Make exactly `want` the set of chunks this world simulates: wake every
    /// one of them, and put anything else that was awake to sleep.
    ///
    /// Block 2.16. `update_simulation_radius` is this with a box around a
    /// player, and it was the only way to say which chunks tick — which made
    /// "simulating" a property of *where somebody is standing*. A shard keeps a
    /// region active because it was given it, not because anyone is there, so
    /// the set has to be nameable directly (Rule 8: a shard owns a region, not
    /// "the" region).
    ///
    /// Ordered iteration: `want` is a `BTreeSet`, so the catch-up work happens
    /// in a defined sequence whatever order the caller built it in (Rule 1).
    pub fn keep_simulating(
        &mut self,
        want: &std::collections::BTreeSet<ChunkCoord>,
        now: u64,
    ) -> Vec<Woken> {
        // Sleep anything currently Active that is not wanted. Collected first:
        // `active()` borrows the table this then mutates.
        let leaving: Vec<ChunkCoord> = self
            .chunk_states
            .active()
            .filter(|c| !want.contains(c))
            .collect();
        for coord in leaving {
            self.chunk_states.sleep(coord, now);
        }

        let mut woken = Vec::new();
        for &coord in want {
            match self.chunk_states.wake(coord, now) {
                Some(w) if w.elapsed > 0 => woken.push(w),
                _ => {}
            }
        }
        woken
    }
}

/// The box of chunks a player at `centre` keeps simulating.
pub fn simulation_box(centre: ChunkCoord, radius: i32) -> std::collections::BTreeSet<ChunkCoord> {
    let mut want = std::collections::BTreeSet::new();
    for x in (centre.x - radius)..=(centre.x + radius) {
        for z in (centre.z - radius)..=(centre.z + radius) {
            for y in (centre.y - SIM_VERTICAL_CHUNK_RADIUS)..=(centre.y + SIM_VERTICAL_CHUNK_RADIUS)
            {
                want.insert(ChunkCoord::new(x, y, z));
            }
        }
    }
    want
}

impl WorldSnapshot {
    /// The generated ground's height at a column, in blocks -- before caves,
    /// trees and edits.
    pub fn surface_height(&self, x: i32, z: i32) -> i32 {
        self.worldgen.surface_height(x, z)
    }

    /// [`WorldGen::cell_surface_height`]: the ground height a cell of `step`
    /// blocks is judged against.
    pub fn cell_surface_height(&self, x: i32, z: i32, step: i32) -> i32 {
        self.worldgen.cell_surface_height(x, z, step)
    }

    /// [`WorldGen::cell_envelope`]: the highest column top over a cell of
    /// `step` blocks, what a coarse node drawn late rises to (issue #423).
    pub fn cell_envelope(&self, x: i32, z: i32, step: i32) -> i32 {
        self.worldgen.cell_envelope(x, z, step.max(1))
    }

    /// [`WorldGen::cell_floor`]: the lowest column top over a cell of
    /// `step` blocks, what a late node's tree is swept down to (issue #423).
    pub fn cell_floor(&self, x: i32, z: i32, step: i32) -> i32 {
        self.worldgen.cell_floor(x, z, step.max(1))
    }

    /// [`WorldGen::column`]: the generated column at `(x, z)` -- its surface,
    /// and the highest block of ground the sky sees in it. Before trees and
    /// edits.
    pub fn column(&self, x: i32, z: i32) -> crate::worldgen::Column {
        self.worldgen.column(x, z)
    }

    /// The maps of this world's seed, shared with every clone.
    pub fn maps(&self) -> &Arc<crate::worldgen::map::maps::Maps> {
        self.worldgen.maps()
    }

    /// Make the regions the generation of `node` reads (its square and the
    /// trees' reach round it), so that a worker starting it never makes one
    /// in the middle of its job: [`crate::worldgen::map::maps::Maps::prepare`],
    /// at the width of the node's cells.
    pub fn prepare_node(&self, node: crate::node::NodeKey) {
        const AROUND: i32 = 64;
        let [x, _, z] = node.world_origin();
        let w = 16 * node.extent_chunks();
        self.worldgen.prepare(
            [x - AROUND, z - AROUND],
            [x + w + AROUND, z + w + AROUND],
            node.extent_chunks(),
        );
    }

    /// **This snapshot for one node's job**: its ground fitted once for
    /// everything the job reads -- the node's own columns, the ring the morph
    /// and the border faces look at (`morph::PAD` cells of the node's own
    /// width), the parent's cells those round down to -- instead of once a
    /// column each, and each of its columns worked out once however many of
    /// them ask ([`WorldGen::remembering`]). A column outside is answered as
    /// ever, so the area is a speed and never a result; a job's inner readers
    /// that ask inside it ([`WorldGen::tiled`]) reuse it.
    pub fn tiled_for(&self, node: crate::node::NodeKey) -> WorldSnapshot {
        self.over_ground(self.ground_for(node, 0), node)
    }

    /// The generator a job for `node` works with ([`tiled_for`](Self::tiled_for)),
    /// good for every node of its level over the same `2^share` by `2^share`
    /// nodes of columns. It knows nothing of a node's height or of an edit, so
    /// they may all work with one ([`crate::mesh::JobCache`]).
    pub(crate) fn ground_for(&self, node: crate::node::NodeKey, share: u32) -> crate::WorldGen {
        let w = node.extent_chunks();
        let side = (16 * w) << share;
        let [x, z] = [node.pos[0], node.pos[2]].map(|p| (p >> share) * side);
        let around = (crate::morph::PAD + 3) * w + 16;
        self.worldgen
            .tiled(
                [x - around, z - around],
                [x + side + around, z + side + around],
            )
            .remembering()
    }

    /// This snapshot for `node`'s job over `ground`: one of its own
    /// generator's ([`ground_for`](Self::ground_for)).
    pub(crate) fn over_ground(
        &self,
        ground: crate::WorldGen,
        node: crate::node::NodeKey,
    ) -> WorldSnapshot {
        debug_assert!(Arc::ptr_eq(ground.maps(), self.worldgen.maps()));
        // The blocks of level 0 that such a job looks at: a node's own, and those
        // round it where a neighbour may be drawn at that level
        // (`mesh::border_samples`).
        let worldgen = if node.level <= 1 {
            let (o, side) = (node.world_origin(), 16 * node.extent_chunks());
            ground.over_caves(o.map(|v| v - 1), o.map(|v| v + side))
        } else {
            ground
        };
        WorldSnapshot {
            worldgen,
            edits: Arc::clone(&self.edits),
        }
    }

    /// The maps the ground comes from.
    pub(crate) fn ground_maps(&self) -> &Arc<crate::map::maps::Maps> {
        self.worldgen.maps()
    }

    /// How many columns a job's snapshot ([`tiled_for`](Self::tiled_for)) has
    /// worked out, `None` for a snapshot that remembers none.
    #[cfg(test)]
    pub(crate) fn columns_worked_out(&self) -> Option<usize> {
        self.worldgen.columns_worked_out()
    }

    /// The seed this world's terrain is generated from.
    pub fn seed(&self) -> u64 {
        self.worldgen.seed()
    }

    /// How many blocks the player has placed or broken.
    pub fn edit_count(&self) -> usize {
        self.edits.len()
    }

    /// Every edited chunk with its edits (see [`EditMap::chunks`]).
    pub fn edited_chunks(&self) -> impl Iterator<Item = (ChunkCoord, &Arc<ChunkEdits>)> {
        self.edits.chunks()
    }

    /// Those of them in the box of chunks `lo..hi` (see [`EditMap::chunks_in`]).
    pub fn edited_chunks_in(
        &self,
        lo: ChunkCoord,
        hi: ChunkCoord,
    ) -> impl Iterator<Item = (ChunkCoord, &Arc<ChunkEdits>)> {
        self.edits.chunks_in(lo, hi)
    }

    /// Each region's edits, with its key, ascending (see [`EditMap::regions`]).
    pub fn edit_regions(&self) -> impl Iterator<Item = (RegionKey, &Arc<RegionEdits>)> {
        self.edits.regions()
    }

    /// Whether the block at world coordinates `(x, y, z)` is solid — a player edit if
    /// one exists there, otherwise the terrain. Samples a single block without
    /// generating a whole chunk; the primitive [`raycast`](crate::raycast) queries
    /// the world through this.
    /// Takes `blocks` because trees are solid and a tree is made of specific
    /// ids (block 2.3a): the density field alone cannot answer this any more.
    pub fn is_solid_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> bool {
        match self.edits.get(&[x, y, z]) {
            // Solidity is derived from the recorded block rather than stored
            // beside it: one source of truth, so an edit cannot be solid here
            // and air three lines down in `block_at`. Anything that is not air
            // or water is solid (`TerrainBlocks::is_solid`, issue #340
            // decision 6) -- this crate has no registry to ask, deliberately
            // (the caller owns that, see `chunk_at`), and water is the one
            // block that is not solid.
            Some(&block) => blocks.is_solid(block),
            None => self.worldgen.is_solid_with_trees(x, y, z, blocks),
        }
    }

    /// The plants within `radius` blocks of `centre` (a cube), by position:
    /// what the props pass is handed (`SEASONS.md` §8.2).
    pub fn plants_near(
        &self,
        centre: [i32; 3],
        radius: i32,
        blocks: TerrainBlocks,
    ) -> Vec<[i32; 3]> {
        if blocks.plant == BlockId::AIR {
            return Vec::new();
        }
        let lo = centre.map(|c| c - radius);
        let hi = centre.map(|c| c + radius + 1);
        let plants = self.edits.in_box(lo, hi, move |b| blocks.is_plant(b));
        let mut plants: Vec<[i32; 3]> = plants.map(|(p, _)| p).collect();
        plants.sort_unstable();
        plants
    }

    /// Whether the block at `(x, y, z)` is a plant ([`TerrainBlocks::is_plant`]):
    /// only ever an edit, since the land makes none.
    pub fn is_plant_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> bool {
        self.edits
            .get(&[x, y, z])
            .is_some_and(|&block| blocks.is_plant(block))
    }

    /// Whether the block at world coordinates `(x, y, z)` is water (issue
    /// #343 decision 1): a player edit if one exists there, otherwise the
    /// terrain -- the same two steps as [`is_solid_at`](Self::is_solid_at),
    /// and the same answer as `blocks.is_water(block_at(..))` without working
    /// out what a block that is not water is made of
    /// (`is_water_at_is_block_at_being_water`). **The one query** a player's
    /// "in water" (its box overlaps a water cell) and "under water" (its
    /// eye's cell is water) are both asked through.
    pub fn is_water_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> bool {
        match self.edits.get(&[x, y, z]) {
            Some(&block) => blocks.is_water(block),
            None => self.worldgen.generated_water([x, y, z], blocks).is_some(),
        }
    }

    /// Whether there may be water, a player's or the generator's own, in a block that an
    /// edit of the block `pos` can matter to. What the rule makes of a cell that reads
    /// `pos` comes from water beside that cell, and so from no farther off than the rule
    /// reads. **Asked before anything is scheduled**, so that digging in a desert costs
    /// the columns of these few blocks and nothing more.
    pub(crate) fn water_may_be_near(&self, pos: [i32; 3], blocks: TerrainBlocks) -> bool {
        const FAR: i32 = fluid::READS;
        let [x, y, z] = pos;
        let lo = [x - FAR, y - 1, z - FAR];
        let past = [x + FAR + 1, y + 2, z + FAR + 1];
        let poured = || self.edits.in_box(lo, past, |block| blocks.is_water(block));
        poured().next().is_some()
            || self
                .worldgen
                .has_water_over([lo[0], lo[2]], [past[0] - 1, past[2] - 1], lo[1])
    }

    /// The edits of `chunk`, or none.
    pub(crate) fn chunk_edits(&self, chunk: ChunkCoord) -> &[(u16, BlockId)] {
        self.edits.chunk(chunk)
    }

    /// [`WorldGen::cell_ground`]: the level-0 columns a coarse cell covers and
    /// the top it draws -- what [`certainly_solid_at_v`](Self::certainly_solid_at_v)
    /// judges a cell of a coarse neighbour by.
    pub fn cell_ground(&self, x: i32, z: i32, step: i32) -> crate::worldgen::CellGround {
        self.worldgen.cell_ground(x, z, step)
    }

    /// Whether level 0 *certainly* draws the block at `(x, y, z)` solid,
    /// given its column's `surface` height -- for deciding what may be
    /// hidden, where "not sure" must come out as "no".
    ///
    /// Level 0 is the real world as far as edits go: a dug-out block is air,
    /// and treating it as rock would hide the hole. **Without trees**: a
    /// tree only ever makes a block more solid, so leaving it out can only
    /// keep a face that could have gone, never drop one that is needed. It
    /// is what makes this cheap -- finding the trees near a block costs more
    /// than the terrain.
    pub fn certainly_solid_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        surface: i32,
        blocks: TerrainBlocks,
    ) -> bool {
        if let Some(&block) = self.edits.get(&[x, y, z]) {
            return blocks.is_solid(block);
        }
        self.worldgen.solid_on(x, y, z, surface)
    }

    /// Whether a node of the coarse `level` draws block row `y` of `cell`
    /// solid -- what `border_samples` (`cubara_world::mesh`) asks of a
    /// coarse neighbour. The generator alone, as [`node_at`](Self::node_at)
    /// builds a coarse node: an edit is not in it.
    ///
    /// `y` is **a block row**: the node is drawn cut off at the cell's top,
    /// whatever rows it stores (issue #423;
    /// [`WorldGen::cell_draws_solid`]). `cell` is the cell of `level` that
    /// holds the block ([`cell_ground`](Self::cell_ground)).
    pub fn certainly_solid_at_v(
        &self,
        y: i32,
        level: u32,
        cell: &crate::worldgen::CellGround,
    ) -> bool {
        debug_assert!(
            level >= 1 && cell.w == 1 << level,
            "a cell of level {level}"
        );
        let v = crate::node::NodeKey::new(level, [0, 0, 0]).cell_height_blocks();
        self.worldgen.cell_draws_solid(cell, y, v)
    }

    /// Whether a node of the coarse `level` holds water at block row `y` of
    /// `cell`, where [`certainly_solid_at_v`](Self::certainly_solid_at_v)
    /// says it does not draw the block solid
    /// ([`WorldGen::cell_holds_water`]): what `cubara_world::mesh` asks of a
    /// coarse neighbour to know where a node's water goes on past its
    /// border (issue #341). The generator alone, like the node.
    pub fn water_at_v(&self, y: i32, level: u32, cell: &crate::worldgen::CellGround) -> bool {
        debug_assert!(
            level >= 1 && cell.w == 1 << level,
            "a cell of level {level}"
        );
        let v = crate::node::NodeKey::new(level, [0, 0, 0]).cell_height_blocks();
        crate::worldgen::WorldGen::cell_holds_water(cell, y, v)
    }

    /// Cast a ray through the world (terrain + edits) and return the first solid
    /// block hit (see [`raycast`](crate::raycast)) — the basis for targeting a block
    /// to break/place.
    pub fn raycast(
        &self,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        blocks: TerrainBlocks,
    ) -> Option<crate::RayHit> {
        // A plant stops the ray, so it can be aimed at and dug; it does not stop
        // a body (`is_solid_at`).
        crate::raycast(origin, dir, max_dist, |b| {
            self.is_solid_at(b[0], b[1], b[2], blocks) || self.is_plant_at(b[0], b[1], b[2], blocks)
        })
    }

    /// Generate the chunk at `coord` from terrain overlaid with any player edits, or
    /// `None` if it ends up with no solid blocks. Unedited terrain comes from this
    /// world's [`WorldGen`] (seeded noise + caves, block 1.5), layered by depth
    /// below the surface into `blocks.grass`/`soil`/`stone` -- but the caller
    /// supplies which ids those are (resolved from its own loaded registry by
    /// name, e.g. `registry.id_of("cubara:grass")`) rather than this crate
    /// assuming fixed numbers. `BlockId`s are assigned by sorted name per
    /// registry (§3.4), so a hardcoded id here would silently mean a different
    /// material -- or a `Sided` one with an entirely different look -- the moment
    /// the loaded registry's material set changed; that exact mismatch (id 1
    /// meaning `cubara:grass`, not `cubara:stone`, in the real 3-material
    /// registry) is what block 1.4b's per-face resolution surfaced.
    pub fn chunk_at(&self, coord: ChunkCoord, blocks: TerrainBlocks) -> Option<Chunk> {
        let chunk = self.build_chunk(coord, blocks);
        (!chunk.is_empty()).then_some(chunk)
    }

    /// Like [`chunk_at`](Self::chunk_at), but always materializes the chunk
    /// -- never `None` for an empty one. Save/load (block 1.9) needs this
    /// for a *dirty* chunk that edits have carved down to nothing: writing
    /// it explicitly is how "edited to empty" is told apart from "never
    /// touched" on the next load, which `chunk_at`'s `None` can't express
    /// (it means both).
    pub fn edited_chunk_at(&self, coord: ChunkCoord, blocks: TerrainBlocks) -> Chunk {
        self.build_chunk(coord, blocks)
    }

    /// The LOD node's contents (`docs/PHASE1_ARCHITECTURE.md` §6, issue #38),
    /// as the one storage type every consumer reads (issue #327 decision 6:
    /// meshing, border sampling, and visibility links all take the same
    /// [`NodeChunk`] this returns) -- or `None` if its whole sampled volume
    /// ends up empty.
    ///
    /// A level-0 node is exactly a chunk, so it delegates to
    /// [`chunk_at`](Self::chunk_at) unchanged -- edit-aware, same as ever.
    /// A `level > 0` node calls [`WorldGen::generate_aniso`] directly: cells
    /// stay `2^level` blocks wide/deep on x/z (one node-lattice cell per
    /// chunk-width, as before) but only [`NodeKey::cell_height_blocks`]
    /// blocks tall on y (R1b, decisions 1-3) -- sampling that lattice
    /// natively rather than generating full resolution and downsampling
    /// (§6.2). It deliberately does **not** consult the edit overlay: §4
    /// already states LOD nodes "hold no voxel data at all... the far
    /// field is geometry, not a world you can edit," and block 1.9's
    /// save/load leans on the same principle (LOD nodes are never written
    /// to disk). A player's edit is only ever visible in the always-present
    /// full-resolution near field the ring schedule keeps around them.
    pub fn node_at(&self, node: NodeKey, blocks: TerrainBlocks) -> Option<NodeChunk> {
        if self.is_certainly_sky(node, blocks) {
            return None;
        }
        if node.level == 0 {
            return self
                .chunk_at(node.chunk_origin(), blocks)
                .map(NodeChunk::Uniform);
        }
        let chunk = self.worldgen.generate_aniso(
            node.world_origin(),
            node.extent_chunks(),
            node.cell_height_blocks(),
            blocks,
        );
        (!chunk.is_empty()).then_some(NodeChunk::Aniso(chunk))
    }

    /// Every tree `node`'s footprint grows, standing on its own drawn top
    /// (issue #332, R2 decision 1) -- empty at level 0, whose real voxel
    /// trees are grown by [`block_at`](crate::WorldGen::block_at) already.
    /// Delegates straight to [`WorldGen::node_trees`]: terrain never
    /// consults the edit overlay for LOD nodes (see [`node_at`](Self::node_at)'s
    /// doc comment), and neither does this.
    pub fn node_trees(&self, node: NodeKey, blocks: TerrainBlocks) -> Vec<TreeSite> {
        self.worldgen.node_trees(node, blocks)
    }

    /// Whether `node` lies wholly above anything the generator places and no
    /// edit is inside it -- in which case it is air, and generating 4,096 cells
    /// to find that out is the cost of having no height limit on what is drawn.
    pub(crate) fn is_certainly_sky(&self, node: NodeKey, blocks: TerrainBlocks) -> bool {
        let gen = &self.worldgen;
        self.is_sky_under(node, blocks, |min, max| Some(gen.surface_bound(min, max)))
    }

    /// [`is_certainly_sky`](Self::is_certainly_sky) by what is made already:
    /// `false` while a region it needs is not. It makes none and waits for
    /// none, so the visibility search may ask it of every node it comes by
    /// and walk on through the sky at once, where it used to stop at each
    /// node of it until a mesh worker had said that it is empty.
    pub fn is_known_sky(&self, node: NodeKey, blocks: TerrainBlocks) -> bool {
        let gen = &self.worldgen;
        self.is_sky_under(node, blocks, |min, max| gen.surface_bound_known(min, max))
    }

    /// **The lowest and the highest block the land may show over the columns of
    /// `node`**, by what is made already: from as deep as a coarse cell is
    /// carved under the lowest its ground can be, to the top of the tallest
    /// tree on the highest. All there is where a region is not made yet.
    pub fn known_land(&self, node: NodeKey, blocks: TerrainBlocks) -> (i32, i32) {
        let gen = &self.worldgen;
        self.land_under(node, blocks, |min, max| gen.surface_bound_known(min, max))
            .unwrap_or((i32::MIN, i32::MAX))
    }

    /// [`known_land`](Self::known_land) where the ground over an area lies
    /// within `bound`.
    fn land_under(
        &self,
        node: NodeKey,
        blocks: TerrainBlocks,
        bound: impl FnOnce([i32; 2], [i32; 2]) -> Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        let o = node.world_origin();
        let size = Chunk::SIZE as i32 * node.extent_chunks();
        // The lowest and highest the ground can be over the node's own columns,
        // from the maps' bound for that area (#350 decision 7); cheap against
        // the node's cells, and what a mountain's air above it is told apart by.
        let (low, high) = bound([o[0], o[2]], [o[0] + size - 1, o[2] + size - 1])?;
        let surface = |ground: i32| crate::SEA_LEVEL + ground.div_euclid(256);
        Some((
            WorldGen::lowest_shown_under(surface(low)),
            WorldGen::highest_generated_over(surface(high) + 1, blocks),
        ))
    }

    /// Whether `node` is air for certain where the ground over an area lies
    /// within `bound`; `false` where that is not known.
    fn is_sky_under(
        &self,
        node: NodeKey,
        blocks: TerrainBlocks,
        bound: impl FnOnce([i32; 2], [i32; 2]) -> Option<(i32, i32)>,
    ) -> bool {
        let floor = node.world_origin()[1];
        let land = self.land_under(node, blocks, bound);
        if land.is_none_or(|(_, top)| floor <= top) {
            return false;
        }
        !self.is_edited(node)
    }

    /// **The highest block that anything may stand at in the columns round `node`**, of
    /// level 0, and in its own: over it they are open air, and nobody has to look. All
    /// there is where a player has changed something there, or where this world is not
    /// `node`'s own ([`over_ground`](Self::over_ground)) and knows no bound of its water.
    pub(crate) fn highest_beside(&self, node: NodeKey, blocks: TerrainBlocks) -> i32 {
        let (o, size) = (node.world_origin(), Chunk::SIZE as i32);
        let water = self.worldgen.water_bound();
        if water == i32::MAX || (self.edits).any_in_box(o.map(|v| v - 1), o.map(|v| v + size + 1)) {
            return i32::MAX;
        }
        // (With the ground of a tree whose leaves reach into those columns.)
        let reach = 1 + blocks.oak.map_or(0, |oak| oak.canopy_radius);
        let [min, max] = [-reach, size - 1 + reach].map(|by| [o[0] + by, o[2] + by]);
        let (_, high) = self.worldgen.surface_bound(min, max);
        let surface = crate::SEA_LEVEL + high.div_euclid(256);
        if surface < crate::SEA_LEVEL && !self.worldgen.may_hold_rivers() {
            // On the bed of the sea nothing grows, and no river has a bank there.
            return water;
        }
        WorldGen::highest_generated_over(surface + 1, blocks).max(water)
    }

    /// Whether anything in the space of `node` is not as the generator made it.
    pub fn is_edited(&self, node: NodeKey) -> bool {
        let o = node.world_origin();
        let size = Chunk::SIZE as i32 * node.extent_chunks();
        self.edits
            .any_in_box(o, [o[0] + size, o[1] + size, o[2] + size])
    }

    fn build_chunk(&self, coord: ChunkCoord, blocks: TerrainBlocks) -> Chunk {
        self.chunk_with(coord, blocks, true)
    }

    /// The chunk at `coord` as it is before any player touches it: terrain
    /// **and structures** (trees), no edits.
    ///
    /// The one definition of "unedited" (Rule 5). [`build_chunk`] layers the
    /// edit overlay over exactly this, and [`load_chunk_edits`] diffs a loaded
    /// chunk against exactly this -- so a broken log, saved as air, differs
    /// from the tree that would grow there and is recorded as an edit instead
    /// of growing back after a reload.
    ///
    /// [`build_chunk`]: Self::build_chunk
    /// [`load_chunk_edits`]: World::load_chunk_edits
    pub fn unedited_chunk(&self, coord: ChunkCoord, blocks: TerrainBlocks) -> Chunk {
        self.chunk_with(coord, blocks, false)
    }

    fn chunk_with(&self, coord: ChunkCoord, blocks: TerrainBlocks, overlay_edits: bool) -> Chunk {
        let size = Chunk::SIZE as i32;
        // Resolved once for the whole chunk. Which trees can reach a voxel
        // depends only on its chunk column, so this is the hoist the structure
        // pass was designed around -- doing it per voxel instead costs nine
        // hashes 8,192 times over and takes radius-64 from ~3,500 FPS to ~500.
        let trees = blocks
            .oak
            .map(|_| self.worldgen.trees_near(coord.x, coord.z, blocks));

        // The terrain of the whole chunk at once: one tile, one river query for
        // its 16 x 16 columns (issue #354), not one per block.
        let terrain =
            self.worldgen
                .generate([coord.x * size, coord.y * size, coord.z * size], 1, blocks);
        let edits = if overlay_edits {
            self.edits.chunk(coord)
        } else {
            &[]
        };
        Chunk::from_fn(|lx, ly, lz| {
            let wx = coord.x * size + lx as i32;
            let wy = coord.y * size + ly as i32;
            let wz = coord.z * size + lz as i32;
            if !edits.is_empty() {
                let cell = ChunkCoord::local_index([wx, wy, wz]);
                if let Ok(at) = edits.binary_search_by_key(&cell, |&(cell, _)| cell) {
                    return edits[at].1;
                }
            }
            if let (Some(trees), Some(oak)) = (trees.as_ref(), blocks.oak) {
                if let Some(block) = self.worldgen.tree_block_at(trees, wx, wy, wz, oak) {
                    return block;
                }
            }
            terrain.get(lx, ly, lz)
        })
    }

    /// Every block edited away from what the terrain generates, in a fixed
    /// order: regions ascending, then chunks, then cells ([`EditMap`]).
    /// Fixed by the contents alone, never by insertion (Rule 1) -- but not
    /// plain position order any more, since #387 filed the edits by region.
    /// Nothing depends on that: [`dirty_chunks`](Self::dirty_chunks) sorts,
    /// the world hash reads chunks rather than this list, and a client that
    /// applies these one by one ends in the same world whatever their order,
    /// since no two name the same block.
    ///
    /// What a client's opening snapshot is made of
    /// (`RESEARCH_MULTIPLAYER.md` §8.3): terrain is a pure function of the seed
    /// and does not travel, so the whole difference between a freshly generated
    /// world and this one is right here.
    pub fn edits(&self) -> impl Iterator<Item = ([i32; 3], BlockId)> + '_ {
        self.edits.iter()
    }

    /// Whether an edit put water in `chunk`: water that runs, which is always
    /// an edit, for nothing generated runs yet (`docs/WATER_FLOW.md` step L6
    /// makes the first that does), or what a player poured, which may be the
    /// spring it runs from (`cubara_voxel::stream::spring`).
    pub fn water_was_put_in(
        &self,
        chunk: ChunkCoord,
        registry: &cubara_voxel::BlockRegistry,
    ) -> bool {
        let past = ChunkCoord::new(chunk.x + 1, chunk.y + 1, chunk.z + 1);
        let mut edits = self.edits.chunks_in(chunk, past).flat_map(|(_, e)| &**e);
        edits.any(|&(_, block)| registry.is_water(block))
    }

    /// Every chunk touched by at least one edit, in ascending order -- what
    /// save/load (block 1.9, §7.4) writes to disk; everything else
    /// regenerates from the seed instead. Derived from the edit overlay
    /// itself rather than tracked separately, so there is nothing to keep
    /// in sync: a chunk is dirty exactly when
    /// [`set_block`](World::set_block) has ever touched a voxel inside it.
    pub fn dirty_chunks(&self) -> Vec<ChunkCoord> {
        let mut coords: Vec<ChunkCoord> = self.edits.chunks().map(|(chunk, _)| chunk).collect();
        coords.sort();
        coords
    }

    /// The block at world `(x, y, z)`: a player edit if one exists there,
    /// otherwise this world's [`WorldGen`] at that position. Since #141 an
    /// edit carries the block it placed, so this is a plain lookup rather
    /// than a bool resolved to one fixed material.
    ///
    /// Kept as a per-cell method (not built from [`WorldGen::generate`],
    /// which knows nothing about edits) so `chunk_at`'s edit overlay stays a
    /// single per-cell lookup, matching how [`is_solid_at`](Self::is_solid_at)
    /// already does it -- not a second pass over `self.edits` per chunk.
    pub fn block_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> BlockId {
        match self.edits.get(&[x, y, z]) {
            Some(&block) => block,
            None => self
                .worldgen
                .block_at(x, y, z, blocks)
                .unwrap_or(BlockId::AIR),
        }
    }

    /// [`block_at`](Self::block_at) for who only asks what kind of thing stands
    /// there: rock that lies in layers is plain stone in the answer.
    pub(crate) fn unnamed_block_at(&self, p: [i32; 3], blocks: TerrainBlocks) -> BlockId {
        match self.edits.get(&p) {
            Some(&block) => block,
            None => self
                .worldgen
                .unnamed_block_at(p, blocks)
                .unwrap_or(BlockId::AIR),
        }
    }
}

impl World {
    /// Record `chunk`'s content at `coord` as edits, but only the voxels
    /// that actually differ from pure, edit-free generation -- save/load's
    /// (block 1.9) load path, reconstructing exactly the overlay entries a
    /// live session would have produced to reach this content, not "every
    /// voxel of a touched chunk" (which would also overwrite untouched
    /// grass/soil next to an edit with whatever the loaded chunk happens to
    /// show there -- itself just the regenerated value, but there's no
    /// reason to store it as an edit). Lossless for anything
    /// [`set_block`](Self::set_block) can produce -- and since #141 that is
    /// any block (and the one `unedited_chunk` it diffs against is the
    /// snapshot's, through `Deref`); it is
    /// *any* block, not just stone-or-air, because the overlay now records
    /// which one. The loaded voxel is written straight through rather than
    /// being flattened to a solid/air bool on the way in, which is what made
    /// the old version lossy for anything but stone.
    ///
    /// **It replaces what the world had for this chunk.** A chunk handed over
    /// whole (a shard's) is the answer: an edit left from before, in a cell that
    /// is the generator's again, would stand for ever.
    pub fn load_chunk_edits(&mut self, coord: ChunkCoord, chunk: &Chunk, blocks: TerrainBlocks) {
        let size = Chunk::SIZE as i32;
        let origin = [coord.x * size, coord.y * size, coord.z * size];
        let generated = self.unedited_chunk(coord, blocks);
        let edits = Arc::make_mut(&mut self.terrain.edits);
        edits.clear_chunk(coord);
        for lz in 0..Chunk::SIZE {
            for ly in 0..Chunk::SIZE {
                for lx in 0..Chunk::SIZE {
                    let loaded = chunk.get(lx, ly, lz);
                    let generated = generated.get(lx, ly, lz);
                    if loaded != generated {
                        let wx = origin[0] + lx as i32;
                        let wy = origin[1] + ly as i32;
                        let wz = origin[2] + lz as i32;
                        edits.insert([wx, wy, wz], loaded);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// #350 decisions 5 and 6: a node whose regions its worker prepared is
    /// read by whoever draws or ticks (columns, the surface, the sky test)
    /// without making a region in place.
    #[test]
    fn a_prepared_node_is_read_without_making_a_region() {
        let world = World::with_seed(21);
        let maps = world.maps();
        let node = crate::node::NodeKey::new(2, [40, 0, -30]);
        maps.follow([640.0, -480.0], [1.0, 0.0], 8_000.0);
        world.prepare_node(node);
        assert_eq!(maps.made_by_others(), 0, "the worker made them by the list");
        let [x0, _, z0] = node.world_origin();
        for k in 0..64 {
            let (x, z) = (x0 + k, z0 + (k * 5) % 64);
            world.surface_height(x, z);
            world.column(x, z);
            world.cell_surface_height(x, z, 4);
        }
        // The sky test's own read, of the node's square.
        let w = 16 * node.extent_chunks();
        maps.surface_bound([x0, z0], [x0 + w - 1, z0 + w - 1]);
        assert_eq!(
            maps.made_by_others(),
            0,
            "a read after the worker made a region"
        );
        // Not prepared, the same reads do make them: the check can fail.
        let cold = World::with_seed(21);
        cold.surface_height(x0, z0);
        assert!(cold.maps().made_by_others() > 0);
    }

    use crate::streaming;
    use crate::worldgen::OreSet;
    use cubara_voxel::{BlockRegistry, DropRule, Faces, Interact, Material, MeshContext, Shape};

    /// A registry with a single solid material -- air (0) plus one other
    /// material sorts to id 1, matching `BlockId::STONE`, which is what
    /// `World::chunk_at` actually assigns today. This crate's tests only need
    /// solid-vs-air, not texturing, so `layer_of` is a constant stub -- the
    /// real registry (from RON) and texture layers (from the block registry's
    /// texture names) both live with the app, in `cubara-render`.
    /// Skipping the sky must not skip what a player built in it.
    #[test]
    fn a_block_placed_high_in_the_sky_is_still_in_its_node() {
        let blocks = stone_blocks();
        let mut world = World::new();
        let high = [5, sky_over(&world, 5, -3), -3];
        let node =
            |level| NodeKey::containing(ChunkCoord::from_block(high[0], high[1], high[2]), level);
        assert!(
            world.node_at(node(0), blocks).is_none(),
            "empty sky is skipped"
        );

        world.set_block(high[0], high[1], high[2], blocks.stone);
        assert!(
            world.node_at(node(0), blocks).is_some(),
            "the placed block's chunk came back empty"
        );
        let beside = NodeKey::new(0, [node(0).pos[0] + 1, node(0).pos[1], node(0).pos[2]]);
        assert!(
            world.node_at(beside, blocks).is_none(),
            "the empty chunk beside it"
        );
    }

    /// **Sky is known where the regions are made, and only there**: asked
    /// before any is, the answer is no, and asking makes none -- the search
    /// asks it of thousands of nodes and may not wait. Once they are, it is
    /// [`WorldSnapshot::is_certainly_sky`], level for level, from the ground
    /// up; and a block placed in a node ends it.
    #[test]
    fn sky_is_known_where_the_regions_are_made_and_only_there() {
        let blocks = stone_blocks();
        let mut world = World::new();
        let (x, z) = (5, -3);
        let high = {
            // Another world of the same seed: this one has no region made.
            let asked = World::new();
            sky_over(&asked, x, z)
        };
        let at = |y: i32, level: u32| NodeKey::containing(ChunkCoord::from_block(x, y, z), level);
        for level in 0..4 {
            assert!(
                !world.is_known_sky(at(high, level), blocks),
                "level {level}"
            );
        }
        assert_eq!(world.maps().made_by_others(), 0, "asking made a region");
        let (mut sky, mut ground) = (0, 0);
        for level in 0..4 {
            for y in (-160..high + 400).step_by(16) {
                let certain = world.is_certainly_sky(at(y, level), blocks);
                assert_eq!(
                    world.is_known_sky(at(y, level), blocks),
                    certain,
                    "level {level}, y {y}"
                );
                (sky, ground) = (sky + u32::from(certain), ground + u32::from(!certain));
            }
        }
        assert!(sky > 20 && ground > 20, "{sky} of sky, {ground} of ground");
        world.set_block(x, high, z, blocks.stone);
        assert!(
            !world.is_known_sky(at(high, 0), blocks),
            "a block was placed"
        );
    }

    /// **Known sky holds nothing**: no tree, nor a leaf hanging over from
    /// higher ground beside it, nor a block a player put there. Every chunk
    /// from under the ground to well over the trees, round the first trees of
    /// the seed and round the steepest ground of a wide area: where it is
    /// called sky, it is generated and found empty. The search draws such a
    /// node without asking for it, so a block in one would never be seen.
    #[test]
    fn known_sky_holds_no_tree_and_no_tower() {
        let blocks = crate::worldgen::tests::tree_blocks();
        let mut world = World::new();
        // The steepest 32 blocks of a wide area, and the chunks round the
        // first trees.
        let rise = |(x, z): (i32, i32)| {
            let h = |dx: i32, dz: i32| world.surface_height(x + dx, z + dz);
            (h(16, 0) - h(-16, 0))
                .abs()
                .max((h(0, 16) - h(0, -16)).abs())
        };
        let steep = (-2048..2048)
            .step_by(32)
            .flat_map(|x| (-2048..2048).step_by(32).map(move |z| (x, z)))
            .max_by_key(|&at| (rise(at), at))
            .expect("an area");
        let grown = (0..64)
            .flat_map(|cx| (-8..8).map(move |cz| (cx, cz)))
            .find(|&(cx, cz)| !world.worldgen.trees_near(cx, cz, blocks).is_empty())
            .expect("a tree within a kilometre");
        let (mut sky, mut leaves) = (0, 0);
        for (cx, cz) in [(steep.0 >> 4, steep.1 >> 4), grown] {
            for (dx, dz) in (-3..=3).flat_map(|dx| (-3..=3).map(move |dz| (dx, dz))) {
                let (cx, cz) = (cx + dx, cz + dz);
                let ground = world.surface_height(cx * 16 + 8, cz * 16 + 8) >> 4;
                for cy in ground - 2..ground + 12 {
                    let coord = ChunkCoord::new(cx, cy, cz);
                    let chunk = world.unedited_chunk(coord, blocks);
                    if world.is_known_sky(NodeKey::containing(coord, 0), blocks) {
                        sky += 1;
                        assert!(chunk.is_empty(), "{coord:?} is not sky");
                    } else if !chunk.is_empty() {
                        leaves += usize::from(cy > ground);
                    }
                }
            }
        }
        assert!(
            sky > 100 && leaves > 5,
            "{sky} of sky, {leaves} over ground"
        );

        // A tower of one block, in the lowest known sky over a column and as
        // high as one may build: no node that holds it is sky, at any level,
        // and one over it still is.
        let (x, z) = (grown.0 * 16 + 5, grown.1 * 16 + 9);
        let ground = world.surface_height(x, z);
        let known = |y: i32| {
            let at = ChunkCoord::from_block(x, y, z);
            world.is_known_sky(NodeKey::containing(at, 0), blocks)
        };
        let lowest = (ground..ground + 400).step_by(16).find(|&y| known(y));
        let lowest = lowest.expect("sky within 400 blocks of the ground");
        for y in [lowest, ground + 1_500] {
            let up = y - ground;
            let at = ChunkCoord::from_block(x, y, z);
            assert!(world.is_known_sky(NodeKey::containing(at, 0), blocks));
            world.set_block(x, y, z, blocks.stone);
            for level in 0..4 {
                let node = NodeKey::containing(at, level);
                assert!(!world.is_known_sky(node, blocks), "level {level}, {up} up");
            }
            let beside = ChunkCoord::new(at.x, at.y + 1, at.z);
            assert!(world.is_known_sky(NodeKey::containing(beside, 0), blocks));
        }
    }

    /// **The test land is judged by its own ground**: on the old land of the
    /// picture tests ([`World::over_test_land`]) the sky and the land a node
    /// may show are read from that land's bound
    /// ([`WorldGen::surface_bound`]), never from the maps it does not stand
    /// on. Where the old land stands over all the maps' ground may be, a node
    /// holding its surface is neither certain nor known sky, and its land
    /// reaches the surface. Read from the maps it is sky, and the pictures
    /// lose that ground.
    #[test]
    fn the_test_land_is_judged_by_its_own_ground() {
        let blocks = stone_blocks();
        let world = World::over_test_land(crate::DEFAULT_SEED);
        // The highest columns of the old land within a kilometre or two.
        let mut columns: Vec<(i32, i32)> = (-2048..2048)
            .step_by(64)
            .flat_map(|x| (-2048..2048).step_by(64).map(move |z| (x, z)))
            .collect();
        columns.sort_by_key(|&(x, z)| (std::cmp::Reverse(world.surface_height(x, z)), x, z));
        let mut judged = 0;
        for &(x, z) in &columns[..8] {
            let surface = world.surface_height(x, z);
            let node = NodeKey::containing(ChunkCoord::from_block(x, surface, z), 0);
            let o = node.world_origin();
            // What the maps' ground over the node's columns would make of it
            // (and the regions made, so the known answers have them too).
            let maps = world
                .maps()
                .surface_bound([o[0], o[2]], [o[0] + 15, o[2] + 15]);
            let maps_top = WorldGen::highest_generated_over(
                crate::SEA_LEVEL + maps.1.div_euclid(256) + 1,
                blocks,
            );
            if o[1] <= maps_top {
                continue;
            }
            judged += 1;
            assert!(!world.is_certainly_sky(node, blocks), "{node:?} certain");
            assert!(!world.is_known_sky(node, blocks), "{node:?} known");
            let (low, high) = world.known_land(node, blocks);
            assert!(
                low <= surface && surface <= high,
                "{node:?}: {low}..{high}, {surface}"
            );
        }
        assert!(
            judged > 0,
            "no column of the old land over the maps' ground"
        );
    }

    fn test_registry() -> BlockRegistry {
        BlockRegistry::from_materials(vec![(
            std::path::PathBuf::from("test-fixture.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:stone".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )])
        .expect("fixture registry is valid")
    }

    fn zero_layer(_: &str) -> u32 {
        0
    }

    /// `TerrainBlocks` for tests that only care whether a chunk is empty or
    /// not, not which material it renders as.
    /// A block height in the sky over the column `(x, z)`: well above the
    /// ground there and above anything the generator places (the default
    /// world's ground at the origin is on a mountain's flank, so a fixed height
    /// is not sky).
    fn sky_over(world: &World, x: i32, z: i32) -> i32 {
        (world.surface_height(x, z) + 400).div_euclid(16) * 16 + 4
    }

    fn stone_blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId::STONE,
            soil: BlockId::STONE,
            stone: BlockId::STONE,
            rock: TerrainBlocks::plain_rock(BlockId::STONE),
            ore: TerrainBlocks::plain_rock(BlockId::STONE),
            loose: TerrainBlocks::no_loose(BlockId::STONE),
            plant: cubara_voxel::BlockId::AIR,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    fn test_ctx(registry: &BlockRegistry) -> MeshContext<'_> {
        MeshContext {
            registry,
            layer_of: &zero_layer,
        }
    }

    #[test]
    fn region_mesh_output_is_stable() {
        // Deterministic regression guard (runs in CI, no GPU): worldgen + greedy
        // meshing over a fixed region must keep producing exactly this many chunks
        // and triangles. A change here means terrain or the mesher changed — fine
        // if intended, but it should never move by accident.
        //
        // Triangle count jumped from 8,482 with per-vertex ambient occlusion (#45):
        // AO-varying cells can no longer merge into the same quad, so bumpy terrain
        // splits into more, smaller quads. Expected and accepted for the AO quality.
        //
        // Chunks/tris moved again, 52/14,716 -> 50/11,682 -> 50/13,510, with seeded
        // noise terrain (grass/soil/stone height field, plus caves) replacing the
        // fixed sin/cos rolling-hills formula (block 1.5 / #48): a different height
        // field at the same `World::new()` default seed changed which chunks in
        // this fixed 5x5x3 region have solid blocks at all (first move), and tuning
        // `CAVE_OCTAVES` down from 3 to 1 for generation speed (see BENCHMARKS.md)
        // changed the cave shape enough to move the triangle count again without
        // changing which chunks are non-empty (second move). Not a regression --
        // this test's job is catching an *accidental* change, and neither was.
        //
        // Tris only, 13,510 -> 14,068 (chunk count unchanged), with skirts (§6.4,
        // issue #108): every chunk border wall whose base sits above the lattice
        // floor gains a one-cell skirt quad extending it downward, purely from
        // that chunk's own data -- `build_mesh` runs the same shared greedy mesher
        // nodes use, so this fixture picks it up too, even though it's meshing
        // plain chunks here, not nodes. Expected: skirts exist precisely to add a
        // small, bounded amount of geometry at every node/chunk's own edge.
        //
        // Tris only, 14,068 -> 13,590 (chunk count unchanged), with the skirt
        // overlap fix: a skirt is no longer emitted over a cell that already
        // owns a real face of its own. Those skirts were not hiding a crack --
        // there was no crack to hide -- they were laying a second coplanar,
        // same-facing quad over one the mesher had already emitted, which
        // z-fights on the GPU. Note this fixture is deliberately
        // single-material, so the split that stranded a quad's base above the
        // lattice floor here is an *AO* discontinuity rather than a material
        // change: the bug never needed two block types, which is why it showed
        // up all over the terrain and not only at dirt/stone seams. The 478
        // triangles are redundant geometry removed, not detail lost -- the
        // crack-hiding skirts are all still emitted, and
        // `no_crack_at_a_real_lod_boundary` still passes.
        //
        // **50 chunks / 13,590 triangles became 40 / 11,844** with the maps'
        // world (#350), and the box moved up: it was y 0..48, now solid ground
        // under a surface at 128 and pinning only caves; it is three chunk rows
        // with the origin's surface in the middle one (`MIDDLE_LAYER`), so it
        // holds chunks with sky (32 of ground under open air), solid chunks (8)
        // and all-air ones (35, not counted). The fixture is one material, so
        // grass against soil is `terrain_layers_by_depth`'s.
        let world = World::new();
        let registry = test_registry();
        let ctx = test_ctx(&registry);
        // A single-material fixture, so `TerrainBlocks` deliberately points
        // grass/soil/stone at the *same* id -- this test pins geometry, not
        // the depth rule (that's `terrain_layers_by_depth` below), and using
        // one id keeps the depth boundaries from introducing new unmerged
        // quads that would move the triangle count for the wrong reason.
        let stone = registry.id_of("cubara:stone").unwrap();
        let blocks = TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: stone,
            rock: TerrainBlocks::plain_rock(stone),
            ore: TerrainBlocks::plain_rock(stone),
            loose: TerrainBlocks::no_loose(stone),
            plant: cubara_voxel::BlockId::AIR,
            soil: stone,
            stone,
            water: BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        };
        // The box: 5 x 5 columns of chunks round the origin, three layers
        // high with the surface at the origin in the middle one
        // (`MIDDLE_LAYER`), so it holds chunks with sky, chunks with grass,
        // soil and steps, and solid ones: a box wholly under the ground pins
        // only caves.
        // The chunk row the surface at the origin lies in.
        const MIDDLE_LAYER: i32 = 14;
        let ground = world.surface_height(0, 0);
        assert_eq!(
            ground.div_euclid(16),
            MIDDLE_LAYER,
            "the surface at the origin ({ground}) is not in the middle layer of the box"
        );
        let coords = streaming::desired_chunks(
            ChunkCoord::new(0, MIDDLE_LAYER, 0),
            2,
            MIDDLE_LAYER - 1..=MIDDLE_LAYER + 1,
        );
        let mut chunks = 0usize;
        let mut tris = 0usize;
        let (mut with_sky, mut solid) = (0, 0);
        for coord in coords {
            if let Some(chunk) = world.chunk_at(coord, blocks) {
                chunks += 1;
                tris += chunk.build_mesh(&ctx).triangle_count();
                let air = (0..4096)
                    .filter(|&k| chunk.get(k % 16, k / 16 % 16, k / 256) == BlockId(0))
                    .count();
                with_sky += (air > 0) as u32;
                solid += (air == 0) as u32;
            }
        }
        println!(
            "{chunks} chunks, {tris} tris; {with_sky} with air, {solid} solid, surface {ground}"
        );
        // 75 chunks in the box: 36 are all air (not counted), 38 hold ground
        // under open sky and 1 is solid. (On the land of world version 9, #569:
        // the origin stands at 226 on a slope. Before it: 35, 32 and 8, with
        // 40 chunks and 11,844 triangles, round a surface in layer 8.)
        //
        // On that land with the caves along cracks (world version 16, #535): 33 with air
        // and 6 solid, and 12,404 triangles for 15,370. Five chunks more are solid: the
        // only air in them was that of the caves of before.
        assert_eq!((with_sky, solid), (33, 6));
        assert_eq!((chunks, tris), (39, 12404));
    }

    #[test]
    fn edits_override_worldgen_regardless_of_underlying_terrain() {
        // World::block_at's edit branch matches the overlay first, before ever
        // consulting WorldGen -- so an edit's material is exactly what was
        // placed, regardless of what the terrain there would have been.
        //
        // Until block 2.1c (#141) this asserted the *old* contract: "a placed
        // block is always stone -- edits carry no material choice yet". That
        // was true when the overlay was a bool, and it is the thing that made
        // "you broke an oak log, take an oak log" impossible to express. The
        // test now pins what replaced it.
        //
        // The depth rule itself (grass/soil/stone by depth) is WorldGen's own
        // contract, pinned in `worldgen::tests::terrain_layers_by_depth`.
        let blocks = TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId(4),
            soil: BlockId(4),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        };
        // Deliberately none of the three above: an edit is not drawn from the
        // terrain palette, so a value outside it must survive untouched.
        let placed = BlockId(9);

        let mut world = World::new();
        world.set_block(0, 500, 0, placed); // far above any plausible surface
        assert_eq!(
            world.block_at(0, 500, 0, blocks),
            placed,
            "an edit must yield the block that was placed, not a terrain material"
        );
        world.set_block(0, -500, 0, BlockId::AIR); // far below any plausible surface
        assert_eq!(
            world.block_at(0, -500, 0, blocks),
            BlockId::AIR,
            "a broken block is air regardless of what worldgen would say"
        );
    }

    /// Rule 1 on water (issue #340): the same seed gives the same world in
    /// any chunk order. Chunks and coarse nodes along a coast -- the sea,
    /// the caves under it, and on the picture tests' land the flooded ones and
    /// the seal in them -- built by one world front to back and by another
    /// back to front, compared block for block and by a hash of all of them.
    ///
    /// **What it can catch, said plainly** (the review of #507): today
    /// nothing is kept between two calls -- `node_at` is a pure function of
    /// the seed, and the only memo tables (`NodeGround`'s, and
    /// `cell_draws_solid`'s) live for one node or one call -- so with the
    /// code as it is this re-checks purity. It is here for the cache a later
    /// block adds (§3's cache rule): a memo that outlives a call and is keyed
    /// by less than what it answers gives a node that depends on what was
    /// asked before it, and the two orders then disagree. Seen red that way
    /// once: a world's memo of its columns, keyed by `x` alone, put into
    /// `WorldGen::column` (the PR's table).
    #[test]
    fn water_is_the_same_in_any_chunk_order() {
        same_in_any_order(World::with_seed);
        same_in_any_order(World::over_test_land);
    }

    /// That, on one land.
    fn same_in_any_order(land: fn(u64) -> World) {
        let blocks = layered_blocks();
        let seed = 0x5EA5;
        // Nodes of every level around the deepest sea near a shore (not a river's: its
        // water stands over the sea, in a strip a few blocks wide).
        let probe = land(seed);
        let (cx, cz) = probe.worldgen.shore_chunk();
        let depth = |x: i32, z: i32| crate::SEA_LEVEL - probe.column(x, z).surface;
        let near = (0..4000)
            .map(|k| (cx * 16 - 256 + k % 64 * 8, cz * 16 - 256 + k / 64 * 8))
            .filter(|&(x, z)| depth(x, z) > 0);
        let place = near.max_by_key(|&(x, z)| depth(x, z));
        let (x, z) = place.expect("the sea within 256 blocks of the shore");
        let at = ChunkCoord::from_block(x, crate::SEA_LEVEL, z);
        let mut keys = Vec::new();
        for level in 0..=3u32 {
            let centre = NodeKey::containing(at, level);
            for k in 0..27 {
                let d = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
                keys.push(NodeKey::new(
                    level,
                    [
                        centre.pos[0] + d[0],
                        centre.pos[1] + d[1],
                        centre.pos[2] + d[2],
                    ],
                ));
            }
        }
        let build = |order: &[NodeKey]| -> std::collections::BTreeMap<NodeKey, Option<NodeChunk>> {
            let world = land(seed);
            order
                .iter()
                .map(|&n| (n, world.node_at(n, blocks)))
                .collect()
        };
        let forward = build(&keys);
        let mut reversed = keys.clone();
        reversed.reverse();
        let backward = build(&reversed);
        let hash = |nodes: &std::collections::BTreeMap<NodeKey, Option<NodeChunk>>| {
            let (mut hash, mut water) = (0xcbf29ce484222325u64, 0u64);
            for (key, chunk) in nodes {
                let Some(chunk) = chunk else { continue };
                let dims = chunk.mesh_dims();
                for k in 0..dims[0] * dims[1] * dims[2] {
                    let block =
                        chunk.drawn(k % dims[0], k / dims[0] % dims[1], k / (dims[0] * dims[1]));
                    water += (block == blocks.water) as u64;
                    for b in block.0.to_le_bytes().into_iter().chain([key.level as u8]) {
                        hash ^= b as u64;
                        hash = hash.wrapping_mul(0x100000001b3);
                    }
                }
            }
            (hash, water)
        };
        assert_eq!(forward, backward, "node for node");
        let (a, water) = hash(&forward);
        assert_eq!((a, water), hash(&backward));
        assert!(
            water > 1000,
            "only {water} water cells among the nodes compared"
        );
    }

    /// Issue #340 decision 6: an edit is solid unless it is air or water.
    /// (Nothing places water yet; 3.2's flowing water will, through here.)
    #[test]
    fn an_edit_of_water_is_not_solid() {
        let blocks = layered_blocks();
        let mut world = World::new();
        let surface = world.surface_height(16, 16);
        let deep = [16, surface - 30, 16];
        assert!(world.is_solid_at(deep[0], deep[1], deep[2], blocks));
        world.set_block(deep[0], deep[1], deep[2], blocks.water);
        assert!(!world.is_solid_at(deep[0], deep[1], deep[2], blocks));
        assert!(!world.certainly_solid_at(deep[0], deep[1], deep[2], surface, blocks));
        world.set_block(deep[0], deep[1], deep[2], blocks.stone);
        assert!(world.is_solid_at(deep[0], deep[1], deep[2], blocks));
        assert!(world.certainly_solid_at(deep[0], deep[1], deep[2], surface, blocks));
    }

    /// Issue #343 decision 1: `is_water_at` is `block_at` being water, cell
    /// for cell, along a coast -- the sea, its bed, the land beside it and
    /// the caves under both, flooded and sealed on the picture tests' land and
    /// dry in the game -- without trees, with an oak on the grass, and with an
    /// oak that grows on the seabed.
    /// (It is asked ~13 times a tick for every player, so it does not build
    /// the block; this is what keeps it the same answer.)
    ///
    /// The third case is for the rule that a tree wins over the water it
    /// stands in. The game's oak grows on grass and none stands in the sea,
    /// so with only that one the rule could be taken out of
    /// `generated_water` and nothing here noticed (it was, and nothing
    /// did). An oak that grows on soil stands on the seabed, its trunk and
    /// leaves in cells that are water without it. Both oaks are as dense as
    /// an oak can be, one in every chunk column that lets it grow: at the
    /// game's one in twelve these nine columns would mostly hold none.
    #[test]
    fn is_water_at_is_block_at_being_water() {
        const LOG: BlockId = BlockId(10);
        const LEAVES: BlockId = BlockId(11);
        let dry = layered_blocks();
        let oak = |grows_on: BlockId| TerrainBlocks {
            oak: Some(crate::worldgen::Oak {
                log: LOG,
                leaves: LEAVES,
                grows_on,
                height: (4, 6),
                canopy_radius: 2,
                density: 1,
                leaf_reach: 6,
            }),
            ..dry
        };
        // Cells of water, of anything else, of a tree, of a tree where there is
        // water without it, and of water under the ground.
        let cases = [dry, oak(dry.grass), oak(dry.soil)];
        let compared = |world: &World, [x0, z0]: [i32; 2], case: usize| {
            let blocks = cases[case];
            let mut counted = [0u32; 5];
            for (z, x) in (z0 - 24..z0 + 24).flat_map(|z| (x0 - 24..x0 + 24).map(move |x| (z, x))) {
                let surface = world.column(x, z).surface;
                for y in crate::SEA_LEVEL - 28..crate::SEA_LEVEL + 12 {
                    let block = world.block_at(x, y, z, blocks);
                    let is = block == blocks.water;
                    assert_eq!(
                        world.is_water_at(x, y, z, blocks),
                        is,
                        "({x}, {y}, {z}), case {case}"
                    );
                    let of_a_tree = block == LOG || block == LEAVES;
                    let drowned = of_a_tree && world.block_at(x, y, z, dry) == dry.water;
                    let seen = [is, !is, of_a_tree, drowned, is && y <= surface];
                    for (n, yes) in counted.iter_mut().zip(seen) {
                        *n += yes as u32;
                    }
                }
            }
            counted
        };
        // The picture tests' land, round the first flooded cave by its shore.
        let old = World::over_test_land(0x5EA5);
        let (cx, cz) = old.worldgen.shore_chunk();
        let at = (0..4_096)
            .map(|k| [cx * 16 - 256 + k % 64 * 8, cz * 16 - 256 + k / 64 * 8])
            .find(|&[x, z]| {
                let mut rows = crate::SEA_LEVEL - 28..=old.column(x, z).surface;
                rows.any(|y| old.is_water_at(x, y, z, dry))
            })
            .expect("a flooded cave by the shore");
        let flooded = [0, 1, 2].map(|case| compared(&old, at, case));
        assert!(flooded.iter().all(|n| n[4] > 20), "{flooded:?}");

        // The game's, on the square by its shore with the most even shares of sea and land.
        let world = World::with_seed(0x5EA5);
        let (cx, cz) = world.worldgen.shore_chunk();
        let is_wet = |x: i32, z: i32| world.column(x, z).water_top.is_some();
        let even = |&[x, z]: &[i32; 2]| {
            let looks = (0..49).map(|k| [x - 24 + k % 7 * 8, z - 24 + k / 7 * 8]);
            let wet = looks.filter(|&[x, z]| is_wet(x, z)).count();
            wet.min(49 - wet)
        };
        let squares = (0..81).map(|k| [cx * 16 - 64 + k % 9 * 16, cz * 16 - 64 + k / 9 * 16]);
        let at = squares.max_by_key(even).expect("a square");
        let counted = [0, 1, 2].map(|case| compared(&world, at, case));
        // Of the 92,160 cells 1,712 are water with no oak; the oak on the
        // seabed has 235 blocks here, 9 of them where the sea is without it.
        // They are what the tree's rule is judged on: each is one
        // `is_water_at` says "water" of once that rule is gone.
        let [bare, on_grass, on_the_bed] = counted;
        println!(
            "{bare:?}, on grass {on_grass:?}, on the bed {on_the_bed:?}, in caves {flooded:?}"
        );
        // (Asked round the shore chunk itself until the caves lay along cracks:
        // 731 cells of water there on the land of world version 9, 459 of them
        // the sea's and 272 in flooded caves, which the game has no more.)
        assert!(
            bare[0] > 1000 && bare[1] > 1000,
            "{bare:?}: too little water, or too little of anything else"
        );
        assert_eq!(bare[2], 0, "no oak, no tree");
        assert_eq!(bare[4], 0, "{bare:?}: water in a cave of the game");
        assert!(on_grass[2] > 100, "{on_grass:?}: hardly a tree on the land");
        assert_eq!(on_grass[3], 0, "{on_grass:?}: an oak on grass in the sea");
        assert!(
            on_the_bed[3] >= 4,
            "{on_the_bed:?}: no block of a tree stands in the sea, so nothing here \
             tells that a tree wins over the water"
        );
    }

    /// And an edit is asked first, as `is_solid_at` asks it: water placed in
    /// rock is water, and a cell of the sea that was built in or emptied is
    /// not.
    #[test]
    fn an_edit_decides_whether_a_cell_is_water() {
        let blocks = layered_blocks();
        let mut world = World::with_seed(0x5EA5);
        let (cx, cz) = world.worldgen.shore_chunk();
        let (x, z) = (0..4000)
            .map(|k| (cx * 16 - 256 + k % 64 * 8, cz * 16 - 256 + k / 64 * 8))
            .find(|&(x, z)| world.column(x, z).surface < crate::SEA_LEVEL - 2)
            .expect("the sea within 256 blocks of the shore");
        let sea = [x, crate::SEA_LEVEL - 1, z];
        let rock = [x, world.column(x, z).surface - 30, z];
        assert!(world.is_water_at(sea[0], sea[1], sea[2], blocks));
        assert!(!world.is_water_at(rock[0], rock[1], rock[2], blocks));

        world.set_block(rock[0], rock[1], rock[2], blocks.water);
        assert!(world.is_water_at(rock[0], rock[1], rock[2], blocks));
        world.set_block(sea[0], sea[1], sea[2], blocks.stone);
        assert!(!world.is_water_at(sea[0], sea[1], sea[2], blocks));
        world.set_block(sea[0], sea[1], sea[2], BlockId::AIR);
        assert!(!world.is_water_at(sea[0], sea[1], sea[2], blocks));
    }

    /// All nine blocks of the game's water are water and nothing stands in
    /// them (`docs/WATER_FLOW.md` step S1). A world has no registry to ask,
    /// so what it answers of a block is held to the registry's own answer,
    /// for every block the game has.
    #[test]
    fn a_world_and_the_registry_agree_on_what_is_water_and_what_is_solid() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry =
            cubara_voxel::BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
        let blocks = TerrainBlocks::from_registry(&registry);
        let mut world = World::with_seed(0x5EA5);
        let mut of_water = 0;
        for id in registry.ids() {
            let name = registry.name_of(id).expect("a block has a name");
            world.set_block(3, 5, 7, id);
            let (water, solid) = (
                world.is_water_at(3, 5, 7, blocks),
                world.is_solid_at(3, 5, 7, blocks),
            );
            assert_eq!(water, registry.is_water(id), "{name}: water");
            assert_eq!(solid, registry.is_solid(id), "{name}: solid");
            of_water += u32::from(water);
        }
        assert_eq!(of_water, 9);
    }

    #[test]
    fn raycast_down_hits_the_terrain_surface() {
        // Straight down from high above (0,0): the first solid block is the surface,
        // entered through its top face.
        let world = World::new();
        let from = (world.surface_height(0, 0) + 100) as f32;
        let hit = world
            .raycast([0.5, from, 0.5], [0.0, -1.0, 0.0], 400.0, stone_blocks())
            .expect("a downward ray must hit the ground");
        assert_eq!(hit.normal, [0, 1, 0], "entered through the top face");
        let [x, y, z] = hit.block;
        assert!(
            world.is_solid_at(x, y, z, stone_blocks()),
            "hit block is solid"
        );
        assert!(
            !world.is_solid_at(x, y + 1, z, stone_blocks()),
            "the block above it is air"
        );
    }

    #[test]
    fn raycast_up_from_underground_returns_the_containing_block() {
        // Starting inside the terrain reports that block immediately (distance 0).
        let world = World::new();
        let hit = world
            .raycast([0.5, 0.0, 0.5], [0.0, 1.0, 0.0], 100.0, stone_blocks())
            .expect("underground origin is inside a solid block");
        assert_eq!(hit.distance, 0.0);
        assert_eq!(hit.block, [0, 0, 0]);
    }

    #[test]
    fn placing_and_breaking_override_terrain() {
        // Each test owns its world, so edits at the origin cannot leak into the
        // region regression test above. Under the old global overlay these
        // coordinates had to be pushed 500_000 blocks out to stay clear of it.
        let mut world = World::new();
        let sky = sky_over(&world, 0, 0);
        assert!(!world.is_solid_at(0, sky, 0, stone_blocks()));
        world.set_block(0, sky, 0, BlockId::STONE);
        assert!(world.is_solid_at(0, sky, 0, stone_blocks()));

        assert!(world.is_solid_at(16, 0, 16, stone_blocks()));
        world.set_block(16, 0, 16, BlockId::AIR);
        assert!(!world.is_solid_at(16, 0, 16, stone_blocks()));
    }

    #[test]
    fn set_block_returns_containing_chunk() {
        // Block (16, 33, -1) lives in chunk (1, 2, -1) (16-block chunks).
        let mut world = World::new();
        assert_eq!(
            world.set_block(16, 33, -1, BlockId::STONE),
            ChunkCoord::new(1, 2, -1)
        );
    }

    #[test]
    fn chunk_at_reflects_a_placed_block() {
        // A chunk high in the air is empty (None) until we place a block in it.
        let mut world = World::new();
        let sky = sky_over(&world, 0, 0);
        let cc = ChunkCoord::new(0, sky.div_euclid(16), 0);
        assert!(
            world.chunk_at(cc, stone_blocks()).is_none(),
            "air chunk starts empty"
        );
        world.set_block(0, sky + 2, 0, BlockId::STONE);
        assert!(
            world.chunk_at(cc, stone_blocks()).is_some(),
            "placing a block makes the chunk non-empty"
        );
    }

    #[test]
    fn worlds_are_independent() {
        // The property the global overlay made impossible: two worlds in one
        // process, neither seeing the other's edits.
        let mut a = World::new();
        let b = World::new();
        let sky = sky_over(&a, 0, 0);
        a.set_block(0, sky, 0, BlockId::STONE);
        assert!(a.is_solid_at(0, sky, 0, stone_blocks()));
        assert!(
            !b.is_solid_at(0, sky, 0, stone_blocks()),
            "b must not see a's edit"
        );
    }

    #[test]
    fn edits_are_ordered_for_determinism() {
        // Rule 1: the overlay iterates in a fixed order regardless of insertion
        // order, so anything derived from it (a save, a state hash) is stable.
        let mut a = World::new();
        let mut b = World::new();
        for c in [[5, 1, 2], [0, 0, 0], [-3, 9, 4]] {
            a.set_block(c[0], c[1], c[2], BlockId::STONE);
        }
        for c in [[-3, 9, 4], [5, 1, 2], [0, 0, 0]] {
            b.set_block(c[0], c[1], c[2], BlockId::STONE);
        }
        let keys = |w: &World| w.edits().map(|(pos, _)| pos).collect::<Vec<_>>();
        assert_eq!(keys(&a), keys(&b));
        assert_eq!(a, b, "same edits in any order produce equal worlds");
    }

    #[test]
    fn dirty_chunks_is_empty_for_a_fresh_world() {
        let world = World::new();
        assert_eq!(world.dirty_chunks(), Vec::new());
    }

    #[test]
    fn dirty_chunks_reports_every_touched_chunk_once_in_order() {
        let mut world = World::new();
        // Two edits in chunk (0,0,0), one each in (1,0,0) and (-1,0,0).
        world.set_block(0, 0, 0, BlockId::STONE);
        world.set_block(1, 1, 1, BlockId::AIR);
        world.set_block(16, 0, 0, BlockId::STONE);
        world.set_block(-1, 0, 0, BlockId::AIR);
        assert_eq!(
            world.dirty_chunks(),
            vec![
                ChunkCoord::new(-1, 0, 0),
                ChunkCoord::new(0, 0, 0),
                ChunkCoord::new(1, 0, 0),
            ]
        );
    }

    #[test]
    fn edited_chunk_at_materializes_even_when_fully_empty() {
        // A chunk edited down to nothing: chunk_at reports None (matching
        // "nothing to mesh"), but edited_chunk_at (save's own primitive)
        // must still produce a real, explicitly-empty Chunk -- the whole
        // point being to distinguish "edited to empty" from "never touched"
        // on the next load.
        let mut world = World::new();
        let sky = sky_over(&world, 0, 0);
        let cc = ChunkCoord::new(0, sky.div_euclid(16), 0); // high in the air, starts empty
        world.set_block(0, sky + 2, 0, BlockId::STONE);
        assert!(world.chunk_at(cc, stone_blocks()).is_some());
        world.set_block(0, sky + 2, 0, BlockId::AIR); // undo it -- back to fully air
        assert!(
            world.chunk_at(cc, stone_blocks()).is_none(),
            "chunk_at reports empty as None"
        );
        let chunk = world.edited_chunk_at(cc, stone_blocks());
        assert!(
            chunk.is_empty(),
            "still materialized as an actual empty Chunk"
        );
    }

    #[test]
    fn load_chunk_edits_reconstructs_exactly_the_original_overlay_content() {
        // Round trip through the save-format's own reconstruction path: an
        // edit made on `original`, replayed onto a fresh `loaded` world via
        // load_chunk_edits, must resolve identically everywhere in that
        // chunk -- not just at the edited voxel.
        let mut original = World::new();
        let cc = ChunkCoord::new(0, 8, 0);
        original.set_block(0, 130, 5, BlockId::STONE);
        original.set_block(3, 129, 2, BlockId::STONE);

        let blocks = stone_blocks();
        let edited_chunk = original.edited_chunk_at(cc, blocks);

        let mut loaded = World::new();
        loaded.load_chunk_edits(cc, &edited_chunk, blocks);

        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    let wx = cc.x * 16 + x;
                    let wy = cc.y * 16 + y;
                    let wz = cc.z * 16 + z;
                    assert_eq!(
                        original.is_solid_at(wx, wy, wz, stone_blocks()),
                        loaded.is_solid_at(wx, wy, wz, stone_blocks()),
                        "({wx},{wy},{wz})"
                    );
                }
            }
        }
    }

    #[test]
    fn load_chunk_edits_does_not_record_voxels_that_already_matched_generation() {
        // The property that keeps a loaded world's overlay from bloating:
        // untouched terrain within an otherwise-dirty chunk must not become
        // an explicit edit entry.
        let mut original = World::new();
        let cc = ChunkCoord::new(0, 0, 0); // deep underground -- confirmed solid, no ambiguity
        assert!(
            original.is_solid_at(0, 0, 0, stone_blocks()),
            "test assumes this cell starts solid"
        );
        original.set_block(0, 0, 0, BlockId::AIR); // one genuine edit: break confirmed-solid ground

        let blocks = stone_blocks();
        let edited_chunk = original.edited_chunk_at(cc, blocks);

        let mut loaded = World::new();
        let edits_before = loaded.edit_count();
        loaded.load_chunk_edits(cc, &edited_chunk, blocks);
        // Exactly one voxel in this chunk differs from pure generation (the
        // one edit above), so exactly one new overlay entry should appear.
        assert_eq!(loaded.edit_count(), edits_before + 1);
    }

    /// Trees on, so the unedited world has structures in it.
    fn tree_blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: Some(crate::worldgen::Oak {
                log: BlockId(10),
                leaves: BlockId(11),
                grows_on: BlockId(1),
                height: (4, 6),
                canopy_radius: 2,
                density: 4,
                leaf_reach: 6,
            }),
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    /// **Over the highest block beside a chunk there is open air**
    /// ([`WorldSnapshot::highest_beside`]): a chunk's border takes it for that without a
    /// look. In flat land, where crowns stand over the highest the ground can be; and on the
    /// open sea, whose own water is the highest there. A player's block beside the chunk
    /// takes the answer away.
    #[test]
    fn over_the_highest_block_beside_a_chunk_is_open_air() {
        use crate::worldgen::places::rings;
        let blocks = tree_blocks();
        let mut world = World::with_seed(0x5EA5);
        let size = Chunk::SIZE as i32;
        // The highest the ground can be in the columns round the chunk of a column, and in
        // those of the trees that reach into them.
        let bound = |world: &World, (x, z): (i32, i32)| {
            let reach = 1 + blocks.oak.unwrap().canopy_radius;
            let from = [x, z].map(|v| v.div_euclid(size) * size - reach);
            let to = from.map(|v| v + size - 1 + 2 * reach);
            crate::SEA_LEVEL + world.worldgen.surface_bound(from, to).1.div_euclid(256)
        };
        // Of the chunk at the ground of a column the answer, and the highest block there is
        // in the columns one step outside it.
        let look = |world: &World, (x, z): (i32, i32)| {
            let y = world.surface_height(x, z);
            let node = NodeKey::new(0, [x, y, z].map(|v| v.div_euclid(size)));
            let [x0, _, z0] = node.world_origin();
            let job = world.snapshot().tiled_for(node);
            let ring = |k: i32| [k % (size + 2) - 1, k / (size + 2) - 1];
            let ring: Vec<[i32; 2]> = (0..(size + 2) * (size + 2))
                .map(ring)
                .filter(|at| at.iter().any(|v| [-1, size].contains(v)))
                .collect();
            let open = |y: i32| {
                let at = |[x, z]: &[i32; 2]| job.unnamed_block_at([x0 + x, y, z0 + z], blocks);
                ring.iter().all(|column| at(column) == BlockId::AIR)
            };
            let highest = job.highest_beside(node, blocks);
            let top = (highest - 60..=highest + 20).rev().find(|&y| !open(y));
            let top = top.unwrap_or(highest - 61);
            assert!(top <= highest, "{node:?}: {top} is not under {highest}");
            (highest, top)
        };
        let height = |(x, z): (i32, i32)| world.surface_height(x, z);
        let is_flat = |at: &(i32, i32)| {
            let y = height(*at);
            y > crate::SEA_LEVEL + 1 && bound(&world, *at) <= y + 3
        };
        let flat = rings(size, 200).filter(is_flat).take(300);
        let crowns = flat.filter(|at| look(&world, *at).1 > bound(&world, *at));
        let crowns = crowns.take(10).count();
        let deep = |at: &(i32, i32)| height(*at) < crate::SEA_LEVEL - 8;
        let sea = rings(1_024, 40).filter(deep).take(100);
        let brim_full = sea
            .map(|at| look(&world, at))
            .filter(|(high, top)| high == top);
        let brim_full = brim_full.take(10).count();
        println!("{crowns} chunks with a crown over the ground, {brim_full} on the sea");
        assert_eq!([crowns, brim_full], [10, 10]);

        let highest = |world: &World, cy: i32| {
            let node = NodeKey::new(0, [0, cy, 0]);
            let job = world.snapshot().tiled_for(node);
            job.highest_beside(node, blocks)
        };
        let over = highest(&world, 0) + 1;
        let cy = over.div_euclid(size);
        assert_eq!(highest(&world, cy), over - 1);
        world.set_block(-1, over, 3, BlockId::STONE);
        assert_eq!(highest(&world, cy), i32::MAX);
    }

    /// Where this seed really puts a log, found by looking: the chunk and the
    /// block. A hardcoded coordinate would silently stop testing anything the
    /// moment the terrain is retuned.
    fn find_a_log(world: &World, blocks: TerrainBlocks) -> (ChunkCoord, [i32; 3]) {
        let log = blocks.oak.unwrap().log;
        // Rings of chunks out from the origin: where the first tree is depends
        // on the seed's land, so it is looked for, not assumed.
        for (cx, cz) in crate::worldgen::places::rings(1, 48) {
            {
                // The chunks a tree can stand in: round the ground of this column.
                let sy = world
                    .surface_height(cx * 16 + 8, cz * 16 + 8)
                    .div_euclid(16);
                for cy in sy - 1..=sy + 2 {
                    let cc = ChunkCoord::new(cx, cy, cz);
                    let chunk = world.unedited_chunk(cc, blocks);
                    for lz in 0..Chunk::SIZE {
                        for ly in 0..Chunk::SIZE {
                            for lx in 0..Chunk::SIZE {
                                if chunk.get(lx, ly, lz) == log {
                                    let s = Chunk::SIZE as i32;
                                    return (
                                        cc,
                                        [
                                            cx * s + lx as i32,
                                            cy * s + ly as i32,
                                            cz * s + lz as i32,
                                        ],
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        panic!("this seed grows no trees in the searched area");
    }

    #[test]
    fn a_broken_log_stays_broken_after_a_reload() {
        let blocks = tree_blocks();
        let log = blocks.oak.unwrap().log;
        let mut original = World::with_seed(crate::worldgen::tests::DEFAULT_TEST_SEED);
        let (cc, [x, y, z]) = find_a_log(&original, blocks);
        assert_eq!(original.block_at(x, y, z, blocks), log, "the tree is there");

        original.set_block(x, y, z, BlockId::AIR);
        let saved = original.edited_chunk_at(cc, blocks);

        let mut loaded = World::with_seed(crate::worldgen::tests::DEFAULT_TEST_SEED);
        loaded.load_chunk_edits(cc, &saved, blocks);
        assert_eq!(
            loaded.block_at(x, y, z, blocks),
            BlockId::AIR,
            "the broken log grew back after a reload"
        );
        assert!(!loaded.is_solid_at(x, y, z, blocks));
        assert_eq!(
            loaded.edits().collect::<Vec<_>>(),
            original.edits().collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_untouched_tree_in_a_dirty_chunk_is_not_an_edit() {
        let blocks = tree_blocks();
        let mut original = World::with_seed(crate::worldgen::tests::DEFAULT_TEST_SEED);
        let (cc, log_pos) = find_a_log(&original, blocks);
        // One genuine edit in the same chunk, somewhere that is not the tree:
        // the first air cell found that is air in the unedited chunk.
        let unedited = original.unedited_chunk(cc, blocks);
        let s = Chunk::SIZE as i32;
        let (lx, ly, lz) = (0..Chunk::SIZE)
            .flat_map(|x| {
                (0..Chunk::SIZE).flat_map(move |y| (0..Chunk::SIZE).map(move |z| (x, y, z)))
            })
            .find(|&(x, y, z)| unedited.get(x, y, z) == BlockId::AIR)
            .expect("the chunk has air in it");
        let edit = [
            cc.x * s + lx as i32,
            cc.y * s + ly as i32,
            cc.z * s + lz as i32,
        ];
        assert_ne!(edit, log_pos);
        original.set_block(edit[0], edit[1], edit[2], BlockId(3));
        let before: Vec<_> = original.edits().collect();
        assert_eq!(before.len(), 1);

        let saved = original.edited_chunk_at(cc, blocks);
        let mut loaded = World::with_seed(crate::worldgen::tests::DEFAULT_TEST_SEED);
        loaded.load_chunk_edits(cc, &saved, blocks);

        assert_eq!(
            loaded.edit_count(),
            1,
            "every intact tree voxel became a spurious edit"
        );
        assert_eq!(loaded.edits().collect::<Vec<_>>(), before);
        assert_eq!(
            loaded.edited_chunk_at(cc, blocks),
            saved,
            "the chunk differs across a reload"
        );
    }

    #[test]
    fn level_0_node_at_matches_chunk_at() {
        let mut world = World::new();
        world.set_block(3, 1, 2, BlockId::STONE); // an edit, so this also proves it's edit-aware
        let node = NodeKey::new(0, [0, 0, 0]);
        let blocks = stone_blocks();

        let from_node = world.node_at(node, blocks);
        let from_chunk = world.chunk_at(node.chunk_origin(), blocks);
        assert_eq!(
            from_node.is_some(),
            from_chunk.is_some(),
            "node_at and chunk_at disagree on emptiness"
        );
        match (from_node, from_chunk) {
            (Some(a), Some(b)) => {
                for x in 0..Chunk::SIZE {
                    for y in 0..Chunk::SIZE {
                        for z in 0..Chunk::SIZE {
                            assert_eq!(a.get(x, y, z), b.get(x, y, z), "x={x} y={y} z={z}");
                        }
                    }
                }
            }
            (None, None) => {}
            _ => unreachable!("checked above"),
        }
    }

    #[test]
    fn level_above_zero_matches_worldgen_generate_directly() {
        // R1b (issue #327): a coarse node no longer samples the old,
        // cubic-cell `WorldGen::generate` -- its lattice is anisotropic now
        // (16 wide/deep, a vertical count `generate_aniso` sizes by this
        // level's own `v`), so `node_at` must match `generate_aniso` called
        // with exactly this node's own `step_h`/`v`, not `generate`.
        let world = World::new();
        let blocks = stone_blocks();
        let node = NodeKey::new(2, [0, 0, 0]); // extent 4 chunks, v = 1

        let from_node = world.node_at(node, blocks).expect("non-empty at origin");
        let direct = world.worldgen.generate_aniso(
            node.world_origin(),
            node.extent_chunks(),
            node.cell_height_blocks(),
            blocks,
        );
        let dims = from_node.dims();
        assert_eq!(dims, direct.dims(), "same lattice shape");

        for x in 0..dims[0] {
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    assert_eq!(
                        from_node.get(x, y, z),
                        direct.get(x, y, z),
                        "x={x} y={y} z={z}"
                    );
                }
            }
        }
    }

    /// Distinct grass/soil/stone, no oak -- what T2 needs to tell "the top
    /// cell is grass" from "the top cell is soil or stone", without trees
    /// complicating which cell is really the ground's own top.
    fn layered_blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    /// The node of this level over column `(nx, nz)` that the ground stands
    /// in, found from the generator: where the land is depends on the seed,
    /// so a test that wants ground in its node asks the world for it, not
    /// for height 0.
    fn node_over_ground(world: &World, level: u32, nx: i32, nz: i32) -> NodeKey {
        let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
        let (x, z) = (nx * w * 16 + w * 8, nz * w * 16 + w * 8);
        let cy = world.surface_height(x, z).div_euclid(16);
        NodeKey::containing(ChunkCoord::new(nx * w, cy, nz * w), level)
    }

    /// **T2** `coarse_tops_are_the_surface` (issue #327's Done-when, and
    /// R1b's own scope: "T2 goes green"): a coarse column's drawn top is the
    /// surface block, **exactly at `surface + 1`**, over sampled columns in
    /// every ring (levels 1-3) -- `surface` being the cell's top, the mean
    /// of the columns it covers or its summit (issue #423).
    ///
    /// Exactly, at level 3 too, since #423: its rows are four blocks tall,
    /// and the one that holds the surface is cut off at it as the node is
    /// drawn (`NodeChunk::drawn`). Until then this test allowed level 3 half
    /// a cell (two blocks), which is the step the 512-block ring showed.
    ///
    /// Follows `worldgen::tests::a_coarse_columns_top_is_the_surface_block`'s
    /// own method: for each sampled column, work out *which* cell the
    /// generator's own rule says is the top one -- the row that holds the
    /// surface -- and check its content, rather than scanning for "the
    /// highest solid cell", which a cave can lower by many blocks with no
    /// bearing on whether the *surface* cell is placed correctly. Skipping
    /// a cave-carved column (the predicted cell reads air) is what the
    /// sibling test does for exactly this reason.
    #[test]
    fn coarse_tops_are_the_surface() {
        let world = World::new();
        let blocks = layered_blocks();
        for level in [1u32, 2, 3] {
            let v = NodeKey::new(level, [0, 0, 0]).cell_height_blocks();
            let (mut sampled, mut at_the_surface, mut tops_are_grass) = (0u32, 0u32, 0u32);
            for nx in -4..=4i32 {
                for nz in -4..=4i32 {
                    let node = node_over_ground(&world, level, nx, nz);
                    let Some(chunk @ NodeChunk::Aniso(_)) = world.node_at(node, blocks) else {
                        continue;
                    };
                    let dims = chunk.dims();
                    let step_h = node.extent_chunks();
                    let origin = node.world_origin();
                    for lz in 0..dims[2] {
                        for lx in 0..dims[0] {
                            let x = origin[0] + lx as i32 * step_h;
                            let z = origin[2] + lz as i32 * step_h;
                            let surface = world.cell_surface_height(x, z, step_h);
                            // The one cell the generator's own rule calls
                            // the top, if this node's y-range holds it.
                            let Some(ly) = (0..dims[1]).rev().find(|&ly| {
                                let y = origin[1] + ly as i32 * v;
                                (y..y + v).contains(&surface)
                            }) else {
                                continue;
                            };
                            let block = chunk.get(lx, ly, lz);
                            if !blocks.is_solid(block) {
                                continue; // a cave carved the predicted top away
                            }
                            // A cell with a river's column in it may show the bed under
                            // its water (soil), picked by the hash of the cell as any
                            // column's top is, not grass.
                            if world.worldgen.touches_a_river(x, z, step_h)
                                || world.worldgen.river_cell(x, z, step_h).is_some()
                            {
                                continue;
                            }
                            sampled += 1;
                            // What is drawn of that cell: its block rows, on
                            // the lattice the node is meshed on.
                            let rows = chunk.mesh_scale()[1];
                            let drawn_top = (0..chunk.mesh_dims()[1])
                                .rev()
                                .find(|&row| blocks.is_solid(chunk.drawn(lx, row, lz)))
                                .map(|row| origin[1] + (row as i32 + 1) * rows);
                            if drawn_top == Some(surface + 1) {
                                at_the_surface += 1;
                            }
                            // Grass, or the floor of a pit under one of its
                            // columns (`WorldGen::top_block`), or the rock of one in
                            // the steep side of a sinkhole.
                            let is_bare = |k: i32| {
                                let column = world.column(x + k % step_h, z + k / step_h);
                                column.cover == crate::worldgen::Cover::Bare
                            };
                            if block == blocks.grass
                                || block == blocks.stone && (0..step_h * step_h).any(is_bare)
                                || world
                                    .worldgen
                                    .a_pit_under_shows(x, z, step_h, block, blocks)
                            {
                                tops_are_grass += 1;
                            }
                        }
                    }
                }
            }
            assert!(
                sampled > 1000,
                "level {level}: only {sampled} columns sampled, too few to mean anything"
            );
            assert_eq!(
                at_the_surface,
                sampled,
                "level {level} (rows of {v}): {} of {sampled} tops are not drawn at surface + 1",
                sampled - at_the_surface
            );
            assert_eq!(
                tops_are_grass,
                sampled,
                "level {level}: {} of {sampled} predicted tops are not grass",
                sampled - tops_are_grass
            );
        }
    }

    /// **`certainly_solid_at_v` is what a coarse node draws, block by
    /// block.** `border_samples` asks it what a neighbour shows at a block
    /// on the other side of a border, so it is held here to the neighbour
    /// itself: every block of every column of generated nodes at levels 1,
    /// 2 and 3 against `NodeChunk::drawn` -- level 3's top row cut off at
    /// its column's exact top included, which is where the two could part
    /// (a block above the top, in the row that holds it).
    #[test]
    fn certainly_solid_is_what_a_coarse_node_draws() {
        let world = World::new();
        let blocks = layered_blocks();
        for level in [1u32, 2, 3] {
            let (mut checked, mut above_the_top) = (0u32, 0u32);
            for (nx, nz) in [(0, 0), (-3, 2), (5, -4)] {
                // The node the ground stands in, and the ones above and below.
                let ground = node_over_ground(&world, level, nx, nz);
                for ny in -1..=1 {
                    let node = NodeKey::new(level, [nx, ground.pos[1] + ny, nz]);
                    let Some(chunk) = world.node_at(node, blocks) else {
                        continue;
                    };
                    let (w, v) = (node.extent_chunks(), node.cell_height_blocks());
                    let origin = node.world_origin();
                    let dims = chunk.mesh_dims();
                    assert_eq!(chunk.mesh_scale(), [w, 1, w], "level {level}");
                    for lz in 0..dims[2] {
                        for lx in 0..dims[0] {
                            let x = origin[0] + lx as i32 * w;
                            let z = origin[2] + lz as i32 * w;
                            let cell = world.cell_ground(x, z, w);
                            let surface = cell.top;
                            assert_eq!(surface, world.cell_surface_height(x, z, w));
                            for row in 0..dims[1] {
                                let y = origin[1] + row as i32;
                                assert_eq!(
                                    world.certainly_solid_at_v(y, level, &cell),
                                    blocks.is_solid(chunk.drawn(lx, row, lz)),
                                    "level {level}, block ({x}, {y}, {z}), its cell's top at {surface}"
                                );
                                checked += 1;
                                // In the row that holds the top, above it.
                                if y > surface && y.div_euclid(v) == surface.div_euclid(v) {
                                    above_the_top += 1;
                                }
                            }
                        }
                    }
                }
            }
            assert!(checked >= 40_000, "level {level}: {checked} blocks");
            assert!(
                level < 3 || above_the_top > 1000,
                "level 3: only {above_the_top} blocks above a top in its own row"
            );
        }
    }

    #[test]
    fn coarse_nodes_do_not_reflect_edits() {
        // A level>0 node samples the same seeded generation regardless of
        // an edit that would change the result at level 0 -- §4's "the far
        // field is geometry, not a world you can edit," made concrete.
        let mut world = World::new();
        let node = NodeKey::new(3, [0, 0, 0]); // extent 8 chunks, well above level 0
        let blocks = stone_blocks();

        let before = world.node_at(node, blocks);
        // An edit deep inside this node's volume, far from any chunk
        // boundary the sampling lattice would skip regardless.
        world.set_block(0, 0, 0, BlockId::AIR);
        let after = world.node_at(node, blocks);

        assert_eq!(
            before.is_some(),
            after.is_some(),
            "an edit changed a coarse node's emptiness"
        );
        match (before, after) {
            (Some(a), Some(b)) => {
                for x in 0..Chunk::SIZE {
                    for y in 0..Chunk::SIZE {
                        for z in 0..Chunk::SIZE {
                            assert_eq!(a.get(x, y, z), b.get(x, y, z), "x={x} y={y} z={z}");
                        }
                    }
                }
            }
            (None, None) => {}
            _ => unreachable!("checked above"),
        }
    }

    #[test]
    fn a_node_entirely_above_the_terrain_is_none() {
        let world = World::new();
        let node = NodeKey::new(2, [0, 100, 0]); // far above any plausible surface
        assert!(world.node_at(node, stone_blocks()).is_none());
    }

    // ── issue #387: the snapshot a mesh job holds ───────────────────────────

    /// A small deterministic generator for the tests below -- no `rand`, and
    /// the same 200 nodes every run (Rule 1 applies to tests' inputs too).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }

        fn range(&mut self, lo: i32, hi: i32) -> i32 {
            lo + (self.next() % (hi - lo) as u64) as i32
        }
    }

    /// The regions the edits of one world are filed under, each map by its
    /// `Arc`, so a test can see which ones an edit copied.
    fn region_maps(w: &WorldSnapshot) -> Vec<(RegionKey, Arc<RegionEdits>)> {
        w.edit_regions().map(|(k, m)| (k, Arc::clone(m))).collect()
    }

    /// Done-when (b): ten regions edited, a snapshot held, one more edit --
    /// exactly one region's map is copied; the other nine stay the very
    /// same allocation the snapshot holds.
    #[test]
    fn an_edit_while_a_snapshot_is_held_copies_only_its_region() {
        let mut world = World::new();
        // 512 blocks apart on x: one edit per region, ten regions.
        for region in 0..10 {
            world.set_block(region * 512, -40, 0, BlockId::STONE);
        }
        let snapshot = world.snapshot();
        let before = region_maps(&snapshot);
        assert_eq!(before.len(), 10);

        world.set_block(3 * 512 + 7, -40, 7, BlockId::STONE);

        let after = region_maps(&world);
        assert_eq!(after.len(), 10, "no new region: the edit was inside one");
        let changed: Vec<RegionKey> = before
            .iter()
            .zip(&after)
            .filter(|((_, b), (_, a))| !Arc::ptr_eq(b, a))
            .map(|((k, _), _)| *k)
            .collect();
        assert_eq!(changed, vec![(3, -1, 0)], "exactly one region was copied");
        let edits = |region: &RegionEdits| region.values().map(|e| e.len()).sum::<usize>();
        assert_eq!(edits(&after[3].1), 2, "the copy has the new edit");
        assert_eq!(edits(&before[3].1), 1, "the snapshot's region does not");
        assert_eq!(snapshot.edit_count(), 10);
        assert_eq!(world.edit_count(), 11);
    }

    /// `docs/WATER_FLOW.md` §6.5: in a region a flood has filled, a write copies
    /// the edits of its own chunk and no other's, or every step of the water costs
    /// the client all of them in the frame.
    #[test]
    fn an_edit_while_a_snapshot_is_held_copies_only_its_chunk() {
        let mut world = World::new();
        for x in 0..200 {
            for z in 0..200 {
                world.set_block(x, -40, z, BlockId::STONE);
            }
        }
        let chunks = |w: &WorldSnapshot| -> Vec<(ChunkCoord, Arc<ChunkEdits>)> {
            w.edited_chunks().map(|(c, e)| (c, Arc::clone(e))).collect()
        };
        let snapshot = world.snapshot();
        let before = chunks(&snapshot);
        assert_eq!(before.len(), 13 * 13);
        world.set_block(100, -40, 50, BlockId::AIR);
        world.set_block(101, -41, 50, BlockId::AIR);
        let after = chunks(&world);
        assert_eq!(after.len(), before.len());
        for ((chunk, old), (_, new)) in before.iter().zip(&after) {
            let own = *chunk == ChunkCoord::new(6, -3, 3);
            assert_eq!(Arc::ptr_eq(old, new), !own, "{chunk:?}");
        }
        assert_eq!(snapshot.edit_count(), 40_000);
        assert_eq!(world.edit_count(), 40_001);
        assert_eq!(
            snapshot.block_at(100, -40, 50, stone_blocks()),
            BlockId::STONE
        );
        assert_eq!(world.block_at(100, -40, 50, stone_blocks()), BlockId::AIR);
    }

    /// An edit taken away leaves nothing behind: the map is the one that never had
    /// it, and a snapshot from before still has it.
    #[test]
    fn an_edit_that_is_removed_was_never_there() {
        let mut edits = EditMap::default();
        for x in [-1, 0, 5, 511, 512] {
            edits.insert([x, 3, -9], BlockId(2));
        }
        let without = edits.clone();
        assert_eq!(edits.insert([5, 4, -9], BlockId(3)), None);
        assert_eq!(edits.insert([5, 4, -9], BlockId(4)), Some(BlockId(3)));
        edits.insert([900, 0, 0], BlockId(5));
        let with = edits.clone();
        assert_eq!(edits.remove(&[5, 5, -9]), None, "no edit is there");
        assert_eq!(edits.remove(&[5, 4, -9]), Some(BlockId(4)));
        assert_eq!(edits.remove(&[900, 0, 0]), Some(BlockId(5)));
        assert_eq!(edits, without);
        assert_eq!((with.len(), edits.len()), (7, 5));
        assert_eq!(with.get(&[5, 4, -9]), Some(&BlockId(4)));

        // And a chunk's all at once: 0 and 5 are in one.
        assert_eq!(edits.clear_chunk(ChunkCoord::new(0, 0, -1)), 2);
        assert_eq!(edits.clear_chunk(ChunkCoord::new(0, 0, -1)), 0);
        let left: Vec<i32> = edits.iter().map(|(p, _)| p[0]).collect();
        assert_eq!(left, [-1, 511, 512]);
        for x in left {
            edits.clear_chunk(ChunkCoord::from_block(x, 3, -9));
        }
        assert!(edits.is_empty());
        assert_eq!(edits, EditMap::default());
    }

    /// A box of chunks finds what a walk over every edit finds in it, over the
    /// borders of regions too, and in the same order.
    #[test]
    fn a_box_of_chunks_finds_every_edit_in_it_and_no_other() {
        let mut rng = Lcg(0x346);
        let mut edits = EditMap::default();
        for n in 0..3000 {
            let p = [0; 3].map(|_| rng.range(-1100, 1100));
            edits.insert(p, BlockId(n % 7));
        }
        let mut found = 0;
        for _ in 0..200 {
            let lo = [0; 3].map(|_| rng.range(-70, 60));
            let hi = lo.map(|l| l + rng.range(0, 40));
            let [from, to] = [lo, hi].map(|[x, y, z]| ChunkCoord::new(x, y, z));
            let inside = |c: ChunkCoord| {
                let c = [c.x, c.y, c.z];
                (0..3).all(|i| (lo[i]..hi[i]).contains(&c[i]))
            };
            let wanted: Vec<_> = edits.chunks().filter(|&(c, _)| inside(c)).collect();
            assert_eq!(edits.chunks_in(from, to).collect::<Vec<_>>(), wanted);
            let [a, b] = [from, to].map(|c| c.world_block());
            assert_eq!(edits.any_in_box(a, b), !wanted.is_empty(), "{lo:?} {hi:?}");
            // And a box whose sides are no chunk's.
            let [a, b] = [a.map(|c| c + 3), b.map(|c| c - 5)];
            let inside = |p: [i32; 3]| (0..3).all(|i| (a[i]..b[i]).contains(&p[i]));
            let cells: Vec<_> = edits.iter().filter(|&(p, _)| inside(p)).collect();
            assert_eq!(edits.any_in_box(a, b), !cells.is_empty(), "{lo:?} {hi:?}");
            let threes = cells.into_iter().filter(|&(_, block)| block == BlockId(3));
            let threes: Vec<_> = threes.collect();
            let of_threes = edits.in_box(a, b, |block| block == BlockId(3));
            assert_eq!(of_threes.collect::<Vec<_>>(), threes);
            found += wanted.len();
        }
        assert!(found > 1000, "only {found}: the boxes are empty");
        assert_eq!(edits.iter().count(), edits.len());
    }

    /// A box may be as high as the world, and then a column's chunks come from the
    /// lowest up, over the borders of regions too: daylight is followed down along
    /// them (`docs/LIGHT.md` §5.1).
    #[test]
    fn the_chunks_of_a_column_come_from_the_lowest_up() {
        let mut edits = EditMap::default();
        for n in 0..60 {
            let y = n * 37 % 60 * 30 - 900;
            edits.insert([498 + n % 3 * 16, y, 5], BlockId::AIR);
        }
        let lo = ChunkCoord::new(31, i32::MIN, 0);
        let hi = ChunkCoord::new(34, i32::MAX, 1);
        let chunks: Vec<_> = edits.chunks_in(lo, hi).map(|(c, _)| c).collect();
        assert_eq!(chunks.len(), 60);
        for x in 31..34 {
            let column: Vec<_> = chunks.iter().filter(|c| c.x == x).map(|c| c.y).collect();
            assert_eq!(column.len(), 20);
            assert!(column.is_sorted_by(|a, b| a < b), "{x}: {column:?}");
        }
    }

    /// The plants round a place are those in its cube, by position, on both sides of
    /// a region's border and with a flood between them (`docs/SEASONS.md` §8.2).
    #[test]
    fn the_plants_near_are_those_in_the_cube() {
        let plant = BlockId(77);
        let blocks = TerrainBlocks {
            plant,
            ..stone_blocks()
        };
        let mut world = World::new();
        let near = [
            [496, 3, -19],
            [497, 3, -20],
            [508, 19, 12],
            [512, -13, -4],
            [528, 9, 0],
        ];
        let outside = [
            [495, 3, -4],
            [529, 3, -4],
            [510, -14, -4],
            [510, 20, -4],
            [510, 3, -21],
            [510, 3, 13],
        ];
        for [x, y, z] in near.into_iter().rev().chain(outside) {
            world.set_block(x, y, z, plant);
        }
        for n in 0..900 {
            world.set_block(495 + n % 30, 5, n / 30 - 20, blocks.water);
        }
        assert_eq!(world.plants_near([512, 3, -4], 16, blocks), near);
        assert_eq!(
            world.plants_near([512, 3, -4], 16, stone_blocks()),
            [] as [[i32; 3]; 0]
        );
    }

    /// `docs/WATER_FLOW.md` D13: a chunk that is handed over whole replaces what
    /// was there. Merged, a cell that went back to the generator's while the chunk
    /// was away would keep its old edit for ever.
    #[test]
    fn a_chunk_that_is_loaded_replaces_the_one_that_was_there() {
        let blocks = stone_blocks();
        let coord = ChunkCoord::new(2, -4, -1);
        let [x, y, z] = coord.world_block();
        let mut away = World::new();
        away.set_block(x + 1, y + 2, z + 3, BlockId::AIR);
        let mut home = away.clone();
        home.set_block(x + 7, y + 7, z + 7, BlockId::AIR);
        home.set_block(x + 16, y, z, BlockId::AIR);
        home.load_chunk_edits(coord, &away.edited_chunk_at(coord, blocks), blocks);
        assert_eq!(home.block_at(x + 1, y + 2, z + 3, blocks), BlockId::AIR);
        assert_eq!(home.block_at(x + 7, y + 7, z + 7, blocks), BlockId::STONE);
        let next = home.block_at(x + 16, y, z, blocks);
        assert_eq!(next, BlockId::AIR, "the chunk beside it is left alone");
        assert_eq!(home.edit_count(), 2);
    }

    /// Without a snapshot held, an edit copies nothing at all: the maps are
    /// uniquely owned and `make_mut` writes in place.
    #[test]
    fn an_edit_with_no_snapshot_held_copies_nothing() {
        let mut world = World::new();
        for region in 0..3 {
            world.set_block(region * 512, -40, 0, BlockId::STONE);
        }
        let before: Vec<*const RegionEdits> =
            world.edit_regions().map(|(_, m)| Arc::as_ptr(m)).collect();
        world.set_block(1, -40, 1, BlockId::STONE);
        let after: Vec<*const RegionEdits> =
            world.edit_regions().map(|(_, m)| Arc::as_ptr(m)).collect();
        assert_eq!(before, after, "an unshared region was reallocated");
    }

    /// Done-when (c): the snapshot and `World::node_at` agree on 200 random
    /// level-0 nodes whose borders carry edits -- the shared implementation
    /// (Rule 5) sees the same overlay from both sides.
    #[test]
    fn the_snapshot_and_the_world_agree_on_200_nodes_with_edits_on_their_borders() {
        let blocks = stone_blocks();
        let mut rng = Lcg(0x387);
        let mut world = World::new();
        let mut nodes = Vec::new();
        for _ in 0..200 {
            let node = NodeKey::new(0, [rng.range(-6, 6), rng.range(-2, 5), rng.range(-6, 6)]);
            let o = node.world_origin();
            let s = Chunk::SIZE as i32;
            // One edit on each of two opposite faces of the node, and one just
            // outside it (its neighbour's border cell), alternating solid and
            // air so both kinds of edit are exercised.
            let block = if rng.next().is_multiple_of(2) {
                BlockId::STONE
            } else {
                BlockId::AIR
            };
            world.set_block(o[0], o[1] + rng.range(0, s), o[2] + rng.range(0, s), block);
            world.set_block(
                o[0] + s - 1,
                o[1] + rng.range(0, s),
                o[2] + rng.range(0, s),
                block,
            );
            world.set_block(
                o[0] - 1,
                o[1] + rng.range(0, s),
                o[2] + rng.range(0, s),
                block,
            );
            nodes.push(node);
        }
        let snapshot = Arc::new(world.snapshot());
        assert_eq!(snapshot.edit_count(), world.edit_count());
        let mut differed = 0;
        for node in nodes {
            let from_world = world.node_at(node, blocks);
            let from_snapshot = snapshot.node_at(node, blocks);
            assert_eq!(from_world, from_snapshot, "{node:?}");
            // The edits on this node's borders changed it from unedited
            // terrain somewhere, or the test is comparing two generators.
            let unedited = world.unedited_chunk(node.chunk_origin(), blocks);
            if from_world != (!unedited.is_empty()).then_some(NodeChunk::Uniform(unedited)) {
                differed += 1;
            }
        }
        assert!(
            differed > 100,
            "only {differed} of 200 nodes were changed by their edits: the test sees nothing"
        );
    }

    /// Done-when (d): a snapshot taken, then 1,000 edits, then the snapshot's
    /// `node_at` -- the old blocks. The snapshot is immutable; the edits are
    /// the world's alone.
    #[test]
    fn a_snapshot_does_not_see_edits_made_after_it_was_taken() {
        let blocks = stone_blocks();
        let mut world = World::new();
        let node = NodeKey::new(0, [0, sky_over(&world, 0, 0).div_euclid(16), 0]); // sky
        let o = node.world_origin();
        world.set_block(o[0], o[1], o[2], BlockId::STONE); // so neither side is "empty"
        let snapshot = Arc::new(world.snapshot());
        let before = snapshot.node_at(node, blocks);

        let s = Chunk::SIZE as i32;
        let mut placed = 0;
        'fill: for y in 1..s {
            for z in 0..s {
                for x in 0..s {
                    if placed == 1000 {
                        break 'fill;
                    }
                    world.set_block(o[0] + x, o[1] + y, o[2] + z, BlockId::STONE);
                    placed += 1;
                }
            }
        }
        assert_eq!(placed, 1000);
        assert_eq!(world.edit_count(), 1001);
        assert_eq!(snapshot.edit_count(), 1, "the snapshot grew");

        assert_eq!(
            snapshot.node_at(node, blocks),
            before,
            "the snapshot changed"
        );
        let after = world
            .node_at(node, blocks)
            .expect("the world has 1,001 blocks here");
        assert_ne!(before.as_ref(), Some(&after), "the world did not change");
        assert_eq!(
            snapshot.block_at(o[0] + 5, o[1] + 1, o[2] + 5, blocks),
            BlockId::AIR,
            "an old block in the snapshot"
        );
        assert_eq!(
            world.block_at(o[0] + 5, o[1] + 1, o[2] + 5, blocks),
            BlockId::STONE
        );
    }

    /// A clone of the world counts itself and nothing else: the edits come by
    /// reference, equality ignores the count, and the hash never sees it.
    #[test]
    fn a_clone_bumps_the_generation_and_shares_the_edits() {
        let mut world = World::new();
        world.set_block(0, -40, 0, BlockId::STONE);
        world.set_block(512, -40, 0, BlockId::STONE);
        assert_eq!(world.clone_generation(), 0);
        let copy = world.clone();
        assert_eq!(copy.clone_generation(), 1);
        assert_eq!(copy.clone().clone_generation(), 2);
        assert_eq!(copy, world, "a clone is the same world");
        for ((_, a), (_, b)) in world.edit_regions().zip(copy.edit_regions()) {
            assert!(Arc::ptr_eq(a, b), "a clone copied the edits");
        }
        assert_eq!(world.clone_bytes(), 2 * 14);
    }

    /// `certainly_solid_at`'s own contract: "level 0 is the real world as far
    /// as edits go" -- a coarser level samples the generator and ignores the
    /// overlay, the same rule `node_at` follows for coarse nodes.
    #[test]
    fn certainly_solid_at_consults_edits_at_level_0_only() {
        let mut world = World::new();
        let surface = world.surface_height(16, 16);
        let deep = [16, surface - 30, 16];
        assert!(
            world.certainly_solid_at(deep[0], deep[1], deep[2], surface, stone_blocks()),
            "deep rock is solid before the edit"
        );
        world.set_block(deep[0], deep[1], deep[2], BlockId::AIR);
        assert!(
            !world.certainly_solid_at(deep[0], deep[1], deep[2], surface, stone_blocks()),
            "level 0 sees the dug-out block"
        );
        let cell = world.cell_ground(16, 16, 2);
        assert!(
            world.certainly_solid_at_v(deep[1], 1, &cell),
            "level 1 is the generator alone: the hole is not in it"
        );
    }

    /// `EditMap::any_in_box`, the sky test's primitive, looks across region
    /// boundaries and respects every axis's bounds.
    #[test]
    fn any_in_box_finds_edits_across_regions_and_respects_the_bounds() {
        let mut edits = EditMap::default();
        assert!(!edits.any_in_box([0, 0, 0], [16, 16, 16]));
        edits.insert([511, 700, 5], BlockId::STONE); // region (0, 1, 0)
        edits.insert([512, 700, 5], BlockId::STONE); // region (1, 1, 0)
        assert!(
            edits.any_in_box([500, 700, 0], [520, 701, 16]),
            "spans two regions"
        );
        assert!(
            edits.any_in_box([511, 700, 5], [512, 701, 6]),
            "exactly one cell"
        );
        // The box's last cell is the first cell of its region: the upper
        // bound's own region must be looked at, not stopped short of.
        assert!(
            edits.any_in_box([512, 700, 5], [513, 701, 6]),
            "a one-cell box at the start of a region"
        );
        assert!(
            edits.any_in_box([400, 690, 0], [513, 710, 16]),
            "a box whose last x cell is exactly the second region's first"
        );
        assert!(
            !edits.any_in_box([511, 701, 5], [512, 702, 6]),
            "y just above"
        );
        assert!(
            !edits.any_in_box([511, 700, 6], [512, 701, 7]),
            "z just beside"
        );
        assert!(
            !edits.any_in_box([0, 700, 0], [511, 701, 16]),
            "x just short"
        );
        assert!(!edits.any_in_box([520, 0, 0], [500, 1, 1]), "an empty box");
        assert_eq!(edits.len(), 2);
        assert_eq!(EditMap::region_key([-1, -1, -1]), (-1, -1, -1));
        assert_eq!(EditMap::region_key([511, 0, 512]), (0, 0, 1));
    }
}
