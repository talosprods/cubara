//! A river on a mountain, by the blocks (issue #357, `docs/MOUNTAINS.md` §8.1): the ground the
//! game puts on a summit's flank where a river's line is in reach, beside the maps' own. The maps
//! carry all on a summit along its form, and a river's banks go up along it as well: else the
//! flank lies hundreds of blocks too low near every river, and at the end of its reach it stands
//! back up as a wall.
//!
//! Every property here has been seen to fail with a line no longer carried to the place that is
//! pulled (`carried` in `river_ground.rs`), and with what its own text names; the column that
//! stands alone with the old rule whole: a line that lets go at once as well, and each square of
//! 32 its own steepness. (To see the old rule let `winner` go through every line: the bounds of
//! the short search are those of the new one.)
//!
//! **One making of the squares, three checks**: making them is most of the cost, so all that is
//! asked of them shares them. Each check is a function named after what it holds, and
//! [`a_flank_by_a_river_is_the_mountains`] runs them all, whichever fail.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::hashing::{hash, hi01, lo01};
use super::maps::Maps;
use super::tests_summits::{of_each_kind, top_near};
use crate::worldgen::hydro::Near;
use crate::worldgen::river_ground::{How, Rivers, CLIMBS, PAD, WEIGHED};
use crate::worldgen::{maps_seed, WorldGen, SEA_LEVEL};

/// Places on flanks where a river let go of the mountain, stood alone or left a stair, before its
/// banks went up along the form: the seed of the maps, `x` and `z`.
const PLACES: [(u64, i32, i32); 7] = [
    (maps_seed(crate::DEFAULT_SEED), 4783, 44487),
    (2000, 2849, 7422),
    (5000, 4675, 31793),
    (3000, 6987, 4608),
    (7000, -4468, 6144),
    (2000, -5664, 5792),
    (3000, 39392, 29472),
];

/// Squares on each summit of [`of_each_kind`], from its foot to its top.
const EACH: i64 = 8;

/// A square of columns on a mountain's flank with a river's line in reach.
struct Flank {
    maps: Arc<Maps>,
    /// The first column.
    at: [i32; 2],
    rivers: Rivers,
    /// Per column, row after row: the ground by the blocks, the maps' own (1/256 block above the
    /// sea), and how far the nearest line is.
    blocks: Vec<i32>,
    planes: Vec<i32>,
    to_line: Vec<f64>,
}

impl Flank {
    /// Columns a side: two squares of 32 each way, and a column round them.
    const SIDE: i32 = 66;

    /// The one round `(x, z)`; `None` where no river's line is in reach or a canyon has walls of
    /// its own there (none cuts a summit).
    fn round(maps: &Arc<Maps>, (x, z): (i32, i32)) -> Option<Self> {
        let at = [x, z].map(|v| v.div_euclid(32) * 32 - 1);
        let last = at.map(|v| v + Self::SIDE - 1);
        if maps.canyon_meets(at, last) {
            return None;
        }
        let rivers = Rivers::over(maps, &mut Near::default(), at, last, f64::MAX);
        if rivers.is_empty() {
            return None;
        }
        let gen = WorldGen::with_maps(maps_seed(maps.seed()), maps.clone()).tiled(at, last);
        let tile = maps.view(3, at, last).tile(at, last);
        let columns = || {
            let along = move |z| (at[0]..=last[0]).map(move |x| (x, z));
            (at[1]..=last[1]).flat_map(along)
        };
        Some(Self {
            maps: maps.clone(),
            at,
            blocks: columns().map(|(x, z)| gen.surface_height(x, z)).collect(),
            planes: columns().map(|(x, z)| tile.ground(x, z)).collect(),
            to_line: columns().map(|(x, z)| rivers.to_a_line(x, z)).collect(),
            rivers,
        })
    }

    fn index(i: i32, j: i32) -> usize {
        (j * Self::SIDE + i) as usize
    }

    /// The surface block of the column `k` by the maps alone.
    fn by_maps(&self, k: usize) -> i32 {
        self.planes[k].div_euclid(256) + SEA_LEVEL
    }

    /// How much two columns differ by the blocks, and by the maps.
    fn steps(&self, k: usize, n: usize) -> (i32, i32) {
        let by_blocks = (self.blocks[k] - self.blocks[n]).abs();
        (by_blocks, (self.by_maps(k) - self.by_maps(n)).abs())
    }

    /// Where the column `(i, j)` of the square lies, for a message.
    fn place(&self, i: i32, j: i32) -> String {
        let [x, z] = [self.at[0] + i, self.at[1] + j];
        format!("seed {} ({x}, {z})", self.maps.seed())
    }
}

/// What `ask` says of each of `all`, in their order, four at a time.
fn of_each<T: Sync, U: Send>(all: &[T], ask: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let (next, said) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                let Some(one) = all.get(n) else {
                    return;
                };
                let of_it = ask(one);
                said.lock().expect("no check died").push((n, of_it));
            });
        }
    });
    let mut said = said.into_inner().expect("no check died");
    said.sort_by_key(|&(n, _)| n);
    said.into_iter().map(|(_, of_it)| of_it).collect()
}

/// The squares: those of [`PLACES`], and [`EACH`] a summit by rule where a river is in reach.
fn flanks() -> Vec<Flank> {
    let mut worlds: Vec<Arc<Maps>> = vec![];
    let mut squares: Vec<(Arc<Maps>, (i32, i32), bool)> = vec![];
    for (_, maps, s) in of_each_kind() {
        if !worlds.iter().any(|w| w.seed() == maps.seed()) {
            worlds.push(maps.clone());
        }
        for k in 0..EACH {
            let h = hash(maps.seed() + 733, s.x as i64 + k, s.z as i64);
            let at = |c: f64, part: f64| (c + 0.6 * s.foot * (2.0 * part - 1.0)) as i32;
            squares.push((maps.clone(), (at(s.x, lo01(h)), at(s.z, hi01(h))), false));
        }
    }
    for (seed, x, z) in PLACES {
        if !worlds.iter().any(|w| w.seed() == seed) {
            worlds.push(Maps::for_the_game(seed));
        }
        let maps = worlds.iter().find(|w| w.seed() == seed).expect("a world");
        squares.push((maps.clone(), (x, z), true));
    }
    let made = of_each(&squares, |(maps, at, known)| {
        let flank = Flank::round(maps, *at);
        assert!(flank.is_some() || !known, "no river at {at:?}");
        flank
    });
    made.into_iter().flatten().collect()
}

/// A check of the squares, and what it is called where it fails.
type Check = (&'static str, fn(&[Flank]));

#[test]
fn a_flank_by_a_river_is_the_mountains() {
    let flanks = flanks();
    let checks: [Check; 3] = [
        ("at the reach", a_line_at_the_reach_pulls_nothing_down),
        (
            "on the flank",
            a_flank_by_a_river_has_no_walls_and_no_stairs,
        ),
        (
            "the search",
            the_search_on_a_flank_is_the_full_one_and_short,
        ),
    ];
    let mut failed = vec![];
    for (what, check) in checks {
        if catch_unwind(AssertUnwindSafe(|| check(&flanks))).is_err() {
            failed.push(what);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}

/// **Where a river's reach ends the mountain goes on** ([`PAD`]): the last columns a line can
/// pull lie on the maps' own ground, all but a few blocks, and the step to the next one is no
/// wall. A bank that climbed at the land's steepness alone stood up to 200 blocks lower there
/// than the flank it was cut in.
fn a_line_at_the_reach_pulls_nothing_down(flanks: &[Flank]) {
    let said = of_each(flanks, |f| {
        let (mut last, mut pairs) = (0, 0);
        let mut under = (0, String::new());
        let mut step = (0, String::new());
        for j in 0..Flank::SIDE - 1 {
            for i in 0..Flank::SIDE - 1 {
                let k = Flank::index(i, j);
                if f.to_line[k] <= PAD && f.to_line[k] > PAD - 8.0 {
                    last += 1;
                    let by = f.by_maps(k) - f.blocks[k];
                    if by > under.0 {
                        under = (by, f.place(i, j));
                    }
                }
                for n in [Flank::index(i + 1, j), Flank::index(i, j + 1)] {
                    if (f.to_line[k] <= PAD) == (f.to_line[n] <= PAD) {
                        continue;
                    }
                    pairs += 1;
                    let (by_blocks, by_maps) = f.steps(k, n);
                    if by_blocks - by_maps > step.0 {
                        step = (by_blocks - by_maps, f.place(i, j));
                    }
                }
            }
        }
        (last, pairs, under, step)
    });
    let last: i32 = said.iter().map(|s| s.0).sum();
    let pairs: i32 = said.iter().map(|s| s.1).sum();
    let under = said.iter().map(|s| &s.2).max().expect("a square");
    let step = said.iter().map(|s| &s.3).max().expect("a square");
    eprintln!(
        "{} squares: {last} columns in the last 8 blocks of the reach, {under:?} under the \
         maps at most; {pairs} pairs across its end, {step:?} more than the maps step at most",
        said.len()
    );
    assert!(last > 3_000 && pairs > 500, "{last} columns, {pairs} pairs");
    assert!(under.0 <= 4, "{under:?} blocks under the maps' ground");
    assert!(step.0 <= 4, "a step of {step:?} more than the maps'");
}

/// **No walls, no stairs and no lone columns** on a flank within reach of a river: where the
/// maps' ground is a slope the blocks have no wall, no column stands clear of its four
/// neighbours, and the ground steps no more over the borders of the squares of 32 (the land's
/// steepness is asked once for each) than beside them.
fn a_flank_by_a_river_has_no_walls_and_no_stairs(flanks: &[Flank]) {
    let said = of_each(flanks, |f| {
        let mut wall = (0, String::new());
        let mut lone = (0, String::new());
        let mut stair = (0.0f64, String::new());
        for j in 1..Flank::SIDE - 1 {
            for i in 1..Flank::SIDE - 1 {
                let k = Flank::index(i, j);
                let [right, down] = [Flank::index(i + 1, j), Flank::index(i, j + 1)];
                for n in [right, down] {
                    let (by_blocks, by_maps) = f.steps(k, n);
                    if by_maps <= 5 && by_blocks > wall.0 {
                        wall = (by_blocks, f.place(i, j));
                    }
                }
                let round = [k - 1, right, k - Flank::SIDE as usize, down].map(|n| f.blocks[n]);
                let (most, least) = (round.iter().max(), round.iter().min());
                let over = f.blocks[k] - most.expect("four");
                let clear = over.max(least.expect("four") - f.blocks[k]);
                if clear > lone.0 {
                    lone = (clear, f.place(i, j));
                }
            }
        }
        // Over the border in the middle, in two runs of 32 columns each way: the middle one of
        // what it steps more there than on both sides.
        let b = Flank::SIDE / 2;
        for along_x in [true, false] {
            for run in 0..2 {
                let at = |c: i32, r: i32| {
                    let (i, j) = if along_x { (c, r) } else { (r, c) };
                    Flank::index(i, j)
                };
                let rows = 1 + 32 * run..33 + 32 * run;
                // (The channel and the banks right beside it are the river's own.)
                if rows.clone().any(|r| f.to_line[at(b, r)] < 40.0) {
                    continue;
                }
                let mut more: Vec<f64> = rows
                    .map(|r| {
                        let h = |c: i32| f64::from(f.blocks[at(c, r)]);
                        let beside = (h(b - 1) - h(b - 2) + h(b + 1) - h(b)) / 2.0;
                        h(b) - h(b - 1) - beside
                    })
                    .collect();
                more.sort_by(f64::total_cmp);
                let more = more[16].abs();
                if more > stair.0 {
                    let (i, j) = if along_x {
                        (b, 32 * run)
                    } else {
                        (32 * run, b)
                    };
                    stair = (more, f.place(i, j));
                }
            }
        }
        (wall, lone, stair)
    });
    let wall = said.iter().map(|s| &s.0).max().expect("a square");
    let lone = said.iter().map(|s| &s.1).max().expect("a square");
    let stair = (said.iter().map(|s| &s.2)).max_by(|a, b| a.0.total_cmp(&b.0));
    let stair = stair.expect("a square");
    let found = format!(
        "a wall of {wall:?} where the maps have none, a column alone by {lone:?}, a stair of \
         {stair:?} along the squares of 32"
    );
    eprintln!("at most {found}");
    assert!(wall.0 < 20 && lone.0 < 5 && stair.0 <= 3.0, "{found}");
}

/// **A top stays a top**: by the blocks a summit is as high as by the maps, all but a few, though
/// a stream springs within reach of it. It was up to 106 blocks lower.
#[test]
fn a_river_leaves_a_summit_its_top() {
    let mut lower = vec![];
    for (seed, maps, s) in of_each_kind() {
        let (top, x, z) = top_near(&maps, (s.x, s.z), s.foot as i32 / 4);
        let round = 32; // (`top_near` asks at every 32nd block.)
        let (min, max) = ([x - round, z - round], [x + round, z + round]);
        let gen = WorldGen::with_maps(maps_seed(seed), maps.clone()).tiled(min, max);
        let columns = (min[1]..=max[1]).flat_map(|z| (min[0]..=max[0]).map(move |x| (x, z)));
        let blocks = columns
            .map(|(x, z)| gen.surface_height(x, z) - SEA_LEVEL)
            .max();
        let tile = maps.view(3, min, max).tile(min, max);
        let columns = (min[1]..=max[1]).flat_map(|z| (min[0]..=max[0]).map(move |x| (x, z)));
        let by_maps = columns
            .map(|(x, z)| tile.ground(x, z).div_euclid(256))
            .max();
        let (blocks, by_maps) = (blocks.expect("columns"), by_maps.expect("columns"));
        eprintln!("seed {seed} {s:?}: {blocks} by the blocks, {by_maps} by the maps, {top:.0}");
        lower.push(by_maps - blocks);
    }
    assert!(
        lower.len() >= 6 && lower.iter().all(|&by| by <= 8),
        "{lower:?} blocks lower than the maps say"
    );
}

/// **On a flank too the short search is the full one, and short**: a line is never seen lower
/// than it lies, however far the mountain falls away under the place that looks, and with that
/// the search passes by all but the few lines that can be the lowest. Without it one river cut
/// through a ridge had every line of the square worked out: 306,393 climbs for one chunk's
/// columns, where 6,000 is common.
fn the_search_on_a_flank_is_the_full_one_and_short(flanks: &[Flank]) {
    let said = of_each(flanks, |f| {
        let by = |i: i32, j: i32, how: How| {
            let plane = f.planes[Flank::index(i, j)];
            f.rivers.column_by(f.at[0] + i, f.at[1] + j, plane, how)
        };
        let before = (CLIMBS.get(), WEIGHED.get());
        for j in 0..34 {
            for i in 0..34 {
                by(i, j, How::Winners);
            }
        }
        let after = (CLIMBS.get(), WEIGHED.get());
        // (One column of each square of 8: they share the lines that pull them.)
        for j in (4..Flank::SIDE).step_by(8) {
            for i in (6..Flank::SIDE).step_by(8) {
                let (short, full) = (by(i, j, How::Winners), by(i, j, How::FullWinners));
                assert_eq!(short, full, "{}", f.place(i, j));
            }
        }
        (after.0 - before.0, after.1 - before.1)
    });
    let mut climbs: Vec<u64> = said.iter().map(|s| s.0).collect();
    let mut weighed: Vec<u64> = said.iter().map(|s| s.1).collect();
    climbs.sort_unstable();
    weighed.sort_unstable();
    let n = climbs.len();
    let counts = format!(
        "{n} chunks: climbs {} at the middle, {} at most; lines weighed {} and {}",
        climbs[n / 2],
        climbs[n - 1],
        weighed[n / 2],
        weighed[n - 1]
    );
    eprintln!("{counts}");
    assert!(n > 40 && climbs[n / 2] > 500, "no lines there: {climbs:?}");
    assert!(
        climbs[n / 2] <= 6_000 && climbs[n - 1] <= 30_000,
        "{counts}"
    );
    assert!(weighed[n - 1] <= 50_000, "{counts}");
}
