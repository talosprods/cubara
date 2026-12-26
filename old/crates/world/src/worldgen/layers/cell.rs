//! Which bed holds a block, exactly (`docs/ROCK_LAYERS.md` §1.3).
//!
//! The winding is worked out at the corners of a lattice of [`CELL`] blocks.
//! How far a block lies above a boundary is the mix of that at the eight corners
//! of its cell, **kept as an integer times 512 and never rounded**, so a whole
//! chunk and a block alone cannot come to two answers.
//!
//! **A calm cell**, all of whose corners say that nothing winds, is not mixed: at a
//! canyon the rock is the walls' own, tilted by each column's tilt.
//!
//! > Go down from the highest boundary. The block belongs to the first boundary
//! > that lies at or below it, and that has at least 3 blocks of room up to the
//! > lowest of the boundaries above it.

use cubara_voxel::Chunk;

use super::beds::{Boundary, REACH};
use super::winding::Corner;
use super::{Bed, Layers};
use crate::worldgen::canyon::calm::{Calms, Wind};
use crate::worldgen::rock_height;

/// Blocks between two corners of the lattice.
pub(super) const CELL: i32 = 8;
/// What the mix of eight corners is a multiple of.
const PARTS: i32 = CELL * CELL * CELL;
/// A bed with less room than this at a place is not there, 1/256 block. The room
/// is measured across the stack; in steep rock a bed is thinner than that along
/// every axis, and a bed near one block thick shows as loose blocks.
const THIN: i32 = 3 * 256;
/// A column's tilt that nobody has asked.
const UNKNOWN: i64 = i64::MIN;

/// What the rule remembers on its way down at one place. `ONE` is how many parts
/// of 1/256 block the heights it is given count: 1 at a corner, [`PARTS`] inside
/// a cell.
#[derive(Clone, Copy)]
struct Above<const ONE: i32> {
    /// The lowest boundary above the place, as the (negative) height of the
    /// place over it.
    lowest: i32,
}

impl<const ONE: i32> Above<ONE> {
    /// Before the first boundary: nothing above. Far enough from the end of an
    /// `i32` to take a height from it. (The heights in a cell are far smaller:
    /// even rock that wound 100 blocks a block would reach a third of it.)
    const NOTHING: Self = Self {
        lowest: i32::MIN / 2,
    };

    /// Whether the place, `over` above the next boundary down, lies in its bed.
    #[inline(always)]
    fn is_in(&mut self, over: i32) -> bool {
        if over < 0 {
            self.lowest = self.lowest.max(over);
            return false;
        }
        over - self.lowest >= THIN * ONE
    }
}

#[cfg(test)]
thread_local! {
    /// How many corners this thread made.
    pub(super) static MADE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How far each corner of a cell lies above a boundary, 1/256 block. The corners
/// are in the order x, then y, then z.
type Over = [i32; 8];

/// The corners of the cells a job reads, each made once.
pub(crate) struct Corners<'a> {
    layers: &'a Layers,
    calms: Calms<'a>,
    /// The first cell and how many corners there are, by axis.
    first: [i32; 3],
    n: [usize; 3],
    kept: Vec<Option<Corner>>,
    /// The boundaries a cell can lie on, the highest first: kept here to be
    /// filled again for each cell.
    near: Vec<(Bed, Over)>,
    /// The canyon's tilt at each column of the cells, x first, [`UNKNOWN`] where
    /// nobody has asked yet; empty where no cell is calm.
    tilts: Vec<i64>,
    /// How many cells were one bed whole, and how many boundaries the rows of the
    /// others had to go by.
    #[cfg(test)]
    pub(super) whole: usize,
    #[cfg(test)]
    pub(super) looked_at: usize,
}

impl<'a> Corners<'a> {
    /// For the blocks `lo` to `hi`, both included, far from every canyon.
    pub(super) fn new(layers: &'a Layers, lo: [i32; 3], hi: [i32; 3]) -> Self {
        Self::over(layers, Calms::default(), lo, hi)
    }

    /// For the blocks `lo` to `hi`, both included, near the canyons `calms`.
    pub(crate) fn over(layers: &'a Layers, calms: Calms<'a>, lo: [i32; 3], hi: [i32; 3]) -> Self {
        let first = lo.map(|v| v.div_euclid(CELL));
        let n = std::array::from_fn(|a| (hi[a].div_euclid(CELL) - first[a]) as usize + 2);
        Self {
            layers,
            calms,
            first,
            n,
            kept: vec![None; n[0] * n[1] * n[2]],
            near: Vec::new(),
            tilts: Vec::new(),
            #[cfg(test)]
            whole: 0,
            #[cfg(test)]
            looked_at: 0,
        }
    }

    /// Whether `block` is one of those it is for.
    pub(crate) fn has(&self, block: [i32; 3]) -> bool {
        (0..3).all(|a| {
            let cell = block[a].div_euclid(CELL) - self.first[a];
            (0..self.n[a] as i32 - 1).contains(&cell)
        })
    }

    pub(super) fn seed(&self) -> u64 {
        self.layers.seed
    }

    /// The corner at the low end of `cell`.
    fn corner(&mut self, cell: [i32; 3]) -> Corner {
        let [x, y, z] = std::array::from_fn(|a| (cell[a] - self.first[a]) as usize);
        let kept = &mut self.kept[x + self.n[0] * (y + self.n[1] * z)];
        *kept.get_or_insert_with(|| {
            #[cfg(test)]
            {
                MADE.with(|made| made.set(made.get() + 1));
            }
            let wind = if self.calms.is_free() {
                Wind::FREE
            } else {
                self.calms.wind(cell.map(|v| v * CELL))
            };
            let place = cell.map(|v| i64::from(v) * i64::from(CELL));
            Corner::at(self.layers.seed, place, wind)
        })
    }

    /// The eight corners of `cell`, and the height in the stack of the block at
    /// each, 1/256 block.
    fn corners_of(&mut self, cell: [i32; 3]) -> ([Corner; 8], [i64; 8]) {
        let step = |q: usize| [q & 1, q >> 1 & 1, q >> 2].map(|v| v as i32);
        let corners = std::array::from_fn(|q| {
            let step = step(q);
            self.corner(std::array::from_fn(|a| cell[a] + step[a]))
        });
        let heights = std::array::from_fn(|q| {
            rock_height((cell[1] + step(q)[1]) * CELL) - i64::from(corners[q].drop)
        });
        (corners, heights)
    }

    /// The bed of every block of the chunk whose lowest block is `origin`, in a
    /// chunk's order (x, then y, then z).
    pub(super) fn fill_chunk(&mut self, origin: [i32; 3], beds: &mut [Bed; Chunk::VOLUME]) {
        assert_eq!(origin.map(|v| v.rem_euclid(CELL)), [0; 3], "whole cells");
        let first = origin.map(|v| v / CELL);
        let (side, cells) = (CELL as usize, Chunk::SIZE / CELL as usize);
        for k in 0..cells * cells * cells {
            let step = [k % cells, k / cells % cells, k / (cells * cells)];
            let cell = std::array::from_fn(|a| first[a] + step[a] as i32);
            let at = |x, y, z| x + Chunk::SIZE * (y + Chunk::SIZE * z);
            let low = at(step[0] * side, step[1] * side, step[2] * side);
            self.fill(cell, |x, y, z, bed| beds[low + at(x, y, z)] = bed);
        }
    }

    /// The bed of every block of `cell`, handed to `put` with the block's place in
    /// the cell.
    fn fill(&mut self, cell: [i32; 3], mut put: impl FnMut(usize, usize, usize, Bed)) {
        let (corners, heights) = self.corners_of(cell);
        if is_calm(&corners) {
            self.fill_calm(cell, put);
            return;
        }
        if let Some(bed) = self.one_bed(&corners, &heights) {
            #[cfg(test)]
            {
                self.whole += 1;
            }
            put_whole(bed, put);
            return;
        }
        for row in 0..(CELL * CELL) as usize {
            let (y, z) = (row as i32 % CELL, row as i32 / CELL);
            let mut above = [Above::<PARTS>::NOTHING; CELL as usize];
            let mut found = [None; CELL as usize];
            for (bed, over) in &self.near {
                #[cfg(test)]
                {
                    self.looked_at += 1;
                }
                // Along a row the height over a boundary changes by a fixed step.
                let end = |x: usize| {
                    (over[x] * (CELL - y) + over[x + 2] * y) * (CELL - z)
                        + (over[x + 4] * (CELL - y) + over[x + 6] * y) * z
                };
                let (from, to) = (end(0), end(1));
                let mut open = false;
                for x in 0..CELL as usize {
                    if found[x].is_none() {
                        let over = from * CELL + (to - from) * x as i32;
                        found[x] = above[x].is_in(over).then_some(*bed);
                        open |= found[x].is_none();
                    }
                }
                if !open {
                    break;
                }
            }
            for (x, bed) in found.into_iter().enumerate() {
                let bed = bed.expect("the list of near boundaries ends under every block");
                put(x, y as usize, z as usize, bed);
            }
        }
    }

    /// The tilt of a canyon's rock at a column of the cells, worked out once.
    fn tilt(&mut self, x: i32, z: i32) -> i64 {
        let across = (self.n[0] - 1) * CELL as usize;
        if self.tilts.is_empty() {
            self.tilts = vec![UNKNOWN; across * (self.n[2] - 1) * CELL as usize];
        }
        let at = [(x, 0), (z, 2)].map(|(v, a)| (v - self.first[a] * CELL) as usize);
        let kept = &mut self.tilts[at[0] + across * at[1]];
        if *kept == UNKNOWN {
            *kept = self.calms.tilt(x, z);
        }
        *kept
    }

    /// [`fill`](Self::fill) of a calm cell: every boundary lies at its own place,
    /// and each column at its own tilt.
    fn fill_calm(&mut self, cell: [i32; 3], mut put: impl FnMut(usize, usize, usize, Bed)) {
        let low = cell.map(|v| v * CELL);
        let mut heights = [0; (CELL * CELL) as usize];
        for (k, height) in heights.iter_mut().enumerate() {
            let [x, z] = [k as i32 % CELL, k as i32 / CELL];
            *height = rock_height(low[1]) - self.tilt(low[0] + x, low[2] + z);
        }
        let lowest = *heights.iter().min().expect("columns");
        let highest = heights.iter().max().expect("columns") + i64::from(CELL - 1) * 256;
        // From the highest boundary that has a say in the cell, down to the first
        // that lies under it with room to spare.
        let mut near: Vec<(Bed, i64)> = Vec::new();
        for boundary in self.layers.near(highest) {
            if boundary.at > highest + i64::from(THIN) {
                continue;
            }
            near.push((boundary.bed, boundary.at));
            if boundary.at + i64::from(THIN) <= lowest {
                break;
            }
        }
        let bed_at = |height: i64| {
            let mut above = Above::<1>::NOTHING;
            let found = near
                .iter()
                .position(|(_, at)| above.is_in((height - at) as i32));
            found.expect("the last boundary lies under every block")
        };
        let bed = bed_at(lowest);
        if bed == bed_at(highest) {
            put_whole(near[bed].0, put);
            return;
        }
        for (k, height) in heights.into_iter().enumerate() {
            let [x, z] = [k % CELL as usize, k / CELL as usize];
            for y in 0..CELL as usize {
                put(x, y, z, near[bed_at(height + 256 * y as i64)].0);
            }
        }
    }

    /// The bed the whole cell lies in, if its corners show that it lies in one.
    /// If not, `near` holds every boundary its blocks need, and few others.
    fn one_bed(&mut self, corners: &[Corner; 8], heights: &[i64; 8]) -> Option<Bed> {
        self.near.clear();
        let lowest = *heights.iter().min().expect("eight");
        let highest = *heights.iter().max().expect("eight");
        let mut above = [Above::<1>::NOTHING; 8];
        // Whether every boundary so far lies above the whole cell.
        let mut clear = true;
        for boundary in self.layers.near(highest) {
            let over: Over = std::array::from_fn(|q| over(&boundary, &corners[q], heights[q]));
            if clear {
                let in_bed: [bool; 8] = std::array::from_fn(|q| above[q].is_in(over[q]));
                // The mix of eight corners cannot be less than the least of
                // them: what holds at each holds in between.
                if in_bed == [true; 8] {
                    return Some(boundary.bed);
                }
                clear = over.iter().all(|&v| v < 0);
            }
            // More than `THIN` above the whole cell, it holds none of it and takes
            // no room from the beds under it.
            if over.iter().any(|&v| v > -THIN) {
                self.near.push((boundary.bed, over));
            }
            if is_last(&boundary, lowest) {
                break;
            }
        }
        None
    }

    /// The height in the stack of each block of `lo` to `hi`, 1/256 block, handed
    /// to `put` with the block: what [`bed_at`](Self::bed_at) gives of each.
    pub(super) fn heights(
        &mut self,
        lo: [i32; 3],
        hi: [i32; 3],
        mut put: impl FnMut([i32; 3], i64),
    ) {
        let cells = |a: usize| lo[a].div_euclid(CELL)..=hi[a].div_euclid(CELL);
        for k in cells(2) {
            for j in cells(1) {
                for i in cells(0) {
                    let (corners, heights) = self.corners_of([i, j, k]);
                    let calm = is_calm(&corners);
                    let low = [i, j, k].map(|v| v * CELL);
                    let part = |a: usize| {
                        let first = (lo[a] - low[a]).max(0);
                        first..=(hi[a] - low[a]).min(CELL - 1)
                    };
                    for z in part(2) {
                        for y in part(1) {
                            if calm {
                                for x in part(0) {
                                    let block = [low[0] + x, low[1] + y, low[2] + z];
                                    let tilt = self.tilt(block[0], block[2]);
                                    put(block, rock_height(block[1]) - tilt);
                                }
                                continue;
                            }
                            // Along a row the height changes by a fixed step.
                            let end = |x: usize| {
                                let [y, z] = [y, z].map(i64::from);
                                let far = i64::from(CELL);
                                (heights[x] * (far - y) + heights[x + 2] * y) * (far - z)
                                    + (heights[x + 4] * (far - y) + heights[x + 6] * y) * z
                            };
                            let (from, to) = (end(0), end(1));
                            for x in part(0) {
                                let mixed = from * i64::from(CELL) + (to - from) * i64::from(x);
                                let height = mixed.div_euclid(i64::from(PARTS));
                                put([low[0] + x, low[1] + y, low[2] + z], height);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The bed of one block, and its height in the stack (1/256 block).
    pub(crate) fn bed_at(&mut self, block: [i32; 3]) -> (Bed, i64) {
        let cell = block.map(|v| v.div_euclid(CELL));
        let [x, y, z] = block.map(|v| v.rem_euclid(CELL));
        // The mix of eight corners of which seven count for nothing.
        if [x, y, z] == [0; 3] {
            let corner = self.corner(cell);
            let height = rock_height(block[1]) - i64::from(corner.drop);
            let mut above = Above::<1>::NOTHING;
            let holds = |boundary: &Boundary| above.is_in(over(boundary, &corner, height));
            let found = self.layers.near(height + 1).find(holds);
            return (found.expect("the boundaries have no end").bed, height);
        }
        let (corners, heights) = self.corners_of(cell);
        if is_calm(&corners) {
            let height = rock_height(block[1]) - self.tilt(block[0], block[2]);
            return (self.layers.still(height).bed, height);
        }
        let parts: [i32; 8] = std::array::from_fn(|q| {
            let part = |far: usize, at: i32| if far == 0 { CELL - at } else { at };
            part(q & 1, x) * part(q >> 1 & 1, y) * part(q >> 2, z)
        });
        let mixed: i64 = (0..8).map(|q| i64::from(parts[q]) * heights[q]).sum();
        let height = mixed.div_euclid(i64::from(PARTS));
        let mut above = Above::<PARTS>::NOTHING;
        let holds = |boundary: &Boundary| {
            let over = |q: usize| parts[q] * over(boundary, &corners[q], heights[q]);
            above.is_in((0..8).map(over).sum())
        };
        let found = self.layers.near(height + 1).find(holds);
        (found.expect("the boundaries have no end").bed, height)
    }
}

/// Every block of a cell lies in `bed`.
fn put_whole(bed: Bed, mut put: impl FnMut(usize, usize, usize, Bed)) {
    let side = CELL as usize;
    for block in 0..PARTS as usize {
        put(
            block % side,
            block / side % side,
            block / (side * side),
            bed,
        );
    }
}

/// Whether nothing winds anywhere in a cell with these corners.
#[inline]
fn is_calm(corners: &[Corner; 8]) -> bool {
    corners.iter().all(|corner| corner.calm)
}

/// How far a place at `height` in the stack lies above a boundary, 1/256 block.
#[inline(always)]
fn over(boundary: &Boundary, corner: &Corner, height: i64) -> i32 {
    (height - boundary.edge(corner)) as i32
}

/// Whether no block at or above `lowest` can lie in a bed below `boundary`: it is
/// at or under each of them, and so far under that nothing above them can leave
/// it too little room.
#[inline]
fn is_last(boundary: &Boundary, lowest: i64) -> bool {
    boundary.at + REACH + i64::from(THIN) <= lowest
}

impl Layers {
    /// The boundary that a place at `height` in the stack lies on where nothing winds.
    fn still(&self, height: i64) -> Boundary {
        let mut above = Above::<1>::NOTHING;
        let holds = |boundary: &Boundary| above.is_in((height - boundary.at) as i32);
        let found = self.near(height).find(holds);
        found.expect("the boundaries have no end")
    }

    /// Where the bed at `height` in rock that lies still begins, 1/256 block, and its
    /// rock.
    pub(super) fn still_bed(&self, height: i64) -> (i64, u8) {
        let boundary = self.still(height);
        (boundary.at, boundary.bed.rock)
    }

    /// Every boundary that a block at or under `highest` in the stack can lie on
    /// or have too near above it, the highest first, and on down without end.
    fn near(&self, highest: i64) -> super::beds::Down<'_> {
        self.beds.down_from(highest + REACH + i64::from(THIN))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::canyon::calm::WHOLE;
    use crate::worldgen::map::hashing::hash;
    use crate::worldgen::map::rock::Stack;

    /// **A cell taken for one bed whole is one**, also where the bed is too thin at
    /// a corner. In the world's rock that is too rare to meet in a test, so these
    /// cells are made by hand: their rock hardly climbs, so that two boundaries
    /// can lie close together and the whole cell between them.
    #[test]
    fn a_cell_of_one_bed_is_one_bed_at_every_corner() {
        let layers = Layers::new(&Stack::new(1000, false), 1000);
        let (mut whole, mut split) = (0, 0);
        for i in 0..20_000 {
            let mut cell = Corners::new(&layers, [0; 3], [CELL - 1; 3]);
            // A height in the table, and shifts, that change little on the way
            // from one corner to the next.
            let near = |h: u64, by: u64, most: i64| (h >> by) as i64 % (2 * most + 1) - most;
            let h = hash(1, i, 0) >> 1;
            let height = near(h, 0, 1_000_000);
            for q in 0..8usize {
                let step = hash(2, i, q as i64) >> 1;
                let drop = rock_height((q as i32 >> 1 & 1) * CELL) - height;
                cell.kept[q] = Some(Corner {
                    drop: (drop + near(step, 0, 200)) as i32,
                    shifts: [20, 31, 42].map(|by| (near(h, by, 900) + near(step, by, 100)) as i32),
                    open: WHOLE,
                    calm: false,
                });
            }
            let mut beds = vec![Bed::default(); PARTS as usize];
            let at = |x: usize, y: usize, z: usize| x + 8 * (y + 8 * z);
            cell.fill([0; 3], |x, y, z, bed| beds[at(x, y, z)] = bed);
            for q in 0..8usize {
                let [x, y, z] = [q & 1, q >> 1 & 1, q >> 2].map(|far| 7 * far);
                let alone = cell.bed_at([x, y, z].map(|v| v as i32)).0;
                assert_eq!(beds[at(x, y, z)], alone, "cell {i}, corner {q}");
            }
            whole += cell.whole;
            split += 1 - cell.whole;
        }
        assert!(whole > 5000 && split > 2000, "{whole} whole, {split} split");
    }
}
