//! The floors of the canyons (§12.21.13): one of three to a canyon, drawn from the
//! seed and the climate, the same from every question; what each is made of; and
//! what a player finds there.

use std::collections::{HashSet, VecDeque};

use super::floor::{draw, FloorKind, Floors, READS};
use super::tests_walls::{fixture_in, Fixture, SEED};
use super::*;
use crate::worldgen::map::hashing::ASKED;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{Cover, SEA_LEVEL};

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
    // land, only fallen rock, a river's bars and its banks lie higher than the
    // valley did, and only a river's bed lies lower, with the foot of the wall that
    // now goes down to it: never under the river's own level, so never a dry hole
    // beside the water.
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
                        assert!(
                            own.cover == Cover::Rubble || own.level.is_some(),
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
        assert_eq!(lower > 200, bottom == FloorKind::River, "{what}: {lower}");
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
        let r = 0.72 * half;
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
                patch
                    .iter()
                    .filter(|p| tile.column(p[0], p[1]).cover == cover)
            };
            let (sand, green) = (of(Cover::Sand).count(), of(Cover::Lush).count());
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
        // The highest pool under the river's own level, the lowest first, and never more
        // than a block from one to the next: two blocks at once are a wall in the water.
        assert!(pools
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && (0..=1).contains(&(w[1].1 - w[0].1))));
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
                continue; // where the lift is not whole
            };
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
                "{kind:?}: no way across at {lip} ({level})"
            );
            assert_eq!(both, [true; 2], "{kind:?}: no way up at {lip} ({level})");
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
    for (what, _, bottom, f) in each() {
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
                    if bottom != FloorKind::River {
                        assert!(ground >= own, "{what}: cut at {x} {z}");
                    }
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
    for cover in [Cover::Sand, Cover::Gravel, Cover::RedSand, Cover::Rubble] {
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
