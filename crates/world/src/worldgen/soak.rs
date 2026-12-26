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

use super::map::lakes::{Lake, LAKE_REACH};
use super::river_ground::{bank, Reach, BANK_RISE, PAD, SUB};

/// Wholly soaked ground, in the unit a column's soak is counted in: fine enough that the
/// edge of the wet ground has no loose columns (as [`FINE`](super::biome::FINE) is).
const WHOLE: i32 = 1 << 16;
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
/// The humidity of soaked ground, per-mille: that of a wood, and in air wetter than the
/// second number three more for each per-mille over it. PROVISIONAL.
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

/// How one water lies to a column: how far off its edge, how far it wets the ground and how
/// many blocks the ground stands over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lies {
    pub off: f64,
    pub reach: f64,
    pub up: f64,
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
        let far = far - RAGGED * ragged * 4.0 * far * (1.0 - far);
        (1.0 - far * far - PER_BLOCK_UP * self.up.max(0.0)).max(0.0)
    }
}

/// A soak of 0 to 1 as it is counted.
fn counted(soak: f64) -> i32 {
    (soak * f64::from(WHOLE)).round() as i32
}

/// How ragged the edge is at a place whose patches' value is `patch`.
fn ragged(patch: i32) -> f64 {
    (f64::from(patch) / RAGGED_AT).clamp(-1.0, 1.0)
}

/// How far water of a `size` wets the ground where the air's humidity is `wet`.
fn reach_of([least, more]: [f64; 2], size: f64, wet: i32) -> f64 {
    let (from, to, farther) = BOG;
    let bog = f64::from((wet - from).clamp(0, to - from)) / f64::from(to - from);
    (least + more * size + farther * bog).min(REACH_MOST)
}

impl Water {
    /// A lower bound of how far off its edge a column of the rectangle lies.
    fn off_at_least(&self, lo: [f64; 2], hi: [f64; 2]) -> f64 {
        let apart = |a: usize, from: f64, to: f64| (lo[a] - to).max(from - hi[a]).max(0.0);
        match &self.kind {
            Kind::River(s) => {
                let [x, z] = [0, 1].map(|a| {
                    let (from, to) = (s.at[a], s.at[a] + s.way[a] * s.len);
                    apart(a, from.min(to), from.max(to))
                });
                (x * x + z * z).sqrt() - s.half
            }
            Kind::Lake(l, _) => {
                let (x, z) = (apart(0, l.x, l.x), apart(1, l.z, l.z));
                // (Aslant to a lake its shore is taken for up to a fifth nearer than it is.)
                0.8 * (x * x + z * z).sqrt() - LAKE_REACH * l.r
            }
        }
    }

    /// How it lies to the column `(x, z)`, whose ground stands `ground` blocks above the sea.
    /// Where the ground is one no river has cut yet, `steep` is how steep the land is there:
    /// the ground is then taken for what the river's bank would make of it.
    fn lies(&self, [x, z]: [f64; 2], ground: f64, steep: Option<f64>) -> Option<Lies> {
        let reach = self.reach;
        let (off, level, bank) = match &self.kind {
            Kind::River(s) => {
                let (px, pz) = (x - s.at[0], z - s.at[1]);
                let along = (px * s.way[0] + pz * s.way[1]).clamp(0.0, s.len);
                let (ex, ez) = (px - along * s.way[0], pz - along * s.way[1]);
                let off = (ex * ex + ez * ez).sqrt() - s.half;
                let bank = steep.map(|sv| bank(BANK_RISE * sv, off.max(0.0), s.slow));
                (off, s.level - s.fall * along, bank)
            }
            Kind::Lake(l, level) => {
                let far = LAKE_REACH * l.r + PAD;
                if (x - l.x).abs() >= far || (z - l.z).abs() >= far {
                    return None;
                }
                (l.off_shore(x, z), *level, None)
            }
        };
        let up = (ground - level).max(0.0);
        (off < reach).then_some(Lies {
            off,
            reach,
            up: bank.map_or(up, |bank| up.min(bank)),
        })
    }
}

/// **The waters that wet the ground of an area**, filed by squares of it: for each square
/// those that can reach a column in it.
#[derive(Debug, Default)]
pub(super) struct Soaks {
    waters: Vec<Water>,
    from: [i32; 2],
    side: i32,
    cells: [i32; 2],
    lists: Vec<Vec<u32>>,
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
        wet: impl Fn(i32, i32) -> i32,
    ) -> Self {
        let (lo, hi) = (min.map(f64::from), max.map(f64::from));
        let half_a_quad = f64::from(width - 1) * std::f64::consts::FRAC_1_SQRT_2;
        // (The farthest any reaches comes first: the air is asked only where it can matter.)
        let near = |kind| {
            let reach = REACH_MOST;
            let water = Water { kind, reach };
            (water.off_at_least(lo, hi) < reach).then_some(water)
        };
        let rivers = reach.stretches().filter_map(|s| {
            let wet = |_: &Water| wet(s.at[0] as i32, s.at[1] as i32);
            near(Kind::River(s)).map(|w| Water {
                reach: reach_of(RIVER_REACH, s.half, wet(&w)),
                ..w
            })
        });
        let rivers = rivers.filter(|w| match &w.kind {
            // (Its green ends at some six tenths of its reach.)
            Kind::River(s) => 0.6 * w.reach + s.half >= half_a_quad,
            Kind::Lake(..) => true,
        });
        let lakes = reach.lakes().iter().filter_map(|l| {
            let level = f64::from(super::hydro::lake_top(l)?) / 256.0;
            near(Kind::Lake(*l, level)).map(|w| Water {
                reach: reach_of(LAKE_SOAKS, l.r, wet(l.x as i32, l.z as i32)),
                ..w
            })
        });
        let waters: Vec<Water> = (rivers.chain(lakes))
            .filter(|w| w.off_at_least(lo, hi) < w.reach)
            .collect();
        if waters.is_empty() {
            return Self::default();
        }
        let wide = (0..2).map(|a| max[a] - min[a] + 1).max().unwrap_or(1);
        let side = ((wide + CELLS - 1) / CELLS).max(width).max(SUB);
        let from = min.map(|v| v.div_euclid(side));
        let cells = [0, 1].map(|a| max[a].div_euclid(side) - from[a] + 1);
        let mut lists = vec![Vec::new(); (cells[0] * cells[1]) as usize];
        for (n, water) in (0..).zip(&waters) {
            for (k, list) in (0..).zip(&mut lists) {
                let cell = [k % cells[0], k / cells[0]];
                let lo = [0, 1].map(|a| f64::from((from[a] + cell[a]) * side));
                let hi = lo.map(|v| v + f64::from(side - 1));
                if water.off_at_least(lo, hi) < water.reach {
                    list.push(n);
                }
            }
        }
        Self {
            waters,
            from,
            side,
            cells,
            lists,
        }
    }

    /// The waters that can reach the square the column `(x, z)` lies in.
    fn near(&self, x: i32, z: i32) -> &[u32] {
        if self.waters.is_empty() {
            return &[];
        }
        let [i, j] = [(x, 0), (z, 1)].map(|(v, a)| v.div_euclid(self.side) - self.from[a]);
        let held = (0..self.cells[0]).contains(&i) && (0..self.cells[1]).contains(&j);
        debug_assert!(held, "({x}, {z}) lies outside the waters' area");
        if held {
            &self.lists[(j * self.cells[0] + i) as usize]
        } else {
            &[]
        }
    }

    /// Whether some water may wet the column `(x, z)`.
    pub(super) fn may_wet(&self, x: i32, z: i32) -> bool {
        !self.near(x, z).is_empty()
    }

    /// **The water that soaks the column the most** and how it lies to it; `None` where none
    /// reaches it. The arguments are those of [`at`](Self::at).
    pub(super) fn winner(
        &self,
        [x, z]: [i32; 2],
        ground: f64,
        patch: i32,
        steep: impl FnOnce() -> Option<f64>,
    ) -> Option<Lies> {
        let near = self.near(x, z);
        if near.is_empty() {
            return None;
        }
        let (at, steep, ragged) = ([f64::from(x), f64::from(z)], steep(), ragged(patch));
        near.iter()
            .filter_map(|&n| self.waters[n as usize].lies(at, ground, steep))
            .filter(|lies| lies.soaks(ragged) > 0.0)
            .max_by(|a, b| a.soaks(ragged).total_cmp(&b.soaks(ragged)))
    }

    /// How soaked the column `(x, z)` is, whose ground stands `ground` blocks above the sea
    /// and whose patches' value is `patch`: of [`WHOLE`]. `steep` is asked where the ground is
    /// one no river has cut ([`Water::lies`]).
    pub(super) fn at(
        &self,
        at: [i32; 2],
        ground: f64,
        patch: i32,
        steep: impl FnOnce() -> Option<f64>,
    ) -> i32 {
        self.winner(at, ground, patch, steep)
            .map_or(0, |lies| counted(lies.soaks(ragged(patch))))
    }

    /// The most any column of the square from `(x0, z0)`, `w` wide, can be soaked, whose
    /// ground lies no lower than `lowest` blocks above the sea: with every bay a tongue.
    pub(super) fn most_within(&self, [x0, z0]: [i32; 2], w: i32, lowest: f64) -> i32 {
        let lo = [x0, z0].map(f64::from);
        let hi = lo.map(|v| v + f64::from(w - 1));
        let soaks = |water: &Water| {
            let level = match &water.kind {
                Kind::River(s) => s.level.max(s.level - s.fall * s.len),
                Kind::Lake(_, level) => *level,
            };
            let (off, reach, up) = (water.off_at_least(lo, hi), water.reach, lowest - level);
            Lies { off, reach, up }.soaks(1.0)
        };
        counted(self.waters.iter().map(soaks).fold(0.0, f64::max))
    }
}

/// [`soaked`] of wholly soaked ground.
pub(super) fn wettest(wet: i32, unit: i32) -> i32 {
    soaked(wet, WHOLE, unit)
}

/// **The humidity of ground** (in 1/`unit` per-mille) whose air has `wet` of it and that is
/// soaked by `soak` of [`WHOLE`]: that share of the way from the air's to that of soaked
/// ground ([`SOAKED`]). So beside its water a desert is as green as a wood, a wood along its
/// river stays a wood, and only in the wettest air is soaked ground a swamp.
pub(super) fn soaked(wet: i32, soak: i32, unit: i32) -> i32 {
    let (wood, from, more) = SOAKED;
    let [unit, wide, soak] = [unit, wet, soak].map(i64::from);
    let ground = wood * unit + more * (wide - from * unit).max(0);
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

    #[test]
    fn soaked_ground_is_a_woods_and_in_the_wettest_air_a_swamps() {
        const UNIT: i32 = 1024;
        let of = |wet: i32, soak: f64| soaked(wet * UNIT, counted(soak), UNIT) / UNIT;
        for wet in [0, 60, 600, 1000] {
            assert_eq!(of(wet, 0.0), wet, "no water, no change");
        }
        assert_eq!(of(60, 1.0), 1000);
        assert_eq!(of(600, 1.0), 1000);
        assert_eq!(of(900, 1.0), 1900);
        assert_eq!(of(900, 0.5), 1400);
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
