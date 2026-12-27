//! What a job finds in the place of plain stone.
//!
//! In a world whose rock lies in layers (`docs/ROCK_LAYERS.md`): the rock of the
//! block's bed, and at level 0 the ore in it. In every other, today's game's too:
//! the iron of the noise and the colours of a giant canyon. Nothing here says where
//! stone is; that is [`WorldGen::layer_at`]'s, and it is asked first, so no ore lies
//! in the soil.

use std::cell::{OnceCell, RefCell};

use cubara_voxel::{BlockId, Chunk};

use super::layers::{Bed, Corners, Layers};
use super::{OreSet, TerrainBlocks, WorldGen};

/// The rock for one job.
pub(super) struct Rocks<'a> {
    gen: &'a WorldGen,
    pub(super) blocks: TerrainBlocks,
    reads: Reads<'a>,
}

enum Reads<'a> {
    /// A world without layers.
    Noise,
    /// Nobody asks which rock it is.
    Unnamed,
    /// Blocks asked one by one, each for itself.
    Alone(&'a Layers),
    Chunk(&'a Layers, ChunkRocks),
    Cells(&'a Layers, Cells<'a>),
}

/// The blocks of one chunk of level 0, from the lowest: all made with the first that
/// is asked, for a chunk of air or of soil asks none.
struct ChunkRocks {
    origin: [i32; 3],
    made: OnceCell<Box<[BlockId; Chunk::VOLUME]>>,
}

/// The cells of a coarse node, over the blocks `lo` to `hi`: asked along the ground
/// only, so what one works out is kept for the next.
struct Cells<'a> {
    lo: [i32; 3],
    hi: [i32; 3],
    corners: RefCell<Option<Corners<'a>>>,
}

#[cfg(test)]
thread_local! {
    /// How many cells of coarse nodes this thread asked the rock of.
    pub(super) static CELLS_ASKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl<'a> Rocks<'a> {
    fn new(
        gen: &'a WorldGen,
        blocks: TerrainBlocks,
        reads: impl FnOnce(&'a Layers) -> Reads<'a>,
    ) -> Self {
        Self {
            gen,
            blocks,
            reads: gen.maps.rock_layers().map_or(Reads::Noise, reads),
        }
    }

    /// For blocks that have nothing to do with each other.
    pub(super) fn alone(gen: &'a WorldGen, blocks: TerrainBlocks) -> Self {
        Self::new(gen, blocks, Reads::Alone)
    }

    /// For who wants to know whether a block is stone, and not which: plain stone
    /// for every rock of the layers.
    pub(super) fn unnamed(gen: &'a WorldGen, blocks: TerrainBlocks) -> Self {
        Self::new(gen, blocks, |_| Reads::Unnamed)
    }

    /// For the chunk whose lowest block is `origin`; `gen` is that of its job.
    pub(super) fn chunk(gen: &'a WorldGen, blocks: TerrainBlocks, origin: [i32; 3]) -> Self {
        let made = OnceCell::new();
        Self::new(gen, blocks, |layers| {
            Reads::Chunk(layers, ChunkRocks { origin, made })
        })
    }

    /// For the coarse node over the blocks `lo` to `hi`, both included. Never an ore: a
    /// speck of it would be a patch 2, 4 or 8 blocks wide (`docs/ROCK_LAYERS.md` §3).
    pub(super) fn cells(
        gen: &'a WorldGen,
        blocks: TerrainBlocks,
        lo: [i32; 3],
        hi: [i32; 3],
    ) -> Self {
        let ores = if lo == hi { OreSet::EMPTY } else { blocks.ores };
        let blocks = TerrainBlocks { ores, ..blocks };
        let corners = RefCell::new(None);
        Self::new(gen, blocks, |layers| {
            Reads::Cells(layers, Cells { lo, hi, corners })
        })
    }

    /// Whether the rock lies in layers.
    pub(super) fn in_layers(&self) -> bool {
        !matches!(self.reads, Reads::Noise)
    }

    /// The column a coarse cell at `(x, z)` shows the rock of where its face stands
    /// for a block `at` this far into it: that block's own. (Without layers the
    /// cell's corner: a canyon's bands hardly differ between the two, and the world
    /// stays as it is.)
    pub(super) fn column(&self, [x, z]: [i32; 2], at: [u8; 2]) -> [i32; 2] {
        if self.in_layers() {
            [x + i32::from(at[0]), z + i32::from(at[1])]
        } else {
            [x, z]
        }
    }

    /// What stands at a block that is stone. `row` is the height whose rock is
    /// shown: the block's own, but where a coarse cell stands for a block that lies
    /// in another row.
    pub(super) fn stone(&self, [x, y, z]: [i32; 3], row: i32) -> BlockId {
        let rock = |bed: Bed| self.blocks.rock[usize::from(bed.rock)];
        match &self.reads {
            Reads::Noise => self.gen.stone_or_ore([x, y, z], row, self.blocks),
            Reads::Unnamed => self.blocks.stone,
            Reads::Alone(layers) => {
                let calms = self.gen.maps.calms([x, z], [x, z]);
                let mut open = self.gen.open().expect("a world with layers");
                let (bed, ore) = layers.block_at(calms, [x, row, z], &mut open);
                self.block(bed, ore)
            }
            Reads::Chunk(layers, chunk) => {
                let made = chunk.made.get_or_init(|| self.fill(layers, chunk.origin));
                let at = [x, row, z].map(|v| v as usize % Chunk::SIZE);
                made[at[0] + Chunk::SIZE * (at[1] + Chunk::SIZE * at[2])]
            }
            Reads::Cells(layers, cells) => {
                #[cfg(test)]
                CELLS_ASKED.with(|asked| asked.set(asked.get() + 1));
                let block = [x, row, z];
                let over = |lo: [i32; 3], hi: [i32; 3]| {
                    let calms = self.gen.maps.calms([lo[0], lo[2]], [hi[0], hi[2]]);
                    Corners::over(layers, calms, lo, hi)
                };
                let mut corners = cells.corners.borrow_mut();
                let corners = corners.get_or_insert_with(|| over(cells.lo, cells.hi));
                if corners.has(block) {
                    return rock(corners.bed_at(block).0);
                }
                // The floor of a pit that goes down under the node.
                rock(over(block, block).bed_at(block).0)
            }
        }
    }

    fn block(&self, bed: Bed, ore: bool) -> BlockId {
        let blocks = if ore {
            &self.blocks.ore
        } else {
            &self.blocks.rock
        };
        blocks[usize::from(bed.rock)]
    }

    fn fill(&self, layers: &Layers, origin: [i32; 3]) -> Box<[BlockId; Chunk::VOLUME]> {
        let mut beds = [Bed::default(); Chunk::VOLUME];
        let mut ore = [false; Chunk::VOLUME];
        let [x, _, z] = origin;
        let last = Chunk::SIZE as i32 - 1;
        let calms = self.gen.maps.calms([x, z], [x + last, z + last]);
        let mut open = self.gen.open().expect("a world with layers");
        layers.fill_with_ore(calms, origin, &mut open, &mut beds, &mut ore);
        let mut made = Box::new([self.blocks.stone; Chunk::VOLUME]);
        for ((made, bed), ore) in made.iter_mut().zip(beds).zip(ore) {
            *made = self.block(bed, ore);
        }
        made
    }
}
