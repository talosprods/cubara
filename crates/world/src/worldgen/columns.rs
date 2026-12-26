//! The columns one job asks for, and the trees over them, each worked out once.

use super::biome::BiomeId;
use super::trees::{Oak, TreeSet};
use super::{Chunk, Column};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;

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
///
/// **The trees too**, a chunk column at a time: the blocks past a node's border are
/// asked for one by one, some hundreds of them, and each has to know what stands there.
pub(super) struct Columns {
    min: [i32; 2],
    side: [usize; 2],
    /// Of every how many blocks along both axes a column is kept, as a power of two.
    apart: u32,
    /// [`Column::packed`], row by row (`z` outer); 0 for one not asked yet.
    words: Vec<AtomicU64>,
    /// In the same order one more than the number of its biome: a node asks that of a column
    /// for its top and for every side that shows. 0 for one not asked yet; empty in a world
    /// without biomes.
    lands: Vec<AtomicU8>,
    /// The first chunk column the area touches, how many stand along `x`, and per chunk
    /// column the trees that reach it, of which oak.
    first_chunk: [i32; 2],
    chunks: usize,
    trees: Vec<OnceLock<Box<(Oak, TreeSet)>>>,
}

/// The chunk column a column stands in.
pub(super) fn chunk_of(column: [i32; 2]) -> [i32; 2] {
    column.map(|v| v.div_euclid(Chunk::SIZE as i32))
}

impl Columns {
    /// Nothing yet, for the columns of `[min, max]` (blocks, inclusive) of a world with
    /// `biomes` or without.
    pub(super) fn over(min: [i32; 2], max: [i32; 2], biomes: bool) -> Self {
        let side = [0, 1].map(|k| (max[k] - min[k] + 1) as usize);
        let lands = if biomes { side[0] * side[1] } else { 0 };
        let (first_chunk, last) = (chunk_of(min), chunk_of(max));
        let chunks = [0, 1].map(|k| (last[k] - first_chunk[k] + 1) as usize);
        Self {
            min,
            side,
            apart: 0,
            words: (0..side[0] * side[1]).map(|_| AtomicU64::new(0)).collect(),
            lands: (0..lands).map(|_| AtomicU8::new(0)).collect(),
            first_chunk,
            chunks: chunks[0],
            trees: (0..chunks[0] * chunks[1])
                .map(|_| OnceLock::new())
                .collect(),
        }
    }

    /// Nothing yet, for the columns the wide quads of a far patch are judged on: of `[min,
    /// max]` one in every `step` blocks both ways, the first `lead` past a multiple of it
    /// (`WorldGen::sampling`). It keeps no trees.
    pub(super) fn of_quads(min: [i32; 2], max: [i32; 2], [step, lead]: [i32; 2]) -> Self {
        debug_assert!(step.count_ones() == 1, "{step} blocks apart");
        let first = min.map(|v| v.div_euclid(step) * step + lead);
        let side = [0, 1].map(|k| ((max[k] - first[k]).max(0) / step + 1) as usize);
        Self {
            min: first,
            side,
            apart: step.trailing_zeros(),
            words: (0..side[0] * side[1]).map(|_| AtomicU64::new(0)).collect(),
            first_chunk: [0; 2],
            chunks: 0,
            trees: Vec::new(),
            lands: Default::default(),
        }
    }

    /// Where the column `(x, z)` is kept, for one of those kept.
    #[inline]
    fn slot(&self, x: i32, z: i32) -> Option<usize> {
        let (i, j) = (x.wrapping_sub(self.min[0]), z.wrapping_sub(self.min[1]));
        // One that lies between those kept has a bit in the part that goes, and is at the end.
        let (i, j) = (i.rotate_right(self.apart), j.rotate_right(self.apart));
        // A negative one is past the end as well, unsigned.
        let (i, j) = (i as u32 as usize, j as u32 as usize);
        (i < self.side[0] && j < self.side[1]).then_some(j * self.side[0] + i)
    }

    /// The biome of the column `(x, z)`, from `ask` the first time; every time, for one
    /// outside the area.
    #[inline]
    pub(super) fn land(&self, x: i32, z: i32, ask: impl FnOnce() -> BiomeId) -> BiomeId {
        let Some(slot) = self.slot(x, z).and_then(|i| self.lands.get(i)) else {
            return ask();
        };
        match slot.load(Ordering::Relaxed) {
            0 => {
                let land = ask();
                slot.store(land.0 + 1, Ordering::Relaxed);
                land
            }
            kept => BiomeId(kept - 1),
        }
    }

    /// The trees that reach the chunk column, from `work_out` the first time they are
    /// asked for; `None` for one outside the area, or of another oak than the first time.
    pub(super) fn trees(
        &self,
        chunk: [i32; 2],
        oak: Oak,
        work_out: impl FnOnce() -> TreeSet,
    ) -> Option<&TreeSet> {
        let [i, j] = [0, 1].map(|k| usize::try_from(chunk[k] - self.first_chunk[k]).ok());
        let i = i.filter(|&i| i < self.chunks)?;
        let slot = self.trees.get(j? * self.chunks + i)?;
        let (of, trees) = &**slot.get_or_init(|| Box::new((oak, work_out())));
        (*of == oak).then_some(trees)
    }

    /// The column at `(x, z)`, from `work_out` the first time it is asked for;
    /// every time, for one outside the area.
    #[inline]
    pub(super) fn get(&self, x: i32, z: i32, work_out: impl FnOnce() -> Column) -> Column {
        let Some(slot) = self.slot(x, z).map(|i| &self.words[i]) else {
            return work_out();
        };
        let word = slot.load(Ordering::Relaxed);
        if word != 0 {
            return Column::unpacked(word);
        }
        let column = work_out();
        slot.store(column.packed(), Ordering::Relaxed);
        column
    }

    /// How many columns were worked out.
    #[cfg(test)]
    pub(super) fn worked_out(&self) -> usize {
        self.words
            .iter()
            .filter(|w| w.load(Ordering::Relaxed) != 0)
            .count()
    }

    /// Of how many chunk columns the trees were.
    #[cfg(test)]
    pub(super) fn trees_worked_out(&self) -> usize {
        self.trees.iter().filter(|t| t.get().is_some()).count()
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

    /// A column comes out of its word as it went in: the deepest and the
    /// highest the world makes, dry, under water and holding water back, on both sides of
    /// zero, with a river's fill and flow, in every cover.
    #[test]
    fn a_column_survives_its_packing() {
        let (lo, hi) = WorldGen::surface_range();
        assert_eq!(hi, SEA_LEVEL + SURFACE_MAX);
        let mut words = std::collections::HashSet::new();
        for surface in [lo, -1, 0, 1, SEA_LEVEL, hi] {
            for top in [lo - PIT_FLOOR_SEARCH, -1, 0, surface] {
                let heights = [lo, -1, 0, SEA_LEVEL, hi];
                let wet = heights.map(|y| (Some(y), None));
                let banks = heights.map(|y| (None, Some(y)));
                for (water_top, bank) in wet.into_iter().chain(banks).chain([(None, None)]) {
                    // A river's flow is a compass point, 0 to 8, in 4 bits.
                    for (fill16, flow) in [(0u8, 0u8), (16, 0), (7, 8), (16, 15)] {
                        for cover in (0..9).map(Cover::from_u8) {
                            let column = Column {
                                surface,
                                top,
                                water_top,
                                fill16,
                                flow,
                                cover,
                                bank,
                            };
                            assert_ne!(column.packed(), 0, "{column:?} reads as not asked");
                            assert_eq!(Column::unpacked(column.packed()), column);
                            words.insert((
                                column.packed(),
                                (surface, top, water_top, fill16, flow, cover, bank),
                            ));
                        }
                    }
                }
            }
        }
        let distinct: std::collections::HashSet<u64> = words.iter().map(|w| w.0).collect();
        assert_eq!(distinct.len(), words.len(), "two columns share a word");
    }

    /// Inside the area a column is worked out once and then read, and so is its land;
    /// outside it, right beside every edge, it is worked out every time and never taken
    /// for a column inside.
    #[test]
    fn a_column_is_worked_out_once_inside_the_area_only() {
        let (min, max) = ([-7, 12], [4, 20]);
        let columns = Columns::over(min, max, true);
        let calls = std::cell::Cell::new(0);
        let lands = std::cell::Cell::new(0);
        let land = |x: i32, z: i32| BiomeId((x * 7 + z).rem_euclid(9) as u8);
        let ask_land = |x: i32, z: i32| {
            columns.land(x, z, || {
                lands.set(lands.get() + 1);
                land(x, z)
            })
        };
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
                    let before = lands.get();
                    assert_eq!(ask_land(x, z), land(x, z), "({x}, {z})");
                    assert_eq!(lands.get() - before, expected, "({x}, {z}), round {round}");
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

    /// Of the columns the wide quads of a far patch are judged on each is worked out once
    /// and then read; the ones between them, and those past the area, are worked out every
    /// time and never taken for one of them.
    #[test]
    fn a_far_patch_keeps_the_columns_of_its_quads_only() {
        let (min, max) = ([-70, 30], [61, 95]);
        // Another height for each of the 106 rows asked, all within a column's 16 bits.
        let of = |x: i32, z: i32| Column::whole(106 * x + z);
        for [step, lead] in [[8, 3], [16, 7], [2, 0]] {
            let columns = Columns::of_quads(min, max, [step, lead]);
            let calls = std::cell::Cell::new(0);
            let ask = |x: i32, z: i32| {
                columns.get(x, z, || {
                    calls.set(calls.get() + 1);
                    of(x, z)
                })
            };
            for round in 0..2 {
                for z in min[1] - 20..=max[1] + 20 {
                    for x in min[0] - 20..=max[0] + 20 {
                        let before = calls.get();
                        assert_eq!(ask(x, z), of(x, z), "({x}, {z})");
                        let of_a_quad = [x, z].iter().all(|v| v.rem_euclid(step) == lead);
                        let within =
                            (min[0]..=max[0]).contains(&x) && (min[1]..=max[1]).contains(&z);
                        if round == 1 && of_a_quad && within {
                            assert_eq!(calls.get(), before, "({x}, {z}) twice, {step} apart");
                        }
                        if !of_a_quad {
                            assert_eq!(calls.get(), before + 1, "({x}, {z}), {step} apart");
                        }
                    }
                }
            }
        }
    }
}
