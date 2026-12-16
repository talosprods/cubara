//! Closed basins: land that drains into itself.
//!
//! A basin is an extra starting point of the climb, inland, at a height of its
//! own (§12.6). The climb makes the land around it rise from that height like any
//! other coast. Afterwards [`Basin::deepen`] lowers the inside of the basin's
//! catchment so that the floor may lie far below the sea, while keeping the order
//! of the heights (so rivers still run down to the floor) and leaving the rim and
//! everything above it alone (so the sea cannot run in).
//!
//! How deep a basin is, is a hash of the basin: **not** of any water balance, as
//! the height never reads the climate. How full it is, is #353's.

use super::hashing::lo01;
use super::node::KEY_SHIFT;

/// A closed basin of the coarsest map level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Basin {
    /// Names the basin across regions and levels: a hash of where it started.
    pub id: u64,
    /// The height of its starting node, in 1/256 block, before deepening.
    pub base: i64,
    /// The height of the lowest pass out of it, in 1/256 block.
    pub rim: i64,
    /// The height the starting node is lowered to, in 1/256 block.
    pub floor: i64,
}

impl Basin {
    /// A basin that has only been started: its rim and floor come after the climb.
    pub fn started(id: u64, base: i64) -> Self {
        Self {
            id,
            base,
            rim: i64::MAX,
            floor: 0,
        }
    }

    /// The height the land of this basin has after deepening, in 1/256 block.
    ///
    /// Monotone in `h` (a lower node stays lower), the identity from the rim up,
    /// and `floor` at the base: a smooth easing in between.
    pub fn deepen(&self, h: i64) -> i64 {
        if h >= self.rim {
            return h;
        }
        let t = (h - self.base).max(0) as f64 / (self.rim - self.base) as f64;
        self.floor + ((self.rim - self.floor) as f64 * t * (0.15 + 0.85 * t)) as i64
    }

    /// Fix the floor once the rim is known.
    ///
    /// A basin whose rim is less than six blocks over its base stays where it is.
    /// Otherwise the floor is a depth of 50 to 400 blocks below the sea (a hash
    /// of the basin, weighted to the shallow), but never so deep that the walls
    /// are more than seven times as steep as the land was, and never above the
    /// base.
    pub fn set_floor(&mut self) {
        if self.rim == i64::MAX {
            self.rim = self.base;
        }
        let u = lo01(self.id >> 3);
        let want = -((50.0 + 350.0 * u * u) * 256.0) as i64;
        self.floor = if self.rim - self.base < 6 * 256 {
            self.base
        } else {
            want.max(self.rim - 7 * (self.rim - self.base)).min(self.base)
        };
    }
}

/// The height, in 1/256 block, of a node that drains into `basin`, after
/// deepening: the one place the deepening is applied.
#[inline]
pub fn deepened_key_height(basin: Option<&Basin>, key: i64) -> i64 {
    let h = key >> KEY_SHIFT;
    match basin {
        Some(b) => b.deepen(h),
        None => h,
    }
}

/// The pass between two neighbours, in 1/256 block: a quarter of the way from the
/// higher of the two to where climbing from both sides would meet.
///
/// `a` and `b` are the two heights, `cost` the cost of the edge between them in
/// blocks.
#[inline]
pub fn pass_height(a: i64, b: i64, cost: f64) -> i64 {
    (3 * a.max(b) + (a + b + (cost * 256.0) as i64) / 2) / 4
}
