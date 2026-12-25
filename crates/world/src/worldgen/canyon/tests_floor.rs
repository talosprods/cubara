//! The floors of the canyons (§12.21.13): one of three to a canyon, drawn from the
//! seed and the climate, the same from every question; what each is made of; and
//! what a player finds there.
//!
//! **One canyon, many checks.** A test canyon takes four seconds to make, so all that is
//! asked of one canyon with one floor shares it: each check is a function named after
//! what it holds, and [`check`] runs them all, whichever fail.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use super::floor::{self, draw, FloorKind, Floors, Under, READS};
use super::ground::{ground_alone, Shaped};
use super::tests_walls::{fixture_in, Fixture, SEED};
use super::walls::Walls;
use super::*;
use crate::worldgen::map::hashing::{hash, ASKED};
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{Cover, WorldGen, SEA_LEVEL};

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
}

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
        let walls = f.walls();
        Floored {
            what: format!("{kind:?} {bottom:?}"),
            kind,
            bottom,
            gen: f.gen(),
            bare: walls.bare(),
            walls,
            f,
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
                        share if share >= 1.0 => 12.0 * r,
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
    let c = Floored::new(kind, bottom);
    let mut failed = Vec::new();
    for (name, check) in checks {
        if catch_unwind(AssertUnwindSafe(|| check(&c))).is_err() {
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
            a_side_river_runs_on_into_the_water,
            every_lip_can_be_waded_and_walked_up,
            no_water_hangs,
            the_bounds_hold,
            it_costs_one_read_a_column_and_no_noise,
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
            the_islands_are_few_long_and_green,
            no_cave_opens_in_an_island_or_a_beach,
            a_side_river_runs_on_into_the_water,
            every_lip_can_be_waded_and_walked_up,
            no_water_hangs,
            the_bounds_hold,
            it_costs_one_read_a_column_and_no_noise,
        ],
    );
}

/// What is asked of a green floor.
const GREEN: [Check; 9] = checks![
    it_is_the_same_from_every_question,
    the_walls_and_the_land_are_as_they_were,
    it_does_not_wear_the_plains_grass,
    it_has_a_river_of_its_own_and_red_sand_at_its_walls,
    a_side_river_runs_on_into_the_water,
    a_brook_runs_out_into_its_river,
    no_water_hangs,
    the_bounds_hold,
    it_costs_one_read_a_column_and_no_noise,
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
const DRY: [Check; 8] = checks![
    it_is_the_same_from_every_question,
    the_walls_and_the_land_are_as_they_were,
    it_does_not_wear_the_plains_grass,
    it_is_red_sand_with_a_thin_old_bed,
    the_rivers_end_at_its_edge,
    no_water_hangs,
    the_bounds_hold,
    it_costs_one_read_a_column_and_no_noise,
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
                if own == was {
                    same += 1;
                    continue;
                }
                let By { beyond, level, .. } = by(&trunk, [x, z]);
                let top = g + canyon.lift_at(x, z);
                higher += usize::from(own.ground > was.ground);
                lower += usize::from(own.ground < was.ground);
                // (Where the lift ends a floor is no higher than the land there.)
                let laid = own.ground == top
                    || own.cover == Cover::Rubble
                    || own.level.is_some()
                    || (c.bottom, own.cover) == (FloorKind::Dry, Cover::RedSand);
                let deep = own.level.is_some() || f64::from(own.ground) >= level.floor() - 1.0;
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
    assert!(higher > 1_200, "{}: {higher} higher", c.what);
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

/// In the stream, off the sand at the walls' feet: whatever stands dry there is an island
/// of its own, never a crumb; at most two lie near each other; each is sand round a green
/// top and nothing else.
fn the_islands_are_few_long_and_green(c: &Floored) {
    let (mut islands, mut places) = (0usize, 0usize);
    for (at, half) in c.places(800.0) {
        let r = 1.05 * half;
        let tile = c.tile(at, r);
        // Every other column.
        let dry: HashSet<[i32; 2]> = disc(at, r)
            .filter(|p| p[0] % 2 == 0 && p[1] % 2 == 0 && !wet(&tile, *p))
            .collect();
        let mut left: Vec<[i32; 2]> = dry.iter().copied().collect();
        left.sort_unstable();
        let (mut seen, mut here) = (HashSet::new(), 0);
        for start in left {
            if !seen.insert(start) {
                continue;
            }
            let mut patch = vec![start];
            let mut k = 0;
            while k < patch.len() {
                let [x, z] = patch[k];
                k += 1;
                for (i, j) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
                    let q = [x + i, z + j];
                    if dry.contains(&q) && seen.insert(q) {
                        patch.push(q);
                    }
                }
            }
            // (One the disc cuts is looked at from another place.)
            let off = |p: &[i32; 2]| {
                let d = [f64::from(p[0]) - at[0], f64::from(p[1]) - at[1]];
                (d[0] * d[0] + d[1] * d[1]).sqrt()
            };
            if patch.iter().any(|p| off(p) > r - 4.0) {
                continue;
            }
            here += 1;
            let long = |a: usize| {
                let of = patch.iter().map(|p| p[a]);
                of.clone().max().expect("a patch") - of.min().expect("a patch")
            };
            assert!(
                long(0).max(long(1)) >= 100 && patch.len() * 4 > 6_000,
                "{} columns at {start:?}",
                patch.len() * 4
            );
            let of = |cover| {
                let wears = |p: &&[i32; 2]| tile.column(p[0], p[1]).cover == cover;
                patch.iter().filter(wears).count()
            };
            let (sand, green) = (of(Cover::Sand), of(Cover::Lush));
            assert_eq!(sand + green, patch.len(), "of sand and green at {start:?}");
            assert!(green > patch.len() / 3, "{green} of {} green", patch.len());
        }
        assert!(here <= 2, "{here} islands round {at:?}");
        islands += here;
        places += 1;
    }
    eprintln!("{islands} islands whole in sight of {places} places");
    assert!(islands >= 3 && islands <= places, "{islands} of {places}");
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
        let green = bank + c.by_kind(14.0, 5.0)..bank + c.by_kind(45.0, 8.0);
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
/// terrain is drawn from. Trees do stand on it. Asked a chunk at a time, as the game does:
/// most of these chunks lie far from the river's line, and are the river's all the same.
fn no_cave_opens_in_an_island_or_a_beach(c: &Floored) {
    const CHUNK: i32 = cubara_voxel::Chunk::SIZE as i32;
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
    assert!(
        dry > c.by_kind(25_000.0, 450.0) as usize,
        "{}: {dry}",
        c.what
    );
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
/// together with the river of the green floor: none ends on the sand beside it. (Where a
/// wall's fallen rock lies over one, it comes out from under that.)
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
        lost.retain(|p| !covered(p));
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
        c.kind == Kind::Narrow || met > 1_000,
        "{}: {met} columns of brooks",
        c.what
    );
}

/// No water where the canyon is lifted in full; red sand, and only in the bed the river
/// left, along its line, gravel in tongues and mud in the pools it dried up in.
fn it_is_red_sand_with_a_thin_old_bed(c: &Floored) {
    let bed = c.by_kind(48.0, 20.0);
    let mut of = [0usize; 9];
    for (at, half) in c.places(c.by_kind(900.0, 150.0)) {
        let r = half - 2.0;
        let tile = c.tile(at, r);
        let trunk = c.trunk(at, r + 200.0);
        for p in disc(at, r).filter(|p| (p[0] + 3 * p[1]) % 7 == 0) {
            let col = tile.column(p[0], p[1]);
            assert_eq!(col.water_top, None, "{}: water at {p:?}", c.what);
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

/// At each place where one pool runs over into the next: on foot, a step of a block at
/// most, in water a block deep at most, from one wall's foot to the other's, and from the
/// lower pool up to the higher.
fn every_lip_can_be_waded_and_walked_up(c: &Floored) {
    let floor = c.walls.floor().expect("a floor");
    let pools: Vec<(i32, i32)> = floor.pools().collect();
    assert!(pools.len() > 2, "{}: {pools:?}", c.what);
    assert!(pools.windows(2).all(|w| w[0].0 < w[1].0), "{pools:?}");
    let places = c.places(3.0);
    let mut crossed = 0;
    for w in pools.windows(2) {
        let ((_, below), (lip, level)) = (w[0], w[1]);
        // The trunk's point nearest to the lip, from where the walk spreads.
        let along = |at: &[f64; 2]| floor.along(at[0].floor() as i32, at[1].floor() as i32);
        let near = places
            .iter()
            .filter_map(|(at, half)| Some(((along(at)? - lip).abs(), at, half)))
            .min_by_key(|(d, _, _)| *d);
        let Some((_, at, half)) = near.filter(|(d, _, _)| *d <= 6) else {
            continue; // where the lift is not whole, or another river begins
        };
        // Two blocks at once are a wall in the water.
        assert!(
            (0..=1).contains(&(level - below)),
            "{}: {below} to {level}",
            c.what
        );
        let r = half.ceil() as i32 + 40;
        let (x0, z0) = (at[0].floor() as i32, at[1].floor() as i32);
        let tile = c.gen.tiled([x0 - r, z0 - r], [x0 + r, z0 + r]);
        let stand = |[x, z]: [i32; 2]| {
            let inside = (x - x0).abs() < r && (z - z0).abs() < r;
            let col = tile.column(x, z);
            let shallow = col.water_top.is_none_or(|top| top - col.surface <= 1);
            (inside && shallow).then_some(col.surface)
        };
        // From the shallowest column beside the line's own.
        let start = disc(*at, 8.0).find(|p| stand(*p).is_some());
        let start = start.unwrap_or_else(|| panic!("{}: deep at the lip {lip}", c.what));
        let mut seen = HashSet::from([start]);
        let mut queue = VecDeque::from([start]);
        let (mut sides, mut both) = ([false; 2], [false; 2]);
        let trunk = c.trunk(*at, f64::from(r) + 200.0);
        while let Some(p) = queue.pop_front() {
            let h = stand(p).expect("one stood here");
            let By { d, side, .. } = by(&trunk, p);
            if d >= half * 0.9 - 2.0 {
                sides[usize::from(side)] = true;
            }
            let own = floor.along(p[0], p[1]).map_or(0, |a| a - lip);
            // In the lower pool's water or beside it, and in the higher pool.
            both[0] |= own < 0 && h <= SEA_LEVEL + below;
            both[1] |= own >= 0;
            for (i, j) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let q = [p[0] + i, p[1] + j];
                if stand(q).is_some_and(|n| (n - h).abs() <= 1) && seen.insert(q) {
                    queue.push_back(q);
                }
            }
        }
        assert_eq!(
            sides, [true; 2],
            "{}: no way across at {lip} ({level}), {at:?}",
            c.what
        );
        assert_eq!(
            both, [true; 2],
            "{}: no way up at {lip} ({level}), {at:?}",
            c.what
        );
        crossed += 1;
    }
    eprintln!("{}: {} pools, {crossed} lips waded", c.what, pools.len());
    assert!(
        crossed > c.by_kind(9.0, 25.0) as usize,
        "{}: {crossed}",
        c.what
    );
}

/// No water stands over the ground beside it: at both ends of the canyon, all along it,
/// and where its side lines come to the floor's edge. Only at a lip does the higher pool
/// end a block over the lower one's bank, and a river of the land where it steps down;
/// water never steps down more than two. And a dry floor brings no water where there was
/// none.
fn no_water_hangs(c: &Floored) {
    let r = c.by_kind(160.0, 60.0);
    let (mut all, mut banks, mut hangs) = (0usize, 0usize, Vec::new());
    let (mut falls, mut fresh) = ([0usize; 6], Vec::new());
    for at in c.meetings(r) {
        let tile = c.tile(at, r);
        let level = |[x, z]: [i32; 2]| {
            let (g, _) = tile.carved_at(x, z);
            tile.with_canyons(g, x, z).level
        };
        for p in disc(at, r).filter(|p| (p[0] + 2 * p[1]) % 5 == 0) {
            let Some(top) = tile.column(p[0], p[1]).water_top else {
                continue;
            };
            all += 1;
            if c.bottom == FloorKind::Dry && !c.was_wet(&tile, p) {
                fresh.push(p);
            }
            for (i, j) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let q = [p[0] + i, p[1] + j];
                let by = tile.column(q[0], q[1]);
                match by.water_top {
                    Some(other) => falls[(top - other).clamp(0, 5) as usize] += 1,
                    None if by.surface < top => {
                        let (own, its) = (level(p), level(q));
                        banks += 1;
                        if its != Some(top - SEA_LEVEL - 1) && (own, its) != (None, None) {
                            hangs.push((top - by.surface, p, own, its));
                        }
                    }
                    None => {}
                }
            }
        }
    }
    eprintln!(
        "{}: of {all} wet columns {banks} over a bank, {} hang, {} new, water steps down {falls:?}",
        c.what,
        hangs.len(),
        fresh.len()
    );
    let first = &hangs[..hangs.len().min(6)];
    assert!(
        hangs.is_empty(),
        "{}: {} hang, {first:?}",
        c.what,
        hangs.len()
    );
    let first = &fresh[..fresh.len().min(6)];
    assert!(
        fresh.is_empty(),
        "{}: {} new, {first:?}",
        c.what,
        fresh.len()
    );
    assert!(all > 10_000, "{}: {all} wet columns", c.what);
    assert!(banks * 2_000 < all, "{}: {banks} of {all}", c.what);
    assert_eq!(falls[3..], [0; 3], "{}: {falls:?}", c.what);
}

/// Every column inside the bound of its area, whatever the area's size, and no water over
/// the water's; and the bed of a wide canyon's river was under the maps' own bound (a
/// narrow one's lies in the channel the land's river had).
fn the_bounds_hold(c: &Floored) {
    let mut under = 0;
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
    assert!(
        under > 200 || (c.kind, c.bottom) != (Kind::Wide, FloorKind::River),
        "{}: {under} columns under the maps' own bound",
        c.what
    );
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
    let bytes = c.walls.floor().expect("a floor").bytes();
    eprintln!("{}: {} KB", c.what, bytes / 1024);
    assert!(bytes < 6 << 20, "{}: a floor of {bytes} bytes", c.what);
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
/// floors and past their edges, in a narrow canyon and in a wide one. It moves with any
/// change to a floor, and where the game has them such a change is a new
/// `WORLDGEN_VERSION`.
#[test]
fn a_canyons_floor_is_pinned_at_1000_places() {
    let maps = Maps::with_canyons(SEED);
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
                h = hash(h, i64::from(u.level.unwrap_or(i32::MAX)), i);
                h = hash(h, i64::from(u.brooks), i64::from(u.inside));
            }
            assert!(own > 300, "{kind:?} {bottom:?}: {own} columns of its own");
            got.push(h);
        }
    }
    assert_eq!(got, PINNED, "a floor moved: {got:#x?}");
}

const PINNED: [u64; 6] = [
    0xba376fb80cdb9769,
    0xd4b9424e97721aa8,
    0xe70ca062bb6c0a96,
    0xc1ab6cc91be7f153,
    0x9016cb6e5f99c406,
    0x042efe845d3dc58b,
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
