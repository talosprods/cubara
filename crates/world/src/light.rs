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

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use cubara_voxel::light::{ChunkRows, Work, CELLS};
use cubara_voxel::{
    BlockId, BlockRegistry, Channel, Chunk, ChunkCoord, ChunkLight, LightInput, LightPass,
    MAX_LIGHT,
};

use crate::keep::Keep;
use crate::world::{ChunkEdits, WorldSnapshot};
use crate::worldgen::wood::Canopy;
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
        let blocks = chunk.blocks();
        let first = class(blocks[0]);
        let (mut block, mut kind, mut uniform) = (blocks[0], first, true);
        for y in 0..Chunk::SIZE {
            for z in 0..Chunk::SIZE {
                let row = y * Chunk::SIZE + z;
                let cells = &blocks[(z * Chunk::SIZE + y) * Chunk::SIZE..][..Chunk::SIZE];
                for (x, &here) in cells.iter().enumerate() {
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

    /// The cells that end the fall of daylight.
    fn not_clear(&self) -> ChunkRows {
        match self {
            LightFacts::Uniform(LightPass::Clear, _) => [0; Chunk::SIZE * Chunk::SIZE],
            LightFacts::Uniform(..) => ALL,
            LightFacts::Mixed { opaque, dim, .. } => match dim {
                Some(dim) => std::array::from_fn(|row| opaque[row] | dim[row]),
                None => **opaque,
            },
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

/// How many of the chunks themselves: those a neighbour has asked the light of before their
/// own job came by, the shell round what is drawn. 2 KB each at most, so 4 MB. PROVISIONAL.
const KEEP_CHUNKS: usize = 2048;

/// How many chunk columns' tops: 23 x 23 for the finest level, and as many
/// again. 2 KB each. PROVISIONAL.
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
    /// The chunks those were read from, until the job comes by that draws them
    /// ([`unedited`](Self::unedited)).
    chunks: Keep<ChunkCoord, Chunk>,
    /// Every chunk worked out for either, for the test that none is twice.
    #[cfg(test)]
    worked_out: std::sync::Mutex<Vec<ChunkCoord>>,
    tops: Keep<[i32; 2], LandTops>,
    /// How often a chunk column's tops were worked out for an edit
    /// ([`EditLight`]). Counted so that a test can hold a batch to the few
    /// it needs; nothing is decided by it.
    edit_walks: AtomicU64,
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
pub(crate) struct LandTops {
    tops: SkyTops,
    /// The same without the trees: the ground, or its water. What the level
    /// above draws its ground's light from (`docs/LIGHT.md` §5.4: the coarse
    /// levels draw a tree as a model, and it does not shade their ground).
    bare: SkyTops,
    highest: i32,
    /// What the trees of a wood fill of the column; `None` where none reaches it.
    canopy: Option<Arc<Canopy>>,
    roofs: Option<SkyTops>,
}

impl LandTops {
    /// The wood over the column, if one is.
    pub(crate) fn canopy(&self) -> Option<&Canopy> {
        self.canopy.as_deref()
    }

    /// The top of the bare land in the column `(x, z)`, 0 to 15 each.
    pub(crate) fn bare_at(&self, x: usize, z: usize) -> i32 {
        self.bare.at(x, z)
    }

    /// The leaf that closes the roof of a wood over the bare land of that column, if one
    /// does ([`Canopy::roofs`]).
    pub(crate) fn roof_at(&self, x: usize, z: usize) -> Option<i32> {
        let roof = self.roofs.as_ref()?.at(x, z);
        (roof > self.bare.at(x, z)).then_some(roof)
    }

    /// Where daylight comes through a wood's leaves in that column: the top of the bare land,
    /// and the leaf that closes the roof over it.
    fn under_leaves(&self, x: usize, z: usize) -> Option<[i32; 2]> {
        Some([self.bare.at(x, z), self.roof_at(x, z)?])
    }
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
            ore,
            ..
        } = blocks;
        let mut land = [grass, soil, stone, water]
            .into_iter()
            .chain(rock)
            .chain(ore)
            .chain(ores.iter().map(|ore| ore.block))
            .chain(oak.into_iter().flat_map(|oak| [oak.log, oak.leaves]));
        Self {
            blocks,
            classes: registry.ids().map(|id| registry.light(id)).collect(),
            land_has_lamps: land.any(|id| registry.light(id).1 > 0),
            facts: Keep::new(facts),
            chunks: Keep::new(KEEP_CHUNKS),
            #[cfg(test)]
            worked_out: Default::default(),
            tops: Keep::new(tops),
            edit_walks: AtomicU64::new(0),
        }
    }

    /// How often a chunk column's tops were worked out for an edit since
    /// this cache was made ([`EditLight`]).
    pub fn edit_walks(&self) -> u64 {
        self.edit_walks.load(Ordering::Relaxed)
    }

    /// What `block` does to light, and what it gives. An id the registry does
    /// not know is as air, as in [`BlockRegistry::light`].
    fn class(&self, block: BlockId) -> (LightPass, u8) {
        let class = self.classes.get(block.0 as usize);
        class.copied().unwrap_or((LightPass::Clear, 0))
    }

    /// [`sky_tops`] for an edit, counted ([`edit_walks`](Self::edit_walks)).
    fn edit_tops(&self, world: &WorldSnapshot, column: [i32; 2]) -> SkyTops {
        self.edit_walks.fetch_add(1, Ordering::Relaxed);
        sky_tops(world, self, column)
    }

    /// The tops of the land in the chunk column `[x, z]`: of its ground as the
    /// sky sees it, its water and its trees.
    pub(crate) fn land_tops(&self, world: &WorldSnapshot, [cx, cz]: [i32; 2]) -> Arc<LandTops> {
        let make = || {
            let (x0, z0) = (cx * SIZE, cz * SIZE);
            let land = &world.worldgen;
            let land = land.tiled([x0, z0], [x0 + SIZE - 1, z0 + SIZE - 1]);
            let trees = land.trees_near(cx, cz, self.blocks);
            // Each column's top with its trees, and without.
            let both: [[i32; 2]; Chunk::SIZE * Chunk::SIZE] = std::array::from_fn(|i| {
                let (x, z) = (x0 + i as i32 % SIZE, z0 + i as i32 / SIZE);
                let column = land.column(x, z);
                let ground = ground_top(&column, |y| land.solid_on(x, y, z, column.surface));
                let tree = trees.top_at(x, z);
                let bare = column.water_top.map_or(ground, |water| water.max(ground));
                [tree.map_or(bare, |tree| tree.max(bare)), bare]
            });
            let tops = both.map(|[top, _]| top);
            LandTops {
                highest: tops.iter().copied().max().expect("a chunk has columns"),
                tops: SkyTops(tops),
                bare: SkyTops(both.map(|[_, bare]| bare)),
                roofs: trees.canopy().map(|canopy| SkyTops(canopy.roofs())),
                canopy: trees.into_canopy(),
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
            let chunk = || self.work_out(world, coord);
            self.facts_of(coord, &self.chunks.get(coord, chunk).0)
        };
        self.facts.get(coord, make).0
    }

    fn facts_of(&self, coord: ChunkCoord, unedited: &Chunk) -> LightFacts {
        let facts = LightFacts::of(unedited, |block| self.class(block));
        debug_assert!(
            self.land_has_lamps || facts.has_no_lamp(),
            "the land has a lamp at {coord:?} of a block `keeping` does not list"
        );
        facts
    }

    /// **The chunk at `coord` as the land has it, for the job that draws it.** The job of a
    /// neighbour that stands in its light has mostly made it to know what it is to light, and
    /// else this one says so for those that come after: no chunk is worked out twice.
    pub(crate) fn unedited(&self, world: &WorldSnapshot, coord: ChunkCoord) -> Arc<Chunk> {
        let made = self.chunks.take(coord);
        made.unwrap_or_else(|| {
            let chunk = self.work_out(world, coord);
            self.facts.get(coord, || self.facts_of(coord, &chunk));
            Arc::new(chunk)
        })
    }

    fn work_out(&self, world: &WorldSnapshot, coord: ChunkCoord) -> Chunk {
        #[cfg(test)]
        self.worked_out.lock().expect("the list's lock").push(coord);
        world.unedited_chunk(coord, self.blocks)
    }

    /// The highest block that is not clear in each column of a chunk column,
    /// with what somebody has built over the land or dug out of it. `edited` are
    /// the edits there, and can hold others' too.
    ///
    /// All its columns at once, a chunk at a time from the highest down, until
    /// daylight has met something in each: so it is over at the surface, however
    /// much was dug or built below, and goes down a shaft to its bottom.
    fn tops_with(&self, world: &WorldSnapshot, column: [i32; 2], edited: &Edited) -> SkyTops {
        let land = &self.land_tops(world, column).tops;
        let here = edited.iter().rev().filter(|(c, _)| [c.x, c.z] == column);
        let mut edited = here.peekable();
        if edited.peek().is_none() {
            return land.clone();
        }
        let mut tops = SkyTops([0; Chunk::SIZE * Chunk::SIZE]);
        // The columns daylight still falls in: a bit along x for each z.
        let mut falling = [u16::MAX; Chunk::SIZE];
        let mut above = i32::MAX;
        while falling != [0; Chunk::SIZE] {
            // The next chunk down that can end it: an edited one, the one the
            // land begins in under such a column, or, where that land was dug
            // away, simply the next.
            let columns = (0..tops.0.len()).map(|i| (i % Chunk::SIZE, i / Chunk::SIZE));
            let lands = columns
                .filter(|&(x, z)| falling[z] >> x & 1 != 0)
                .map(|(x, z)| land.at(x, z).div_euclid(SIZE).min(above - 1));
            let built = edited.peek().map(|(chunk, _)| chunk.y);
            let y = lands.chain(built).max().expect("it falls in a column");
            above = y;

            let chunk = ChunkCoord::new(column[0], y, column[1]);
            let mut ends = self.facts(world, chunk).not_clear();
            if let Some((_, edits)) = edited.next_if(|(chunk, _)| chunk.y == y) {
                for &(cell, block) in edits.iter() {
                    let [x, row, z] = place(cell).map(|c| c as usize);
                    let ends = &mut ends[row * Chunk::SIZE + z];
                    *ends &= !(1 << x);
                    if self.class(block).0 != LightPass::Clear {
                        *ends |= 1 << x;
                    }
                }
            }
            for (i, ends) in ends.iter().enumerate().rev() {
                let (row, z) = (i / Chunk::SIZE, i % Chunk::SIZE);
                let met = falling[z] & ends;
                for x in (0..Chunk::SIZE).filter(|x| met >> x & 1 != 0) {
                    tops.0[z * Chunk::SIZE + x] = y * SIZE + row as i32;
                }
                falling[z] &= !met;
            }
        }
        tops
    }
}

/// What somebody built and dug, by chunk: those of one column from the lowest
/// up.
type Edited = Vec<(ChunkCoord, Arc<ChunkEdits>)>;

/// The edits in the chunk columns `lo..hi`, `[x, z]`, however high and deep.
fn edited_in(world: &WorldSnapshot, lo: [i32; 2], hi: [i32; 2]) -> Edited {
    let lo = ChunkCoord::new(lo[0], i32::MIN, lo[1]);
    let hi = ChunkCoord::new(hi[0], i32::MAX, hi[1]);
    let chunks = world.edited_chunks_in(lo, hi);
    chunks.map(|(c, edits)| (c, edits.clone())).collect()
}

/// Where in its chunk the cell with this number lies ([`ChunkEdits`]).
fn place(cell: u16) -> [i32; 3] {
    let cell = i32::from(cell);
    [cell % SIZE, cell / SIZE % SIZE, cell / SIZE / SIZE]
}

/// Where daylight falls to in the columns of the chunk column `[x, z]`.
pub fn sky_tops(world: &WorldSnapshot, land: &FactsCache, column: [i32; 2]) -> SkyTops {
    let edited = edited_in(world, column, column.map(|c| c + 1));
    land.tops_with(world, column, &edited)
}

/// Where daylight falls to in one column of blocks: the highest that is not
/// [`LightPass::Clear`].
pub fn sky_top(world: &WorldSnapshot, land: &FactsCache, x: i32, z: i32) -> i32 {
    let tops = sky_tops(world, land, [x, z].map(|c| c.div_euclid(SIZE)));
    let [x, z] = [x, z].map(|c| c.rem_euclid(SIZE) as usize);
    tops.at(x, z)
}

/// What an edit can change of light at `pos`: what the block there is to light,
/// and where daylight falls to in its column. Asked before the edit and after
/// it, the two answers are what [`chunks_lit_by_edit`] names the chunks from.
pub fn edit_facts(
    world: &WorldSnapshot,
    land: &FactsCache,
    [x, y, z]: [i32; 3],
) -> ((LightPass, u8), i32) {
    let block = world.block_at(x, y, z, land.blocks);
    (land.class(block), sky_top(world, land, x, z))
}

/// One edit that changes what its block is to light: where, what the block
/// was to light, and what it is.
type Changed = ([i32; 3], (LightPass, u8), (LightPass, u8));

/// **The chunks a batch of edits changes the light of** (`docs/LIGHT.md`
/// §5.5): [`note`](Self::note) each edit before it is made, then ask for the
/// [`chunks`](Self::chunks) when all are.
///
/// What [`chunks_lit_by_edit`] names for each, without working a column's
/// tops out twice a block. A server sends a chunk's blocks a layer at a time,
/// and most of them are what the replica has already: an edit that leaves its
/// block what it was to light costs nothing here. One that changes what the
/// block is to light, but not whether daylight falls through it, asks no top
/// either. Only an edit that begins or ends a clear cell can move a top, and
/// then its chunk column's tops are worked out once before the batch and once
/// after it, however many of its edits are there.
///
/// The tops of before and after the whole batch, not of each edit in turn:
/// daylight changed in the rows between those two and in no other, wherever
/// the top stood in between, and every block that began or ended to stop
/// light is named from its own place as ever.
#[derive(Default)]
pub struct EditLight {
    /// Where daylight fell to in a chunk column before the first edit of the
    /// batch that can move a top there.
    before: BTreeMap<[i32; 2], SkyTops>,
    /// The edits that change what their block is to light.
    changed: Vec<Changed>,
}

impl EditLight {
    /// The block at `pos` is about to become `block`: asked of `world` as it
    /// is before that.
    pub fn note(
        &mut self,
        world: &WorldSnapshot,
        land: &FactsCache,
        pos: [i32; 3],
        block: BlockId,
    ) {
        let [x, y, z] = pos;
        let was = land.class(world.block_at(x, y, z, land.blocks));
        let is = land.class(block);
        if was == is {
            return;
        }
        let clear = |(pass, _): (LightPass, u8)| pass == LightPass::Clear;
        if clear(was) != clear(is) {
            let column = [x, z].map(|c| c.div_euclid(SIZE));
            self.before
                .entry(column)
                .or_insert_with(|| land.edit_tops(world, column));
        }
        self.changed.push((pos, was, is));
    }

    /// The chunks whose light can differ now that every edit noted is made,
    /// in ascending order and each once.
    pub fn chunks(self, world: &WorldSnapshot, land: &FactsCache) -> Vec<ChunkCoord> {
        let after: BTreeMap<[i32; 2], SkyTops> = self
            .before
            .keys()
            .map(|&column| (column, land.edit_tops(world, column)))
            .collect();
        let mut lit = BTreeSet::new();
        for (pos, was, is) in self.changed {
            let column = [pos[0], pos[2]].map(|c| c.div_euclid(SIZE));
            let [x, z] = [pos[0], pos[2]].map(|c| c.rem_euclid(SIZE) as usize);
            // No top was asked for in a chunk column none of whose edits can
            // move one.
            let tops = match (self.before.get(&column), after.get(&column)) {
                (Some(before), Some(after)) => (before.at(x, z), after.at(x, z)),
                _ => (0, 0),
            };
            lit.extend(chunks_lit_by_edit(was, is, pos, tops));
            // What begins or ends to stand under the leaves of a wood, or over them, ends the
            // daylight they let through, or lets it down to the land.
            let stops = |(pass, _): (LightPass, u8)| pass == LightPass::Opaque;
            if stops(was) != stops(is) {
                if let Some([land, leaf]) = land.land_tops(world, column).under_leaves(x, z) {
                    if pos[1] > land {
                        chunks_in_reach(pos, land + 1..=leaf.min(pos[1]), &mut lit);
                    }
                }
            }
        }
        lit.into_iter().collect()
    }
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
    light_of(world, land, coord, room, false)
}

/// The light the chunk at `coord` is drawn in: [`chunk_light`], and in a world of woods the
/// daylight their leaves let through ([`LandTops::under_leaves`]). Where a tree is taller
/// than light reaches, the other has the dark of a cave at its foot (`docs/BIOMES.md` §8.3).
pub fn drawn_light(
    world: &WorldSnapshot,
    land: &FactsCache,
    coord: ChunkCoord,
    room: &mut LightRoom,
) -> ChunkLight {
    light_of(world, land, coord, room, true)
}

/// Whether no daylight comes as far as a chunk: by the tops of the columns round it, and by
/// the rows it falls through a wood's leaves in there. Both are counted from its corner.
fn daylight_is_too_far(
    top: impl Fn(i32, i32) -> i32,
    falls: impl Fn(i32, i32) -> Option<[i32; 2]>,
) -> bool {
    let all = || -SIZE..2 * SIZE;
    // How far the nearest cell is that the sky itself lights in a column.
    let daylight = |x: i32, z: i32| {
        let open = steps(top(x, z) + 1, i32::MAX);
        let leaves = falls(x, z).map_or(open, |[land, leaf]| steps(land + 1, leaf));
        steps(x, x) + steps(z, z) + open.min(leaves)
    };
    all().all(|z| all().all(|x| daylight(x, z) > REACH))
}

/// The columns round a chunk in which somebody's block stops the daylight that falls through
/// a wood's leaves before it is in the box: a roof over the leaf it falls from, felled or
/// not, or a floor over the box itself. A bit along x for each z. The land's own boughs up
/// there are not asked for, and a block in the place of one counts as that.
fn built_over(
    world: &WorldSnapshot,
    land: &FactsCache,
    coord: ChunkCoord,
    edited: &Edited,
    leaves: impl Fn(i32, i32) -> Option<[i32; 2]>,
) -> [u64; 3 * Chunk::SIZE] {
    let corner = coord.world_block();
    let mut shut = [0; 3 * Chunk::SIZE];
    for (chunk, edits) in edited.iter().filter(|(c, _)| c.y >= coord.y - 1) {
        let (at, mut own) = (chunk.world_block(), None);
        for &(cell, block) in edits.iter() {
            let cell = place(cell);
            let [x, y, z]: [i32; 3] = std::array::from_fn(|i| at[i] - corner[i] + cell[i]);
            let stops = |[_, leaf]: [i32; 2]| y > leaf.min(2 * SIZE - 1);
            if land.class(block).0 != LightPass::Opaque || !leaves(x, z).is_some_and(stops) {
                continue;
            }
            let own = own.get_or_insert_with(|| land.facts(world, *chunk));
            if own.class(cell.map(|c| c as usize)).0 != LightPass::Opaque {
                shut[(z + SIZE) as usize] |= 1 << (x + SIZE);
            }
        }
    }
    shut
}

fn light_of(
    world: &WorldSnapshot,
    land: &FactsCache,
    coord: ChunkCoord,
    room: &mut LightRoom,
    through_leaves: bool,
) -> ChunkLight {
    let corner = coord.world_block();
    let edited = edited_in(
        world,
        [coord.x - 1, coord.z - 1],
        [coord.x + 2, coord.z + 2],
    );
    let tops: [SkyTops; 9] = std::array::from_fn(|i| {
        let [dx, dz] = [i as i32 % 3 - 1, i as i32 / 3 - 1];
        land.tops_with(world, [coord.x + dx, coord.z + dz], &edited)
    });
    // In blocks from the chunk's corner, over the 48 x 48 columns of the box.
    let top = |x: i32, z: i32| {
        let [x, z] = [x, z].map(|c| (c + SIZE) as usize);
        let tops = &tops[z / Chunk::SIZE * 3 + x / Chunk::SIZE];
        tops.at(x % Chunk::SIZE, z % Chunk::SIZE) - corner[1]
    };
    let woods: Option<[Arc<LandTops>; 9]> = through_leaves
        .then(|| {
            std::array::from_fn(|i| {
                let [dx, dz] = [i as i32 % 3 - 1, i as i32 / 3 - 1];
                land.land_tops(world, [coord.x + dx, coord.z + dz])
            })
        })
        .filter(|lands: &[Arc<LandTops>; 9]| lands.iter().any(|land| land.roofs.is_some()));
    let leaves = |x: i32, z: i32| {
        let [x, z] = [x, z].map(|c| (c + SIZE) as usize);
        let land = &woods.as_ref()?[z / Chunk::SIZE * 3 + x / Chunk::SIZE];
        let rows = land.under_leaves(x % Chunk::SIZE, z % Chunk::SIZE)?;
        Some(rows.map(|row| row - corner[1]))
    };
    let shut = match &woods {
        Some(_) => built_over(world, land, coord, &edited, leaves),
        None => [0; 3 * Chunk::SIZE],
    };
    let falls = |x: i32, z: i32| {
        let open = shut[(z + SIZE) as usize] >> (x + SIZE) & 1 == 0;
        leaves(x, z).filter(|_| open)
    };

    let shown = || -1..CELLS as i32 - 1;
    let sky = if shown().all(|z| shown().all(|x| top(x, z) < -1)) {
        Some(Channel::Uniform(MAX_LIGHT))
    } else if daylight_is_too_far(top, falls) {
        Some(Channel::Uniform(0))
    } else {
        None
    };
    let near = edited.iter().filter(|(c, _)| (c.y - coord.y).abs() <= 1);
    let edits: Vec<_> = near
        .flat_map(|(chunk, edits)| {
            let at = chunk.world_block();
            edits.iter().map(move |&(cell, block)| {
                let cell = place(cell);
                let cell: [i32; 3] = std::array::from_fn(|i| at[i] - corner[i] + cell[i]);
                (cell, land.class(block))
            })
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
    input.set_tops(top);
    if woods.is_some() {
        input.set_leaves(falls);
    }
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
    let past = ChunkCoord::new(coord.x + 1, coord.y + 1, coord.z + 1);
    let edits = world.edited_chunks_in(coord, past).next();
    let edit = edits.and_then(|(_, edits)| {
        let edit = edits.iter().find(|&&(number, _)| place(number) == cell);
        edit.map(|&(_, block)| block)
    });
    let (pass, emits) = match edit {
        Some(block) => land.class(block),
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
