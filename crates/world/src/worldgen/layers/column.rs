//! The rock of a far wall or a far top in bands (`docs/ROCK_LAYERS.md` §3).
//!
//! **Where the rock lies still** a band is a bed, exactly: what the voxels of a
//! canyon's wall show. **Where it winds** a band is so many blocks of height in the
//! mean colour of the beds that lie in them. A far quad is wider than a bed is thick:
//! one bed of the several it covers would be a lottery, and every swap of levels would
//! draw again.

use super::cell::{Corners, CELL};
use super::Layers;
use crate::worldgen::canyon::calm::Calms;
use crate::worldgen::{rock_height, SEA_LEVEL};
use cubara_voxel::rock::{DECK, ROCKS};

/// [`Band::mean`] where the mean of all rock is all that shows.
pub(crate) const MEAN_WHOLE: u8 = 31;

/// Into how many parts the way from a rock's own colour to the mean of all rock is
/// cut: fewer than [`MEAN_WHOLE`], so that bands that hardly differ are one.
const PARTS: i64 = 7;

/// Blocks on end in a wall that show one colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Band {
    /// The lowest of them.
    pub lowest: i32,
    /// An index into [`ROCKS`].
    pub rock: u8,
    /// How much of the mean of all rock is in the colour, of [`MEAN_WHOLE`]: the rest
    /// is the rock's own.
    pub mean: u8,
}

/// A colour with its three parts squared: near enough to linear light to take a mean
/// in, and whole numbers, so that every machine shows the same.
type Squared = [i64; 3];

const OWN: [Squared; ROCKS.len()] = {
    let mut own = [[0; 3]; ROCKS.len()];
    let mut k = 0;
    while k < ROCKS.len() {
        let mut c = 0;
        while c < 3 {
            let v = ROCKS[k].srgb[c] as i64;
            own[k][c] = v * v;
            c += 1;
        }
        k += 1;
    }
    own
};

/// The mean of all rock: as much of each as there are beds of it.
const ALL: Squared = {
    let mut all = [0; 3];
    let mut c = 0;
    while c < 3 {
        let mut k = 0;
        while k < ROCKS.len() {
            all[c] += OWN[k][c] * ROCKS[k].cards as i64;
            k += 1;
        }
        all[c] /= DECK as i64;
        c += 1;
    }
    all
};

/// The colour of `n` blocks whose own add up to `sum`, as a rock and how much of the
/// mean of all rock is in it: the nearest that a face can show, of the `parts` of the
/// way to that mean it has.
fn nearest(sum: Squared, n: i64, parts: &[i64]) -> (u8, u8) {
    let mut best = (i64::MAX, 0, 0);
    for (k, own) in OWN.iter().enumerate() {
        for &part in parts {
            let off = |c: usize| PARTS * (sum[c] - n * own[c]) - n * part * (ALL[c] - own[c]);
            let far: i64 = (0..3).map(|c| off(c) * off(c)).sum();
            best = best.min((far, part, k));
        }
    }
    let (_, part, rock) = best;
    let mean = (part * i64::from(MEAN_WHOLE) + PARTS / 2) / PARTS;
    (rock as u8, mean as u8)
}

/// The bands of one wall, put in from the highest down.
struct Column<'a> {
    bands: &'a mut Vec<Band>,
    /// Where this wall's begin.
    first: usize,
}

impl<'a> Column<'a> {
    fn new(bands: &'a mut Vec<Band>) -> Self {
        let first = bands.len();
        Self { bands, first }
    }

    /// The next band down; one more of the same colour goes on with the last.
    fn put(&mut self, lowest: i32, (rock, mean): (u8, u8)) {
        match self.bands[self.first..].last_mut() {
            Some(last) if (last.rock, last.mean) == (rock, mean) => last.lowest = lowest,
            _ => self.bands.push(Band { lowest, rock, mean }),
        }
    }
}

impl Layers {
    /// The bands that hold the blocks `lo` to `hi` (both included) of a wall in rock
    /// that winds, added to `bands` the highest first: each reaches up to the one
    /// before it. A band is `step` blocks high, a multiple of [`CELL`], and shows the
    /// mean of the beds at `columns`, one block of them every [`CELL`]: all on the
    /// lattice, where a block costs one corner, if the columns are. `flat`: of a top,
    /// which has room for a rock's own colour or the mean of all, and for nothing
    /// between.
    pub(crate) fn mixed_bands(
        &self,
        calms: &Calms,
        columns: &[[i32; 2]],
        [lo, hi]: [i32; 2],
        step: i32,
        flat: bool,
        bands: &mut Vec<Band>,
    ) {
        debug_assert!(step % CELL == 0 && lo <= hi, "{step}, {lo} to {hi}");
        let mut column = Column::new(bands);
        // Band `k` lies round the height `k * step`.
        let [low, high] = [lo, hi].map(|y| (y + step / 2).div_euclid(step));
        let rows = step / CELL;
        let row = |k: i32, r: i32| k * step + (r - rows / 2) * CELL;
        let least = |a: usize| columns.iter().map(|c| c[a]).min().expect("a column");
        let most = |a: usize| columns.iter().map(|c| c[a]).max().expect("a column");
        let from = [least(0), row(low, 0), least(1)];
        let to = [most(0), row(high, rows - 1), most(1)];
        let mut corners = Corners::over(self, calms.clone(), from, to);
        let parts: &[i64] = if flat {
            &[0, PARTS]
        } else {
            &[0, 1, 2, 3, 4, 5, 6, PARTS]
        };
        for k in (low..=high).rev() {
            let (mut sum, mut n) = ([0; 3], 0);
            for r in 0..rows {
                for &[x, z] in columns {
                    let (bed, _) = corners.bed_at([x, row(k, r), z]);
                    let own = OWN[usize::from(bed.rock)];
                    sum = std::array::from_fn(|c| sum[c] + own[c]);
                    n += 1;
                }
            }
            column.put(k * step - step / 2, nearest(sum, n, parts));
        }
    }

    /// The same where the rock lies still, `tilt` high (1/256 block): bed by bed.
    pub(crate) fn still_bands(&self, tilt: i64, [lo, hi]: [i32; 2], bands: &mut Vec<Band>) {
        let mut column = Column::new(bands);
        let mut y = hi;
        loop {
            let (from, rock) = self.still_bed(rock_height(y) - tilt);
            // The lowest block whose middle is in the bed.
            let lowest = i64::from(SEA_LEVEL) + (from + tilt - 128 + 255).div_euclid(256);
            let lowest = lowest.min(i64::from(y)) as i32;
            column.put(lowest, (rock, 0));
            if lowest <= lo {
                return;
            }
            y = lowest - 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::map::rock::Stack;

    fn layers() -> Layers {
        Layers::new(&Stack::new(4000, false), 4000)
    }

    /// The band that holds the block `y`.
    fn at(bands: &[Band], y: i32) -> Band {
        *bands.iter().find(|b| b.lowest <= y).expect("a band")
    }

    /// **Rock that lies still is shown as it is**: every block of 900 is in a band of
    /// its own rock, whatever the tilt, and no two bands in a row are of one rock.
    #[test]
    fn still_rock_keeps_its_beds() {
        let layers = layers();
        for tilt in [0, 1, 777, -30_001] {
            let mut bands = Vec::new();
            layers.still_bands(tilt, [-300, 600], &mut bands);
            for y in -300..=600 {
                let (_, rock) = layers.still_bed(rock_height(y) - tilt);
                let band = at(&bands, y);
                assert_eq!((band.rock, band.mean), (rock, 0), "block {y}, tilt {tilt}");
            }
            assert!(bands.len() > 20, "{} bands", bands.len());
            assert!(bands.windows(2).all(|w| w[0].lowest > w[1].lowest));
            assert!(bands.windows(2).all(|w| w[0].rock != w[1].rock));
        }
    }

    /// **A rock alone shows its own colour, all of them together the mean**, and two of
    /// them something between: near a rock where most of it is of that rock.
    #[test]
    fn the_nearest_colour_is_near() {
        let parts = [0, 1, 2, 3, 4, 5, 6, PARTS];
        for (k, own) in OWN.iter().enumerate() {
            let four = own.map(|v| 4 * v);
            assert_eq!(nearest(four, 4, &parts), (k as u8, 0));
            assert_eq!(nearest(four, 4, &[0, PARTS]), (k as u8, 0));
        }
        assert_eq!(nearest(ALL, 1, &parts).1, MEAN_WHOLE);
        assert_eq!(nearest(ALL, 1, &[0, PARTS]).1, MEAN_WHOLE);
        // Black with a little of all the others in it.
        let sum = std::array::from_fn(|c| 6 * OWN[8][c] + ALL[c]);
        assert_eq!(nearest(sum, 7, &parts), (8, 4));
        assert_eq!(nearest(sum, 7, &[0, PARTS]), (8, 0));
    }

    /// **A band of winding rock is what lies in it**: of one column read once, the bed
    /// at that block; of more columns and rows, the mean of the blocks read, which lie
    /// in the band. One wall's bands do not run on into the next one's.
    #[test]
    fn a_band_is_the_mean_of_the_blocks_in_it() {
        let layers = layers();
        let calms = Calms::default();
        let mut bands = Vec::new();
        let parts = [0, 1, 2, 3, 4, 5, 6, PARTS];
        for (x, z) in [(8, -16), (1_000, 4_008), (3, 5), (-77, 1_029)] {
            for (step, across) in [(8, 1), (8, 4), (16, 4), (32, 2)] {
                let columns: Vec<[i32; 2]> = (0..across).map(|k| [x, z + 8 * k]).collect();
                let first = bands.len();
                layers.mixed_bands(&calms, &columns, [-90, 310], step, false, &mut bands);
                let own = &bands[first..];
                for y in -90..=310 {
                    let k = (y + step / 2).div_euclid(step);
                    let mut sum = [0; 3];
                    let mut n = 0;
                    let rows = (k * step - step / 2..k * step + step / 2).filter(|y| y % 8 == 0);
                    for row in rows {
                        for &[x, z] in &columns {
                            let own = OWN[layers.rock_at(x, row, z)];
                            sum = std::array::from_fn(|c| sum[c] + own[c]);
                            n += 1;
                        }
                    }
                    let band = at(own, y);
                    let want = nearest(sum, n, &parts);
                    assert_eq!((band.rock, band.mean), want, "({x}, {y}, {z}) by {step}");
                }
                assert!(own.len() > 4, "{} bands", own.len());
            }
        }
    }
}
