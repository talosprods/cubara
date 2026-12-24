//! The rock of one column in bands, as the far terrain shows it
//! (`docs/ROCK_LAYERS.md` §3).
//!
//! **Where the rock lies still** a band is a bed, exactly: what the voxels of a
//! canyon's wall show. **Where it winds** one bed is read every so many blocks of
//! height and holds half of that up and down: a far quad is wider than a bed is
//! thick, so where in the quad its edge lies says nothing anyhow.

use super::cell::{Corners, CELL};
use super::Layers;
use crate::worldgen::canyon::calm::{Calms, Wind};
use crate::worldgen::{rock_height, SEA_LEVEL};

/// Blocks on end in a column that show one rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Band {
    /// The lowest of them.
    pub lowest: i32,
    /// An index into [`ROCKS`](cubara_voxel::rock::ROCKS).
    pub rock: u8,
}

/// The bands of one column, put in from the highest down.
struct Column<'a> {
    bands: &'a mut Vec<Band>,
    /// Where this column's begin.
    first: usize,
}

impl Column<'_> {
    /// The next band down; one more of the same rock goes on with the last.
    fn put(&mut self, lowest: i32, rock: u8) {
        match self.bands[self.first..].last_mut() {
            Some(last) if last.rock == rock => last.lowest = lowest,
            _ => self.bands.push(Band { lowest, rock }),
        }
    }
}

impl Layers {
    /// The bands that hold the blocks `lo` to `hi` (both included) of the column
    /// `(x, z)`, added to `bands` the highest first: each reaches up to the one
    /// before it. Where the rock winds, one bed every `step` blocks, a multiple of
    /// [`CELL`]; without a `step` one for them all, the bed at `lo`. Gives how much it
    /// winds there.
    pub(crate) fn bands(
        &self,
        calms: &Calms,
        [x, z]: [i32; 2],
        [lo, hi]: [i32; 2],
        step: Option<i32>,
        bands: &mut Vec<Band>,
    ) -> Wind {
        let wind = calms.wind([x, lo, z]);
        if wind.is_calm() {
            self.still_bands(wind.tilt, [lo, hi], bands);
            return wind;
        }
        let (step, hi) = step.map_or((CELL, lo), |step| (step, hi));
        debug_assert!(step % CELL == 0 && lo <= hi, "{step}, {lo} to {hi}");
        let first = bands.len();
        let mut column = Column { bands, first };
        // The band of row `k` lies round the height `k * step`, where the column has
        // a corner of the lattice if it stands on one.
        let [low, high] = [lo, hi].map(|y| (y + step / 2).div_euclid(step));
        let block = |k: i32| [x, k * step, z];
        let mut corners = Corners::over(self, calms.clone(), block(low), block(high));
        for k in (low..=high).rev() {
            let (bed, _) = corners.bed_at(block(k));
            column.put(k * step - step / 2, bed.rock);
        }
        wind
    }

    /// The same where the rock lies still, `tilt` high (1/256 block).
    pub(crate) fn still_bands(&self, tilt: i64, [lo, hi]: [i32; 2], bands: &mut Vec<Band>) {
        let first = bands.len();
        let mut column = Column { bands, first };
        let mut y = hi;
        loop {
            let (from, rock) = self.still_bed(rock_height(y) - tilt);
            // The lowest block whose middle is in the bed.
            let lowest = i64::from(SEA_LEVEL) + (from + tilt - 128 + 255).div_euclid(256);
            let lowest = lowest.min(i64::from(y)) as i32;
            column.put(lowest, rock);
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
                assert_eq!(at(&bands, y).rock, rock, "block {y}, tilt {tilt}");
            }
            assert!(bands.len() > 20, "{} bands", bands.len());
            assert!(bands.windows(2).all(|w| w[0].lowest > w[1].lowest));
            assert!(bands.windows(2).all(|w| w[0].rock != w[1].rock));
        }
    }

    /// **Winding rock is read at one height in so many**: a band of `step` blocks
    /// round it is of the bed the block at that height lies in, in columns on the
    /// lattice and beside it; one column's bands do not run on into the next one's.
    #[test]
    fn winding_rock_is_read_once_a_step() {
        let layers = layers();
        let mut bands = Vec::new();
        for (x, z) in [(8, -16), (1_000, 4_008), (3, 5), (-77, 1_029)] {
            for step in [8, 16, 32] {
                let first = bands.len();
                let wind = layers.bands(&Calms::default(), [x, z], [-90, 310], step, &mut bands);
                assert_eq!(wind, Wind::FREE);
                let own = &bands[first..];
                for y in -90..=310 {
                    let read = (y + step / 2).div_euclid(step) * step;
                    let rock = layers.rock_at(x, read, z);
                    assert_eq!(
                        usize::from(at(own, y).rock),
                        rock,
                        "({x}, {y}, {z}) by {step}"
                    );
                }
                assert!(own.len() > 4, "{} bands", own.len());
            }
        }
    }
}
