//! Running the water (`docs/WATER_FLOW.md` §6.2 to §6.5): in which chunks it runs, the
//! codes its rule reads, kept from one tick to the next, and what the clients are told.
//! The rule itself is [`cubara_world::fluid`]'s, and what waits is the world's.

use std::collections::BTreeMap;
use std::sync::Arc;

use cubara_voxel::{BlockId, ChunkCoord};
use cubara_world::fluid::{
    self, block_of, chunks_read, that_read, Change, FluidCells, FluidQueue, FluidWorld, Stratum,
    Window, FLUID_BUDGET, FLUID_RADIUS_V,
};
use cubara_world::{ChunkEdits, TerrainBlocks, World};

use crate::{Effect, Server};

#[cfg(test)]
mod tests;

// No water moves where somebody near it is not told (`docs/WATER_FLOW.md` §6.6).
const _: () = assert!(
    FLUID_RADIUS_V == crate::view::VIEW_VERTICAL
        && fluid::FLUID_RADIUS_H <= crate::view::VIEW_RADIUS,
    "water runs in chunks a player there is told of"
);

/// How many chunks' codes are kept, at 12 KB each: more than the front of a large flood
/// touches in a step, so a chunk is worked out once while the water passes through it.
const CACHE_CHUNKS: usize = 1024;

/// The codes of the chunks the rule read last.
///
/// **It never changes a result**: it is not saved, hashed or compared, and what it does
/// not have is worked out on the spot. It has one owner, the server, who tells it of
/// everything that is written.
struct Cache {
    chunks: BTreeMap<ChunkCoord, Kept>,
    cap: usize,
    /// How many chunks were worked out since [`FluidTick::built`] last asked.
    built: usize,
}

struct Kept {
    cells: Box<FluidCells>,
    /// The tick it was last read.
    used: u64,
}

impl Cache {
    fn new(cap: usize) -> Self {
        Self {
            chunks: BTreeMap::new(),
            cap,
            built: 0,
        }
    }

    /// Has `chunk` for whoever reads next.
    fn keep(&mut self, chunk: ChunkCoord, now: u64, make: impl FnOnce() -> Box<FluidCells>) {
        let built = &mut self.built;
        let kept = self.chunks.entry(chunk).or_insert_with(|| {
            *built += 1;
            Kept {
                cells: make(),
                used: now,
            }
        });
        kept.used = now;
    }

    /// `block` was written at `p`.
    fn wrote(&mut self, p: [i32; 3], block: BlockId, blocks: &TerrainBlocks) {
        // Of a chunk that is not kept nothing says what was there, and a neighbour that
        // is kept may have read it.
        let structural = match self.chunks.get_mut(&chunk_of(p)) {
            Some(kept) => kept.cells.put(p, block, blocks),
            None => true,
        };
        if structural {
            that_read(p, |n| {
                if let Some(kept) = self.chunks.get_mut(&chunk_of(n)) {
                    kept.cells.forget(n);
                }
            });
        }
    }

    /// Forgets `chunk`, written whole, and its neighbours, which have read it.
    fn drop_round(&mut self, chunk: ChunkCoord) {
        self.chunks.retain(|c, _| {
            [c.x - chunk.x, c.y - chunk.y, c.z - chunk.z]
                .iter()
                .any(|d| d.abs() > 1)
        });
    }

    /// Forgets the chunks read longest ago, until there are `cap`.
    fn trim(&mut self) {
        let over = self.chunks.len().saturating_sub(self.cap);
        if over == 0 {
            return;
        }
        let mut oldest: Vec<(u64, ChunkCoord)> = self
            .chunks
            .iter()
            .map(|(&chunk, kept)| (kept.used, chunk))
            .collect();
        oldest.sort_unstable();
        for (_, chunk) in oldest.into_iter().take(over) {
            self.chunks.remove(&chunk);
        }
    }
}

fn chunk_of(p: [i32; 3]) -> ChunkCoord {
    ChunkCoord::from_block(p[0], p[1], p[2])
}

/// What the server keeps to run the water with. None of it is state of the world.
pub(crate) struct Fluids {
    cache: Cache,
    /// The players' chunks when water was last woken round them.
    round: Vec<ChunkCoord>,
    /// Whether some that should wake still sleep: there were too many for one tick.
    waking: bool,
    last: FluidTick,
}

impl Default for Fluids {
    fn default() -> Self {
        Self {
            cache: Cache::new(CACHE_CHUNKS),
            round: Vec::new(),
            waking: true,
            last: FluidTick::default(),
        }
    }
}

/// What one tick of the water did, for whoever measures it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FluidTick {
    /// Cells asked, of what stands and of what moves.
    pub asked_standing: usize,
    pub asked_moving: usize,
    /// Cells that changed.
    pub changed: usize,
    /// Chunks whose codes were worked out, and that are kept.
    pub built: usize,
    pub kept: usize,
}

/// The world a step works on: behind the cache.
struct Running<'a> {
    world: &'a mut World,
    cache: &'a mut Cache,
    blocks: TerrainBlocks,
    now: u64,
}

impl Running<'_> {
    /// On a tick that worked out no chunk, works out one that the cells next in line will
    /// read and that is not kept.
    ///
    /// A hole dug beside water is asked about a step later, and may need the codes of eight
    /// chunks at once. This spreads them over the ticks before, so that no frame pays for
    /// more than one.
    fn look_ahead(&mut self, waiting: &FluidQueue, runs: impl Fn(ChunkCoord) -> bool) {
        if self.cache.built > 0 {
            return;
        }
        let mut next: Vec<(ChunkCoord, [i32; 3])> = waiting
            .waiting()
            .take_while(|cell| cell.due.is_some())
            .take(FLUID_BUDGET)
            .map(|cell| (chunk_of(cell.at), cell.at))
            .filter(|&(chunk, _)| runs(chunk))
            .collect();
        next.sort_unstable();
        let missing = next
            .chunk_by(|a, b| a.0 == b.0)
            .flat_map(|of_one_chunk| chunks_read(of_one_chunk[0].0, of_one_chunk))
            .find(|chunk| !self.cache.chunks.contains_key(chunk));
        if let Some(chunk) = missing {
            let make = || self.world.fluid_cells(chunk, self.blocks);
            self.cache.keep(chunk, self.now, make);
        }
    }
}

impl FluidWorld for Running<'_> {
    fn work_out(&mut self, stratum: Stratum, cells: &[(ChunkCoord, [i32; 3])]) -> Vec<Change> {
        let mut found = Vec::new();
        for of_one_chunk in cells.chunk_by(|a, b| a.0 == b.0) {
            let chunk = of_one_chunk[0].0;
            for near in chunks_read(chunk, of_one_chunk) {
                let make = || self.world.fluid_cells(near, self.blocks);
                self.cache.keep(near, self.now, make);
            }
            let kept = &self.cache.chunks;
            let view = Window::round(chunk, |c| kept.get(&c).map(|kept| &*kept.cells));
            found.extend(
                of_one_chunk
                    .iter()
                    .filter_map(|&(_, p)| view.ask(stratum, p)),
            );
        }
        found
    }

    fn set(&mut self, p: [i32; 3], code: u8) {
        let block = block_of(code, &self.blocks);
        self.world.set_block(p[0], p[1], p[2], block);
        self.cache.wrote(p, block, &self.blocks);
    }
}

impl Server {
    /// One tick of the water (`docs/WATER_FLOW.md` §6.3).
    ///
    /// It runs within a few chunks of every player's body, wherever his camera is; a
    /// server with nobody on it lets all of it wait.
    pub(crate) fn tick_fluids(&mut self) {
        self.fluids.last = FluidTick::default();
        let Some(blocks) = self.terrain else {
            return;
        };
        if self.world.fluids().is_empty() {
            return;
        }
        let now = self.sim.tick;
        let round: Vec<ChunkCoord> = self
            .sim
            .players()
            .map(|(_, player)| chunk_of(crate::block_of(player.pos)))
            .collect();
        let near = |chunk| fluid::near_a_player(&round, chunk);
        let runs = |chunk| near(chunk).is_some();
        let world = Arc::make_mut(&mut self.world);
        // Out of the world while the world is written.
        let mut waiting = std::mem::take(world.fluids_mut());
        if self.fluids.waking || self.fluids.round != round {
            self.fluids.waking = !waiting.wake(now, near);
        }
        let mut running = Running {
            world,
            cache: &mut self.fluids.cache,
            blocks,
            now,
        };
        let stepped = fluid::step(&mut running, &mut waiting, now, FLUID_BUDGET, runs);
        running.look_ahead(&waiting, runs);
        *running.world.fluids_mut() = waiting;
        self.fluids.cache.trim();
        self.fluids.last = FluidTick {
            asked_standing: stepped.asked_standing,
            asked_moving: stepped.asked_moving,
            changed: stepped.changes.len(),
            built: std::mem::take(&mut self.fluids.cache.built),
            kept: self.fluids.cache.chunks.len(),
        };
        self.fluids.round = round;
        self.tell_of(&stepped.changes, &blocks);
    }

    /// One batch a chunk to every client that sees the chunk.
    fn tell_of(&mut self, changes: &[Change], blocks: &TerrainBlocks) {
        let mut chunks: BTreeMap<ChunkCoord, ChunkEdits> = BTreeMap::new();
        for change in changes {
            let cell = (
                ChunkCoord::local_index(change.at),
                block_of(change.to, blocks),
            );
            chunks.entry(chunk_of(change.at)).or_default().push(cell);
        }
        for (chunk, mut cells) in chunks {
            cells.sort_unstable_by_key(|&(cell, _)| cell);
            self.publish_at(chunk.world_block(), Effect::Edits { chunk, cells });
        }
    }

    /// What the last tick of the water did.
    pub fn fluid_tick(&self) -> FluidTick {
        self.fluids.last
    }

    /// The water's codes of `chunk` and of those round it are not what they were: it was
    /// written whole, by a load or a shard.
    pub(crate) fn fluids_were_replaced(&mut self, chunk: ChunkCoord) {
        self.fluids.cache.drop_round(chunk);
    }

    /// `block` was written at `p` by somebody who is not the water.
    pub(crate) fn fluids_were_edited(
        &mut self,
        p: [i32; 3],
        block: BlockId,
        blocks: &TerrainBlocks,
    ) {
        self.fluids.cache.wrote(p, block, blocks);
    }
}
