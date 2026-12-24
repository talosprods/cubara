//! The columns one job asks for, each worked out once.

use super::{Column, Cover, Ground, SEA_LEVEL};
use std::sync::atomic::{AtomicU64, Ordering};

/// **The columns of an area, worked out when they are first asked for**
/// ([`WorldGen::remembering`](super::WorldGen::remembering)).
///
/// A node's job reads the same columns over and over: the node's own cells,
/// the cells of the three levels its neighbours may be drawn at, and the
/// parent cells its morph slides to are all means over one piece of ground.
/// At level 3 that was 170,000 columns worked out for a node that stands on
/// 16,384, at a cave sample each.
///
/// **An accelerator only** (`docs/PHASE3_ARCHITECTURE.md` §3): a column is a
/// pure function of the seed and its place, so what is remembered is what
/// would be worked out again, and two threads asking for one at once write the
/// same word.
pub(super) struct Columns {
    min: [i32; 2],
    side: [usize; 2],
    /// [`Column::packed`], row by row (`z` outer); 0 for one not asked yet.
    words: Vec<AtomicU64>,
    /// [`Ground::packed`] of the columns as each is by itself, in the same order: a
    /// column's record looks at the four grounds beside it.
    grounds: Vec<AtomicU64>,
}

impl Columns {
    /// Nothing yet, for the columns of `[min, max]` (blocks, inclusive).
    pub(super) fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let side = [0, 1].map(|k| (max[k] - min[k] + 1) as usize);
        let none = || (0..side[0] * side[1]).map(|_| AtomicU64::new(0)).collect();
        Self {
            min,
            side,
            words: none(),
            grounds: none(),
        }
    }

    /// The column at `(x, z)`, from `work_out` the first time it is asked for;
    /// every time, for one outside the area.
    #[inline]
    pub(super) fn get(&self, x: i32, z: i32, work_out: impl FnOnce() -> Column) -> Column {
        self.remembered(
            &self.words,
            [x, z],
            work_out,
            Column::packed,
            Column::unpacked,
        )
    }

    /// The same of the ground there by itself.
    #[inline]
    pub(super) fn ground(&self, x: i32, z: i32, work_out: impl FnOnce() -> Ground) -> Ground {
        self.remembered(
            &self.grounds,
            [x, z],
            work_out,
            Ground::packed,
            Ground::unpacked,
        )
    }

    #[inline]
    fn remembered<T: Copy>(
        &self,
        words: &[AtomicU64],
        [x, z]: [i32; 2],
        work_out: impl FnOnce() -> T,
        pack: impl Fn(T) -> u64,
        unpack: impl Fn(u64) -> T,
    ) -> T {
        let (i, j) = (x.wrapping_sub(self.min[0]), z.wrapping_sub(self.min[1]));
        // A negative one is past the end as well, unsigned.
        let (i, j) = (i as u32 as usize, j as u32 as usize);
        if i >= self.side[0] || j >= self.side[1] {
            return work_out();
        }
        let slot = &words[j * self.side[0] + i];
        let word = slot.load(Ordering::Relaxed);
        if word != 0 {
            return unpack(word);
        }
        let made = work_out();
        slot.store(pack(made), Ordering::Relaxed);
        made
    }

    /// How many columns were worked out.
    #[cfg(test)]
    pub(super) fn worked_out(&self) -> usize {
        self.words
            .iter()
            .filter(|w| w.load(Ordering::Relaxed) != 0)
            .count()
    }
}

impl Ground {
    /// The ground in one word, never 0. From the low bits: the height (24 bits; the
    /// surface is its whole blocks), the water's height (16) and whether there is
    /// water, its fill (5) and flow (4), the cover (2), whether it is a dry bed, and bit
    /// 63 always set.
    fn packed(self) -> u64 {
        debug_assert_eq!(self.surface, SEA_LEVEL + self.height.div_euclid(256));
        debug_assert!(self.height.abs() < 1 << 23, "a height of {}", self.height);
        let water = match self.water {
            Some(y) => 1 << 16 | u64::from(y as i16 as u16),
            None => 0,
        };
        1 << 63
            | u64::from(self.dry_bed) << 52
            | (self.cover as u64) << 50
            | u64::from(self.flow) << 46
            | u64::from(self.fill16) << 41
            | water << 24
            | u64::from(self.height as u32 & 0xff_ffff)
    }

    /// [`packed`](Self::packed), back.
    fn unpacked(word: u64) -> Self {
        // The sign is the 24 bits' highest.
        let height = ((word as u32) << 8) as i32 >> 8;
        Self {
            surface: SEA_LEVEL + height.div_euclid(256),
            height,
            water: (word >> 40 & 1 == 1).then(|| i32::from((word >> 24) as u16 as i16)),
            fill16: (word >> 41 & 0x1f) as u8,
            flow: (word >> 46 & 0xf) as u8,
            dry_bed: word >> 52 & 1 == 1,
            cover: Cover::from_u8((word >> 50 & 3) as u8),
        }
    }
}

impl std::fmt::Debug for Columns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [w, h] = self.side;
        write!(f, "Columns({w} x {h} from {:?})", self.min)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tests::worlds, Cover, WorldGen, PIT_FLOOR_SEARCH, SEA_LEVEL, SURFACE_MAX};
    use super::*;

    /// And the ground of a column by itself.
    #[test]
    fn a_ground_survives_its_packing() {
        const DEEP: i32 = 1 << 23;
        let covers = [Cover::Land, Cover::Bench, Cover::Bare, Cover::Steep];
        let (mut words, mut made) = (std::collections::HashSet::new(), 0);
        for height in [1 - DEEP, -257, -256, -1, 0, 1, 255, 256, DEEP - 1] {
            for water in [
                None,
                Some(-40),
                Some(-1),
                Some(0),
                Some(SEA_LEVEL),
                Some(900),
            ] {
                for (fill16, flow) in [(0, 0), (16, 0), (16, 8), (3, 5)] {
                    for (dry_bed, cover) in covers.iter().flat_map(|&c| [(false, c), (true, c)]) {
                        let ground = Ground {
                            surface: SEA_LEVEL + height.div_euclid(256),
                            height,
                            water,
                            fill16,
                            flow,
                            dry_bed,
                            cover,
                        };
                        let word = ground.packed();
                        assert_ne!(word, 0, "{ground:?}");
                        assert_eq!(Ground::unpacked(word), ground);
                        words.insert(word);
                        made += 1;
                    }
                }
            }
        }
        assert_eq!(words.len(), made, "two grounds in one word");
    }

    /// A column comes out of its word as it went in: the deepest and the
    /// highest the world makes, dry and under water, on both sides of zero,
    /// with a river's fill and flow, in every cover.
    #[test]
    fn a_column_survives_its_packing() {
        let (lo, hi) = WorldGen::surface_range();
        assert_eq!(hi, SEA_LEVEL + SURFACE_MAX);
        let mut words = std::collections::HashSet::new();
        for surface in [lo, -1, 0, 1, SEA_LEVEL, hi] {
            for top in [lo - PIT_FLOOR_SEARCH, -1, 0, surface] {
                for water_top in [None, Some(lo), Some(-1), Some(0), Some(SEA_LEVEL), Some(hi)] {
                    // A river's flow is a compass point, 0 to 8, in 4 bits.
                    for (fill16, flow) in [(0u8, 0u8), (16, 0), (7, 8), (16, 15)] {
                        for cover in [Cover::Land, Cover::Bench, Cover::Bare] {
                            let column = Column {
                                surface,
                                top,
                                water_top,
                                fill16,
                                flow,
                                cover,
                            };
                            assert_ne!(column.packed(), 0, "{column:?} reads as not asked");
                            assert_eq!(Column::unpacked(column.packed()), column);
                            words.insert((
                                column.packed(),
                                (surface, top, water_top, fill16, flow, cover),
                            ));
                        }
                    }
                }
            }
        }
        let distinct: std::collections::HashSet<u64> = words.iter().map(|w| w.0).collect();
        assert_eq!(distinct.len(), words.len(), "two columns share a word");
    }

    /// Inside the area a column is worked out once and then read; outside it,
    /// right beside every edge, it is worked out every time and never taken
    /// for a column inside.
    #[test]
    fn a_column_is_worked_out_once_inside_the_area_only() {
        let (min, max) = ([-7, 12], [4, 20]);
        let columns = Columns::over(min, max);
        let calls = std::cell::Cell::new(0);
        let ask = |x: i32, z: i32| {
            columns.get(x, z, || {
                calls.set(calls.get() + 1);
                Column::whole(1000 * x + z)
            })
        };
        let inside =
            |x: i32, z: i32| (min[0]..=max[0]).contains(&x) && (min[1]..=max[1]).contains(&z);
        for round in 0..2 {
            for z in min[1] - 2..=max[1] + 2 {
                for x in min[0] - 2..=max[0] + 2 {
                    let before = calls.get();
                    assert_eq!(ask(x, z), Column::whole(1000 * x + z), "({x}, {z})");
                    let worked_out = calls.get() - before;
                    let expected = usize::from(round == 0 || !inside(x, z));
                    assert_eq!(worked_out, expected, "({x}, {z}), round {round}");
                }
            }
        }
        assert_eq!(columns.worked_out(), 12 * 9);
    }

    /// A generator that remembers gives every column a plain one gives, the
    /// first time and the second, inside its area and outside it.
    #[test]
    fn a_remembering_generator_gives_the_columns_of_a_plain_one() {
        for (name, gen) in worlds() {
            let remembering = gen.tiled([100, -200], [180, -120]).remembering();
            assert_eq!(remembering.columns_worked_out(), Some(0), "{name}");
            for _ in 0..2 {
                for z in (-230..-90).step_by(7) {
                    for x in (70..210).step_by(5) {
                        assert_eq!(remembering.column(x, z), gen.column(x, z), "{name} {x},{z}");
                    }
                }
            }
            assert!(remembering.columns_worked_out() > Some(100), "{name}");
            // An area inside shares the memory; one outside has its own.
            let inner = remembering.tiled([120, -180], [140, -160]).remembering();
            assert_eq!(inner.columns_worked_out(), remembering.columns_worked_out());
            let other = remembering.tiled([1000, 1000], [1020, 1020]).remembering();
            assert_eq!(other.columns_worked_out(), Some(0), "{name}");
        }
    }
}
