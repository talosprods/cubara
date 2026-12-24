//! The floors of the canyons (§12.21.13): one of three to a canyon, drawn from the
//! seed and the climate, the same from every question; what each is made of; and
//! what a player finds there.

use std::collections::{HashSet, VecDeque};

use super::floor::{draw, FloorKind, Floors, READS};
use super::tests_walls::{fixture_in, Fixture, SEED};
use super::*;
use crate::worldgen::map::hashing::ASKED;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{Cover, WorldGen, CONTINENT_SEED_MIX, SEA_LEVEL};

const FLOORS: [FloorKind; 3] = [FloorKind::River, FloorKind::Green, FloorKind::Dry];
const KINDS: [Kind; 2] = [Kind::Narrow, Kind::Wide];

/// The test canyon of `kind` with floor `bottom`.
fn floored(kind: Kind, bottom: FloorKind) -> Fixture {
    fixture_in(Maps::with_canyon_floors(SEED, Floors::All(bottom)), kind)
}

/// Every pair of a canyon and a floor.
fn each() -> impl Iterator<Item = (String, Kind, FloorKind, Fixture)> {
    KINDS.into_iter().flat_map(|kind| {
        FLOORS.map(|bottom| {
            (
                format!("{kind:?} {bottom:?}"),
                kind,
                bottom,
                floored(kind, bottom),
            )
        })
    })
}

/// The points of the trunk where the canyon is lifted in full, with the floor's half
/// width, at least `gap` blocks apart.
fn trunk(f: &Fixture, gap: f64) -> Vec<([f64; 2], f64)> {
    let (walls, c) = (f.walls(), f.canyon());
    let mut out: Vec<([f64; 2], f64)> = Vec::new();
    for p in walls.pieces().iter().filter(|p| p.trunk) {
        for q in walls.points_of(p) {
            let at = [q.x, q.z];
            let full = c.lift_at(q.x.floor() as i32, q.z.floor() as i32) >= c.lift;
            let far = |o: &[f64; 2]| (o[0] - at[0]).powi(2) + (o[1] - at[1]).powi(2) >= gap * gap;
            if full && out.iter().all(|(o, _)| far(o)) {
                out.push((at, q.f));
            }
        }
    }
    out
}

/// The segments of the trunk with an end within `r` blocks of `at`.
fn lines(f: &Fixture, at: [f64; 2], r: f64) -> Vec<[[f64; 2]; 2]> {
    let walls = f.walls();
    let near = |p: [f64; 2]| (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) <= r * r;
    let trunk = walls.pieces().iter().filter(|p| p.trunk);
    trunk
        .flat_map(|p| walls.points_of(p).windows(2))
        .map(|w| [[w[0].x, w[0].z], [w[1].x, w[1].z]])
        .filter(|[a, b]| near(*a) || near(*b))
        .collect()
}

/// How far `p` lies from the nearest of `lines`, and on which side of it.
fn across(lines: &[[[f64; 2]; 2]], p: [i32; 2]) -> (f64, bool) {
    let p = p.map(f64::from);
    let of = |[a, b]: &[[f64; 2]; 2]| segment_distance(p, *a, *b);
    let near = lines.iter().min_by(|a, b| of(a).total_cmp(&of(b)));
    let [a, b] = near.expect("a trunk");
    let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    (of(&[*a, *b]), cross >= 0.0)
}

/// The columns within `r` blocks of `at`.
fn disc(at: [f64; 2], r: f64) -> impl Iterator<Item = [i32; 2]> {
    let (x0, z0, n) = (at[0].floor() as i32, at[1].floor() as i32, r.ceil() as i32);
    (-n..=n)
        .flat_map(move |j| (-n..=n).map(move |i| [i, j]))
        .filter(move |[i, j]| f64::from(i * i + j * j) <= r * r)
        .map(move |[i, j]| [x0 + i, z0 + j])
}

#[test]
fn a_canyons_floor_is_the_same_from_every_question() {
    // From a tile, a tile beside it, a far quad and a lone column: the ground, what
    // it wears and the water on it.
    let mut wet = 0;
    for (what, _, bottom, f) in each() {
        let gen = f.gen();
        let mut at = f.floor_points(2);
        at.extend(f.wall_points(2));
        let mut mine = 0;
        for [x, z] in at {
            let (min, max) = ([x - 40, z - 40], [x + 39, z + 39]);
            let (tile, beside) = (
                gen.tiled(min, max),
                gen.tiled([x - 7, z - 90], [x + 80, z + 9]),
            );
            let quads = [8, 16].map(|q| gen.lod(q, min, max));
            for z in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    let lone = gen.column(x, z);
                    assert_eq!(tile.column(x, z), lone, "{what}: a tile at {x} {z}");
                    if x >= min[0] + 33 && z < min[1] + 50 {
                        assert_eq!(beside.column(x, z), lone, "{what}: beside at {x} {z}");
                    }
                    for q in &quads {
                        assert_eq!(q.column(x, z), lone, "{what}: a quad at {x} {z}");
                    }
                    mine += usize::from(lone.cover.loose().is_some());
                    wet += usize::from(
                        bottom == FloorKind::River && lone.water_top.is_some() && lone.flow == 0,
                    );
                }
            }
        }
        assert!(mine > 500, "{what}: {mine} columns of its own");
    }
    assert!(wet > 5_000, "{wet} columns of a canyon's own water");
}

#[test]
fn a_floor_leaves_the_walls_and_the_land_as_they_were() {
    // Against the same canyon without a floor of its own: outside the floor and the
    // foot of its walls not one column differs, no column stands over the lifted
    // land, only fallen rock, a river's bars and its banks and the sand of a dry bed lie
    // higher than the valley did, and only a river's bed lies lower, with the foot of
    // the wall that now goes down to it: never under the river's own level, so never a
    // dry hole beside the water.
    let plain = Maps::for_the_game(SEED);
    for (what, kind, bottom, f) in each() {
        let (walls, c) = (f.walls(), f.canyon());
        let (mut same, mut higher, mut lower) = (0, 0, 0);
        let mut at = f.wall_points(4);
        at.extend(f.floor_points(2));
        // How far fallen rock can stand up a wall of `s`: it falls at 0.72 a block
        // from the wall's foot on, and starts at most a seventh of the lift up.
        let foot = 0.14 * f64::from(c.lift) / 256.0 / (c.steep * 0.45 - 0.72);
        let reach = foot + if kind == Kind::Narrow { 12.0 } else { 32.0 } + 12.0;
        for [x0, z0] in at {
            for z in (z0 - 200..z0 + 200).step_by(3) {
                for x in (x0 - 200..x0 + 200).step_by(3) {
                    let g = f.g(x, z);
                    let own = f.maps.canyon_column(g, x, z);
                    let was = plain.canyon_column(g, x, z);
                    assert!(own.ground <= g + c.lift_at(x, z), "{what}: over the land");
                    if own == was {
                        same += 1;
                        continue;
                    }
                    let (near, river) = walls
                        .pieces()
                        .iter()
                        .filter(|p| p.trunk)
                        .flat_map(|p| walls.points_of(p).windows(2))
                        .map(|w| {
                            let (a, b) = ([w[0].x, w[0].z], [w[1].x, w[1].z]);
                            let d = segment_distance([f64::from(x), f64::from(z)], a, b);
                            (d - w[0].f.max(w[1].f), w[0].l.min(w[1].l))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .expect("a trunk");
                    assert!(near <= reach, "{what}: {near:.0} from the floor at {x} {z}");
                    if own.ground > was.ground {
                        higher += 1;
                        // (Where the lift ends a floor is no higher than the land there.)
                        let land = own.ground == g + c.lift_at(x, z);
                        assert!(
                            land || own.cover == Cover::Rubble
                                || own.level.is_some()
                                || (bottom, own.cover) == (FloorKind::Dry, Cover::RedSand),
                            "{what}: raised at {x} {z}: {own:?}, was {was:?}"
                        );
                    } else if own.ground < was.ground {
                        lower += 1;
                        assert!(
                            own.level.is_some() || f64::from(own.ground) >= river.floor() - 1.0,
                            "{what}: cut at {x} {z}: {own:?}, the river at {river}"
                        );
                    }
                }
            }
        }
        eprintln!("{what}: same {same}, higher {higher}, lower {lower}");
        assert!(same > 10_000 && higher > 200, "{what}: {same} {higher}");
        assert!(lower > 200, "{what}: {lower}");
    }
}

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
fn no_canyon_wears_the_plains_grass_from_wall_to_wall() {
    // Where the canyon is lifted in full: of the floor's columns, those that wear
    // the land's own grass, dry. (A green floor's lush strip is grass; it is a strip.)
    for (what, _, bottom, f) in each() {
        let gen = f.gen();
        let (mut all, mut grass, mut worst) = (0usize, 0usize, 0.0f64);
        for (at, half) in trunk(&f, 900.0) {
            let r = half.min(140.0);
            let tile = gen.tiled(
                [at[0] as i32 - 142, at[1] as i32 - 142],
                [at[0] as i32 + 142, at[1] as i32 + 142],
            );
            let (mut here, mut green) = (0usize, 0usize);
            for [x, z] in disc(at, r) {
                let c = tile.column(x, z);
                here += 1;
                green += usize::from(c.water_top.is_none() && c.cover.loose().is_none());
            }
            all += here;
            grass += green;
            worst = worst.max(green as f64 / here as f64);
        }
        let share = grass as f64 / all as f64;
        eprintln!(
            "{what}: {:.0}% grass, {:.0}% at most",
            100.0 * share,
            100.0 * worst
        );
        let most = match bottom {
            FloorKind::Green => 0.75,
            _ => 0.1,
        };
        assert!(share < most, "{what}: {share:.2} of the floor is grass");
    }
}

#[test]
fn a_river_fills_its_canyon_is_deep_and_can_be_left() {
    for kind in KINDS {
        let f = floored(kind, FloorKind::River);
        let gen = f.gen();
        let (mut all, mut wet, mut deep, mut shores) = (0usize, 0usize, 0usize, 0usize);
        let places = trunk(&f, 700.0);
        for (at, half) in &places {
            let r = half.min(200.0);
            let (x, z) = (at[0] as i32, at[1] as i32);
            let tile = gen.tiled([x - 202, z - 202], [x + 202, z + 202]);
            let mut shore = false;
            for [x, z] in disc(*at, r) {
                let c = tile.column(x, z);
                all += 1;
                if let Some(top) = c.water_top {
                    wet += 1;
                    // Too deep to stand in.
                    deep += usize::from(top - c.surface >= 2);
                    continue;
                }
                // Dry ground one can climb onto from the water beside it.
                shore = shore
                    || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(i, j)| {
                        let n = tile.column(x + i, z + j);
                        n.water_top.is_some_and(|top| c.surface <= top + 1)
                    });
            }
            shores += usize::from(shore);
        }
        let share = |n: usize| n as f64 / all as f64;
        eprintln!(
            "{kind:?}: {:.0}% of the floor under water, {:.0}% too deep to stand in, a shore at {shores} of {} places",
            100.0 * share(wet),
            100.0 * share(deep),
            places.len()
        );
        assert!(share(wet) > 0.6, "{kind:?}: {:.2} wet", share(wet));
        assert!(share(deep) > 0.5, "{kind:?}: {:.2} deep", share(deep));
        assert!(3 * shores >= places.len(), "{kind:?}: {shores} shores");
    }
}

#[test]
fn the_islands_of_a_river_are_few_long_and_green() {
    // In the stream, off the sand at the walls' feet: whatever stands dry there is an
    // island of its own, never a crumb; at most two lie near each other; each is sand
    // round a green top and nothing else.
    let f = floored(Kind::Wide, FloorKind::River);
    let gen = f.gen();
    let (mut islands, mut places) = (0usize, 0usize);
    for (at, half) in trunk(&f, 800.0) {
        let r = 1.05 * half;
        let (lo, n) = (at.map(|v| (v - r).floor() as i32), r.ceil() as i32 * 2);
        let tile = gen.tiled(lo, lo.map(|v| v + n));
        // Every other column.
        let dry: HashSet<[i32; 2]> = disc(at, r)
            .filter(|p| p[0] % 2 == 0 && p[1] % 2 == 0)
            .filter(|p| tile.column(p[0], p[1]).water_top.is_none())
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

#[test]
fn a_green_floor_has_a_river_of_its_own_and_red_sand_at_its_walls() {
    // The river 20 to 30 blocks wide in a wide canyon and half that in a narrow one (more
    // where the river that runs in is as wide itself), sand along it, green behind the
    // sand and red sand at the walls' feet.
    for (kind, widths, most) in [
        (Kind::Wide, 20.0..32.0, 40.0),
        (Kind::Narrow, 9.0..17.0, 20.0),
    ] {
        let mut wides = Vec::new();
        let f = floored(kind, FloorKind::Green);
        let gen = f.gen();
        let (mut shore, mut sandy, mut edge, mut red) = (0usize, 0usize, 0usize, 0usize);
        let (mut near, mut lush) = (0usize, 0usize);
        for (at, half) in trunk(&f, 900.0) {
            let r = half + 4.0;
            let tile = gen.tiled(
                at.map(|v| (v - r - 2.0) as i32),
                at.map(|v| (v + r + 2.0) as i32),
            );
            // As wide as its water in a round of 40 blocks is over that round's middle.
            let wet = disc(at, 40.0).filter(|p| tile.column(p[0], p[1]).water_top.is_some());
            let wide = wet.count() as f64 / 80.0;
            assert!(
                (widths.start * 0.8..most).contains(&wide),
                "{kind:?}: {wide:.0} wide at {at:?}"
            );
            wides.push(wide);
            let line = lines(&f, at, r + 200.0);
            for p in disc(at, r).filter(|p| (p[0] + 3 * p[1]) % 7 == 0) {
                let c = tile.column(p[0], p[1]);
                let (d, _) = across(&line, p);
                if c.water_top.is_some() {
                    continue;
                }
                let wet = |(i, j)| tile.column(p[0] + i, p[1] + j).water_top.is_some();
                if d < half * 0.5 && [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().any(wet) {
                    shore += 1;
                    sandy += usize::from(c.cover == Cover::Sand);
                }
                let (lo, hi) = if kind == Kind::Wide {
                    (28.0, 60.0)
                } else {
                    (12.0, 15.0)
                };
                if (lo..hi).contains(&d) {
                    near += 1;
                    lush += usize::from(c.cover == Cover::Lush);
                }
                if (half * 0.93..half - 2.0).contains(&d) {
                    edge += 1;
                    red += usize::from(matches!(c.cover, Cover::RedSand | Cover::Rubble));
                }
            }
        }
        wides.sort_by(f64::total_cmp);
        let middle = wides[wides.len() / 2];
        assert!(widths.contains(&middle), "{kind:?}: {middle:.0} wide");
        let of = |n: usize, all: usize| n as f64 / all.max(1) as f64;
        eprintln!(
            "{kind:?}: {:.2} of {shore} shore sand, {:.2} of {near} green, {:.2} of {edge} red",
            of(sandy, shore),
            of(lush, near),
            of(red, edge)
        );
        assert!(
            shore > 50 && of(sandy, shore) > 0.9,
            "{kind:?}: {sandy} of {shore}"
        );
        assert!(of(lush, near) > 0.6, "{kind:?}: {lush} of {near}");
        assert!(of(red, edge) > 0.7, "{kind:?}: {red} of {edge}");
    }
}

#[test]
fn no_cave_opens_in_an_island_or_a_beach() {
    // The dry ground a canyon's river made is whole: no pit in it, near or in the
    // record far terrain is drawn from. Trees do stand on it.
    let f = floored(Kind::Wide, FloorKind::River);
    let gen = f.gen();
    let (mut dry, mut cut) = (0usize, 0usize);
    for (at, half) in trunk(&f, 1_600.0) {
        let r = half + 10.0;
        let tile = gen.tiled(
            at.map(|v| (v - r - 2.0) as i32),
            at.map(|v| (v + r + 2.0) as i32),
        );
        for p in disc(at, r) {
            let c = tile.column(p[0], p[1]);
            if c.water_top.is_none() && matches!(c.cover, Cover::Sand | Cover::Lush) {
                dry += 1;
                cut += usize::from(c.top < c.surface);
                assert_eq!(c.top, c.surface, "a pit at {p:?}");
                assert!(!tile.ground_at(p[0], p[1]).in_a_river(), "no tree at {p:?}");
            }
        }
    }
    assert!(dry > 5_000 && cut == 0, "{cut} pits in {dry} columns");
}

#[test]
fn a_side_river_runs_on_into_the_water_of_the_floor() {
    // Where the land's own side rivers run over the floor of the valley, a floor with
    // water takes at most a few blocks of them away, in a step down.
    let plain = Maps::for_the_game(SEED);
    let was = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, plain);
    let mut met = 0;
    for bottom in [FloorKind::River, FloorKind::Green] {
        for kind in KINDS {
            let f = floored(kind, bottom);
            let (gen, walls) = (f.gen(), f.walls());
            for p in walls.pieces().iter().filter(|p| !p.trunk) {
                let (mut gap, mut wet) = (0, false);
                for w in walls.points_of(p).windows(2) {
                    // Down at the level the line has without the canyon.
                    if w[0].u > 0.0 || w[1].u > 0.0 {
                        continue;
                    }
                    let d = [w[1].x - w[0].x, w[1].z - w[0].z];
                    let n = (d[0].abs().max(d[1].abs())).ceil().max(1.0) as i32;
                    for k in 0..n {
                        let t = f64::from(k) / f64::from(n);
                        let at = [w[0].x + d[0] * t, w[0].z + d[1] * t];
                        let (x, z) = (at[0].floor() as i32, at[1].floor() as i32);
                        if was.column(x, z).water_top.is_none() {
                            continue;
                        }
                        if gen.column(x, z).water_top.is_some() {
                            (gap, wet) = (0, true);
                            met += 1;
                        } else {
                            gap += 1;
                        }
                        assert!(
                            !wet || gap <= 4,
                            "{kind:?} {bottom:?}: {gap} blocks without water at {x} {z}"
                        );
                    }
                }
            }
        }
    }
    assert!(met > 200, "{met} columns of side rivers");
}

#[test]
fn a_dry_floor_is_red_sand_with_a_thin_old_bed() {
    // No water where the canyon is lifted in full; red sand, and only in the bed the
    // river left, along its line, gravel in tongues and mud in the pools it dried up in.
    for (kind, bed) in [(Kind::Wide, 48.0), (Kind::Narrow, 20.0)] {
        let f = floored(kind, FloorKind::Dry);
        let gen = f.gen();
        let mut of = [0usize; 9];
        for (at, half) in trunk(&f, 900.0) {
            let r = half - 2.0;
            let tile = gen.tiled(
                at.map(|v| (v - r - 2.0) as i32),
                at.map(|v| (v + r + 2.0) as i32),
            );
            let line = lines(&f, at, r + 200.0);
            for p in disc(at, r).filter(|p| (p[0] + 3 * p[1]) % 7 == 0) {
                let c = tile.column(p[0], p[1]);
                assert_eq!(c.water_top, None, "{kind:?}: water at {p:?}");
                of[c.cover as usize] += 1;
                if matches!(c.cover, Cover::Gravel | Cover::Mud) {
                    let (d, _) = across(&line, p);
                    assert!(d < bed, "{kind:?}: {:?} {d:.0} from the old river", c.cover);
                }
            }
        }
        let all: usize = of.iter().sum();
        let share = |cover: Cover| of[cover as usize] as f64 / all as f64;
        eprintln!(
            "{kind:?}: {:.3} red sand, {:.3} rubble, {:.3} gravel, {:.3} mud",
            share(Cover::RedSand),
            share(Cover::Rubble),
            share(Cover::Gravel),
            share(Cover::Mud)
        );
        assert!(
            share(Cover::RedSand) + share(Cover::Rubble) > 0.8,
            "{kind:?}: {of:?}"
        );
        let thin = if kind == Kind::Wide { 0.03 } else { 0.12 };
        assert!(
            (0.0005..thin).contains(&share(Cover::Gravel)),
            "{kind:?}: {of:?}"
        );
        assert!(
            (0.0005..thin).contains(&share(Cover::Mud)),
            "{kind:?}: {of:?}"
        );
    }
}

#[test]
fn every_lip_of_a_river_can_be_waded_and_walked_up() {
    // At each place where one pool runs over into the next: on foot, a step of a
    // block at most, in water a block deep at most, from one wall's foot to the
    // other's, and from the lower pool up to the higher.
    for kind in KINDS {
        let f = floored(kind, FloorKind::River);
        let (gen, walls) = (f.gen(), f.walls());
        let floor = walls.floor().expect("a floor");
        let pools: Vec<(i32, i32)> = floor.pools().collect();
        assert!(pools.len() > 2, "{kind:?}: {pools:?}");
        assert!(pools.windows(2).all(|w| w[0].0 < w[1].0), "{pools:?}");
        let places = trunk(&f, 3.0);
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
                "{kind:?}: {below} to {level}"
            );
            let r = half.ceil() as i32 + 40;
            let (x0, z0) = (at[0].floor() as i32, at[1].floor() as i32);
            let tile = gen.tiled([x0 - r, z0 - r], [x0 + r, z0 + r]);
            let stand = |[x, z]: [i32; 2]| {
                let inside = (x - x0).abs() < r && (z - z0).abs() < r;
                let c = tile.column(x, z);
                let shallow = c.water_top.is_none_or(|top| top - c.surface <= 1);
                (inside && shallow).then_some(c.surface)
            };
            // From the shallowest column beside the line's own.
            let start = disc(*at, 8.0).find(|p| stand(*p).is_some());
            let start = start.unwrap_or_else(|| panic!("{kind:?}: deep at the lip {lip}"));
            let mut seen = HashSet::from([start]);
            let mut queue = VecDeque::from([start]);
            let (mut sides, mut both) = ([false; 2], [false; 2]);
            let line = lines(&f, *at, f64::from(r) + 200.0);
            while let Some(p) = queue.pop_front() {
                let h = stand(p).expect("one stood here");
                let (d, side) = across(&line, p);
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
                "{kind:?}: no way across at {lip} ({level}), {at:?}"
            );
            assert_eq!(
                both, [true; 2],
                "{kind:?}: no way up at {lip} ({level}), {at:?}"
            );
            crossed += 1;
        }
        eprintln!("{kind:?}: {} pools, {crossed} lips waded", pools.len());
        assert!(crossed > 0, "{kind:?}: no lip looked at");
    }
}

#[test]
fn the_bounds_hold_over_a_canyons_own_floor() {
    // Every column inside the bound of its area, whatever the area's size, and no
    // water over the water's; and a river's bed was under the maps' own bound.
    let mut under = 0;
    for (what, _, _, f) in each() {
        let gen = f.gen();
        for (k, [x, z]) in f.floor_points(6).into_iter().enumerate() {
            let half = [8, 32, 128][k % 3];
            let (min, max) = ([x - half, z - half], [x + half - 1, z + half - 1]);
            let (lo, hi) = f.maps.surface_bound(min, max);
            assert_eq!(
                f.maps.surface_bound_known(min, max),
                Some((lo, hi)),
                "{what}"
            );
            let own = f.maps.ground_bound(min, max).0;
            let tile = gen.tiled(min, max);
            let water = tile.water_bound();
            for z in (min[1]..=max[1]).step_by(half as usize / 8) {
                for x in (min[0]..=max[0]).step_by(half as usize / 8) {
                    let ground = f.ground(x, z);
                    assert!(
                        (lo..=hi).contains(&ground),
                        "{what}: {ground} at {x} {z} outside {lo}..{hi} of {min:?} {max:?}"
                    );
                    under += usize::from(ground < own);
                    let top = tile.column(x, z).water_top;
                    assert!(top.is_none_or(|y| y <= water), "{what}: water at {x} {z}");
                }
            }
        }
    }
    assert!(under > 100, "{under} columns under the maps' own bound");
}

#[test]
fn a_floor_costs_one_read_a_column_and_no_noise() {
    for (what, _, _, f) in each() {
        let gen = f.gen();
        let [x, z] = f.floor_points(1)[0];
        let (min, max) = ([x - 32, z - 32], [x + 31, z + 31]);
        // (Its regions and its rivers' lines made first, once, as a world does.)
        let warm = gen.tiled(min, max);
        warm.column(x, z);
        for (g, name) in [(&gen.tiled(min, max), "a tile"), (&gen, "a lone column")] {
            let mut asked = 0;
            for z in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    READS.with(|c| c.set(0));
                    ASKED.with(|c| c.set(0));
                    f.maps.canyon_column(0, x, z);
                    asked += ASKED.with(|c| c.get());
                    READS.with(|c| c.set(0));
                    g.surface_height(x, z);
                    let reads = READS.with(|c| c.get());
                    assert!(reads <= 1, "{what}: {name} read {reads} floors at {x} {z}");
                }
            }
            assert_eq!(asked, 0, "{what}: the floor asked the noise");
        }
        let bytes = f.walls().floor().expect("a floor").bytes();
        eprintln!("{what}: {} KB", bytes / 1024);
        assert!(bytes < 6 << 20, "{what}: a floor of {bytes} bytes");
    }
}

#[test]
fn a_canyons_loose_ground_is_as_deep_as_soil_wet_or_dry() {
    let gen = floored(Kind::Narrow, FloorKind::Dry).gen();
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

mod probe {
    use super::super::walls::Walls;
    use super::*;
    use std::collections::BTreeMap;
    use std::time::Instant;

    fn winners(f: &Fixture, x: i32, z: i32) -> String {
        let walls = f.walls();
        let (x0, z0) = (x.div_euclid(8) * 8, z.div_euclid(8) * 8);
        let mut wins: Vec<u32> = [(0, 0), (8, 0), (0, 8), (8, 8), (4, 4)]
            .iter()
            .filter_map(|(a, b)| walls.winner(x0 + a, z0 + b))
            .collect();
        wins.sort_unstable();
        wins.dedup();
        let of = |w: &u32| {
            let p = &walls.pieces()[*w as usize];
            let n = walls.near(*w, f64::from(x), f64::from(z));
            format!(
                "[{w} {} d {:.1} f {:.1} l {:.2} u {:.2} of {:.0}]",
                if p.trunk { "trunk" } else { "side" },
                n.d,
                n.f,
                n.l / 256.0,
                n.u / 256.0,
                p.umax / 256.0
            )
        };
        wins.iter().map(of).collect::<Vec<_>>().join(" ")
    }

    fn side(walls: &Walls, p: [i32; 2]) -> String {
        let near = walls
            .pieces()
            .iter()
            .enumerate()
            .filter(|(_, q)| !q.trunk)
            .map(|(i, q)| {
                let n = walls.near(i as u32, f64::from(p[0]), f64::from(p[1]));
                (n, i, q.umax)
            })
            .min_by(|a, b| a.0.d.total_cmp(&b.0.d));
        near.map_or("no side line".into(), |(n, i, umax)| {
            format!(
                "line {i} d {:.1} f {:.1} l {:.2} u {:.2} of {:.0}",
                n.d,
                n.f,
                n.l / 256.0,
                n.u / 256.0,
                umax / 256.0
            )
        })
    }

    #[test]
    fn times() {
        for kind in KINDS {
            for bottom in FLOORS {
                let t = Instant::now();
                let f = floored(kind, bottom);
                let a = t.elapsed().as_secs_f64();
                let lines = f.walls().pieces().len();
                let b = t.elapsed().as_secs_f64();
                let [x, z] = f.floor_points(1)[0];
                let tile = f.gen().tiled([x - 32, z - 32], [x + 31, z + 31]);
                tile.column(x, z);
                let c = t.elapsed().as_secs_f64();
                let n = trunk(&f, 900.0).len();
                let d = t.elapsed().as_secs_f64();
                eprintln!("{kind:?} {bottom:?}: plan {a:.2} s, walls {b:.2} s ({lines} lines), a tile {c:.2} s, {n} places {d:.2} s");
            }
        }
    }

    #[test]
    fn land() {
        let plain = Maps::for_the_game(SEED);
        for (what, _, bottom, f) in each() {
            let t = Instant::now();
            let (walls, c) = (f.walls(), f.canyon());
            let mut at = f.wall_points(4);
            at.extend(f.floor_points(2));
            let mut seen: BTreeMap<&str, (usize, Vec<String>)> = BTreeMap::new();
            for [x0, z0] in at {
                for z in (z0 - 200..z0 + 200).step_by(3) {
                    for x in (x0 - 200..x0 + 200).step_by(3) {
                        let g = f.g(x, z);
                        let own = f.maps.canyon_column(g, x, z);
                        let was = plain.canyon_column(g, x, z);
                        if own == was {
                            continue;
                        }
                        let (near, river) = walls
                            .pieces()
                            .iter()
                            .filter(|p| p.trunk)
                            .flat_map(|p| walls.points_of(p).windows(2))
                            .map(|w| {
                                let (a, b) = ([w[0].x, w[0].z], [w[1].x, w[1].z]);
                                let d = segment_distance([f64::from(x), f64::from(z)], a, b);
                                (d - w[0].f.max(w[1].f), w[0].l.min(w[1].l))
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .expect("a trunk");
                        let top = g + c.lift_at(x, z);
                        let fine = own.ground == top
                            || own.cover == Cover::Rubble
                            || own.level.is_some()
                            || (bottom, own.cover) == (FloorKind::Dry, Cover::RedSand);
                        let deep =
                            own.level.is_some() || f64::from(own.ground) >= river.floor() - 1.0;
                        let bad = if own.ground > top {
                            "OVER"
                        } else if own.ground > was.ground && !fine {
                            "RAISED"
                        } else if own.ground < was.ground && !deep {
                            "CUT"
                        } else if own.ground == was.ground && near > 0.0 {
                            "SAME GROUND, OFF THE FLOOR"
                        } else {
                            continue;
                        };
                        let e = seen.entry(bad).or_default();
                        e.0 += 1;
                        if e.0 % 23 == 1 && e.1.len() < 9 {
                            let floor = walls.floor().and_then(|f| f.probe(x, z));
                            e.1.push(format!(
                                "{x} {z}: {near:.1} off, g {g}, own {own:?}, was {was:?}, river {river:.0}, floor {floor:?}, {}",
                                winners(&f, x, z)
                            ));
                        }
                    }
                }
            }
            for (bad, (n, some)) in seen {
                eprintln!("{what} {bad}: {n}");
                for s in some {
                    eprintln!("   {s}");
                }
            }
            eprintln!("{what}: {:.1} s", t.elapsed().as_secs_f64());
        }
    }

    #[test]
    fn dry_water() {
        for kind in KINDS {
            let f = floored(kind, FloorKind::Dry);
            let (gen, walls, c) = (f.gen(), f.walls(), f.canyon());
            let floor = walls.floor().expect("a floor");
            let mut found: BTreeMap<(i32, i32), (usize, [i32; 2], usize)> = BTreeMap::new();
            let places = trunk(&f, 300.0);
            let mut seen = HashSet::new();
            for (at, half) in &places {
                let r = half - 2.0;
                let tile = gen.tiled(
                    at.map(|v| (v - r - 2.0) as i32),
                    at.map(|v| (v + r + 2.0) as i32),
                );
                for p in disc(*at, r) {
                    if !seen.insert(p) {
                        continue;
                    }
                    let col = tile.column(p[0], p[1]);
                    if col.water_top.is_some() {
                        let k = (p[0].div_euclid(48), p[1].div_euclid(48));
                        let e = found.entry(k).or_insert((0, p, 0));
                        e.0 += 1;
                        e.2 += usize::from(col.flow != 0);
                    }
                }
            }
            eprintln!(
                "{kind:?} Dry: {} places, {} squares of 48 with water",
                places.len(),
                found.len()
            );
            for (n, p, run) in found.values().take(36) {
                eprintln!(
                    "  {n} columns ({run} run) at {p:?}: lift {:.2}, floor {:?}, {}",
                    f64::from(c.lift_at(p[0], p[1])) / f64::from(c.lift),
                    floor.probe(p[0], p[1]),
                    side(&walls, *p)
                );
            }
        }
    }

    #[test]
    fn green_width() {
        let plain = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::for_the_game(SEED));
        for kind in KINDS {
            let f = floored(kind, FloorKind::Green);
            let gen = f.gen();
            for (at, half) in trunk(&f, 900.0) {
                let of = |gen: &WorldGen| {
                    let tile = gen.tiled(at.map(|v| v as i32 - 84), at.map(|v| v as i32 + 84));
                    let wet = |p: &[i32; 2]| tile.column(p[0], p[1]).water_top.is_some();
                    let all = disc(at, 40.0).filter(|p| wet(p)).count();
                    let shore = disc(at, 80.0)
                        .filter(|p| !wet(p))
                        .map(|p| {
                            let d = [0, 1].map(|a| f64::from(p[a]) + 0.5 - at[a]);
                            (d[0] * d[0] + d[1] * d[1]).sqrt()
                        })
                        .fold(f64::MAX, f64::min);
                    (all as f64 / 80.0, 2.0 * shore)
                };
                let ((a, b), (c, d)) = (of(&gen), of(&plain));
                eprintln!(
                    "{kind:?} at {:.0} {:.0}, floor {half:.0}: {a:.0} by area, {b:.1} by its shore; the valley's river {c:.0}, {d:.1}",
                    at[0], at[1]
                );
            }
        }
    }

    #[test]
    fn brooks() {
        let plain = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::for_the_game(SEED));
        for kind in KINDS {
            let f = floored(kind, FloorKind::Green);
            let (gen, walls) = (f.gen(), f.walls());
            let floor = walls.floor().expect("a floor");
            let mut lost: BTreeMap<(String, i32), (usize, Vec<String>)> = BTreeMap::new();
            let (mut kept, mut seen) = (0usize, HashSet::new());
            for (at, half) in trunk(&f, 600.0) {
                let r = half + 6.0;
                let lo = at.map(|v| (v - r - 2.0) as i32);
                let hi = at.map(|v| (v + r + 2.0) as i32);
                let (now, was) = (gen.tiled(lo, hi), plain.tiled(lo, hi));
                for p in disc(at, r) {
                    if !seen.insert(p) {
                        continue;
                    }
                    let (a, b) = (now.column(p[0], p[1]), was.column(p[0], p[1]));
                    if b.water_top.is_none() {
                        continue;
                    }
                    if a.water_top.is_some() {
                        kept += 1;
                        continue;
                    }
                    let mix = floor.probe(p[0], p[1]);
                    let cut = mix.map_or(-1, |m| m[5].div_euclid(64));
                    let e = lost.entry((format!("{:?}", a.cover), cut)).or_default();
                    e.0 += 1;
                    if e.0 % 97 == 1 && e.1.len() < 4 {
                        e.1.push(format!(
                            "{p:?}: {}, was {}~{:?} flow {}, floor {mix:?}, {}",
                            a.surface,
                            b.surface,
                            b.water_top,
                            b.flow,
                            side(&walls, p)
                        ));
                    }
                }
            }
            eprintln!("{kind:?} Green: {kept} wet columns kept");
            for ((cover, cut), (n, some)) in lost {
                eprintln!("  lost under {cover}, cut {cut}/4: {n}");
                for s in some {
                    eprintln!("     {s}");
                }
            }
        }
    }
}
