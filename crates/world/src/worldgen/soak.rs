//! **Wet ground** (`docs/BIOMES.md` §5): what the water beside a column makes of the humidity
//! its land goes by. One rule gives a desert's river its green strip, an oasis its ring and a
//! wet lowland its swamp.
//!
//! **Only water that is there**: a line that holds water and a lake that is not dry. A dry
//! bed wets nothing, nor does the sea or a closed basin: their water is salt.
//!
//! **It is the land as it was made.** The waters are the maps' own, read from the lines and
//! the lakes a job has asked for already ([`Reach`]); what a player digs or pours changes no
//! biome. Of every water in reach the one that gives a column the most counts, so what a
//! column gets does not step where one river ends and the next begins.

use std::sync::OnceLock;

use super::flats::FLAT;
use super::map::lakes::{Lake, LAKE_REACH};
use super::river_ground::{bank, Reach, BANK_RISE, PAD, SUB};

/// Wholly soaked ground, in the unit a column's soak is counted in: fine enough that the
/// edge of the wet ground has no loose columns (as [`FINE`](super::biome::FINE) is).
pub(super) const WHOLE: i32 = 1 << 16;
/// How much of the soak every block takes that the ground stands over the water.
/// PROVISIONAL.
pub const PER_BLOCK_UP: f64 = 0.1;
/// No ground this many blocks over its water gets anything of it.
pub(super) const HIGHEST_WET: i32 = (1.0 / PER_BLOCK_UP) as i32 + 1;
/// How far a river wets its banks: so many blocks, and so many more for every block of half
/// its width. PROVISIONAL.
pub const RIVER_REACH: [f64; 2] = [40.0, 10.0];
/// The same for a lake, by its radius. PROVISIONAL.
pub const LAKE_SOAKS: [f64; 2] = [64.0, 1.0];
/// The farthest any water wets the ground ([`PAD`] at most: no line farther off is known).
/// PROVISIONAL.
pub const REACH_MOST: f64 = 240.0;
/// **How a swamp comes to be a place and not a seam along a brook**: where the air is wetter
/// than the first of these, per-mille, water reaches farther, by up to the third in blocks,
/// all of it from the second on. PROVISIONAL.
pub const BOG: (i32, i32, f64) = (700, 900, 200.0);
/// The humidity of soaked ground, per-mille: that of a wood, and on flat land in air wetter
/// than the second number three more for each per-mille over it. PROVISIONAL.
pub const SOAKED: (i64, i64, i64) = (1000, 600, 3);
/// How far bays and tongues move the edge of the wet ground, as a share of its reach: most
/// in the middle, nothing at the water and at the end of the reach. Under a quarter, or
/// ground farther off could be the wetter. PROVISIONAL.
pub const RAGGED: f64 = 0.24;
/// The value of [`Air::patch`](super::biome::Air::patch) at which a bay is as deep as it
/// gets.
const RAGGED_AT: f64 = 220.0;
/// Cells a side of the lists of a [`Soaks`], at most (and one or two more).
const CELLS: i32 = 32;
/// The farthest a column can ask for water beside it ([`Soaks::is_within`]), blocks.
pub(super) const BESIDE: f64 = 12.0;

const _: () = assert!(REACH_MOST <= PAD && RAGGED < 0.25);

/// A stretch of river that holds water, as the ground beside it sees it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stretch {
    pub at: [f64; 2],
    /// The way it runs, a unit vector, and how far.
    pub way: [f64; 2],
    pub len: f64,
    /// How high its water stands where it begins, blocks above the sea, and how much it
    /// falls in a block.
    pub level: f64,
    pub fall: f64,
    /// Half its width.
    pub half: f64,
    /// How far from it its bank rises slowly.
    pub slow: f64,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    River(Stretch),
    Lake(Lake, f64),
}

#[derive(Clone, Copy, Debug)]
struct Water {
    kind: Kind,
    /// How far from its edge it wets the ground.
    reach: f64,
}

/// How one water lies to a column: how far off its edge, how far it wets the ground, how
/// many blocks the ground stands over it, and whether it is a lake's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lies {
    pub off: f64,
    pub reach: f64,
    pub up: f64,
    pub lake: bool,
}

impl Lies {
    /// How soaked the ground is, 0 to 1: slowly less at first and faster the farther from
    /// the water, as the water in the ground lies. `ragged` (-1 to 1) moves the edge out
    /// into a tongue or in to a bay.
    pub fn soaks(self, ragged: f64) -> f64 {
        if self.off >= self.reach {
            return 0.0;
        }
        let far = self.off.max(0.0) / self.reach;
        (1.0 - lost(far, ragged) - PER_BLOCK_UP * self.up.max(0.0)).max(0.0)
    }
}

/// How much of its soak water has lost `far` of its reach away from it (0 to 1), where the
/// edge of the wet ground is as `ragged` as [`Lies::soaks`] says. More with every step.
fn lost(far: f64, ragged: f64) -> f64 {
    let far = far - RAGGED * ragged * 4.0 * far * (1.0 - far);
    far * far
}

/// A soak of 0 to 1 as it is counted, of [`WHOLE`].
pub(super) fn counted(soak: f64) -> i32 {
    (soak * f64::from(WHOLE)).round() as i32
}

/// How ragged the edge is at a place whose patches' value is `patch`.
pub(super) fn ragged(patch: i32) -> f64 {
    (f64::from(patch) / RAGGED_AT).clamp(-1.0, 1.0)
}

/// How far water of a `size` wets the ground where the air's humidity is `wet`.
fn reach_of([least, more]: [f64; 2], size: f64, wet: i32) -> f64 {
    let (from, to, farther) = BOG;
    let bog = f64::from((wet - from).clamp(0, to - from)) / f64::from(to - from);
    (least + more * size + farther * bog).min(REACH_MOST)
}

/// How one water lies to a place, whatever the ground there: how far off its edge, how far it
/// wets the ground, how high its water stands and, of a river, how far its bank rises slowly.
#[derive(Clone, Copy, Debug)]
struct Seen {
    off: f64,
    reach: f64,
    level: f64,
    slow: Option<f64>,
}

impl Seen {
    /// How it lies to ground that stands `ground` blocks above the sea. Where the ground is
    /// one no river has cut yet, `steep` is how steep the land is there: the ground is then
    /// taken for what the river's bank would make of it.
    fn lies(self, ground: f64, steep: Option<f64>) -> Lies {
        let mut up = (ground - self.level).max(0.0);
        if let Some((steep, slow)) = steep.zip(self.slow) {
            up = up.min(bank(BANK_RISE * steep, self.off.max(0.0), slow));
        }
        Lies {
            off: self.off,
            reach: self.reach,
            up,
            lake: self.slow.is_none(),
        }
    }
}

impl Stretch {
    /// How far off its edge a place is, and how far along it the place lies.
    fn off(&self, [x, z]: [f64; 2]) -> (f64, f64) {
        let (px, pz) = (x - self.at[0], z - self.at[1]);
        let along = (px * self.way[0] + pz * self.way[1]).clamp(0.0, self.len);
        let (ex, ez) = (px - along * self.way[0], pz - along * self.way[1]);
        ((ex * ex + ez * ez).sqrt() - self.half, along)
    }

    /// The box round it, its width left out.
    fn along(&self) -> Square {
        let end = [0, 1].map(|a| self.at[a] + self.way[a] * self.len);
        [f64::min, f64::max].map(|f| [0, 1].map(|a| f(self.at[a], end[a])))
    }
}

/// (Aslant to a lake its shore is taken for up to a fifth nearer than it is.)
const ASLANT: f64 = 0.8;

impl Water {
    /// A lower bound of how far off its edge a column of the square lies.
    fn off_at_least(&self, [lo, hi]: Square) -> f64 {
        let off = |[from, to]: Square| {
            let [x, z] = [0, 1].map(|a| (lo[a] - to[a]).max(from[a] - hi[a]).max(0.0));
            (x * x + z * z).sqrt()
        };
        match &self.kind {
            Kind::River(s) => off(s.along()) - s.half,
            Kind::Lake(l, _) => ASLANT * off([[l.x, l.z]; 2]) - LAKE_REACH * l.r,
        }
    }

    /// The box round every column it can reach.
    fn wets(&self) -> Square {
        let ([from, to], by) = match &self.kind {
            Kind::River(s) => (s.along(), s.half + self.reach),
            Kind::Lake(l, _) => ([[l.x, l.z]; 2], (LAKE_REACH * l.r + self.reach) / ASLANT),
        };
        [from.map(|v| v - by), to.map(|v| v + by)]
    }

    /// How it lies to a place it reaches.
    fn seen(&self, at: [f64; 2]) -> Option<Seen> {
        let (off, level, slow) = match &self.kind {
            Kind::River(s) => {
                let (off, along) = s.off(at);
                (off, s.level - s.fall * along, Some(s.slow))
            }
            Kind::Lake(l, level) => {
                let far = LAKE_REACH * l.r + PAD;
                if (at[0] - l.x).abs() >= far || (at[1] - l.z).abs() >= far {
                    return None;
                }
                (l.off_shore(at[0], at[1]), *level, None)
            }
        };
        let reach = self.reach;
        (off < reach).then_some(Seen {
            off,
            reach,
            level,
            slow,
        })
    }

    /// What it can do for the columns of a square, if it reaches one; `water` is its number.
    fn within(&self, water: u32, square: Square) -> Option<Within> {
        let [lo, hi] = square;
        let ([nearest, farthest], level) = match &self.kind {
            Kind::River(s) => {
                let (off, _) = s.off([0, 1].map(|a| 0.5 * (lo[a] + hi[a])));
                let [x, z] = [0, 1].map(|a| 0.5 * (hi[a] - lo[a]));
                let corner = (x * x + z * z).sqrt();
                let end = s.level - s.fall * s.len;
                let level = [s.level.min(end), s.level.max(end)];
                ([off - corner, off + corner], level)
            }
            // (Its shore winds: how far off it may be at the most is not asked.)
            Kind::Lake(_, level) => ([self.off_at_least(square), f64::INFINITY], [*level; 2]),
        };
        let at_both_ends = |off: f64| {
            let far = off.max(0.0) / self.reach;
            [-1.0, 1.0].map(|ragged| match far < 1.0 {
                true => lost(far, ragged),
                false => f64::INFINITY,
            })
        };
        (nearest < self.reach).then(|| Within {
            water,
            least: at_both_ends(nearest),
            most: at_both_ends(farthest),
            level: level.map(|level| PER_BLOCK_UP * level),
        })
    }
}

/// Squares of `side` blocks over the columns `[from, to]`.
#[derive(Clone, Copy, Debug, Default)]
struct Squares {
    from: [i32; 2],
    to: [i32; 2],
    side: i32,
    many: [i32; 2],
}

impl Squares {
    fn over(from: [i32; 2], to: [i32; 2], side: i32) -> Self {
        let many = [0, 1].map(|a| (to[a] - from[a]) / side + 1);
        Self {
            from,
            to,
            side,
            many,
        }
    }

    fn count(&self) -> usize {
        (self.many[0] * self.many[1]) as usize
    }

    /// The one the column `(x, z)` lies in.
    fn of(&self, x: i32, z: i32) -> Option<usize> {
        let [i, j] = [x - self.from[0], z - self.from[1]];
        let held = i >= 0 && j >= 0 && x <= self.to[0] && z <= self.to[1];
        held.then(|| (j / self.side * self.many[0] + i / self.side) as usize)
    }

    /// The first and the last column of the `k`th.
    fn corners(&self, k: usize) -> Square {
        let (k, across) = (k as i32, self.many[0]);
        let lo = [k % across, k / across];
        let lo = [0, 1].map(|a| self.from[a] + lo[a] * self.side);
        let hi = [0, 1].map(|a| (lo[a] + self.side - 1).min(self.to[a]));
        [lo, hi].map(|v| v.map(f64::from))
    }

    /// Those that a box from `lo` to `hi` touches.
    fn touched(&self, [lo, hi]: Square) -> impl Iterator<Item = usize> {
        let at = |v: f64, a: usize| {
            let k = (v - f64::from(self.from[a])) / f64::from(self.side);
            k.floor().clamp(-1.0, f64::from(self.many[a])) as i32
        };
        let across = self.many[0];
        let [i, j] = [0, 1].map(|a| at(lo[a], a).max(0)..=at(hi[a], a).min(self.many[a] - 1));
        j.flat_map(move |j| i.clone().map(move |i| (j * across + i) as usize))
    }
}

/// The first and the last column of a square, blocks.
type Square = [[f64; 2]; 2];

/// What one water can do for the columns of a square, whatever their ground and their
/// patches: a bound on both sides of the soak it gives.
#[derive(Clone, Copy, Debug)]
struct Within {
    water: u32,
    /// How much of its soak is [`lost`] at the least on the way there, with the edge drawn in
    /// as far as it goes and moved out as far as it goes; and the same at the most.
    least: [f64; 2],
    most: [f64; 2],
    /// Between what heights its water stands, in blocks of soak ([`PER_BLOCK_UP`]).
    level: [f64; 2],
}

impl Within {
    /// Whether every column of the square gets as much from `other` as from this one.
    ///
    /// Of ground `g` high this one's soak is `1 - lost - up`, `up` a tenth of the blocks `g`
    /// stands over its water and never under 0. So `other` gives as much wherever it loses
    /// less on the way by at least what this one's water stands higher; and between the two
    /// ends of the ragged edge the difference of the losses is never less than at the ends
    /// (it is a parabola in the edge's place whose own lowest point lies outside of them).
    fn is_beaten_by(&self, other: &Self) -> bool {
        // (A hair more than it need be: then no rounding can turn them round.)
        const HAIR: f64 = 1e-9;
        let higher = (self.level[1] - other.level[0]).max(0.0) + HAIR;
        (0..2).all(|end| self.least[end] - other.most[end] >= higher)
    }
}

/// Which waters of a square the others are held against: those that lose the least on the way,
/// where the height of their water counts for nothing, for half and for all it is worth.
/// (Between them they beat nearly all that is beaten at all.)
const RIVALS: [f64; 3] = [0.0, 0.5, 1.0];

/// **The waters that wet the ground of an area**, filed by squares of it: for each square
/// those that can reach a column in it. A river is a chain of hundreds of short stretches,
/// and a column asks every water of its square: so where columns are asked one by one a
/// square keeps only those of which no other gives all of its columns as much. That moves no
/// column by a bit (`the_waters_left_out_give_no_column_more`).
#[derive(Debug, Default)]
pub(super) struct Soaks {
    waters: Vec<Water>,
    squares: Squares,
    lists: Vec<Vec<u32>>,
    /// The waters that may lie within [`BESIDE`] of a column of the square, none left out.
    beside: Vec<Vec<u32>>,
    /// Where columns are asked one by one: what the small squares keep of those lists, worked
    /// out when a column of one is first asked.
    small: Squares,
    kept: Vec<OnceLock<Vec<u32>>>,
}

impl Soaks {
    /// Of the columns `[min, max]` (blocks, inclusive); `wet` is the humidity of the air at a
    /// place, asked where the waters lie. `width` is that of the quads that ask, 1 for single
    /// columns: a river whose wet ground is too narrow for a chain of such quads without a
    /// gap is left out, so that its strip is whole or not there, and never a row of dashes.
    pub(super) fn over(
        reach: &Reach,
        min: [i32; 2],
        max: [i32; 2],
        width: i32,
        mut wet: impl FnMut(i32, i32) -> i32,
    ) -> Self {
        let area = [min, max].map(|v| v.map(f64::from));
        let half_a_quad = f64::from(width - 1) * std::f64::consts::FRAC_1_SQRT_2;
        // (Its green ends at some six tenths of its reach.)
        let is_whole = |half: f64, reach: f64| 0.6 * reach + half >= half_a_quad;
        // (The farthest any reaches comes first: the air is asked only where it can matter.)
        let near = |kind| {
            let reach = REACH_MOST;
            let water = Water { kind, reach };
            (water.off_at_least(area) < reach).then_some(water)
        };
        let mut waters = Vec::new();
        for s in reach.stretches() {
            if !is_whole(s.half, REACH_MOST) {
                continue;
            }
            if let Some(water) = near(Kind::River(s)) {
                let reach = reach_of(RIVER_REACH, s.half, wet(s.at[0] as i32, s.at[1] as i32));
                if is_whole(s.half, reach) {
                    waters.push(Water { reach, ..water });
                }
            }
        }
        for l in reach.lakes() {
            let Some(top) = super::hydro::lake_top(l) else {
                continue;
            };
            if let Some(water) = near(Kind::Lake(*l, f64::from(top) / 256.0)) {
                let reach = reach_of(LAKE_SOAKS, l.r, wet(l.x as i32, l.z as i32));
                waters.push(Water { reach, ..water });
            }
        }
        Self::of(waters, min, max, width)
    }

    /// [`over`](Self::over), of `waters` that are known.
    fn of(mut waters: Vec<Water>, min: [i32; 2], max: [i32; 2], width: i32) -> Self {
        let area = [min, max].map(|v| v.map(f64::from));
        waters.retain(|w| w.off_at_least(area) < w.reach);
        if waters.is_empty() {
            return Self::default();
        }
        let wide = (0..2).map(|a| max[a] - min[a] + 1).max().unwrap_or(1);
        let alone = width == 1;
        let small = (wide / (4 * CELLS)).max(SUB);
        let side = if alone {
            4 * small
        } else {
            (wide / CELLS).max(width)
        };
        let squares = Squares::over(min, max, side);
        let mut lists = vec![Vec::new(); squares.count()];
        let mut beside = lists.clone();
        for (n, water) in (0..).zip(&waters) {
            for k in squares.touched(water.wets()) {
                let off = water.off_at_least(squares.corners(k));
                if off < water.reach {
                    lists[k].push(n);
                }
                if off < BESIDE {
                    beside[k].push(n);
                }
            }
        }
        let mut soaks = Self {
            waters,
            squares,
            lists,
            beside,
            ..Self::default()
        };
        if alone {
            soaks.lists = (soaks.lists.iter().enumerate())
                .map(|(k, list)| soaks.unbeaten(list, squares.corners(k)))
                .collect();
            soaks.small = Squares::over(min, max, small);
            soaks.kept = (0..soaks.small.count()).map(|_| OnceLock::new()).collect();
        }
        soaks
    }

    /// Of the waters `among` those that reach a column of `square` and of which no other gives
    /// all of its columns as much ([`Within::is_beaten_by`]).
    fn unbeaten(&self, among: &[u32], square: Square) -> Vec<u32> {
        let within = |&n: &u32| self.waters[n as usize].within(n, square);
        let all: Vec<Within> = among.iter().filter_map(within).collect();
        let rivals = RIVALS.map(|high| {
            let gives = |w: &Within| high * w.level[0] - 0.5 * (w.most[0] + w.most[1]);
            (all.iter()).max_by(|a, b| gives(a).total_cmp(&gives(b)))
        });
        let beaten = |w: &Within| rivals.iter().flatten().any(|r| w.is_beaten_by(r));
        (all.iter().filter(|w| !beaten(w)).map(|w| w.water)).collect()
    }

    /// The waters a column of the square `(x, z)` lies in may get its soak from.
    fn near(&self, x: i32, z: i32) -> &[u32] {
        if self.waters.is_empty() {
            return &[];
        }
        let square = self.squares.of(x, z);
        debug_assert!(square.is_some(), "({x}, {z}) lies outside the waters' area");
        let Some(list) = square.map(|k| &self.lists[k]) else {
            return &[];
        };
        if self.kept.is_empty() {
            return list;
        }
        match self.small.of(x, z) {
            Some(k) => self.kept[k].get_or_init(|| self.unbeaten(list, self.small.corners(k))),
            None => list,
        }
    }

    /// How many waters the column `(x, z)` asks, and how many there are.
    #[cfg(test)]
    pub(super) fn asks(&self, x: i32, z: i32) -> [usize; 2] {
        [self.near(x, z).len(), self.waters.len()]
    }

    /// [`winner`](Self::winner) out of all the waters, none left out.
    #[cfg(test)]
    pub(super) fn winner_of_all(&self, at: [i32; 2], ground: f64, patch: i32) -> Option<f64> {
        let all: Vec<u32> = (0..self.waters.len() as u32).collect();
        let winner = self.winner_among(&all, at, || ground, patch, || None);
        winner.map(|(soak, _)| soak)
    }

    /// Whether a river's or a lake's water lies within `by` blocks of the column `(x, z)`, at
    /// most [`BESIDE`]: any of them, also one that soaks the column less than another.
    pub(super) fn is_within(&self, at @ [x, z]: [i32; 2], by: f64) -> bool {
        debug_assert!(by <= BESIDE);
        if self.waters.is_empty() {
            return false;
        }
        let beside = self.squares.of(x, z).and_then(|k| self.beside.get(k));
        let off = |&n: &u32| Some(self.waters[n as usize].seen(at.map(f64::from))?.off);
        let mut offs = beside.into_iter().flatten().filter_map(off);
        offs.any(|off| off < by)
    }

    /// Whether some water may wet the column `(x, z)`.
    pub(super) fn may_wet(&self, x: i32, z: i32) -> bool {
        !self.near(x, z).is_empty()
    }

    /// The same of any column of the square `w` blocks a side from `min` on.
    pub(super) fn may_wet_within(&self, min: [i32; 2], w: i32) -> bool {
        let square = [min, min.map(|v| v + w - 1)].map(|v| v.map(f64::from));
        !self.waters.is_empty() && {
            let mut touched = self.squares.touched(square);
            touched.any(|k| !self.lists[k].is_empty())
        }
    }

    /// Whether that water may be a lake's or a pond's: round those alone stands a grove.
    pub(super) fn may_be_a_lake(&self, x: i32, z: i32) -> bool {
        let lake = |&k: &u32| matches!(self.waters[k as usize].kind, Kind::Lake(..));
        self.near(x, z).iter().any(lake)
    }

    /// **The water that soaks the column `(x, z)` the most**: by how much (0 to 1), and how it
    /// lies to it; `None` where none does. The column's ground stands `ground` blocks above the
    /// sea, and its patches' value is `patch`. `steep` is asked where the ground is one no river
    /// has cut ([`Seen::lies`]). Both are asked only where some water reaches the column.
    pub(super) fn winner(
        &self,
        at @ [x, z]: [i32; 2],
        ground: impl FnOnce() -> f64,
        patch: i32,
        steep: impl FnOnce() -> Option<f64>,
    ) -> Option<(f64, Lies)> {
        self.winner_among(self.near(x, z), at, ground, patch, steep)
    }

    fn winner_among(
        &self,
        among: &[u32],
        at: [i32; 2],
        ground: impl FnOnce() -> f64,
        patch: i32,
        steep: impl FnOnce() -> Option<f64>,
    ) -> Option<(f64, Lies)> {
        let at = at.map(f64::from);
        let seen = |&n: &u32| self.waters[n as usize].seen(at);
        let mut seen = among.iter().filter_map(seen).peekable();
        seen.peek()?;
        let (ground, steep, ragged) = (ground(), steep(), ragged(patch));
        let mut best = None;
        let mut most = 0.0;
        for lies in seen.map(|seen| seen.lies(ground, steep)) {
            let soak = lies.soaks(ragged);
            if soak > most {
                most = soak;
                best = Some((soak, lies));
            }
        }
        best
    }

    /// The most any column of the square from `(x0, z0)`, `w` wide, can be soaked, whose
    /// ground lies no lower than `lowest` blocks above the sea: with every bay a tongue. (Of
    /// a square that sticks out of the area: any column of it in there.)
    pub(super) fn most_within(&self, [x0, z0]: [i32; 2], w: i32, lowest: f64) -> i32 {
        if self.waters.is_empty() {
            return 0;
        }
        let Squares { from, to, .. } = self.squares;
        let first = [0, 1].map(|a| from[a].max([x0, z0][a]));
        let last = [0, 1].map(|a| to[a].min([x0, z0][a] + w - 1));
        debug_assert!(
            first[0] <= last[0] && first[1] <= last[1],
            "a square that lies outside the waters' area"
        );
        let square = [first, last].map(|v| v.map(f64::from));
        let soaks = |&n: &u32| {
            let water = &self.waters[n as usize];
            let level = match &water.kind {
                Kind::River(s) => s.level.max(s.level - s.fall * s.len),
                Kind::Lake(_, level) => *level,
            };
            Lies {
                off: water.off_at_least(square),
                reach: water.reach,
                up: lowest - level,
                lake: false,
            }
            .soaks(1.0)
        };
        let lists = self.squares.touched(square).map(|k| &self.lists[k]);
        counted(lists.flatten().map(soaks).fold(0.0, f64::max))
    }
}

/// [`soaked`] of wholly soaked ground on flat land.
pub(super) fn wettest(wet: i32, unit: i32) -> i32 {
    soaked(wet, WHOLE, || FLAT, unit)
}

/// **The humidity of ground** (in 1/`unit` per-mille) whose air has `wet` of it and that is
/// soaked by `soak` of [`WHOLE`]: that share of the way from the air's to that of soaked
/// ground ([`SOAKED`]). So beside its water a desert is as green as a wood, a wood along its
/// river stays a wood, and only in the wettest air is soaked ground a swamp: **where it lies
/// `flat`** (of [`FLAT`]; asked only where it counts), for down a slope the water runs off.
pub(super) fn soaked(wet: i32, soak: i32, flat: impl FnOnce() -> i32, unit: i32) -> i32 {
    let (wood, from, more) = SOAKED;
    let [unit, wide, soak] = [unit, wet, soak].map(i64::from);
    let (mut ground, over) = (wood * unit, wide - from * unit);
    if soak > 0 && over > 0 {
        ground += more * over * i64::from(flat()) / i64::from(FLAT);
    }
    wet + ((ground - wide).max(0) * soak / i64::from(WHOLE)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_soaks_most_at_its_edge_and_nothing_at_its_reach() {
        let lies = |off, up| Lies {
            off,
            reach: 200.0,
            up,
            lake: false,
        };
        for ragged in [-1.0, 0.0, 1.0] {
            let at = |off, up| lies(off, up).soaks(ragged);
            assert_eq!(at(-3.0, 0.0), 1.0, "under the water");
            assert_eq!(at(0.0, 0.0), 1.0);
            assert_eq!(at(200.0, 0.0), 0.0);
            assert!(at(199.9, 0.0) < 0.003, "no step at the end of the reach");
            assert_eq!(at(0.0, 2.0), 1.0 - 2.0 * PER_BLOCK_UP);
            assert_eq!(at(0.0, f64::from(HIGHEST_WET)), 0.0, "high over the water");
            let falls = (0..200).all(|d| at(f64::from(d), 0.0) >= at(f64::from(d + 1), 0.0));
            assert!(falls, "farther off is never wetter");
        }
        assert!(lies(100.0, 0.0).soaks(1.0) > lies(100.0, 0.0).soaks(-1.0) + 0.3);
    }

    /// **The lists a column reads are cut down, its soak is not**: over chunks, lone squares
    /// and nodes, between winding rivers that are level or steep, wide or narrow, near or far
    /// and one over the other, with a lake among them, a column gets from the few waters of its
    /// square to the bit what it gets from them all, however high its ground and whatever its
    /// patch. And no water close beside a column is left out where it asks for one.
    #[test]
    fn the_waters_left_out_give_no_column_more() {
        let mut state = 1u64;
        let mut next = move |lo: f64, hi: f64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            lo + (hi - lo) * (state >> 33) as f64 / f64::from(1u32 << 31)
        };
        let (mut asked, mut there, mut wet, mut by_the_lake, mut beside) = (0, 0, 0, 0, 0);
        for round in 0..90 {
            let side = [18, 64, 130][round % 3];
            let far = f64::from(side) + 200.0;
            let mut waters = Vec::new();
            for _ in 0..=round % 5 {
                let [mut x, mut z] = [0; 2].map(|_| next(-200.0, far));
                let mut way = [0; 2].map(|_| next(-1.0, 1.0));
                let mut level = next(0.0, 9.0);
                let (fall, half) = (next(-0.02, 0.1).max(0.0), next(0.5, 9.0));
                let reach = next(45.0, REACH_MOST);
                for _ in 0..70 {
                    way = way.map(|v| v + next(-0.4, 0.4));
                    let long = (way[0] * way[0] + way[1] * way[1]).sqrt().max(1e-9);
                    way = way.map(|v| v / long);
                    let ([dx, dz], len) = (way, next(3.0, 9.0));
                    let stretch = Stretch {
                        at: [x, z],
                        way: [dx, dz],
                        len,
                        level,
                        fall,
                        half,
                        slow: 9.0,
                    };
                    waters.push(Water {
                        kind: Kind::River(stretch),
                        reach,
                    });
                    (x, z, level) = (x + dx * len, z + dz * len, level - fall * len);
                }
            }
            let lake = Lake {
                x: next(-90.0, far - 110.0),
                z: next(-90.0, far - 110.0),
                r: next(12.0, 40.0),
                ux: 0.6,
                uz: 0.8,
                h: 0,
                id: round as u64,
                level: 2,
                dry: false,
            };
            let reach = 64.0 + lake.r;
            waters.push(Water {
                kind: Kind::Lake(lake, next(0.0, 9.0)),
                reach,
            });
            let soaks = Soaks::of(waters, [-7, 40], [side - 8, side + 39], 1);
            for k in 0..240 {
                let at = [-7, 40].map(|v| v + next(0.0, f64::from(side)) as i32);
                let (ground, patch) = (next(-1.0, 12.0), next(-300.0, 300.0) as i32);
                let best = soaks.winner(at, || ground, patch, || None);
                let of_all = soaks.winner_of_all(at, ground, patch);
                assert_eq!(
                    best.map(|b| b.0),
                    of_all,
                    "round {round}, column {k} at {at:?}"
                );
                let [asks, all] = soaks.asks(at[0], at[1]);
                (asked, there) = (asked + asks, there + all);
                wet += u32::from(of_all.is_some());
                by_the_lake += u32::from(best.is_some_and(|b| b.1.reach == reach));
                let by = f64::from(k % 12 + 1);
                let is_near = |w: &Water| {
                    let seen = w.seen(at.map(f64::from));
                    seen.is_some_and(|seen| seen.off < by)
                };
                let one_is = soaks.waters.iter().any(is_near);
                assert_eq!(soaks.is_within(at, by), one_is, "{by} blocks off {at:?}");
                beside += u32::from(one_is);
            }
        }
        println!("{asked} waters asked of {there}, {wet} columns wet, {by_the_lake} by the lake");
        assert!(
            wet > 9_000 && by_the_lake > 900 && beside > 900,
            "{wet} wet, {by_the_lake} by a lake, {beside} close beside one"
        );
        assert!(
            asked * 4 < there,
            "{asked} asked of {there}: the lists stay long"
        );
    }

    /// A stream beside a great river soaks its banks less than the river does from farther
    /// off, so no column there asks it for its soak. It still lies beside them: a pool keeps
    /// its shore.
    #[test]
    fn the_waters_left_out_still_lie_beside_a_column() {
        let down = |x, half| Stretch {
            at: [x, -100.0],
            way: [0.0, 1.0],
            len: 200.0,
            level: 2.0,
            fall: 0.0,
            half,
            slow: 9.0,
        };
        let waters = vec![
            Water {
                kind: Kind::River(down(0.0, 40.0)),
                reach: REACH_MOST,
            },
            Water {
                kind: Kind::River(down(70.0, 1.0)),
                reach: 14.0,
            },
        ];
        let soaks = Soaks::of(waters, [0, -32], [127, 31], 1);
        let at = [62, 0];
        let (_, lies) = soaks.winner(at, || 0.0, 0, || None).expect("wet");
        assert_eq!(lies.reach, REACH_MOST, "the river soaks it most");
        assert_eq!(soaks.asks(at[0], at[1]), [1, 2], "the stream is left out");
        assert!(soaks.is_within(at, 8.0), "and still lies beside");
    }

    #[test]
    fn soaked_ground_is_a_woods_and_in_the_wettest_air_a_swamps() {
        const UNIT: i32 = 1024;
        let lying = |flat: i32, wet: i32, soak: f64| {
            soaked(wet * UNIT, counted(soak), || flat, UNIT) / UNIT
        };
        let of = |wet: i32, soak: f64| lying(FLAT, wet, soak);
        for wet in [0, 60, 600, 1000] {
            assert_eq!(of(wet, 0.0), wet, "no water, no change");
        }
        assert_eq!(of(60, 1.0), 1000);
        assert_eq!(of(600, 1.0), 1000);
        assert_eq!(of(900, 1.0), 1900);
        assert_eq!(of(900, 0.5), 1400);
        // Down a slope the wettest ground is a wood's, and between the two it is between.
        assert_eq!(lying(0, 900, 1.0), 1000);
        assert_eq!(lying(FLAT / 2, 900, 1.0), 1450);
        assert_eq!(
            lying(0, 60, 1.0),
            of(60, 1.0),
            "a desert's strip asks no flat land"
        );
        for soak in [0.0, 0.1, 0.6, 1.0] {
            assert!((0..1000).all(|wet| of(wet, soak) <= of(wet + 1, soak)));
        }
    }

    #[test]
    fn water_reaches_farther_in_the_wettest_air() {
        let reach = |half, wet| reach_of(RIVER_REACH, half, wet);
        assert_eq!(reach(3.0, 60), 70.0);
        assert_eq!(reach(3.0, BOG.0), 70.0);
        assert_eq!(reach(3.0, (BOG.0 + BOG.1) / 2), 170.0);
        assert_eq!(reach(3.0, 1000), REACH_MOST);
        assert_eq!(reach(60.0, 60), REACH_MOST);
    }
}
