//! The ore, in clusters flat along the beds (`docs/ROCK_LAYERS.md` §1.4, §5).
//!
//! Each cell of [`CELL`] blocks has one place where a cluster may lie. It is of
//! the bed at that place and holds no block of another. Its size, and how many of
//! the places have one, go by the distance to the open.

use cubara_voxel::rock::ROCKS;
use cubara_voxel::Chunk;

use super::cell::Corners;
use super::open::{Open, FAR};
use super::{Bed, Layers};
use crate::worldgen::canyon::calm::Calms;
use crate::worldgen::map::hashing::hash3;
use crate::worldgen::salts::{ORE_EDGE, ORE_PLACE};

/// Blocks along a cell.
const CELL: i32 = 16;
/// A cluster's radius at the surface and [`FAR`] from the open, 1/256 block.
const RADIUS: [i64; 2] = [330, 1000];
/// The farthest a block of a cluster lies from its middle, blocks, along an axis:
/// 1,000 times 1.25 and the rough edge ([`Cluster::holds`]) make 5.2 at most.
pub(super) const REACH: i32 = 5;
/// Of 256 places, how many have a cluster [`FEWEST_AT`] blocks from the open and
/// farther. At the surface all of them have.
const FEWEST: i64 = 160;
const FEWEST_AT: i64 = 256;

/// Of 256 places at `distance` blocks from the open, how many have a cluster.
pub(super) fn kept(distance: i64) -> i64 {
    256 - (256 - FEWEST) * distance.min(FEWEST_AT) / FEWEST_AT
}

/// The mean radius of a cluster of common ore at `distance` blocks from the open, 1/256 block:
/// it grows fastest at the surface and is level at [`FAR`], without a corner.
pub(super) fn radius(distance: i64) -> i64 {
    let d = distance.min(FAR);
    let [least, most] = RADIUS;
    least + (most - least) * d * (2 * FAR - d) / (FAR * FAR)
}

/// A cluster of ore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cluster {
    pub(super) middle: [i32; 3],
    /// Its bed, and its middle's height in the stack, 1/256 block.
    pub(super) bed: Bed,
    height: i64,
    /// Its radius, 1/256 block.
    pub(super) radius: i64,
}

impl Cluster {
    /// The cluster at a cell's [`place`], if there is one: none in rock without
    /// ore, none above the ground, and only so many of the others.
    pub(super) fn at<G: Fn(i32, i32) -> i32>(
        corners: &mut Corners,
        open: &mut Open<G>,
        (middle, h): ([i32; 3], u64),
    ) -> Option<Self> {
        let (bed, height) = corners.bed_at(middle);
        let rock = &ROCKS[usize::from(bed.rock)];
        rock.ore?;
        let [x, y, z] = middle;
        let ground = open.ground(x, z);
        if y >= ground {
            return None;
        }
        let distance = open.distance(middle, ground);
        if (h & 255) as i64 >= kept(distance) {
            return None;
        }
        // As the ore has it, and from 0.75 to 1.25 times that.
        let mean = (radius(distance) * rock.size) >> 8;
        let size = 192 + (h >> 44 & 127) as i64;
        Some(Self {
            middle,
            bed,
            height,
            radius: mean * size / 256,
        })
    }

    /// Whether a block of `bed`, whose middle lies at `height` in the stack, is of
    /// this cluster: in its bed, and near enough. The difference in the stack
    /// counts as a fourth direction, which makes the cluster flat along the bed
    /// whichever way that runs. The edge is rough: each block counts its distance
    /// 0.94 to 1.06 times.
    #[inline]
    pub(super) fn holds(&self, seed: u64, block: [i32; 3], bed: Bed, height: i64) -> bool {
        if !bed.is_same_bed(self.bed) {
            return false;
        }
        let away: [i64; 3] = from_middle(self.middle, block);
        let far = away.iter().map(|d| d * d).sum::<i64>() * 256 * 256;
        let within = self.radius * self.radius;
        // Too far whatever its own edge says: most of the blocks asked.
        if far / 256 * 224 > within {
            return false;
        }
        let [x, y, z] = block.map(i64::from);
        let rough = 224 + (hash3(seed.wrapping_add(ORE_EDGE), x, y, z) & 63) as i64;
        let deeper = height - self.height;
        (far + deeper * deeper) / 256 * rough <= within
    }

    /// The part of this cluster's box that lies in the blocks `lo` to `hi`, if any
    /// does.
    pub(super) fn part(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<([i32; 3], [i32; 3])> {
        // The edge's roughness adds less than a block.
        let reach = (self.radius / 256) as i32 + 1;
        let from: [i32; 3] = std::array::from_fn(|a| (self.middle[a] - reach).max(lo[a]));
        let to: [i32; 3] = std::array::from_fn(|a| (self.middle[a] + reach).min(hi[a]));
        (0..3).all(|a| from[a] <= to[a]).then_some((from, to))
    }
}

fn from_middle(middle: [i32; 3], block: [i32; 3]) -> [i64; 3] {
    std::array::from_fn(|a| i64::from(block[a]) - i64::from(middle[a]))
}

/// The place in `cell` where its cluster lies, and the hash that says the rest of
/// it.
pub(super) fn place(seed: u64, cell: [i32; 3]) -> ([i32; 3], u64) {
    let [x, y, z] = cell.map(i64::from);
    let h = hash3(seed.wrapping_add(ORE_PLACE), x, y, z);
    let in_cell = [8, 20, 32].map(|bit| (h >> bit & 15) as i32);
    (std::array::from_fn(|a| cell[a] * CELL + in_cell[a]), h)
}

/// The clusters that can hold a block of `lo` to `hi`, handed to `put` one by one.
/// `corners` are those of these blocks and [`REACH`] round them.
fn near<G: Fn(i32, i32) -> i32>(
    corners: &mut Corners,
    open: &mut Open<G>,
    lo: [i32; 3],
    hi: [i32; 3],
    mut put: impl FnMut(&mut Corners, Cluster),
) {
    let (from, to) = (lo.map(|v| v - REACH), hi.map(|v| v + REACH));
    let cells = |a: usize| from[a].div_euclid(CELL)..=to[a].div_euclid(CELL);
    for k in cells(2) {
        for j in cells(1) {
            for i in cells(0) {
                let place = place(corners.seed(), [i, j, k]);
                if (0..3).any(|a| place.0[a] < from[a] || place.0[a] > to[a]) {
                    continue;
                }
                if let Some(cluster) = Cluster::at(corners, open, place) {
                    put(corners, cluster);
                }
            }
        }
    }
}

impl Layers {
    /// The bed that holds the block, near the canyons `calms`, and whether the block
    /// is of a cluster of that rock's ore.
    pub fn block_at<G: Fn(i32, i32) -> i32>(
        &self,
        calms: Calms,
        block: [i32; 3],
        open: &mut Open<G>,
    ) -> (Bed, bool) {
        let (lo, hi) = (block.map(|v| v - REACH), block.map(|v| v + REACH));
        let mut corners = Corners::over(self, calms, lo, hi);
        let (bed, height) = corners.bed_at(block);
        let mut ore = false;
        if ROCKS[usize::from(bed.rock)].ore.is_some() {
            near(&mut corners, open, block, block, |_, cluster| {
                ore |= cluster.holds(self.seed, block, bed, height);
            });
        }
        (bed, ore)
    }

    /// The bed of every block of the chunk whose lowest block is `origin`, as
    /// [`fill`](Self::fill) gives it far from every canyon, and whether the block is
    /// ore: what [`block_at`](Self::block_at) says of each.
    ///
    /// # Panics
    ///
    /// If `origin` is not on the lattice of 8 blocks, as every chunk's is.
    pub fn fill_with_ore<G: Fn(i32, i32) -> i32>(
        &self,
        calms: Calms,
        origin: [i32; 3],
        open: &mut Open<G>,
        beds: &mut [Bed; Chunk::VOLUME],
        ore: &mut [bool; Chunk::VOLUME],
    ) {
        let highest = origin.map(|v| v + Chunk::SIZE as i32 - 1);
        let (lo, hi) = (origin.map(|v| v - REACH), highest.map(|v| v + REACH));
        let mut corners = Corners::over(self, calms, lo, hi);
        corners.fill_chunk(origin, beds);
        ore.fill(false);
        near(&mut corners, open, origin, highest, |corners, cluster| {
            let Some((from, to)) = cluster.part(origin, highest) else {
                return;
            };
            corners.heights(from, to, |block, height| {
                let [x, y, z] = std::array::from_fn(|a| (block[a] - origin[a]) as usize);
                let at = x + Chunk::SIZE * (y + Chunk::SIZE * z);
                ore[at] |= cluster.holds(self.seed, block, beds[at], height);
            });
        });
    }
}
