//! The salts of the random streams of the rock (`docs/ROCK_LAYERS.md` §1) and of the
//! cracks in it (`docs/CAVES.md` §4), and those the rest of the generator holds.
//!
//! Every random choice is the maps' [`hash`] of the seed plus a salt, and a place.
//! Two choices with one salt draw the same numbers at the same places, and nothing
//! shows it but a pattern in the land: so each salt is one named constant, no two
//! are equal, and what a new stream may take stands here.
//!
//! The older streams have theirs where they are used. `ELSEWHERE` lists them; a
//! stream added there belongs in the list, and a new one is better off as a
//! constant here.
//!
//! [`hash`]: super::map::hashing::hash

/// The order of a page's beds.
pub(super) const PAGE_ORDER: u64 = 660;
/// How each of the three shifts weighs on a boundary.
pub(super) const WEIGHTS: u64 = 661;
/// The deck the rock of the beds is dealt from, and that of the lenses.
pub(super) const BED_ROCK: u64 = 662;
pub(super) const LENS_ROCK: u64 = 663;
/// How many lenses a bed has, and where they lie and how thick they are.
pub(super) const LENS_COUNT: u64 = 664;
pub(super) const LENS_PLACE: u64 = 665;
/// The three steps of the folds.
pub(super) const FOLD_1: u64 = 670;
pub(super) const FOLD_2: u64 = 671;
pub(super) const FOLD_3: u64 = 672;
/// The noises that shift the boundaries against each other.
pub(super) const SHIFT: u64 = 680;
/// The slow rise and fall of whole regions.
pub(super) const ROLL: u64 = 690;
/// Where a cell's cluster of ore lies, whether it is there and how large, and its
/// rough edge.
pub(super) const ORE_PLACE: u64 = 730;
pub(super) const ORE_EDGE: u64 = 731;
/// Which floor a canyon has (`canyon/floor.rs`), and the noises that shape it: how
/// its river bends, its shore, its islands, where it is lush, the beds a dry one
/// had, and its fans of fallen rock.
pub(super) const FLOOR_KIND: u64 = 2_110;
pub(super) const FLOOR_BEND: u64 = 2_111;
pub(super) const FLOOR_SHORE: u64 = 2_112;
pub(super) const FLOOR_ISLE: u64 = 2_113;
pub(super) const FLOOR_GROWTH: u64 = 2_114;
pub(super) const FLOOR_SCREE: u64 = 2_116;
pub(super) const FLOOR_GRAVEL: u64 = 2_117;
pub(super) const FLOOR_PAN: u64 = 2_118;

/// The cracks (`cracks.rs`): where a node lies, and how the cracks along the grid's
/// first axis and those along its second bend.
pub(super) const CRACK_NODE: u64 = 740;
pub(super) const CRACK_BEND: [u64; 2] = [741, 742];
/// What a crack has become on a storey, and how wide and high: first axis, second.
pub(super) const CRACK_OPEN: [u64; 2] = [743, 744];
/// What stands where cracks meet, and how large the room there is.
pub(super) const CRACK_MEET: u64 = 745;
pub(super) const CRACK_ROOM: u64 = 746;
/// How high the floor lies where they meet.
pub(super) const CRACK_FLOOR: u64 = 747;
/// Where the land may have sunk into one, and how it lies there.
pub(super) const CRACK_SINK: u64 = 748;

/// The bend of a biome's border, three octaves of the temperature's and of the
/// wetness's (`biome.rs`).
pub(super) const BEND_T_SALT: u64 = 1140;
pub(super) const BEND_WET_SALT: u64 = 1150;

/// Where a cell's summit stands and how large it is, how its ridges bend (two), and
/// where the hills are steep (`map/summits.rs`).
pub(super) const SUMMIT: u64 = 750;
pub(super) const SUMMIT_FOOT: u64 = 751;
pub(super) const STEEP_HILLS: u64 = 752;
pub(super) const SUMMIT_BEND: u64 = 753;

/// The salts held by streams that keep theirs where they are used, whole ranges
/// where a salt counts on by map level, by octave or by edge.
#[cfg(test)]
const ELSEWHERE: [(std::ops::RangeInclusive<u64>, &str); 28] = [
    (1..=4, "the coast's bends, `map/land.rs`"),
    (10..=20, "the land's octaves, `map/land.rs`"),
    (31..=42, "the steepness, `map/steepness.rs`"),
    (51..=55, "the rain, `map/water.rs`"),
    (60..=67, "an inland sea's shore, `map/land.rs`"),
    (97..=97, "the ranges, `map/steepness.rs`"),
    (98..=98, "the inland seas, `map/land.rs`"),
    (300..=327, "an edge's cost, `map/edges.rs`"),
    (400..=415, "the lines' bends, `map/river_line.rs`"),
    (500..=503, "a node's place, `map/lattice.rs`"),
    (603..=606, "the rock's tilt, `map/rock.rs`"),
    (620..=621, "the canyons' stack, `map/rock.rs`"),
    (640..=647, "the faults, `map/rock.rs`"),
    (700..=727, "a river's bend at a node, `map/level.rs`"),
    (800..=803, "whether a node is a lake, `map/lakes.rs`"),
    (850..=853, "a lake's own number, `map/level.rs`"),
    (860..=861, "the diagonals and the basins, `map/level.rs`"),
    (900..=900, "ties in the climb, `map/climb.rs`"),
    (1101..=1102, "the warmth's warp, `climate.rs`"),
    (1110..=1112, "the warmth, `climate.rs`"),
    (1121..=1122, "the wetness's warp, `climate.rs`"),
    (1130..=1132, "the wetness, `climate.rs`"),
    (1140..=1142, "the bend of a biome's temperature, `biome.rs`"),
    (1150..=1152, "the bend of a biome's wetness, `biome.rs`"),
    (2101..=2101, "a canyon's kind, `canyon/mod.rs`"),
    (2102..=2102, "its size, `canyon/mod.rs`"),
    (2103..=2103, "its shape, `canyon/mod.rs`"),
    (
        2104..=2105,
        "whether a cell keeps its canyons, `canyon/mod.rs`",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// **No two random choices draw the same numbers**: not two of the rock's, its
    /// cracks' and the canyons' floors', and none of theirs with a stream elsewhere in
    /// the generator.
    #[test]
    fn no_two_salts_are_equal() {
        let own = [
            PAGE_ORDER, WEIGHTS, BED_ROCK, LENS_ROCK, LENS_COUNT, LENS_PLACE, FOLD_1, FOLD_2,
            FOLD_3, SHIFT, ROLL, ORE_PLACE, ORE_EDGE,
        ];
        let floors = [
            FLOOR_KIND,
            FLOOR_BEND,
            FLOOR_SHORE,
            FLOOR_ISLE,
            FLOOR_GROWTH,
            FLOOR_SCREE,
            FLOOR_GRAVEL,
            FLOOR_PAN,
        ];
        let [bend, open] = [CRACK_BEND, CRACK_OPEN];
        let cracks = [
            CRACK_NODE,
            bend[0],
            bend[1],
            open[0],
            open[1],
            CRACK_MEET,
            CRACK_ROOM,
            CRACK_FLOOR,
            CRACK_SINK,
        ];
        let mut all: Vec<_> = own.map(|salt| (salt..=salt, "the rock's")).to_vec();
        all.extend(cracks.map(|salt| (salt..=salt, "the cracks'")));
        let summits = [SUMMIT, SUMMIT_FOOT, STEEP_HILLS, SUMMIT_BEND];
        all.extend(floors.map(|salt| (salt..=salt, "the canyons' floors'")));
        all.extend(summits.map(|salt| (salt..=salt, "the summits'")));
        all.extend(ELSEWHERE);
        all.sort_by_key(|(salts, _)| *salts.start());
        for two in all.windows(2) {
            assert!(
                two[0].0.end() < two[1].0.start(),
                "{:?} and {:?}",
                two[0],
                two[1]
            );
        }
    }
}
