//! **A wood**: where its trees stand (`docs/BIOMES.md` §8.1), and what wide cells
//! draw of it where its trees are no longer drawn one by one (§8.3).
//!
//! The ground is divided in squares of [`SQUARE`] blocks, and a square holds one
//! tree or none. One hash of the seed and the square says everything about it, so
//! whoever asks -- a chunk, its neighbour, one block, a coarse level, a far patch
//! -- gets the same tree. Integers only (`ARCHITECTURE.md` Rule 1).

use super::flats::FLAT;
use super::*;
use crate::keep::Keep;
use cubara_voxel::{BlockRegistry, Crowns, Stature, TreeLook, TreePart, CROWN_REACH};
use std::cell::Cell;
use std::sync::Arc;

/// The side of the square that holds one tree or none, in blocks: a cell of level 3.
pub const SQUARE: i32 = 8;

/// From this share of squares with a tree, in 1,000, a place is a wood (§8.3).
const WOOD_FROM: i32 = 200;
/// From this share a quad wider than two squares stands up as a wood does.
const STANDS_FROM: i32 = 300;
/// The two waves of the grove, in blocks, and how much each counts.
const WAVES: [(i32, i64); 2] = [(256, 3), (64, 2)];
/// How much steeper than the waves' own sum the grove runs, in tenths: without it
/// the sum stays near its middle, and a forest has no clearings. PROVISIONAL.
const STEEPER: i64 = 21;
/// From this much of the grove's 2,000 on a grove begins in open land, and from this on it
/// is as thick as it gets: a tenth of the land, in places some 200 blocks wide.
/// PROVISIONAL.
const GROVES: [i32; 2] = [1650, 1900];
/// How many squares in 1,000 hold an oak in the one forest of step 1.
const OF_OAKS: u32 = 650;
/// From this much soaked on, of 1,000, trees stand by the water of a dry land
/// ([`Wood::by_water`]); they come to all of their share at its edge, by the square of the
/// rest of the way: most of them close to it. PROVISIONAL.
const BY_WATER_FROM: i32 = 300;
/// The ground a tree stands on steps less than this to every side (#359).
const STEP: i32 = 2;
/// A tree of a wood is a few boxes wherever it is not blocks (§8.3, and the first of the
/// design's levers, which has them from level 1 on); from this level on fewer.
const FEWER_BOXES_FROM: u32 = 2;

/// Whether ground of this cover carries a wood: the land's own, and the lush floor of a
/// canyon. A ledge in a canyon's wall is rock with grass on it, and nothing grows on what
/// lies loose on its floor.
pub(super) fn grows_on(cover: Cover) -> bool {
    matches!(cover, Cover::Land | Cover::Lush)
}

/// The blocks of one kind of tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeBlocks {
    pub log: BlockId,
    /// Its boughs and roots, with bark on every side.
    pub bough: BlockId,
    pub leaves: BlockId,
}

/// What grows in one land.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stock {
    /// Squares in 1,000 that hold a tree, where the grove is in its middle.
    pub share: u32,
    /// How many more do in the middle of a grove ([`GROVES`]), in open land.
    pub groves: u32,
    /// Its kinds of tree, each with its weight.
    pub mix: Vec<(u8, u32)>,
}

/// How thickly a place is stocked before the grove is counted in ([`WorldGen::grown_in`]):
/// a land's `share` and `groves`, or near a border the mean of two lands'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stocked {
    share: i32,
    groves: i32,
    /// So many whatever the grove is: round the pond of an oasis.
    always: i32,
    /// Whether it is no wood however close the trees stand: those by the water of a dry land.
    /// From afar each stays a tree, or a river's acacias were a hedge (§8.3).
    open: bool,
}

impl Stocked {
    /// Of 1,000 of it so many.
    fn thinned(self, to: i32) -> Self {
        Self {
            share: self.share * to / 1000,
            groves: self.groves * to / 1000,
            always: self.always * to / 1000,
            ..self
        }
    }

    /// Of 1,000 parts so many of it, and the rest of `other`.
    fn mixed(self, parts: i32, other: Self) -> Self {
        let mean = |a: i32, b: i32| (a * parts + b * (1000 - parts)) / 1000;
        Self {
            share: mean(self.share, other.share),
            groves: mean(self.groves, other.groves),
            always: mean(self.always, other.always),
            open: self.open || other.open,
        }
    }

    /// Whether it has no tree at all.
    fn is_bare(self) -> bool {
        self.share == 0 && self.groves == 0 && self.always == 0
    }

    /// What of it stands up as a wood from afar (§8.3): nothing where it is open.
    pub(crate) fn as_a_wood(self) -> Self {
        match self.open {
            true => Self::default(),
            false => self,
        }
    }

    /// As much of each as the one of the two that has more of it.
    pub(super) fn or_more(self, other: Self) -> Self {
        Self {
            share: self.share.max(other.share),
            groves: self.groves.max(other.groves),
            always: self.always.max(other.always),
            open: self.open || other.open,
        }
    }

    /// Squares in 1,000 with a tree where the [`grove`] is this.
    fn in_a(self, grove: i32) -> i32 {
        let [edge, thick] = GROVES;
        let inside = ((grove - edge) * 1000 / (thick - edge)).clamp(0, 1000);
        ((self.share * grove + self.groves * inside) / 1000 + self.always).min(1000)
    }
}

impl Stock {
    fn stocked(&self) -> Stocked {
        Stocked {
            share: self.share as i32,
            groves: self.groves as i32,
            always: 0,
            open: false,
        }
    }

    /// The same of what stands by the water: a pond or a `lake` has a grove round it.
    fn stocked_by_water(&self, lake: bool) -> Stocked {
        Stocked {
            share: self.share as i32,
            groves: 0,
            always: if lake { self.groves as i32 } else { 0 },
            open: true,
        }
    }

    /// The kind a draw gives.
    fn kind(&self, draw: u64) -> Option<u8> {
        let all: u32 = self.mix.iter().map(|(_, weight)| weight).sum();
        let mut left = (draw % u64::from(all.max(1))) as u32;
        let kind = self.mix.iter().find(|(_, weight)| {
            let own = left < *weight;
            left = left.wrapping_sub(if own { 0 } else { *weight });
            own
        });
        kind.map(|(kind, _)| *kind)
    }
}

/// The woods of a world (`docs/BIOMES.md` §8): how many trees stand in each land, of which
/// kinds, and how those are shaped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wood {
    pub crowns: Arc<Crowns>,
    /// By kind ([`Crown::kind`](cubara_voxel::Crown::kind)).
    pub blocks: Arc<[TreeBlocks]>,
    /// By [`BiomeId`](biome::BiomeId); a world without biomes has one, everywhere. After them
    /// those of [`by_water`](Self::by_water).
    pub lands: Arc<[Stock]>,
    /// By [`BiomeId`](biome::BiomeId) which of `lands` stands where water has made another
    /// land of ground under that one's air (`docs/BIOMES.md` §9): where it says none, the
    /// trees are those of the land it has become.
    by_water: Arc<[Option<u8>]>,
    /// The most squares in 1,000 that hold a tree by a pond whatever the grove is.
    most_by_a_pond: i32,
    /// The tallest trunk and the widest reach among the kinds that grow in it.
    largest: (i32, i32),
    /// The most any of its lands is stocked with.
    most: Stocked,
}

/// How thickly a place is wooded, and by whom.
#[derive(Clone, Copy, Debug)]
struct Standing {
    /// The land its trees are of: an index of [`Wood::lands`].
    land: usize,
    stocked: Stocked,
    stunted: bool,
}

impl Wood {
    fn new(
        blocks: &BlockRegistry,
        structures: &cubara_voxel::StructureRegistry,
        mut lands: Vec<Stock>,
        by_water: Vec<Option<Stock>>,
    ) -> Option<Self> {
        let round_a_pond = by_water.iter().flatten().map(|stock| stock.groves as i32);
        let most_by_a_pond = round_a_pond.max().unwrap_or(0);
        let by_water = by_water.into_iter().map(|stock| {
            lands.push(stock?);
            Some(lands.len() as u8 - 1)
        });
        let by_water = by_water.collect();
        let crowns = structures.woods()?.clone();
        let kinds = structures.kinds().map(|kind| {
            let log = blocks.id_of(&kind.trunk.block)?;
            let bough = kind.trunk.bough.as_ref();
            Some(TreeBlocks {
                log,
                bough: bough.map_or(Some(log), |name| blocks.id_of(name))?,
                leaves: blocks.id_of(&kind.canopy.block)?,
            })
        });
        let kinds: Option<Arc<[TreeBlocks]>> = kinds.collect();
        let grown = lands.iter().flat_map(|land| &land.mix);
        let bounds = grown.map(|&(kind, _)| crowns.bounds_of(kind.into()));
        let bounds: Vec<_> = bounds.collect();
        let reach = bounds.iter().map(|b| b.1).max()?;
        // (What asks how high a tree may stand adds the reach to the trunk.)
        let tall = bounds.iter().map(|b| b.0 .1 + (b.2 - reach).max(0)).max()?;
        let most = lands.iter().map(Stock::stocked);
        Some(Self {
            most: most.fold(Stocked::default(), Stocked::or_more),
            crowns,
            blocks: kinds?,
            lands: lands.into(),
            by_water,
            most_by_a_pond,
            largest: (tall, reach),
        })
    }

    /// One forest of oaks (step 1) in place of the giant forest: [`OF_OAKS`] of them, whatever
    /// that land has now, each as the structures of a world of woods have it
    /// ([`StructureRegistry::in_a_wood`](cubara_voxel::StructureRegistry::in_a_wood)).
    /// `None` where either is missing.
    pub fn giant_forest(
        blocks: &BlockRegistry,
        biomes: &cubara_voxel::BiomeRegistry,
        structures: &cubara_voxel::StructureRegistry,
    ) -> Option<Self> {
        let mut all = biomes.all().iter();
        all.find(|b| b.name == "cubara:giant_forest")?;
        let oaks = Stock {
            share: OF_OAKS,
            groves: 0,
            mix: vec![(0, 1)],
        };
        Self::new(blocks, structures, vec![oaks], vec![None])
    }

    /// Every land with the trees its file names: those of the structures that are kinds of
    /// a wood.
    pub fn of_the_lands(
        blocks: &BlockRegistry,
        biomes: &cubara_voxel::BiomeRegistry,
        structures: &cubara_voxel::StructureRegistry,
    ) -> Option<Self> {
        let kind = |name: &str| structures.kinds().position(|kind| kind.name == name);
        let stock = |trees: &cubara_voxel::TreesDef| {
            let mix = trees.mix.iter();
            let mix = mix.map(|(name, weight)| Some((kind(name)? as u8, *weight)));
            Some(Stock {
                share: trees.share,
                groves: trees.groves,
                mix: mix.collect::<Option<_>>()?,
            })
        };
        let lands = biomes.all().iter().map(|land| stock(&land.trees));
        let by_water = (biomes.all().iter()).map(|land| match &land.by_water {
            Some(trees) => stock(trees).map(Some),
            None => Some(None),
        });
        Self::new(
            blocks,
            structures,
            lands.collect::<Option<_>>()?,
            by_water.collect::<Option<_>>()?,
        )
    }

    /// **What stands where water has made a dry land green** (`docs/BIOMES.md` §9.2): the
    /// trees its file has for that, from its own thickness where the green ends to theirs at
    /// the water. `None` for any other place.
    fn stands_by_water(&self, at: &biome::Among) -> Option<(usize, Stocked)> {
        let by = at.by_water?;
        let dry = usize::from(by.land.0);
        let land = usize::from((*self.by_water.get(dry)?)?);
        let close = (by.soak - BY_WATER_FROM).max(0) * 1000 / (1000 - BY_WATER_FROM);
        let stocked = self.lands[land].stocked_by_water(by.lake);
        let stocked = stocked.mixed(close * close / 1000, self.lands[dry].stocked());
        Some((land, stocked.thinned(at.thin)))
    }

    /// The most squares in 1,000 that can hold a tree under a dry `air` with this `grove`,
    /// **whatever the water does**: by a river, and by a lake or a pond, whose grove is far
    /// more. Where a land's file names the trees by its water, water leaves it its own, or
    /// those across its border, or gives it a mean of its own and those
    /// ([`stands_by_water`](Self::stands_by_water)). `None` for any other land, which water
    /// can turn into a wood: there the most of all lands bounds it.
    fn room_under(&self, biomes: &biome::Biomes, air: &biome::Air, grove: i32) -> Option<[i32; 2]> {
        let own = biomes.pick(air);
        let by = (*self.by_water.get(usize::from(own.0))?)?;
        let across = biomes.among(air).across;
        let dry = [own, across].map(|land| self.lands[usize::from(land.0)].stocked());
        let dry = dry.map(|stocked| stocked.in_a(grove));
        let by = &self.lands[usize::from(by)];
        Some([false, true].map(|lake| {
            let wet = by.stocked_by_water(lake).in_a(grove);
            dry.into_iter().chain([wet]).fold(0, i32::max)
        }))
    }

    /// The tallest trunk, and how far the widest crown reaches: what bounds a tree.
    pub fn largest(&self) -> (i32, i32) {
        self.largest
    }

    /// The most trees there is room for in any land of the world.
    pub(crate) fn room(&self) -> Stocked {
        self.most
    }

    /// How often each kind stands where trees stand alone, which is where the far terrain's
    /// tops show them: in the open lands, or where there are none in all.
    pub(crate) fn weights_in_the_open(&self) -> [f32; 8] {
        let open = |land: &&Stock| (land.share as i32) < WOOD_FROM && land.share > 0;
        let lands = &self.lands[..self.by_water.len()];
        let any = lands.iter().any(|land| open(&land));
        let mut weights = [0.0; 8];
        for land in lands.iter().filter(|land| !any || open(land)) {
            let all: u32 = land.mix.iter().map(|(_, weight)| weight).sum();
            for &(kind, weight) in &land.mix {
                weights[kind as usize] += (land.share * weight) as f32 / all.max(1) as f32;
            }
        }
        weights
    }

    /// What kind of tree the block is of, and whether it is a leaf.
    pub fn is_of(&self, block: BlockId) -> Option<(usize, bool)> {
        let of = |tree: &TreeBlocks| [tree.log, tree.bough, tree.leaves].contains(&block);
        let kind = self.blocks.iter().position(of)?;
        Some((kind, self.blocks[kind].leaves == block))
    }
}

/// The tree of a square before anybody has looked at the ground it stands on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drawn {
    pub(super) x: i32,
    pub(super) z: i32,
    height: i32,
    look: TreeLook,
}

/// **What the trees of a wood fill** of the columns of a chunk, or of fewer: a bit a
/// block, tree by tree, so that a block asks for one bit and not each of the up to 25
/// crowns that reach the chunk.
#[derive(Clone, Debug)]
pub(crate) struct Canopy {
    /// The first of the columns, and the lowest row.
    min: [i32; 2],
    low: i32,
    rows: Vec<CanopyRow>,
}

/// One row of blocks: per `z` a bit for each `x`.
#[derive(Clone, Copy, Debug, Default)]
struct CanopyRow {
    logs: [u16; Chunk::SIZE],
    leaves: [u16; Chunk::SIZE],
    /// The logs that are boughs or roots.
    boughs: [u16; Chunk::SIZE],
    /// How green each leaf is ([`TreeLook::shade`]): the lower and the upper bit of it.
    shade: [[u16; Chunk::SIZE]; 2],
    /// Which kind of tree each block is of, the lowest bit first.
    kind: [[u16; Chunk::SIZE]; 3],
}

impl CanopyRow {
    /// The two bits of the leaf's shade.
    fn shade(&self, k: usize, i: usize) -> u8 {
        let [lower, upper] = self.shade.map(|bits| (bits[k] >> i & 1) as u8);
        lower | upper << 1
    }

    /// Which kind of tree the block is of.
    fn kind(&self, k: usize, i: usize) -> u8 {
        let bits = self.kind.map(|bits| (bits[k] >> i & 1) as u8);
        bits[0] | bits[1] << 1 | bits[2] << 2
    }

    /// The blocks `new` of a row are of this kind of tree.
    fn is_of(&mut self, k: usize, new: u16, kind: usize) {
        for (bit, of) in self.kind.iter_mut().enumerate() {
            let set = if kind >> bit & 1 == 1 { new } else { 0 };
            of[k] = of[k] & !new | set;
        }
    }
}

impl Canopy {
    /// Where a column's bits stand: its `z` and the bit of its `x`.
    fn place(&self, [x, z]: [i32; 2]) -> (usize, usize) {
        ((z - self.min[1]) as usize, (x - self.min[0]) as usize)
    }

    /// What stands in the block, one of the columns this was made for, and of which kind
    /// of tree.
    pub(crate) fn part(&self, [x, y, z]: [i32; 3]) -> Option<(TreePart, u8)> {
        let row = self.rows.get(usize::try_from(y - self.low).ok()?)?;
        let (k, i) = self.place([x, z]);
        let has = |bits: &[u16; Chunk::SIZE]| bits[k] >> i & 1 == 1;
        let part = match () {
            _ if has(&row.boughs) => TreePart::Bough,
            _ if has(&row.logs) => TreePart::Trunk,
            _ if has(&row.leaves) => TreePart::Canopy,
            _ => return None,
        };
        Some((part, row.kind(k, i)))
    }

    /// How green the leaf in the block is, if a leaf of the wood's is there.
    #[cfg(test)]
    pub(crate) fn shade(&self, [x, y, z]: [i32; 3]) -> Option<u8> {
        let row = self.rows.get(usize::try_from(y - self.low).ok()?)?;
        let (k, i) = self.place([x, z]);
        (row.leaves[k] >> i & 1 == 1).then(|| row.shade(k, i))
    }

    /// Every leaf in a shade of its own ([`TreeLook::shade`] over 0) in the chunk of
    /// these columns from `floor` on, by its cell there, and of which kind of tree it is.
    pub(crate) fn greens(&self, floor: i32, mut each: impl FnMut([usize; 3], u8, u8)) {
        for y in 0..Chunk::SIZE {
            let row = usize::try_from(floor + y as i32 - self.low);
            let Some(row) = row.ok().and_then(|row| self.rows.get(row)) else {
                continue;
            };
            for z in 0..Chunk::SIZE {
                let mut left = (row.shade[0][z] | row.shade[1][z]) & !row.logs[z];
                while left != 0 {
                    let x = left.trailing_zeros() as usize;
                    left &= left - 1;
                    each([x, y, z], row.kind(z, x), row.shade(z, x));
                }
            }
        }
    }

    /// Whether one of its rows is among the chunk's from `floor` on.
    pub(crate) fn reaches(&self, floor: i32) -> bool {
        floor < self.low + self.rows.len() as i32 && self.low < floor + Chunk::SIZE as i32
    }

    /// The highest block of a tree in the column.
    pub(crate) fn top_at(&self, column: [i32; 2]) -> Option<i32> {
        let (k, i) = self.place(column);
        let there = |row: &CanopyRow| (row.logs[k] | row.leaves[k]) >> i & 1 == 1;
        self.rows
            .iter()
            .rposition(there)
            .map(|row| self.low + row as i32)
    }

    /// Per column of a chunk, `x` first, the leaf that closes the roof over what is under
    /// it: the third from the top ([`ROOF`](cubara_voxel::ROOF)); `i32::MIN` where there
    /// are fewer.
    pub(crate) fn roofs(&self) -> [i32; Chunk::SIZE * Chunk::SIZE] {
        const { assert!(cubara_voxel::ROOF == 3) };
        let mut roofs = [i32::MIN; Chunk::SIZE * Chunk::SIZE];
        for z in 0..Chunk::SIZE {
            // Where one leaf has been met on the way down, where two, and where three.
            let mut met = [0u16; 3];
            for (k, row) in self.rows.iter().enumerate().rev() {
                let mut closed = row.leaves[z] & met[1] & !met[2];
                met[2] |= closed;
                met[1] |= row.leaves[z] & met[0];
                met[0] |= row.leaves[z];
                while closed != 0 {
                    roofs[z * Chunk::SIZE + closed.trailing_zeros() as usize] = self.low + k as i32;
                    closed &= closed - 1;
                }
            }
        }
        roofs
    }

    /// Fill in one tree, of the columns before `end`.
    fn add(&mut self, tree: &PlacedTree, crowns: &Crowns, end: [i32; 2]) {
        let (crown, turn) = (crowns.get(tree.look), tree.look.turn);
        let kind = crown.kind();
        let topmost = tree.base + tree.height - 1;
        let [x0, z0] = self.min;
        let mask = (1u64 << (end[0] - x0)) - 1;
        // The crown's bits along x, moved to where its trunk stands.
        let shift = tree.x - CROWN_REACH - x0;
        let moved = |bits: u32| match shift < 0 {
            true => (u64::from(bits) >> -shift & mask) as u16,
            false => (u64::from(bits) << shift & mask) as u16,
        };
        let r = crown.reach();
        let along = z0.max(tree.z - r)..end[1].min(tree.z + r + 1);
        let (lowest, highest) = crown.rows();
        for dy in lowest..=highest {
            let row = &mut self.rows[(topmost + dy - self.low) as usize];
            for z in along.clone() {
                let k = (z - z0) as usize;
                // Where two crowns meet, the leaf is the first one's.
                let new = moved(crown.leaves(turn, dy, z - tree.z)) & !row.leaves[k];
                row.leaves[k] |= new;
                row.is_of(k, new & !row.logs[k], kind);
                for (bit, shade) in row.shade.iter_mut().enumerate() {
                    shade[k] |= if tree.look.shade >> bit & 1 == 1 {
                        new
                    } else {
                        0
                    };
                }
            }
        }
        let (lowest, highest) = crown.bough_rows();
        for dy in lowest..=highest {
            let row = &mut self.rows[(topmost + dy - self.low) as usize];
            for z in along.clone() {
                let k = (z - z0) as usize;
                let new = moved(crown.boughs(turn, dy, z - tree.z)) & !row.logs[k];
                row.logs[k] |= new;
                row.boughs[k] |= new;
                row.is_of(k, new, kind);
            }
        }
        // The trunk and its roots, pillar by pillar.
        let wide = 0..crown.width();
        let trunk = wide
            .clone()
            .flat_map(|z| wide.clone().map(move |x| (x, z, tree.height, false)));
        let roots = crown.roots(turn).iter();
        let roots = roots.map(|&(x, z, high)| (x, z, high, true));
        // They begin in the ground, which keeps its own blocks: it may lie lower beside the
        // trunk's middle.
        let under = tree.base - foot_of(tree, crown);
        for (dx, dz, high, root) in trunk.chain(roots) {
            let [x, z] = [tree.x + dx, tree.z + dz];
            if !(x0..end[0]).contains(&x) || !(z0..end[1]).contains(&z) {
                continue;
            }
            let (k, i) = self.place([x, z]);
            let foot = (tree.base - under - self.low) as usize;
            for row in &mut self.rows[foot..foot + (high + under) as usize] {
                // A trunk goes through whatever bough of a neighbour lies across it.
                let new = 1 << i & if root { !row.logs[k] } else { !0 };
                row.logs[k] |= new;
                row.boughs[k] = row.boughs[k] & !new | if root { new } else { 0 };
                row.is_of(k, new, kind);
            }
        }
    }
}

/// The lowest block of a tree: a wide foot begins two blocks deep, or on a slope it would
/// stand on air to one side.
fn foot_of(tree: &PlacedTree, crown: &cubara_voxel::Crown) -> i32 {
    let wide = crown.width() > 1 || !crown.roots(0).is_empty();
    tree.base - if wide { STEP } else { 0 }
}

/// Whose leaves a wide cell wears that stands up as a wood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// Of the kind of its tree, or of most of its trees.
    Kind(u8),
    /// Of all the trees of a land: an index of [`Wood::lands`].
    Land(u8),
}

/// What a wide cell draws of the wood on it: the blocks `from..=top` are leaves,
/// and under them stand trunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stand {
    pub top: i32,
    pub from: i32,
    pub whose: Whose,
}

/// A square as high as its tree: the mean of the crown's own top, down to its lowest
/// leaf.
pub(super) fn stand_of(tree: &PlacedTree, crowns: &Crowns) -> Stand {
    let (crown, topmost) = (crowns.get(tree.look), tree.base + tree.height - 1);
    Stand {
        top: topmost + crown.mean_top(),
        from: topmost + crown.rows().0,
        whose: Whose::Kind(crown.kind() as u8),
    }
}

/// The shade of green a tree's own draw gives it.
fn shade_of(drawn: u64) -> u8 {
    ((drawn >> 24) % cubara_voxel::LEAF_SHADES as u64) as u8
}

/// A slow noise from 0 to 2,000, 1,000 in its middle: how thickly a place is
/// wooded, against the wood's own share.
pub(crate) fn grove(seed: u64, x: i32, z: i32) -> i32 {
    let mut sum = 0i64;
    let mut parts = 0i64;
    for (n, counts) in WAVES {
        let (i, j) = (x.div_euclid(n), z.div_euclid(n));
        let node = |a: i32, b: i32| {
            (crate::noise::hash(seed ^ 0x6_0E5 ^ n as u64, i + a, 0, j + b) % 2001) as i64
        };
        // Smooth from node to node, so that no clearing has the lattice's corners.
        let n = i64::from(n);
        let ease = |t: i32| {
            let t = i64::from(t);
            t * t * (3 * n - 2 * t) / (n * n)
        };
        let (u, v) = (ease(x.rem_euclid(n as i32)), ease(z.rem_euclid(n as i32)));
        let near = node(0, 0) * (n - u) + node(1, 0) * u;
        let far = node(0, 1) * (n - u) + node(1, 1) * u;
        sum += counts * (near * (n - v) + far * v) / (n * n);
        parts += counts;
    }
    (1000 + (sum / parts - 1000) * STEEPER / 10).clamp(0, 2000) as i32
}

/// Squares along a side of a chunk column, and how many it has.
const ACROSS: i32 = Chunk::SIZE as i32 / SQUARE;
const PER_CHUNK: usize = (ACROSS * ACROSS) as usize;

/// How many chunk columns' trees are kept, and of how many what they fill: those of the
/// finest level and as many again ([`light`](crate::light) keeps their tops, with what the
/// trees fill of them: the same ones). PROVISIONAL.
const KEEP_GROWN: usize = 1024;

/// **The trees that the jobs of a world have worked out**, by chunk column. Every job looks
/// at those round its own columns, so without this a tree was put on its ground some thirty
/// times. An accelerator (`docs/PHASE3_ARCHITECTURE.md` §3): a tree is a function of the
/// seed and its square.
pub(super) struct Grown {
    trees: Keep<[i32; 2], [Option<PlacedTree>; PER_CHUNK]>,
    canopies: Keep<[i32; 2], Option<Arc<Canopy>>>,
}

impl Default for Grown {
    fn default() -> Self {
        Self {
            trees: Keep::new(KEEP_GROWN),
            canopies: Keep::new(KEEP_GROWN),
        }
    }
}

impl std::fmt::Debug for Grown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Grown")
    }
}

impl WorldGen {
    /// The woods of this world; `None` in the game, until the biomes go on.
    pub fn wood(&self) -> Option<&Wood> {
        self.wood.as_ref()
    }

    /// Whose trees stand in the middle of a square of `w` blocks, in a world of biomes
    /// ([`biome::Biomes::among`]): those of the land its ground is, water and all.
    pub(super) fn among(&self, square: [i32; 2], w: i32) -> Option<biome::Among> {
        let biomes = self.surfaces()?.biomes();
        let air = self.dry_air_over(square, w);
        Some(self.among_under(biomes, square, w, air))
    }

    /// [`among`](Self::among) of a square whose dry `air` is known.
    fn among_under(
        &self,
        biomes: &biome::Biomes,
        square: [i32; 2],
        w: i32,
        air: biome::Air,
    ) -> biome::Among {
        self.water_over(square, w, air).map_or_else(
            || biomes.among(&air),
            |by| biomes.among_by_water(&air, &by.air, by.in_1000(), by.lake),
        )
    }

    /// How thickly a square of `w` blocks is stocked with trees, before the grove is
    /// counted in: near a border the mean of both lands.
    pub(crate) fn stocked_over(&self, square: [i32; 2], w: i32) -> Stocked {
        let Some(wood) = &self.wood else {
            return Stocked::default();
        };
        let of = |land: usize| wood.lands[land].stocked();
        self.among(square, w).map_or_else(
            || of(0),
            |at| {
                if let Some((_, stocked)) = wood.stands_by_water(&at) {
                    return stocked;
                }
                let [own, across] = [at.own, at.across].map(|land| of(land.0.into()));
                across.mixed(at.strays, own).thinned(at.thin)
            },
        )
    }

    /// Squares in 1,000 with a tree at a column of a place so `stocked`, the grove counted
    /// in.
    pub(crate) fn grown_in(&self, stocked: Stocked, x: i32, z: i32) -> i32 {
        match stocked.is_bare() {
            true => 0,
            false => stocked.in_a(grove(self.seed, x, z)),
        }
    }

    /// Squares in 1,000 with a tree in a square of `w` blocks, the grove counted in, asked at
    /// its middle. 0 in a world without woods.
    pub(crate) fn wooded_over(&self, square: [i32; 2], w: i32) -> i32 {
        let [x, z] = square.map(|v| v + w / 2);
        self.grown_in(self.stocked_over(square, w), x, z)
    }

    /// The same of what may stand up as a wood from afar ([`Stocked::as_a_wood`]).
    pub(crate) fn wood_over(&self, square: [i32; 2], w: i32) -> i32 {
        let [x, z] = square.map(|v| v + w / 2);
        self.grown_in(self.stocked_over(square, w).as_a_wood(), x, z)
    }

    /// The land whose trees a square of `w` blocks follows, by a `draw` of its own: near a
    /// border now and then the one across it.
    fn standing(&self, wood: &Wood, square: [i32; 2], w: i32, draw: u64) -> Standing {
        Self::standing_at(wood, self.among(square, w), draw)
    }

    /// [`standing`](Self::standing) of a place whose lands are known.
    fn standing_at(wood: &Wood, at: Option<biome::Among>, draw: u64) -> Standing {
        let Some(at) = at else {
            return Standing {
                land: 0,
                stocked: wood.lands[0].stocked(),
                stunted: false,
            };
        };
        let (land, stocked) = wood.stands_by_water(&at).unwrap_or_else(|| {
            let land: usize = match (draw % 1000) as i32 >= at.strays {
                true => at.own.0.into(),
                false => at.across.0.into(),
            };
            (land, wood.lands[land].stocked().thinned(at.thin))
        });
        Standing {
            land,
            stocked,
            stunted: at.stunted,
        }
    }

    /// Whether a wood stands at the column: thick enough to be one, on ground that
    /// carries trees.
    pub fn is_wooded(&self, x: i32, z: i32) -> bool {
        self.wood_over([x, z], 1) >= WOOD_FROM && self.carries_a_wood(&self.column(x, z))
    }

    /// Whether a node of `level` draws a tree as the fewer boxes of its two models: from
    /// [`FEWER_BOXES_FROM`] on, in a world of woods.
    pub fn as_fewer_boxes(&self, level: u32) -> bool {
        level >= FEWER_BOXES_FROM && self.wood.is_some()
    }

    /// Whether the square stands in a wood, where wide cells stand up; outside one a
    /// tree stays a tree at every distance.
    pub(crate) fn in_a_wood(&self, square: [i32; 2]) -> bool {
        self.wood_over(square.map(|v| v * SQUARE), SQUARE) >= WOOD_FROM
    }

    /// The tree of the square, before anybody has looked at the ground: `None` where
    /// the draw leaves the square empty.
    pub(super) fn drawn_in(&self, square: [i32; 2]) -> Option<Drawn> {
        self.drawn(square, self.wood.as_ref()?.most, true)
    }

    /// The same of a square in a place that has no more trees than that
    /// ([`room_over`](Self::room_over)).
    pub(super) fn drawn_among(&self, square: [i32; 2], most: Stocked) -> Option<Drawn> {
        self.drawn(square, most, true)
    }

    /// [`drawn_among`](Self::drawn_among). With `weighed` a draw that the dry air already
    /// rules out does not ask the water; without it, as the tests hold beside that, every
    /// draw that any land has room for does.
    pub(super) fn drawn(&self, [i, j]: [i32; 2], most: Stocked, weighed: bool) -> Option<Drawn> {
        let wood = self.wood.as_ref()?;
        let middle = [i, j].map(|v| v * SQUARE + SQUARE / 2);
        let h = crate::noise::hash(self.seed ^ 0x300D, i, 0, j);
        // What no land there has room for is not asked which land it stands in.
        let draw = (h % 1000) as i32;
        let grove = grove(self.seed, middle[0], middle[1]);
        // The middle 6 x 6: trunks of two squares are at least 3 apart.
        let inside = |bits: u32| 1 + ((h >> bits) % (SQUARE as u64 - 2)) as i32;
        let [x, z] = [i * SQUARE + inside(16), j * SQUARE + inside(28)];
        // (Only by a pond a square may hold one more often than that.)
        let over = draw - most.in_a(grove);
        if over >= 0 && !(over < wood.most_by_a_pond && self.may_be_wet(x, z)) {
            return None;
        }
        let own = self.look_drawn([i, j]);
        let at = match self.surfaces() {
            None => None,
            Some(surfaces) => {
                let biomes = surfaces.biomes();
                let air = self.dry_air_over([x, z], 1);
                let room = wood.room_under(biomes, &air, grove);
                let none = |[river, lake]: [i32; 2]| {
                    draw >= lake || draw >= river && !self.may_be_by_a_lake(x, z)
                };
                if weighed && room.is_some_and(none) {
                    return None;
                }
                Some(self.among_under(biomes, [x, z], 1, air))
            }
        };
        let standing = Self::standing_at(wood, at, own >> 32);
        let land = &wood.lands[standing.land];
        let thick = standing.stocked.in_a(grove);
        if draw >= thick {
            return None;
        }
        let kind = land.kind(own >> 44)?;
        let stature = match () {
            _ if standing.stunted => Stature::Stunted,
            _ if (land.share as i32) < WOOD_FROM && thick < WOOD_FROM => Stature::Alone,
            _ => Stature::Wooded(thick as u32),
        };
        let look = TreeLook {
            crown: wood.crowns.drawn(kind.into(), (own % 1000) as u32, stature),
            turn: (own >> 16 & 3) as u8,
            shade: shade_of(own),
        };
        let (lo, hi) = wood.crowns.get(look).trunk();
        Some(Drawn {
            x,
            z,
            height: lo + ((h >> 40) % (hi - lo + 1).max(1) as u64) as i32,
            look,
        })
    }

    /// **The most trees any square has room for** on the ground `w` blocks a side from the
    /// column `min` on, both a multiple of the power of two `w`, before the grove is counted
    /// in: of every land that may stand there, by the bounds of its climate and its height
    /// ([`Biomes::may_stand`](biome::Biomes::may_stand)). With it, how many lands those are.
    pub(crate) fn room_over(&self, min: [i32; 2], w: i32) -> (Stocked, usize) {
        let Some(wood) = &self.wood else {
            return Default::default();
        };
        let all = (wood.most, wood.lands.len());
        let Some((_, air)) = self.surfaces().zip(self.air_within(min, w)) else {
            return all;
        };
        // Where water may wet the square, its ground may be as wet as water makes any, and
        // stand in a land of the dry air or of a wetter one (§5): the one with its trees by
        // the water, the other with its own.
        let soak = self.soak_within(min, w);
        let air = [air[0], air[1].soaked(soak, || FLAT)];
        self.room_in(&air, soak > 0)
    }

    /// The same between two airs: the lands that may stand there, and where the ground is
    /// `wet` also the trees they have by their water.
    pub(super) fn room_in(&self, air: &[biome::Air; 2], wet: bool) -> (Stocked, usize) {
        let Some((wood, surfaces)) = self.wood.as_ref().zip(self.surfaces()) else {
            return Default::default();
        };
        let mut room = (Stocked::default(), 0);
        surfaces.biomes().may_stand(air, |land, left| {
            let stocked = wood.lands[usize::from(land.0)].stocked();
            let mut most = stocked.thinned(left);
            let by = wood.by_water.get(usize::from(land.0)).copied().flatten();
            if let Some(by) = by.filter(|_| wet) {
                // (Mixed with its own trees and thinned by the wet air's share: neither
                // gives more than the most of the two, unthinned.)
                let by = wood.lands[usize::from(by)].stocked_by_water(true);
                most = most.or_more(stocked).or_more(by);
            }
            room = (room.0.or_more(most), room.1 + 1);
        });
        room
    }

    /// What the square's tree looks like, by a draw of its own.
    fn look_drawn(&self, [i, j]: [i32; 2]) -> u64 {
        crate::noise::hash(self.seed ^ 0xC407, i, 0, j)
    }

    /// How green the square's tree is, if it holds one ([`TreeLook::shade`]).
    pub(crate) fn shade_in(&self, square: [i32; 2]) -> u8 {
        shade_of(self.look_drawn(square))
    }

    /// The tree on its ground, where that carries one.
    pub(super) fn stood(&self, tree: Drawn) -> Option<PlacedTree> {
        let Drawn { x, z, height, look } = tree;
        let crown = self.wood.as_ref()?.crowns.get(look);
        Some(PlacedTree {
            x,
            z,
            base: self.carries_a_trunk([x, z], crown.width())? + 1,
            height,
            canopy_radius: crown.reach(),
            look,
        })
    }

    /// **The tree of one square**, if it holds one.
    #[cfg(test)]
    pub(crate) fn tree_in_square(&self, square: [i32; 2]) -> Option<PlacedTree> {
        self.stood(self.drawn_in(square)?)
    }

    /// How far, in blocks along the longer axis, the nearest trunk of the wood stands from
    /// `(x, z)`, looking no further than `reach`: square after square in growing rings,
    /// and no more of them than it takes.
    pub fn trunk_within(&self, x: i32, z: i32, reach: i32) -> Option<i32> {
        self.wood.as_ref()?;
        let [i, j] = [x, z].map(|v| v.div_euclid(SQUARE));
        let mut best: Option<i32> = None;
        for ring in 0..=reach / SQUARE + 1 {
            // A trunk in this ring is at least this far off.
            if best.is_some_and(|best| best <= (ring - 1) * SQUARE) {
                break;
            }
            for dj in -ring..=ring {
                for di in -ring..=ring {
                    if di.abs().max(dj.abs()) != ring {
                        continue;
                    }
                    if let Some(tree) = self.tree_in_square([i + di, j + dj]) {
                        let off = (tree.x - x).abs().max((tree.z - z).abs());
                        if off <= reach && best.is_none_or(|b| off < b) {
                            best = Some(off);
                        }
                    }
                }
            }
        }
        best
    }

    /// [`carries_a_tree`](Self::carries_a_tree) of every column under a trunk so wide, none
    /// a step from the first.
    fn carries_a_trunk(&self, [x, z]: [i32; 2], width: i32) -> Option<i32> {
        // These columns and the ones beside them, each worked out once.
        let side = width + 2;
        let asked = vec![Cell::new(None); (side * side) as usize];
        let ground = |cx: i32, cz: i32| {
            let slot: &Cell<Option<Ground>> = &asked[((cz - z + 1) * side + cx - x + 1) as usize];
            slot.get().unwrap_or_else(|| {
                let made = self.ground_at(cx, cz);
                slot.set(Some(made));
                made
            })
        };
        let surface = self.carries_a_tree([x, z], &ground)?;
        let others = (1..width * width).map(|k| [x + k % width, z + k / width]);
        let mut level = others.map(|column| self.carries_a_tree(column, &ground));
        let level = level.all(|own| own.is_some_and(|own| (own - surface).abs() < STEP));
        level.then_some(surface)
    }

    /// The height of the column's `ground` where a tree of the wood may stand on it: dry
    /// ground that [carries one](grows_on), no cave under it, no step beside it.
    fn carries_a_tree(
        &self,
        [x, z]: [i32; 2],
        ground: &impl Fn(i32, i32) -> Ground,
    ) -> Option<i32> {
        let own = ground(x, z);
        let surface = own.surface;
        let level = |dx: i32, dz: i32| (ground(x + dx, z + dz).surface - surface).abs() < STEP;
        let beside = |d: usize| {
            let [dx, dz] = GROUND_DIRECTIONS[d];
            ground(x + dx, z + dz)
        };
        let solid = || {
            let there = self.level0(x, surface, z, own, &beside);
            matches!(there, Level0::Ground | Level0::Sealed)
        };
        (!own.sunk
            && !own.in_a_river()
            && own.water.is_none()
            && grows_on(own.cover)
            && level(1, 0)
            && level(-1, 0)
            && level(0, 1)
            && level(0, -1)
            && solid())
        .then_some(surface)
    }

    /// Every tree of the wood with a block over the columns `min..=max`, in the
    /// order of the squares.
    pub(super) fn trees_reaching(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        mut each: impl FnMut(PlacedTree),
    ) {
        let Some(wood) = &self.wood else { return };
        let widest = wood.largest().1;
        let square = |v: i32| v.div_euclid(SQUARE);
        let [lo, hi] = [
            min.map(|v| square(v - widest)),
            max.map(|v| square(v + widest)),
        ];
        // By chunk column, and then in the order of the squares.
        let [first, last] = [lo, hi].map(|square| square.map(|s| s.div_euclid(ACROSS)));
        let across = last[0] - first[0] + 1;
        let kept: Vec<_> = (first[1]..=last[1])
            .flat_map(|cz| (first[0]..=last[0]).map(move |cx| [cx, cz]))
            .map(|chunk| self.trees_in_chunk(chunk))
            .collect();
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                let [cx, cz] = [
                    i.div_euclid(ACROSS) - first[0],
                    j.div_euclid(ACROSS) - first[1],
                ];
                let there = &kept[(cz * across + cx) as usize];
                let Some(tree) =
                    there[(j.rem_euclid(ACROSS) * ACROSS + i.rem_euclid(ACROSS)) as usize]
                else {
                    continue;
                };
                let r = tree.canopy_radius;
                if (min[0] - r..=max[0] + r).contains(&tree.x)
                    && (min[1] - r..=max[1] + r).contains(&tree.z)
                {
                    each(tree);
                }
            }
        }
    }

    /// The trees of a chunk column's squares, in their order, on their ground: worked out
    /// once for all the jobs of a world.
    pub(super) fn trees_in_chunk(&self, chunk: [i32; 2]) -> Arc<[Option<PlacedTree>; PER_CHUNK]> {
        debug_assert!(self.lod.is_none(), "a far patch asks its own ground");
        let make = || {
            let first = chunk.map(|c| c * ACROSS);
            let square = |k: usize| [first[0] + k as i32 % ACROSS, first[1] + k as i32 / ACROSS];
            // The draw first: it is a hash, the ground is a hundred times that.
            let drawn: [_; PER_CHUNK] = std::array::from_fn(|k| self.drawn_in(square(k)));
            if drawn.iter().all(Option::is_none) {
                return [None; PER_CHUNK];
            }
            // A trunk stands within its square, and so does all that it asks for.
            let size = Chunk::SIZE as i32;
            let min = chunk.map(|c| c * size);
            let land = self.tiled(min, min.map(|v| v + size));
            drawn.map(|tree| tree.and_then(|tree| land.stood(tree)))
        };
        self.grown.trees.get(chunk, make).0
    }

    /// What the wood fills of a chunk column, drawn once for all the jobs of a world.
    pub(super) fn canopy_of_chunk(&self, chunk: [i32; 2]) -> Option<Arc<Canopy>> {
        let make = || {
            let min = chunk.map(|c| c * Chunk::SIZE as i32);
            let canopy = self.canopy_over(min, min.map(|v| v + Chunk::SIZE as i32 - 1));
            canopy.map(Arc::new)
        };
        self.grown.canopies.get(chunk, make).0.as_ref().clone()
    }

    /// **How much of the ground lies in the shade of crowns**: of the `n` by `n` cells `w`
    /// blocks wide from the column `min` on, `x` first, how many columns have a roof of
    /// leaves over them ([`ROOF`](cubara_voxel::ROOF)). `None` where no crown reaches.
    pub(crate) fn crowned(&self, min: [i32; 2], w: i32, n: i32) -> Option<Vec<u16>> {
        const { assert!(cubara_voxel::ROOF == 3) };
        /// How far apart in height two leaves of a column are the same to the count. Only a
        /// giant and a crown far below it on a slope are, and it has three without that one.
        const HIGH: i32 = 64;
        let crowns = &*self.wood.as_ref()?.crowns;
        let side = w * n;
        debug_assert!(side <= 128, "a row of columns is one number");
        // The leaves over each row of columns, height by height: where two crowns run into
        // each other a leaf is one leaf.
        let mut rows = vec![[0u128; HIGH as usize]; side as usize];
        self.trees_reaching(min, min.map(|v| v + side - 1), |tree| {
            let crown = crowns.get(tree.look);
            let shift = tree.x - CROWN_REACH - min[0];
            let (topmost, (low, high)) = (tree.base + tree.height - 1, crown.rows());
            for dz in -crown.reach()..=crown.reach() {
                let row = usize::try_from(tree.z + dz - min[1]);
                let Some(leaves) = row.ok().and_then(|row| rows.get_mut(row)) else {
                    continue;
                };
                for dy in low..=high {
                    let bits = u128::from(crown.leaves(tree.look.turn, dy, dz));
                    leaves[(topmost + dy).rem_euclid(HIGH) as usize] |= match shift < 0 {
                        true => bits >> -shift,
                        false => bits << shift,
                    };
                }
            }
        });
        // The columns with one leaf over them, with two, and with three or more.
        let under_a_roof = |leaves: &[u128; HIGH as usize]| {
            let [_, _, three] = leaves.iter().fold([0; 3], |[one, two, three], leaf| {
                [one | leaf, two | (one & leaf), three | (two & leaf)]
            });
            three
        };
        let roofed: Vec<u128> = rows.iter().map(under_a_roof).collect();
        if roofed.iter().all(|&row| row == 0) {
            return None;
        }
        let cell = |k: i32| {
            let (x, z) = (k % n * w, (k / n * w) as usize);
            let of_a_row = |row: &u128| (row >> x & ((1 << w) - 1)).count_ones() as u16;
            roofed[z..z + w as usize].iter().map(of_a_row).sum()
        };
        Some((0..n * n).map(cell).collect())
    }

    /// What the wood fills of the columns `min..=max`, at most a chunk of them; `None`
    /// where no tree of it reaches them.
    pub(super) fn canopy_over(&self, min: [i32; 2], max: [i32; 2]) -> Option<Canopy> {
        let crowns = &*self.wood.as_ref()?.crowns;
        let mut trees = Vec::new();
        self.trees_reaching(min, max, |tree| trees.push(tree));
        let highest = |t: &PlacedTree| t.base + t.height - 1 + crowns.get(t.look).highest();
        let low = trees.iter().map(|t| foot_of(t, crowns.get(t.look))).min()?;
        let high = trees.iter().map(highest).max()?;
        let mut canopy = Canopy {
            min,
            low,
            rows: vec![CanopyRow::default(); (high - low + 1) as usize],
        };
        let end = max.map(|v| v + 1);
        trees.iter().for_each(|tree| canopy.add(tree, crowns, end));
        Some(canopy)
    }

    /// **What the cell `w` blocks wide at `(x0, z0)` draws of the wood on it**, its
    /// ground's top block at `ground` (§8.3). `None` for a cell narrower than a
    /// square: there the trees themselves are drawn.
    ///
    /// A square stands as high as its tree. Two squares wide, a cell stands at the
    /// mean of its trees where two or more of its four hold one. Wider it goes by
    /// `share`, how thick a wood it is ([`wood_over`](Self::wood_over)), and not by the
    /// draws: one cell in eight would drop to the ground by chance.
    pub(crate) fn stand_over(
        &self,
        [x0, z0]: [i32; 2],
        w: i32,
        ground: i32,
        share: impl FnOnce() -> i32,
    ) -> Option<Stand> {
        let wood = self.wood.as_ref().filter(|_| w >= SQUARE)?;
        let crowns = &*wood.crowns;
        if w > 2 * SQUARE {
            let thick = share();
            if thick < STANDS_FROM {
                return None;
            }
            let draw = crate::noise::hash(self.seed ^ 0xFA2, x0.div_euclid(w), w, z0.div_euclid(w));
            let land = self.standing(wood, [x0, z0], w, draw).land;
            let (top, from) = crowns.mean_stand(&wood.lands[land].mix, thick as u32);
            return Some(Stand {
                top: ground + top,
                from: ground + from,
                whose: Whose::Land(land as u8),
            });
        }
        let n = w / SQUARE;
        let (i0, j0) = (x0.div_euclid(SQUARE), z0.div_euclid(SQUARE));
        let (mut count, mut tops, mut lows) = (0, 0, 0);
        let mut whose = [0u8; 8];
        for square in (0..n * n).map(|k| [i0 + k % n, j0 + k / n]) {
            // (The draw first: of a square it leaves empty nobody asks the land.)
            let drawn = self.drawn_in(square).filter(|_| self.in_a_wood(square));
            if let Some(tree) = drawn.and_then(|tree| self.stood(tree)) {
                let Stand { top, from, .. } = stand_of(&tree, crowns);
                whose[crowns.get(tree.look).kind()] += 1;
                (count, tops, lows) = (count + 1, tops + top, lows + from);
            }
        }
        let mean = |sum: i32| div_round_half_even(i64::from(sum), i64::from(count)) as i32;
        (count >= n).then(|| Stand {
            top: mean(tops).max(ground + 1),
            from: mean(lows),
            whose: Whose::Kind((0..8).rev().max_by_key(|&k| whose[k]).unwrap_or(0) as u8),
        })
    }
}
