//! **The floor of a giant canyon** (`docs/PHASE3_ARCHITECTURE.md` §12.21.13): what
//! lies between its walls. Without it that is the valley the river had, the plain's
//! grass from wall to wall.
//!
//! **Three floors** ([`FloorKind`]), one to a canyon, drawn from the seed with the
//! climate's wetness weighing in:
//!
//! - a **river** from wall to wall: the land between the walls is cut into a bed
//!   under still water, with sand along the walls' feet, broad bars of it inside the
//!   bends, and a few long islands;
//! - a **green** floor: a river of its own, sand at its edge, a lush strip along it,
//!   red sand towards the walls;
//! - a **dry** one: red sand, and gravel where water ran.
//!
//! On all three, fallen rock slopes up against the walls.
//!
//! **Another ground for the walls' rule to start from, and nothing more.** The rule
//! of §12.21.2 takes a column's ground without canyons, `g`. The floor hands it its
//! own in the tube round the trunk ([`Floor::under`]), so the walls, the side
//! canyons and the lifted land are what they were.
//!
//! **One record, four nodes a column.** The floor is worked out once, on a lattice
//! ([`Node`]), by the worker that makes the walls ([`make`]). A column mixes the four
//! nodes round it in whole numbers and asks no noise and no line, so a tile, a coarse
//! cell, a far quad's samples and a lone column have one answer.
//!
//! **The water stands in pools** ([`Pool`]), each a block under the one above it:
//! still water, as a lake's. Where one runs over into the next the bed rises to a
//! block under the surface from wall to wall, which is the way across for who has no
//! boat.
//!
//! Floats with `+ - * /`, `sqrt` and `floor` only (Rule 1). Every number is chosen,
//! not derived, and those that decide the look are PROVISIONAL.

use super::lerp;
use super::walls::LIST;
use crate::worldgen::map::gradient::clamp01;
use crate::worldgen::map::hashing::{hash, hi01, lo01};
use crate::worldgen::salts;
use crate::worldgen::Cover;

mod make;
pub(crate) use make::make;

/// What the floor of a canyon is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloorKind {
    /// Water from wall to wall.
    River,
    /// A river with a lush strip along it.
    Green,
    /// Red sand, and the bed of a river that dried up.
    Dry,
}

impl FloorKind {
    /// How deep the ground is cut under the river's own level at most, blocks. Where
    /// there is water: the deepest river, a pool as far under the river as it may lie,
    /// the next lower one where the two meet between two nodes, and one for the
    /// rounding.
    pub(crate) fn deepest(self) -> i32 {
        match self {
            FloorKind::River | FloorKind::Green => DEEP as i32 + UNDER_RIVER as i32 + 2,
            FloorKind::Dry => 3,
        }
    }
}

/// Which floors the canyons of a world have: the switch of §12.21.13.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Floors {
    /// The valley the river had: the world before `WORLDGEN_VERSION` 14, which the
    /// proofs about the walls are kept on.
    Valley,
    /// Each canyon its own, drawn from the seed and the climate: the game's.
    #[default]
    Drawn,
    /// One kind for every canyon: what the kinds are compared by.
    All(FloorKind),
}

impl Floors {
    /// The floor of the canyon that starts at node `start`, where the climate's
    /// wetness is `wet` (0 to 1000).
    pub(crate) fn of(
        self,
        seed: u64,
        start: (i64, i64),
        wet: impl FnOnce() -> i32,
    ) -> Option<FloorKind> {
        match self {
            Floors::Valley => None,
            Floors::All(kind) => Some(kind),
            Floors::Drawn => Some(draw(seed, start, wet())),
        }
    }
}

/// The chance of a river from wall to wall where it is driest and where it is
/// wettest, and the wetness (of 1000) either end stands for. PROVISIONAL: about half
/// of all canyons, and nearly every one in wet country.
const RIVER_CHANCE: (f64, f64) = (0.1, 0.95);
const RIVER_WET: (f64, f64) = (150.0, 900.0);

/// The wetness from which a floor without such a river is never dry, and up to
/// which it is never green. PROVISIONAL.
const GREEN_WET: (f64, f64) = (150.0, 550.0);

/// The floor drawn for the canyon that starts at `start`.
pub(super) fn draw(seed: u64, start: (i64, i64), wet: i32) -> FloorKind {
    let between = |(a, b): (f64, f64)| clamp01((f64::from(wet) - a) / (b - a));
    let h = hash(seed + salts::FLOOR_KIND, start.0, start.1);
    if lo01(h) < lerp(RIVER_CHANCE, between(RIVER_WET)) {
        FloorKind::River
    } else if hi01(h) < between(GREEN_WET) {
        FloorKind::Green
    } else {
        FloorKind::Dry
    }
}

/// How far a pool may lie under the river's own level, blocks: a reach that falls
/// faster keeps its own river. With the depth it is what the ground can be lowered
/// by ([`FloorKind::deepest`]).
const UNDER_RIVER: f64 = 8.0;

/// How far to either side of a lip the bed stays a block under the water, half
/// blocks: a ford as wide as one can wade along without stepping off it.
const FORD: i32 = 6;

/// The deepest river, blocks: that of a wide canyon.
const DEEP: f64 = 8.0;

/// The level of a floor without water ([`Under::level`]): no ground lies under it.
pub(crate) const NEVER: i32 = i16::MIN as i32;

/// What [`Node::along`] counts from on a dry floor, where it holds the level of the river
/// that ends there, 1/16 block, and 0 where no water ever stands: blocks above the sea.
const LOW: i32 = -1_024;

/// How much more along one node than the next says that they lie beside two rivers, in
/// steps of [`Node::along`].
const TWO_RIVERS: i32 = 512;

/// The blocks a step of [`Node::along`] stands for.
const ALONG: i32 = 2;

/// How high over the water a bar or an island is before grass grows on it, 1/256
/// block: over the first step up from the sand at the water's edge.
const GREEN_FROM: i32 = 300;

/// One node of the lattice.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Node {
    /// How far up the canyon it lies from where the water leaves it, in steps of
    /// [`ALONG`] blocks.
    along: u16,
    /// The river's bed, or a bar's ground, against the water's level, 1/16 block; on
    /// a dry floor the bed the river left, against the sea's.
    bed: i16,
    /// How far fallen rock raises the ground, 1/16 block; none at 0 or less.
    scree: i16,
    /// How lush it is: there where it is above 0. In a dry floor's bed gravel lies there,
    /// and mud where it is under half the least.
    growth: i8,
    /// The share of the canyon's own floor in what the ground wears, 0 to 255.
    own: u8,
    /// The share of the canyon's own bed in the ground against the valley's, 0 to 255.
    cut: u8,
    /// How far inside the floor's edge it lies, blocks: under 0 beyond it.
    edge: i8,
}

/// A pool of the river: from its lip on, up to the lip of the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pool {
    /// Where its lip is, half blocks up the canyon.
    lip: i32,
    /// Its highest block of water, blocks above the sea.
    level: i32,
}

/// The floor of one canyon, on the lattice.
#[derive(Clone, Debug, PartialEq)]
pub struct Floor {
    pub kind: FloorKind,
    step: i32,
    shoal: i32,
    /// The cells of [`LIST`] blocks, laid out as the walls' lists; per cell where its
    /// nodes start in `nodes`, [`NO_CELL`] for none.
    x0: i32,
    z0: i32,
    w: usize,
    h: usize,
    at: Vec<u32>,
    /// Per cell with nodes, the highest pool that stands in it.
    high: Vec<i32>,
    /// The nodes of a cell, its edges on both sides, row by row.
    nodes: Vec<Node>,
    /// The pools up the canyon; empty for a floor without them.
    pools: Vec<Pool>,
}

/// A cell the floor does not reach.
const NO_CELL: u32 = u32::MAX;

/// The land under a canyon's walls at one column, for the walls' rule to start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Under {
    /// The ground without canyons, 1/256 block above the sea.
    pub land: i32,
    /// The ground of the floor, the same.
    pub ground: i32,
    /// What it wears.
    pub cover: Cover,
    /// The highest block of the canyon's own water, blocks above the sea, where the
    /// canyon decides the water: the river's own is then not drawn.
    pub level: Option<i32>,
    /// A brook of the land runs out into that water in a channel a block under its
    /// level, or it would end on the sand beside it.
    pub brooks: bool,
    /// The column lies on the trunk's own floor, whole blocks inside its edge.
    pub inside: bool,
}

impl Under {
    /// The valley's own ground.
    pub fn valley(g: i32) -> Under {
        Under {
            land: g,
            ground: g,
            cover: Cover::Land,
            level: None,
            brooks: false,
            inside: false,
        }
    }
}

/// The four nodes round a column, mixed.
struct Mixed {
    along: i32,
    /// 1/256 block.
    bed: i32,
    scree: i32,
    growth: i32,
    own: i32,
    cut: i32,
    edge: i32,
}

#[cfg(test)]
thread_local! {
    /// How many columns this thread read a floor for: at most one a column.
    pub(crate) static READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Floor {
    /// Bytes the record holds.
    pub fn bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<Node>() + (self.at.len() + self.high.len()) * 4
    }

    /// Its pools from where the water leaves the canyon up: how far up each begins,
    /// half blocks, and its highest block of water, blocks above the sea.
    pub fn pools(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.pools.iter().map(|p| (p.lip, p.level))
    }

    fn mixed(&self, x: i32, z: i32) -> Option<Mixed> {
        let (dx, dz) = (x - self.x0, z - self.z0);
        let (ci, cj) = (dx.div_euclid(LIST), dz.div_euclid(LIST));
        if ci < 0 || cj < 0 || ci as usize >= self.w || cj as usize >= self.h {
            return None;
        }
        let at = self.at[cj as usize * self.w + ci as usize];
        if at == NO_CELL {
            return None;
        }
        #[cfg(test)]
        READS.with(|c| c.set(c.get() + 1));
        let s = self.step;
        let (lx, lz) = (dx.rem_euclid(LIST), dz.rem_euclid(LIST));
        let (u, v) = (lx % s, lz % s);
        let row = (LIST / s + 1) as usize;
        let k = at as usize + (lz / s) as usize * row + (lx / s) as usize;
        let n = [k, k + 1, k + row, k + row + 1].map(|k| self.nodes[k]);
        let share = [(s - u) * (s - v), u * (s - v), (s - u) * v, u * v];
        let mix = |f: fn(&Node) -> i32| -> i32 {
            n.iter().zip(share).map(|(n, w)| f(n) * w).sum::<i32>()
        };
        let all = s * s;
        // (Two rivers of one record are counted far apart: where they meet a column goes
        // with the nearest node.)
        let along = n.map(|n| i32::from(n.along));
        let (lo, hi) = along
            .iter()
            .fold((i32::MAX, 0), |(a, b), v| (a.min(*v), b.max(*v)));
        let along = if hi - lo < TWO_RIVERS {
            mix(|n| i32::from(n.along)) * 2 * ALONG / all
        } else {
            let near = (0..4).max_by_key(|i| share[*i]).expect("four nodes");
            along[near] * 2 * ALONG
        };
        Some(Mixed {
            along,
            bed: (mix(|n| i32::from(n.bed)) * 16).div_euclid(all),
            scree: (mix(|n| i32::from(n.scree)) * 16).div_euclid(all),
            growth: mix(|n| i32::from(n.growth)).div_euclid(all),
            own: mix(|n| i32::from(n.own)) / all,
            cut: mix(|n| i32::from(n.cut)) / all,
            edge: mix(|n| i32::from(n.edge)).div_euclid(all),
        })
    }

    /// The pool at `along`, and the least its bed may lie against its level there,
    /// 1/256 block: a block under it at a lip, and deeper away from one.
    fn pool(&self, along: i32) -> (i32, i32) {
        let k = self
            .pools
            .partition_point(|p| p.lip <= along)
            .saturating_sub(1);
        let here = self.pools[k];
        let away = |half_blocks: i32| -256 - (half_blocks - FORD).max(0) * 128 / self.shoal;
        let mut least = i32::MIN;
        if k > 0 {
            least = away(along - here.lip);
        }
        if let Some(next) = self.pools.get(k + 1) {
            least = least.max(away(next.lip - along));
        }
        (here.level, least)
    }

    /// **The land under the walls at column `(x, z)`**, whose valley's ground is
    /// `g` (1/256 block): the one place a canyon's floor is decided.
    pub(crate) fn under(&self, g: i32, x: i32, z: i32) -> Under {
        let mut out = Under::valley(g);
        let Some(n) = self.mixed(x, z) else {
            return out;
        };
        // (Inside a sharp bend of the line the mix lies nearer to it than the column, a
        // quarter of a step at most: so much is left to the walls' rule.)
        out.inside = n.edge >= self.step / 4;
        let share = |own: i32| {
            let all = (i64::from(own) - i64::from(g)) * i64::from(n.cut);
            (i64::from(g) + all.div_euclid(255)) as i32
        };
        // What the floor wears away from its water.
        let away = match self.kind {
            FloorKind::Green if n.growth > 0 => Cover::Lush,
            FloorKind::River => Cover::Land,
            _ => Cover::RedSand,
        };
        if n.own >= 128 {
            out.cover = away;
        }
        if self.kind == FloorKind::Dry {
            if n.cut >= 128 {
                out.cover = match n.growth {
                    1.. => Cover::Gravel,
                    ..=-64 => Cover::Mud,
                    _ => Cover::RedSand,
                };
            }
            out.ground = share(n.bed);
            if n.cut.max(n.own) > 0 {
                // Where a river ends: still, and as high as it ran in.
                out.level = Some(match n.along / (2 * ALONG) {
                    0 => NEVER,
                    still => still.div_euclid(16) + LOW,
                });
            }
        } else if n.cut > 0 {
            let (level, least) = self.pool(n.along);
            out.ground = share(level * 256 + n.bed.max(least));
            out.level = Some(level);
            // (A river from wall to wall takes in the brooks' whole way.)
            out.brooks = self.kind == FloorKind::Green;
            // Its bed, the sand along its edge, and what is green behind that.
            let over = out.ground - level * 256;
            if n.cut >= 128 {
                out.cover = match self.kind {
                    _ if over < GREEN_FROM => Cover::Sand,
                    _ if n.growth > 0 => Cover::Lush,
                    FloorKind::River => Cover::Sand,
                    _ => away,
                };
            }
        }
        if n.scree >= 128 {
            out.ground = out.ground.saturating_add(n.scree);
            out.cover = Cover::Rubble;
            out.brooks = false;
        }
        out
    }

    /// The highest pool that stands in `[min, max]` (blocks, inclusive), blocks
    /// above the sea.
    pub(crate) fn highest_water(&self, min: [i32; 2], max: [i32; 2]) -> Option<i32> {
        let row = (LIST / self.step + 1) as usize;
        let cells = |lo: i32, hi: i32, o: i32, n: usize| {
            let a = (lo - o).div_euclid(LIST).max(0);
            let b = (hi - o).div_euclid(LIST).min(n as i32 - 1);
            a..=b
        };
        cells(min[1], max[1], self.z0, self.h)
            .flat_map(|j| cells(min[0], max[0], self.x0, self.w).map(move |i| (i, j)))
            .map(|(i, j)| self.at[j as usize * self.w + i as usize])
            .filter(|at| *at != NO_CELL)
            .map(|at| self.high[at as usize / (row * row)])
            .max()
            .filter(|high| *high > i32::MIN)
    }
}

#[cfg(test)]
impl Floor {
    /// How far up the canyon column `(x, z)` lies, half blocks, where the canyon's
    /// own river is.
    pub(crate) fn along(&self, x: i32, z: i32) -> Option<i32> {
        self.mixed(x, z).filter(|n| n.cut > 0).map(|n| n.along)
    }
}
