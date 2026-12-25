//! The rock's tilt over an area, its folds and its faults found once: for who asks the tilt of
//! column after column.
//!
//! A fold is a dozen noises and a column's faults are the lines of nine cells. Asked anew for
//! every column of a chunk beside a river they cost more than the rest of the chunk (#357). The
//! folds vary over kilometres, so a column takes the mix of those at the corners of its cell of
//! [`FOLD_LATTICE`] blocks (a few hundredths of a block from its own); a fault is sharp, so its
//! throw is the column's own.

use std::sync::OnceLock;

use super::maps::{fold_mix, FOLD_LATTICE};
use super::rock::{fault_bend, faults_over, FaultLine, FAULT_CELL};

/// The most corners an area keeps: some 4 km square. In a wider one a corner is worked out
/// again for every column that asks it.
const KEPT: usize = 1 << 16;

/// **The tilt of the rock over an area** of map level 3, the one definition of it that the
/// ground's fits, the rivers' banks and a lone column share.
pub struct Tilts {
    seed: u64,
    /// The columns the faults were looked up for (blocks, inclusive).
    area: ([i32; 2], [i32; 2]),
    /// The first corner of the folds, in cells, how many each way, and each, worked out when
    /// it is first asked.
    first: [i32; 2],
    side: [usize; 2],
    folds: Vec<OnceLock<f64>>,
    /// The faults that can throw the rock in the area, each with its throw; `None` for a rock
    /// without faults.
    faults: Option<Vec<(FaultLine, f64)>>,
}

impl Tilts {
    /// For the columns of `[min, max]` (blocks, inclusive) and those within a few blocks. Any
    /// other is answered as well, only not as fast.
    pub fn over(seed: u64, min: [i32; 2], max: [i32; 2], faults: bool) -> Self {
        let area = (min.map(|v| v - LEEWAY), max.map(|v| v + LEEWAY));
        let first = area.0.map(|v| v.div_euclid(FOLD_LATTICE));
        let last = area.1.map(|v| v.div_euclid(FOLD_LATTICE) + 1);
        let side = [0, 1].map(|k| (last[k] - first[k] + 1) as usize);
        let kept = Some(side[0] * side[1]).filter(|&n| n <= KEPT);
        Self {
            seed,
            area,
            first,
            side,
            folds: (0..kept.unwrap_or(0)).map(|_| OnceLock::new()).collect(),
            faults: faults.then(|| faults_over(seed, area.0, area.1)),
        }
    }

    /// The tilt at a column, 1/256 block. `fold` gives the rock's fold at a place, the same
    /// one every time.
    pub fn at(&self, x: i32, z: i32, fold: impl Fn(f64, f64) -> f64) -> i32 {
        ((self.fold(x, z, fold) + self.throw(x, z)) * 256.0).floor() as i32
    }

    fn fold(&self, x: i32, z: i32, fold: impl Fn(f64, f64) -> f64) -> f64 {
        let [i, j] = [x, z].map(|v| v.div_euclid(FOLD_LATTICE));
        let [u, v] =
            [x, z].map(|v| f64::from(v.rem_euclid(FOLD_LATTICE)) / f64::from(FOLD_LATTICE));
        let corner = |i: i32, j: i32| {
            let make = || fold(f64::from(i * FOLD_LATTICE), f64::from(j * FOLD_LATTICE));
            let [di, dj] = [i - self.first[0], j - self.first[1]].map(|d| d as u32 as usize);
            // (A negative one is past the end as well, unsigned.)
            if di >= self.side[0] || dj >= self.side[1] {
                return make();
            }
            let kept = self.folds.get(dj * self.side[0] + di);
            kept.map_or_else(make, |slot| *slot.get_or_init(make))
        };
        let corners = [
            corner(i, j),
            corner(i + 1, j),
            corner(i, j + 1),
            corner(i + 1, j + 1),
        ];
        fold_mix(corners, u, v)
    }

    /// The throw of the faults at a column, blocks: [`fault`](super::rock::fault)'s, to the
    /// bit, over the lines that can reach the area alone.
    fn throw(&self, x: i32, z: i32) -> f64 {
        let Some(lines) = &self.faults else {
            return 0.0;
        };
        let ([x0, z0], [x1, z1]) = self.area;
        let elsewhere = x < x0 || z < z0 || x > x1 || z > z1;
        let alone;
        let lines = if elsewhere {
            alone = faults_over(self.seed, [x, z], [x, z]);
            &alone
        } else {
            lines
        };
        if lines.is_empty() {
            return 0.0;
        }
        let (fx, fz) = (f64::from(x), f64::from(z));
        let [ci, cj] = [fx, fz].map(|v| (v / FAULT_CELL).floor() as i64);
        let (mut throw, mut bend) = (0.0f64, None);
        for (line, amp) in lines {
            if (line.cell.0 - ci).abs() > 1 || (line.cell.1 - cj).abs() > 1 {
                continue;
            }
            if let Some(t) = line.along(fx, fz) {
                let bend = *bend.get_or_insert_with(|| fault_bend(self.seed, fx, fz));
                throw += FaultLine::throw(*amp, t, line.across(fx, fz, bend));
            }
        }
        throw
    }
}

/// How far past its area a [`Tilts`] answers as fast as in it, blocks: a tile's lattice
/// reaches a cell past its last column, and a square's middle and corners half a square.
const LEEWAY: i32 = 8;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::super::maps::{Maps, Steep};
    use super::super::steepness::Steepness;
    use super::*;
    use crate::worldgen::maps_seed;

    /// The tilt at a column by the definition: the folds at the four corners mixed, and
    /// the throw of all the faults round it.
    fn by_itself(steep: &Steep, x: i32, z: i32) -> i32 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let near = steep.near([fx, fz], [fx, fz]);
        let l = f64::from(FOLD_LATTICE);
        let (cx, cz) = ((fx / l).floor(), (fz / l).floor());
        let c = |a: f64, b: f64| steep.fold(&near, 3, (cx + a) * l, (cz + b) * l);
        let corners = [c(0.0, 0.0), c(1.0, 0.0), c(0.0, 1.0), c(1.0, 1.0)];
        let fold = fold_mix(corners, (fx - cx * l) / l, (fz - cz * l) / l);
        steep.tilt_with_fold(&near, 3, fx, fz, fold)
    }

    /// **The tilt over an area is every column's own, to the bit**, in the area, beside it and
    /// far off it, where a fault throws the rock and where none does; and each corner of the
    /// folds is worked out once however many columns ask it.
    #[test]
    fn the_tilt_over_an_area_is_every_columns_own() {
        let (mut faulted, mut folded) = (0, 0);
        for seed in [1000, 2000, 3000].map(maps_seed) {
            let maps = Maps::for_the_game(seed);
            let steep = maps.steepness();
            for k in 0..60 {
                let [x, z] = [k * 7_919 - 200_000, k * 3_253 - 90_000];
                let near = steep.near(
                    [f64::from(x) - 64.0, f64::from(z) - 64.0],
                    [f64::from(x) + 128.0, f64::from(z) + 128.0],
                );
                let asked = Cell::new(0);
                let fold = |x: f64, z: f64| {
                    asked.set(asked.get() + 1);
                    steep.fold(&near, 3, x, z)
                };
                let tilts = steep.tilts([x, z], [x + 63, z + 63]).expect("rock");
                for i in (-LEEWAY..64 + LEEWAY).step_by(5) {
                    for j in (-LEEWAY..64 + LEEWAY).step_by(3) {
                        let (x, z) = (x + i, z + j);
                        let tilt = tilts.at(x, z, fold);
                        assert_eq!(tilt, by_itself(steep, x, z), "{seed}: {x} {z}");
                        faulted += usize::from(tilts.throw(x, z) != 0.0);
                        folded += usize::from(tilts.fold(x, z, fold) != 0.0);
                    }
                }
                let corners = (64 + 2 * LEEWAY) / FOLD_LATTICE + 2;
                assert!(asked.get() <= corners * corners, "{} corners", asked.get());
                for (x, z) in [(x - 5_000, z + 40), (x + 30_000, z - 9_000)] {
                    let tilt = tilts.at(x, z, fold);
                    assert_eq!(tilt, by_itself(steep, x, z), "off it: {x} {z}");
                }
            }
        }
        assert!(faulted > 500 && folded > 500, "{faulted} {folded}");
    }
}
