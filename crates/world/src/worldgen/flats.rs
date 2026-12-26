//! **How flat the land lies** round a place (`docs/BIOMES.md` §5): what a swamp asks before it
//! is one. Taken from the land no river has cut, at points of a lattice, and mixed between
//! them: so it has no steps, it costs a column four numbers, and it is the same whoever asks.

use std::sync::OnceLock;

use super::biome::mixed;
use super::GROUND_DIRECTIONS;

/// Wholly flat land, in the unit it is counted in.
pub const FLAT: i32 = 1 << 10;
/// Blocks between the points of the lattice, and how far off the land's rise at one is taken.
/// PROVISIONAL.
pub const APART: i32 = 24;
/// The rise, in blocks a block, up to which land counts as flat, and from which on it does not
/// at all. PROVISIONAL.
pub const RISES: [f64; 2] = [0.02, 0.1];

/// How flat the land is (of [`FLAT`]) at a point that lies `own` high (1/256 block), with that
/// height [`APART`] blocks off on its four sides. The steepest of the four counts: the bed of a
/// gully is not flat because its sides are alike.
pub(super) fn flat_of(own: i32, beside: [i32; 4]) -> i32 {
    let most = beside
        .map(|h| (h - own).abs())
        .into_iter()
        .fold(0, i32::max);
    let rise = f64::from(most) / f64::from(256 * APART);
    let [flat, steep] = RISES;
    let share = ((steep - rise) / (steep - flat)).clamp(0.0, 1.0);
    (share * f64::from(FLAT)).round() as i32
}

/// The points of the lattice round an area, each made when first asked and kept. An
/// accelerator, never a source.
pub(super) struct Flats {
    from: [i32; 2],
    /// Points across, with the ring round them that lends only its height.
    across: i32,
    /// By point: how flat the land is there, and how high.
    points: Vec<[OnceLock<i32>; 2]>,
}

impl Flats {
    /// Round the columns `[min, max]` (blocks, inclusive).
    pub(super) fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let from = min.map(|v| v.div_euclid(APART) - 1);
        let many = [0, 1].map(|a| max[a].div_euclid(APART) + 3 - from[a]);
        let points = (0..many[0] * many[1]).map(|_| Default::default());
        Self {
            from,
            across: many[0],
            points: points.collect(),
        }
    }

    /// The point `(i, j)`, if it is not of the ring.
    fn holds(&self, i: i32, j: i32) -> bool {
        let (a, b) = (i - self.from[0], j - self.from[1]);
        let down = self.points.len() as i32 / self.across;
        (1..self.across - 1).contains(&a) && (1..down - 1).contains(&b)
    }

    /// Whether the column `(x, z)` lies among its points.
    pub(super) fn covers(&self, x: i32, z: i32) -> bool {
        let [i, j] = [x, z].map(|v| v.div_euclid(APART));
        self.holds(i, j) && self.holds(i + 1, j + 1)
    }

    fn point(&self, i: i32, j: i32) -> &[OnceLock<i32>; 2] {
        &self.points[((j - self.from[1]) * self.across + i - self.from[0]) as usize]
    }

    /// How flat the land is at the point `(i, j)`; `height` is that of the land at a column.
    fn node(&self, i: i32, j: i32, height: &impl Fn(i32, i32) -> i32) -> i32 {
        *self.point(i, j)[0].get_or_init(|| {
            let high =
                |i: i32, j: i32| *self.point(i, j)[1].get_or_init(|| height(i * APART, j * APART));
            flat_of(
                high(i, j),
                GROUND_DIRECTIONS.map(|[a, b]| high(i + a, j + b)),
            )
        })
    }

    /// How flat the land is at a column it [`covers`](Self::covers), of [`FLAT`]; `height` is
    /// the land's at a column, 1/256 block.
    pub(super) fn at(&self, x: i32, z: i32, height: impl Fn(i32, i32) -> i32) -> i32 {
        mixed(APART, x, z, |i, j| [self.node(i, j, &height)])[0]
    }

    /// The flattest any column of the square from `(x0, z0)`, `w` wide, can be.
    pub(super) fn most_within(
        &self,
        [x0, z0]: [i32; 2],
        w: i32,
        height: impl Fn(i32, i32) -> i32,
    ) -> i32 {
        let [i, j] = [x0, z0].map(|v| v.div_euclid(APART)..=(v + w - 1).div_euclid(APART) + 1);
        let points = j.flat_map(|j| i.clone().map(move |i| (i, j)));
        points
            .map(|(i, j)| self.node(i, j, &height))
            .fold(0, i32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Land that rises `rise` blocks a block to the east.
    fn slope(rise: f64) -> impl Fn(i32, i32) -> i32 {
        move |x, _| (256.0 * rise * f64::from(x)).round() as i32
    }

    #[test]
    fn flat_land_is_flat_and_a_slope_is_not() {
        let at = |rise: f64| Flats::over([-40, 9], [30, 60]).at(-5, 33, slope(rise));
        let [flat, steep] = RISES;
        assert_eq!([at(0.0), at(flat * 0.99), at(-flat * 0.99)], [FLAT; 3]);
        assert_eq!([at(steep * 1.01), at(-steep * 1.01), at(2.0)], [0; 3]);
        let half = at((flat + steep) / 2.0);
        assert!((half - FLAT / 2).abs() <= 9, "{half} half way");
        assert!((0..40).all(|k| at(f64::from(k) / 256.0) >= at(f64::from(k + 1) / 256.0)));
    }

    #[test]
    fn the_bed_of_a_gully_is_not_flat() {
        let gully = |x: i32, _: i32| x.abs() * 64;
        let flats = Flats::over([-10, 0], [10, 20]);
        assert_eq!(flats.at(0, 5, gully), 0);
        assert_eq!(flats.at(7, 5, gully), 0);
    }

    /// Two areas, one that is the column alone, give a column the same; it goes from place to
    /// place without a step; and no column of a square is flatter than the square's most.
    #[test]
    fn a_column_is_as_flat_from_every_area() {
        let hills = |x: i32, z: i32| ((x * 7 + z * 3).rem_euclid(311) - 155).abs() * 4;
        let wide = Flats::over([-90, -90], [90, 90]);
        for (x, z) in (0..400).map(|k| (k * 37 % 181 - 90, k * 53 % 181 - 90)) {
            assert!(wide.covers(x, z));
            let here = wide.at(x, z, hills);
            assert_eq!(Flats::over([x, z], [x, z]).at(x, z, hills), here, "{x} {z}");
            assert!(
                (Flats::over([x + 1, z], [x + 1, z]).at(x + 1, z, hills) - here).abs() <= FLAT / 20
            );
            let corner = [x, z].map(|v| (v.div_euclid(16) * 16).clamp(-90, 75));
            assert!(
                wide.most_within(corner, 16, hills) >= wide.at(corner[0] + 9, corner[1] + 4, hills)
            );
        }
        assert!(!wide.covers(-200, 0) && !wide.covers(0, 200));
    }
}
