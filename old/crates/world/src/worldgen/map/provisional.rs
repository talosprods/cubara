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

/// The disc of land the rule asks around an inland sea's centre, in steps of
/// 16.4 km (a circle of this many steps must lie on land): 6 steps is about
/// 100 km. The sea itself reaches about 60 km at most, so at least some 40 km of
/// land stays between it and any coast.
///
/// What it gives (seeds 1000 to 6000, 48 x 48 cells of 196 km): 57 to 79 inland
/// seas in 2,304 cells, about one per 1,100 km of world. The prototype's 11
/// steps (about 180 km) gave none: the rule never fired, so there would have
/// been no inland seas at all; 8 steps gave 7 to 12 and 4 steps about 300.
///
/// PROVISIONAL: owner question in #350 (how often inland seas come).
pub const INLAND_DISC_STEPS: i64 = 6;

/// How far a boat sails in the three minutes within which the owner wants land
/// in sight (`docs/LAND.md` §4.1): 180 s at 8 blocks a second, the classic
/// game's boat.
///
/// PROVISIONAL: filled in by us (#569); boats do not exist yet.
pub const BOAT_BLOCKS: f64 = 1440.0;

/// How high land must stand over the water for every block of distance beyond
/// [`BOAT_BLOCKS`] to count as in sight: 6 blocks in 1,000 (`docs/LAND.md` §4.1).
///
/// PROVISIONAL: filled in by us (#569).
pub const SIGHT_SLOPE: f64 = 0.006;

/// [`SEA_BIAS`] of the land as the owner decided it (#569): 25 to 30% of the
/// world is open sea, and this is the constant for 27.5%, the middle, with the
/// arms in. Found once by bisection over 8 seeds of 2,048 km and written down;
/// `a_world_of_continents_and_seas` holds it (`docs/LAND.md` §3.2).
///
/// PROVISIONAL: filled in by us (#569): 27.5% within his 25 to 30.
pub const SEA_BIAS_DECIDED: f64 = 0.316;

/// How deep an arm of the sea cuts into the land field at its core. The field
/// rises by about 1 in 130 km inland, so 0.9 lets an arm reach about 100 km
/// into a continent and no further (`docs/LAND.md` §3.1).
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_DEPTH: f64 = 0.9;
/// The wavelength of the noise whose zero line an arm follows, km: how long an
/// arm's bends are.
///
/// PROVISIONAL: filled in by us (#569); 160 gives more and shorter arms.
pub const ARM_KM: f64 = 220.0;
/// An arm's half width in the noise's units, before [`ARM_FLOOR`] and the
/// noise that makes it a strait in one place and a basin in another.
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_WIDTH: f64 = 0.24;
/// The narrowest an arm gets, as a share of [`ARM_WIDTH`]: raised until
/// `no_river_crosses_an_arm` counts none (`docs/LAND.md` §3.3: no arm narrower
/// than 2 km).
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_FLOOR: f64 = 0.25;
/// How fast the field rises from an arm's shore, per unit of the arm's noise:
/// chosen so that an arm's shore is as gentle as an open coast's, where the
/// field rises by 1 in 130 km. The noise changes by about `ARM_SLOPE` over its
/// wavelength where it crosses zero, so this is `ARM_KM / (ARM_SLOPE * 130)`.
///
/// PROVISIONAL: filled in by us (#569); smaller is a gentler shore.
pub const ARM_SHORE: f64 = 0.55;
/// How much of the world has arms: the offset of the mask that leaves the rest
/// to the open sea and the closed coast. 0.55 is two thirds of the world, 0.4
/// about half.
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_SHARE: f64 = 0.4;
/// Over how many km an arm's width changes, and how much wider than
/// [`ARM_FLOOR`] it gets at its widest, as a share of [`ARM_WIDTH`].
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_WIDTH_KM: f64 = 60.0;
pub const ARM_SPREAD: f64 = 3.0;
/// Over how many km an arm's shore changes from a wide flat strip to land that
/// stands up at once.
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_STRIP_KM: f64 = 45.0;

/// How ragged an arm's shore is: the share of the base field's fine octaves
/// (32 km and under) that moves it. 1 is as ragged as an open coast, 0 the
/// smooth curve of the arm's own noise.
///
/// PROVISIONAL: filled in by us (#569).
pub const ARM_ROUGH: f64 = 1.2;

/// [`INLAND_DISC_STEPS`] of the land as the owner decided it: with more land
/// the rule fires more often, and the disc is raised until inland seas are as
/// rare as they were, 50 to 80 in 2,304 cells (`docs/LAND.md` §3.2).
///
/// PROVISIONAL: filled in by us (#569).
pub const INLAND_DISC_STEPS_DECIDED: i64 = 7;

/// The side of the cell that holds one island candidate, in blocks: from any
/// place at open sea an island's middle is at most 6 km away, and an island of
/// 40 blocks shows from 8 km by the rule of sight (`docs/LAND.md` §4.2).
///
/// PROVISIONAL: filled in by us (#569); 4,096 is never lost at sea, 16,384
/// fewer and larger islands.
pub const ISLAND_CELL: f64 = 8192.0;
/// The least and the most an island's radius is, in blocks, before its outline
/// is wobbled by [`ISLAND_WOBBLE`]; small ones are the most common. The design
/// names 200 to 700; the most is 600 here so that an island with its wobble
/// stays inside the 24 nodes a window of map level 3 needs round a region.
///
/// PROVISIONAL: filled in by us (#569).
pub const ISLAND_RADIUS: (f64, f64) = (380.0, 520.0);
/// How far an island's outline moves in and out, as a share of its radius.
pub const ISLAND_WOBBLE: f64 = 0.45;
/// How much open water an island has all round it, in blocks: no shore, and
/// so no river's mouth, lies nearer to its edge.
///
/// PROVISIONAL: filled in by us (#569).
pub const ISLAND_CLEAR: f64 = 2400.0;
/// The land field in the middle of an island.
pub const ISLAND_PEAK: f64 = 0.25;
/// The least the steepness of map levels 2 and 3 is on an island, so that one
/// of 200 blocks stands about 40 high and shows from 8 km; without it a plain
/// island of 300 blocks would be 10 high and show from 1.5 km.
///
/// PROVISIONAL: filled in by us (#569).
pub const ISLAND_STEEP: [f64; 4] = [0.0, 0.0, 0.12, 0.55];
/// The same for an island of a group, which may be some km wide.
pub const GROUP_STEEP: [f64; 4] = [0.0, 0.0, 0.10, 0.16];
/// The share of the inland seas' candidates the decided land keeps: with fewer
/// arms than land, more discs are whole land, and without this there are 71 to
/// 104 inland seas where the land the game has holds 57 to 79.
///
/// PROVISIONAL: filled in by us (#569).
pub const INLAND_KEEP_DECIDED: f64 = 0.68;
/// A lake wider than this radius, in blocks, may have an island.
///
/// PROVISIONAL: filled in by us (#569).
pub const LAKE_ISLAND_RADIUS: f64 = 600.0;
/// The least an island stands over the water in its middle, as a share of its
/// radius: what `an_island_shows` proves and the rule of sight is asked with.
/// The design asks a tenth; the lowest of 48 measured stands at 0.163.
pub const ISLAND_SHOWS: f64 = 0.29;
/// The width of the waters with groups of islands and of the empty water
/// between them, in km.
///
/// PROVISIONAL: filled in by us (#569).
pub const GROUP_KM: f64 = 90.0;
/// How high a group's noise must stand for an island: lower is more islands.
///
/// PROVISIONAL: filled in by us (#569).
pub const GROUP_LEVEL: f64 = 0.62;
/// **The shelf off an island's beach** (#614, `docs/LAND.md` §8.1): how many
/// blocks the sea floor falls for each block out, whatever the sea's depth.
/// A coast of the mainland falls as much in the middle of all its beaches.
///
/// PROVISIONAL: filled in by us (#614).
pub const SHELF_FALL: f64 = 0.07;
/// How many blocks that shelf runs out before the floor eases down.
///
/// PROVISIONAL: filled in by us (#614).
pub const SHELF_WIDE: f64 = 64.0;
/// How many blocks off the beach the floor is the sea's own.
///
/// PROVISIONAL: filled in by us (#614).
pub const SHELF_END: f64 = 300.0;
