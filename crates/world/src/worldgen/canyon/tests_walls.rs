//! The walls and the ground of a canyon (§12.21.2, §12.21.4 to 12.21.7): part 3
//! of the record, the rule with a plain wall, the bounds, `prepare` and `ready`
//! (§12.21.11, 1b).

use std::sync::Arc;

use super::ground::ground_in;
use super::tests::cells_of;
use super::walls::{WallPoint, Walls, A_SIDE, BANK, TERMS, THIN, TRUNK_AREA};
use super::*;
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::hashing::ASKED;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{WorldGen, CONTINENT_SEED_MIX};

/// The maps' seed of the test canyons. Its first cell, (0, -2), holds a narrow
/// canyon across a range (range weight 0.87 under it) and a wide one on plain
/// land (0.00).
const SEED: u64 = 4000;

/// One test canyon, in maps that have the canyons.
struct Fixture {
    maps: Arc<Maps>,
    plan: Arc<CellPlan>,
    k: usize,
}

impl Fixture {
    fn canyon(&self) -> &Canyon {
        &self.plan.canyons[self.k]
    }

    fn walls(&self) -> Arc<Walls> {
        self.maps.canyon_walls(&self.plan, self.k)
    }

    /// A generator over these maps.
    fn gen(&self) -> WorldGen {
        WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, self.maps.clone())
    }

    /// The ground without the canyons, 1/256 block above the sea.
    fn g(&self, x: i32, z: i32) -> i32 {
        self.maps.ground(x, z)
    }

    /// The ground with them, for the column alone.
    fn ground(&self, x: i32, z: i32) -> i32 {
        self.maps.canyon_ground(self.g(x, z), x, z)
    }

    /// The lifted land without the walls.
    fn plateau(&self, x: i32, z: i32) -> i32 {
        self.g(x, z) + self.canyon().lift_at(x, z)
    }

    /// `n` columns half way up the trunk's walls where the land is lifted by
    /// at least half the lift: from points of the trunk spread along it, out
    /// across it, on either side in turn.
    fn wall_points(&self, n: usize) -> Vec<[i32; 2]> {
        let walls = self.walls();
        let c = self.canyon();
        let trunk: Vec<_> = walls
            .pieces()
            .iter()
            .filter(|p| {
                let q = walls.points_of(p)[0];
                p.trunk && c.lift_at(q.x as i32, q.z as i32) >= c.lift / 2
            })
            .collect();
        let mut out = Vec::new();
        for k in 0..trunk.len() {
            if out.len() == n {
                break;
            }
            let p = trunk[(k * 7919) % trunk.len()];
            let pts = walls.points_of(p);
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
            if len < 1.0 {
                continue;
            }
            let side = if out.len() % 2 == 0 { 1.0 } else { -1.0 };
            let (nx, nz) = (-(b.z - a.z) / len * side, (b.x - a.x) / len * side);
            let m = pts[pts.len() / 2];
            for d in 1..2000 {
                let (x, z) = (
                    (m.x + nx * f64::from(d)).floor() as i32,
                    (m.z + nz * f64::from(d)).floor() as i32,
                );
                let (g, top) = (self.g(x, z), self.plateau(x, z));
                if self.ground(x, z) >= g + (top - g) / 2 {
                    out.push([x, z]);
                    break;
                }
            }
        }
        assert_eq!(out.len(), n, "too few walls in the test canyon");
        out
    }
}

impl Fixture {
    /// `n` points of the trunk where the land is lifted by at least half the
    /// lift, spread along it: on the floor.
    fn floor_points(&self, n: usize) -> Vec<[i32; 2]> {
        let walls = self.walls();
        let c = self.canyon();
        let on: Vec<[i32; 2]> = walls
            .pieces()
            .iter()
            .filter(|p| p.trunk)
            .flat_map(|p| walls.points_of(p).iter())
            .map(|q| [q.x.floor() as i32, q.z.floor() as i32])
            .filter(|&[x, z]| c.lift_at(x, z) >= c.lift / 2)
            .collect();
        assert!(on.len() >= n, "too little floor in the test canyon");
        (0..n).map(|k| on[(k * 7919) % on.len()]).collect()
    }
}

/// The test canyon of `kind`: the narrow one lies across a range, the wide
/// one on plain land.
fn fixture(kind: Kind) -> Fixture {
    let maps = Maps::with_canyons(SEED);
    let (ci, cj) = cells_of(&maps)[0];
    assert_eq!((ci, cj), (0, -2), "the test cell moved");
    let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
    let k = plan
        .canyons
        .iter()
        .position(|c| c.kind == kind)
        .expect("a test canyon of each kind");
    Fixture { maps, plan, k }
}

/// The area a map-level-3 river node drains, in cells of 32 x 32 blocks.
fn area_of(maps: &Maps, (gx, gz): (i64, i64)) -> i64 {
    let r = REGION_NODES as i64;
    let made = maps.made(RegionKey::new(3, gx.div_euclid(r), gz.div_euclid(r)));
    let n = made
        .water
        .get(gx.rem_euclid(r) as i16, gz.rem_euclid(r) as i16)
        .expect("a kept line's node is a river node");
    n.area
}

/// A generator over the same seed's maps without the canyons.
fn plain_gen() -> WorldGen {
    WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::new(SEED))
}

#[test]
fn outside_a_canyon_the_ground_is_unchanged() {
    let plain = plain_gen();
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (gen, c) = (f.gen(), f.canyon());
        let lifted = |x: i32, z: i32| f.plan.canyons.iter().any(|c| c.lift_at(x, z) > 0);
        let (lo, hi) = c.lifted_area();
        let (mut outside, mut lifted_seen) = (0, 0);
        // Along the box's edge and 64 blocks either side of it.
        let mut edge = Vec::new();
        for t in 0..=200 {
            let x = lo[0] + (hi[0] - lo[0]) * t / 200;
            let z = lo[1] + (hi[1] - lo[1]) * t / 200;
            for d in [-64, 0, 64] {
                edge.extend([
                    [x, lo[1] + d],
                    [x, hi[1] + d],
                    [lo[0] + d, z],
                    [hi[0] + d, z],
                ]);
            }
        }
        // And across the front: out from the stretch's middle until the lift
        // ends, and the columns just beyond.
        let mid = c.stretch[c.stretch.len() / 2];
        for (a, b) in [
            (1, 0),
            (2, 1),
            (1, 1),
            (1, 2),
            (0, 1),
            (-1, 2),
            (-1, 1),
            (-2, 1),
            (-1, 0),
            (-2, -1),
            (-1, -1),
            (-1, -2),
            (0, -1),
            (1, -2),
            (1, -1),
            (2, -1),
        ] {
            let len = f64::from(a * a + b * b).sqrt();
            let (dx, dz) = (f64::from(a) / len, f64::from(b) / len);
            let at = |d: f64| ((mid[0] + dx * d) as i32, (mid[1] + dz * d) as i32);
            let mut d = 0.0;
            loop {
                let (x, z) = at(d);
                if !lifted(x, z) {
                    break;
                }
                d += 16.0;
            }
            for e in 0..24 {
                let (x, z) = at(d - 8.0 + f64::from(e));
                edge.push([x, z]);
            }
        }
        for [x, z] in edge {
            if lifted(x, z) {
                lifted_seen += 1;
                continue;
            }
            assert_eq!(
                gen.surface_height(x, z),
                plain.surface_height(x, z),
                "{kind:?}: column {x} {z}, outside the canyon"
            );
            outside += 1;
        }
        // A tile across the front reads its unlifted columns the same.
        let d = {
            let mut d = 0.0;
            while lifted((mid[0] + d) as i32, mid[1] as i32) {
                d += 16.0;
            }
            d
        };
        let (x0, z0) = ((mid[0] + d) as i32 - 32, mid[1] as i32 - 32);
        let (tile, plain_tile) = (
            gen.tiled([x0, z0], [x0 + 63, z0 + 63]),
            plain.tiled([x0, z0], [x0 + 63, z0 + 63]),
        );
        for z in z0..z0 + 64 {
            for x in x0..x0 + 64 {
                if lifted(x, z) {
                    lifted_seen += 1;
                } else {
                    assert_eq!(tile.surface_height(x, z), plain_tile.surface_height(x, z));
                    outside += 1;
                }
            }
        }
        assert!(
            outside > 3000 && lifted_seen > 500,
            "{outside} {lifted_seen}"
        );
    }
}

#[test]
fn a_canyon_never_lowers_the_ground() {
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        let (lo, hi) = c.lifted_area();
        let (mut cut, mut lifted) = (0, 0);
        let mut look = |x: i32, z: i32| {
            let (g, ground) = (f.g(x, z), f.ground(x, z));
            assert!(
                ground >= g,
                "{kind:?}: {x} {z} lowered from {g} to {ground}"
            );
            cut += usize::from(ground < f.plateau(x, z));
            lifted += usize::from(ground > g);
        };
        for z in (lo[1]..=hi[1]).step_by(53) {
            for x in (lo[0]..=hi[0]).step_by(53) {
                look(x, z);
            }
        }
        // Where the walls are, and on the floor.
        for [x, z] in f.wall_points(8) {
            for d in -40..=40 {
                look(x + d, z);
                look(x, z + d);
            }
        }
        assert!(
            cut > 500 && lifted > 5000,
            "{kind:?}: {cut} cut, {lifted} lifted"
        );
    }
}

#[test]
fn lines_from_outside_keep_their_level() {
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        let mut deep = 0;
        for p in walls.pieces() {
            for q in walls.points_of(p) {
                let (x, z) = (q.x.floor() as i32, q.z.floor() as i32);
                let lift = c.lift_at(x, z);
                if lift == 0 {
                    continue;
                }
                assert_eq!(
                    f.ground(x, z),
                    f.g(x, z),
                    "{kind:?}: the line of node {:?} lifted at {x} {z}",
                    p.node
                );
                deep += usize::from(lift >= c.lift / 2);
            }
        }
        assert!(
            deep > 500,
            "{kind:?}: {deep} points deep in the lifted land"
        );
        // The trunk is among them, all along the stretch: the finest line lies
        // within about 300 blocks of the stretch's (§12.21.2).
        let trunk: Vec<WallPoint> = walls
            .pieces()
            .iter()
            .filter(|p| p.trunk)
            .flat_map(|p| walls.points_of(p).iter().copied())
            .collect();
        for s in &c.stretch {
            let near = trunk
                .iter()
                .map(|q| ((q.x - s[0]).powi(2) + (q.z - s[1]).powi(2)).sqrt())
                .fold(f64::MAX, f64::min);
            assert!(
                near <= 400.0,
                "{kind:?}: the trunk {near:.0} from the stretch"
            );
        }
        // Its floor is `F` across: nine tenths of it out on either side, the
        // ground is the land's own.
        let mut floor = 0;
        for p in walls.pieces().iter().filter(|p| p.trunk) {
            let pts = walls.points_of(p);
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
            if len < 1.0 {
                continue;
            }
            let (nx, nz) = (-(b.z - a.z) / len, (b.x - a.x) / len);
            for q in pts {
                for side in [-0.9, 0.9] {
                    let (x, z) = (
                        (q.x + nx * side * c.floor).floor() as i32,
                        (q.z + nz * side * c.floor).floor() as i32,
                    );
                    if c.lift_at(x, z) < c.lift / 2 {
                        continue;
                    }
                    assert_eq!(f.ground(x, z), f.g(x, z), "{kind:?}: {x} {z} off the floor");
                    floor += 1;
                }
            }
        }
        assert!(floor > 200, "{kind:?}: {floor} columns of the floor");
    }
}

#[test]
fn a_rivers_drawn_channel_lies_on_its_floor() {
    // A piece keeps every `THIN`th point of its drawn line, and its floor is
    // the channel's half width and `BANK` out: the river drawn in blocks
    // (§12.20) lies on the floor wherever the chord strays from it by less than
    // the bank. Every drawn point of a kept line in the lifted land, and the
    // columns a half width round it, stand on the land's own ground. And the
    // chord strays little: what `THIN` was chosen by (within a block on these
    // canyons, 1% of the points more than half a block), with some room.
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        let hydro = Hydro::new(f.maps.clone());
        let mut near = Near::default();
        let kept: std::collections::BTreeMap<_, _> = walls
            .pieces()
            .iter()
            .enumerate()
            .map(|(i, p)| ((p.node.0, p.node.1, p.arm), i as u32))
            .collect();
        let (lo, hi) = c.lifted_area();
        let (mut checked, mut deep) = (0usize, 0usize);
        let (mut drawn, mut astray, mut farthest) = (0usize, 0usize, 0.0f64);
        for tz in (lo[1]..=hi[1]).step_by(2048) {
            for tx in (lo[0]..=hi[0]).step_by(2048) {
                let (a, b) = (f64::from(tx), f64::from(tz));
                hydro.near_area_of_level([a, b], [a + 2047.0, b + 2047.0], 3, &mut near);
                for (piece, pts) in near.pieces() {
                    let Some(&i) = kept.get(&(piece.gx, piece.gz, piece.arm)) else {
                        continue;
                    };
                    for q in pts {
                        let d = walls.near(i, q.x, q.z).d;
                        drawn += 1;
                        astray += usize::from(d > 0.5);
                        farthest = farthest.max(d);
                        let hw = f64::from(q.half_width);
                        for (dx, dz) in [(0.0, 0.0), (hw, 0.0), (-hw, 0.0), (0.0, hw), (0.0, -hw)] {
                            let (x, z) = ((q.x + dx).floor() as i32, (q.z + dz).floor() as i32);
                            let lift = c.lift_at(x, z);
                            if lift == 0 {
                                continue;
                            }
                            assert_eq!(
                                f.ground(x, z),
                                f.g(x, z),
                                "{kind:?}: {x} {z} beside its river"
                            );
                            checked += 1;
                            deep += usize::from(lift >= c.lift / 2);
                        }
                    }
                }
            }
        }
        assert!(
            deep > 5_000,
            "{kind:?}: {checked} columns checked, {deep} deep"
        );
        assert!(
            farthest <= 1.5 && astray * 50 <= drawn,
            "{kind:?}: of {drawn} drawn points {astray} lie more than half a block from \
             their piece, the farthest {farthest:.2}"
        );
    }
}

#[test]
fn only_a_side_canyons_line_keeps_its_level() {
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        for p in walls.pieces() {
            let area = area_of(&f.maps, p.node);
            assert!(area >= A_SIDE, "{kind:?}: a line of {area} cells kept");
        }
        // A smaller line across the lifted land is lifted with it.
        let hydro = Hydro::new(f.maps.clone());
        let mut near = Near::default();
        let (lo, hi) = c.lifted_area();
        let (mut small, mut lifted) = (0, 0);
        'tiles: for tz in (lo[1]..=hi[1]).step_by(2048) {
            for tx in (lo[0]..=hi[0]).step_by(2048) {
                let (a, b) = (f64::from(tx), f64::from(tz));
                hydro.near_area_of_level([a, b], [a + 2047.0, b + 2047.0], 3, &mut near);
                for (piece, pts) in near.pieces() {
                    let area = area_of(&f.maps, (piece.gx, piece.gz));
                    if area >= A_SIDE {
                        continue;
                    }
                    for q in pts.iter().step_by(4) {
                        let (x, z) = (q.x.floor() as i32, q.z.floor() as i32);
                        if c.lift_at(x, z) < c.lift / 2 {
                            continue;
                        }
                        small += 1;
                        lifted += usize::from(f.ground(x, z) == f.plateau(x, z));
                    }
                }
                if small > 400 {
                    break 'tiles;
                }
            }
        }
        assert!(small > 100, "{kind:?}: {small} points of smaller lines");
        assert!(
            lifted * 4 > small,
            "{kind:?}: of {small} points of smaller lines {lifted} lifted with the land"
        );
    }
}

#[test]
fn a_plain_wall_rises_s_a_block() {
    // Two straight lines, the second 50 blocks lower; a plain wall of 2.5 a
    // block from each floor of 12. The ground is the formula of §12.21.2,
    // worked out here without winners.
    let steep = 2.5;
    let line = |z: f64, l: i32| -> Vec<WallPoint> {
        (-64..=64)
            .map(|k| WallPoint {
                x: f64::from(k * 6),
                z,
                l: f64::from(l * 256),
                f: 12.0,
            })
            .collect()
    };
    let walls = Walls::of_lines(
        steep,
        vec![line(0.5, 100), line(300.5, 50)],
        2_000.0,
        ([-1_024, -1_024], [1_024, 1_024]),
    );
    // The land at the first line's level, and 60 blocks under both lines:
    // the floor is the land's own ground even where that lies under the line.
    for g in [100 * 256, 40 * 256] {
        let lift = 400 * 256;
        let at =
            |x: i32, z: i32| ground_in(lift, Some(&walls), &mut |x, z| walls.winner(x, z), g, x, z);
        let formula = |z: i32| {
            let term = |line: f64, l: f64| {
                let d = (f64::from(z) - line).abs();
                if d <= 12.0 {
                    g
                } else {
                    g.max((l * 256.0 + steep * 256.0 * (d - 12.0)).floor() as i32)
                }
            };
            (g + lift).min(term(0.5, 100.0)).min(term(300.5, 50.0))
        };
        for x in [-3, 0, 5, 77] {
            for z in -200..=600 {
                assert_eq!(at(x, z), formula(z), "column {x} {z} on land at {g}");
            }
        }
        // What the formula says, in words: the floor is the land's own
        // ground, the wall climbs 2.5 a block, and the plateau caps it.
        assert_eq!(at(0, 12), g);
        assert_eq!(at(0, -200), g + lift);
    }
    let at = |z: i32| {
        ground_in(
            400 * 256,
            Some(&walls),
            &mut |x, z| walls.winner(x, z),
            100 * 256,
            0,
            z,
        )
    };
    assert_eq!(at(14) - at(13), 640);
}

#[test]
fn a_walls_steps_are_the_walls_slope() {
    // Between two neighbouring columns the ground steps no more than the wall
    // (`s` a block), the land's own ground or the lifted land do, but where a
    // column's winners miss a lower term: rare, and at most 8 blocks more.
    let plain = plain_gen();
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (gen, c) = (f.gen(), f.canyon());
        let slope = c.steep.ceil() as i32 + 1;
        let (mut steps, mut over, mut worst, mut steepest) = (0usize, 0usize, 0, 0);
        const N: usize = 256;
        for [x, z] in f.wall_points(4) {
            let (min, max) = ([x - 128, z - 128], [x + 127, z + 127]);
            let (tile, plain_tile) = (gen.tiled(min, max), plain.tiled(min, max));
            // The ground, the land's own and the lifted land, in blocks.
            let (mut h, mut g, mut top) = (vec![0; N * N], vec![0; N * N], vec![0; N * N]);
            for j in 0..N {
                for i in 0..N {
                    let (x, z) = (min[0] + i as i32, min[1] + j as i32);
                    h[j * N + i] = tile.surface_height(x, z);
                    g[j * N + i] = plain_tile.surface_height(x, z);
                    top[j * N + i] = (f.g(x, z) + c.lift_at(x, z)).div_euclid(256);
                }
            }
            for j in 0..N - 1 {
                for i in 0..N - 1 {
                    let a = j * N + i;
                    for b in [a + 1, a + N] {
                        let step = (h[a] - h[b]).abs();
                        let allowed = slope
                            .max((g[a] - g[b]).abs() + 1)
                            .max((top[a] - top[b]).abs() + 1);
                        steps += 1;
                        if step > allowed {
                            over += 1;
                            worst = worst.max(step - allowed);
                        }
                        // On the wall itself: neither the floor nor the plateau.
                        if h[a] > g[a] + 1 && h[a] < top[a] - 1 {
                            steepest = steepest.max(step);
                        }
                    }
                }
            }
        }
        eprintln!("{kind:?}: {over} of {steps} steps steeper than allowed, by at most {worst}");
        assert!(
            worst <= 8,
            "{kind:?}: a step {worst} blocks over the wall's"
        );
        assert!(
            over * 10_000 <= steps,
            "{kind:?}: {over} of {steps} steps too steep"
        );
        assert!(
            steepest >= c.steep.floor() as i32,
            "{kind:?}: the wall steps at most {steepest}, its slope is {:.2}",
            c.steep
        );
    }
}

#[test]
fn a_column_a_tile_and_a_quad_agree_in_a_canyon() {
    // Every square class of the patch is compared with the lone column.
    let mut classes = [0usize; 3];
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let gen = f.gen();
        let mut cut = 0;
        let mut at = f.wall_points(6);
        at.extend(f.floor_points(3));
        for (k, [x, z]) in at.into_iter().enumerate() {
            let size = [16, 64, 128][k % 3];
            let (min, max) = (
                [x - size / 2, z - size / 2],
                [x - size / 2 + size - 1, z - size / 2 + size - 1],
            );
            let (tile, q8, q16) = (
                gen.tiled(min, max),
                gen.lod(8, min, max),
                gen.lod(16, min, max),
            );
            let patch = tile.canyon.as_ref().expect("the tile reads the canyons");
            assert!(patch.canyons() > 0, "the tile reads no canyon");
            for (k, n) in patch.checked().into_iter().enumerate() {
                classes[k] += n;
            }
            for z in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    let lone = gen.surface_height(x, z);
                    assert_eq!(tile.surface_height(x, z), lone, "{kind:?}: tile at {x} {z}");
                    assert_eq!(
                        q8.surface_height(x, z),
                        lone,
                        "{kind:?}: quad of 8 at {x} {z}"
                    );
                    assert_eq!(
                        q16.surface_height(x, z),
                        lone,
                        "{kind:?}: quad of 16 at {x} {z}"
                    );
                    cut += usize::from(f.ground(x, z) < f.plateau(x, z));
                }
            }
        }
        assert!(cut > 1000, "{kind:?}: {cut} columns cut");
    }
    assert!(
        classes.iter().all(|n| *n > 20),
        "squares by class: {classes:?}"
    );
}

#[test]
fn the_bound_holds_over_a_canyon() {
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        // Before its part 1 is made the bound is not known: the maps' own
        // could be under the lifted land.
        let [x, z] = f.wall_points(1)[0];
        let (min, max) = ([x - 32, z - 32], [x + 31, z + 31]);
        let fresh = Maps::with_canyons(SEED);
        fresh.ground_bound(min, max);
        assert_eq!(fresh.surface_bound_known(min, max), None, "{kind:?}");
        let bound = fresh.surface_bound(min, max);
        assert_eq!(fresh.surface_bound_known(min, max), Some(bound), "{kind:?}");
        let without = Maps::new(SEED);
        without.ground_bound(min, max);
        assert!(without.surface_bound_known(min, max).is_some());
        // Every column of areas over the walls and the floor, and samples of
        // wider ones, lies inside the bound; and the lift was needed.
        let (mut needed, mut areas) = (0, 0);
        let mut check = |min: [i32; 2], max: [i32; 2], step: usize| {
            let (lo, hi) = f.maps.surface_bound(min, max);
            let own = f.maps.ground_bound(min, max).1;
            for z in (min[1]..=max[1]).step_by(step) {
                for x in (min[0]..=max[0]).step_by(step) {
                    let ground = f.ground(x, z);
                    assert!(
                        lo <= ground && ground <= hi,
                        "{kind:?}: {ground} at {x} {z} outside {lo}..{hi} of {min:?} {max:?}"
                    );
                    needed += usize::from(ground > own);
                }
            }
            areas += 1;
        };
        for (k, [x, z]) in f.wall_points(8).into_iter().enumerate() {
            let size = [16, 64, 256, 1024][k % 4];
            let step = (size / 64).max(1) as usize;
            check(
                [x - size / 2, z - size / 2],
                [x + size / 2 - 1, z + size / 2 - 1],
                step,
            );
        }
        let (lo, hi) = c.lifted_area();
        check(lo, hi, 61);
        assert!(
            needed > 100 && areas == 9,
            "{kind:?}: the lift needed {needed} times"
        );
        // The most `P` lifts an area is never less than a column of it gets,
        // across the front too.
        let mid = c.stretch[c.stretch.len() / 2];
        for k in 0..200 {
            let size = 1 + (k * 37) % 300;
            let a = [
                mid[0] as i32 + (k * 97) % 9000 - 4500,
                mid[1] as i32 + (k * 61) % 9000 - 4500,
            ];
            let b = [a[0] + size, a[1] + size];
            let most = c.max_lift_in(a, b);
            for z in (a[1]..=b[1]).step_by(7) {
                for x in (a[0]..=b[0]).step_by(7) {
                    assert!(c.lift_at(x, z) <= most, "{kind:?}: {x} {z} in {a:?} {b:?}");
                }
            }
        }
    }
}

#[test]
fn a_job_over_a_canyon_waits_for_its_record() {
    let f = fixture(Kind::Narrow);
    let [x, z] = f.wall_points(1)[0];
    let (min, max) = ([x - 64, z - 64], [x + 79, z + 79]);
    let corners = |maps: &Maps| {
        for [cx, cz] in [min, max, [min[0], max[1]], [max[0], min[1]]] {
            maps.ground(cx, cz);
        }
    };
    // With the job's regions made the maps without canyons are ready; these
    // are not until the canyon's parts are made.
    let plain = Maps::new(SEED);
    corners(&plain);
    assert!(plain.ready(min, max, 8));
    let maps = Maps::with_canyons(SEED);
    corners(&maps);
    assert!(!maps.ready(min, max, 8), "ready before the canyon's record");
    let before = maps.made_by_others();
    maps.prepare(min, max, 8);
    assert!(maps.ready(min, max, 8));
    assert_eq!(
        maps.made_by_others(),
        before,
        "prepare counted its own work"
    );
    // The job then reads it without making anything.
    let gen = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps.clone());
    let tile = gen.tiled(min, max);
    for z in min[1]..=max[1] {
        for x in min[0]..=max[0] {
            tile.surface_height(x, z);
        }
    }
    maps.surface_bound(min, max);
    assert_eq!(
        maps.made_by_others(),
        before,
        "a read after prepare made a part"
    );
    // A far quad wider than a tile reads the lift alone: part 1 is enough.
    let far = Maps::with_canyons(SEED);
    let (fmin, fmax) = ([x - 2048, z - 2048], [x + 2047, z + 2047]);
    far.prepare(fmin, fmax, 64);
    assert!(far.ready(fmin, fmax, 64));
    let (ci, cj) = f.plan.cell;
    assert!(
        far.store().peek_walls(ci, cj, f.k).is_none(),
        "a far quad made the walls"
    );
    // Not prepared, a lone column makes the parts, and they are counted.
    let cold = Maps::with_canyons(SEED);
    let before = cold.made_by_others();
    WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, cold.clone()).surface_height(x, z);
    assert!(cold.made_by_others() > before);
    assert!(cold.store().peek_walls(ci, cj, f.k).is_some());
}

#[test]
fn a_canyons_walls_are_the_same_from_every_question() {
    // Asked directly; by a lone column on the thread that ticks; by a job's
    // `prepare`: the regions are made in three orders.
    let f = fixture(Kind::Narrow);
    let direct = f.walls();
    let [x, z] = f.wall_points(1)[0];
    let (ci, cj) = f.plan.cell;
    let lone = Maps::with_canyons(SEED);
    WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, lone.clone()).surface_height(x, z);
    let by_lone = lone
        .store()
        .peek_walls(ci, cj, f.k)
        .expect("made by the column");
    assert_eq!(*by_lone, *direct);
    let job = Maps::with_canyons(SEED);
    job.prepare([x - 40, z - 40], [x + 40, z + 40], 8);
    let by_job = job
        .store()
        .peek_walls(ci, cj, f.k)
        .expect("made by prepare");
    assert_eq!(*by_job, *direct);
    assert!(direct.pieces().len() > 100);
}

#[test]
fn no_piece_beyond_its_reach_could_cut() {
    // A piece's reach is from the maps' bound: beyond it its wall stands
    // above the lifted land; within it the piece is listed for the column.
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        let (lo, hi) = c.lifted_area();
        let (mut beyond, mut within) = (0usize, 0usize);
        for z in (lo[1]..=hi[1]).step_by(197) {
            for x in (lo[0]..=hi[0]).step_by(197) {
                let lift = c.lift_at(x, z);
                if lift == 0 {
                    continue;
                }
                let g = f.g(x, z);
                let listed = walls.listed(x, z);
                for (i, p) in walls.pieces().iter().enumerate() {
                    let n = walls.near(i as u32, f64::from(x), f64::from(z));
                    if n.d >= p.reach {
                        assert!(
                            walls.term(i as u32, g, x, z) >= g + lift,
                            "{kind:?}: piece {i} cuts {x} {z} from beyond its reach"
                        );
                        beyond += 1;
                    } else {
                        assert!(
                            listed.contains(&(i as u32)),
                            "{kind:?}: {i} not listed at {x} {z}"
                        );
                        within += 1;
                    }
                }
            }
        }
        assert!(
            beyond > 100_000 && within > 50,
            "{kind:?}: {beyond} {within}"
        );
    }
}

#[test]
fn a_column_reads_at_most_five_winners() {
    let mut reads = [0usize; 8];
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let gen = f.gen();
        for [x, z] in f.wall_points(4) {
            let (min, max) = ([x - 32, z - 32], [x + 31, z + 31]);
            let tile = gen.tiled(min, max);
            for z in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    for g in [&tile, &gen] {
                        TERMS.with(|c| c.set(0));
                        g.surface_height(x, z);
                        let n = TERMS.with(|c| c.get()) as usize;
                        assert!(n <= 5, "{kind:?}: {n} terms at {x} {z}");
                        reads[n] += 1;
                    }
                }
            }
        }
    }
    eprintln!("columns by the terms they read: {reads:?}");
    assert!(reads[2..].iter().sum::<usize>() > 100, "{reads:?}");
}

#[test]
fn a_canyon_asks_no_noise() {
    // A tile over a canyon's wall asks the noise as often as the same tile
    // with the canyons off.
    let f = fixture(Kind::Narrow);
    let [x, z] = f.wall_points(1)[0];
    let (min, max) = ([x - 32, z - 32], [x + 31, z + 31]);
    let count = |maps: Arc<Maps>| {
        maps.prepare(min, max, 8);
        let gen = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps);
        ASKED.with(|c| c.set(0));
        let tile = gen.tiled(min, max);
        let mut sum = 0i64;
        for z in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                sum += i64::from(tile.surface_height(x, z));
            }
        }
        (ASKED.with(|c| c.get()), sum)
    };
    let (with, lifted) = count(f.maps.clone());
    let (without, plain) = count(Maps::new(SEED));
    assert_eq!(with, without, "the canyon asked the noise");
    assert!(lifted > plain, "the tile is not over the canyon");
    // The count counts.
    ASKED.with(|c| c.set(0));
    crate::noise::hash(1, 2, 3, 4);
    assert_eq!(ASKED.with(|c| c.get()), 1);
}

#[test]
fn a_square_reads_its_middle_where_its_corners_differ() {
    // Two lines win the corners of the square from (0, 0) to (8, 8); a third,
    // a short one at its middle, wins only there, and its floor is the land's
    // own ground. Without the middle's winner the column would stand on the
    // other two's walls.
    let steep = 10.0;
    let point = |x: f64, z: f64, l: f64, f: f64| WallPoint { x, z, l, f };
    let walls = Walls::of_lines(
        steep,
        vec![
            vec![
                point(-64.0, -20.0, 0.0, 19.5),
                point(64.0, -20.0, 0.0, 19.5),
            ],
            vec![point(-64.0, 28.0, 0.0, 19.5), point(64.0, 28.0, 0.0, 19.5)],
            vec![point(4.0, 4.0, 0.0, 0.5), point(4.25, 4.0, 0.0, 0.5)],
        ],
        1_000.0,
        ([-256, -256], [256, 256]),
    );
    let corners = [(0, 0), (8, 0), (0, 8), (8, 8)].map(|(x, z)| walls.winner(x, z));
    assert_eq!(corners, [Some(0), Some(0), Some(1), Some(1)]);
    assert_eq!(walls.winner(4, 4), Some(2));
    let (g, lift) = (0, 300 * 256);
    let at = |x, z| ground_in(lift, Some(&walls), &mut |x, z| walls.winner(x, z), g, x, z);
    assert_eq!(at(4, 4), g, "the middle's floor");
    assert!(at(4, 1) > g, "beside it, the walls");
}

#[test]
fn a_tie_goes_to_the_lower_index() {
    // Two lines from one point S = (-20.5, -20.5): the second runs towards the
    // middle of the 64-block cell of the lattice point P = (-16, -24) and is
    // listed first there, the first runs away from it. Both are nearest P at
    // S, so their keys at P tie, and the bound by the box equals the key: the
    // search must still look at the later-listed line and give P to it, the
    // lower index, whatever order the list is in.
    let point = |x: f64, z: f64| WallPoint {
        x,
        z,
        l: 0.0,
        f: 2.0,
    };
    let walls = Walls::of_lines(
        3.0,
        vec![
            vec![point(-20.5, -20.5), point(-20.5, -0.5)],
            vec![point(-20.5, -20.5), point(-40.5, -20.5)],
        ],
        1_000.0,
        ([-256, -256], [256, 256]),
    );
    assert_eq!(walls.listed(-16, -24)[..2], [1, 0], "the list's order");
    assert_eq!(walls.winner(-16, -24), Some(0));
}

#[test]
fn a_squares_class_holds_for_every_column() {
    // Winding lines of every steepness and floor, and every square near them
    // whose four corners have one winner: where its class says floor, every
    // column of the square is on that winner's floor; where it says lifted
    // land under `low`, no column is, and no column's wall stands under `low`.
    use super::ground::{class, square_class, WIN};
    let mut seen = [0usize; 3];
    for seed in 0..48u64 {
        let r = |k: u64| {
            (crate::worldgen::map::hashing::hash(seed + 900, k as i64, 0) % 10_000) as f64
                / 10_000.0
        };
        // Every other line turns sharply too: inside a turn sharper than a
        // right angle a floor's edge is not convex, and four corners on the
        // floor do not make the square's middle so.
        let push = [0.9, 2.5][seed as usize % 2];
        let (steep, f) = (1.0 + 4.0 * r(1), 2.0 + 40.0 * r(2));
        let (mut x, mut z) = (0.0f64, 0.0f64);
        let (mut dx, mut dz) = (2.0 * r(3) - 1.0, 2.0 * r(4) - 1.0);
        let mut pts = Vec::new();
        for k in 0..14 {
            pts.push(WallPoint {
                x,
                z,
                l: 256.0 * 40.0 * r(10 + k),
                f: f * (0.5 + r(40 + k)),
            });
            // Each step turns by a random push across: a winding line.
            let (ax, az) = (
                dx + push * (2.0 * r(70 + k) - 1.0),
                dz + push * (2.0 * r(90 + k) - 1.0),
            );
            let n = (ax * ax + az * az).sqrt().max(1e-9);
            (dx, dz) = (ax / n, az / n);
            let step = 6.0 + 30.0 * r(110 + k);
            (x, z) = (x + step * dx, z + step * dz);
        }
        if seed >= 32 {
            // A hairpin: two arms of 100 blocks, 20 to 60 apart at their ends,
            // its tip anywhere on the lattice. Where the floors of its arms
            // part, inside it, is the narrowest notch a floor's edge has.
            let (ox, oz, open) = (8.0 * r(5), 8.0 * r(6), 20.0 + 40.0 * r(7));
            pts = [(-100.0, 0.0), (0.0, 0.0), (-100.0, open)]
                .map(|(x, z)| WallPoint {
                    x: ox + x,
                    z: oz + z,
                    l: 0.0,
                    f,
                })
                .to_vec();
        }
        let walls = Walls::of_lines(steep, vec![pts], 1_000.0, ([-512, -512], [512, 512]));
        for j in -40..40 {
            for i in -40..40 {
                let (x0, z0) = (i * WIN, j * WIN);
                let c = [(0, 0), (WIN, 0), (0, WIN), (WIN, WIN)]
                    .map(|(dx, dz)| walls.winner_near(x0 + dx, z0 + dz));
                let Some((w, _)) = c[0] else { continue };
                if c.iter().any(|n| n.map(|(v, _)| v) != Some(w)) {
                    continue;
                }
                let d = c.map(|n| n.expect("a winner").1.d);
                let (k, low) = square_class(&walls, w, d);
                seen[k as usize] += 1;
                for z in z0..z0 + WIN {
                    for x in x0..x0 + WIN {
                        let n = walls.near(w, f64::from(x), f64::from(z));
                        match k {
                            class::FLOOR => assert!(n.d <= n.f, "{seed}: {x} {z} off the floor"),
                            class::LIFTED => {
                                assert!(n.d > n.f, "{seed}: {x} {z} on the floor");
                                assert!(
                                    walls.key(&n) >= f64::from(low),
                                    "{seed}: {x} {z} under {low}"
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 200), "squares by class: {seen:?}");
}

#[test]
fn the_record_is_the_rule_over_every_line() {
    // The rule of §12.21.2 worked out over every line of at least `A_SIDE`
    // within a kilometre of the lifted land: no record, no reach, no lists, no
    // winners. The record's ground is the same, but for the winners' rare
    // steps (`a_walls_steps_are_the_walls_slope`).
    struct Line {
        bbox: [f64; 4],
        pts: Vec<WallPoint>,
    }
    // The term of a line at a column, its nearest point found segment by
    // segment.
    let term = |line: &Line, steep: f64, g: i32, x: f64, z: f64| -> i32 {
        let (mut best, mut l, mut f) = (f64::MAX, 0.0, 0.0);
        for w in line.pts.windows(2) {
            let (dx, dz) = (w[1].x - w[0].x, w[1].z - w[0].z);
            let len2 = dx * dx + dz * dz;
            let t = if len2 > 0.0 {
                (((x - w[0].x) * dx + (z - w[0].z) * dz) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = ((w[0].x + dx * t - x).powi(2) + (w[0].z + dz * t - z).powi(2)).sqrt();
            if d < best {
                best = d;
                l = w[0].l + (w[1].l - w[0].l) * t;
                f = w[0].f + (w[1].f - w[0].f) * t;
            }
        }
        if best <= f {
            g
        } else {
            g.max((l + steep * 256.0 * (best - f)).floor() as i32)
        }
    };
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        let hydro = Hydro::new(f.maps.clone());
        let mut near = Near::default();
        let (lo, hi) = c.lifted_area();
        let pad = 1024;
        let mut seen = std::collections::BTreeSet::new();
        let mut lines = Vec::new();
        for tz in (lo[1] - pad..=hi[1] + pad).step_by(2048) {
            for tx in (lo[0] - pad..=hi[0] + pad).step_by(2048) {
                let (a, b) = (f64::from(tx), f64::from(tz));
                hydro.near_area_of_level([a, b], [a + 2047.0, b + 2047.0], 3, &mut near);
                for (piece, pts) in near.pieces() {
                    if !seen.insert((piece.gx, piece.gz, piece.arm)) {
                        continue;
                    }
                    let area = area_of(&f.maps, (piece.gx, piece.gz));
                    if area < A_SIDE {
                        continue;
                    }
                    let point = |p: &crate::worldgen::hydro::PiecePoint| {
                        let fl = f64::from(p.half_width) + BANK;
                        WallPoint {
                            x: p.x,
                            z: p.z,
                            l: f64::from(p.bed),
                            f: if area >= TRUNK_AREA {
                                fl.max(c.floor)
                            } else {
                                fl
                            },
                        }
                    };
                    let mut thin: Vec<WallPoint> = pts.iter().step_by(THIN).map(point).collect();
                    if (pts.len() - 1) % THIN != 0 {
                        thin.push(point(&pts[pts.len() - 1]));
                    }
                    let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                    for p in &thin {
                        bbox = [
                            bbox[0].min(p.x),
                            bbox[1].min(p.z),
                            bbox[2].max(p.x),
                            bbox[3].max(p.z),
                        ];
                    }
                    lines.push(Line { bbox, pts: thin });
                }
            }
        }
        // The lines by cells of 512 blocks, each with every line within 1,200
        // blocks: farther than any wall reaches (`walls.rs`'s reach is the
        // farthest, under 600 on the test canyons).
        let reach = f
            .walls()
            .pieces()
            .iter()
            .map(|p| p.reach)
            .fold(0.0, f64::max);
        assert!(reach < 1_200.0, "{kind:?}: a reach of {reach}");
        let cell = |v: i32| v.div_euclid(512);
        let mut by_cell: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
        for (k, line) in lines.iter().enumerate() {
            let r = |v: f64| cell(v as i32);
            for j in r(line.bbox[1] - 1_200.0)..=r(line.bbox[3] + 1_200.0) {
                for i in r(line.bbox[0] - 1_200.0)..=r(line.bbox[2] + 1_200.0) {
                    by_cell.entry((i, j)).or_default().push(k);
                }
            }
        }
        let mut columns: Vec<[i32; 2]> = Vec::new();
        for z in (lo[1]..=hi[1]).step_by(53) {
            for x in (lo[0]..=hi[0]).step_by(53) {
                columns.push([x, z]);
            }
        }
        for [x, z] in f.wall_points(4) {
            for dz in -32..32 {
                for dx in -32..32 {
                    columns.push([x + dx, z + dz]);
                }
            }
        }
        let (mut same, mut higher, mut worst) = (0usize, 0usize, 0);
        for [x, z] in columns {
            let lift = c.lift_at(x, z);
            if lift == 0 {
                continue;
            }
            let g = f.g(x, z);
            let mut rule = g + lift;
            for &k in by_cell.get(&(cell(x), cell(z))).into_iter().flatten() {
                rule = rule.min(term(&lines[k], c.steep, g, f64::from(x), f64::from(z)));
            }
            let ground = f.ground(x, z);
            assert!(
                ground >= rule - 1,
                "{kind:?}: {x} {z} at {ground}, the rule says {rule}"
            );
            if ground <= rule + 1 {
                same += 1;
            } else {
                higher += 1;
                worst = worst.max(ground - rule);
            }
        }
        eprintln!("{kind:?}: {same} columns as the rule says, {higher} higher, by at most {worst}");
        assert!(same > 50_000, "{kind:?}: {same}");
        assert!(
            higher * 1_000 <= same,
            "{kind:?}: {higher} columns above the rule"
        );
        assert!(worst <= 8 * 256, "{kind:?}: {worst} above the rule");
    }
}
