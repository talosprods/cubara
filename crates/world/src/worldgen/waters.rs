//! The generator's own water, for whoever asks what stands or runs in a cell
//! (`docs/WATER_FLOW.md` §7.1), and what the rule of the water ([`crate::fluid`])
//! reads of land that no player has touched.

use cubara_voxel::{ChunkCoord, GenWater};

use super::*;
use crate::fluid;

/// The water at height `y` of the column `own`, for a cell the rule says holds some.
fn water_of(own: Ground, y: i32) -> GenWater {
    let top = own.water.expect("water stands in a wet column");
    if y > own.surface {
        GenWater {
            top,
            fill16: own.fill16,
            flow: own.flow,
            pool: own.pool,
        }
    } else {
        // Under the bed: a drowned cave, whose water stands whatever runs over it.
        GenWater {
            top,
            fill16: 16,
            flow: 0,
            pool: false,
        }
    }
}

impl WorldGen {
    /// **The water the generator has in the block `p`**, if it has any there: water by
    /// the cell rule ([`level0`](Self::level0), the one rule every path reads), where no
    /// tree stands -- a tree wins over what it overlaps, as in
    /// [`block_at`](Self::block_at). The rule is asked first: nearly every cell a
    /// player's box touches is not water, and only one that is pays for the trees round
    /// it.
    pub fn generated_water(&self, [x, y, z]: [i32; 3], blocks: TerrainBlocks) -> Option<GenWater> {
        let own = self.ground_at(x, z);
        if self.level0(x, y, z, own, &self.beside(x, z)) != Level0::Water {
            return None;
        }
        if let Some(oak) = blocks.oak {
            let trees = self.trees_over(x, z, blocks);
            let block = || self.tree_block_at(&trees, [x, y, z], || own.surface, oak);
            if !trees.is_empty() && block().is_some() {
                return None;
            }
        }
        Some(water_of(own, y))
    }

    /// What the rule of the water reads of every block of `chunk` as it is generated,
    /// by [`ChunkCoord::local_index`]: [`block_at`](Self::block_at)'s blocks, of which
    /// it only has to know whether they are solid, open or water, and which water.
    pub(crate) fn fluid_codes(
        &self,
        chunk: ChunkCoord,
        blocks: TerrainBlocks,
    ) -> [u8; Chunk::VOLUME] {
        let cells = ChunkCells::over(self, chunk.world_block());
        let trees = blocks
            .oak
            .map(|oak| (oak, self.trees_near(chunk.x, chunk.z, blocks)))
            .filter(|(_, trees)| !trees.is_empty());
        std::array::from_fn(|i| {
            let l = [
                i % Chunk::SIZE,
                i / Chunk::SIZE % Chunk::SIZE,
                i / Chunk::SIZE.pow(2),
            ];
            let (cell, own) = cells.at(l);
            let block = cells.block(l);
            let y = block[1];
            let a_tree = || {
                let part = |(oak, trees): &(Oak, TreeSet)| {
                    self.tree_block_at(trees, block, || own.surface, *oak)
                };
                trees.as_ref().and_then(part).is_some()
            };
            match cell {
                Level0::Ground | Level0::Sealed => fluid::SOLID,
                _ if a_tree() => fluid::SOLID,
                Level0::Water => fluid::generated(water_of(own, y), y),
                Level0::Air => fluid::OPEN,
            }
        })
    }

    /// Whether the generator may have water at `y` or higher in one of the columns `min`
    /// to `max` (inclusive). From the columns alone: `true` too where a tree or the rock
    /// of a bed is in its place.
    pub(crate) fn has_water_over(&self, min: [i32; 2], max: [i32; 2], y: i32) -> bool {
        let gen = self.tiled(min, max);
        y <= gen.water_bound()
            && (min[1]..=max[1]).any(|z| {
                (min[0]..=max[0]).any(|x| gen.ground_at(x, z).water.is_some_and(|top| y <= top))
            })
    }
}
