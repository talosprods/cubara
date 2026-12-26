//! The maps the land is grown from (`docs/PHASE3_ARCHITECTURE.md` §12, issue
//! #350, part 1).
//!
//! > The height of a place is the cheapest climb from the sea to it, where a step
//! > costs its length times how steep the land may be there.
//!
//! Four map levels, each made from the one above it (§12.3):
//!
//! | Level | Holds | Node spacing | Region (64 x 64 nodes) | Margin needed / used |
//! |---|---|---|---|---|
//! | 0 | coasts, ranges, trunk rivers | 16,384 blocks | 1,049 km | 24 / 32 nodes |
//! | 1 | main valleys, large lakes, closed basins | 2,048 | 131 km | 20 / 24 |
//! | 2 | side valleys, ridges | 256 | 16 km | 16 / 16 |
//! | 3 | streams, slopes | 32 | 2 km | 16 / 24 (rings: 20 needed) |
//!
//! (Always "map level", never "level" alone: the far patch levels and the voxel
//! levels of §9 are different things.)
//!
//! **What is here, and what is not.** This is the part that makes the maps and
//! nothing else, as pure functions of `(seed, map level, region x, region z)`:
//!
//! - [`land`]: the field that says sea or land, with inland seas as a function of
//!   their own cell;
//! - [`lattice`] and [`node`]: the jittered grid and the record of a node;
//! - [`steepness`]: the one function the climb asks, here the plain land;
//! - [`climb`]: the shortest-path search, an integer key, twice per level;
//! - [`basin`]: closed basins and the order-keeping deepening;
//! - [`maps`]: the value the game holds (part 2);
//! - [`region`]: a region of 64 x 64 nodes and the builder that makes it from its
//!   parent regions.
//!
//! No cache, no workers, no column function, no water amounts, no lakes: those
//! are later parts. Lakes would be a stretch that costs nothing to climb
//! ([`edges`], [`river_line`]); ranges and plateaus change only the function in
//! [`steepness`].
//!
//! **Floats.** Only `+ - * /`, `sqrt` and `floor` (and exact min and max); no
//! trigonometry, no `exp`, no `pow`. The search key is an integer. Nothing here
//! iterates a `HashMap`. So a region is the same on every platform, and a hash of
//! one is pinned in the tests.
//!
//! Called by nothing in the game yet: no `WORLDGEN_VERSION` change, no cost in a
//! frame.

pub mod basin;
pub mod cache;
pub mod check;
pub mod climb;
pub mod edges;
pub mod fits;
pub mod gradient;
pub mod ground;
pub mod hashing;
pub mod lakes;
pub mod land;
pub mod lattice;
pub mod level;
pub mod maps;
pub mod node;
pub mod provisional;
pub mod region;
pub mod river_line;
pub mod rivers;
pub mod rock;
pub mod seeds;
pub mod steepness;
pub mod summits;
pub mod tilts;
pub mod water;

#[cfg(test)]
mod maps_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_basins;
#[cfg(test)]
mod tests_flanks;
#[cfg(test)]
mod tests_islands;
#[cfg(test)]
mod tests_lakes;
#[cfg(test)]
mod tests_land;
#[cfg(test)]
mod tests_ranges;
#[cfg(test)]
mod tests_rock;
#[cfg(test)]
mod tests_summits;
#[cfg(test)]
mod tests_water;

pub use basin::Basin;
pub use land::{LandField, LandRules};
pub use node::{flag, wet_state, MapNode, NodeGrid, NodeWater};
pub use region::{Region, RegionBuilder};
pub use steepness::{PlainSteepness, RangeSteepness, Steepness};

/// How many map levels there are.
pub const LEVELS: usize = 4;
/// Nodes along one side of a region.
pub const REGION_NODES: usize = 64;
/// Node spacing per map level, in blocks.
pub const SPACING: [f64; LEVELS] = [16384.0, 2048.0, 256.0, 32.0];
/// The area one node stands for, per map level, in cells of 32 x 32 blocks.
pub const CELL_AREA: [i64; LEVELS] = [262_144, 4_096, 64, 1];
/// The margin of nodes a window carries around its region, per map level: the
/// used one. The *needed* ones (24, 20, 16, 16) are the margins from which the
/// prototype saw no difference between two windows; the used ones leave room.
pub const MARGIN: [usize; LEVELS] = [32, 24, 20, 28];
/// The random part of an edge's cost, per map level: how far the cost of an edge
/// may differ from length x steepness, as a fraction. Equal land would otherwise
/// give straight, equal rivers.
pub const RANDOM_COST: [f64; LEVELS] = [0.35, 0.35, 0.30, 0.20];
/// The lowest the area factor of the steepness may fall, per map level: a great
/// river keeps at least this fraction of the steepness of a brook.
pub const LOWEST_FACTOR: [f64; LEVELS] = [0.12, 0.55, 0.65, 0.75];
/// How many nodes of one map level fit across one node of the level above.
pub const REFINE: i64 = 8;

/// A square of nodes of one map level, in node indices: what one computation
/// makes. A region is the middle of a window with its margin cut away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub level: usize,
    /// Node index of the first column and row.
    pub x0: i64,
    pub z0: i64,
    /// Nodes along a side.
    pub n: usize,
}

impl Window {
    /// The window of region `(rx, rz)` of `level` with `margin` nodes around it.
    pub fn of_region(level: usize, rx: i64, rz: i64, margin: usize) -> Self {
        let r = REGION_NODES as i64;
        Self {
            level,
            x0: rx * r - margin as i64,
            z0: rz * r - margin as i64,
            n: REGION_NODES + 2 * margin,
        }
    }

    /// The rectangle of blocks the window's nodes lie in, a spacing of slack on
    /// every side for their jitter.
    pub fn blocks(&self) -> ([i32; 2], [i32; 2]) {
        let sp = SPACING[self.level];
        let lo = |v: i64| ((v as f64 - 1.0) * sp) as i32;
        let hi = |v: i64| ((v as f64 + self.n as f64 + 1.0) * sp) as i32;
        ([lo(self.x0), lo(self.z0)], [hi(self.x0), hi(self.z0)])
    }

    /// The nodes of the level above this window needs: a rectangle `(x0, z0, w,
    /// h)` in node indices of `level - 1`, with three nodes to spare on every
    /// side, so every river that can cross the window is drawn whole.
    pub fn parent_rect(&self) -> (i64, i64, usize, usize) {
        let qx = self.x0.div_euclid(REFINE) - 3;
        let qz = self.z0.div_euclid(REFINE) - 3;
        let qw = ((self.x0 + self.n as i64).div_euclid(REFINE) + 4 - qx) as usize;
        let qh = ((self.z0 + self.n as i64).div_euclid(REFINE) + 4 - qz) as usize;
        (qx, qz, qw, qh)
    }
}
