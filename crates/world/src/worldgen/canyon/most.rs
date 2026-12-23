//! The largest value of a lattice in a rectangle, without reading all of it.
//!
//! The far terrain's plan asks each patch for the most a canyon lifts the
//! land in it, on the thread that draws, and a patch may hold the whole
//! canyon: up to hundreds of thousands of lattice points.

/// The maxima of the squares of `2`, `4`, `8`, ... points of a lattice, up to
/// one square that holds it all.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Most {
    /// Per level from squares of 2: how many squares lie across, and each
    /// one's largest value, row by row.
    levels: Vec<(usize, Vec<u16>)>,
}

impl Most {
    /// Of the lattice `p`, `w` points across.
    pub fn of(w: usize, p: &[u16]) -> Self {
        let mut levels: Vec<(usize, Vec<u16>)> = Vec::new();
        let (mut across, mut from) = (w, p);
        while from.len() > 1 {
            let down = from.len() / across;
            let half = across.div_ceil(2);
            let mut up = vec![0u16; half * down.div_ceil(2)];
            for (k, &v) in from.iter().enumerate() {
                let to = &mut up[k / across / 2 * half + k % across / 2];
                *to = v.max(*to);
            }
            levels.push((half, up));
            (across, from) = levels.last().map(|(w, p)| (*w, &p[..])).expect("pushed");
        }
        Self { levels }
    }

    /// The largest of the points `i` in `x` and `j` in `z` (both inclusive)
    /// of the lattice `p` this was made of, `w` across; 0 for none.
    pub fn within(&self, w: usize, p: &[u16], x: (i32, i32), z: (i32, i32)) -> u16 {
        if x.0 > x.1 || z.0 > z.1 || p.is_empty() {
            return 0;
        }
        let mut top = 0;
        self.look(self.levels.len(), 0, 0, (w, p), x, z, &mut top);
        top
    }

    /// Raise `top` by the points of the rectangle in square `(i, j)` of side
    /// `2^level`. A square that holds nothing larger is left at once.
    #[allow(clippy::too_many_arguments)]
    fn look(
        &self,
        level: usize,
        i: i32,
        j: i32,
        lattice: (usize, &[u16]),
        x: (i32, i32),
        z: (i32, i32),
        top: &mut u16,
    ) {
        let side = 1i32 << level;
        let (x0, z0) = (i * side, j * side);
        if x0 > x.1 || x0 + side <= x.0 || z0 > z.1 || z0 + side <= z.0 {
            return;
        }
        let (across, values) = match level {
            0 => lattice,
            _ => (self.levels[level - 1].0, &self.levels[level - 1].1[..]),
        };
        if i as usize >= across {
            return;
        }
        let Some(&most) = values.get(j as usize * across + i as usize) else {
            return;
        };
        if most <= *top {
            return;
        }
        if x0 >= x.0 && x0 + side - 1 <= x.1 && z0 >= z.0 && z0 + side - 1 <= z.1 {
            *top = most;
            return;
        }
        for (di, dj) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            self.look(level - 1, 2 * i + di, 2 * j + dj, lattice, x, z, top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The same as reading every point**, for lattices of every shape up to
    /// 9 by 9 and one of 70 by 41, and every kind of rectangle: whole, one
    /// point, off the edge, empty.
    #[test]
    fn the_most_is_what_reading_every_point_finds() {
        let mut state = 7u64;
        let mut next = |n: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as usize % n
        };
        let shapes = (1..=9).flat_map(|w| (1..=9).map(move |h| (w, h)));
        for (w, h) in shapes.chain([(70, 41), (41, 70), (64, 64)]) {
            // Few large values among small ones, so where they lie matters.
            let p: Vec<u16> = (0..w * h)
                .map(|_| if next(9) == 0 { next(65_536) } else { next(50) } as u16)
                .collect();
            let most = Most::of(w, &p);
            for _ in 0..200 {
                let x = (next(w + 3) as i32 - 1, next(w + 3) as i32 - 1);
                let z = (next(h + 3) as i32 - 1, next(h + 3) as i32 - 1);
                let slow = (0..h as i32)
                    .filter(|j| (z.0..=z.1).contains(j))
                    .flat_map(|j| (0..w as i32).map(move |i| (i, j)))
                    .filter(|(i, _)| (x.0..=x.1).contains(i))
                    .map(|(i, j)| p[j as usize * w + i as usize])
                    .max()
                    .unwrap_or(0);
                assert_eq!(most.within(w, &p, x, z), slow, "{w}x{h}, {x:?} {z:?}");
            }
        }
        assert_eq!(Most::of(0, &[]).within(0, &[], (0, 0), (0, 0)), 0);
    }

    /// A rectangle that holds nearly all of a large lattice is not read point
    /// by point.
    #[test]
    fn a_wide_rectangle_looks_at_few_squares() {
        // The largest value lies in the corner the rectangle leaves out.
        let w = 1024;
        let mut p = vec![1u16; w * w];
        p[0] = 9;
        let most = Most::of(w, &p);
        let t = std::hint::black_box(most.within(w, &p, (1, 1023), (1, 1023)));
        assert_eq!(t, 1);
        assert_eq!(most.levels.len(), 10);
        let held: usize = most.levels.iter().map(|(_, v)| v.len()).sum();
        assert!(held < w * w / 3 + 10, "{held} values kept");
    }
}
