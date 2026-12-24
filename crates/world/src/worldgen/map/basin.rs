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
//! the height never reads the climate. How full it is, is #353's: the water level
//! of a basin ([`Basin::level`], section 12.23) is the height at which a lake is just
//! large enough to evaporate what flows in.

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
    /// The box of the nodes of map level 0 that drain into the basin, as node
    /// indices `[x min, z min, x max, z max]` (inclusive; `[MAX, MAX, MIN, MIN]`
    /// until a node is found). Where [`Basin::level`] looks for the basin on map
    /// level 1.
    pub bounds: [i64; 4],
    /// (`inflow` and `evap_ppm` are set in one place, `level::compute_window`, from
    /// `water::SinkWater`: #569 can feed them from the climate there.)
    /// The water that flows into the basin's starting node (32 x 32 cells times
    /// the runoff, as `NodeWater::q`), 0 where the maps were made without water.
    pub inflow: i64,
    /// What open water at the basin's starting node loses to the air per 32 x 32
    /// cell, in millionths ([`evaporation_ppm`](super::water::evaporation_ppm)): 0
    /// where the maps were made without water.
    pub evap_ppm: i64,
}

/// The area of one node of map level 1 in 32 x 32 cells (the prototype's `CELLA[1]`).
pub const LEVEL_1_CELLS: i64 = 4096;

/// How far under the rim a basin's water stands at most, in 1/256 block (the
/// prototype's `rim - 2 * 256`): a basin that is full has its water two blocks
/// under its lowest pass, never over it.
pub const LEVEL_UNDER_RIM: i64 = 2 * 256;

impl Basin {
    /// A basin that has only been started: its rim and floor come after the climb.
    pub fn started(id: u64, base: i64) -> Self {
        Self {
            id,
            base,
            rim: i64::MAX,
            floor: 0,
            bounds: [i64::MAX, i64::MAX, i64::MIN, i64::MIN],
            inflow: 0,
            evap_ppm: 0,
        }
    }

    /// Take the node `(x, z)` (indices of map level 0) into the box.
    pub fn include(&mut self, x: i64, z: i64) {
        self.bounds = [
            self.bounds[0].min(x),
            self.bounds[1].min(z),
            self.bounds[2].max(x),
            self.bounds[3].max(z),
        ];
    }

    /// The box of map level 1's node indices to look at for [`Basin::level`]: the
    /// level-0 box in level-1 nodes (8 to a level-0 node) and one level-0 node more
    /// all round (the prototype's `bb * 8 - 8`, `(bb + 3) * 8` across). `None` for a
    /// basin with no node.
    pub fn level_1_box(&self) -> Option<([i64; 2], [i64; 2])> {
        (self.bounds[0] <= self.bounds[2]).then(|| {
            (
                [self.bounds[0] * 8 - 8, self.bounds[1] * 8 - 8],
                [self.bounds[2] * 8 + 15, self.bounds[3] * 8 + 15],
            )
        })
    }

    /// **The water level of the basin**, in 1/256 block above the sea, or `None`
    /// for a dry salt flat (the prototype's `blevel`, section 12.23).
    ///
    /// `heights` are the deepened heights ([`deepen`](Self::deepen)) of the nodes of
    /// map level 1 that drain into the basin. The lake is just large enough when its
    /// surface (`need` nodes of map level 1, the inflow over what a cell loses over
    /// the area of a node) evaporates what flows in; its level is the height of the
    /// `need`th lowest node, never over `rim - 2` blocks. Less than one node of lake,
    /// or no node at all, or a level that is not over the lowest node (the rim
    /// stands under it), is a dry basin. Integers all through (the prototype's
    /// float quotient, floored).
    pub fn level(&self, heights: &mut [i64]) -> Option<i64> {
        if self.evap_ppm <= 0 || self.inflow <= 0 || heights.is_empty() {
            return None;
        }
        let need =
            (self.inflow as i128 * 1_000_000) / (self.evap_ppm as i128 * LEVEL_1_CELLS as i128);
        if need < 1 {
            return None;
        }
        heights.sort_unstable();
        let at = (need.min(heights.len() as i128 - 1)) as usize;
        let level = heights[at].min(self.rim - LEVEL_UNDER_RIM);
        // A level at or under the lowest node covers no node: no water, a salt flat.
        (level > heights[0]).then_some(level)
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
