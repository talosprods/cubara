//! The world as the rule of the water reads it (`docs/WATER_FLOW.md` §4.1 and §6.4):
//! what a block is to it, a chunk's codes worked out at once, and the chunks round one
//! looked up once.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

use cubara_voxel::{BlockId, Chunk, ChunkCoord, GenWater, FLUID_REACH};

use super::{
    dependents, flowing, pinned, river, spread_mask, standing, structural, Change, FluidView,
    Stratum, FALLING, OPEN, POOL, REACH, READS, SOLID, SOURCE, STILL,
};
use crate::world::WorldSnapshot;
use crate::TerrainBlocks;

// The blocks that move are the levels and then the fall, and so are their codes.
const _: () = assert!(flowing(FLUID_REACH + 1) == FALLING);

/// The code of the generator's own `water` at height `y`.
pub(crate) fn generated(water: GenWater, y: i32) -> u8 {
    match water.flow {
        0 if water.pool => POOL,
        0 => STILL,
        _ if y == water.top => river(REACH[usize::from(water.fill16)]),
        _ => river(0),
    }
}

/// The code of `block`, in a cell where the generator alone has `gen`.
pub fn code_of(block: BlockId, gen: u8, blocks: &TerrainBlocks) -> u8 {
    if block == BlockId::AIR {
        OPEN
    } else if block == blocks.water {
        // Water where the generator has it is the generator's, whoever put it back.
        if pinned(gen) {
            gen
        } else {
            SOURCE
        }
    } else {
        let level = blocks.moving_water.iter().position(|&b| b == block);
        level.map_or(SOLID, |level| flowing(level as u8 + 1))
    }
}

/// The block a cell of this code holds, for a cell the rule may change: it makes and
/// takes water, never rock.
pub fn block_of(code: u8, blocks: &TerrainBlocks) -> BlockId {
    match code {
        OPEN => BlockId::AIR,
        SOLID => unreachable!("the water's rule makes no rock"),
        _ if standing(code) => blocks.water,
        _ => blocks.moving_water[usize::from(code - flowing(1))],
    }
}

/// One chunk's codes, by [`ChunkCoord::local_index`].
#[derive(Debug)]
pub struct FluidCells {
    /// What is there.
    cell: [u8; Chunk::VOLUME],
    /// What the generator alone has there.
    gen: [u8; Chunk::VOLUME],
    /// Which way the water in a cell runs ([`FluidView::spread`]), kept from when it is
    /// first asked: [`UNASKED`] until then.
    spread: [AtomicU8; Chunk::VOLUME],
}

/// No answer of [`spread_mask`], which is four bits.
const UNASKED: u8 = u8::MAX;

impl FluidCells {
    /// What is at `p`, a block of this chunk.
    pub fn cell(&self, p: [i32; 3]) -> u8 {
        self.cell[usize::from(ChunkCoord::local_index(p))]
    }

    /// What the generator alone has there.
    pub fn gen(&self, p: [i32; 3]) -> u8 {
        self.gen[usize::from(ChunkCoord::local_index(p))]
    }

    /// `block` was written at `p`, a block of this chunk. Whether that was a
    /// [`structural`] change: then the answers kept for the cells
    /// [`that_read`] `p` have to be [forgotten](Self::forget).
    pub fn put(&mut self, p: [i32; 3], block: BlockId, blocks: &TerrainBlocks) -> bool {
        let code = code_of(block, self.gen(p), blocks);
        let was = &mut self.cell[usize::from(ChunkCoord::local_index(p))];
        structural(std::mem::replace(was, code), code)
    }

    /// Forgets which way the water at `n` runs.
    pub fn forget(&mut self, n: [i32; 3]) {
        *self.spread[usize::from(ChunkCoord::local_index(n))].get_mut() = UNASKED;
    }
}

/// Every cell whose kept answer ([`FluidView::spread`]) may have read the cell at `p`.
pub fn that_read(p: [i32; 3], cell: impl FnMut([i32; 3])) {
    dependents(p, true, cell, |_| {});
}

impl WorldSnapshot {
    /// The water's codes of `chunk`, edits and all.
    pub fn fluid_cells(&self, chunk: ChunkCoord, blocks: TerrainBlocks) -> Box<FluidCells> {
        let gen = self.worldgen.fluid_codes(chunk, blocks);
        let mut cell = gen;
        for &(at, block) in self.chunk_edits(chunk) {
            let at = usize::from(at);
            cell[at] = code_of(block, gen[at], &blocks);
        }
        Box::new(FluidCells {
            cell,
            gen,
            spread: std::array::from_fn(|_| AtomicU8::new(UNASKED)),
        })
    }
}

/// The chunks round one, each looked up once: what the rule reads when it is asked of a
/// cell of that chunk. A read is then two shifts and an index.
pub struct Window<'a> {
    /// The lowest of the 27.
    lowest: ChunkCoord,
    chunks: [Option<&'a FluidCells>; 27],
}

impl<'a> Window<'a> {
    /// The chunks round `centre`, by `find`. One it does not have must not be read:
    /// [`chunks_read`] names those that are.
    pub fn round(
        centre: ChunkCoord,
        mut find: impl FnMut(ChunkCoord) -> Option<&'a FluidCells>,
    ) -> Self {
        let lowest = ChunkCoord::new(centre.x - 1, centre.y - 1, centre.z - 1);
        Self {
            lowest,
            chunks: std::array::from_fn(|i| find(the_chunk(lowest, i))),
        }
    }

    /// [`Stratum::ask`] of this window. A function of this crate and not one of every
    /// caller's own making: a test build works out this crate's code at full speed only.
    pub fn ask(&self, stratum: Stratum, p: [i32; 3]) -> Option<Change> {
        stratum.ask(self, p)
    }

    /// The chunk that holds `p`.
    fn at(&self, p: [i32; 3]) -> &'a FluidCells {
        let at = which_chunk(self.lowest, ChunkCoord::from_block(p[0], p[1], p[2]));
        self.chunks[at].expect("the chunk was named by `chunks_read`")
    }
}

/// The chunk of number `i` in the 3 x 3 x 3 from `lowest`.
fn the_chunk(lowest: ChunkCoord, i: usize) -> ChunkCoord {
    let i = i as i32;
    ChunkCoord::new(lowest.x + i % 3, lowest.y + i / 3 % 3, lowest.z + i / 9)
}

/// The number of `chunk` there.
fn which_chunk(lowest: ChunkCoord, chunk: ChunkCoord) -> usize {
    let [x, y, z] = [chunk.x - lowest.x, chunk.y - lowest.y, chunk.z - lowest.z];
    debug_assert!([x, y, z].iter().all(|v| (0..3).contains(v)));
    (x + 3 * (y + 3 * z)) as usize
}

/// The chunks the rule may read when it is asked of `cells`, which lie in `centre`:
/// that one, and each neighbour one of them is near enough to.
pub fn chunks_read(centre: ChunkCoord, cells: &[(ChunkCoord, [i32; 3])]) -> Vec<ChunkCoord> {
    let lowest = ChunkCoord::new(centre.x - 1, centre.y - 1, centre.z - 1);
    let mut read = [false; 27];
    for &(_, [x, y, z]) in cells {
        let lo = ChunkCoord::from_block(x - READS, y - 1, z - READS);
        let hi = ChunkCoord::from_block(x + READS, y + 1, z + READS);
        for cz in lo.z..=hi.z {
            for cy in lo.y..=hi.y {
                for cx in lo.x..=hi.x {
                    read[which_chunk(lowest, ChunkCoord::new(cx, cy, cz))] = true;
                }
            }
        }
    }
    (0..read.len())
        .filter(|&i| read[i])
        .map(|i| the_chunk(lowest, i))
        .collect()
}

impl FluidView for Window<'_> {
    fn cell(&self, p: [i32; 3]) -> u8 {
        self.at(p).cell(p)
    }

    fn gen(&self, p: [i32; 3]) -> u8 {
        self.at(p).gen(p)
    }

    fn spread(&self, n: [i32; 3]) -> u8 {
        let kept = &self.at(n).spread[usize::from(ChunkCoord::local_index(n))];
        let mask = kept.load(Relaxed);
        if mask != UNASKED {
            return mask;
        }
        let mask = spread_mask(self, n);
        kept.store(mask, Relaxed);
        mask
    }
}
