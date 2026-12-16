//! [`GroundTile`]: the ground of a rectangle of columns, fitted every
//! [`STRIDE`] blocks and run straight in between (#350 part 3).
//!
//! **One definition of the surface**: a column's ground is the bilinear mean of
//! the fits at the four multiples of [`STRIDE`] around it, whether it is asked
//! alone or from a tile, so a column has the same height on every path (a
//! chunk, a node, the physics). On a multiple of [`STRIDE`] it is the fit
//! itself, so far quads, which read the fit, and the voxels agree at their
//! corners. A column costs a quarter of a fit instead of a fit.

/// Blocks between two fits. **Chosen, not derived** (the climb lane's value).
pub const STRIDE: i32 = 4;

/// The bilinear mean (in 1/256 block, rounded down) of the four fits around a
/// column, `fit(gx, gz)` being the ground at block `(gx * STRIDE, gz * STRIDE)`.
pub fn interpolate(x: i32, z: i32, fit: &mut impl FnMut(i32, i32) -> i32) -> i32 {
    let (gx, fx) = (x.div_euclid(STRIDE), (x.rem_euclid(STRIDE)) as i64);
    let (gz, fz) = (z.div_euclid(STRIDE), (z.rem_euclid(STRIDE)) as i64);
    if fx == 0 && fz == 0 {
        return fit(gx, gz);
    }
    let s = STRIDE as i64;
    let (a, b) = (fit(gx, gz) as i64, fit(gx + 1, gz) as i64);
    let (c, d) = (fit(gx, gz + 1) as i64, fit(gx + 1, gz + 1) as i64);
    let sum = a * (s - fx) * (s - fz) + b * fx * (s - fz) + c * (s - fx) * fz + d * fx * fz;
    sum.div_euclid(s * s) as i32
}

/// The fits over a rectangle of columns, taken once.
#[derive(Debug)]
pub struct GroundTile {
    gx0: i32,
    gz0: i32,
    nx: usize,
    nz: usize,
    fits: Vec<i32>,
}

impl GroundTile {
    /// The fits for every column of `[min, max]` (inclusive), by `fit`.
    pub fn new(min: [i32; 2], max: [i32; 2], mut fit: impl FnMut(i32, i32) -> i32) -> Self {
        let gx0 = min[0].div_euclid(STRIDE);
        let gz0 = min[1].div_euclid(STRIDE);
        let nx = (max[0].div_euclid(STRIDE) + 2 - gx0) as usize;
        let nz = (max[1].div_euclid(STRIDE) + 2 - gz0) as usize;
        let mut fits = Vec::with_capacity(nx * nz);
        for j in 0..nz as i32 {
            for i in 0..nx as i32 {
                fits.push(fit((gx0 + i) * STRIDE, (gz0 + j) * STRIDE));
            }
        }
        Self {
            gx0,
            gz0,
            nx,
            nz,
            fits,
        }
    }

    /// The number of fits the tile holds.
    pub fn len(&self) -> usize {
        self.fits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fits.is_empty()
    }

    /// The ground at a column, or `None` outside the rectangle.
    pub fn ground(&self, x: i32, z: i32) -> Option<i32> {
        let (gx, gz) = (x.div_euclid(STRIDE) - self.gx0, z.div_euclid(STRIDE) - self.gz0);
        if gx < 0 || gz < 0 || gx as usize + 1 >= self.nx || gz as usize + 1 >= self.nz {
            return None;
        }
        let at = |i: i32, j: i32| self.fits[j as usize * self.nx + i as usize];
        Some(interpolate(x, z, &mut |i, j| at(i - self.gx0, j - self.gz0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(x: i32, z: i32) -> i32 {
        (x * 37 - z * 91 + (x * z) % 1000) * 3
    }

    #[test]
    fn a_tile_answers_what_the_column_alone_does() {
        let tile = GroundTile::new([-30, -17], [50, 90], |x, z| field(x, z));
        for z in -17..=90 {
            for x in -30..=50 {
                let alone = interpolate(x, z, &mut |i, j| field(i * STRIDE, j * STRIDE));
                assert_eq!(tile.ground(x, z), Some(alone), "{x},{z}");
            }
        }
    }

    #[test]
    fn on_a_multiple_of_the_stride_it_is_the_fit() {
        for (x, z) in [(0, 0), (-8, 12), (400, -4)] {
            assert_eq!(
                interpolate(x, z, &mut |i, j| field(i * STRIDE, j * STRIDE)),
                field(x, z)
            );
        }
    }

    #[test]
    fn outside_the_rectangle_it_does_not_answer() {
        let tile = GroundTile::new([0, 0], [15, 15], |x, z| field(x, z));
        assert!(tile.ground(15, 15).is_some());
        assert!(tile.ground(0, 0).is_some());
        assert!(tile.ground(16, 0).is_none());
        assert!(tile.ground(-1, 0).is_none());
        assert!(tile.ground(0, 100).is_none());
    }

    /// The area a generator is tiled for is a speed, never a result: the same
    /// column has the same surface inside it, outside it and on no tile at all.
    #[test]
    fn a_tiled_generator_gives_the_surface_of_an_untiled_one() {
        let gen = crate::WorldGen::new(5);
        let tiled = gen.tiled([100, -200], [180, -120]);
        for z in (-230..-90).step_by(7) {
            for x in (70..210).step_by(5) {
                assert_eq!(tiled.surface_height(x, z), gen.surface_height(x, z), "{x},{z}");
            }
        }
    }

    /// A chunk's 18 x 18 apron, from a chunk origin (a multiple of 16), is 7 x 7
    /// fits: 49 fits instead of 324.
    #[test]
    fn a_chunk_makes_at_most_49_fits_for_its_apron() {
        let gen = crate::WorldGen::new(5);
        for origin in [(0, 0), (16, -32), (-48, 160), (1600, 3200)] {
            let t = gen.tiled(
                [origin.0 - 1, origin.1 - 1],
                [origin.0 + 16, origin.1 + 16],
            );
            assert_eq!(t.tile_fits(), Some(49), "{origin:?}");
        }
    }
}
