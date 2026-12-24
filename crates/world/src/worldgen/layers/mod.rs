//! The rock layers: which bed of rock holds a block (`docs/ROCK_LAYERS.md`).
//!
//! The world's stack of rock is the canyons' [`Stack`], going on above and below
//! it without end ([`beds`]). It winds ([`winding`]): a block's height in the
//! stack is its own height, moved. [`cell`] says which bed a block then lies in.
//! In the beds lie the ores, in [`clusters`] that grow with the distance to the
//! [`open`].
//!
//! Near a giant canyon it winds less and less, and at the canyon it lies as the
//! walls climb it ([`Calms`]). A world has the layers when its maps are made with
//! them ([`Maps::with_layers`]); the game's are not yet.
//!
//! [`Stack`]: crate::map::rock::Stack
//! [`Calms`]: crate::canyon::calm::Calms
//! [`Maps::with_layers`]: crate::map::maps::Maps::with_layers

mod beds;
mod cell;
mod clusters;
mod column;
mod open;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_far;
#[cfg(test)]
mod tests_ore;
mod winding;

use cubara_voxel::Chunk;

use self::beds::Beds;
pub(crate) use self::cell::Corners;
pub(crate) use self::column::{Band, MEAN_WHOLE};
pub use self::open::{Open, Squares};
use crate::worldgen::map::rock::Stack;

/// How many boundaries' numbers one bed has room for: its own, and two for each
/// lens in it.
const NUMBERS: i32 = 8;

/// The bed a block lies in: its rock, and the boundary it lies on.
///
/// Two of them being equal asks for one boundary. Whether two blocks lie in one
/// bed is [`is_same_bed`](Self::is_same_bed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bed {
    /// The boundary the block lies on: [`NUMBERS`] times the number of the bed, 0
    /// for the lowest of the canyons' stack; in a bed with lenses, 1 and 2 more
    /// for the first lens and the rest of the bed above it, and so on. One bed can
    /// so lie on several.
    pub boundary: i32,
    /// Its rock, an index into [`ROCKS`](cubara_voxel::rock::ROCKS).
    pub rock: u8,
}

impl Bed {
    /// Whether this is the same bed as `other`: of one number and one rock. Where
    /// a lens ends, the rest of the bed above it lies straight on the part under
    /// it, and that is no edge.
    #[inline]
    pub fn is_same_bed(self, other: Bed) -> bool {
        let number = |bed: Bed| bed.boundary.div_euclid(NUMBERS);
        self.rock == other.rock && number(self) == number(other)
    }
}

/// The rock layers of one seed.
pub struct Layers {
    seed: u64,
    beds: Beds,
}

impl Layers {
    /// The layers round `stack`, whose bands are the beds in the middle; `seed`
    /// says the rest.
    ///
    /// In a world, `seed` is the maps' own (`maps_seed`), which `stack` is made
    /// from too; the tests, the example and `layers_cost` give a plain seed to both.
    pub fn new(stack: &Stack, seed: u64) -> Self {
        Self {
            seed,
            beds: Beds::new(stack, seed),
        }
    }

    /// The bed that holds the block, far from every canyon, and the height of the
    /// block's middle in the stack, 1/256 block.
    pub fn bed_at(&self, x: i32, y: i32, z: i32) -> (Bed, i64) {
        let block = [x, y, z];
        Corners::new(self, block, block).bed_at(block)
    }

    /// The rock of the block, far from every canyon: an index into
    /// [`ROCKS`](cubara_voxel::rock::ROCKS).
    pub fn rock_at(&self, x: i32, y: i32, z: i32) -> usize {
        usize::from(self.bed_at(x, y, z).0.rock)
    }

    /// The bed of every block of the chunk whose lowest block is `origin`, far from
    /// every canyon, in a chunk's order (x, then y, then z): what [`bed_at`](Self::bed_at) says of
    /// each, at a small part of the cost.
    ///
    /// # Panics
    ///
    /// If `origin` is not on the lattice of 8 blocks, as every chunk's is.
    pub fn fill(&self, origin: [i32; 3], beds: &mut [Bed; Chunk::VOLUME]) {
        let highest = origin.map(|v| v + Chunk::SIZE as i32 - 1);
        Corners::new(self, origin, highest).fill_chunk(origin, beds);
    }
}
