//! The values that are the owner's to choose, in one place.
//!
//! Each is a constant so that nothing else in the maps has to change when he
//! answers (`docs/PHASE3_ARCHITECTURE.md` §12.10, issue #350 decision 1). Until
//! then each stands for the prototype's measured value, and the phase report
//! lists it as open.

/// How much of the world is sea: the offset the land field starts from.
///
/// A larger value is more land. The prototype found it by sampling 40,000
/// points of the world for a 45% sea share, which cannot stay in an endless
/// world; on six seeds that search gave 0.047, 0.046, 0.041, 0.045, 0.046 and
/// 0.039, so one constant stands in for it. The share it gives is measured in
/// the tests of the module and printed by the `map_regions` example.
///
/// PROVISIONAL: owner question in #350 (proposed: 45% sea; 35% and 60% are the
/// other readings).
pub const SEA_BIAS: f64 = 0.045;

/// How often a node of the coarsest map that lies inland on gentle land starts
/// a closed basin, as the fraction of such nodes.
///
/// The prototype made this depend on the aridity of the place (0.004 + 0.07 x
/// aridity). The height never reads the climate (§12.4), so here it is one
/// number: the prototype's value at an aridity of one half. How many basins the
/// world has is a look of the world, and so the owner's.
///
/// PROVISIONAL: owner question in #350 (how dense closed basins are).
pub const BASIN_CHANCE: f64 = 0.039;

/// Where the world starts relative to the coast is chosen by the seed mix of
/// the third part of #350, not here; it is listed so the open question has one
/// home in the code.
///
/// PROVISIONAL: owner question in #350 (proposed: coast within 16 km of the
/// start, on every seed a test or golden uses).
pub const COAST_DISTANCE_OF_START_BLOCKS: i32 = 16_000;
