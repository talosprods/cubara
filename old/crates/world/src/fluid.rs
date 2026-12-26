//! How water moves (`docs/WATER_FLOW.md` §4 to §6.1; issue #345): the rule, as
//! two pure functions over one byte a cell, and the queue of cells to ask.
//!
//! **Pull form.** A cell's next state is worked out from the cells round it
//! ([`next`]); nothing writes into a neighbour. Making a cell and keeping it are
//! the same test, so water that is no longer sent somewhere withdraws.
//!
//! **Two strata, so any order gives the same water.**
//!
//! - *Standing* water ([`standing_next`]) -- sources, and what the generator
//!   made -- is worked out from solid cells and standing water alone, and the
//!   rule only ever adds to it. That is a closure: it has one result, whatever
//!   the order.
//! - *Moving* water ([`moving_next`]) is worked out from solid cells, standing
//!   water, the cell above, and the cells beside it that are nearer to what
//!   feeds them. So the highest layer is settled first, and in a layer the cells
//!   nearest to a feeder: a shortest distance, which has one result too.
//!
//! **Why it settles.** Nothing repeats without a new edit. Standing water grows
//! by a cell a step or is done. After that a layer is final nine steps after the
//! layer above it: one for what falls, eight for a stale level to climb past
//! [`FLUID_REACH`], since a stale cell climbs at least one level each time it is
//! asked. Hence the bound that `every_disturbance_settles_within_the_bound`
//! holds the rule to.
//!
//! **What stands is a latch.** A source once made stays when those that made it
//! are taken away. So how far a closure had come when an edit arrived is part of
//! the outcome, and must not hang on how much other water is on the move:
//! standing water has a queue of its own, worked off whole every tick, and only
//! moving water has a budget ([`step`]).
//!
//! The rule knows no block, no chunk's contents and no server (`ARCHITECTURE.md`
//! Rules 3 and 4): it reads codes through a [`FluidView`]. What a block is to it, and the
//! codes of the world's own chunks, are in `cells`.

use std::collections::BTreeSet;
use std::ops::Bound;

use cubara_voxel::{ChunkCoord, FLUID_REACH};

use crate::worldgen::GROUND_DIRECTIONS as DIRECTIONS;

mod cells;
#[cfg(test)]
mod tests;

pub(crate) use cells::generated;
pub use cells::{block_of, chunks_read, code_of, that_read, FluidCells, Window};

/// Ticks between a change and what follows from it: a quarter of a second, so
/// water runs four blocks a second, sideways and down.
pub const FLUID_TICK: u64 = 15;
/// Moving cells asked in one tick, at most: what fits well inside a frame, since
/// a single player's server ticks in one. A step's cells are spread over its
/// ticks; more than 3,840 of them make the water run slower, by the same rule on
/// every machine.
pub const FLUID_BUDGET: usize = 256;
/// Standing cells asked in one tick. A guard against a runaway and not a budget:
/// a closure adds one ring of cells a step.
pub const STANDING_CAP: usize = 4096;
/// Entries moved to the parked ones or back in one tick, at most.
pub const PARK_CAP: usize = 4096;
/// How far from a player's chunk water runs, in chunks, along x and z: a little
/// farther than flowing water is drawn.
pub const FLUID_RADIUS_H: i32 = 12;
/// The same, up and down.
pub const FLUID_RADIUS_V: i32 = 10;
/// How many of its four neighbours must stand for still water to come back into a
/// cell it was taken from: the two-source rule, applied to the sea.
pub const HEAL_STILL: usize = 2;
/// The same for a river ([`river_beside`]): one, so that it takes its bed back from any
/// side that still runs.
pub const HEAL_RIVER: usize = 1;
/// How many sources beside an open cell make it one.
const MAKES_SOURCE: usize = 2;
/// How far a river's top cell reaches, by how full it is in sixteenths of a
/// block: it feeds its neighbours as a flowing cell of this level would. It is
/// the first level that is drawn no higher than the cell itself, so water never
/// stands higher beside a brook than in it; and 6 at most, so that every river
/// feeds at least the thinnest flow. (A cell is never 0 sixteenths full.)
pub const REACH: [u8; 17] = [6, 6, 6, 6, 6, 5, 5, 4, 4, 3, 2, 2, 1, 1, 0, 0, 0];
/// How many steps the search for a drop goes past the cell water would run into.
const SEARCH: i32 = 4;
/// The four columns that touch a column at a corner only.
const CORNERS: [[i32; 2]; 4] = [[1, 1], [1, -1], [-1, 1], [-1, -1]];
/// How far across the rule reads from the cell it is asked of: a neighbour, the
/// cell that neighbour would run into, and the search from there. Up and down it
/// reads one layer.
pub const READS: i32 = 1 + 1 + SEARCH;

// The codes below hold seven levels, and a cell's level is its last three bits.
const _: () = assert!(FLUID_REACH == 7);

/// Air.
pub const OPEN: u8 = 0;
/// Any block that is not water.
pub const SOLID: u8 = 1;
/// Water that stands where the generator has none.
pub const SOURCE: u8 = 2;
/// The generator's own water in a sea, a lake or a pool: *pinned*, which is to
/// say that the rule never changes it.
pub const STILL: u8 = 3;
/// The generator's own water in a pool of a river that stands, on a giant canyon's floor:
/// [`STILL`] in all but that the two-source rule does not count it, as it does not count a
/// river's. Its pools lie a block apart: over the lower one an open cell in a corner of the
/// higher would become a source, and then the next, all over that pool.
pub const POOL: u8 = 4;
/// Moving water with water above it.
pub const FALLING: u8 = 24;

/// The generator's own water in a river, pinned too: a top cell of this
/// [`REACH`], and 0 for a cell under it.
pub const fn river(reach: u8) -> u8 {
    8 + reach
}

/// Moving water, this many blocks from what feeds it: 1 to [`FLUID_REACH`].
pub const fn flowing(level: u8) -> u8 {
    16 + level
}

/// Whether the cell holds water of any kind.
pub const fn water(code: u8) -> bool {
    code >= SOURCE
}

const fn is_river(code: u8) -> bool {
    code >= river(0) && code < flowing(0)
}

/// Whether it is the generator's own water, which the rule never changes.
pub const fn pinned(code: u8) -> bool {
    code == STILL || code == POOL || is_river(code)
}

/// Whether it stands: a source, or the generator's own.
pub const fn standing(code: u8) -> bool {
    water(code) && code < flowing(0)
}

/// What the two-source rule counts. A river's cell is not in it, running or in a
/// [`POOL`]: a river would grow a source beside every step it takes.
const fn source_like(code: u8) -> bool {
    code == SOURCE || code == STILL
}

/// How far a cell of water already is from what feeds it: a neighbour it feeds is
/// one farther.
const fn feed(code: u8) -> u8 {
    if code < river(0) {
        0
    } else {
        code & 7
    }
}

/// Whether going from `old` to `new` changes what the first stratum and the
/// search for a drop read of a cell: that it is solid, or that it stands.
pub const fn structural(old: u8, new: u8) -> bool {
    (old == SOLID) != (new == SOLID) || standing(old) != standing(new)
}

/// Which of the classic rules beyond the core are on (`docs/WATER_FLOW.md` §12,
/// choice 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// Water runs toward the nearest drop within reach, not evenly.
    pub edge: bool,
    /// Two sources beside an open cell make it one.
    pub create: bool,
}

impl Rules {
    /// The game's: all of them.
    pub const GAME: Rules = Rules {
        edge: true,
        create: true,
    };
}

/// The cells the rule reads.
pub trait FluidView {
    /// The code of the cell at `p`.
    fn cell(&self, p: [i32; 3]) -> u8;

    /// The code the generator alone gives there.
    fn gen(&self, p: [i32; 3]) -> u8;

    /// Which way the water in `n` runs: [`spread_mask`]. A view that keeps the
    /// answers gives the one it kept; an answer holds until a cell whose
    /// structural [`dependents`] `n` is among changes structurally.
    fn spread(&self, n: [i32; 3]) -> u8 {
        spread_mask(self, n)
    }

    fn rules(&self) -> Rules {
        Rules::GAME
    }
}

/// Standing water that comes into the cell at `p`, or `None`: the generator's own
/// back where it was taken out, or a source between two others.
///
/// Reads solid cells and standing water only, so moving water never decides it.
pub fn standing_next(view: &(impl FluidView + ?Sized), p: [i32; 3]) -> Option<u8> {
    let [x, y, z] = p;
    let here = view.cell(p);
    if here == SOLID || standing(here) {
        return None;
    }
    let below = view.cell([x, y - 1, z]);
    let made = view.gen(p);
    let beside = |counts: &dyn Fn([i32; 3]) -> bool| {
        DIRECTIONS
            .iter()
            .filter(|[dx, dz]| counts([x + dx, y, z + dz]))
            .count()
    };
    if pinned(made) {
        if below != SOLID && !standing(below) {
            return None;
        }
        let comes_back = if !is_river(made) {
            beside(&|q| standing(view.cell(q))) >= HEAL_STILL
        } else {
            river_beside(view, p) >= HEAL_RIVER
        };
        return comes_back.then_some(made);
    }
    let makes = !water(made)
        && view.rules().create
        && (below == SOLID || source_like(below))
        && beside(&|q| source_like(view.cell(q))) >= MAKES_SOURCE;
    makes.then_some(SOURCE)
}

/// In how many of the columns round the river's cell `p` the river still runs.
///
/// Most of a river's columns are one block deep and a step lies between one and the next,
/// so a column counts too whose water is a row higher, over its bed, or a row lower, under
/// the open. A brook one block wide also runs on over a corner. That counts only where the
/// generator's river has no way round the corner: a player who walls a pit off in a wide
/// river leaves its corners open, and no water comes through those.
fn river_beside(view: &(impl FluidView + ?Sized), [x, y, z]: [i32; 3]) -> usize {
    let runs = |[dx, dz]: [i32; 2]| {
        let at = |dy: i32| [x + dx, y + dy, z + dz];
        let there = view.cell(at(0));
        pinned(there)
            || there == SOLID && is_river(view.cell(at(1)))
            || there != SOLID && !pinned(view.gen(at(0))) && is_river(view.cell(at(-1)))
    };
    let made =
        |dx: i32, dz: i32| (-1..=1).any(|dy: i32| is_river(view.gen([x + dx, y + dy, z + dz])));
    let sides = DIRECTIONS.into_iter().filter(|&d| runs(d));
    let over_corners = CORNERS
        .into_iter()
        .filter(|&[dx, dz]| !made(dx, 0) && !made(0, dz) && runs([dx, dz]));
    sides.count() + over_corners.count()
}

/// What the cell at `p` is once the standing water is known: itself if it is
/// solid or stands, and otherwise moving water or none.
pub fn moving_next(view: &(impl FluidView + ?Sized), p: [i32; 3]) -> u8 {
    let [x, y, z] = p;
    let here = view.cell(p);
    if here == SOLID || standing(here) {
        return here;
    }
    if water(view.cell([x, y + 1, z])) {
        return FALLING;
    }
    // No film on standing water: a river's upper stretch would spread over the
    // stretch one block lower, and a fall over the pool it lands in.
    if standing(view.cell([x, y - 1, z])) {
        return OPEN;
    }
    let mut level = FLUID_REACH + 1;
    for (k, [dx, dz]) in DIRECTIONS.into_iter().enumerate() {
        let beside = [x + dx, y, z + dz];
        let from = view.cell(beside);
        if !water(from) || feed(from) + 1 >= level {
            continue;
        }
        // Moving water over a drop only falls.
        if !standing(from) && view.cell([beside[0], y - 1, beside[2]]) != SOLID {
            continue;
        }
        // The directions come in pairs, so `k ^ 1` is the way back to `p`.
        if view.spread(beside) & (1 << (k ^ 1)) != 0 {
            level = feed(from) + 1;
        }
    }
    if level <= FLUID_REACH {
        flowing(level)
    } else {
        OPEN
    }
}

/// What the cell at `p` becomes. A world is at rest where this is what every cell
/// already is.
pub fn next(view: &(impl FluidView + ?Sized), p: [i32; 3]) -> u8 {
    standing_next(view, p).unwrap_or_else(|| moving_next(view, p))
}

/// Which way the water in the cell at `n` runs: bit `k` for the direction
/// [`GROUND_DIRECTIONS`](crate::GROUND_DIRECTIONS)`[k]`. It runs toward the
/// nearest drop -- a cell with no floor, or with water under it -- if one lies
/// within [`SEARCH`] steps of a cell beside it, and to every such drop that is as
/// near; with none in reach it runs every way that is open.
///
/// The rule asks for one search in each direction, never back through `n`. This
/// is one search from `n` for the four: each cell it reaches carries the
/// directions a shortest way there begins with, so the nearest drops name theirs.
///
/// Reads solid cells and standing water only.
pub fn spread_mask(view: &(impl FluidView + ?Sized), n: [i32; 3]) -> u8 {
    const FAR: i32 = SEARCH + 1;
    const SIDE: usize = 2 * FAR as usize + 1;
    /// The most cells one step can reach: those an odd number of steps away.
    const RING: usize = 36;
    const UNSEEN: i32 = i32::MAX;
    const CLOSED: i32 = -1;

    let index = |[dx, dz]: [i32; 2]| (dz + FAR) as usize * SIDE + (dx + FAR) as usize;
    let cell = |[dx, dz]: [i32; 2], dy: i32| view.cell([n[0] + dx, n[1] + dy, n[2] + dz]);
    let enterable = |d| {
        let c = cell(d, 0);
        c != SOLID && !standing(c)
    };

    // In which step a cell was reached, and by which directions.
    let mut reached = [UNSEEN; SIDE * SIDE];
    let mut by = [0u8; SIDE * SIDE];
    let mut ring = [[0; 2]; RING];
    let mut count = 0;
    let mut every_way = 0u8;
    reached[index([0, 0])] = 0;
    for (k, d) in DIRECTIONS.into_iter().enumerate() {
        if enterable(d) {
            reached[index(d)] = 1;
            by[index(d)] = 1 << k;
            every_way |= 1 << k;
            ring[count] = d;
            count += 1;
        }
    }
    if !view.rules().edge {
        return every_way;
    }
    for step in 1..=FAR {
        let mut nearest = 0u8;
        for &d in &ring[..count] {
            if cell(d, -1) != SOLID {
                nearest |= by[index(d)];
            }
        }
        if nearest != 0 {
            return nearest;
        }
        if step == FAR {
            break;
        }
        let from = ring;
        let last = std::mem::take(&mut count);
        for [dx, dz] in from.into_iter().take(last) {
            let ways = by[index([dx, dz])];
            for [ex, ez] in DIRECTIONS {
                let d = [dx + ex, dz + ez];
                let i = index(d);
                if reached[i] == UNSEEN {
                    if !enterable(d) {
                        reached[i] = CLOSED;
                        continue;
                    }
                    reached[i] = step + 1;
                    ring[count] = d;
                    count += 1;
                }
                if reached[i] == step + 1 {
                    by[i] |= ways;
                }
            }
        }
    }
    every_way
}

/// The cells to ask again after the cell at `p` changed: those that read it.
/// `structural` is [`structural`]'s answer; every edit from outside the rule
/// counts as one, since it asks the cell itself as well.
///
/// Derived from what [`moving_next`] and [`standing_next`] read, and held to it by
/// `the_dependents_cover_what_next_reads`. Whoever changes the rule changes this.
pub fn dependents(
    p: [i32; 3],
    structural: bool,
    mut moving: impl FnMut([i32; 3]),
    mut standing: impl FnMut([i32; 3]),
) {
    let [x, y, z] = p;
    // The cell under it falls while there is water here.
    moving([x, y - 1, z]);
    if !structural {
        for [dx, dz] in DIRECTIONS {
            moving([x + dx, y, z + dz]);
        }
        return;
    }
    // Every search that passes this cell, or that has it for a floor.
    for dx in -READS..=READS {
        let rest = READS - dx.abs();
        for dz in -rest..=rest {
            moving([x + dx, y, z + dz]);
            moving([x + dx, y + 1, z + dz]);
        }
    }
    standing(p);
    standing([x, y + 1, z]);
    // To a river's cell this is the column beside it or over a corner, in its own row or a
    // step up or down.
    for [dx, dz] in DIRECTIONS.into_iter().chain(CORNERS) {
        for dy in -1..=1 {
            standing([x + dx, y + dy, z + dz]);
        }
    }
}

/// How near `chunk` is to the nearest of the `players`' chunks, squared, or
/// `None` where it is too far from all of them for water to run (D11). A pure
/// function of where they are: there is no table of chunks.
pub fn near_a_player(players: &[ChunkCoord], chunk: ChunkCoord) -> Option<i32> {
    players
        .iter()
        .map(|at| [chunk.x - at.x, chunk.y - at.y, chunk.z - at.z])
        .filter(|[x, y, z]| {
            x.abs() <= FLUID_RADIUS_H && y.abs() <= FLUID_RADIUS_V && z.abs() <= FLUID_RADIUS_H
        })
        .map(|[x, y, z]| x * x + y * y + z * z)
        .min()
}

/// The two halves of the rule: each has its own queue, for only the first can
/// latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stratum {
    /// What stands: [`standing_next`].
    Standing,
    /// What moves: [`moving_next`].
    Moving,
}

impl Stratum {
    /// What the cell at `p` becomes when it is asked, if it changes.
    pub fn ask(self, view: &(impl FluidView + ?Sized), p: [i32; 3]) -> Option<Change> {
        let from = view.cell(p);
        let to = match self {
            Stratum::Standing => standing_next(view, p)?,
            Stratum::Moving => moving_next(view, p),
        };
        (to != from).then_some(Change { at: p, from, to })
    }
}

/// A cell that changes: where, from what, into what.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Change {
    pub at: [i32; 3],
    pub from: u8,
    pub to: u8,
}

/// A cell that waits to be asked: by which half of the rule, and on which tick, or
/// `None` where nobody is near enough for water to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub stratum: Stratum,
    pub due: Option<u64>,
    pub at: [i32; 3],
}

/// The cells that wait to be asked. Part of the world's state: it is saved,
/// hashed and carried with it. Ordered throughout, so no machine's hashing
/// decides who is asked first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FluidQueue {
    /// The moving stratum's cells, by the tick they are due.
    ready: BTreeSet<(u64, [i32; 3])>,
    /// The standing stratum's cells, by the tick they are due.
    standing: BTreeSet<(u64, [i32; 3])>,
    /// Cells of either that fell due in a chunk where water does not run now, by
    /// chunk.
    parked: BTreeSet<(ChunkCoord, Stratum, [i32; 3])>,
}

impl FluidQueue {
    /// Asks the [`dependents`] of a cell that changed on tick `now`, a step later.
    pub fn changed(&mut self, p: [i32; 3], structural: bool, now: u64) {
        let due = now + FLUID_TICK;
        dependents(
            p,
            structural,
            |q| {
                self.ready.insert((due, q));
            },
            |q| {
                self.standing.insert((due, q));
            },
        );
    }

    /// The tick on which there is next something to ask, parked cells aside.
    pub fn next_due(&self) -> Option<u64> {
        let first = |cells: &BTreeSet<(u64, [i32; 3])>| cells.first().map(|&(due, _)| due);
        first(&self.ready)
            .into_iter()
            .chain(first(&self.standing))
            .min()
    }

    /// Every cell that waits, in one fixed order: what a save and a hash hold.
    pub fn waiting(&self) -> impl Iterator<Item = Waiting> + '_ {
        let due = |stratum| {
            move |&(due, at): &(u64, [i32; 3])| Waiting {
                stratum,
                due: Some(due),
                at,
            }
        };
        let parked = |&(_, stratum, at): &(ChunkCoord, Stratum, [i32; 3])| Waiting {
            stratum,
            due: None,
            at,
        };
        self.ready
            .iter()
            .map(due(Stratum::Moving))
            .chain(self.standing.iter().map(due(Stratum::Standing)))
            .chain(self.parked.iter().map(parked))
    }

    /// Puts back a cell that waited.
    pub fn wait(&mut self, Waiting { stratum, due, at }: Waiting) {
        let Some(due) = due else {
            let chunk = ChunkCoord::from_block(at[0], at[1], at[2]);
            self.parked.insert((chunk, stratum, at));
            return;
        };
        self.of(stratum).insert((due, at));
    }

    /// The cells of one stratum that are due some tick.
    fn of(&mut self, stratum: Stratum) -> &mut BTreeSet<(u64, [i32; 3])> {
        match stratum {
            Stratum::Standing => &mut self.standing,
            Stratum::Moving => &mut self.ready,
        }
    }

    /// Whether nothing waits at all: the water has settled.
    pub fn is_empty(&self) -> bool {
        self.ready.is_empty() && self.standing.is_empty() && self.parked.is_empty()
    }

    /// Takes the cells of one stratum that are due by `now`, in the order they
    /// fell due, until there are `limit` of them; a cell whose chunk is not awake
    /// is parked instead. Each cell once, by chunk and in a chunk by position.
    fn take(
        &mut self,
        stratum: Stratum,
        now: u64,
        limit: usize,
        awake: impl Fn(ChunkCoord) -> bool,
    ) -> Vec<(ChunkCoord, [i32; 3])> {
        let waiting = match stratum {
            Stratum::Standing => &mut self.standing,
            Stratum::Moving => &mut self.ready,
        };
        let mut taken = BTreeSet::new();
        let mut parked = 0;
        while taken.len() < limit && parked < PARK_CAP {
            let Some(first) = waiting.first().copied().filter(|&(due, _)| due <= now) else {
                break;
            };
            waiting.remove(&first);
            let (_, p) = first;
            let chunk = ChunkCoord::from_block(p[0], p[1], p[2]);
            if awake(chunk) {
                taken.insert((chunk, p));
            } else {
                self.parked.insert((chunk, stratum, p));
                parked += 1;
            }
        }
        taken.into_iter().collect()
    }

    /// Brings back the parked cells of every chunk `near` knows the distance of,
    /// the nearest chunk first and then by coordinate: due a step after `now`, at
    /// most [`PARK_CAP`] of them. Whether that was all of them; if not, ask again
    /// next tick.
    pub fn wake(&mut self, now: u64, near: impl Fn(ChunkCoord) -> Option<i32>) -> bool {
        let first = |chunk| (chunk, Stratum::Standing, [i32::MIN; 3]);
        let last = |chunk| (chunk, Stratum::Moving, [i32::MAX; 3]);
        let mut chunks = Vec::new();
        let mut after = Bound::Unbounded;
        while let Some(&(chunk, ..)) = self.parked.range((after, Bound::Unbounded)).next() {
            chunks.extend(near(chunk).map(|distance| (distance, chunk)));
            after = Bound::Excluded(last(chunk));
        }
        chunks.sort_unstable();
        let mut left = PARK_CAP;
        for (_, chunk) in chunks {
            let here = self.parked.range(first(chunk)..=last(chunk));
            let woken: Vec<_> = here.take(left + 1).copied().collect();
            for &(chunk, stratum, p) in woken.iter().take(left) {
                self.parked.remove(&(chunk, stratum, p));
                self.of(stratum).insert((now + FLUID_TICK, p));
            }
            if woken.len() > left {
                return false;
            }
            left -= woken.len();
        }
        true
    }
}

/// The world [`step`] works on.
pub trait FluidWorld {
    /// What `cells` become, for those that change ([`Stratum::ask`]), all of them
    /// read from the world as it stands. They come by chunk, so that the cells
    /// round a chunk are looked up once; the answers may come in any order.
    fn work_out(&mut self, stratum: Stratum, cells: &[(ChunkCoord, [i32; 3])]) -> Vec<Change>;

    /// Writes `code` into the cell at `p`, as any edit is written.
    fn set(&mut self, p: [i32; 3], code: u8);
}

/// What one tick of the water did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stepped {
    /// How many cells were asked, of what stands and of what moves.
    pub asked_standing: usize,
    pub asked_moving: usize,
    /// The cells that changed: standing water first, then moving, each by
    /// position.
    pub changes: Vec<Change>,
}

/// One tick (`docs/WATER_FLOW.md` §6.3): asks the standing cells that are due, all
/// of them, and then at most `budget` moving ones; writes what changed, and asks
/// for the cells that read it a step later. A cell in a chunk that is not `awake`
/// is parked.
///
/// Each stratum is worked out from one state of the world and written after, so
/// what a tick does is a function of that state and of nothing else: not of the
/// order its cells are worked out in, nor of who works them out.
pub fn step(
    world: &mut impl FluidWorld,
    queue: &mut FluidQueue,
    now: u64,
    budget: usize,
    awake: impl Fn(ChunkCoord) -> bool,
) -> Stepped {
    let mut stepped = Stepped::default();
    for (stratum, limit) in [(Stratum::Standing, STANDING_CAP), (Stratum::Moving, budget)] {
        let cells = queue.take(stratum, now, limit, &awake);
        match stratum {
            Stratum::Standing => stepped.asked_standing = cells.len(),
            Stratum::Moving => stepped.asked_moving = cells.len(),
        }
        let mut found = world.work_out(stratum, &cells);
        found.sort_unstable();
        for change in found {
            let Change { at, from, to } = change;
            world.set(at, to);
            queue.changed(at, structural(from, to), now);
            stepped.changes.push(change);
        }
    }
    stepped
}
