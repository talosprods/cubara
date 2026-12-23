//! Light in the world: how far daylight falls in a column, what a chunk is to
//! light, and from those the light of a chunk (`docs/LIGHT.md` §5).
//!
//! **A pure function of the snapshot.** Nothing is kept up to date while
//! somebody digs and builds: [`chunk_light`] takes the land and the edits as
//! they are and works the light out from nothing, so there is no old light to
//! take away and nothing to forget. What makes that cheap is that the *land*
//! never changes: what it is to light is worked out once a chunk and kept in a
//! [`FactsCache`], and the edits are laid over it where it is used.
//!
//! The rule itself, and the solver, are `cubara_voxel::light`.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::sync::Arc;

use cubara_voxel::light::{ChunkRows, Work, BOX, CELLS};
use cubara_voxel::{
    BlockId, BlockRegistry, Channel, Chunk, ChunkCoord, ChunkLight, LightInput, LightPass,
    MAX_LIGHT,
};

use crate::region::REGION_SIZE;
use crate::world::WorldSnapshot;
use crate::worldgen::canyon::keep::Keep;
use crate::worldgen::{Column, TerrainBlocks, PIT_FLOOR_SEARCH};

const SIZE: i32 = Chunk::SIZE as i32;

/// Every cell of a chunk.
const ALL: ChunkRows = [u16::MAX; Chunk::SIZE * Chunk::SIZE];

/// How many steps from its source light is still seen.
const REACH: i32 = MAX_LIGHT as i32 - 1;

/// How many steps the rows `from..=to` of an axis, counted from a chunk's
/// corner, are from the nearest cell that chunk shows: its own, and one more on
/// either side.
fn steps(from: i32, to: i32) -> i32 {
    (-1 - to).max(from - SIZE).max(0)
}

/// The light in one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
    /// What comes from the sky, as it is by day.
    pub sky: u8,
    /// What comes from lamps.
    pub block: u8,
}

impl Light {
    /// What a rule compares with. `night_loss` is what the night takes from the
    /// sky's light: 0 by day, 11 at midnight (`docs/LIGHT.md` §4.2).
    pub fn level(self, night_loss: u8) -> u8 {
        self.block.max(self.sky.saturating_sub(night_loss))
    }
}

/// How far daylight falls in each column of a chunk column: the highest block
/// that is not [`LightPass::Clear`]. Every cell over it is lit by the sky
/// itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkyTops([i32; Chunk::SIZE * Chunk::SIZE]);

impl SkyTops {
    /// The top of the column `(x, z)`, 0 to 15 each.
    pub fn at(&self, x: usize, z: usize) -> i32 {
        self.0[z * Chunk::SIZE + x]
    }
}

/// What one chunk of the land is to light, before anybody touched it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LightFacts {
    /// One kind of block throughout: what it does to light, and what it gives.
    Uniform(LightPass, u8),
    Mixed {
        opaque: Box<ChunkRows>,
        /// The cells that end the fall of daylight and let light through, if
        /// there are any: water and leaves.
        dim: Option<Box<ChunkRows>>,
        /// The lamps, for each level one of them gives.
        lamps: Vec<(u8, ChunkRows)>,
    },
}

impl LightFacts {
    /// What `chunk` is to light, where a block is what `class` says.
    fn of(chunk: &Chunk, class: impl Fn(BlockId) -> (LightPass, u8)) -> Self {
        let mut opaque: ChunkRows = [0; Chunk::SIZE * Chunk::SIZE];
        let mut dim: ChunkRows = [0; Chunk::SIZE * Chunk::SIZE];
        let mut lamps: Vec<(u8, ChunkRows)> = Vec::new();
        let first = class(chunk.get(0, 0, 0));
        let (mut block, mut kind, mut uniform) = (chunk.get(0, 0, 0), first, true);
        for y in 0..Chunk::SIZE {
            for z in 0..Chunk::SIZE {
                let row = y * Chunk::SIZE + z;
                for x in 0..Chunk::SIZE {
                    let here = chunk.get(x, y, z);
                    if here != block {
                        (block, kind) = (here, class(here));
                        uniform &= kind == first;
                    }
                    match kind.0 {
                        LightPass::Clear => {}
                        LightPass::Dim => dim[row] |= 1 << x,
                        LightPass::Opaque => opaque[row] |= 1 << x,
                    }
                    if kind.1 > 0 {
                        let of = lamps.iter().position(|&(level, _)| level == kind.1);
                        let of = of.unwrap_or_else(|| {
                            lamps.push((kind.1, [0; Chunk::SIZE * Chunk::SIZE]));
                            lamps.len() - 1
                        });
                        lamps[of].1[row] |= 1 << x;
                    }
                }
            }
        }
        if uniform {
            return LightFacts::Uniform(first.0, first.1);
        }
        LightFacts::Mixed {
            opaque: Box::new(opaque),
            dim: dim.iter().any(|&row| row != 0).then(|| Box::new(dim)),
            lamps,
        }
    }

    fn has_no_lamp(&self) -> bool {
        match self {
            LightFacts::Uniform(_, emits) => *emits == 0,
            LightFacts::Mixed { lamps, .. } => lamps.is_empty(),
        }
    }

    /// What the block `(x, y, z)` of this chunk is.
    fn class(&self, [x, y, z]: [usize; 3]) -> (LightPass, u8) {
        let (row, bit) = (y * Chunk::SIZE + z, 1u16 << x);
        match self {
            LightFacts::Uniform(pass, emits) => (*pass, *emits),
            LightFacts::Mixed { opaque, dim, lamps } => {
                let pass = if opaque[row] & bit != 0 {
                    LightPass::Opaque
                } else if dim.as_ref().is_some_and(|dim| dim[row] & bit != 0) {
                    LightPass::Dim
                } else {
                    LightPass::Clear
                };
                let lamp = lamps.iter().find(|(_, cells)| cells[row] & bit != 0);
                (pass, lamp.map_or(0, |&(level, _)| level))
            }
        }
    }
}

/// How many chunks of the land a [`FactsCache`] keeps: the finest level and the
/// shell round it are 9,040 at most (`docs/LIGHT.md` §5.2), and this leaves room
/// to walk. 512 bytes each and a little more, so 6 MB. PROVISIONAL.
const KEEP_FACTS: usize = 12_288;

/// How many chunk columns' tops: 23 x 23 for the finest level, and as many
/// again. 1 KB each. PROVISIONAL.
const KEEP_TOPS: usize = 1024;

/// What the land of one world is to light, worked out once: a function of the
/// seed, so nothing in it is ever out of date. **An accelerator only**
/// (`docs/PHASE3_ARCHITECTURE.md` §3): without it every answer is the same.
///
/// One for a world, shared by everybody who asks, on any thread. It knows
/// nothing of edits: those are the snapshot's that is asked with it.
pub struct FactsCache {
    blocks: TerrainBlocks,
    /// What each block does to light, by its id.
    classes: Vec<(LightPass, u8)>,
    /// Whether a block the land is made of gives light: if none does, only an
    /// edit can be a lamp, and no chunk has to be made to know that.
    land_has_lamps: bool,
    facts: Keep<ChunkCoord, LightFacts>,
    tops: Keep<[i32; 2], LandTops>,
}

/// The top of a column's ground. That is [`Column::top`], but for a pit deeper
/// than a column is looked down in: there it is the row the search stopped at,
/// and daylight goes on down to the first `solid` one.
fn ground_top(column: &Column, solid: impl Fn(i32) -> bool) -> i32 {
    let mut ground = column.top;
    while column.surface - ground >= PIT_FLOOR_SEARCH && !solid(ground) {
        ground -= 1;
    }
    ground
}

/// The tops of the land in one chunk column, and the highest of them.
struct LandTops {
    tops: SkyTops,
    highest: i32,
}

impl FactsCache {
    /// An empty one, for the world made of `blocks`.
    pub fn new(blocks: TerrainBlocks, registry: &BlockRegistry) -> Self {
        Self::keeping(blocks, registry, KEEP_FACTS, KEEP_TOPS)
    }

    fn keeping(blocks: TerrainBlocks, registry: &BlockRegistry, facts: usize, tops: usize) -> Self {
        let TerrainBlocks {
            grass,
            soil,
            stone,
            water,
            oak,
            ores,
            rock,
            ..
        } = blocks;
        let mut land = [grass, soil, stone, water]
            .into_iter()
            .chain(rock)
            .chain(ores.iter().map(|ore| ore.block))
            .chain(oak.into_iter().flat_map(|oak| [oak.log, oak.leaves]));
        Self {
            blocks,
            classes: registry.ids().map(|id| registry.light(id)).collect(),
            land_has_lamps: land.any(|id| registry.light(id).1 > 0),
            facts: Keep::new(facts),
            tops: Keep::new(tops),
        }
    }

    /// What `block` does to light, and what it gives. An id the registry does
    /// not know is as air, as in [`BlockRegistry::light`].
    fn class(&self, block: BlockId) -> (LightPass, u8) {
        let class = self.classes.get(block.0 as usize);
        class.copied().unwrap_or((LightPass::Clear, 0))
    }

    /// The tops of the land in the chunk column `[x, z]`: of its ground as the
    /// sky sees it, its water and its trees.
    fn land_tops(&self, world: &WorldSnapshot, [cx, cz]: [i32; 2]) -> Arc<LandTops> {
        let make = || {
            let (x0, z0) = (cx * SIZE, cz * SIZE);
            let land = world
                .worldgen
                .tiled([x0, z0], [x0 + SIZE - 1, z0 + SIZE - 1]);
            let trees = land.trees_near(cx, cz, self.blocks);
            let tops: [i32; Chunk::SIZE * Chunk::SIZE] = std::array::from_fn(|i| {
                let (x, z) = (x0 + i as i32 % SIZE, z0 + i as i32 / SIZE);
                let column = land.column(x, z);
                let ground = ground_top(&column, |y| land.solid_on(x, y, z, column.surface));
                let tree = self.blocks.oak.and_then(|oak| trees.top_at(x, z, oak));
                let over = column.water_top.max(tree);
                over.map_or(ground, |over| over.max(ground))
            });
            LandTops {
                highest: tops.iter().copied().max().expect("a chunk has columns"),
                tops: SkyTops(tops),
            }
        };
        self.tops.get([cx, cz], make).0
    }

    /// What the chunk at `coord` is to light as the land has it. One over the
    /// top of everything the land has there is not made to know it.
    fn facts(&self, world: &WorldSnapshot, coord: ChunkCoord) -> Arc<LightFacts> {
        if coord.y * SIZE > self.land_tops(world, [coord.x, coord.z]).highest {
            return Arc::new(LightFacts::Uniform(LightPass::Clear, 0));
        }
        let make = || {
            let chunk = world.unedited_chunk(coord, self.blocks);
            let facts = LightFacts::of(&chunk, |block| self.class(block));
            debug_assert!(
                self.land_has_lamps || facts.has_no_lamp(),
                "the land has a lamp at {coord:?} of a block `keeping` does not list"
            );
            facts
        };
        self.facts.get(coord, make).0
    }

    /// The highest block of the land in the column `(x, z)`, at `y` or under
    /// it, that is not clear.
    fn land_under(&self, world: &WorldSnapshot, [x, mut y, z]: [i32; 3]) -> i32 {
        let (lx, lz) = (x.rem_euclid(SIZE) as usize, z.rem_euclid(SIZE) as usize);
        loop {
            let facts = self.facts(world, ChunkCoord::from_block(x, y, z));
            let floor = y.div_euclid(SIZE) * SIZE;
            while y >= floor {
                let (pass, _) = facts.class([lx, (y - floor) as usize, lz]);
                if pass != LightPass::Clear {
                    return y;
                }
                y -= 1;
            }
        }
    }

    /// The highest block that is not clear in each column of `lo..hi`, `x`
    /// fastest: the land's, and what somebody has built over it or dug out of
    /// it.
    fn tops_over(&self, world: &WorldSnapshot, lo: [i32; 2], hi: [i32; 2]) -> Vec<i32> {
        let wide = (hi[0] - lo[0]) as usize;
        let at = |x: i32, z: i32| (z - lo[1]) as usize * wide + (x - lo[0]) as usize;
        let mut tops = vec![0; wide * (hi[1] - lo[1]) as usize];
        for cz in lo[1].div_euclid(SIZE)..=(hi[1] - 1).div_euclid(SIZE) {
            for cx in lo[0].div_euclid(SIZE)..=(hi[0] - 1).div_euclid(SIZE) {
                let land = self.land_tops(world, [cx, cz]);
                for z in lo[1].max(cz * SIZE)..hi[1].min((cz + 1) * SIZE) {
                    for x in lo[0].max(cx * SIZE)..hi[0].min((cx + 1) * SIZE) {
                        let (lx, lz) = (x - cx * SIZE, z - cz * SIZE);
                        tops[at(x, z)] = land.tops.at(lx as usize, lz as usize);
                    }
                }
            }
        }
        // The edits are kept a region apart, so a row of columns is asked for
        // in the parts that lie in one.
        let region = REGION_SIZE * SIZE;
        let mut z = lo[1];
        while z < hi[1] {
            let end = hi[1].min((z.div_euclid(region) + 1) * region);
            for x in lo[0]..hi[0] {
                self.over_the_land(world, x, z..end, |z| at(x, z), &mut tops);
            }
            z = end;
        }
        tops
    }

    /// Lay the edits at `x` over the tops of the columns `zs`, all in one region
    /// of edits; `at` is where `tops` has a column.
    ///
    /// The edits come from the highest down, so for each column it is one walk:
    /// a block over the top is the new top; the top itself dug away uncovers
    /// what is under it, an edit too or the land; and the first edit under every
    /// top ends it, however much was built or dug below.
    fn over_the_land(
        &self,
        world: &WorldSnapshot,
        x: i32,
        zs: std::ops::Range<i32>,
        at: impl Fn(i32) -> usize,
        tops: &mut [i32],
    ) {
        let lowest = |tops: &[i32]| zs.clone().map(|z| tops[at(z)]).min();
        let mut floor = i32::MIN;
        // The columns whose top was dug away, and nothing seen yet of what is
        // under it.
        let mut uncovered: Vec<i32> = Vec::new();
        for ([_, y, z], block) in world.edit_map().highest_first(x, zs.start) {
            if floor == i32::MIN {
                floor = lowest(tops).expect("a row of columns");
            }
            // No edit where they were uncovered: it is the land that is there.
            uncovered.retain(|&z| {
                let top = &mut tops[at(z)];
                let passed = *top > y;
                if passed {
                    *top = self.land_under(world, [x, *top, z]);
                    floor = floor.min(*top);
                }
                !passed
            });
            if y < floor {
                break;
            }
            if !zs.contains(&z) || y < tops[at(z)] {
                continue;
            }
            let was_uncovered = uncovered.iter().position(|&c| c == z);
            if self.class(block).0 != LightPass::Clear {
                tops[at(z)] = y;
                if let Some(i) = was_uncovered {
                    uncovered.swap_remove(i);
                }
            } else if y == tops[at(z)] {
                tops[at(z)] = y - 1;
                floor = floor.min(y - 1);
                if was_uncovered.is_none() {
                    uncovered.push(z);
                }
            }
        }
        for z in uncovered {
            tops[at(z)] = self.land_under(world, [x, tops[at(z)], z]);
        }
    }
}

/// Where daylight falls to in the columns of a chunk column, `[x, z]`.
pub fn sky_tops(world: &WorldSnapshot, land: &FactsCache, [cx, cz]: [i32; 2]) -> SkyTops {
    let lo = [cx * SIZE, cz * SIZE];
    let tops = land.tops_over(world, lo, lo.map(|c| c + SIZE));
    SkyTops(tops.try_into().expect("a chunk column of tops"))
}

/// Where daylight falls to in one column: the highest block that is not
/// [`LightPass::Clear`].
pub fn sky_top(world: &WorldSnapshot, land: &FactsCache, x: i32, z: i32) -> i32 {
    land.tops_over(world, [x, z], [x + 1, z + 1])[0]
}

/// The room one thread works light out in: 80 KB, made once and used for every
/// chunk.
pub struct LightRoom {
    input: Box<LightInput>,
    work: Box<Work>,
}

impl Default for LightRoom {
    fn default() -> Self {
        Self {
            input: LightInput::new(),
            work: Work::new(),
        }
    }
}

/// The light of the chunk at `coord`: its own cells and one round them, with
/// everybody's edits in it.
///
/// Most chunks are decided by the tops of their columns alone, and none of the
/// chunks round them is made: all of it under the open sky, or every place the
/// sky lights too far off; and no lamp in the land or put in reach.
pub fn chunk_light(
    world: &WorldSnapshot,
    land: &FactsCache,
    coord: ChunkCoord,
    room: &mut LightRoom,
) -> ChunkLight {
    let corner = coord.world_block();
    let lo = corner.map(|c| c - SIZE);
    let hi = corner.map(|c| c + 2 * SIZE);
    let side = BOX as i32;
    let tops = land.tops_over(world, [lo[0], lo[2]], [hi[0], hi[2]]);
    let top = |x: i32, z: i32| tops[((z + SIZE) * side + x + SIZE) as usize];

    let shown = || -1..CELLS as i32 - 1;
    let all = || -SIZE..2 * SIZE;
    // How far the nearest cell is that the sky itself lights in a column.
    let daylight = |x: i32, z: i32| {
        let lowest = top(x, z) + 1 - corner[1];
        steps(x, x) + steps(z, z) + steps(lowest, i32::MAX)
    };
    let sky = if shown().all(|z| shown().all(|x| top(x, z) < corner[1] - 1)) {
        Some(Channel::Uniform(MAX_LIGHT))
    } else if all().all(|z| all().all(|x| daylight(x, z) > REACH)) {
        Some(Channel::Uniform(0))
    } else {
        None
    };
    let edits: Vec<_> = world
        .edit_map()
        .in_box(lo, hi)
        .map(|(at, block)| {
            let cell: [i32; 3] = std::array::from_fn(|i| at[i] - corner[i]);
            (cell, land.class(block))
        })
        .collect();
    let out_of_reach = |&(cell, (_, emits)): &([i32; 3], (LightPass, u8))| {
        cell.map(|c| steps(c, c)).iter().sum::<i32>() >= i32::from(emits)
    };
    let dark = !land.land_has_lamps && edits.iter().all(out_of_reach);
    let block = dark.then_some(Channel::Uniform(0));
    if let (Some(sky), Some(block)) = (&sky, &block) {
        return ChunkLight {
            sky: sky.clone(),
            block: block.clone(),
        };
    }

    let LightRoom { input, work } = room;
    input.clear();
    for i in 0..27 {
        let at = [i % 3 - 1, i / 9 - 1, i / 3 % 3 - 1];
        let chunk = ChunkCoord::new(coord.x + at[0], coord.y + at[1], coord.z + at[2]);
        match &*land.facts(world, chunk) {
            LightFacts::Uniform(pass, emits) => {
                if *pass == LightPass::Opaque {
                    input.add_opaque(at, &ALL);
                }
                if *emits > 0 {
                    input.add_lamps(at, &ALL, *emits);
                }
            }
            LightFacts::Mixed { opaque, lamps, .. } => {
                input.add_opaque(at, opaque);
                for (level, cells) in lamps {
                    input.add_lamps(at, cells, *level);
                }
            }
        }
    }
    for (cell, class) in edits {
        input.set_cell(cell, class);
    }
    input.set_tops(|x, z| top(x, z) - corner[1]);
    ChunkLight {
        sky: sky.unwrap_or_else(|| input.sky(work)),
        block: block.unwrap_or_else(|| input.block(work)),
    }
}

/// The light in the cell `pos`: what a rule reads. A cell light does not pass
/// through has what it gives itself and nothing else.
pub fn light_at(
    world: &WorldSnapshot,
    land: &FactsCache,
    pos: [i32; 3],
    room: &mut LightRoom,
) -> Light {
    let coord = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
    let cell: [i32; 3] = pos.map(|c| c.rem_euclid(SIZE));
    let (pass, emits) = match world.edit_map().get(&pos) {
        Some(&block) => land.class(block),
        None => land.facts(world, coord).class(cell.map(|c| c as usize)),
    };
    if pass == LightPass::Opaque {
        return Light {
            sky: 0,
            block: emits,
        };
    }
    let light = chunk_light(world, land, coord, room);
    Light {
        sky: light.sky.at(cell),
        block: light.block.at(cell),
    }
}

/// The chunks whose light can differ after an edit, in ascending order and each
/// once (`docs/LIGHT.md` §5.5). `old` and `new` are what the block at `pos` was
/// and is to light ([`BlockRegistry::light`]); `tops` where daylight fell to in
/// its column ([`sky_top`]) before and after.
///
/// - A block that begins or ends to stop light, or gives another light than it
///   did, is felt as far as light goes from it: 14 steps, and a cell more, since
///   a chunk shows the light of the cells round it.
/// - A top that moved lights the blocks between the two, or darkens them, and is
///   felt as far from any of those.
/// - Any other edit changes no light at all: water that flows in the open over a
///   bed, a stone for a cobble.
pub fn chunks_lit_by_edit(
    old: (LightPass, u8),
    new: (LightPass, u8),
    pos: [i32; 3],
    tops: (i32, i32),
) -> Vec<ChunkCoord> {
    let mut lit = BTreeSet::new();
    let stops = |(pass, _): (LightPass, u8)| pass == LightPass::Opaque;
    if stops(old) != stops(new) || old.1 != new.1 {
        chunks_in_reach(pos, pos[1]..=pos[1], &mut lit);
    }
    let (low, high) = (tops.0.min(tops.1), tops.0.max(tops.1));
    if low < high {
        chunks_in_reach(pos, low + 1..=high, &mut lit);
    }
    lit.into_iter().collect()
}

/// The chunks that show a cell within the reach of light from the blocks `rows`
/// of the column of `pos`.
fn chunks_in_reach(
    [x, _, z]: [i32; 3],
    rows: RangeInclusive<i32>,
    into: &mut BTreeSet<ChunkCoord>,
) {
    let (low, high) = (*rows.start(), *rows.end());
    // Along one axis: how far the chunk `c` is, and which can be near enough.
    let steps = |c: i32, from: i32, to: i32| steps(from - c * SIZE, to - c * SIZE);
    let near = |from: i32, to: i32| {
        (from - REACH - 1).div_euclid(SIZE)..=(to + REACH + 1).div_euclid(SIZE)
    };
    for cx in near(x, x) {
        for cz in near(z, z) {
            let sideways = steps(cx, x, x) + steps(cz, z, z);
            for cy in near(low, high) {
                if sideways + steps(cy, low, high) <= REACH {
                    into.insert(ChunkCoord::new(cx, cy, cz));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
