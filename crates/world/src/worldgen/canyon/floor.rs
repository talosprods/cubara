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
//! **The word on the water goes ahead of the hand on the ground** ([`Water`]). Where the
//! land's river comes to a floor two rules of water meet, and a bank that the one lowers
//! beside the water of the other lets it hang in the air. So from the edge of the floor
//! inwards the floor first says how the land's water stands, and only from the next
//! column on may it lower the land ([`Floor::next`]).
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
    /// The valley the river had: the world before `WORLDGEN_VERSION` 17, which the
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

/// The most by which standing water steps down from a column to the next, blocks.
const STEP: i32 = 2;

/// How far to either side of a lip the bed stays a block under the water, half
/// blocks: a ford as wide as one can wade along without stepping off it.
const FORD: i32 = 6;

/// The deepest river, blocks: that of a wide canyon.
const DEEP: f64 = 8.0;

/// The level of a floor without water: no ground lies under it.
pub(crate) const NEVER: i32 = i16::MIN as i32;

/// All of a share: of the floor in the ground, and of a dry one in the water.
pub(super) const WHOLE: i32 = 255;

/// All of the way from the valley's ground to a floor's own, as a column has it: 1/256 of a
/// step of [`Node::cut`]. In whole steps the ground of a floor far under its valley goes up
/// and down by a fifth of a block, and stands out of the water in a row of dots.
pub(super) const CUT: i32 = WHOLE * 256;

/// All of the way a river of the land comes down to a pool ([`Water::Taken`]): five bits.
const WAY: i32 = 31;

/// The deepest a floor's own ground lies under its pool, blocks, and one for the lower pool
/// that may begin in the next column.
const UNDER: i32 = DEEP as i32 + 1;

/// The most a floor brings the ground down from one column to the next, blocks, beyond what
/// the valley's own does. *Chosen*: where the land stands high over the river a slope of
/// rock goes down to it, no steeper than a wall, and a river of the land runs down over that.
pub(super) const COMES_DOWN: i32 = 2;

/// How far before the line where a floor begins to come down [`Node::into`] still counts,
/// blocks: two nodes, over the corner, lie no farther apart.
const BEFORE: i32 = 12;

/// How much more along one node than the next says that they lie beside two rivers, in
/// steps of [`Node::along`].
const TWO_RIVERS: i32 = 512;

/// The blocks a step of [`Node::along`] stands for.
const ALONG: i32 = 2;

/// So many blocks into a canyon's wall no cave lies under its river's level at all
/// ([`Water::sill`]). *Chosen*: what comes out at the wall's foot comes out there.
const SILL: i32 = 4;

/// How high over the water a bar or an island is before grass grows on it, 1/256
/// block: over the first step up from the sand at the water's edge.
const GREEN_FROM: i32 = 300;

/// One node of the lattice.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Node {
    /// How far up the canyon it lies from where the water leaves it, in steps of
    /// [`ALONG`] blocks. On a dry floor how far inside its edge: the land's river comes no
    /// farther than [`WHOLE`], and there the bed it left begins to be cut, to its full depth
    /// at twice that.
    along: u16,
    /// The river's bed, or a bar's ground, against the water's level, 1/16 block; on
    /// a dry floor the bed the river left, against the sea's.
    bed: i16,
    /// How far fallen rock raises the ground, 1/16 block; none at 0 or less.
    scree: i16,
    /// How lush it is: there where it is above 0. In a dry floor's bed gravel lies there,
    /// and mud where it is under half the least.
    growth: i8,
    /// The share of the canyon's own floor in what the ground wears, 0 to 255. Where a river
    /// fills the canyon it wears nothing else, and this says where no brook of the land runs
    /// on over the sand: under a half where the valley's own river ran, and on an island.
    own: u8,
    /// The share of the canyon's own bed in the ground against the valley's, 0 to 255.
    cut: u8,
    /// How far inside the floor's edge it lies, blocks: under 0 beyond it.
    edge: i8,
    /// How far it lies inside the line where the ground is first lowered, blocks, and
    /// [`BEFORE`] more: so far the floor has come down there at most ([`COMES_DOWN`]). Where
    /// it is only partly the canyon's own no farther than such a share lies at its edge.
    into: u8,
    /// How much [`along`](Node::along) differs from that of a node beside it, at most; the
    /// most there is where that one is counted with another river.
    ahead: u8,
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

/// How far a river of the land may have come down with its banks, at the edge of a floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Down {
    /// How much of the way to the floor's own ground, of [`WAY`].
    pub(super) way: u8,
    /// And how many blocks at most; the most there is stands for no end to it.
    pub(super) most: u8,
}

impl Down {
    /// The highest block of a river of the land there, which came in at `top` over a pool
    /// at `level`: with its banks, a few blocks at a time. All at once it would end in the
    /// air over the pool.
    fn from(self, top: i32, level: i32) -> i32 {
        let all = (top - level + UNDER) * i32::from(self.way);
        let mut lower = (all + WAY - 1).div_euclid(WAY);
        if self.most < u8::MAX {
            lower = lower.min(i32::from(self.most));
        }
        level.max(top - lower)
    }
}

/// The water in a column of a floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wet {
    /// Its highest block, blocks above the sea.
    pub top: i32,
    /// Whether it is a river of the land that runs there still: it comes down to a pool.
    pub runs: bool,
}

/// What the canyon says of the water in a column, all heights in blocks above the sea.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Water {
    /// Nothing: a river of the land runs there as it does without the canyon.
    Land,
    /// The edge of a floor with water: a river of the land comes down to this level, and
    /// the ground beside it is its bank.
    Taken(i32, Down),
    /// The canyon's own up to this level, wherever the ground lies under it.
    Pool(i32),
    /// The same, and a river of the land comes to it in a channel a block under its level,
    /// or it would end on the sand beside it: as far down as at the edge.
    Joined(i32, Down),
    /// The edge of a dry floor: a river of the land stands still.
    Stands,
    /// Behind that, and under fallen rock: a bar a block over the river of the land.
    Bar,
    /// A wall, or the floor of a side canyon: a pool may reach it, a river of the land no
    /// more. And how many blocks beyond the floor's edge it lies, up to [`WAY`].
    Wall(i32, u8),
}

impl Water {
    /// The same for a column whose ground the walls' rule gives and not the floor, so many
    /// blocks beyond the floor's edge.
    pub(super) fn at_a_wall(self, beyond: u8) -> Water {
        match self {
            Water::Land => Water::Land,
            Water::Taken(..) | Water::Stands | Water::Bar => Water::Bar,
            Water::Pool(level) | Water::Joined(level, _) | Water::Wall(level, _) => {
                Water::Wall(level, beyond)
            }
        }
    }

    /// **How high a wall holds the canyon's river back**, blocks above the sea: no cave is
    /// open in it at that height or right under it. At its foot that is the river's level,
    /// so that a cave which comes out there does not lie open under the water before it; and
    /// a block lower for each farther in, so that one walks down into the cave behind.
    pub(crate) fn sill(self) -> Option<i32> {
        match self {
            Water::Wall(level, beyond) if level != NEVER => {
                Some(level - (i32::from(beyond) - SILL).max(0))
            }
            _ => None,
        }
    }

    /// The same under rock that fell from the walls.
    fn under_rock(self) -> Water {
        match self {
            Water::Pool(level) | Water::Joined(level, _) => Water::Pool(level),
            _ => Water::Bar,
        }
    }

    /// **The surface block of a column, and the highest block of the water on it**: its
    /// ground is `ground` by the canyon's rule, and `land` is the river of the land in it,
    /// if there is one: its bed, its highest block and how full that is, sixteenths.
    ///
    /// Beside a river of the land its bank stands as high as its water, and its water falls
    /// a block at a step. So whatever is dry here stands over the water next to it: a bank
    /// that is not lowered, or water that comes down as much as the bank beside it may have,
    /// and in the river's own bed a bar a block over it. On its way down it runs, as it did.
    pub(crate) fn meets(self, ground: i32, land: Option<(i32, i32, u8)>) -> (i32, Option<Wet>) {
        let still = |top: i32| Some(Wet { top, runs: false });
        let runs_to = |pool: i32, top: i32| {
            let runs = top != pool;
            Some(Wet { top, runs })
        };
        match (self, land) {
            (Water::Land, _) => unreachable!("the land's own river"),
            // Never over its own level: its banks are no higher.
            (Water::Taken(level, down), Some((bed, top, _))) => {
                let water = down.from(top, level).min(top);
                (bed.min(water - 1), runs_to(level, water))
            }
            (Water::Taken(level, _), None) => (ground.max(level), None),
            (Water::Joined(level, down), Some((_, top, _))) => {
                let water = down.from(top, level);
                (ground.min(water - 1), runs_to(level, water))
            }
            (Water::Pool(level) | Water::Joined(level, _) | Water::Wall(level, _), _) => {
                (ground, still(level).filter(|_| ground < level))
            }
            // It stands full where it ran in part: at the block nearest to that.
            (Water::Stands, Some((_, top, fill))) if ground <= top => {
                let level = if fill <= 8 { top - 1 } else { top };
                (ground.min(level - 1), still(level))
            }
            (Water::Stands | Water::Bar, Some((_, top, _))) => (ground.max(top + 1), None),
            (Water::Stands | Water::Bar, None) => (ground, None),
        }
    }

    /// In 32 bits, as a patch keeps it.
    pub(super) fn pack(self) -> u32 {
        let (kind, level, way, most) = match self {
            Water::Land => (0, 0, 0, 0),
            Water::Taken(level, down) => (1, level, down.way, down.most),
            Water::Pool(level) => (2, level, 0, 0),
            Water::Joined(level, down) => (3, level, down.way, down.most),
            Water::Stands => (4, 0, 0, 0),
            Water::Bar => (5, 0, 0, 0),
            Water::Wall(level, beyond) => (6, level, beyond, 0),
        };
        let level = u32::from(level as i16 as u16);
        kind << 29 | u32::from(most) << 21 | u32::from(way) << 16 | level
    }

    pub(super) fn unpack(v: u32) -> Water {
        let level = i32::from(v as u16 as i16);
        let way = (v >> 16 & 31) as u8;
        let most = (v >> 21 & 255) as u8;
        match v >> 29 {
            0 => Water::Land,
            1 => Water::Taken(level, Down { way, most }),
            2 => Water::Pool(level),
            3 => Water::Joined(level, Down { way, most }),
            4 => Water::Stands,
            5 => Water::Bar,
            _ => Water::Wall(level, way),
        }
    }
}

/// The land under a canyon's walls at one column, for the walls' rule to start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Under {
    /// The ground without canyons, 1/256 block above the sea.
    pub land: i32,
    /// The ground of the floor, the same.
    pub ground: i32,
    /// What it wears.
    pub cover: Cover,
    /// What the floor says of the water.
    pub water: Water,
    /// The column lies on the trunk's own floor, whole blocks inside its edge.
    pub inside: bool,
    /// How many blocks beyond that edge it lies, up to [`WAY`].
    pub beyond: u8,
    /// Its pool, and the highest that a column beside it may hold, 1/256 block: at a lip the
    /// higher one.
    pools: [i32; 2],
}

impl Under {
    /// The valley's own ground.
    pub fn valley(g: i32) -> Under {
        Under {
            land: g,
            ground: g,
            cover: Cover::Land,
            water: Water::Land,
            inside: false,
            beyond: 0,
            pools: [0; 2],
        }
    }

    /// The ground of the column where the floor or the wall over it gives `ground`: dry beside
    /// a pool it stands as high as that, or the water would run out over it.
    pub fn held(&self, ground: i32) -> i32 {
        let [own, beside] = self.pools;
        if (own..beside).contains(&ground) {
            beside
        } else {
            ground
        }
    }
}

/// The four nodes round a column, mixed.
struct Mixed {
    along: i32,
    /// How much more than that it may be in a column beside it, half blocks.
    ahead: i32,
    /// Between two rivers: the same of the four nodes, one of which that column goes with.
    others: Option<[i32; 4]>,
    /// 1/256 block.
    bed: i32,
    scree: i32,
    growth: i32,
    own: i32,
    /// Of [`CUT`].
    cut: i32,
    edge: i32,
    /// 1/256 block, and under 0 before the floor begins to come down.
    into: i32,
}

#[cfg(test)]
thread_local! {
    /// How many columns this thread read a floor for: at most one a column.
    pub(crate) static READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The ground `cut` (of [`CUT`]) of the way from the valley's, `g`, to the floor's `own`.
fn on_the_way(g: i32, own: i32, cut: i32) -> i32 {
    let all = (i64::from(own) - i64::from(g)) * i64::from(cut);
    (i64::from(g) + all.div_euclid(i64::from(CUT))) as i32
}

/// How much farther in from the line where the floor begins to come down the column beside
/// one may lie, 1/256 block: a block, and what the whole blocks of [`Node::into`] leave out.
pub(super) const ASIDE: i32 = 256 + 64;

/// The lowest a floor has the ground, 1/256 block, where the valley's is `g` and the line
/// where it begins to come down lies `into` from here: the first block in is as it was, and
/// from there on it goes down by [`COMES_DOWN`].
fn slope(g: i32, into: i32) -> i32 {
    g - COMES_DOWN * (into - 256).max(0)
}

/// **What a floor with a pool makes of the valley's ground `g`** where it is `cut` of the
/// way in and `into` (1/256 block) from where it begins: the ground, and its word on the
/// water. The pool stands at `level`; the floor's own ground is `own` against that, and at a
/// ford `least` at the least. From one column to the next `cut` differs by `next` at most,
/// and `into` by a block and a bit ([`ASIDE`]).
///
/// A ford is one also where the floor is not all the canyon's own: a tenth of a valley that
/// stands twenty blocks over the pool would lift it out as a bar of sand, and the bed that
/// the land's river had there would leave it too deep to wade.
///
/// The outermost columns are left as they are: there the land's river has the floor's word
/// already, and the bank beside it, a column nearer to the floor, is not under its water.
pub(super) fn by_a_pool(
    g: i32,
    (level, own, least): (i32, i32, i32),
    (cut, into): (i32, i32),
    next: i32,
) -> (i32, Water) {
    let all = CUT - next;
    // How far the ground in a column beside this one may be on its way ([`slope`]). (And two
    // more: in steep land a river's bank lies here and there as far under its water.)
    let most = (COMES_DOWN * (into + ASIDE - 256).max(0) + 255) / 256 + 2;
    let down = Down {
        way: ((cut * WAY + all - 1) / all).min(WAY) as u8,
        most: most.min(i32::from(u8::MAX)) as u8,
    };
    if cut <= next {
        return (g.max(level * 256), Water::Taken(level, down));
    }
    // (All of [`CUT`] squared still fits.)
    let cut = ((cut - next) as u32 * CUT as u32 / all as u32) as i32;
    let [own, ford] = [own, least].map(|bed| level * 256 + bed);
    let ground = on_the_way(g, own, cut).max(ford).max(slope(g, into));
    (ground, Water::Joined(level, down))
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
        // (A node lies 4 or 8 blocks from the next. A job on a canyon's floor asks this many
        // thousands of times: so all is mixed in one go, and shifted, not divided.)
        let (s, t) = (self.step, self.step.trailing_zeros());
        let (lx, lz) = (dx.rem_euclid(LIST), dz.rem_euclid(LIST));
        let (u, v) = (lx & (s - 1), lz & (s - 1));
        let row = ((LIST >> t) + 1) as usize;
        let k = at as usize + (lz >> t) as usize * row + (lx >> t) as usize;
        let n = [k, k + 1, k + row, k + row + 1].map(|k| self.nodes[k]);
        let share = [(s - u) * (s - v), u * (s - v), (s - u) * v, u * v];
        let mut sums = [0; 8];
        for (n, share) in n.iter().zip(share) {
            let of: [i32; 8] = [
                n.along.into(),
                n.bed.into(),
                n.scree.into(),
                n.growth.into(),
                n.own.into(),
                n.cut.into(),
                n.edge.into(),
                n.into.into(),
            ];
            for (sum, of) in sums.iter_mut().zip(of) {
                *sum += of * share;
            }
        }
        // (The four shares are `s * s` together.)
        let mixed = |sum: i32| sum >> (2 * t);
        let [along, bed, scree, growth, own, cut, edge, into] = sums;
        // (Two rivers of one record are counted far apart: where they meet a column goes
        // with the nearest node.)
        let alongs = n.map(|n| i32::from(n.along));
        let (lo, hi) = alongs
            .iter()
            .fold((i32::MAX, 0), |(a, b), v| (a.min(*v), b.max(*v)));
        let (along, ahead, others) = if hi - lo < TWO_RIVERS {
            let ahead = match n.iter().map(|n| n.ahead).fold(0, u8::max) {
                // (Beside a cell between two rivers: that column goes with one node there.)
                u8::MAX => (hi - lo) * 2 * ALONG,
                ahead => (i32::from(ahead) * 2 * ALONG + s - 1) >> t,
            };
            (mixed(along * 2 * ALONG), ahead + 1, None)
        } else {
            let near = (0..4).max_by_key(|i| share[*i]).expect("four nodes");
            let alongs = alongs.map(|v| v * 2 * ALONG);
            (alongs[near], 0, Some(alongs))
        };
        Some(Mixed {
            along,
            ahead,
            others,
            bed: mixed(bed * 16),
            scree: mixed(scree * 16),
            growth: mixed(growth),
            own: mixed(own),
            cut: mixed(cut * 256),
            edge: mixed(edge),
            into: mixed(into * 256) - BEFORE * 256,
        })
    }

    /// The most a share that goes from 0 to `all` differs between a column and the next: it
    /// is mixed from the nodes, [`Floor::step`] blocks apart, and rounded down.
    fn next(&self, all: i32) -> i32 {
        (all >> self.step.trailing_zeros()) + 1
    }

    /// In which pool a place `along` lies.
    fn pool_of(&self, along: i32) -> usize {
        let above = self.pools.partition_point(|p| p.lip <= along);
        above.saturating_sub(1)
    }

    /// The highest block of water in that pool, blocks above the sea.
    fn level_at(&self, along: i32) -> i32 {
        self.pools[self.pool_of(along)].level
    }

    /// The least the bed of pool `k` may lie against its level in a column, 1/256 block: a
    /// block under it at a lip, and deeper away from one. And not in the column beside the
    /// lip either, `ahead` half blocks from here at most: between two arms the count may run
    /// faster than a ford is wide. Where two bends of a river touch, and their pools are not
    /// the same, there is a ford between them.
    fn least(&self, k: usize, n: &Mixed) -> i32 {
        let level = self.pools[k].level;
        let mut others = n.others.iter().flatten();
        if others.any(|along| self.level_at(*along) != level) {
            return -256;
        }
        let (along, ford) = (n.along, FORD.max(n.ahead));
        let away = |half_blocks: i32| -256 - (half_blocks - ford).max(0) * 128 / self.shoal;
        let mut least = i32::MIN / 2;
        if k > 0 {
            least = away(along - self.pools[k].lip);
        }
        if let Some(next) = self.pools.get(k + 1) {
            least = least.max(away(next.lip - along));
        }
        least
    }

    /// The highest pool that may stand in a column beside one of pool `k`, blocks above the
    /// sea: at a lip the higher one. Where the count of another river begins it is one of the
    /// four nodes' pools; what stands much higher is a river with rock between.
    fn beside(&self, k: usize, n: &Mixed) -> i32 {
        let level = self.pools[k].level;
        let up_to = |p: &&Pool| p.lip <= n.along + n.ahead;
        let above = self.pools[k + 1..].iter().take_while(up_to);
        let others = n.others.iter().flatten();
        let others = others.map(|along| self.level_at(*along));
        let all = above.map(|p| p.level).chain(others);
        all.filter(|other| *other <= level + STEP)
            .fold(level, i32::max)
    }

    /// **The land under the walls at column `(x, z)`**, whose valley's ground is
    /// `g` (1/256 block): the one place a canyon's floor is decided.
    /// Whether column `(x, z)` lies beyond the floor's edge, off it.
    #[cfg(test)]
    pub(crate) fn is_beyond_its_edge(&self, x: i32, z: i32) -> bool {
        self.mixed(x, z).is_none_or(|n| n.edge < 0)
    }

    pub(crate) fn under(&self, g: i32, x: i32, z: i32) -> Under {
        let mut out = Under::valley(g);
        let Some(n) = self.mixed(x, z) else {
            return out;
        };
        // (Inside a sharp bend of the line the mix lies nearer to it than the column, a
        // quarter of a step at most: so much is left to the walls' rule.)
        out.inside = n.edge >= self.step / 4;
        out.beyond = (-n.edge).clamp(0, WAY) as u8;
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
            if n.cut >= CUT / 2 {
                out.cover = match n.growth {
                    1.. => Cover::Gravel,
                    ..=-64 => Cover::Mud,
                    _ => Cover::RedSand,
                };
            }
            let inside = n.along / (2 * ALONG);
            out.water = match inside {
                0 => Water::Land,
                _ if inside < WHOLE - self.next(2 * WHOLE) => Water::Stands,
                _ if inside < WHOLE => Water::Bar,
                _ => Water::Pool(NEVER),
            };
            // Not a bank lowered where the land's river still stands, and from there on
            // little by little.
            let bed = on_the_way(g, n.bed, n.cut);
            out.ground = if bed < g {
                on_the_way(g, bed, (inside - WHOLE).clamp(0, WHOLE) * 256)
            } else {
                bed
            };
            if out.ground < slope(g, n.into) {
                out.ground = slope(g, n.into);
                out.cover = Cover::Bare;
            }
        } else if n.cut > 0 {
            let k = self.pool_of(n.along);
            let (level, least) = (self.pools[k].level, self.least(k, &n));
            out.pools = [level, self.beside(k, &n)].map(|v| v * 256);
            let next = self.next(CUT);
            (out.ground, out.water) = by_a_pool(g, (level, n.bed, least), (n.cut, n.into), next);
            let on_the_slope = n.cut > next && out.ground < g && out.ground == slope(g, n.into);
            // A river from wall to wall is all there is of the valley's own one, but a brook
            // that comes down the wall runs on over the sand to the water.
            let instead = self.kind == FloorKind::River && n.own < 128;
            if instead && n.cut == CUT && !on_the_slope {
                out.water = Water::Pool(level);
            }
            // Its bed, the sand along its edge, and what is green behind that.
            let over = out.ground - level * 256;
            if on_the_slope {
                out.cover = Cover::Bare;
            } else if n.cut >= CUT / 2 {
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
            out.water = out.water.under_rock();
        }
        out.ground = out.held(out.ground);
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
    /// The first and the last column the record lies over.
    pub(crate) fn area(&self) -> [[i32; 2]; 2] {
        let last = |o: i32, n: usize| o + n as i32 * LIST - 1;
        [
            [self.x0, self.z0],
            [last(self.x0, self.w), last(self.z0, self.h)],
        ]
    }

    /// The first column of every cell of [`LIST`] blocks that the record has nodes for.
    pub(crate) fn cells(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        let known = (0..self.at.len()).filter(move |k| self.at[*k] != NO_CELL);
        known.map(move |k| {
            let [i, j] = [k % self.w, k / self.w].map(|v| v as i32 * LIST);
            [self.x0 + i, self.z0 + j]
        })
    }

    /// Whether the ground at a column is all the canyon's own: nothing of the valley's is
    /// mixed into it.
    pub(crate) fn is_all_its_own(&self, x: i32, z: i32) -> bool {
        self.mixed(x, z).is_some_and(|n| n.cut == CUT)
    }

    /// How much of the ground at a column is the canyon's own and how far in it lies, as the
    /// rule by a pool is given them ([`by_a_pool`]).
    pub(crate) fn way_in(&self, x: i32, z: i32) -> Option<[i32; 2]> {
        self.mixed(x, z).map(|n| [n.cut, n.into])
    }

    /// By how much that rule reckons that either may differ from a column to the next.
    pub(crate) fn one_column(&self) -> [i32; 2] {
        [self.next(CUT), ASIDE]
    }

    /// How far up the canyon column `(x, z)` lies, half blocks, where the canyon's
    /// own river is.
    pub(crate) fn along(&self, x: i32, z: i32) -> Option<i32> {
        self.mixed(x, z).filter(|n| n.cut > 0).map(|n| n.along)
    }
}
