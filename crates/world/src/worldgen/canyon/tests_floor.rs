//! The floors of the canyons (§12.21.13): one of three to a canyon, drawn from the
//! seed and the climate, the same from every question; what each is made of; and
//! what a player finds there.
//!
//! **One canyon, many checks.** A test canyon takes four seconds to make, so all that is
//! asked of one canyon with one floor shares it: each check is a function named after
//! what it holds, and [`check`] runs them all, whichever fail.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::floor::{
    self, by_a_pool, draw, Down, FloorKind, Floors, Under, Water, Wet, ASIDE, CUT, NEVER, READS,
};
use super::ground::{ground_alone, Shaped};
use super::tests_walls::{canyon_in, fixture, fixture_in, Fixture, SEED};
use super::walls::{Walls, LIST, TERMS};
use super::*;
use crate::worldgen::cracks::{STOREY, STOREY_BASE};
use crate::worldgen::hydro::Near;
use crate::worldgen::map::hashing::{hash, ASKED};
use crate::worldgen::map::maps::{Maps, VALLEY_SQUARE};
use crate::worldgen::river_ground::Rivers;
use crate::worldgen::sinkholes::Sinkhole;
use crate::worldgen::wood_tests::forest;
use crate::worldgen::{maps_seed, Cover, Ground, Level0, WorldGen, GROUND_DIRECTIONS, SEA_LEVEL};
use crate::DEFAULT_SEED;

/// The side of a chunk, blocks.
const CHUNK: i32 = cubara_voxel::Chunk::SIZE as i32;

/// A test canyon with a floor of its own, and what every check asks of it.
struct Floored {
    f: Fixture,
    what: String,
    kind: Kind,
    bottom: FloorKind,
    gen: WorldGen,
    walls: Arc<Walls>,
    /// Its walls over the valley's own ground: the same canyon without that floor.
    bare: Walls,
    /// Its water where it meets other ground, looked at once ([`Floored::water`]).
    seen: OnceCell<Waters>,
}

/// What the water of a canyon does where it comes to other ground or other water: counts,
/// and places of what may not be.
#[derive(Debug, Default)]
struct Waters {
    /// The columns under water, and the pairs of one of them and dry ground lower than its
    /// water where a river of the land steps down.
    wet: usize,
    banks: usize,
    /// The same where nothing explains it: how high the water stands over the ground, the
    /// two columns and what the canyon says of either.
    hangs: Vec<(i32, [i32; 2], Water, Water)>,
    /// By how many blocks the water goes down from a column to the next.
    falls: [usize; 6],
    /// Where that is three or more and the higher water stands, or the canyon has a word in
    /// one that runs: by how many, the higher column and what the canyon says of either.
    steep: Vec<(i32, [i32; 2], Water, Water)>,
    runs_down: Vec<(i32, [i32; 2], Water, Water)>,
    /// Where a pool stands beside a lower one on ground that is the floor's (and not, at the
    /// canyon's two ends, still the bed of the land's river): the higher column of each two.
    /// And those of them where one cannot wade, with how deep both are.
    lips: Vec<[i32; 2]>,
    deep: Vec<([i32; 2], [i32; 2])>,
    /// Where water runs that the canyon has a word in.
    runs: Vec<[i32; 2]>,
    /// By how much more a floor's own ground goes down to the column beside it than the
    /// valley's does there, at most, 1/256 block, and where: from dry ground, and not from
    /// fallen rock.
    sheer: (i32, [i32; 2]),
    /// Where a dry floor has water and no river of the land has any, and how many columns
    /// have it where a wall's foot stood dry in such a river.
    fresh: Vec<[i32; 2]>,
    foot: usize,
    /// The canyon's dry columns with nothing but water round them, over the corners too: a
    /// bank one block wide that runs aslant is none. And no stone of the land's own river,
    /// which lies there without the canyon as well.
    dots: Vec<Dot>,
    /// Where a river of the land runs beside a column whose ground the floor may lower.
    beside: Vec<[i32; 2]>,
}

/// Of a column its ground, its water and what the canyon says of that.
type Column = (i32, Option<i32>, Water);

/// How much of a canyon is looked at in one go: a tile of the land, the columns, and the
/// square that holds them.
struct Patch {
    tile: WorldGen,
    columns: Vec<[i32; 2]>,
    lo: [i32; 2],
    side: i32,
}

/// A dry column with water on all four sides: where, itself, and the four.
type Dot = ([i32; 2], Column, [Option<Column>; 4]);

/// A segment of the trunk: its ends, the floor's half width there and the river's level,
/// 1/256 block.
struct Reach {
    ends: [[f64; 2]; 2],
    half: f64,
    level: f64,
}

/// Where a column lies by the trunk: how far from it and on which side, how far beyond
/// the floor's edge, and the river's level there.
struct By {
    d: f64,
    side: bool,
    beyond: f64,
    level: f64,
}

impl Floored {
    fn new(kind: Kind, bottom: FloorKind) -> Floored {
        let f = fixture_in(Maps::with_canyon_floors(SEED, Floors::All(bottom)), kind);
        Floored::of(format!("{kind:?} {bottom:?}"), f, bottom)
    }

    /// A canyon of the game's own land, wide enough for islands in its river: the test
    /// canyons are not.
    fn of_the_game() -> Floored {
        let river = Floors::All(FloorKind::River);
        let maps = Maps::with_canyon_floors(maps_seed(DEFAULT_SEED), river);
        let f = canyon_in(maps, (-1, 0), 0);
        Floored::of("the game's River".into(), f, FloorKind::River)
    }

    fn of(what: String, f: Fixture, bottom: FloorKind) -> Floored {
        let walls = f.walls();
        Floored {
            what,
            kind: f.canyon().kind,
            bottom,
            gen: f.gen(),
            bare: walls.bare(),
            walls,
            seen: OnceCell::new(),
            f,
        }
    }

    /// Its water at the [`meetings`](Self::meetings): every column there asked once, and
    /// each held against the four beside it.
    fn water(&self) -> &Waters {
        self.seen.get_or_init(|| {
            let r = self.by_kind(160.0, 60.0);
            let mut out = Waters::default();
            for at in self.meetings(r) {
                self.look(at, r, &mut out);
            }
            out
        })
    }

    /// The columns within `r` blocks of `at`.
    fn look(&self, at: [f64; 2], r: f64, out: &mut Waters) {
        let half = r.ceil() as i32;
        let of = Patch {
            tile: self.tile(at, r),
            columns: disc(at, r).collect(),
            lo: at.map(|v| v.floor() as i32 - half),
            side: 2 * half + 1,
        };
        self.look_over(of, out);
    }

    /// Every column of the floor, a cell of it at a time with what lies beside that.
    fn look_everywhere(&self, out: &mut Waters) {
        const SIDE: i32 = LIST + 2;
        for lo in self.walls.floor().expect("a floor").cells() {
            let columns = (0..SIDE * SIDE).map(|k| [lo[0] + k % SIDE, lo[1] + k / SIDE]);
            let of = Patch {
                tile: self.gen.tiled(lo, lo.map(|v| v + SIDE - 1)),
                columns: columns.collect(),
                lo,
                side: SIDE,
            };
            self.look_over(of, out);
        }
    }

    fn look_over(&self, of: Patch, out: &mut Waters) {
        const BESIDE: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
        let Patch {
            tile,
            columns: all,
            lo,
            side,
        } = of;
        let place = |[x, z]: [i32; 2]| {
            let (i, j) = (x - lo[0], z - lo[1]);
            ((0..side).contains(&i) && (0..side).contains(&j)).then(|| (j * side + i) as usize)
        };
        // Of each column its surface, its water and what the canyon says of that; whether
        // the water runs; where its ground is the floor's own that and the valley's; and its
        // surface and its water without the canyon.
        type Seen = (Column, bool, Option<[i32; 2]>, (i32, Option<i32>));
        let mut columns: Vec<Option<Seen>> = vec![None; (side * side) as usize];
        for &p in &all {
            let own = tile.ground_at(p[0], p[1]);
            let (g, river) = tile.carved_at(p[0], p[1]);
            let shaped = tile.with_canyons(g, p[0], p[1]);
            if self.bottom == FloorKind::Dry && own.water.is_some() {
                if river.is_none_or(|b| b.water.is_none()) {
                    out.fresh.push(p);
                }
                out.foot += usize::from(!self.was_wet(&tile, p));
            }
            let word = matches!(
                shaped.water,
                Water::Pool(_) | Water::Joined(..) | Water::Taken(..)
            );
            let ground = word && shaped.cover != Cover::Rubble;
            let ground = ground.then_some([shaped.ground, g]);
            let column = (own.surface, own.water, shaped.water);
            let land = river.map_or((g.div_euclid(256), None), |b| (b.surface, b.water));
            let land = (SEA_LEVEL + land.0, land.1.map(|(top, _)| SEA_LEVEL + top));
            columns[place(p).expect("in the square")] = Some((column, own.flow != 0, ground, land));
        }
        let column = |p: [i32; 2]| place(p).and_then(|k| columns[k]);
        for p in all {
            let ((surface, top, own), runs, ground, was) = column(p).expect("in the square");
            let beside = BESIDE.map(|(i, j)| column([p[0] + i, p[1] + j]));
            for ((bed, other, its), flows, cut, _) in beside.into_iter().flatten() {
                if let (Some(high), Some(low)) = (top, other) {
                    let the_floors = |w| matches!(w, Water::Pool(_) | Water::Joined(..));
                    let pools = !runs && !flows && the_floors(own) && the_floors(its);
                    if pools && high > low {
                        out.lips.push(p);
                        let deep = [high - surface, low - bed];
                        if deep.iter().any(|deep| *deep > 1) {
                            out.deep.push((p, deep));
                        }
                    }
                }
                let Some(([now, was], [there, without])) = ground.zip(cut) else {
                    continue;
                };
                let more = (now - there) - (was - without).abs();
                if top.is_none() {
                    out.sheer = out.sheer.max((more, p));
                }
            }
            let Some(top) = top else {
                let is_wet = |q: [i32; 2]| matches!(column(q), Some(((_, Some(_), _), ..)));
                let round = (-1..=1).flat_map(|j| (-1..=1).map(move |i| [p[0] + i, p[1] + j]));
                let alone = round.filter(|q| *q != p).all(is_wet);
                let known = out.dots.iter().any(|dot| dot.0 == p);
                let river = |q: [i32; 2]| tile.carved_at(q[0], q[1]).1;
                let flows = |q| river(q).is_some_and(|b| b.water.is_some());
                let four = BESIDE.map(|(i, j)| [p[0] + i, p[1] + j]);
                let stone = || !flows(p) && four.into_iter().all(flows);
                if alone && own != Water::Land && !known && !stone() {
                    let beside = beside.map(|n| n.map(|(column, ..)| column));
                    out.dots.push((p, (surface, top, own), beside));
                }
                continue;
            };
            out.wet += 1;
            if runs && own != Water::Land {
                out.runs.push(p);
            }
            for ((surface, other, its), _, _, without) in beside.into_iter().flatten() {
                match other {
                    Some(other) => {
                        out.falls[(top - other).clamp(0, 5) as usize] += 1;
                        if top - other > 2 && (own, its) != (Water::Land, Water::Land) {
                            let of = if runs {
                                &mut out.runs_down
                            } else {
                                &mut out.steep
                            };
                            of.push((top - other, p, own, its));
                        }
                    }
                    None if surface < top => {
                        // (A bank of the land's own river lies a block under its water here
                        // and there in steep land, and no less so where the edge of a floor
                        // has a word in it but leaves both as they were.)
                        let as_ever =
                            top - surface == 1 && was.1 == Some(top) && without == (surface, None);
                        if as_ever || (own, its) == (Water::Land, Water::Land) {
                            out.banks += 1;
                        } else {
                            out.hangs.push((top - surface, p, own, its));
                        }
                    }
                    None => {}
                }
                let cut = matches!(its, Water::Pool(_) | Water::Joined(..) | Water::Wall(..));
                if own == Water::Land && cut {
                    out.beside.push(p);
                }
            }
        }
    }

    /// A number for the wide kind and one for the narrow.
    fn by_kind(&self, wide: f64, narrow: f64) -> f64 {
        match self.kind {
            Kind::Wide => wide,
            Kind::Narrow => narrow,
        }
    }

    /// The share of the canyon's lift at `p`.
    fn lifted(&self, p: [i32; 2]) -> f64 {
        let c = self.f.canyon();
        f64::from(c.lift_at(p[0], p[1])) / f64::from(c.lift)
    }

    /// The column whose ground without canyons is `g` as it is without the floor.
    fn plain(&self, g: i32, x: i32, z: i32) -> Shaped {
        ground_alone(self.f.canyon(), &self.bare, g, x, z)
    }

    /// Whether a river of the land holds water at `p` without the floor.
    fn was_wet(&self, tile: &WorldGen, [x, z]: [i32; 2]) -> bool {
        let (g, river) = tile.carved_at(x, z);
        river.is_some_and(|b| {
            b.water.is_some() && b.surface == self.plain(g, x, z).ground.div_euclid(256)
        })
    }

    /// The columns within `r` blocks of `at`, and a few more, as a job reads them.
    fn tile(&self, at: [f64; 2], r: f64) -> WorldGen {
        let lo = at.map(|v| (v - r).floor() as i32 - 2);
        self.gen.tiled(lo, at.map(|v| (v + r).ceil() as i32 + 2))
    }

    /// The points of the trunk where the canyon is lifted in full, with the floor's half
    /// width, at least `gap` blocks apart.
    fn places(&self, gap: f64) -> Vec<([f64; 2], f64)> {
        let mut out: Vec<([f64; 2], f64)> = Vec::new();
        for p in self.walls.pieces().iter().filter(|p| p.trunk) {
            for q in self.walls.points_of(p) {
                let at = [q.x, q.z];
                let full = self.lifted(at.map(|v| v.floor() as i32)) >= 1.0;
                let far =
                    |o: &[f64; 2]| (o[0] - at[0]).powi(2) + (o[1] - at[1]).powi(2) >= gap * gap;
                if full && out.iter().all(|(o, _)| far(o)) {
                    out.push((at, q.f));
                }
            }
        }
        out
    }

    /// Where the canyon's water comes to other ground or other water, some `r` blocks
    /// apart: at both ends of the lift, and where a side line comes to the floor's edge.
    /// And a place here and there between them.
    fn meetings(&self, r: f64) -> Vec<[f64; 2]> {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for p in self.walls.pieces() {
            for q in self.walls.points_of(p) {
                let at = [q.x, q.z];
                let here = at.map(|v| v.floor() as i32);
                let gap = if p.trunk {
                    match self.lifted(here) {
                        share if share >= 1.0 => 4.0 * r,
                        _ => 1.5 * r,
                    }
                } else {
                    let trunk = self.trunk(at, 700.0);
                    if trunk.is_empty() || by(&trunk, here).beyond.abs() > 0.5 * r {
                        continue;
                    }
                    r
                };
                let far =
                    |o: &[f64; 2]| (o[0] - at[0]).powi(2) + (o[1] - at[1]).powi(2) >= gap * gap;
                if out.iter().all(far) {
                    out.push(at);
                }
            }
        }
        out
    }

    /// The trunk within `r` blocks of `at`.
    fn trunk(&self, at: [f64; 2], r: f64) -> Vec<Reach> {
        let trunk = self.walls.pieces().iter().filter(|p| p.trunk);
        trunk
            .flat_map(|p| self.walls.points_of(p).windows(2))
            .map(|w| Reach {
                ends: [[w[0].x, w[0].z], [w[1].x, w[1].z]],
                half: w[0].f.max(w[1].f),
                level: w[0].l.min(w[1].l),
            })
            .filter(|s| segment_distance(at, s.ends[0], s.ends[1]) <= r)
            .collect()
    }
}

/// Where `p` lies by the nearest of `trunk`.
fn by(trunk: &[Reach], p: [i32; 2]) -> By {
    let p = p.map(f64::from);
    let of = |s: &Reach| segment_distance(p, s.ends[0], s.ends[1]);
    let all = trunk.iter().map(|s| (of(s), s));
    let beyond = all
        .clone()
        .map(|(d, s)| d - s.half)
        .fold(f64::MAX, f64::min);
    let (d, s) = all.min_by(|a, b| a.0.total_cmp(&b.0)).expect("a trunk");
    let [a, b] = s.ends;
    let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    By {
        d,
        side: cross >= 0.0,
        beyond,
        level: s.level,
    }
}

/// The columns within `r` blocks of `at`.
fn disc(at: [f64; 2], r: f64) -> impl Iterator<Item = [i32; 2]> {
    let (x0, z0, n) = (at[0].floor() as i32, at[1].floor() as i32, r.ceil() as i32);
    (-n..=n)
        .flat_map(move |j| (-n..=n).map(move |i| [i, j]))
        .filter(move |[i, j]| f64::from(i * i + j * j) <= r * r)
        .map(move |[i, j]| [x0 + i, z0 + j])
}

/// How far the nearest column that is not `wet` lies from `at`, within 80 blocks.
fn shore(at: [f64; 2], wet: impl Fn([i32; 2]) -> bool) -> f64 {
    let mut best = f64::MAX;
    for p in disc(at, 80.0) {
        let e = [0, 1].map(|a| f64::from(p[a]) + 0.5 - at[a]);
        let d = (e[0] * e[0] + e[1] * e[1]).sqrt();
        if d < best && !wet(p) {
            best = d;
        }
    }
    best
}

fn wet(tile: &WorldGen, p: [i32; 2]) -> bool {
    tile.column(p[0], p[1]).water_top.is_some()
}

/// A check and its name.
type Check = (&'static str, fn(&Floored));

macro_rules! checks {
    ($($name:ident),* $(,)?) => { [$((stringify!($name), $name as fn(&Floored))),*] };
}

/// Makes the canyon and runs every check on it. One that fails is reported in a line as
/// a test's own, so that a log names it.
fn check(kind: Kind, bottom: FloorKind, checks: &[Check]) {
    run(&Floored::new(kind, bottom), checks);
}

fn run(c: &Floored, checks: &[Check]) {
    let mut failed = Vec::new();
    for (name, check) in checks {
        if catch_unwind(AssertUnwindSafe(|| check(c))).is_err() {
            eprintln!("test {name} ({}) ... FAILED", c.what);
            failed.push(*name);
        }
    }
    assert!(failed.is_empty(), "{}: {failed:?}", c.what);
}

#[test]
fn a_narrow_canyon_with_a_river_from_wall_to_wall() {
    check(
        Kind::Narrow,
        FloorKind::River,
        &checks![
            it_is_the_same_from_every_question,
            the_walls_and_the_land_are_as_they_were,
            it_does_not_wear_the_plains_grass,
            a_river_fills_its_canyon_is_deep_and_can_be_left,
            no_cave_opens_in_an_island_or_a_beach,
            the_rock_round_the_river_is_whole,
            no_cave_lies_open_under_the_river,
            a_side_river_runs_on_into_the_water,
            a_brook_runs_out_into_its_river,
            every_lip_can_be_waded_and_walked_up,
            a_bank_is_not_rounded_before_the_lift,
            no_water_hangs,
            no_column_is_dry_between_two_in_the_water,
            the_bounds_hold,
            it_costs_one_read_a_column_and_no_noise,
            the_valleys_level_is_its_rivers,
            the_way_in_goes_by_small_steps,
            a_wood_keeps_to_the_green,
        ],
    );
}

#[test]
fn a_wide_canyon_with_a_river_from_wall_to_wall() {
    check(
        Kind::Wide,
        FloorKind::River,
        &checks![
            it_is_the_same_from_every_question,
            the_walls_and_the_land_are_as_they_were,
            it_does_not_wear_the_plains_grass,
            a_river_fills_its_canyon_is_deep_and_can_be_left,
            no_cave_opens_in_an_island_or_a_beach,
            the_rock_round_the_river_is_whole,
            no_cave_lies_open_under_the_river,
            a_side_river_runs_on_into_the_water,
            a_brook_runs_out_into_its_river,
            every_lip_can_be_waded_and_walked_up,
            the_valley_does_not_show_through,
            a_bank_is_not_rounded_before_the_lift,
            no_water_hangs,
            no_column_is_dry_between_two_in_the_water,
            the_bounds_hold,
            it_costs_one_read_a_column_and_no_noise,
            the_valleys_level_is_its_rivers,
            the_way_in_goes_by_small_steps,
            a_wood_keeps_to_the_green,
        ],
    );
}

/// What is asked of a green floor.
#[test]
fn a_canyon_of_the_game_with_islands_in_its_river() {
    run(
        &Floored::of_the_game(),
        &checks![
            the_islands_are_few_long_and_green,
            no_cave_opens_in_an_island_or_a_beach,
            the_rock_round_the_river_is_whole,
            the_valley_does_not_show_through,
            a_tree_asks_for_a_floor_only_where_a_canyon_is,
            no_water_hangs,
            no_column_is_dry_between_two_in_the_water,
        ],
    );
}

const GREEN: [Check; 13] = checks![
    it_is_the_same_from_every_question,
    the_walls_and_the_land_are_as_they_were,
    it_does_not_wear_the_plains_grass,
    it_has_a_river_of_its_own_and_red_sand_at_its_walls,
    a_side_river_runs_on_into_the_water,
    a_brook_runs_out_into_its_river,
    no_water_hangs,
    no_column_is_dry_between_two_in_the_water,
    the_bounds_hold,
    it_costs_one_read_a_column_and_no_noise,
    the_valleys_level_is_its_rivers,
    the_way_in_goes_by_small_steps,
    a_wood_keeps_to_the_green,
];

#[test]
fn a_narrow_canyon_with_a_green_floor() {
    check(Kind::Narrow, FloorKind::Green, &GREEN);
}

#[test]
fn a_wide_canyon_with_a_green_floor() {
    check(Kind::Wide, FloorKind::Green, &GREEN);
}

/// What is asked of a dry one.
const DRY: [Check; 12] = checks![
    it_is_the_same_from_every_question,
    the_walls_and_the_land_are_as_they_were,
    it_does_not_wear_the_plains_grass,
    it_is_red_sand_with_a_thin_old_bed,
    the_rivers_end_at_its_edge,
    no_water_hangs,
    no_column_is_dry_between_two_in_the_water,
    the_bounds_hold,
    it_costs_one_read_a_column_and_no_noise,
    the_valleys_level_is_its_rivers,
    the_way_in_goes_by_small_steps,
    a_wood_keeps_to_the_green,
];

#[test]
fn a_narrow_canyon_with_a_dry_floor() {
    check(Kind::Narrow, FloorKind::Dry, &DRY);
}

#[test]
fn a_wide_canyon_with_a_dry_floor() {
    check(Kind::Wide, FloorKind::Dry, &DRY);
}

/// From a tile, a tile beside it, a far quad and a lone column: the ground, what it
/// wears and the water on it.
fn it_is_the_same_from_every_question(c: &Floored) {
    let mut at = c.f.floor_points(2);
    at.extend(c.f.wall_points(2));
    let (mut mine, mut still) = (0, 0);
    for [x, z] in at {
        let (min, max) = ([x - 40, z - 40], [x + 39, z + 39]);
        let (tile, beside) = (
            c.gen.tiled(min, max),
            c.gen.tiled([x - 7, z - 90], [x + 80, z + 9]),
        );
        let quads = [8, 16].map(|q| c.gen.lod(q, min, max));
        for z in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                let lone = c.gen.column(x, z);
                assert_eq!(tile.column(x, z), lone, "{}: a tile at {x} {z}", c.what);
                if x >= min[0] + 33 && z < min[1] + 50 {
                    assert_eq!(beside.column(x, z), lone, "{}: beside {x} {z}", c.what);
                }
                for q in &quads {
                    assert_eq!(q.column(x, z), lone, "{}: a quad at {x} {z}", c.what);
                }
                mine += usize::from(lone.cover.loose().is_some());
                still += usize::from(lone.water_top.is_some() && lone.flow == 0);
            }
        }
    }
    eprintln!(
        "{}: {mine} columns of its own, {still} under still water",
        c.what
    );
    // (Of these least counts, here and below: about half of what the test canyons hold, so
    // that a check that no longer sees what it is about goes red.)
    assert!(mine > 3_500, "{}: {mine} columns of its own", c.what);
    let kept = if c.bottom == FloorKind::Dry {
        still == 0
    } else {
        still > 2_000
    };
    assert!(kept, "{}: {still} under still water", c.what);
}

/// Against the same canyon without a floor of its own: outside the floor and the foot of
/// its walls not one column differs, no column stands over the lifted land, only fallen
/// rock, a river's bars and its banks and the sand of a dry bed lie higher than the
/// valley did, and only a river's bed lies lower, with the foot of the wall that now
/// goes down to it: never under the river's own level, so never a dry hole beside the
/// water. So a side canyon's floor is what it was as well. And fallen rock stands no
/// higher than it falls.
fn the_walls_and_the_land_are_as_they_were(c: &Floored) {
    let (mut same, mut higher, mut lower) = (0, 0, 0);
    let mut wrong: Vec<String> = Vec::new();
    let mut at = c.f.wall_points(4);
    at.extend(c.f.floor_points(2));
    // How far fallen rock can stand up a wall of `s`: it falls at 0.72 a block from the
    // wall's foot on, and starts at most a seventh of the lift up.
    let canyon = c.f.canyon();
    let foot = 0.14 * f64::from(canyon.lift) / 256.0 / (canyon.steep * 0.45 - 0.72);
    let reach = foot + c.by_kind(32.0, 12.0) + 12.0;
    for [x0, z0] in at {
        let trunk = c.trunk([f64::from(x0), f64::from(z0)], 1_000.0);
        for z in (z0 - 200..z0 + 200).step_by(3) {
            for x in (x0 - 200..x0 + 200).step_by(3) {
                let g = c.f.g(x, z);
                let own = c.f.maps.canyon_column(g, x, z);
                let was = c.plain(g, x, z);
                if (own.ground, own.cover) == (was.ground, was.cover) {
                    same += 1;
                    continue;
                }
                let By { beyond, level, .. } = by(&trunk, [x, z]);
                let top = g + canyon.lift_at(x, z);
                higher += usize::from(own.ground > was.ground);
                lower += usize::from(own.ground < was.ground);
                // The floor's own, and not a wall's where the floor has a say on the water.
                // (On the floor the way down to its pool from high land is bare rock too.)
                let of_a_wall = match own.cover {
                    Cover::Bench => true,
                    Cover::Bare => beyond >= 0.0,
                    _ => false,
                };
                let of_the_floor =
                    !matches!(own.water, Water::Land | Water::Wall(..)) && !of_a_wall;
                // (Where the lift ends a floor is no higher than the land there.)
                let laid = own.ground == top
                    || own.cover == Cover::Rubble
                    || of_the_floor
                    || (c.bottom, own.cover) == (FloorKind::Dry, Cover::RedSand);
                let deep = of_the_floor || f64::from(own.ground) >= level.floor() - 1.0;
                // At the wall's foot a seventh of the lift over the ground at most, and
                // from there on up the wall as it lies.
                let fallen = level.max(f64::from(g))
                    + 0.14 * f64::from(canyon.lift)
                    + 256.0 * (0.72 * beyond.max(0.0) + 4.0);
                let how = if own.ground > top {
                    "over the land"
                } else if beyond > reach {
                    "far from the floor"
                } else if own.ground > was.ground && !laid {
                    "raised"
                } else if own.cover == Cover::Rubble && f64::from(own.ground) > fallen {
                    "piled up"
                } else if own.ground < was.ground && !deep {
                    "cut"
                } else {
                    continue;
                };
                wrong.push(format!(
                    "{how} at {x} {z}, {beyond:.1} from the floor: {own:?}, was {was:?}"
                ));
            }
        }
    }
    eprintln!("{}: same {same}, higher {higher}, lower {lower}", c.what);
    assert!(
        wrong.is_empty(),
        "{}: {} columns, the first {:#?}",
        c.what,
        wrong.len(),
        &wrong[..wrong.len().min(6)]
    );
    assert!(same > 20_000, "{}: {same} the same", c.what);
    // (How many it raises goes by the valley the canyon stands in.)
    let least = c.by_kind(600.0, 100.0) as usize;
    assert!(higher > least, "{}: {higher} higher", c.what);
    assert!(lower > 2_500, "{}: {lower} lower", c.what);
}

/// Where the canyon is lifted in full: of the floor's columns, those that wear the
/// land's own grass, dry. (A green floor's lush strip is grass; it is a strip.) And none
/// is the valley's own ground in the midst of the floor, as where another line's square
/// lay on it.
fn it_does_not_wear_the_plains_grass(c: &Floored) {
    let (mut all, mut grass, mut land, mut worst) = (0usize, 0usize, 0usize, 0.0f64);
    for (at, half) in c.places(900.0) {
        let r = half.min(100.0);
        let tile = c.tile(at, r);
        let trunk = c.trunk(at, 2.0 * r + 40.0);
        let (mut here, mut green) = (0usize, 0usize);
        for p in disc(at, r) {
            let col = tile.column(p[0], p[1]);
            here += 1;
            green += usize::from(col.water_top.is_none() && col.cover.loose().is_none());
            land += usize::from(col.cover == Cover::Land && by(&trunk, p).beyond < -3.0);
        }
        all += here;
        grass += green;
        worst = worst.max(green as f64 / here as f64);
    }
    let share = grass as f64 / all as f64;
    eprintln!(
        "{}: {:.0}% grass, {:.0}% at most, {land} of {all} the valley's",
        c.what,
        100.0 * share,
        100.0 * worst
    );
    let most = match c.bottom {
        FloorKind::Green => 0.75,
        _ => 0.1,
    };
    assert!(share < most, "{}: {share:.2} of the floor is grass", c.what);
    assert!(land * 100 < all, "{}: {land} of {all} the valley's", c.what);
}

fn a_river_fills_its_canyon_is_deep_and_can_be_left(c: &Floored) {
    let (mut all, mut under, mut deep, mut shores) = (0usize, 0usize, 0usize, 0usize);
    let places = c.places(800.0);
    for (at, half) in &places {
        let r = half.min(200.0);
        let tile = c.tile(*at, r);
        let mut shore = false;
        for [x, z] in disc(*at, r).filter(|p| (p[0] + p[1]) % 2 == 0) {
            let col = tile.column(x, z);
            all += 1;
            if let Some(top) = col.water_top {
                under += 1;
                // Too deep to stand in.
                deep += usize::from(top - col.surface >= 2);
                continue;
            }
            // Dry ground one can climb onto from the water beside it.
            shore = shore
                || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(i, j)| {
                    let n = tile.column(x + i, z + j);
                    n.water_top.is_some_and(|top| col.surface <= top + 1)
                });
        }
        shores += usize::from(shore);
    }
    let share = |n: usize| n as f64 / all as f64;
    eprintln!(
        "{}: {:.0}% of the floor under water, {:.0}% too deep to stand in, a shore at {shores} of {} places",
        c.what,
        100.0 * share(under),
        100.0 * share(deep),
        places.len()
    );
    assert!(share(under) > 0.8, "{}: {:.2} wet", c.what, share(under));
    assert!(share(deep) > 0.7, "{}: {:.2} deep", c.what, share(deep));
    assert!(3 * shores >= places.len(), "{}: {shores} shores", c.what);
}

/// Whatever stands dry in the stream, off the sand at the walls' feet, is an island of its
/// own and never a crumb: long, sand round a green top and nothing else, and open water
/// between it and the next. Looked for along the whole canyon in the floor's own record,
/// and each then asked of the game.
fn the_islands_are_few_long_and_green(c: &Floored) {
    const APART: i32 = 4;
    // The land round the floor, higher than any water: where it goes over into the floor
    // a beach is the land's and no island.
    #[derive(Clone, Copy, PartialEq)]
    enum Is {
        Wet,
        Dry,
        AtAWall,
    }
    let floor = c.walls.floor().expect("a floor");
    let [lo, hi] = floor.area();
    let [w, h] = [0, 1].map(|a| (hi[a] - lo[a]) / APART + 1);
    let place = |[i, j]: [i32; 2]| {
        ((0..w).contains(&i) && (0..h).contains(&j)).then(|| (j * w + i) as usize)
    };
    let of = |k: i32| {
        // The floor's own ground, with a valley round it that is a little over its water.
        let under = |g: i32| floor.under(g, lo[0] + k % w * APART, lo[1] + k / w * APART);
        let level = match under(0).water {
            Water::Taken(level, _) | Water::Joined(level, _) => level,
            Water::Pool(level) | Water::Wall(level, _) => level,
            _ => 0,
        };
        let u = under((level + 4) * 256);
        match u.water {
            _ if !u.inside => Is::AtAWall,
            Water::Pool(level) | Water::Joined(level, _) if u.ground < level * 256 => Is::Wet,
            _ => Is::Dry,
        }
    };
    let is: Vec<Is> = (0..w * h).map(of).collect();
    let mut seen = vec![false; is.len()];
    let mut islands: Vec<Vec<[i32; 2]>> = Vec::new();
    for (k, here) in is.iter().enumerate() {
        if *here != Is::Dry || seen[k] {
            continue;
        }
        seen[k] = true;
        let mut patch = vec![[k as i32 % w, k as i32 / w]];
        // (Within eight blocks of a wall's foot it is the sand there.)
        let (mut beach, mut n) = (false, 0);
        while n < patch.len() {
            let [i, j] = patch[n];
            n += 1;
            for (p, q) in (-2..=2).flat_map(|q: i32| (-2..=2).map(move |p: i32| (p, q))) {
                let at = [i + p, j + q];
                let Some(next) = place(at) else {
                    beach = true;
                    continue;
                };
                beach |= is[next] == Is::AtAWall;
                if p.abs() + q.abs() == 1 && is[next] == Is::Dry && !seen[next] {
                    seen[next] = true;
                    patch.push(at);
                }
            }
        }
        if !beach {
            let block = |p: &[i32; 2]| [lo[0] + p[0] * APART, lo[1] + p[1] * APART];
            islands.push(patch.iter().map(block).collect());
        }
    }
    let span = |island: &[[i32; 2]], a: usize| {
        let of = island.iter().map(|p| p[a]);
        [
            of.clone().min().expect("a patch"),
            of.max().expect("a patch"),
        ]
    };
    let mut middles: Vec<[i32; 2]> = Vec::new();
    for island in &islands {
        let (x, z) = (span(island, 0), span(island, 1));
        let long = (x[1] - x[0]).max(z[1] - z[0]);
        let columns = island.len() as i32 * APART * APART;
        eprintln!(
            "{}: {columns} columns, {long} long, from {:?}",
            c.what, island[0]
        );
        middles.push([(x[0] + x[1]) / 2, (z[0] + z[1]) / 2]);
        // Longer than a hundred blocks, and thirty wide over all of that.
        assert!(
            long >= 100 && columns > 30 * long,
            "a crumb: {columns} columns, {long} long"
        );
        let tile = c.gen.tiled([x[0], z[0]], [x[1], z[1]]);
        let columns = island.iter().map(|p| (p, tile.column(p[0], p[1])));
        let (dry, odd): (Vec<_>, Vec<_>) = columns
            .map(|(p, col)| (p, col.surface - SEA_LEVEL, col.water_top, col.cover))
            .partition(|(_, _, water, cover)| {
                water.is_none() && [Cover::Sand, Cover::Lush].contains(cover)
            });
        let some = &odd[..odd.len().min(8)];
        assert!(odd.is_empty(), "of {}, {}: {some:?}", dry.len(), odd.len());
        let green = dry.iter().filter(|of| of.3 == Cover::Lush).count();
        assert!(green > island.len() / 3, "{green} of {}", island.len());
    }
    for (k, a) in middles.iter().enumerate() {
        for b in &middles[k + 1..] {
            let apart = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
            assert!(apart > 150, "two beside each other at {a:?}");
        }
    }
    // A few to a canyon: fewer than one to eight hundred blocks of it.
    let (count, places) = (islands.len(), c.places(800.0).len());
    assert!((3..=places).contains(&count), "{count} islands, {places}");
}

/// The river 20 to 30 blocks wide in a wide canyon and half that in a narrow one, or a
/// little wider than the one that runs in where that is as wide itself; sand along it,
/// green behind the sand and red sand at the walls' feet. (Between a large river and the
/// walls of a narrow canyon there is no room for much green: a strip here and there.)
fn it_has_a_river_of_its_own_and_red_sand_at_its_walls(c: &Floored) {
    let (least, most) = (c.by_kind(20.0, 9.0), c.by_kind(32.0, 18.0));
    let (mut shores, mut sandy, mut edge, mut red) = (0usize, 0usize, 0usize, 0usize);
    let (mut near, mut lush) = (0usize, 0usize);
    let mut wides = Vec::new();
    for (at, half) in c.places(c.by_kind(900.0, 450.0)) {
        let tile = c.tile(at, half.max(80.0) + 4.0);
        // As wide as twice the way from the river's line to the nearest dry ground: what
        // else holds water there does not count, as a round of water would count a bend
        // twice.
        let wide = 2.0 * shore(at, |p| wet(&tile, p));
        let was = 2.0 * shore(at, |p| c.was_wet(&tile, p));
        assert!(
            wide >= least.max(was) && wide <= most.max(was + 10.0),
            "{}: {wide:.0} wide at {at:?}, and {was:.0} without its floor",
            c.what
        );
        wides.push(wide);
        // From the river's bank on: the shore, and what lies behind its sand.
        let bank = 0.5 * wide;
        let shore = bank + c.by_kind(8.0, 4.0);
        // (In a narrow canyon right behind the sand: from five blocks on it is the walls'
        // feet, and those are red.)
        let green = bank + c.by_kind(14.0, 2.0)..bank + c.by_kind(45.0, 4.0);
        let trunk = c.trunk(at, half + 200.0);
        for p in disc(at, half + 4.0).filter(|p| (p[0] + 3 * p[1]) % 7 == 0) {
            let col = tile.column(p[0], p[1]);
            if col.water_top.is_some() {
                continue;
            }
            let By { d, beyond, .. } = by(&trunk, p);
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .any(|(i, j)| wet(&tile, [p[0] + i, p[1] + j]));
            if d < shore && beside {
                shores += 1;
                sandy += usize::from(col.cover == Cover::Sand);
            }
            if green.contains(&d) && beyond < -3.0 {
                near += 1;
                lush += usize::from(col.cover == Cover::Lush);
            }
            if (-c.by_kind(34.0, 5.0)..-2.0).contains(&beyond) {
                edge += 1;
                red += usize::from(matches!(col.cover, Cover::RedSand | Cover::Rubble));
            }
        }
    }
    wides.sort_by(f64::total_cmp);
    let of = |n: usize, all: usize| n as f64 / all.max(1) as f64;
    eprintln!(
        "{}: {:.0} to {:.0} wide, {:.2} of {shores} shore sand, {:.2} of {near} green, {:.2} of {edge} red",
        c.what,
        wides[0],
        wides[wides.len() - 1],
        of(sandy, shores),
        of(lush, near),
        of(red, edge)
    );
    assert!(
        shores > c.by_kind(400.0, 100.0) as usize && of(sandy, shores) > 0.85,
        "{}: {sandy} of {shores}",
        c.what
    );
    assert!(
        of(lush, near) > c.by_kind(0.9, 0.2),
        "{}: {lush} of {near}",
        c.what
    );
    assert!(
        of(red, edge) > c.by_kind(0.9, 0.45),
        "{}: {red} of {edge}",
        c.what
    );
}

/// The dry ground a canyon's river made is whole: no pit in it, near or in the record far
/// terrain is drawn from. Trees do stand on it. Asked a chunk at a time, as the game does.
fn no_cave_opens_in_an_island_or_a_beach(c: &Floored) {
    let mut dry = 0usize;
    for (at, half) in c.places(1_600.0) {
        let r = half + 10.0;
        let tile = c.tile(at, r);
        let mut chunks: BTreeMap<[i32; 2], Vec<[i32; 2]>> = BTreeMap::new();
        for p in disc(at, r).filter(|p| (p[0] + p[1]) % 2 == 0) {
            let col = tile.column(p[0], p[1]);
            if col.water_top.is_none() && matches!(col.cover, Cover::Sand | Cover::Lush) {
                let chunk = p.map(|v| v.div_euclid(CHUNK));
                chunks.entry(chunk).or_default().push(p);
            }
        }
        for (chunk, columns) in chunks {
            let min = chunk.map(|v| v * CHUNK);
            let own = c.gen.tiled(min, min.map(|v| v + CHUNK - 1));
            for [x, z] in columns {
                let col = own.column(x, z);
                dry += 1;
                assert_eq!(col.top, col.surface, "a pit at {x} {z}");
                assert_eq!(col, tile.column(x, z), "a chunk's own at {x} {z}");
                assert!(!own.ground_at(x, z).in_a_river(), "no tree at {x} {z}");
            }
        }
    }
    eprintln!("{}: {dry} columns of sand and green, whole", c.what);
    // (A test canyon's river from wall to wall has beaches and no island.)
    let least = match c.bottom {
        FloorKind::River => c.by_kind(7_000.0, 450.0),
        _ => c.by_kind(25_000.0, 450.0),
    };
    assert!(dry > least as usize, "{}: {dry}", c.what);
}

/// **The rock round a river from wall to wall is whole**, over its whole width: eight blocks
/// of it under the bed, and no hollow beside the water, at the foot of a wall or under a
/// beach. Caves do run below and behind it. Asked a chunk at a time, as the game does, and
/// once more with no river's line in reach: a floor may lie 500 blocks from its line and a
/// tile knows the lines within 256, but no test canyon is as wide.
fn the_rock_round_the_river_is_whole(c: &Floored) {
    /// How far under the water's top is looked, and how many chunks at a place.
    const DEEP: i32 = 40;
    const CHUNKS: f64 = 40.0;
    let mut near = Near::default();
    // Of the river's middle half and of the rest: its columns, and those over a cave that
    // comes up to the roof.
    let (mut wet, mut over) = ([0usize; 2], [0usize; 2]);
    // The hollow blocks no higher than the water in the dry columns by it; and with no line in
    // reach the columns of the river, and those that hold it back.
    let (mut behind, mut alone) = (0usize, [0usize; 2]);
    for (at, half) in c.places(1_600.0) {
        let r = half + 24.0;
        let trunk = c.trunk(at, r + 100.0);
        let every = (std::f64::consts::PI * r * r / f64::from(CHUNK * CHUNK) / CHUNKS).max(1.0);
        let chunks: BTreeSet<[i32; 2]> = disc(at, r)
            .map(|p| p.map(|v| v.div_euclid(CHUNK)))
            .filter(|[i, j]| (3 * i + 5 * j).rem_euclid(every.round() as i32) == 0)
            .collect();
        for chunk in chunks {
            let min = chunk.map(|v| v * CHUNK);
            let max = min.map(|v| v + CHUNK - 1);
            let (lo, hi) = (min.map(|v| v - 1), max.map(|v| v + 1));
            let own = c.gen.tiled(lo, hi);
            let no_line = Rivers::over_lakes(&c.f.maps, &mut near, lo, hi, 1);
            let far = WorldGen {
                rivers: Some(Arc::new(no_line)),
                canyon: c.f.maps.canyon_patch(lo, hi, true, 0.0),
                ..own.clone()
            };
            let round = (lo[1]..=hi[1]).flat_map(|z| (lo[0]..=hi[0]).map(move |x| [x, z]));
            let mut top: Option<i32> = None;
            for [x, z] in round {
                let ground = own.ground_at(x, z);
                top = top.max(ground.water);
                // Nothing that holds water back is asked for above the bound, neither
                // here nor by the coarse levels.
                let held = ground.water.max(ground.bank);
                if let Some(level) = held.filter(|_| far.ground_at(x, z) == ground) {
                    let bound = far.water_bound();
                    assert!(level <= bound, "{level} over {bound} at {x} {z}");
                    alone[usize::from(ground.water.is_none())] += 1;
                }
            }
            let Some(top) = top else {
                continue;
            };
            let own = own.over_caves([min[0], top - DEEP, min[1]], [max[0], top, max[1]]);
            for [x, z] in (min[1]..=max[1]).flat_map(|z| (min[0]..=max[0]).map(move |x| [x, z])) {
                let ground = own.ground_at(x, z);
                let beside = GROUND_DIRECTIONS.map(|[i, j]| own.ground_at(x + i, z + j));
                let outer = usize::from(by(&trunk, [x, z]).beyond > -half / 2.0);
                wet[outer] += usize::from(ground.water.is_some());
                let mut comes_up = false;
                for y in top - DEEP..=top.min(ground.surface) {
                    let its = own.level0(x, y, z, ground, &|d| beside[d]);
                    if matches!(its, Level0::Ground | Level0::Sealed) {
                        continue;
                    }
                    let by_water = |g: &Ground| y > g.surface && g.water.is_some_and(|w| y <= w);
                    assert!(
                        !beside.iter().any(by_water),
                        "water beside a hollow at {x} {y} {z}"
                    );
                    if ground.water.is_some() {
                        let rock = ground.surface - y;
                        assert!(
                            rock >= 8,
                            "{rock} blocks of rock under the bed at {x} {y} {z}"
                        );
                        comes_up |= rock < 16;
                    } else {
                        behind += 1;
                    }
                }
                over[outer] += usize::from(comes_up);
            }
        }
    }
    eprintln!(
        "{}: {wet:?} columns of the river, in its middle and outside that, {over:?} of them over \
         a cave; {behind} blocks hollow behind the shore under its level; {alone:?} columns of \
         water and of its banks with no line in reach",
        c.what
    );
    assert!(
        over.iter().all(|n| *n > 0),
        "{}: no cave under it, {over:?}",
        c.what
    );
    assert!(behind > 0, "{}: no cave behind its shore", c.what);
    assert!(alone[0] > 0 && alone[1] > 0, "{}: {alone:?} alone", c.what);
}

/// Where the land's own side rivers run over the floor of the valley, a floor with water
/// takes at most a few blocks of them away, in a step down.
fn a_side_river_runs_on_into_the_water(c: &Floored) {
    let mut met = 0;
    for p in c.walls.pieces().iter().filter(|p| !p.trunk) {
        let (mut gap, mut before) = (0, false);
        for w in c.walls.points_of(p).windows(2) {
            // Down at the level the line has without the canyon.
            if w[0].u > 0.0 || w[1].u > 0.0 {
                continue;
            }
            let d = [w[1].x - w[0].x, w[1].z - w[0].z];
            let n = (d[0].abs().max(d[1].abs())).ceil().max(1.0) as i32;
            for k in 0..n {
                let t = f64::from(k) / f64::from(n);
                let at = [w[0].x + d[0] * t, w[0].z + d[1] * t];
                let at = at.map(|v| v.floor() as i32);
                if !c.was_wet(&c.gen, at) {
                    continue;
                }
                if wet(&c.gen, at) {
                    (gap, before) = (0, true);
                    met += 1;
                } else {
                    gap += 1;
                }
                assert!(
                    !before || gap <= 4,
                    "{}: {gap} blocks without water at {at:?}",
                    c.what
                );
            }
        }
    }
    eprintln!("{}: {met} columns of side rivers", c.what);
    assert!(met > 35, "{}: {met} columns of side rivers", c.what);
}

/// Of the brooks that run over the valley's floor into its river, each still hangs
/// together with the river of a green floor, or with one from wall to wall: none ends on the
/// sand beside it. (Where a wall's fallen rock lies over one, it comes out from under that.
/// And where a river fills the canyon no more is left of the valley's own.)
fn a_brook_runs_out_into_its_river(c: &Floored) {
    let mut met = 0;
    for (at, half) in c.places(900.0) {
        let r = half.min(160.0);
        let tile = c.tile(at, r);
        let here: HashSet<[i32; 2]> = disc(at, r).collect();
        // The water that hangs together with the river's in the middle.
        let joined = |wet: &dyn Fn([i32; 2]) -> bool| {
            let mut all: Vec<[i32; 2]> = disc(at, 12.0).filter(|p| wet(*p)).collect();
            let mut seen: HashSet<[i32; 2]> = all.iter().copied().collect();
            let mut k = 0;
            while k < all.len() {
                let [x, z] = all[k];
                k += 1;
                for q in disc([f64::from(x), f64::from(z)], 1.5) {
                    if here.contains(&q) && !seen.contains(&q) && wet(q) {
                        seen.insert(q);
                        all.push(q);
                    }
                }
            }
            seen
        };
        let now = joined(&|p| wet(&tile, p));
        let was = joined(&|p| c.was_wet(&tile, p));
        let trunk = c.trunk(at, r + 200.0);
        met += was.iter().filter(|p| by(&trunk, **p).d > 40.0).count();
        let covered = |p: &[i32; 2]| tile.column(p[0], p[1]).cover == Cover::Rubble;
        let mut lost: Vec<_> = was.iter().filter(|p| !now.contains(*p)).collect();
        let off = match c.bottom {
            FloorKind::River => c.by_kind(40.0, 16.0),
            _ => 0.0,
        };
        lost.retain(|p| !covered(p) && by(&trunk, **p).d >= off);
        lost.sort_unstable();
        assert!(
            lost.is_empty(),
            "{}: {} of {} columns cut off round {at:?}, {:?}",
            c.what,
            lost.len(),
            was.len(),
            &lost[..lost.len().min(6)]
        );
    }
    eprintln!("{}: {met} columns of brooks", c.what);
    assert!(
        c.kind == Kind::Narrow || met > 200,
        "{}: {met} columns of brooks",
        c.what
    );
}

/// No water where the canyon is lifted in full; red sand, and only in the bed the river
/// left, along its line, gravel in tongues and mud in the pools it dried up in.
fn it_is_red_sand_with_a_thin_old_bed(c: &Floored) {
    // Half the bed at its widest is 25 blocks and the lattice blurs it by 11. And it lies
    // along the river's line evened out over 0.6 of the floor's half width either way,
    // which cuts a right-angled bend of the trunk by a quarter of that: by 26.
    let bed = c.by_kind(64.0, 20.0);
    let mut of = [0usize; 9];
    for (at, half) in c.places(c.by_kind(900.0, 150.0)) {
        let r = half - 2.0;
        let tile = c.tile(at, r);
        let trunk = c.trunk(at, r + 200.0);
        for p in disc(at, r).filter(|p| (p[0] + 3 * p[1]) % 7 == 0) {
            let col = tile.column(p[0], p[1]);
            // A dry floor brings no water. Beyond its edge a river of the land runs
            // as it does, and the disc reaches past the edge where the floor bends.
            let floor = c.walls.floor().expect("a floor");
            assert!(
                col.water_top.is_none() || floor.is_beyond_its_edge(p[0], p[1]),
                "{}: water on the floor at {p:?}",
                c.what
            );
            of[col.cover as usize] += 1;
            if matches!(col.cover, Cover::Gravel | Cover::Mud) {
                let d = by(&trunk, p).d;
                assert!(
                    d < bed,
                    "{}: {:?} {d:.0} from the old river",
                    c.what,
                    col.cover
                );
            }
        }
    }
    let all: usize = of.iter().sum();
    let share = |cover: Cover| of[cover as usize] as f64 / all as f64;
    eprintln!(
        "{}: {:.3} red sand, {:.3} rubble, {:.3} gravel, {:.3} mud",
        c.what,
        share(Cover::RedSand),
        share(Cover::Rubble),
        share(Cover::Gravel),
        share(Cover::Mud)
    );
    assert!(
        share(Cover::RedSand) + share(Cover::Rubble) > 0.8,
        "{}: {of:?}",
        c.what
    );
    for cover in [Cover::Gravel, Cover::Mud] {
        assert!(
            (0.004..c.by_kind(0.03, 0.1)).contains(&share(cover)),
            "{}: {cover:?} in {of:?}",
            c.what
        );
    }
}

/// The river that runs into the canyon and out of it ends behind a bar, in still water as
/// high as it came, and so does a side river from outside. Where the land is not lifted
/// yet, or outside the floor, it is as it was; on the floor there is none.
fn the_rivers_end_at_its_edge(c: &Floored) {
    let (mut as_it_was, mut still, mut dry) = (0usize, 0usize, 0usize);
    for p in c.walls.pieces().iter().filter(|p| p.trunk || p.umax == 0.0) {
        for q in c.walls.points_of(p).iter().step_by(2) {
            let at = [q.x, q.z].map(|v| v.floor() as i32);
            if !c.was_wet(&c.gen, at) {
                continue;
            }
            let col = c.gen.column(at[0], at[1]);
            let lifted = c.lifted(at);
            let trunk = c.trunk([q.x, q.z], 700.0);
            // (A side river comes from farther away than that.)
            let beyond = if trunk.is_empty() {
                f64::MAX
            } else {
                by(&trunk, at).beyond
            };
            let outside = !p.trunk && beyond > c.by_kind(32.0, 12.0);
            if lifted == 0.0 || outside {
                as_it_was += 1;
                assert!(
                    col.water_top.is_some() && col.flow != 0,
                    "{}: {at:?} {col:?}",
                    c.what
                );
            } else if lifted > 0.6 && beyond < -c.by_kind(8.0, 4.0) {
                dry += 1;
                assert_eq!(col.water_top, None, "{}: water at {at:?}", c.what);
            } else {
                still += usize::from(col.water_top.is_some() && col.flow == 0);
            }
        }
    }
    eprintln!(
        "{}: of the rivers' points {as_it_was} as they were, {still} still, {dry} dry",
        c.what
    );
    assert!(as_it_was > 200, "{}: {as_it_was} as they were", c.what);
    assert!(still > 30 && dry > 1_500, "{}: {still} {dry}", c.what);
}

/// Where a river fills a wide canyon the valley whose ground is gone does not come up
/// through it, however high that stood over the pool: what lies under water beside a low
/// valley does so beside one 40 blocks high, but for the slope down to a floor. (And where a
/// river falls faster than its pools can follow, so that it keeps its own channel: a place
/// or two here, and one in twenty of the narrow test canyon.)
fn the_valley_does_not_show_through(c: &Floored) {
    const HIGH: i32 = 40;
    let floor = c.walls.floor().expect("a floor");
    let (mut all, mut shows) = (0, Vec::new());
    for lo in floor.cells() {
        for k in 0..16 * 16 {
            let [x, z] = [lo[0] + k % 16 * 4, lo[1] + k / 16 * 4];
            let (Water::Pool(level) | Water::Joined(level, _)) = floor.under(0, x, z).water else {
                continue;
            };
            if !floor.is_all_its_own(x, z) {
                continue;
            }
            let [low, high] = [2, HIGH].map(|over| floor.under((level + over) * 256, x, z));
            if !low.inside || low.ground >= level * 256 || c.lifted([x, z]) < 1.0 {
                continue;
            }
            all += 1;
            if high.ground >= level * 256 && high.cover != Cover::Bare {
                shows.push(([x, z], level, high.ground));
            }
        }
    }
    let some = &shows[..shows.len().min(6)];
    eprintln!("{}: {} of {all} show the valley", c.what, shows.len());
    assert!(all > 300_000, "{}: {all} places in the water", c.what);
    assert!(shows.len() * 20_000 < all, "{}: {some:?}", c.what);
}

/// From a column to the next the canyon's share of the ground, and how far in it lies, change
/// by no more than the rule by a pool reckons with ([`by_a_pool`]): what
/// [`where_two_rules_of_water_meet_nothing_hangs`] says of any two columns holds of these.
fn the_way_in_goes_by_small_steps(c: &Floored) {
    let floor = c.walls.floor().expect("a floor");
    let most = floor.one_column();
    let (mut held, mut widest) = (0, [0; 2]);
    for lo in floor.cells().step_by(2) {
        for k in 0..LIST * LIST {
            let [x, z] = [lo[0] + k % LIST, lo[1] + k / LIST];
            let here = floor.way_in(x, z).expect("a cell of the floor");
            for (i, j) in [(1, 0), (0, 1)] {
                let Some(there) = floor.way_in(x + i, z + j) else {
                    continue;
                };
                let apart = [0, 1].map(|k| (here[k] - there[k]).abs());
                let far = (0..2).any(|k| apart[k] > most[k]);
                assert!(!far, "{}: {here:?} and {there:?} at {x} {z}", c.what);
                widest = [0, 1].map(|k| widest[k].max(apart[k]));
                held += 1;
            }
        }
    }
    eprintln!("{}: {widest:?} at most of {most:?}, {held} pairs", c.what);
    assert!(held > 1_000_000, "{}: {held} pairs", c.what);
}

/// Of the land without a canyon nothing is asked for a tree but whether a canyon lifts it:
/// 24 rolls of a tree on every column there would ask for the floor each time.
fn a_tree_asks_for_a_floor_only_where_a_canyon_is(c: &Floored) {
    let (mut without, mut on_a_floor) = (0, 0);
    for i in 0..4_000 {
        let r = |salt: u64| ((hash(salt, i, 0) >> 20) % CELL as u64) as i32;
        let [x, z] = [r(1) - CELL as i32, r(2)];
        let lifted = c.f.plan.canyons.iter().any(|c| c.lift_at(x, z) != 0);
        assert_eq!(c.gen.reads_a_floor(x, z), lifted, "at {x} {z}");
        *(if lifted {
            &mut on_a_floor
        } else {
            &mut without
        }) += 1;
    }
    assert!(without > 2_000 && on_a_floor > 20, "{without} {on_a_floor}");
}

/// **A wood stands in a canyon on the green of its floor** (`docs/BIOMES.md` §8.1), and on
/// the land's own ground beside it: on no rock and no ledge of a wall, on nothing that lies
/// loose at its foot, in no water and nowhere that the ground steps two blocks. From afar a
/// wide cell with none of that green in it does not stand up as a wood either.
fn a_wood_keeps_to_the_green(c: &Floored) {
    const WIDE: i32 = 32;
    let gen = c.gen.clone().with_wood(forest());
    let green = |own: &crate::Column| {
        matches!(own.cover, Cover::Land | Cover::Lush) && own.water_top.is_none()
    };
    // Per cover the trees drawn there, and those of them that stand; and of the drawn ones
    // on green ground those that are level there, and those that are not.
    let mut trees: BTreeMap<Cover, [usize; 2]> = BTreeMap::new();
    let (mut level, mut steep, mut others) = (0, 0, 0);
    for (at, half) in c.places(c.by_kind(5_000.0, 900.0)) {
        let r = half + 60.0;
        let [lo, hi] = [-r, r].map(|d| at.map(|v| ((v + d).floor() as i32).div_euclid(WIDE)));
        let tile = gen.tiled(lo.map(|v| v * WIDE - 2), hi.map(|v| v * WIDE + WIDE + 1));
        let tile = tile.remembering();
        for [i, j] in (lo[1]..=hi[1]).flat_map(|j| (lo[0]..=hi[0]).map(move |i| [i, j])) {
            for square in (0..16).map(|k| [i * 4 + k % 4, j * 4 + k / 4]) {
                let Some(tree) = tile.drawn_in(square) else {
                    continue;
                };
                let own = tile.column(tree.x, tree.z);
                let stands = tile.tree_in_square(square).is_some();
                let steps = GROUND_DIRECTIONS.iter().any(|[dx, dz]| {
                    let beside = tile.surface_height(tree.x + dx, tree.z + dz);
                    (beside - own.surface).abs() >= 2
                });
                let of = trees.entry(own.cover).or_default();
                of[0] += 1;
                of[1] += usize::from(stands);
                if green(&own) {
                    *(if steps { &mut steep } else { &mut level }) += 1;
                }
                assert!(
                    !stands || green(&own) && !steps,
                    "{}: a tree at {} {}, on {own:?}",
                    c.what,
                    tree.x,
                    tree.z
                );
            }
            let [x0, z0] = [i, j].map(|v| v * WIDE);
            let mut columns = WorldGen::sample_columns(x0, z0, WIDE, 4);
            if !columns.any(|(x, z)| green(&tile.column(x, z))) {
                others += 1;
                let (_, _, stand) = tile.cell_sampled(x0, z0, WIDE, 4);
                assert_eq!(stand, None, "{}: a wood at {x0} {z0}", c.what);
            }
        }
    }
    eprintln!(
        "{}: trees drawn and standing {trees:?}; on green {level} level, {steep} not; \
         {others} wide cells without any",
        c.what
    );
    let of = |cover: Cover| trees.get(&cover).copied().unwrap_or_default();
    let stand: usize = trees.values().map(|n| n[1]).sum();
    // (A cave under the ground takes a few.)
    assert!(stand * 10 >= level * 9, "{}: {stand} of {level}", c.what);
    let loose: usize = trees
        .iter()
        .filter(|(k, _)| k.loose().is_some())
        .map(|(_, n)| n[0])
        .sum();
    let seen = [
        of(Cover::Bench)[0],
        of(Cover::Bare)[0],
        loose,
        steep,
        others,
    ];
    assert!(seen.iter().all(|&n| n > 0), "{}: {seen:?}", c.what);
    if c.bottom == FloorKind::Green {
        assert!(of(Cover::Lush)[1] > 0, "{}: {trees:?}", c.what);
    }
}

/// Of the cells two and four blocks wide round `runs`, columns where a river of the land runs
/// on a floor, whose middle column has such water: how many there are and how many are a
/// river's at that width. Those have the water of that column.
fn cells_of_a_brook(c: &Floored, runs: &[[i32; 2]]) -> [usize; 2] {
    let mut out = [0; 2];
    for w in [2, 4] {
        let mut seen = HashSet::new();
        for p in runs.iter().step_by(7) {
            let at = p.map(|v| v.div_euclid(w) * w);
            let middle = at.map(|v| v + w / 2);
            if !seen.insert(at) || c.lifted(middle) == 0.0 {
                continue;
            }
            let own = c.gen.ground_at(middle[0], middle[1]);
            let water = own.water.filter(|_| own.flow != 0);
            let cell = c.gen.river_cell(at[0], at[1], w);
            if cell.is_some() {
                assert_eq!(cell, water, "{}: {w} wide at {at:?}", c.what);
            }
            out[0] += usize::from(water.is_some());
            out[1] += usize::from(cell.is_some());
        }
    }
    out
}

/// The ground the lift is given of a river's bank is not a whole number of blocks: a column
/// beside it that the river does not reach has it as the plane does, and of two rounded in
/// another way one lies a block lower and under water, or stands out of it alone.
fn a_bank_is_not_rounded_before_the_lift(c: &Floored) {
    let (mut banks, mut whole) = (0, 0);
    let r = c.by_kind(160.0, 60.0);
    for at in c.meetings(r) {
        let tile = c.tile(at, r);
        for [x, z] in disc(at, r).step_by(5) {
            let (g, river) = tile.carved_at(x, z);
            if river.is_some_and(|b| b.water.is_none()) {
                banks += 1;
                whole += usize::from(g.rem_euclid(256) == 0);
            }
        }
    }
    eprintln!("{}: {whole} of {banks} banks are whole blocks", c.what);
    assert!(banks > 400, "{}: {banks} banks", c.what);
    assert!(whole * 10 < banks, "{}: {whole} of {banks}", c.what);
}

/// The places where one pool of a canyon runs over into the next: how many there are and in
/// how many arms of the river they were looked at, and what is wrong there.
#[derive(Default)]
struct Lips {
    all: usize,
    crossed: usize,
    wrong: Vec<String>,
}

/// At each lip and in every arm of the river that it runs across: on foot, a step of a block
/// at most, in water a block deep at most, from one wall's foot to the other's over whatever
/// arm or island lies between, and from the lower pool up to the higher.
fn lips(c: &Floored) -> Lips {
    let floor = c.walls.floor().expect("a floor");
    let pools: Vec<(i32, i32)> = floor.pools().collect();
    let mut out = Lips::default();
    let places = c.places(3.0);
    let along = |[x, z]: [i32; 2]| floor.along(x, z);
    let block = |at: &[f64; 2]| at.map(|v| v.floor() as i32);
    for w in pools.windows(2) {
        let ((_, below), (lip, level)) = (w[0], w[1]);
        // The trunk's points nearest to the lip, one in each arm: from there the walk
        // spreads. There is none where the lift is not whole, or another river begins.
        let mut near: Vec<_> = places
            .iter()
            .filter_map(|(at, half)| Some(((along(block(at))? - lip).abs(), at, half)))
            .filter(|(d, _, _)| *d <= 6)
            .collect();
        near.sort_by_key(|(d, _, _)| *d);
        let mut arms: Vec<(&[f64; 2], &f64)> = Vec::new();
        for (_, at, half) in near {
            let apart = |(o, _): &(&[f64; 2], &f64)| {
                (o[0] - at[0]).powi(2) + (o[1] - at[1]).powi(2) > 24.0 * 24.0
            };
            if arms.iter().all(apart) {
                arms.push((at, half));
            }
        }
        out.all += usize::from(!arms.is_empty());
        for (at, half) in arms {
            let mut wrong = |what: &str| {
                let what = format!("{what} at lip {lip} ({below} to {level}), {at:?}");
                out.wrong.push(what);
            };
            // Two blocks at once are a wall in the water.
            if !(0..=1).contains(&(level - below)) {
                wrong("a wall");
                continue;
            }
            let r = half.ceil() as i32;
            let mut walk = walk_over(c, at, *half, (lip, below), r + 40);
            if walk.is_some_and(|walk| walk.sides != [true; 2] && walk.at_the_edge) {
                // (A ford that lies askew: it goes on past what was looked at.)
                walk = walk_over(c, at, *half, (lip, below), 2 * r + 40);
            }
            let Some(walk) = walk else {
                wrong("too deep");
                continue;
            };
            if walk.sides != [true; 2] {
                wrong("no way across");
            } else if walk.both != [true; 2] {
                wrong("no way up");
            } else {
                out.crossed += 1;
            }
        }
    }
    out
}

/// Where a walk from a lip gets.
#[derive(Clone, Copy)]
struct Walk {
    /// To the foot of the wall on either side.
    sides: [bool; 2],
    /// Into the lower pool or to its shore, and into the higher.
    both: [bool; 2],
    /// As far as was looked.
    at_the_edge: bool,
}

/// From lip `lip` at `at`, over the pool `below` blocks high, wherever one comes on foot within
/// `r` blocks of it. `None` where the water at the lip is too deep to stand in.
fn walk_over(
    c: &Floored,
    at: &[f64; 2],
    half: f64,
    (lip, below): (i32, i32),
    r: i32,
) -> Option<Walk> {
    let floor = c.walls.floor().expect("a floor");
    let [x0, z0] = at.map(|v| v.floor() as i32);
    let tile = c.gen.tiled([x0 - r, z0 - r], [x0 + r, z0 + r]);
    let far = |[x, z]: [i32; 2]| (x - x0).abs().max((z - z0).abs());
    let stand = |[x, z]: [i32; 2]| {
        let col = tile.column(x, z);
        let shallow = col.water_top.is_none_or(|top| top - col.surface <= 1);
        (far([x, z]) < r && shallow).then_some(col.surface)
    };
    // From the shallowest column beside the line's own.
    let start = disc(*at, 8.0).find(|p| stand(*p).is_some())?;
    let mut seen = HashSet::from([start]);
    let mut queue = VecDeque::from([start]);
    let mut out = Walk {
        sides: [false; 2],
        both: [false; 2],
        at_the_edge: false,
    };
    let trunk = c.trunk(*at, f64::from(r) + 200.0);
    while let Some(p) = queue.pop_front() {
        let h = stand(p).expect("one stood here");
        let By { d, side, .. } = by(&trunk, p);
        if d >= half * 0.9 - 2.0 {
            out.sides[usize::from(side)] = true;
        }
        out.at_the_edge |= far(p) == r - 1;
        let own = floor.along(p[0], p[1]).map_or(0, |a| a - lip);
        // In the lower pool's water or beside it, and in the higher pool.
        out.both[0] |= own < 0 && h <= SEA_LEVEL + below;
        out.both[1] |= own >= 0;
        for (i, j) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let q = [p[0] + i, p[1] + j];
            if stand(q).is_some_and(|n| (n - h).abs() <= 1) && seen.insert(q) {
                queue.push_back(q);
            }
        }
    }
    Some(out)
}

/// What [`lips`] finds in a canyon is all right.
fn every_lip_can_be_waded_and_walked_up(c: &Floored) {
    let pools: Vec<(i32, i32)> = c.walls.floor().expect("a floor").pools().collect();
    assert!(pools.len() > 2, "{}: {pools:?}", c.what);
    assert!(pools.windows(2).all(|w| w[0].0 < w[1].0), "{pools:?}");
    let found = lips(c);
    let Lips {
        all,
        crossed,
        wrong,
    } = &found;
    eprintln!("{}: {all} lips, {crossed} arms waded", c.what);
    assert!(wrong.is_empty(), "{}: {wrong:?}", c.what);
    assert!(*crossed > c.by_kind(9.0, 25.0) as usize, "{}", c.what);
}

/// No water stands over the ground beside it: at both ends of the canyon, all along it,
/// and where its side lines come to the floor's edge. Only a river of the land does where
/// it steps down; still water never steps down more than two, and what comes in higher than
/// the pool runs down to it. And a dry floor brings no water where the land has none: what
/// stands there at its ends is the land's river, over the lowest blocks of a wall's foot
/// too, which stood dry in it.
fn no_water_hangs(c: &Floored) {
    let w = c.water();
    it_hangs_nowhere(c, w);
    let all = w.wet;
    assert!(w.foot * 500 < all, "{}: {} of {all}", c.what, w.foot);
    // (By a dry floor there is only what the land's rivers bring to its edge.)
    let least = if c.bottom == FloorKind::Dry {
        30_000
    } else {
        50_000
    };
    assert!(all > least, "{}: {all} wet columns", c.what);
    assert!(w.banks * 2_000 < all, "{}: {} of {all}", c.what, w.banks);
}

/// How many fords there are: an arm of the river that runs over from one pool into the next
/// has one, from bank to bank.
fn fords(w: &Waters) -> usize {
    let mut left: HashSet<[i32; 2]> = w.lips.iter().copied().collect();
    let mut all = 0;
    while let Some(first) = left.iter().next().copied() {
        all += 1;
        let mut queue = vec![first];
        while let Some([x, z]) = queue.pop() {
            let near = (-2..=2).flat_map(|j| (-2..=2).map(move |i| [x + i, z + j]));
            queue.extend(near.filter(|q| left.remove(q)));
        }
    }
    all
}

/// What holds of the water wherever one looks; that one can wade wherever one pool runs over
/// into the next, on either side of that line and so from bank to bank in every arm; and that
/// a floor comes down no faster than the slope it may make ([`COMES_DOWN`]), a block for the
/// rounding let alone.
fn it_hangs_nowhere(c: &Floored, w: &Waters) {
    let all = w.wet;
    eprintln!(
        "{}: of {all} wet columns {} over a bank, {} hang, {} new, {} over a wall's foot, \
         water steps down {:?}, {} of still water and {} of running by more than two, the floor \
         by {:.1} more than the valley at {:?}; {} dry columns in the midst of water; {} fords, \
         deep in {} of {} places",
        c.what,
        w.banks,
        w.hangs.len(),
        w.fresh.len(),
        w.foot,
        w.falls,
        w.steep.len(),
        w.runs_down.len(),
        f64::from(w.sheer.0) / 256.0,
        w.sheer.1,
        w.dots.len(),
        fords(w),
        w.deep.len(),
        w.lips.len()
    );
    let some = &w.hangs[..w.hangs.len().min(6)];
    assert!(
        some.is_empty(),
        "{}: {} hang, {some:?}",
        c.what,
        w.hangs.len()
    );
    let some = &w.steep[..w.steep.len().min(6)];
    assert!(
        some.is_empty(),
        "{}: {} steep, {some:?}",
        c.what,
        w.steep.len()
    );
    let some = &w.deep[..w.deep.len().min(6)];
    assert!(
        some.is_empty(),
        "{}: {} deep where a pool runs over, {some:?}",
        c.what,
        w.deep.len()
    );
    let some = &w.fresh[..w.fresh.len().min(6)];
    assert!(
        some.is_empty(),
        "{}: {} new, {some:?}",
        c.what,
        w.fresh.len()
    );
    let high = w.runs_down.iter().max_by_key(|step| step.0);
    assert!(
        high.is_none_or(|step| step.0 <= 4),
        "{}: it runs down at once: {high:?}",
        c.what
    );
    assert!(
        w.sheer.0 <= 3 * 256,
        "{}: the floor drops {:.1} blocks at {:?}",
        c.what,
        f64::from(w.sheer.0) / 256.0,
        w.sheer.1
    );
}

/// A world's seed, a cell of its canyons, which one of that cell, and places in it.
type Places = (u64, (i64, i64), usize, &'static [[i32; 2]]);

/// Places of the game's own land where this went wrong once: an arm round an islet with a
/// count of its own, in three canyons; two waters beside each other of which one was
/// counted with a river that comes in; a lip where the count of another river begins, and
/// one that runs on over a wall's foot; the edges of floors in steep land, where the valley
/// stands up to 160 blocks over its river, and its bank two blocks under the water; rows of
/// dots at a shore there, and a lone block of sand in a river; a lip that ended in the midst
/// of the water, where a branch comes in; two bends of one river that touch, with pools a
/// block apart and eight blocks deep between them; a trench along a fault of the rock, and the
/// river over it; and a river whose bank lies a block under it, as the land has them. And one
/// that a scan found with a rule taken away: a bank that is asked of another river's pool as
/// well.
const PLACES: [Places; 14] = [
    (
        DEFAULT_SEED,
        (1, -2),
        0,
        &[[121_885, -106_103], [120_797, -106_201]],
    ),
    (DEFAULT_SEED, (-2, 1), 1, &[[-94_325, 104_510]]),
    (DEFAULT_SEED, (-2, -1), 0, &[[-124_975, -18_188]]),
    (2, (0, -1), 0, &[[51_738, -18_419]]),
    (5, (-2, 1), 0, &[[-97_978, 103_317], [-95_793, 101_913]]),
    (3, (1, -1), 0, &[[124_453, -23_974]]),
    (2, (-2, -1), 0, &[[-110_362, -22_394]]),
    (2, (0, -1), 1, &[[11_393, -21_565], [11_752, -21_725]]),
    (2, (-2, 1), 0, &[[-113_136, 86_877], [-117_267, 86_439]]),
    (
        2,
        (0, -2),
        1,
        &[
            [31_475, -117_481],
            [33_919, -118_824],
            [27_192, -120_880],
            [32_946, -118_349],
            [31_896, -117_169],
        ],
    ),
    (2, (-1, 0), 1, &[[-54_534, 53_224]]),
    (DEFAULT_SEED, (1, 2), 0, &[[111_772, 178_484]]),
    (DEFAULT_SEED, (2, 1), 0, &[[181_800, 104_244]]),
    (1, (-1, 2), 0, &[[-15_752, 139_214]]),
];

/// Canyon `k` of a cell of the game's land from this seed, as it is.
fn as_it_is(maps: &Arc<Maps>, seed: u64, cell: (i64, i64), k: usize) -> Floored {
    let f = canyon_in(maps.clone(), cell, k);
    let bottom = f.canyon().bottom.expect("a floor");
    let what = format!("world {seed}, cell {cell:?}, canyon {k}, {bottom:?}");
    Floored::of(what, f, bottom)
}

/// Does `work` for each of `jobs`, four at a time. One that fails keeps no other from its
/// turn.
fn for_each<T: Sync>(jobs: &[T], work: impl Fn(&T) + Sync) {
    let (next, failed) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if catch_unwind(AssertUnwindSafe(|| work(job))).is_err() {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    assert_eq!(failed.into_inner(), 0, "failed, of {}", jobs.len());
}

/// Nor does a column stand alone in the water there, and what runs down on a floor is water
/// at the coarser levels too.
#[test]
fn no_water_hangs_where_it_once_did() {
    let brooks = [0, 1].map(|_| AtomicUsize::new(0));
    for_each(&PLACES, |&(seed, cell, k, places)| {
        // (In the climate they were found in: it draws which floor a canyon has.)
        let maps = Maps::for_the_game(maps_seed(seed)).before_the_lands();
        let c = as_it_is(&maps, seed, cell, k);
        let mut seen = Waters::default();
        for at in places {
            c.look(at.map(f64::from), 90.0, &mut seen);
        }
        assert!(seen.wet > 200, "{}: {} wet columns", c.what, seen.wet);
        for (all, n) in brooks.iter().zip(cells_of_a_brook(&c, &seen.runs)) {
            all.fetch_add(n, Ordering::Relaxed);
        }
        it_hangs_nowhere(&c, &seen);
        assert!(seen.dots.is_empty(), "{}: {:?}", c.what, seen.dots);
    });
    let [cells, drawn] = brooks.map(AtomicUsize::into_inner);
    eprintln!("{drawn} of {cells} cells of a brook on a floor are drawn");
    assert!(cells > 100 && drawn * 2 > cells, "{drawn} of {cells} drawn");
}

/// Where a floor came down by more than three blocks from a column to the next beyond what
/// the valley's own ground does: on a hill between two arms of its river that stands 60
/// blocks over it; on a dry one, where the land's river is left behind; and at a canyon's
/// end, 75 blocks over the pool, at the seam between an arm of twenty blocks and one of a
/// single block (#643).
#[test]
fn a_floor_comes_down_little_by_little() {
    // Whether it was found in the climate of the ten lands or in the one before them, and
    // where.
    const PLACES: [(bool, Places); 3] = [
        (false, (2, (-2, 0), 0, &[[-101_960, 42_936]])),
        (false, (DEFAULT_SEED, (1, 0), 1, &[[95_223, 33_589]])),
        (true, (DEFAULT_SEED, (2, 0), 0, &[[183_632, 29_457]])),
    ];
    for_each(&PLACES, |&(lands, (seed, cell, k, places))| {
        let maps = Maps::for_the_game(maps_seed(seed));
        let maps = if lands { maps } else { maps.before_the_lands() };
        let c = as_it_is(&maps, seed, cell, k);
        let mut seen = Waters::default();
        for at in places {
            c.look(at.map(f64::from), 60.0, &mut seen);
        }
        let (most, at) = seen.sheer;
        eprintln!("{}: by {:.1} at {at:?}", c.what, f64::from(most) / 256.0);
        assert!(most > 256, "{}: no floor comes down there", c.what);
        assert!(most <= 3 * 256, "{}: {most} at {at:?}", c.what);
    });
}

/// **Every column of the canyons of four worlds**, those of 25 cells round the middle of
/// each, by the same rules; but of dry columns alone in the water up to three may stand
/// together. How many there are and what it said of them stands in
/// `docs/PHASE3_ARCHITECTURE.md` §12.21.13.
#[test]
#[ignore = "a scan, ten minutes: cargo test --release -p cubara-world --lib the_canyons_of_four_worlds -- --ignored --nocapture"]
fn no_water_hangs_in_the_canyons_of_four_worlds() {
    let worlds = [DEFAULT_SEED, 1, 2, 3].map(|s| (s, Maps::for_the_game(maps_seed(s))));
    let cells: Vec<_> = (0..4 * 25)
        .map(|n| (&worlds[n / 25], (n as i64 % 5 - 2, n as i64 / 5 % 5 - 2)))
        .collect();
    let canyons = Mutex::new(Vec::new());
    for_each(&cells, |&(world, cell)| {
        let plan = world.1.canyon_cell(cell.0, cell.1);
        let of = 0..plan.expect("maps with canyons").canyons.len();
        let all = &mut canyons.lock().expect("no panic");
        all.extend(of.map(|k| (world, cell, k)));
    });
    let canyons = canyons.into_inner().expect("no panic");
    eprintln!("{} canyons", canyons.len());
    assert!(canyons.len() > 60);
    let [wet, all, dots] = [0; 3].map(AtomicUsize::new);
    for_each(&canyons, |&((seed, maps), cell, k)| {
        let c = as_it_is(maps, *seed, cell, k);
        let mut seen = Waters::default();
        c.look_everywhere(&mut seen);
        for (sum, n) in [
            (&wet, seen.wet),
            (&all, fords(&seen)),
            (&dots, seen.dots.len()),
        ] {
            sum.fetch_add(n, Ordering::Relaxed);
        }
        let checks: [fn(&Floored, &Waters); 2] = [it_hangs_nowhere, |c, w| {
            no_row_of_dots(c, w, 3);
        }];
        let fails = |check: &&fn(&Floored, &Waters)| {
            catch_unwind(AssertUnwindSafe(|| check(&c, &seen))).is_err()
        };
        let failed = checks.iter().filter(fails).count();
        assert_eq!(failed, 0, "{}", c.what);
    });
    let [wet, all, dots] = [wet, all, dots].map(AtomicUsize::into_inner);
    eprintln!("{wet} wet columns, {all} fords and {dots} dry ones alone in the water");
}

/// There are no dots in the water: a bank is a bank, and no row of columns stands dry with
/// water on all sides. A lone one may, a stone in the shallows, where the ground is as uneven
/// as the land's.
fn no_row_of_dots_stands_in_it(c: &Floored, w: &Waters) {
    no_row_of_dots(c, w, 1);
}

/// The same, where up to `most` of them may lie within eight blocks of one.
fn no_row_of_dots(c: &Floored, w: &Waters, most: usize) {
    let some = &w.dots[..w.dots.len().min(8)];
    eprintln!("{}: {} dry in the water, {some:?}", c.what, w.dots.len());
    for a in &w.dots {
        let far = |b: &Dot| (a.0[0] - b.0[0]).abs().max((a.0[1] - b.0[1]).abs());
        let near: Vec<&Dot> = w.dots.iter().filter(|b| far(b) <= 8).collect();
        assert!(near.len() <= most, "{}: a row of dots, {near:?}", c.what);
    }
    assert!(
        w.dots.len() * 50_000 < w.wet.max(50_001),
        "{}: {} dry in the midst of water",
        c.what,
        w.dots.len()
    );
}

/// Where the land's river meets the floor, and at the lips, no column stands dry between two
/// in the water. And between water that runs by the land's rule and ground the floor may lower
/// there is always a column where the floor has its say on the water and leaves the ground
/// alone, which is why nothing hangs there.
fn no_column_is_dry_between_two_in_the_water(c: &Floored) {
    let w = c.water();
    no_row_of_dots_stands_in_it(c, w);
    let some = &w.beside[..w.beside.len().min(6)];
    assert!(
        some.is_empty(),
        "{}: {} beside ground that is cut, {some:?}",
        c.what,
        w.beside.len()
    );
}

/// Every column inside the bound of its area, whatever the area's size, and no water over
/// the water's.
fn the_bounds_hold(c: &Floored) {
    under_the_lands_own_bound(c);
}

/// **And the floor's share in the bound is needed**: the bed of a wide canyon's river lies
/// under the maps' own bound (a narrow one's lies in the channel the land's river had). On
/// the land without mountains, that is: round a steep hill the nodes differ so much that
/// that bound lies deeper than any floor (#357).
#[test]
fn a_wide_rivers_bed_lies_under_the_lands_own_bound_on_flat_land() {
    let maps = Maps::without_mountains(SEED, Floors::All(FloorKind::River));
    let what = "Wide River on flat land".into();
    let c = Floored::of(what, fixture_in(maps, Kind::Wide), FloorKind::River);
    let under = under_the_lands_own_bound(&c);
    assert!(under > 200, "{under} columns under the maps' own bound");
}

/// Holds every column against [its bounds](the_bounds_hold): how many lie under the maps'
/// own.
fn under_the_lands_own_bound(c: &Floored) -> usize {
    let mut under = 0;
    let trunk: Vec<u32> = (0..)
        .zip(c.walls.pieces())
        .filter_map(|(i, p)| p.trunk.then_some(i))
        .collect();
    let mut cut = i32::MIN;
    for (k, [x, z]) in c.f.floor_points(6).into_iter().enumerate() {
        let half = [8, 32, 128][k % 3];
        let (min, max) = ([x - half, z - half], [x + half - 1, z + half - 1]);
        let (lo, hi) = c.f.maps.surface_bound(min, max);
        assert_eq!(
            c.f.maps.surface_bound_known(min, max),
            Some((lo, hi)),
            "{}",
            c.what
        );
        let own = c.f.maps.ground_bound(min, max).0;
        let tile = c.gen.tiled(min, max);
        let water = tile.water_bound();
        for z in (min[1]..=max[1]).step_by(half as usize / 8) {
            for x in (min[0]..=max[0]).step_by(half as usize / 8) {
                let col = tile.column(x, z);
                // (The voxels' own surface, where a brook's mouth is cut in the ground.)
                let ground = c.f.ground(x, z).min((col.surface - SEA_LEVEL) * 256);
                assert!(
                    (lo..=hi).contains(&ground),
                    "{}: {ground} at {x} {z} outside {lo}..{hi} of {min:?} {max:?}",
                    c.what
                );
                under += usize::from(ground < own);
                // (An area with a fall in it holds the bed by that fall alone, so the
                // depth the bound counts with is asked on its own.)
                let river = trunk
                    .iter()
                    .map(|&i| c.walls.near(i, f64::from(x), f64::from(z)))
                    .min_by(|a, b| a.d.total_cmp(&b.d))
                    .expect("a trunk");
                cut = cut.max(river.l.floor() as i32 - ground);
                let top = col.water_top;
                assert!(
                    top.is_none_or(|y| y <= water),
                    "{}: water at {x} {z}",
                    c.what
                );
            }
        }
    }
    eprintln!("{}: {under} columns under the maps' own bound", c.what);
    eprintln!("{}: cut {cut} / 256 block under the river", c.what);
    assert!(cut <= c.bottom.deepest() * 256, "{}: {cut}", c.what);
    under
}

fn it_costs_one_read_a_column_and_no_noise(c: &Floored) {
    let [x, z] = c.f.floor_points(1)[0];
    let (min, max) = ([x - 32, z - 32], [x + 31, z + 31]);
    // (Its regions and its rivers' lines made first, once, as a world does.)
    c.gen.tiled(min, max).column(x, z);
    for (g, name) in [
        (&c.gen.tiled(min, max), "a tile"),
        (&c.gen, "a lone column"),
    ] {
        let mut asked = 0;
        for z in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                READS.with(|n| n.set(0));
                ASKED.with(|n| n.set(0));
                c.f.maps.canyon_column(0, x, z);
                asked += ASKED.with(|n| n.get());
                READS.with(|n| n.set(0));
                g.surface_height(x, z);
                let reads = READS.with(|n| n.get());
                assert!(
                    reads <= 1,
                    "{}: {name} read {reads} floors at {x} {z}",
                    c.what
                );
            }
        }
        assert_eq!(asked, 0, "{}: the floor asked the noise", c.what);
    }
    // Nor a line, not in the squares at the floor's edge either, where the walls' rule is
    // asked a column at a time.
    let floor = c.walls.floor().expect("a floor");
    let inside = |x: i32, z: i32| floor.under(c.f.g(x, z), x, z).inside;
    let mut at_the_edge = 0;
    for [x0, z] in c.f.floor_points(6) {
        let Some(x) = (x0..x0 + 600).find(|&x| !inside(x, z)) else {
            continue;
        };
        let (min, max) = ([x - 16, z - 16], [x + 15, z + 15]);
        let tile = c.gen.tiled(min, max);
        for z in min[1]..=max[1] {
            for x in (min[0]..=max[0]).filter(|&x| inside(x, z)) {
                TERMS.with(|n| n.set(0));
                tile.surface_height(x, z);
                let terms = TERMS.with(|n| n.get());
                assert_eq!(terms, 0, "{}: lines asked at {x} {z}", c.what);
                at_the_edge += 1;
            }
        }
    }
    assert!(at_the_edge > 500, "{}: {at_the_edge} columns", c.what);
    let bytes = floor.bytes();
    eprintln!("{}: {} KB", c.what, bytes / 1024);
    // What the maps keep of them is bounded: the floors of so many canyons at once, with their
    // walls. 64 MB for all together, 8 for one, though a view holds a canyon or two. (These
    // take up to 5.4, and one in high mountains 6.5.)
    assert!(KEEP_WALLS * bytes < 64 << 20, "{}: {bytes} bytes", c.what);
}

/// The valley's level, which the caves go by, is the one it had without a floor of the
/// canyon's own: the river's where the river runs, not its new bed's. So the same caves lie
/// behind the walls. Asked along the trunk, where the two grounds differ.
fn the_valleys_level_is_its_rivers(c: &Floored) {
    let (mut all, mut other) = (0, 0);
    for (at, _) in c.places(64.0) {
        let at = at.map(|v| v.floor() as i32);
        let lowest =
            c.f.maps
                .lowest_node(at.map(|v| v.div_euclid(VALLEY_SQUARE)));
        let was = c.plain(lowest, at[0], at[1]).ground.div_euclid(256);
        let level = c.f.maps.valley_over(lowest, at);
        assert_eq!(level, SEA_LEVEL + was, "{}: {at:?}", c.what);
        let now = c.f.maps.canyon_ground(lowest, at[0], at[1]);
        other += usize::from(now.div_euclid(256) != was);
        all += 1;
    }
    eprintln!("{}: {all} places, the ground another at {other}", c.what);
    assert!(other > 0, "{}: its floor is the valley's ground", c.what);
}

#[test]
fn a_lifted_side_canyon_climbs_from_the_land() {
    // What a floor makes of the ground holds for a line at the trunk's level. From the bed
    // of a deep river a lifted one would lie as deep in the ground its whole way up.
    // (The test canyon with lifted lines is the narrow one.)
    let walls = fixture(Kind::Narrow).walls();
    let (land, bed) = (100 * 256, 92 * 256);
    let [mut lifted, mut level] = [0, 0];
    for (i, p) in (0..).zip(walls.pieces()) {
        for q in walls.points_of(p) {
            let [x, z] = [q.x, q.z].map(|v| v.floor() as i32);
            let on = |ground| walls.term_of(i, ground, x, z, 0);
            let up = walls.near(i, f64::from(x), f64::from(z)).u > 0.0;
            let from = if up { land } else { bed };
            assert_eq!(on([land, bed]), on([from; 2]), "piece {i} at {x} {z}");
            if up {
                lifted += 1;
            } else {
                level += 1;
            }
        }
    }
    eprintln!("{lifted} points lifted, {level} at the trunk's level");
    assert!(lifted > 20 && level > 20, "{lifted} {level}");
}

#[test]
fn a_canyon_without_its_floor_is_the_valley() {
    // What the checks above hold a floor against: the same walls over the valley's own
    // ground are the canyon of a world without floors, column for column.
    let c = Floored::new(Kind::Narrow, FloorKind::Dry);
    let game = Maps::with_canyon_floors(SEED, Floors::Valley);
    let mut lower = 0;
    for [x0, z0] in c.f.wall_points(4) {
        for z in (z0 - 60..z0 + 60).step_by(4) {
            for x in (x0 - 60..x0 + 60).step_by(4) {
                let g = game.ground(x, z);
                let (was, bare) = (game.canyon_column(g, x, z), c.plain(g, x, z));
                assert_eq!(was, bare, "at {x} {z}");
                lower += usize::from(was.ground < g + c.f.canyon().lift_at(x, z));
            }
        }
    }
    assert!(lower > 500, "{lower} columns in the canyon");
}

/// **A canyon's floor is the same on every system**: 1,000 columns on each of the three
/// floors and past their edges, in a narrow canyon and in a wide one of the land the game
/// has. It moves with any
/// change to a floor, and where the game has them such a change is a new
/// `WORLDGEN_VERSION`.
#[test]
fn a_canyons_floor_is_pinned_at_1000_places() {
    let maps = Maps::with_canyon_floors(SEED, Floors::Valley);
    let mut got = Vec::new();
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture_in(maps.clone(), kind);
        let made = f.made();
        let trunk = made.walls.pieces().iter().filter(|p| p.trunk);
        let points: Vec<_> = trunk.flat_map(|p| made.walls.points_of(p)).collect();
        for bottom in [FloorKind::River, FloorKind::Green, FloorKind::Dry] {
            let floor = floor::make(SEED, f.canyon(), bottom, &made.courses, &made.lifts);
            let floor = floor.expect("a floor");
            let (mut h, mut own) = (0, 0);
            for i in 0..1_000 {
                let r = |salt: u64, n: i64| (hash(salt, i, 0) >> 20) as i64 % n;
                let q = points[r(1, points.len() as i64) as usize];
                let w = q.f as i64 + 40;
                let x = q.x.floor() as i32 + (r(2, 2 * w + 1) - w) as i32;
                let z = q.z.floor() as i32 + (r(3, 2 * w + 1) - w) as i32;
                let g = f.g(x, z);
                let u = floor.under(g, x, z);
                own += usize::from(u != Under::valley(g));
                h = hash(h, i64::from(u.ground), u.cover as i64);
                h = hash(h, i64::from(u.water.pack()), i);
                h = hash(h, i64::from(u.inside), 0);
            }
            assert!(own > 300, "{kind:?} {bottom:?}: {own} columns of its own");
            got.push(h);
        }
    }
    assert_eq!(got, PINNED, "a floor moved: {got:#x?}");
}

/// Before the mountains (#357, `WORLDGEN_VERSION` 18) the first was 0x59ec_99f9_403d_0987 and the
/// last 0xc7f2_acd7_9843_5047: the valleys that these two canyons follow are others now.
/// Before the ten lands (#365, 19) they were 0x602e_5379_9d14_b92d and 0x34e5_adb1_1e19_0eb9:
/// their climate draws which floor a canyon has.
/// Before the river's width went by the nearest bank (#643, 19 too) the first three were
/// 0xac19_8956_6996_c293, 0xf842_1568_3294_1e92 and 0x3ed7_5e24_d4fd_c4f0: the narrow canyon's
/// river has a second arm here and there.
const PINNED: [u64; 6] = [
    0x1979_dc76_6321_4234,
    0x1043_89ba_8c84_6bf4,
    0xd321_a7b1_30a6_533d,
    0xade1_7d3b_e5af_eb3e,
    0xc338_116d_d24e_8465,
    0x6529_06ea_7e2a_c529,
];

#[test]
fn half_the_canyons_hold_a_river_and_nearly_all_in_wet_country() {
    let share = |wet: i32, kind: FloorKind| {
        let n = (0..4_000).filter(|k| draw(SEED, (k % 97, k / 97), wet) == kind);
        n.count() as f64 / 4_000.0
    };
    // In wet country and in dry.
    assert!(share(900, FloorKind::River) > 0.9);
    assert!(share(100, FloorKind::River) < 0.15);
    assert!(share(100, FloorKind::Dry) > 0.8);
    assert_eq!(share(600, FloorKind::Dry), 0.0);
    // Never fewer rivers where it is wetter.
    let by: Vec<f64> = (0..=10).map(|k| share(k * 100, FloorKind::River)).collect();
    assert!(by.windows(2).all(|w| w[0] <= w[1]), "{by:?}");
    // The canyons of one world, where their climate puts them.
    let maps = Maps::with_canyon_floors(SEED, Floors::Drawn);
    let mut of = [0usize; 3];
    for cj in -8..8 {
        for ci in -8..8 {
            let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
            for c in &plan.canyons {
                of[c.bottom.expect("a floor") as usize] += 1;
            }
        }
    }
    let all: usize = of.iter().sum();
    eprintln!(
        "of {all} canyons: river {}, green {}, dry {}",
        of[0], of[1], of[2]
    );
    assert!(all >= 60, "{all} canyons");
    assert!((0.35..0.7).contains(&(of[0] as f64 / all as f64)), "{of:?}");
    assert!(of[1] > 0 && of[2] > 0, "{of:?}");
}

#[test]
fn a_canyons_loose_ground_is_as_deep_as_soil_wet_or_dry() {
    let gen = WorldGen::new(1);
    for cover in [
        Cover::Sand,
        Cover::Gravel,
        Cover::RedSand,
        Cover::Rubble,
        Cover::Mud,
    ] {
        for wet in [false, true] {
            let made = [0, 1, 3, 4, 40].map(|d| gen.layer_at(100, cover, wet, 100 - d));
            use crate::worldgen::GroundLayer::{Stone, Surface};
            assert_eq!(
                made,
                [Surface, Surface, Surface, Stone, Stone],
                "{cover:?} {wet}"
            );
        }
        assert_eq!(Cover::from_u8(cover as u8), cover);
    }
    assert_eq!(SEA_LEVEL, 20, "the heights the floors are in");
}

/// Of a column of the land beside another: how high its ground stands, and the river in
/// it, its bed, its highest block and how full that is.
type Land = (i32, Option<(i32, i32, u8)>);

/// **Whatever a floor says of two columns beside each other, no water hangs between
/// them.** By its rule alone, for every river of the land that keeps its own: a bank as
/// high as the water beside it, and water that falls a block at a step.
#[test]
fn where_two_rules_of_water_meet_nothing_hangs() {
    // A river three to one deep, in it a step down, and its banks.
    let mut lands: Vec<Land> = Vec::new();
    for top in 10..=12 {
        for (deep, fill) in [(1, 3), (1, 16), (3, 8), (3, 9)] {
            lands.push((top - deep, Some((top - deep, top, fill))));
        }
        lands.extend([(top, None), (top + 2, None)]);
    }
    let own = |(ground, river): Land| match river {
        Some((bed, top, _)) => (bed, Some(top)),
        None => (ground, None),
    };
    // Two columns of one land: a bank stands as high as the water beside it, which steps
    // down a block at most.
    let river = |l: Land| l.1.map(|(_, top, _)| top);
    let beside = |a: Land, b: Land| match (river(a), river(b)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        (Some(top), None) => b.0 >= top,
        (None, Some(top)) => a.0 >= top,
        (None, None) => false,
    };
    let pairs: Vec<(Land, Land)> = (lands.iter())
        .flat_map(|a| lands.iter().map(move |b| (*a, *b)))
        .filter(|(a, b)| beside(*a, *b))
        .collect();
    let (mut held, mut wet) = (0, 0);
    let tops = |(ground, water): (i32, Option<Wet>)| (ground, water.map(|w| w.top));
    let mut hold = |a: (i32, Option<i32>), b: (i32, Option<i32>), said: &dyn std::fmt::Debug| {
        held += 1;
        let Some(water) = a.1 else { return };
        wet += 1;
        let over = b.1.is_some() || b.0 >= water;
        assert!(over, "{a:?} stands over {b:?}: {said:?}");
    };

    // The edge of a dry floor: the land as it is, and on its bar a little higher.
    let at_a_dry_one = |land: Land, word: Water, more: i32| match word {
        Water::Land => own(land),
        Water::Pool(_) => tops(word.meets(land.0.min(12) - more, land.1)),
        _ => tops(word.meets(land.0 + more, land.1)),
    };
    for (a, b) in &pairs {
        for [one, two] in [
            [Water::Land, Water::Stands],
            [Water::Stands, Water::Stands],
            [Water::Stands, Water::Bar],
            [Water::Land, Water::Bar],
            [Water::Bar, Water::Pool(NEVER)],
        ] {
            for more in [[0, 0], [2, 0], [0, 2], [1, 3]] {
                let [x, y] = [(a, one, more[0]), (b, two, more[1])]
                    .map(|(land, word, more)| at_a_dry_one(*land, word, more));
                hold(x, y, &(a, b, one, two));
                hold(y, x, &(b, a, two, one));
            }
        }
    }

    // The edge of a floor with a pool, up to twelve blocks under the river that comes in and
    // far under it: two shares as far from each other as they may be, and between, each as
    // far in as its share says or farther; the floor's own ground deep under the pool or its
    // beach over it; the next lower pool in the other column.
    let levels = || (0..=12).chain([-8, -20, -38, -150]);
    let mut highest = 0;
    for next in [CUT / 4 + 1, CUT / 8 + 1] {
        for level in levels() {
            for (a, b) in &pairs {
                for (cut, apart) in (0..=CUT)
                    .step_by(9 * 256)
                    .flat_map(|cut| [-next, -next / 3, 0, next / 3, next].map(|d| (cut, d)))
                {
                    if !(0..=CUT).contains(&(cut + apart)) {
                        continue;
                    }
                    for (beds, lower) in [
                        ([-2_048, -2_048], 1),
                        ([-2_048, -1_792], 1),
                        ([-256, -512], 0),
                        ([-512, 300], 1),
                    ] {
                        let column = |land: Land, level: i32, bed: i32, (cut, into)| {
                            if cut == 0 {
                                let (ground, top) = own(land);
                                return (ground, top.map(|top| Wet { top, runs: true }));
                            }
                            let pool = (level, bed, i32::MIN / 2);
                            let (ground, word) = by_a_pool(land.0 * 256, pool, (cut, into), next);
                            word.meets(ground.div_euclid(256), land.1)
                        };
                        // (No nearer to where the floor begins to come down than its
                        // share says, and no farther from it.)
                        let least = |cut: i32| 256 * (cut - next) / next;
                        let far = least(cut);
                        let first = (far, least(cut + apart) - far);
                        let [out, inside] = [far - 2_560, far + 2_560];
                        let wide = [(out, ASIDE), (inside, ASIDE), (inside, -ASIDE)];
                        for (into, more) in [first].into_iter().chain(wide) {
                            let said = (a, b, level, beds, cut, apart, into);
                            let x = column(*a, level, beds[0], (cut, into));
                            let there = (cut + apart, into + more);
                            let y = column(*b, level - lower, beds[1], there);
                            // (At a lip the pool ends over the bank of the lower one.)
                            if lower == 0 || x.1.map(|w| w.top) != Some(level) {
                                hold(tops(x), tops(y), &said);
                            }
                            // What comes down far runs, as a river of the land does, and
                            // from column to column as far as its banks and its own step.
                            let (Some(high), Some(low)) = (x.1, y.1) else {
                                continue;
                            };
                            let step = high.top - low.top;
                            highest = highest.max(step);
                            assert!(high.runs || step <= 2, "{step} of still water: {said:?}");
                            if (into, more) == first {
                                assert!(step <= 4, "{step} blocks at once: {said:?}");
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(held > 1_000_000 && wet > 500_000, "{wet} wet of {held}");
    assert!(highest > 2, "nothing came down far: {highest}");
}

/// A ford never lifts the ground out of the pool, however little of the floor is the
/// canyon's own and however high its valley stood: where the ground is not under the water
/// it is as it would be without the ford.
#[test]
fn a_ford_lies_under_the_water() {
    const FORD: i32 = -256;
    let mut held = 0;
    for next in [CUT / 8 + 1, CUT / 4 + 1] {
        for cut in (0..=CUT).step_by(256) {
            for over in -6..=40 {
                for bed in [-2_000, -700, -300] {
                    let (level, into) = (90, 256 * cut / next + 2_560);
                    let of = |least: i32| {
                        let g = (level + over) * 256;
                        by_a_pool(g, (level, bed, least), (cut, into), next)
                    };
                    let ((ground, word), (without, its)) = (of(FORD), of(i32::MIN / 2));
                    assert_eq!(word, its);
                    let under = ground <= level * 256 + FORD;
                    assert!(
                        under || ground == without,
                        "cut {cut} by {next}, {over} over it, bed {bed}: {ground} and {without}"
                    );
                    held += usize::from(ground != without);
                }
            }
        }
    }
    assert!(held > 5_000, "a ford made something of {held}");
}

#[test]
fn a_word_on_the_water_survives_its_packing() {
    let mut words = vec![Water::Land, Water::Stands, Water::Bar];
    for level in [NEVER, -3, 0, 7, 700] {
        words.push(Water::Pool(level));
        for way in [0, 1, 31] {
            for most in [0, 9, 255] {
                let down = Down { way, most };
                words.extend([Water::Taken(level, down), Water::Joined(level, down)]);
            }
            words.push(Water::Wall(level, way));
        }
    }
    let packed: HashSet<u32> = words.iter().map(|w| w.pack()).collect();
    assert_eq!(packed.len(), words.len(), "two words are one");
    for word in words {
        assert_eq!(Water::unpack(word.pack()), word);
    }
}

/// What opens at the foot of a canyon's wall: blocks of a cave that touch each other, in the
/// wall's bare columns beside lower ground of the floor or its water.
struct Mouth {
    /// Its blocks, and what lies before each.
    blocks: BTreeMap<[i32; 3], Before>,
}

/// What lies before a block of a [`Mouth`].
#[derive(Clone, Copy, Debug)]
struct Before {
    /// The column of the floor it opens on.
    at: [i32; 2],
    /// The highest row of the ground or the water there.
    row: i32,
    wet: bool,
    /// The level of the canyon's pool there, if it has one.
    level: Option<i32>,
    /// The lowest row of the cave under the block, in its own column.
    low: i32,
    /// The square of how far the nearest water stands, if it is within [`SEES`].
    water: Option<i32>,
}

/// How far from a mouth is looked for water.
const SEES: i32 = 8;

impl Before {
    /// Whether the cave lies open under the river: lower than one that goes down a block a
    /// column from some way behind the water's edge.
    fn is_under_the_river(&self) -> bool {
        let (Some(level), Some(water)) = (self.level, self.water) else {
            return false;
        };
        let under = level + 1 - self.low;
        under > 0 && water < (under + 3).pow(2)
    }
}

impl Mouth {
    /// The rows open in the column at `(x, z)`, from the lowest on, as far as they touch.
    fn high(&self, [x, y, z]: [i32; 3]) -> i32 {
        (y..)
            .take_while(|y| self.blocks.contains_key(&[x, *y, z]))
            .count() as i32
    }

    /// Whether one walks in from the ground before it, a step up at most, or out of the water.
    fn is_on_foot(&self) -> bool {
        self.blocks.iter().any(|(at, before)| {
            at[1] - before.row <= if before.wet { 1 } else { 2 } && self.high(*at) >= 2
        })
    }

    fn is_under_the_river(&self) -> bool {
        self.blocks.values().any(Before::is_under_the_river)
    }
}

impl Floored {
    /// The squares of 64 columns, by their first, in which the trunk's floor comes to its walls.
    fn feet(&self) -> Vec<[i32; 2]> {
        const SIDE: i32 = 64;
        let mut squares: HashSet<[i32; 2]> = HashSet::new();
        for p in self.walls.pieces().iter().filter(|p| p.trunk) {
            for q in self.walls.points_of(p) {
                let r = q.f + 100.0;
                let [i, j] = [q.x, q.z].map(|v| {
                    let at = |v: f64| (v / f64::from(SIDE)).floor() as i32;
                    at(v - r)..=at(v + r)
                });
                squares.extend(j.flat_map(|j| i.clone().map(move |i| [i * SIDE, j * SIDE])));
            }
        }
        let mut squares: Vec<[i32; 2]> = squares.into_iter().collect();
        squares.sort_unstable();
        squares.retain(|at| {
            let middle = at.map(|v| v + SIDE / 2);
            let trunk = self.trunk(middle.map(f64::from), 700.0);
            !trunk.is_empty() && (-60.0..95.0).contains(&by(&trunk, middle).beyond)
        });
        squares
    }

    /// The blocks of caves that open at the foot of the trunk's walls in a square of
    /// [`feet`](Self::feet), into `open`; how many pairs of a column of the wall and one of the
    /// floor beside it there are; and how many blocks of caves in those columns of the wall are
    /// closed.
    fn openings(&self, at: [i32; 2], open: &mut BTreeMap<[i32; 3], Before>) -> [usize; 2] {
        let last = at.map(|v| v + 63);
        let tile = self.gen.tiled(at.map(|v| v - SEES), last.map(|v| v + SEES));
        let trunk = self.trunk(at.map(|v| f64::from(v) + 32.0), 700.0);
        let [mut pairs, mut closed] = [0, 0];
        for [x, z] in (at[1]..=last[1]).flat_map(|z| (at[0]..=last[0]).map(move |x| [x, z])) {
            let own = tile.ground_at(x, z);
            if own.cover != Cover::Bare || own.water.is_some() {
                continue;
            }
            let beside = GROUND_DIRECTIONS.map(|[i, j]| tile.ground_at(x + i, z + j));
            let is = |y: i32| tile.level0(x, y, z, own, &|d| beside[d]);
            let mut is_foot = false;
            for ([i, j], foot) in GROUND_DIRECTIONS.into_iter().zip(beside) {
                let q = [x + i, z + j];
                if matches!(foot.cover, Cover::Bare | Cover::Bench)
                    || foot.surface >= own.surface
                    || by(&trunk, q).beyond.abs() > 40.0
                {
                    continue;
                }
                pairs += 1;
                is_foot = true;
                let row = foot.water.map_or(foot.surface, |w| w.max(foot.surface));
                let rows: Vec<i32> = (row + 1..=own.surface)
                    .filter(|y| is(*y) == Level0::Air)
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                let (g, _) = tile.carved_at(q[0], q[1]);
                let level = match tile.with_canyons(g, q[0], q[1]).water {
                    Water::Taken(l, _)
                    | Water::Pool(l)
                    | Water::Joined(l, _)
                    | Water::Wall(l, _)
                        if l != NEVER =>
                    {
                        Some(SEA_LEVEL + l)
                    }
                    _ => None,
                };
                let water = (-SEES..=SEES)
                    .flat_map(|j| (-SEES..=SEES).map(move |i| [i, j]))
                    .filter(|[i, j]| tile.ground_at(x + i, z + j).water.is_some())
                    .map(|[i, j]| i * i + j * j)
                    .min();
                for y in rows {
                    let under = (1..).take_while(|d| is(y - d) == Level0::Air).count();
                    let before = Before {
                        at: q,
                        row,
                        wet: foot.water.is_some_and(|w| w > foot.surface),
                        level,
                        low: y - under as i32,
                        water,
                    };
                    let kept = open.entry([x, y, z]).or_insert(before);
                    if row > kept.row {
                        *kept = before;
                    }
                }
            }
            if let Some(level) = own.bank.filter(|_| is_foot) {
                let sealed = |y: &i32| is(*y) == Level0::Sealed;
                closed += (level - 3..=level).filter(sealed).count();
            }
        }
        [pairs, closed]
    }

    /// The mouths those blocks are: put together where they touch, by a side, an edge or a
    /// corner.
    fn mouths(mut open: BTreeMap<[i32; 3], Before>) -> Vec<Mouth> {
        let mut all = Vec::new();
        while let Some((first, before)) = open.pop_first() {
            let mut blocks = BTreeMap::from([(first, before)]);
            let mut next = VecDeque::from([first]);
            while let Some([x, y, z]) = next.pop_front() {
                for k in 0..27 {
                    let near = [x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1];
                    if let Some(before) = open.remove(&near) {
                        blocks.insert(near, before);
                        next.push_back(near);
                    }
                }
            }
            all.push(Mouth { blocks });
        }
        all
    }
}

/// **What comes out of a canyon's wall at its river does not lie open under the water**: from
/// the river's edge a cave's floor goes down no faster than one walks, a block a column. The
/// mouths are there all the same. Asked where the river stands at the height of a storey of
/// the caves, for nowhere else can one come out beside it.
fn no_cave_lies_open_under_the_river(c: &Floored) {
    let mut squares = c.feet();
    squares.retain(|at| {
        let middle = at.map(|v| v + 32);
        let trunk = c.trunk(middle.map(f64::from), 700.0);
        let level = SEA_LEVEL + (by(&trunk, middle).level / 256.0) as i32;
        (level - STOREY_BASE + 6).rem_euclid(STOREY) < 20
    });
    let every = squares.len() / 160 + 1;
    let (mut open, mut pairs, mut closed) = (BTreeMap::new(), 0, 0);
    for at in squares.iter().step_by(every) {
        let [a, b] = c.openings(*at, &mut open);
        (pairs, closed) = (pairs + a, closed + b);
    }
    let mouths = Floored::mouths(open);
    let on_foot = mouths.iter().filter(|m| m.is_on_foot()).count();
    let under: Vec<_> = mouths
        .iter()
        .flat_map(|m| m.blocks.iter().find(|(_, b)| b.is_under_the_river()))
        .collect();
    eprintln!(
        "{}: {pairs} pairs at the foot in every {every} of {} squares, {} mouths, {on_foot} on \
         foot, {} under the river; {closed} blocks of caves closed by the wall",
        c.what,
        squares.len(),
        mouths.len(),
        under.len()
    );
    assert!(under.is_empty(), "{}: under the river {under:?}", c.what);
    assert!(closed > 0, "{}: no cave comes to the river", c.what);
    assert!(on_foot > 0, "{}: no mouth on foot", c.what);
}

/// **The mouths at the foot of the canyons' walls**, on the valley's ground and on every floor:
/// how many there are along the whole trunk, how many of them one walks into, in how many places
/// (squares of 64 blocks, for a gallery along the wall opens again and again), and how many lie
/// open under the river before them. Of the two test canyons and of those round the origin of
/// the game's world.
#[test]
#[ignore = "a measurement, minutes: cargo test --release -p cubara-world --lib the_mouths_at_the_foot_of_the_walls_measured -- --ignored --nocapture"]
fn the_mouths_at_the_foot_of_the_walls_measured() {
    use FloorKind::{Dry, Green, River};
    type Canyons = dyn Fn(Floors) -> Fixture + Sync;
    let floors = [
        Floors::Valley,
        Floors::All(Green),
        Floors::All(Dry),
        Floors::All(River),
    ];
    let mut canyons: Vec<(String, Box<Canyons>)> = Vec::new();
    for kind in [Kind::Narrow, Kind::Wide] {
        let of = move |floors| fixture_in(Maps::with_canyon_floors(SEED, floors), kind);
        canyons.push((format!("test {kind:?}"), Box::new(of)));
    }
    let game = Maps::for_the_game(maps_seed(DEFAULT_SEED));
    for (ci, cj) in (-2..=2).flat_map(|j| (-2..=2).map(move |i| (i, j))) {
        let plan = game.canyon_cell(ci, cj).expect("maps with canyons");
        for (k, canyon) in plan.canyons.iter().enumerate() {
            let of = move |floors| {
                let maps = Maps::with_canyon_floors(maps_seed(DEFAULT_SEED), floors);
                canyon_in(maps, (ci, cj), k)
            };
            let what = format!("({ci}, {cj}) {k} {:?}", canyon.kind);
            canyons.push((what, Box::new(of)));
        }
    }
    // Per kind and floor: canyons, pairs at the foot, mouths, two rows high, on foot, places on
    // foot, under the river.
    let sums = std::sync::Mutex::new([[[0usize; 7]; 4]; 2]);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((what, of)) = canyons.get(i) else {
                    return;
                };
                let mut text = String::new();
                for (f, floor) in floors.into_iter().enumerate() {
                    let c = Floored::of(what.clone(), of(floor), Dry);
                    let (mut open, mut pairs) = (BTreeMap::new(), 0);
                    for at in c.feet() {
                        pairs += c.openings(at, &mut open)[0];
                    }
                    let mouths = Floored::mouths(open);
                    let on_foot: Vec<&Mouth> = mouths.iter().filter(|m| m.is_on_foot()).collect();
                    let places: HashSet<[i32; 2]> = on_foot
                        .iter()
                        .filter_map(|m| m.blocks.first_key_value())
                        .map(|([x, _, z], _)| [x, z].map(|v| v.div_euclid(64)))
                        .collect();
                    let tall = |m: &&Mouth| m.blocks.keys().any(|at| m.high(*at) >= 2);
                    let under = |m: &&Mouth| m.is_under_the_river();
                    let counts = [
                        1,
                        pairs,
                        mouths.len(),
                        mouths.iter().filter(tall).count(),
                        on_foot.len(),
                        places.len(),
                        mouths.iter().filter(under).count(),
                    ];
                    text += &format!("MOUTHS {what} {floor:?}: {:?}\n", &counts[1..]);
                    for m in mouths.iter().filter(under).take(3) {
                        let at = m.blocks.iter().find(|(_, b)| b.is_under_the_river());
                        text += &format!("  under the river {at:?}\n");
                    }
                    let mut large = on_foot;
                    large.sort_by_key(|m| std::cmp::Reverse(m.blocks.len()));
                    for m in large.iter().take(3) {
                        let (at, before) = m.blocks.first_key_value().expect("a block");
                        let [x, z] = before.at;
                        text += &format!("  {} blocks from {at:?}, by {x} {z}\n", m.blocks.len());
                    }
                    let kind = usize::from(c.kind == Kind::Wide);
                    let mut sums = sums.lock().expect("no panic in a thread");
                    for (sum, n) in sums[kind][f].iter_mut().zip(counts) {
                        *sum += n;
                    }
                }
                eprint!("{text}");
            });
        }
    });
    let sums = sums.into_inner().expect("no panic in a thread");
    for (kind, of_kind) in ["Narrow", "Wide"].into_iter().zip(sums) {
        for (floor, sum) in floors.into_iter().zip(of_kind) {
            eprintln!(
                "MOUTHS all {kind} {floor:?}: {} canyons, {} pairs, {} mouths, {} two rows high, \
                 {} on foot in {} places, {} under the river",
                sum[0], sum[1], sum[2], sum[3], sum[4], sum[5], sum[6]
            );
        }
    }
}

impl Floored {
    /// Whether a sinkhole takes ground that this canyon has cut.
    fn is_sunk_by(&self, hole: &Sinkhole) -> bool {
        let at = hole.mouth.map(|v| v.div_euclid(16) as i32);
        let (min, max) = (at.map(|v| v - 66), at.map(|v| v + 66));
        let land = self.gen.without_caves().tiled(min, max);
        (0..133 * 133).any(|i| {
            let [x, z] = [min[0] + i % 133, min[1] + i / 133];
            let lift = self.f.canyon().lift_at(x, z);
            let (g, _) = land.carved_at(x, z);
            let is_cut = lift != 0 && land.with_canyons(g, x, z).ground < g.saturating_add(lift);
            is_cut && hole.sunk(x, z, land.ground_at(x, z).surface).is_some()
        })
    }
}

/// **The land sinks nowhere in a canyon**, on its floor nor on that of a side canyon, which
/// wears the land's own grass. On the land it lifts it does. Before there was a rule sixteen
/// lay in the first of these canyons, and one came into the second by less than four columns.
#[test]
fn no_sinkhole_lies_in_a_canyon() {
    for (seed, cell, k) in [(DEFAULT_SEED, (-2, -1), 0), (2, (-2, -2), 0)] {
        let f = canyon_in(Maps::for_the_game(maps_seed(seed)), cell, k);
        let bottom = f.canyon().bottom.expect("a floor");
        let c = Floored::of(format!("seed {seed}'s"), f, bottom);
        let (lo, hi) = c.f.canyon().lifted_area();
        let holes = c.gen.sinkholes(lo, hi);
        let of_it: Vec<[i64; 2]> = holes
            .iter()
            .filter(|hole| c.is_sunk_by(hole))
            .map(|hole| hole.mouth.map(|v| v.div_euclid(16)))
            .collect();
        let [all, its] = [holes.len(), of_it.len()];
        eprintln!("{}: {all} sinkholes on its land, {its} in it", c.what);
        assert!(of_it.is_empty(), "{}: in the canyon {of_it:?}", c.what);
        assert!(all > 300, "{}: {all} sinkholes on its land", c.what);
    }
}

/// **The land's own still water and its sinkholes by the game's canyons**: the columns on a
/// canyon's floor where a lake's or a basin's water would stand or its bank (§12.32), what the
/// floor makes of the water round them, and the sinkholes that take ground a canyon has cut.
#[test]
#[ignore = "a measurement, minutes: cargo test --release -p cubara-world --lib the_still_water_and_the_sinkholes_at_the_games_canyons_measured -- --ignored --nocapture"]
fn the_still_water_and_the_sinkholes_at_the_games_canyons_measured() {
    std::thread::scope(|scope| {
        for seed in [DEFAULT_SEED, 1, 2, 3] {
            scope.spawn(move || {
                let maps = Maps::for_the_game(maps_seed(seed));
                let hydro = Hydro::new(maps.clone());
                let mut near = Near::default();
                let mut sum = [0usize; 6];
                for (ci, cj) in (-2..=2).flat_map(|j| (-2..=2).map(move |i| (i, j))) {
                    let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
                    for k in 0..plan.canyons.len() {
                        let f = canyon_in(maps.clone(), (ci, cj), k);
                        let bottom = f.canyon().bottom.expect("a floor");
                        let what = format!("seed {seed} cell ({ci}, {cj}) canyon {k} {bottom:?}");
                        let c = Floored::of(what, f, bottom);
                        sum[0] += 1;
                        let (mut still, mut banks, mut places) = (0, 0, Vec::<[i32; 2]>::new());
                        for at in c.walls.floor().into_iter().flat_map(|floor| floor.cells()) {
                            let last = at.map(|v| v + 63);
                            hydro.near_area(at.map(f64::from), last.map(f64::from), 1, &mut near);
                            let basin = near.pools().iter().any(|p| p.level.is_finite());
                            if near.lakes().is_empty() && !basin {
                                continue;
                            }
                            let tile = c.gen.tiled(at, last);
                            for i in 0..64 * 64 {
                                let p = [at[0] + i % 64, at[1] + i / 64];
                                let (g, river) = tile.carved_at(p[0], p[1]);
                                let Some(b) = river else { continue };
                                let is_still = b.water.is_some() && b.dir == 0;
                                if !is_still && b.bank.is_none() {
                                    continue;
                                }
                                if tile.with_canyons(g, p[0], p[1]).water == Water::Land {
                                    continue;
                                }
                                still += usize::from(is_still);
                                banks += usize::from(b.bank.is_some());
                                let far = |o: &[i32; 2]| {
                                    (o[0] - p[0]).abs().max((o[1] - p[1]).abs()) > 60
                                };
                                if places.iter().all(far) {
                                    places.push(p);
                                }
                            }
                        }
                        let mut water = Waters::default();
                        for at in &places {
                            c.look(at.map(f64::from), 45.0, &mut water);
                        }
                        let (lo, hi) = c.f.canyon().lifted_area();
                        let holes = c.gen.sinkholes(lo, hi);
                        let cut: Vec<[i32; 2]> = holes
                            .iter()
                            .filter(|hole| c.is_sunk_by(hole))
                            .map(|hole| hole.mouth.map(|v| v.div_euclid(16) as i32))
                            .collect();
                        sum[1] += still;
                        sum[2] += banks;
                        sum[3] += water.hangs.len();
                        sum[4] += holes.len();
                        sum[5] += cut.len();
                        if still + banks + cut.len() > 0 {
                            eprintln!(
                                "{}: {still} columns of the land's still water on its floor, \
                                 {banks} of its banks at {:?}: {} hang {:?}, {} steep, {} dots; \
                                 {} sinkholes on the lifted land, {} in the canyon {:?}",
                                c.what,
                                &places[..places.len().min(4)],
                                water.hangs.len(),
                                &water.hangs[..water.hangs.len().min(3)],
                                water.steep.len(),
                                water.dots.len(),
                                holes.len(),
                                cut.len(),
                                &cut[..cut.len().min(6)],
                            );
                        }
                    }
                }
                eprintln!(
                    "seed {seed}: {} canyons; {} columns of still water and {} of its banks on \
                     their floors, {} hang; {} sinkholes on their land, {} in the canyons",
                    sum[0], sum[1], sum[2], sum[3], sum[4], sum[5]
                );
            });
        }
    });
}
