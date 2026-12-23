//! How far a place in the rock is from the open: the clusters of ore grow with it
//! (`docs/ROCK_LAYERS.md` §1.4).
//!
//! The least distance to the ground straight up and at 72 places round it, read
//! from the ground's heights on a lattice of [`STEP`] blocks. Those are kept by
//! [`Squares`] and never read from the area a job has at hand, so whoever asks,
//! and for whatever job, the distance is the same.

use std::array::from_fn;
use std::sync::Arc;

use crate::worldgen::canyon::keep::Keep;

/// Beyond this many blocks from the open nothing changes any more.
pub(super) const FAR: i64 = 512;

/// Blocks between two places of the lattice of heights.
const STEP: i32 = 32;
/// Blocks along a square of heights kept together, and places of the lattice.
const SQUARE: i32 = 256;
const PLACES: usize = (SQUARE / STEP) as usize;

/// The circles the ground is looked for on: how far away, in blocks, and one of
/// how many of the [`DIRECTIONS`]. Sparser near by, where the lattice has no more
/// places.
const CIRCLES: [(i32, usize); 6] = [(32, 2), (64, 2), (112, 2), (192, 1), (320, 1), (512, 1)];
/// Sixteen directions round a place, 1/256.
const DIRECTIONS: [[i32; 2]; 16] = [
    [256, 0],
    [237, 98],
    [181, 181],
    [98, 237],
    [0, 256],
    [-98, 237],
    [-181, 181],
    [-237, 98],
    [-256, 0],
    [-237, -98],
    [-181, -181],
    [-98, -237],
    [0, -256],
    [98, -237],
    [181, -181],
    [237, -98],
];
/// A place of the lattice lies less than this from the place on a circle it is
/// taken for, blocks: half a step along each axis, and the rounding.
const ASIDE: i32 = 26;

/// Squares kept: some 5,700 blocks across, and under 400 bytes each.
const KEEP_SQUARES: usize = 512;

/// The ground's heights at a square's places, x first.
type Heights = [i32; PLACES * PLACES];

/// The ground's heights on the lattice, for one world: made square by square,
/// each a pure function of the seed.
pub struct Squares(Keep<[i32; 2], Heights>);

impl Default for Squares {
    fn default() -> Self {
        Self(Keep::new(KEEP_SQUARES))
    }
}

impl Squares {
    /// The area whose ground is read to make the squares that a job over the
    /// blocks `[min, max]` (inclusive) asks: whole squares.
    pub(crate) fn area(min: [i32; 2], max: [i32; 2]) -> ([i32; 2], [i32; 2]) {
        let reach = FAR as i32 + ASIDE + super::clusters::REACH;
        let square = |v: i32| v.div_euclid(SQUARE) * SQUARE;
        (
            min.map(|v| square(v - reach)),
            max.map(|v| square(v + reach) + SQUARE - STEP),
        )
    }
}

/// The world's ground: the height of the highest block of ground of a column. The
/// world's own and never a far quad's, or the ore would differ from one job to
/// the next.
pub trait Ground {
    /// Of one column.
    fn column(&self, x: i32, z: i32) -> i32;

    /// Of the places `low` to `low` and 7 steps of `step` blocks along each axis, x
    /// first: [`column`](Self::column) of each.
    fn square(&self, low: [i32; 2], step: i32) -> [i32; 64] {
        from_fn(|k| {
            let [i, j] = [k % PLACES, k / PLACES].map(|v| v as i32);
            self.column(low[0] + i * step, low[1] + j * step)
        })
    }
}

impl<F: Fn(i32, i32) -> i32> Ground for F {
    fn column(&self, x: i32, z: i32) -> i32 {
        self(x, z)
    }
}

/// The way to the open for one job.
pub struct Open<'a, G> {
    squares: &'a Squares,
    ground: G,
    /// The squares this job has asked, by the low bits of their number: more to a
    /// side than one place reads, so that none is fetched twice for it.
    asked: [Option<([i32; 2], Arc<Heights>)>; 64],
}

impl<'a, G: Ground> Open<'a, G> {
    pub fn new(squares: &'a Squares, ground: G) -> Self {
        Self {
            squares,
            ground,
            asked: [const { None }; 64],
        }
    }

    /// The height of the ground at a column.
    pub(super) fn ground(&self, x: i32, z: i32) -> i32 {
        self.ground.column(x, z)
    }

    /// The heights that are kept from the column `low` on.
    #[cfg(test)]
    pub(super) fn heights(&self, low: [i32; 2]) -> Heights {
        self.ground.square(low, STEP)
    }

    /// The ground at place `(i, j)` of the lattice.
    fn height(&mut self, i: i32, j: i32) -> i32 {
        let places = PLACES as i32;
        let square = [i, j].map(|v| v.div_euclid(places));
        let kept = &mut self.asked[(square[0] & 7 | (square[1] & 7) << 3) as usize];
        if kept.as_ref().is_none_or(|(of, _)| *of != square) {
            let low = square.map(|v| v * SQUARE);
            let make = || self.ground.square(low, STEP);
            let (heights, _) = self.squares.0.get(square, make);
            *kept = Some((square, heights));
        }
        let (_, heights) = kept.as_ref().expect("fetched");
        heights[i.rem_euclid(places) as usize + PLACES * j.rem_euclid(places) as usize]
    }

    /// The distance from a place under the ground to the open, whole blocks and at
    /// most [`FAR`]. `ground` is the ground of its own column.
    pub(super) fn distance(&mut self, [x, y, z]: [i32; 3], ground: i32) -> i64 {
        let square = |v: i32| i64::from(v) * i64::from(v);
        let mut least = square((ground - y).max(0)).min(FAR * FAR);
        for (radius, every) in CIRCLES {
            // The wider circles lie farther than what is found.
            if least <= square(radius - ASIDE) {
                break;
            }
            for [dx, dz] in DIRECTIONS.into_iter().step_by(every) {
                let near = |v: i32, d: i32| (v + radius * d / 256 + STEP / 2).div_euclid(STEP);
                let (i, j) = (near(x, dx), near(z, dz));
                let up = (self.height(i, j) - y).max(0);
                least = least.min(square(i * STEP - x) + square(j * STEP - z) + square(up));
            }
        }
        least.isqrt()
    }
}
