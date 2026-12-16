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

/// How far under the coarsest map's pass the deepening leaves the land alone, at
/// most, in 1/256 block (and never more than half the basin's height over its
/// base).
///
/// The rim is the lowest pass found on the coarsest map, at 16 km between
/// nodes. The finer maps find lower ones: of about 700 basins on each of three
/// seeds (4000, 5000, 6000), 3 to 5 had a way in under the coarse rim on
/// map level 1, by up to 9 blocks, and up to a third of the basin's height. Chosen, not derived: with
/// this allowance the lowest way in stays over the rim on every seed and on map
/// levels 1 and 2 (`no_basin_floor_reaches_the_sea_below_its_rim`).
pub const RIM_ALLOWANCE: i64 = 32 * 256;

/// A closed basin of the coarsest map level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Basin {
    /// Names the basin across regions and levels: a hash of where it started.
    pub id: u64,
    /// The height of its starting node, in 1/256 block, before deepening.
    pub base: i64,
    /// The height under which the deepening works, in 1/256 block: the lowest pass
    /// out of it that the coarsest map found, less [`RIM_ALLOWANCE`].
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
    /// The rim the deepening leaves alone is lower than the pass the coarsest map
    /// found: a finer map has lower passes, and a way in under the rim would let
    /// the sea into the basin (see [`RIM_ALLOWANCE`]). So the rim is lowered
    /// first, and the floor is chosen against the rim and span that are kept.
    ///
    /// A basin whose pass is less than six blocks over its base stays where it
    /// is. Otherwise the floor is a depth of 50 to 400 blocks below the sea (a
    /// hash of the basin, weighted to the shallow), but never so deep that the
    /// walls are more than seven times as steep as the land was (`rim - floor <=
    /// 7 * (rim - base)`, with the stored values), and never above the base.
    pub fn set_floor(&mut self) {
        if self.rim == i64::MAX {
            self.rim = self.base;
        }
        let pass_span = self.rim - self.base;
        self.rim -= (pass_span / 2).min(RIM_ALLOWANCE);
        let u = lo01(self.id >> 3);
        let want = -((50.0 + 350.0 * u * u) * 256.0) as i64;
        let span = self.rim - self.base;
        self.floor = if pass_span < 6 * 256 {
            self.base
        } else {
            want.max(self.rim - 7 * span).min(self.base)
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
