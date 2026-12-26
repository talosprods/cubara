//! Light: how much of it reaches a cell, from the sky and from lamps
//! (`docs/LIGHT.md` §4 and §5.3).
//!
//! It is two whole numbers a cell, 0 to [`MAX_LIGHT`], and both follow from the
//! blocks alone:
//!
//! ```text
//! L(p) = source(p)                                         where p is opaque
//! L(p) = max(source(p), L(n) - 1 for the six n beside p)   everywhere else
//! ```
//!
//! For daylight a source is 15 in every cell above the top of its column, the
//! highest block there that is not [`LightPass::Clear`]; for lamps it is the
//! light the block gives. Under the leaves of a wood it can be [`UNDER_LEAVES`] all the way
//! down ([`LightInput::set_leaves`]). Every step costs a level, so there is exactly one
//! answer, whoever asks and in whatever order (§4.1 has the proof). That is why
//! nothing here mends an old answer after an edit, which is where a lamp that is
//! gone leaves light behind: the answer is made from nothing each time.
//!
//! **It can afford to, since it steps 48 cells at once.** [`LightInput`] holds
//! one bit a cell of the 27 chunks round the one asked for, and a round of
//! [`solve`] moves all the light of a row one step on in a dozen operations.
//! There is no bad case: a maze costs what a hall does.
//!
//! No world and no GPU here: `cubara_world::light` fills the box.

use crate::crowns::UNDER_LEAVES;
use crate::registry::LightPass;
use crate::voxel::Chunk;

/// The most light there is: daylight, and the brightest lamp.
pub const MAX_LIGHT: u8 = 15;

/// Cells along a side of what the light of one chunk follows from: the chunk
/// and the 26 round it. Light goes 14 steps and an answer reaches a cell past
/// its chunk, so 46 would do; whole chunks need no shifting.
pub const BOX: usize = 3 * Chunk::SIZE;

/// One bit a cell of the box: word `y * BOX + z`, bit `x`.
pub type Rows = [u64; BOX * BOX];

/// Cells along a side of an answer: the chunk and one cell round it, since a
/// face shows the light of the cell in front of it.
pub const CELLS: usize = Chunk::SIZE + 2;

/// The first cell of the answer along a side of the box.
const EDGE: usize = Chunk::SIZE - 1;

/// A bit for every cell of a chunk: bit `x` of word `y * 16 + z`.
pub type ChunkRows = [u16; Chunk::SIZE * Chunk::SIZE];

/// What the light of one chunk follows from: which cells of the 27 chunks round
/// it light passes through, and where it comes from.
///
/// Cells are counted from the corner of the chunk that is asked for, so its own
/// are 0 to 15 and the box runs from -16 to 31. Made once and filled for one
/// chunk after another, each time from [`clear`](Self::clear) on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightInput {
    open: Rows,
    /// The cells daylight falls into for nothing: those above their column's top.
    sky: Rows,
    /// The cells it falls into through the leaves of a wood, if one stands in the box.
    leaves: Option<Box<Rows>>,
    /// The lamps, a box for each level one of them gives. A box and no list, so
    /// that a lake of lava costs what a torch does.
    lamps: Vec<(u8, Rows)>,
}

impl LightInput {
    /// A box of nothing: every cell open, no daylight and no lamp.
    pub fn new() -> Box<Self> {
        Box::new(Self {
            open: [!0 >> (64 - BOX); BOX * BOX],
            sky: [0; BOX * BOX],
            leaves: None,
            lamps: Vec::new(),
        })
    }

    /// Back to what [`new`](Self::new) gives.
    pub fn clear(&mut self) {
        self.open.fill(!0 >> (64 - BOX));
        self.sky.fill(0);
        self.leaves = None;
        self.lamps.clear();
    }

    /// The box of the lamps that give `level`.
    fn lamps_of(&mut self, level: u8) -> &mut Rows {
        let at = match self.lamps.iter().position(|&(of, _)| of == level) {
            Some(at) => at,
            None => {
                self.lamps.push((level, [0; BOX * BOX]));
                self.lamps.len() - 1
            }
        };
        &mut self.lamps[at].1
    }

    /// These cells of the chunk `at` -- -1, 0 or 1 on each axis from the one
    /// asked for -- are opaque; what is not told stays open.
    pub fn add_opaque(&mut self, at: [i32; 3], cells: &ChunkRows) {
        for (row, bits) in box_rows(at, cells) {
            self.open[row] &= !bits;
        }
    }

    /// These cells of the chunk `at` are lamps that give `level`.
    pub fn add_lamps(&mut self, at: [i32; 3], cells: &ChunkRows, level: u8) {
        let lamps = self.lamps_of(level);
        for (row, bits) in box_rows(at, cells) {
            lamps[row] |= bits;
        }
    }

    /// What one cell is, in place of whatever it was told to be: an edit.
    pub fn set_cell(&mut self, cell: [i32; 3], (pass, emits): (LightPass, u8)) {
        let [x, y, z] = cell.map(|c| (c + Chunk::SIZE as i32) as usize);
        assert!(
            x < BOX && y < BOX && z < BOX,
            "{cell:?} is outside the 27 chunks"
        );
        let (row, bit) = (y * BOX + z, 1u64 << x);
        if pass == LightPass::Opaque {
            self.open[row] &= !bit;
        } else {
            self.open[row] |= bit;
        }
        for (_, lamps) in &mut self.lamps {
            lamps[row] &= !bit;
        }
        if emits > 0 {
            self.lamps_of(emits)[row] |= bit;
        }
    }

    /// Where daylight falls to: `top(x, z)` is the highest cell of that column
    /// that is not [`LightPass::Clear`], in the box or far from it. A column
    /// that has no sky over it says `i32::MAX`.
    pub fn set_tops(&mut self, top: impl Fn(i32, i32) -> i32) {
        let corner = Chunk::SIZE as i32;
        self.sky.fill(0);
        for z in 0..BOX {
            for x in 0..BOX {
                let top = top(x as i32 - corner, z as i32 - corner);
                let first = top.saturating_add(corner + 1).max(0) as usize;
                if first < BOX {
                    self.sky[first * BOX + z] |= 1 << x;
                }
            }
        }
        // Each column says where it starts; every row over that has it too.
        for row in BOX..BOX * BOX {
            self.sky[row] |= self.sky[row - BOX];
        }
    }

    /// Where daylight comes through the leaves of a wood: `falls(x, z)` says of a column
    /// the top of the land under them and the row of the leaf it comes out of. From there it
    /// is [`UNDER_LEAVES`] down to that land, or to the first block in its way, however tall
    /// the trees are. What hangs over the box is in nobody's way: the box does not know it.
    /// Asked when the box knows its blocks.
    pub fn set_leaves(&mut self, falls: impl Fn(i32, i32) -> Option<[i32; 2]>) {
        let corner = Chunk::SIZE as i32;
        let mut leaves: Box<Rows> = Box::new([0; BOX * BOX]);
        let mut land: Box<Rows> = Box::new([0; BOX * BOX]);
        for z in 0..BOX {
            for x in 0..BOX {
                let Some(rows) = falls(x as i32 - corner, z as i32 - corner) else {
                    continue;
                };
                let [bottom, from] = rows.map(|row| (row + corner).min(BOX as i32 - 1));
                if from >= 0 {
                    leaves[from as usize * BOX + z] |= 1 << x;
                }
                if bottom >= 0 {
                    land[bottom as usize * BOX + z] |= 1 << x;
                }
            }
        }
        for row in (0..BOX * BOX).rev() {
            let over = leaves.get(row + BOX).copied().unwrap_or(0);
            leaves[row] = (leaves[row] | over) & self.open[row] & !land[row];
        }
        self.leaves = Some(leaves);
    }

    /// The daylight of the chunk.
    pub fn sky(&self, work: &mut Work) -> Channel {
        let sources = |level: u8| match level {
            MAX_LIGHT => Some(&self.sky),
            UNDER_LEAVES => self.leaves.as_deref(),
            _ => None,
        };
        solve(&self.open, sources, work)
    }

    /// The light of the lamps in the chunk.
    pub fn block(&self, work: &mut Work) -> Channel {
        let sources = |level: u8| {
            let mut lamps = self.lamps.iter();
            lamps.find(|&&(of, _)| of == level).map(|(_, rows)| rows)
        };
        solve(&self.open, sources, work)
    }

    /// Both.
    pub fn solve(&self, work: &mut Work) -> ChunkLight {
        ChunkLight {
            sky: self.sky(work),
            block: self.block(work),
        }
    }
}

/// The words of the box that the chunk `at` has a part of, each with that part
/// of `cells` in its place.
fn box_rows(at: [i32; 3], cells: &ChunkRows) -> impl Iterator<Item = (usize, u64)> + '_ {
    let [x, y, z] = at.map(|c| (c + 1) as usize * Chunk::SIZE);
    assert!(
        x < BOX && y < BOX && z < BOX,
        "{at:?} is not one of the 27 chunks"
    );
    cells.iter().enumerate().map(move |(i, &bits)| {
        let row = (y + i / Chunk::SIZE) * BOX + z + i % Chunk::SIZE;
        (row, u64::from(bits) << x)
    })
}

/// One of the two lights of a chunk: its own cells and one cell round them.
///
/// **It speaks of open cells only**; an opaque one holds 0, whatever light it
/// gives. And it is [`Uniform`](Self::Uniform) whenever it can be, so that two
/// answers for the same blocks are the same light exactly when they are equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Every open cell has this much. A chunk with no open cell says 0.
    Uniform(u8),
    /// Cell `(x, y, z)`, each from -1, is
    /// `((y + 1) * CELLS + z + 1) * CELLS + x + 1`.
    Cells(Box<[u8; CELLS * CELLS * CELLS]>),
}

impl Channel {
    /// The light of an open cell, -1 to 16 on each axis, counted from the
    /// chunk's corner.
    pub fn at(&self, cell: [i32; 3]) -> u8 {
        let [x, y, z] = cell.map(|c| (c + 1) as usize);
        debug_assert!(
            x < CELLS && y < CELLS && z < CELLS,
            "{cell:?} is not a cell of the answer"
        );
        match self {
            Channel::Uniform(light) => *light,
            Channel::Cells(cells) => cells[(y * CELLS + z) * CELLS + x],
        }
    }
}

/// The light of a chunk: what comes from the sky, and what comes from lamps.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChunkLight {
    pub sky: Channel,
    pub block: Channel,
}

/// The room a [`solve`] works in: made once, used for every chunk after it.
pub struct Work {
    /// The cells with the light of this round or more, and of the next.
    lit: Rows,
    next: Rows,
    cells: [u8; CELLS * CELLS * CELLS],
}

impl Work {
    pub fn new() -> Box<Self> {
        Box::new(Self {
            lit: [0; BOX * BOX],
            next: [0; BOX * BOX],
            cells: [0; CELLS * CELLS * CELLS],
        })
    }
}

/// Spread the light of `sources` -- the cells that are a source of exactly that
/// level, if there are any -- through the `open` cells of a box.
///
/// A round a level, from the brightest down. After the round of level `l` the
/// lit cells are those with `l` or more: what was lit, its open neighbours, and
/// the sources of `l`. So a cell's light is the round that first lights it.
///
/// Only what the answer can still be reached from is stepped: light of `l` goes
/// `l - 1` steps more, so each round looks at one cell less on every side. And
/// it stops as soon as nothing can change: when every open cell of the answer
/// has its light, or the light has nowhere to go and no source is left.
pub fn solve<'a>(
    open: &Rows,
    sources: impl Fn(u8) -> Option<&'a Rows>,
    work: &mut Work,
) -> Channel {
    let brightest_under = |level: u8| (1..level).rev().find(|&l| sources(l).is_some());

    // The open cells of the answer without light so far, a word a row.
    let mut dark = [0u32; CELLS * CELLS];
    for (row, dark) in dark.iter_mut().enumerate() {
        *dark = answer_row(open, row);
    }
    let cells: u32 = dark.iter().map(|row| row.count_ones()).sum();
    if cells == 0 {
        return Channel::Uniform(0);
    }

    let light = &mut work.cells;
    let (mut lit, mut next) = (&mut work.lit, &mut work.next);
    light.fill(0);
    lit.fill(0);
    let mut left = cells;
    let mut round = brightest_under(MAX_LIGHT + 1);
    while let Some(level) = round {
        if let Some(rows) = sources(level) {
            for (lit, source) in lit.iter_mut().zip(rows) {
                *lit |= source;
            }
        }
        let mut found = 0;
        for (row, dark) in dark.iter_mut().enumerate() {
            let mut new = answer_row(lit, row) & *dark;
            *dark ^= new;
            found += new.count_ones();
            while new != 0 {
                light[row * CELLS + new.trailing_zeros() as usize] = level;
                new &= new - 1;
            }
        }
        if found == cells {
            return Channel::Uniform(level);
        }
        left -= found;
        if left == 0 {
            break;
        }
        round = if level > 1 && spread(open, lit, next, level as usize - 2) {
            std::mem::swap(&mut lit, &mut next);
            Some(level - 1)
        } else {
            brightest_under(level)
        };
    }
    if left == cells {
        Channel::Uniform(0)
    } else {
        Channel::Cells(Box::new(*light))
    }
}

/// Row `row` of the answer (`y * CELLS + z`), its first cell in bit 0.
#[inline]
fn answer_row(rows: &Rows, row: usize) -> u32 {
    let (y, z) = (EDGE + row / CELLS, EDGE + row % CELLS);
    (rows[y * BOX + z] >> EDGE) as u32 & ((1 << CELLS) - 1)
}

/// One step of light: `next` is what is `lit` and the open cells beside it, on
/// the rows up to `reach` cells from the answer. Says whether that is any more.
///
/// The rows at the edge of the box are read and never written, so no row takes
/// the end of another layer for its neighbour; and a bit stepped off the end of
/// a row finds nothing `open` there.
fn spread(open: &Rows, lit: &Rows, next: &mut Rows, reach: usize) -> bool {
    let (first, rows) = (EDGE - reach, CELLS + 2 * reach);
    let mut more = 0;
    for y in first..first + rows {
        let at = y * BOX + first;
        let here = &lit[at..][..rows];
        let (before, after) = (&lit[at - 1..][..rows], &lit[at + 1..][..rows]);
        let (under, over) = (&lit[at - BOX..][..rows], &lit[at + BOX..][..rows]);
        let open = &open[at..][..rows];
        for (i, next) in next[at..][..rows].iter_mut().enumerate() {
            let sideways = (here[i] << 1) | (here[i] >> 1) | before[i] | after[i];
            let stepped = here[i] | ((sideways | under[i] | over[i]) & open[i]);
            more |= stepped ^ here[i];
            *next = stepped;
        }
    }
    more != 0
}

#[cfg(test)]
mod tests {
    use super::LightPass::{Clear, Dim, Opaque};
    use super::*;

    /// A deterministic stream of numbers (splitmix64), so a failing box can be
    /// made again from its seed.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: i32) -> i32 {
            (self.next() % n as u64) as i32
        }

        fn in_a_hundred(&mut self, share: i32) -> bool {
            self.below(100) < share
        }
    }

    /// A piece of land of `size` blocks with open sky over it: what each cell
    /// does to light, `x` fastest, then `z`, then `y`.
    struct Land {
        size: [i32; 3],
        cells: Vec<(LightPass, u8)>,
    }

    impl Land {
        /// A land made up from `seed`: rock as dense as the seed says, from
        /// nearly none to nearly all, under hills or under the open sky, with
        /// water and leaves in it, corridors through it that a light can go its
        /// whole way down, and lamps from one to a hundred of every level, in
        /// rock and out of it.
        fn random(seed: u64, size: [i32; 3]) -> Self {
            let mut rng = Rng(seed);
            let [sx, sy, sz] = size;
            let mut land = Self {
                size,
                cells: vec![(Clear, 0); (sx * sy * sz) as usize],
            };
            let (rock, dim) = ([3, 15, 40, 60, 97][rng.below(5) as usize], rng.below(12));
            let highest = 1 + rng.below(sy);
            for z in 0..sz {
                for x in 0..sx {
                    for y in 0..highest - rng.below(highest.min(9)) {
                        let kind = if rng.in_a_hundred(rock) {
                            Opaque
                        } else if rng.in_a_hundred(dim) {
                            Dim
                        } else {
                            Clear
                        };
                        *land.cell([x, y, z]) = (kind, 0);
                    }
                }
            }
            for _ in 0..rng.below(20) {
                let mut at = [rng.below(sx), rng.below(sy), rng.below(sz)];
                let along = rng.below(3) as usize;
                for _ in 0..8 + rng.below(40) {
                    *land.cell(at) = (Clear, 0);
                    at[along] = (at[along] + 1) % size[along];
                }
            }
            for _ in 0..[1, 4, 100][rng.below(3) as usize] {
                let at = [rng.below(sx), rng.below(sy), rng.below(sz)];
                let level = 1 + rng.below(MAX_LIGHT as i32) as u8;
                land.cell(at).1 = if rng.in_a_hundred(50) {
                    MAX_LIGHT
                } else {
                    level
                };
            }
            land
        }

        fn index(&self, [x, y, z]: [i32; 3]) -> usize {
            ((y * self.size[2] + z) * self.size[0] + x) as usize
        }

        fn cell(&mut self, at: [i32; 3]) -> &mut (LightPass, u8) {
            let index = self.index(at);
            &mut self.cells[index]
        }

        fn kind(&self, at: [i32; 3]) -> (LightPass, u8) {
            self.cells[self.index(at)]
        }

        /// The highest cell of a column that is not clear; -1 where all are.
        fn top(&self, x: i32, z: i32) -> i32 {
            (0..self.size[1])
                .rev()
                .find(|&y| self.kind([x, y, z]).0 != Clear)
                .unwrap_or(-1)
        }

        /// The box of the chunk whose corner is `corner`, a chunk at a time as
        /// the world fills it.
        fn input(&self, corner: [i32; 3]) -> Box<LightInput> {
            let mut input = LightInput::new();
            let size = Chunk::SIZE as i32;
            let shift = |p: [i32; 3]| std::array::from_fn(|i| corner[i] + p[i]);
            for i in 0..27 {
                let at = [i % 3 - 1, i / 9 - 1, i / 3 % 3 - 1];
                let mut opaque: ChunkRows = [0; Chunk::SIZE * Chunk::SIZE];
                let mut lamps = Vec::new();
                for (row, opaque) in opaque.iter_mut().enumerate() {
                    for x in 0..size {
                        let (y, z) = (row as i32 / size, row as i32 % size);
                        let cell = [at[0] * size + x, at[1] * size + y, at[2] * size + z];
                        let (pass, emits) = self.kind(shift(cell));
                        *opaque |= u16::from(pass == Opaque) << x;
                        if emits > 0 {
                            lamps.push((row, 1u16 << x, emits));
                        }
                    }
                }
                input.add_opaque(at, &opaque);
                for (row, bit, emits) in lamps {
                    let mut one: ChunkRows = [0; Chunk::SIZE * Chunk::SIZE];
                    one[row] = bit;
                    input.add_lamps(at, &one, emits);
                }
            }
            input.set_tops(|x, z| self.top(corner[0] + x, corner[2] + z) - corner[1]);
            input
        }

        /// Daylight and lamplight of every cell by a flood: a lit cell lights
        /// the six beside it one less, the brightest first.
        fn flood(&self) -> [Vec<u8>; 2] {
            let [sx, sy, sz] = self.size;
            let mut lights = [vec![0; self.cells.len()], vec![0; self.cells.len()]];
            for (channel, light) in lights.iter_mut().enumerate() {
                let mut waiting = vec![Vec::new(); MAX_LIGHT as usize + 1];
                for z in 0..sz {
                    for x in 0..sx {
                        let top = self.top(x, z);
                        for y in 0..sy {
                            let source = match channel {
                                0 if y > top => MAX_LIGHT,
                                0 => 0,
                                _ => self.kind([x, y, z]).1,
                            };
                            light[self.index([x, y, z])] = source;
                            if source > 0 {
                                waiting[source as usize].push([x, y, z]);
                            }
                        }
                    }
                }
                for level in (2..=MAX_LIGHT).rev() {
                    for [x, y, z] in std::mem::take(&mut waiting[level as usize]) {
                        if light[self.index([x, y, z])] != level {
                            continue;
                        }
                        for beside in [
                            [x - 1, y, z],
                            [x + 1, y, z],
                            [x, y - 1, z],
                            [x, y + 1, z],
                            [x, y, z - 1],
                            [x, y, z + 1],
                        ] {
                            if !(0..3).all(|i| (0..self.size[i]).contains(&beside[i])) {
                                continue;
                            }
                            let at = self.index(beside);
                            if self.cells[at].0 != Opaque && light[at] < level - 1 {
                                light[at] = level - 1;
                                waiting[level as usize - 1].push(beside);
                            }
                        }
                    }
                }
            }
            lights
        }
    }

    /// Every cell of a chunk.
    const ALL: ChunkRows = [u16::MAX; Chunk::SIZE * Chunk::SIZE];
    const CUBE: [i32; 3] = [BOX as i32; 3];
    const MIDDLE: [i32; 3] = [Chunk::SIZE as i32; 3];

    /// Every cell of an answer.
    fn answer_cells() -> impl Iterator<Item = [i32; 3]> {
        let side = -1..CELLS as i32 - 1;
        side.clone().flat_map(move |y| {
            let side = side.clone();
            side.clone()
                .flat_map(move |z| side.clone().map(move |x| [x, y, z]))
        })
    }

    /// Light is right if and only if every cell obeys its own line of the rule
    /// (§4.1), so this checks an answer with no second solver.
    #[test]
    fn every_cell_obeys_its_own_line() {
        let mut work = Work::new();
        let mut seen = [[0u32; 16]; 2];
        for seed in 0..60 {
            let land = Land::random(seed, CUBE);
            let light = land.input(MIDDLE).solve(&mut work);
            let kind = |p: [i32; 3]| land.kind(p.map(|c| c + MIDDLE[0]));
            let inside = |c: &i32| (0..Chunk::SIZE as i32).contains(c);
            for [x, y, z] in answer_cells().filter(|p| p.iter().all(inside)) {
                if kind([x, y, z]).0 == Opaque {
                    continue;
                }
                let sun = y + MIDDLE[1] > land.top(x + MIDDLE[0], z + MIDDLE[2]);
                let sources = [if sun { MAX_LIGHT } else { 0 }, kind([x, y, z]).1];
                for (i, channel) in [&light.sky, &light.block].into_iter().enumerate() {
                    let of = |beside: [i32; 3]| match kind(beside) {
                        (Opaque, _) if i == 0 => 0,
                        (Opaque, emits) => emits,
                        _ => channel.at(beside),
                    };
                    let line = [
                        of([x - 1, y, z]),
                        of([x + 1, y, z]),
                        of([x, y - 1, z]),
                        of([x, y + 1, z]),
                        of([x, y, z - 1]),
                        of([x, y, z + 1]),
                    ]
                    .into_iter()
                    .fold(sources[i], |most, n| most.max(n.saturating_sub(1)));
                    let found = channel.at([x, y, z]);
                    assert_eq!(found, line, "land {seed}, light {i}, cell {:?}", [x, y, z]);
                    seen[i][found as usize] += 1;
                }
            }
        }
        // A test of dark cells only, or of lit ones only, would show nothing.
        assert!(
            seen.iter().flatten().all(|&cells| cells > 0),
            "a level these lands never have: {seen:?}"
        );
    }

    /// Against a plain flood over the same land, cell for cell: a mistake the
    /// solver and the rule's own check could share is not in it. And the value
    /// is the shortest there is, or equal light would not be an equal value.
    #[test]
    fn the_solver_is_the_flood_fill() {
        let mut work = Work::new();
        let (mut uniform, mut mixed) = (0, 0);
        for seed in 100..140 {
            let land = Land::random(seed, CUBE);
            let light = land.input(MIDDLE).solve(&mut work);
            let floods = land.flood();
            for (channel, flood) in [&light.sky, &light.block].into_iter().zip(&floods) {
                let mut levels = std::collections::BTreeSet::new();
                for cell in answer_cells() {
                    let at = cell.map(|c| c + MIDDLE[0]);
                    let found = channel.at(cell);
                    if land.kind(at).0 == Opaque {
                        assert!(
                            matches!(channel, Channel::Uniform(_)) || found == 0,
                            "land {seed}: rock at {cell:?} says {found}"
                        );
                        continue;
                    }
                    let expected = flood[land.index(at)];
                    assert_eq!(found, expected, "land {seed}, cell {cell:?}");
                    levels.insert(found);
                }
                match channel {
                    Channel::Uniform(light) => {
                        uniform += 1;
                        assert!(levels.iter().all(|level| level == light));
                        assert!(!levels.is_empty() || *light == 0, "no open cell is 0");
                    }
                    Channel::Cells(_) => {
                        mixed += 1;
                        assert!(levels.len() > 1, "land {seed}: one level, told as many");
                    }
                }
            }
        }
        assert!(uniform > 2 && mixed > 30, "{uniform} uniform, {mixed} not");
    }

    /// Two chunks side by side, along each axis, say the same of the cells both
    /// of them answer for: nothing outside a box can reach its answer.
    #[test]
    fn neighbours_agree_on_shared_cells() {
        let mut work = Work::new();
        let size = Chunk::SIZE as i32;
        let mut faint = 0;
        for seed in 200..290 {
            let axis = seed as usize % 3;
            let mut long = CUBE;
            long[axis] += size;
            let land = Land::random(seed, long);
            let mut corner = MIDDLE;
            let here = land.input(corner).solve(&mut work);
            corner[axis] += size;
            let there = land.input(corner).solve(&mut work);
            for cell in answer_cells().filter(|cell| cell[axis] >= size - 1) {
                if land.kind(cell.map(|c| c + size)).0 == Opaque {
                    continue;
                }
                let mut other = cell;
                other[axis] -= size;
                for (a, b) in [(&here.sky, &there.sky), (&here.block, &there.block)] {
                    assert_eq!(a.at(cell), b.at(other), "land {seed}, cell {cell:?}");
                    // Light at the end of its way: what a short box loses first.
                    faint += u32::from(a.at(cell) == 1);
                }
            }
        }
        assert!(
            faint > 100,
            "only {faint} cells at the end of a light's way"
        );
    }

    /// Out in the open a lamp fades a level a step, along the axes added up, and
    /// it makes no difference to the rest that the block itself is rock.
    #[test]
    fn a_lamp_fades_a_level_a_step() {
        for (pass, emits) in [(Clear, 14), (Opaque, 13), (Clear, 1)] {
            let mut input = LightInput::new();
            input.set_cell([-1, 3, 5], (pass, emits));
            input.set_tops(|_, _| i32::MAX);
            let light = input.solve(&mut Work::new());
            assert_eq!(light.sky, Channel::Uniform(0), "there is no sky here");
            for [x, y, z] in answer_cells() {
                let steps = (x + 1).abs() + (y - 3).abs() + (z - 5).abs();
                let own = pass == Opaque && steps == 0;
                let expected = if own { 0 } else { emits as i32 - steps };
                assert_eq!(
                    light.block.at([x, y, z]) as i32,
                    expected.max(0),
                    "{pass:?} of {emits}, {steps} steps away"
                );
            }
        }
    }

    /// Daylight falls to the top of its column for nothing, and from there on
    /// down it is a level a block: a lake is darker each block, a shaft is not.
    #[test]
    fn daylight_falls_for_nothing_to_the_first_block_that_is_not_clear() {
        let mut lake = LightInput::new();
        lake.set_tops(|_, _| 9);
        let light = lake.solve(&mut Work::new());
        for [x, y, z] in answer_cells() {
            let expected = if y > 9 { 15 } else { 14 - (9 - y) };
            assert_eq!(light.sky.at([x, y, z]) as i32, expected, "row {y}");
        }

        // Rock but for a shaft one block wide, open to the sky; then a lid far
        // over it. What is in the shaft is a source, so nothing stays behind.
        let mut shaft = LightInput::new();
        for i in 0..27 {
            let at = [i % 3 - 1, i / 9 - 1, i / 3 % 3 - 1];
            shaft.add_opaque(at, &ALL);
        }
        for y in -16..32 {
            shaft.set_cell([4, y, 4], (Clear, 0));
        }
        shaft.set_tops(|x, z| if (x, z) == (4, 4) { -40 } else { 31 });
        let mut work = Work::new();
        assert_eq!(shaft.sky(&mut work), Channel::Uniform(15));
        shaft.set_tops(|_, _| 500);
        assert_eq!(shaft.sky(&mut work), Channel::Uniform(0));
    }

    /// **At the foot of a tall tree it is as light as right under its crown**: the daylight
    /// its leaves let through falls to the land, or to the first block in its way, and into
    /// no cave under land that is higher than the box.
    #[test]
    fn daylight_falls_through_leaves_to_the_land() {
        let mut work = Work::new();
        let mut wood = LightInput::new();
        wood.set_tops(|_, _| 30);
        assert_eq!(
            wood.sky(&mut work),
            Channel::Uniform(0),
            "too far from the sky"
        );
        for from in [28, 200] {
            wood.set_leaves(|_, _| Some([-1, from]));
            let light = wood.sky(&mut work);
            assert_eq!(light.at([5, 0, 5]), UNDER_LEAVES, "on the land");
            assert_eq!(light.at([5, -1, 5]), UNDER_LEAVES - 1, "in a lake");
        }
        wood.set_cell([5, 10, 5], (Opaque, 0));
        wood.set_leaves(|_, _| Some([-1, 28]));
        let light = wood.sky(&mut work);
        let column = [11, 9, 0].map(|y| light.at([5, y, 5]));
        assert_eq!(column, [UNDER_LEAVES, UNDER_LEAVES - 1, UNDER_LEAVES - 1]);
        for land in [30, 31, 40] {
            wood.set_leaves(|_, _| Some([land, 60]));
            assert_eq!(wood.sky(&mut work), Channel::Uniform(0), "under {land}");
        }
        wood.set_leaves(|_, _| None);
        assert_eq!(wood.sky(&mut work), Channel::Uniform(0));
    }

    /// The box is the same whether it is told a chunk at a time or a cell at a
    /// time, a cell is what it was told to be last, and what the box held for
    /// the chunk before is gone.
    #[test]
    fn a_box_is_what_it_was_told_last() {
        let mut used = Land::random(1, CUBE).input(MIDDLE);
        used.clear();
        assert!(used == LightInput::new(), "something stayed behind");

        let kinds = [(Opaque, 0), (Clear, 0), (Dim, 0), (Opaque, 13), (Clear, 15)];
        let mut by_chunk = LightInput::new();
        let mut by_cell = LightInput::new();
        let size = Chunk::SIZE as i32;
        for (i, (pass, emits)) in kinds.into_iter().enumerate() {
            let at = [[-1, 0, 1], [1, 1, 1], [0, 0, 0], [1, -1, 0], [0, 1, -1]][i];
            if pass == Opaque {
                by_chunk.add_opaque(at, &ALL);
            }
            if emits > 0 {
                by_chunk.add_lamps(at, &ALL, emits);
            }
            for cell in 0..size.pow(3) {
                let cell = [cell % size, cell / size % size, cell / size / size];
                let cell = std::array::from_fn(|i| cell[i] + at[i] * size);
                by_cell.set_cell(cell, (Opaque, 7));
                by_cell.set_cell(cell, (pass, emits));
            }
        }
        let mut work = Work::new();
        assert!(by_chunk.open == by_cell.open, "other cells are open");
        let light = by_chunk.block(&mut work);
        assert_eq!(light, by_cell.block(&mut work));
        assert_ne!(light, Channel::Uniform(0), "no lamp was in reach");
    }

    /// What a [`Work`] was used for before is no part of an answer.
    #[test]
    fn a_used_work_space_changes_nothing() {
        let mut used = Work::new();
        for seed in 300..330 {
            let input = Land::random(seed, CUBE).input(MIDDLE);
            let fresh = input.solve(&mut Work::new());
            assert_eq!(input.solve(&mut used), fresh, "land {seed}");
        }
    }
}
