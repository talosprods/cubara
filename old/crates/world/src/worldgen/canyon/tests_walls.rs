//! The walls and the ground of a canyon (§12.21.2, §12.21.4 to 12.21.7): part 3
//! of the record, the rule (with a plain wall where a test says so, and the
//! climb through the rock otherwise), the bounds, `prepare` and `ready`
//! (§12.21.11, 1b and 2).

use std::sync::Arc;

use super::floor::{FloorKind, Floors};
use super::ground::{ground_in, lowest};
use super::tests::cells_of;
use super::walls::{
    self, Climb, WallPoint, Walls, A_SIDE, BANK, GRASS_LEDGE, TERMS, THIN, TRUNK_AREA,
};
use super::*;
use crate::worldgen::hydro::{Hydro, Near};
use crate::worldgen::map::hashing::{hash, ASKED};
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::rock::Stack;
use crate::worldgen::places;
use crate::worldgen::rocks::Rocks;
use crate::worldgen::{Cover, WorldGen, CONTINENT_SEED_MIX};

/// The maps' seed of the test canyons. Its first cell, (0, -2), holds a narrow
/// canyon across a range (range weight 0.87 under it) and a wide one on plain
/// land (0.00).
pub(super) const SEED: u64 = 4000;

/// One test canyon, in maps that have the canyons.
pub(crate) struct Fixture {
    pub(crate) maps: Arc<Maps>,
    pub(super) plan: Arc<CellPlan>,
    k: usize,
}

impl Fixture {
    pub(crate) fn canyon(&self) -> &Canyon {
        &self.plan.canyons[self.k]
    }

    pub(super) fn walls(&self) -> Arc<Walls> {
        self.maps.canyon_walls(&self.plan, self.k)
    }

    /// A generator over these maps.
    pub(crate) fn gen(&self) -> WorldGen {
        WorldGen::with_maps(self.maps.seed() ^ CONTINENT_SEED_MIX, self.maps.clone())
    }

    /// The ground without the canyons, 1/256 block above the sea.
    pub(super) fn g(&self, x: i32, z: i32) -> i32 {
        self.maps.ground(x, z)
    }

    /// The ground with them, for the column alone.
    pub(super) fn ground(&self, x: i32, z: i32) -> i32 {
        self.maps.canyon_ground(self.g(x, z), x, z)
    }

    /// The lifted land without the walls.
    pub(super) fn plateau(&self, x: i32, z: i32) -> i32 {
        self.g(x, z) + self.canyon().lift_at(x, z)
    }

    /// `n` columns half way up the trunk's walls where the land is lifted by
    /// at least half the lift: from points of the trunk spread along it, out
    /// across it, on either side in turn.
    pub(crate) fn wall_points(&self, n: usize) -> Vec<[i32; 2]> {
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
    pub(crate) fn floor_points(&self, n: usize) -> Vec<[i32; 2]> {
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

/// The seed and the maps of a world whose canyons all have this floor, and the first column
/// of every cell of 64 blocks that the test canyon of `kind` has it in: each far from the
/// one before.
pub(crate) fn floor_of_a_canyon(kind: Kind, floor: FloorKind) -> (u64, Arc<Maps>, Vec<[i32; 2]>) {
    let canyon = fixture_in(Maps::with_canyon_floors(SEED, Floors::All(floor)), kind);
    let walls = canyon.walls();
    let cells: Vec<[i32; 2]> = walls.floor().expect("a floor").cells().collect();
    let apart = (0..cells.len()).map(|k| cells[k * 7919 % cells.len()]);
    (SEED ^ CONTINENT_SEED_MIX, canyon.maps, apart.collect())
}

/// The test canyon of `kind`: the narrow one lies across a range, the wide
/// one on plain land.
pub(crate) fn fixture(kind: Kind) -> Fixture {
    fixture_in(Maps::with_canyons(SEED), kind)
}

/// The same with the rock in layers.
pub(crate) fn fixture_with_layers(kind: Kind) -> Fixture {
    fixture_in(Maps::with_layers(SEED), kind)
}

/// Canyon `k` of cell `(ci, cj)` of `maps`.
pub(super) fn canyon_in(maps: Arc<Maps>, (ci, cj): (i64, i64), k: usize) -> Fixture {
    let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
    assert!(k < plan.canyons.len(), "cell {ci} {cj} has no canyon {k}");
    Fixture { maps, plan, k }
}

/// The test canyon of `kind` in `maps`: the nearest one to the test cell. In that cell
/// itself lie both kinds on the land without mountains; on the game's the rivers run
/// elsewhere since #357, and its narrow one lies in a cell beside it.
pub(crate) fn fixture_in(maps: Arc<Maps>, kind: Kind) -> Fixture {
    let (ci, cj) = cells_of(&maps)[0];
    assert_eq!((ci, cj), (0, -2), "the test cell moved");
    for (i, j) in places::rings(1, 2) {
        let cell = (ci + i64::from(i), cj + i64::from(j));
        let plan = maps.canyon_cell(cell.0, cell.1).expect("maps with canyons");
        if let Some(k) = plan.canyons.iter().position(|c| c.kind == kind) {
            return Fixture { maps, plan, k };
        }
    }
    panic!("no test canyon of each kind");
}

/// **A canyon is the same on every system**: 1,000 places in it and round it, in
/// two worlds, the height of the ground there and the rock at three depths. The
/// other tests hold each system to its own rules; this one holds them to each
/// other. It moves with any change to a canyon's shape or its rock, and such a
/// change is a new `WORLDGEN_VERSION`.
#[test]
fn a_canyon_is_pinned_at_1000_places() {
    let mut got = Vec::new();
    for seed in PINNED.map(|(seed, _)| seed) {
        let maps = Maps::with_canyons(seed);
        let (ci, cj) = cells_of(&maps)[0];
        let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
        // (The canyon alone: the caves have pins of their own.)
        let gen = WorldGen::with_maps(seed ^ CONTINENT_SEED_MIX, maps.clone()).without_caves();
        let walls = maps.canyon_walls(&plan, 0);
        let (min, max) = plan.canyons[0].lifted_area();
        let (mut h, mut lifted, mut cut) = (0, 0, 0);
        // Round points of its rivers, up to 300 blocks off, so on its floors,
        // on its walls and out on the land; a tenth anywhere in its bounds.
        let pieces = walls.pieces();
        for i in 0..1000 {
            let r = |salt: u64, n: i64| (hash(salt, i, seed as i64) >> 20) as i64 % n;
            let at = if i % 10 == 0 {
                [0, 1].map(|a| min[a] + r(1 + a as u64, i64::from(max[a] - min[a])) as i32)
            } else {
                let points = walls.points_of(&pieces[r(3, pieces.len() as i64) as usize]);
                let p = points[r(4, points.len() as i64) as usize];
                [
                    p.x.floor() as i32 + r(5, 601) as i32 - 300,
                    p.z.floor() as i32 + r(6, 601) as i32 - 300,
                ]
            };
            let [x, z] = at;
            let top = gen.surface_height(x, z);
            let plateau = maps.ground(x, z) + plan.canyons[0].lift_at(x, z);
            lifted += u32::from(plan.canyons[0].lift_at(x, z) != 0);
            cut += u32::from(maps.canyon_ground(maps.ground(x, z), x, z) < plateau);
            h = hash(h, i64::from(top), i);
            for deep in [1, 20, 90] {
                let rock = gen.rock_colour(x, top - deep, z);
                h = hash(h, rock.map_or(-1, |k| k as i64), deep.into());
            }
        }
        eprintln!("{seed}: {h:#x}, {lifted} places lifted, {cut} cut");
        assert!(
            lifted > 500 && cut > 200,
            "{seed}: {lifted} lifted, {cut} cut"
        );
        got.push((seed, h));
    }
    assert_eq!(got, PINNED, "a canyon moved");
}

const PINNED: [(u64, u64); 2] = [(4000, 0x5bbf5550624de0df), (1000, 0x1c2c6c80e4e8f422)];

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
        let (mut lifted_beside, mut lower_beside) = (0usize, 0usize);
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
                            // Its own floor: the land lifted by its `u` there.
                            let u = walls.near(i, f64::from(x), f64::from(z)).u;
                            let own = f.g(x, z) + u.floor() as i32;
                            let ground = f.ground(x, z);
                            if walls.pieces()[i as usize].umax > 0.0 {
                                // Beside a lifted line another line's floor may
                                // lie lower where the two meet, between the
                                // points bound 4 holds at.
                                assert!(ground <= own, "{kind:?}: {x} {z} over its river");
                                lifted_beside += 1;
                                lower_beside += usize::from(ground < own);
                                continue;
                            }
                            assert_eq!(ground, own, "{kind:?}: {x} {z} beside its river");
                            checked += 1;
                            deep += usize::from(lift >= c.lift / 2);
                        }
                    }
                }
            }
        }
        eprintln!(
            "{kind:?}: {lifted_beside} columns beside a lifted line, {lower_beside} of them lower"
        );
        assert!(
            deep > 5_000,
            "{kind:?}: {checked} columns checked, {deep} deep"
        );
        assert!(
            lower_beside * 50 <= lifted_beside,
            "{kind:?}: {lower_beside} of {lifted_beside} columns beside a lifted line lower"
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
                u: 0.0,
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
        let at = |x: i32, z: i32| {
            ground_in(lift, Some(&walls), &mut |x, z| walls.winner(x, z), g, x, z).ground
        };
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
        .ground
    };
    assert_eq!(at(14) - at(13), 640);
}

#[test]
fn a_walls_steps_are_the_walls_slope() {
    // Between two neighbouring columns the ground steps no more than the wall
    // does there (`s * H` a block, `H` the hardness of the layer the lower of
    // the two stands in, and what the tilt moves between them), the land's own
    // ground or the lifted land do, but where a column's winners miss a lower
    // term: rare, and at most 8 blocks more.
    let plain = plain_gen();
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (gen, c, walls) = (f.gen(), f.canyon(), f.walls());
        let stack = walls.climb().stack();
        let cost = (c.steep * 256.0).ceil() as i64;
        // What the wall climbs in a block from a column at `h` blocks (the
        // world's, so `SEA_LEVEL` over the stack's) of tilt `t`, in blocks,
        // rounded up, from anywhere in its block.
        let wall_step = |h: i32, t: i64| {
            [0, 128, 255]
                .map(|d| {
                    let from = i64::from(h - crate::worldgen::SEA_LEVEL) * 256 + d;
                    stack.up_cliff(t, from, cost) - from
                })
                .into_iter()
                .max()
                .map_or(0, |r| ((r + 255) >> 8) as i32 + 1)
        };
        let (mut steps, mut over, mut worst, mut steepest) = (0usize, 0usize, 0, 0);
        const N: usize = 256;
        for [x, z] in f.wall_points(4) {
            let (min, max) = ([x - 128, z - 128], [x + 127, z + 127]);
            let (tile, plain_tile) = (gen.tiled(min, max), plain.tiled(min, max));
            // The ground, the land's own and the lifted land, in blocks, and
            // the rock's tilt.
            let (mut h, mut g, mut top) = (vec![0; N * N], vec![0; N * N], vec![0; N * N]);
            let mut tilt = vec![0i64; N * N];
            for j in 0..N {
                for i in 0..N {
                    let (x, z) = (min[0] + i as i32, min[1] + j as i32);
                    h[j * N + i] = tile.surface_height(x, z);
                    g[j * N + i] = plain_tile.surface_height(x, z);
                    top[j * N + i] = (f.g(x, z) + c.lift_at(x, z)).div_euclid(256);
                    tilt[j * N + i] = walls.tilt(x, z);
                }
            }
            for j in 0..N - 1 {
                for i in 0..N - 1 {
                    let a = j * N + i;
                    for b in [a + 1, a + N] {
                        let step = (h[a] - h[b]).abs();
                        let low = if h[a] <= h[b] { a } else { b };
                        let moved = ((tilt[a] - tilt[b]).abs() + 255) >> 8;
                        let allowed = (wall_step(h[low], tilt[low]) + moved as i32)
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
                    // The ground and what covers it (§12.21.2).
                    let lone = gen.surface_cover(x, z);
                    assert_eq!(tile.surface_cover(x, z), lone, "{kind:?}: tile at {x} {z}");
                    assert_eq!(
                        q8.surface_cover(x, z),
                        lone,
                        "{kind:?}: quad of 8 at {x} {z}"
                    );
                    assert_eq!(
                        q16.surface_cover(x, z),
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
    // A far quad of map level 2 reads the lift alone: part 1 is enough.
    let far = Maps::with_canyons(SEED);
    let (fmin, fmax) = ([x - 2048, z - 2048], [x + 2047, z + 2047]);
    far.prepare(fmin, fmax, 512);
    assert!(far.ready(fmin, fmax, 512));
    let (ci, cj) = f.plan.cell;
    assert!(
        far.store().peek_walls(ci, cj, f.k).is_none(),
        "a quad of 512 made the walls"
    );
    // One of map level 3 reads the walls: it waits for them, and here for
    // nothing else. Over the tile's area its regions are made, as the plain
    // maps' above, and part 1 is made; only the walls are not.
    corners(&far);
    assert!(plain.ready(min, max, 256));
    assert!(far.store().peek_cell(ci, cj).is_some());
    assert!(
        !far.ready(min, max, 256),
        "a quad of 256 ready without the walls"
    );
    far.prepare(min, max, 256);
    assert!(far.ready(min, max, 256));
    assert!(far.store().peek_walls(ci, cj, f.k).is_some());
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
                // The column's own tilt, and the stack shifted far either way:
                // a reach holds at any tilt.
                let t = walls.tilt(x, z);
                for (i, p) in walls.pieces().iter().enumerate() {
                    let n = walls.near(i as u32, f64::from(x), f64::from(z));
                    if n.d >= p.reach {
                        for t in [t, t - 97 * 256, t + 211 * 256] {
                            assert!(
                                walls.term(i as u32, g, x, z, t) >= g + lift,
                                "{kind:?}: piece {i} cuts {x} {z} from beyond its reach"
                            );
                        }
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
        // (Not what decides the sinkholes near it, once a world.)
        let gen = f.gen().without_caves();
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
        // The rivers' lines (§12.20) read regions round the tile that `prepare`
        // does not make, and the fixture's maps have made them already: made
        // here first, once, as a world makes a region once, so that what is
        // counted is the tile's own asking.
        let warm = gen.tiled(min, max);
        for z in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                warm.surface_height(x, z);
            }
        }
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
    let point = |x: f64, z: f64, l: f64, f: f64| WallPoint { x, z, l, f, u: 0.0 };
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
    let at = |x, z| ground_in(lift, Some(&walls), &mut |x, z| walls.winner(x, z), g, x, z).ground;
    assert_eq!(at(4, 4), g, "the middle's floor");
    assert!(at(4, 1) > g, "beside it, the walls");
}

#[test]
fn a_wall_never_leans_back_above_a_ledge() {
    // The owner, 2026-12-22 (§12.21.2): above its ledges a wall at `s` 1.5 to
    // 2 leaned back until it read as a mountain standing on a plateau. A wall
    // of either kind, at its gentlest `s`, rises at least a block for every
    // block it runs anywhere in the stack but on a ledge: the plain climb's
    // least rise, which the cliff climb never stands under.
    for seed in (0..16u64).chain([SEED]) {
        let stack = Stack::new(seed, false);
        for (kind, range) in [(Kind::Narrow, NARROW), (Kind::Wide, WIDE)] {
            let cost = (range.steep.0 * 256.0).floor() as i64;
            let rise = stack.min_rise(cost);
            assert!(
                rise >= 256,
                "seed {seed}, {kind:?} at s {}: a block's run rises {rise}/256",
                range.steep.0
            );
        }
    }
}

#[test]
fn a_tie_goes_to_the_lower_index() {
    // Two lines from one point S = (-32, 0.5), just outside the 64-block cell
    // [-64, -1]² of the lattice point P = (-16, -24): the second runs into the
    // cell and is listed first there (the least key it can give in the cell is
    // the lower), the first runs away from it. Both are nearest P at S, so
    // their keys at P tie, and the bound by the box equals the key: the search
    // must still look at the later-listed line and give P to it, the lower
    // index, whatever order the list is in.
    let point = |x: f64, z: f64| WallPoint {
        x,
        z,
        l: 0.0,
        f: 2.0,
        u: 0.0,
    };
    let walls = Walls::of_lines(
        3.0,
        vec![
            vec![point(-32.0, 0.5), point(-32.0, 20.5)],
            vec![point(-32.0, 0.5), point(-52.0, -3.5)],
        ],
        1_000.0,
        ([-256, -256], [256, 256]),
    );
    assert_eq!(walls.listed(-16, -24)[..2], [1, 0], "the list's order");
    assert_eq!(walls.winner(-16, -24), Some(0));
    // And where every bound of the later-listed line equals the tie: the
    // lattice point P = (-64, -32) is the point of its cell nearest the box
    // of line 0 (a short line straight across from it), and the wall's cost
    // there is a whole number of blocks (24 blocks beyond the floor at `s` 3),
    // so the table's least rise is the rise itself. Line 1 runs inside the
    // cell and is listed first. Neither the search's stop nor its prune by
    // the box may pass over line 0 at a tie.
    let walls = Walls::of_lines(
        3.0,
        vec![
            vec![point(-90.0, -40.0), point(-90.0, -24.0)],
            vec![point(-64.0, -6.0), point(-10.0, -6.0)],
        ],
        1_000.0,
        ([-256, -256], [256, 256]),
    );
    assert_eq!(walls.listed(-64, -32)[..2], [1, 0], "the list's order");
    let n = walls.near(0, -64.0, -32.0);
    assert_eq!(
        walls.least_key(0, 26.0, None),
        walls.key(&n, 0),
        "the bound by the box is the key"
    );
    assert_eq!(walls.winner(-64, -32), Some(0));
}

#[test]
fn a_tie_with_the_land_wears_the_lands_cover() {
    // A line on the ground at z = 0, its floor a block either way, its wall
    // at (50, 5) four blocks beyond it: 3,072 over the land at `s` 3. A
    // second line, lifted by as much, runs through that column on its floor.
    // Where the lowest term is a wall and the lifted land, or another line's
    // floor, stands at the same height, the column stands on the land: it
    // wears the land's cover (§12.21.2), whichever comes first.
    const G0: i32 = 64 * 256;
    let line = |z: f64, u: f64| {
        (0..=10)
            .map(|k| WallPoint {
                x: 10.0 * f64::from(k),
                z,
                l: f64::from(G0),
                f: 1.0,
                u,
            })
            .collect::<Vec<_>>()
    };
    let walls = Walls::of_lines(
        3.0,
        vec![line(0.0, 0.0), line(5.0, 3_072.0)],
        1_000.0,
        ([-256, -256], [256, 256]),
    );
    let wall = G0 + 3_072;
    assert_eq!(
        walls.term_of(0, [G0; 2], 50, 5, 0),
        (wall, Some(i64::from(G0))),
        "the wall"
    );
    assert_eq!(
        walls.term_of(1, [G0; 2], 50, 5, 0),
        (wall, None),
        "the floor"
    );
    let cover = walls.cover(wall, i64::from(G0), 0);
    assert_ne!(cover, Cover::Land);
    assert_eq!(
        lowest(&walls, &[0], [G0; 2], wall + 1, 50, 5, 0),
        (wall, cover)
    );
    assert_eq!(
        lowest(&walls, &[0], [G0; 2], wall, 50, 5, 0),
        (wall, Cover::Land)
    );
    for wins in [[0, 1], [1, 0]] {
        assert_eq!(
            lowest(&walls, &wins, [G0; 2], i32::MAX, 50, 5, 0),
            (wall, Cover::Land),
            "{wins:?}"
        );
    }
}

#[test]
fn a_squares_class_holds_for_every_column() {
    // Winding lines of every steepness and floor, every third one lifted (a
    // side canyon's), and every square near them whose four corners have one
    // winner: where its class says floor, every column of the square is on
    // that winner's floor and the winner keeps its level there (the land's
    // own ground); where it says lifted land under `low`, no column is on the
    // floor, and no column's wall stands under `low`.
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
            let u = if seed % 3 == 2 {
                256.0 * (20.0 * r(130 + k)).floor()
            } else {
                0.0
            };
            pts.push(WallPoint {
                x,
                z,
                l: 256.0 * 40.0 * r(10 + k) + u,
                f: f * (0.5 + r(40 + k)),
                u,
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
                    u: 0.0,
                })
                .to_vec();
        }
        // Every other line's walls climb the rock: a plateau square's bound is
        // the least the climb rises, at any tilt.
        let lifted = ([-512, -512], [512, 512]);
        // and every fourth line's rock leans: folds of up to 60 blocks, over
        // a few hundred.
        let walls = if seed % 2 == 0 {
            Walls::of_lines(steep, vec![pts], 1_000.0, lifted)
        } else {
            let climb = Climb::new(Stack::new(seed, false));
            let walls =
                Walls::of_lines_climbing(steep, Arc::new(climb), vec![pts], 1_000.0, lifted);
            if seed % 4 == 1 {
                walls
            } else {
                // A ridge and a trough by turns, every 300 to 1,200 blocks.
                let (a, b) = (60.0 * r(1), 1.0 + 3.0 * r(2));
                walls.with_folds(move |x, z| {
                    let p = ((x * b + z) / 300.0).rem_euclid(2.0);
                    a * (1.0 - (p - 1.0).abs())
                })
            }
        };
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
                let (k, low) = square_class(&walls, w, d, walls.tilts_in(x0, z0, WIN));
                seen[k as usize] += 1;
                for z in z0..z0 + WIN {
                    for x in x0..x0 + WIN {
                        let n = walls.near(w, f64::from(x), f64::from(z));
                        match k {
                            class::FLOOR => {
                                assert!(n.d <= n.f, "{seed}: {x} {z} off the floor");
                                assert_eq!(n.u, 0.0, "{seed}: {x} {z} on a lifted floor");
                            }
                            class::LIFTED => {
                                assert!(n.d > n.f, "{seed}: {x} {z} on the floor");
                                let t = walls.tilt(x, z);
                                assert!(
                                    walls.key(&n, t) >= f64::from(low),
                                    "{seed}: {x} {z} under {low} at its tilt {t}"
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
    // within a kilometre of the lifted land, each at the lift the search gave
    // it (and 0 for a line it did not draw: one beyond the lifted land): no
    // record, no reach, no lists, no winners. The record's ground is the
    // same, but for the winners' rare steps (`a_walls_steps_are_the_walls_slope`).
    struct Line {
        bbox: [f64; 4],
        pts: Vec<WallPoint>,
    }
    // The term of a line at a column, its nearest point found segment by
    // segment.
    let term = |line: &Line, walls: &Walls, g: i32, x: f64, z: f64| -> i32 {
        let (mut best, mut l, mut f, mut u) = (f64::MAX, 0.0, 0.0, 0.0);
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
                u = w[0].u + (w[1].u - w[0].u) * t;
            }
        }
        let land = i64::from(g) + u.floor() as i64;
        if best <= f {
            land as i32
        } else {
            // The climb through the stack at the column's tilt.
            let t = walls.tilt(x as i32, z as i32);
            let cost = (walls.steep * 256.0 * (best - f)).floor() as i64;
            let wall = walls.climb().stack().up_cliff(t, l.floor() as i64, cost);
            land.max(wall).min(i64::from(i32::MAX)) as i32
        }
    };
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let c = f.canyon();
        let hydro = Hydro::new(f.maps.clone());
        let mut near = Near::default();
        let (lo, hi) = c.lifted_area();
        let pad = 1024;
        let made = walls::made(
            &hydro,
            c,
            Arc::new(Climb::new(Stack::new(f.maps.seed(), false))),
        );
        let lifted: std::collections::BTreeMap<(i64, i64, u8), &Vec<i64>> = made
            .courses
            .iter()
            .zip(&made.lifts.u)
            .map(|(co, u)| (co.key, u))
            .collect();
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
                            u: 0.0,
                        }
                    };
                    let mut thin: Vec<WallPoint> = pts.iter().step_by(THIN).map(point).collect();
                    if (pts.len() - 1) % THIN != 0 {
                        thin.push(point(&pts[pts.len() - 1]));
                    }
                    if let Some(u) = lifted.get(&(piece.gx, piece.gz, piece.arm)) {
                        assert_eq!(u.len(), thin.len(), "{kind:?}: a line drawn twice alike");
                        for (p, &u) in thin.iter_mut().zip(u.iter()) {
                            p.u = u as f64;
                            p.l += u as f64;
                        }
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
        let walls = f.walls();
        let reach = walls.pieces().iter().map(|p| p.reach).fold(0.0, f64::max);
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
                rule = rule.min(term(&lines[k], &walls, g, f64::from(x), f64::from(z)));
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

/// The rock's tilt at a column as the maps' level-3 fit makes it with the rock
/// on (§12.15): the folds mixed from the corners of their lattice of 16, made
/// exactly there, and the faults' throw exact at the column.
fn rock_tilt(steep: &crate::worldgen::map::maps::Steep, near: &RangeNear, x: i32, z: i32) -> i64 {
    use crate::worldgen::map::maps::{fold_mix, FOLD_LATTICE};
    use crate::worldgen::map::steepness::Steepness;
    let l = f64::from(FOLD_LATTICE);
    let (fx, fz) = (f64::from(x), f64::from(z));
    let (cx, cz) = ((fx / l).floor(), (fz / l).floor());
    let c = |dx: f64, dz: f64| steep.fold(near, 3, (cx + dx) * l, (cz + dz) * l);
    let fold = fold_mix(
        [c(0.0, 0.0), c(1.0, 0.0), c(0.0, 1.0), c(1.0, 1.0)],
        (fx - cx * l) / l,
        (fz - cz * l) / l,
    );
    i64::from(steep.tilt_with_fold(near, 3, fx, fz, fold))
}

use crate::worldgen::map::steepness::RangeNear;

#[test]
fn the_walls_tilt_is_the_rocks() {
    // The record's tilt at a column is the rock's, as the maps make it with the
    // rock on: to the bit where no fault reaches, and within the error of the
    // faults' bend mixed on the folds' lattice where one does.
    use crate::worldgen::map::steepness::Steepness;
    let rock = Maps::with_rock(SEED);
    let (mut folded, mut faulted) = (0usize, 0usize);
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let walls = f.walls();
        let (lo, hi) = f.canyon().lifted_area();
        let steep = rock.steep();
        let near = steep.near(
            [f64::from(lo[0]), f64::from(lo[1])],
            [f64::from(hi[0]), f64::from(hi[1])],
        );
        let (mut columns, mut thrown, mut worst) = (0usize, 0usize, 0i64);
        for z in (lo[1]..=hi[1]).step_by(23) {
            for x in (lo[0]..=hi[0]).step_by(29) {
                if walls.listed(x, z).is_empty() {
                    continue;
                }
                let (have, want) = (walls.tilt(x, z), rock_tilt(steep, &near, x, z));
                columns += 1;
                folded += usize::from(want != 0);
                let (fx, fz) = (f64::from(x), f64::from(z));
                if crate::worldgen::map::rock::fault(SEED, fx, fz, 32.0).1 == 0.0 {
                    assert_eq!(have, want, "{kind:?}: {x} {z}, where no fault throws");
                } else {
                    thrown += 1;
                    worst = worst.max((have - want).abs());
                }
            }
        }
        eprintln!(
            "{kind:?}: {columns} columns, {thrown} of them by a fault, off the rock's by at most {worst}"
        );
        assert!(columns > 10_000, "{kind:?}: {columns}");
        // The bend mixed on the lattice of 16: 15 (a 17th of a block) on the
        // wide test canyon, which a fault crosses.
        assert!(
            worst <= 32,
            "{kind:?}: the faults' tilt is {worst} off the rock's"
        );
        faulted += thrown;
    }
    assert!(folded > 10_000, "the test canyons are not folded: {folded}");
    assert!(
        faulted > 100,
        "no fault crosses the test canyons: {faulted}"
    );
}

#[test]
fn a_walls_layer_edges_follow_the_tilt() {
    // A wall climbs the stack at the column's own tilt (§12.21.2): measured in
    // the stack there, with the rock's own tilt, the climb from the line's
    // level to the ground costs `s` a block beyond the floor, whatever height
    // the river has and however the layers lean; where that climb ends inside
    // a hard layer, the ground is the layer's top (its face is vertical). So
    // each layer's edge stands at one height above the tilt all along a wall:
    // level on plain land, leaning across a range.
    use crate::worldgen::map::steepness::Steepness;
    let rock = Maps::with_rock(SEED);
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        let stack = walls.climb().stack();
        let (lo, hi) = c.lifted_area();
        let steep = rock.steep();
        let near = steep.near(
            [f64::from(lo[0]), f64::from(lo[1])],
            [f64::from(hi[0]), f64::from(hi[1])],
        );
        let (mut checked, mut tilts, mut levels) = (0usize, Vec::new(), Vec::new());
        let mut ledges = 0usize;
        // Up the walls along the trunk (the wall points lie several hundred
        // blocks apart on it).
        for [x0, z0] in f.wall_points(12) {
            for dz in -24..24 {
                for dx in -24..24 {
                    let (x, z) = (x0 + dx, z0 + dz);
                    let (g, ground) = (f.g(x, z), f.ground(x, z));
                    if ground <= g || ground >= f.plateau(x, z) {
                        continue;
                    }
                    // The piece whose wall the column stands on.
                    let t = walls.tilt(x, z);
                    let Some(&p) = walls
                        .listed(x, z)
                        .iter()
                        .find(|&&p| walls.term(p, g, x, z, t) == ground)
                    else {
                        panic!("{kind:?}: no piece gives {x} {z} its ground");
                    };
                    let n = walls.near(p, f64::from(x), f64::from(z));
                    let level = n.l.floor() as i64;
                    if i64::from(ground) <= level {
                        continue;
                    }
                    let tilt = rock_tilt(steep, &near, x, z);
                    let cost = (walls.steep * 256.0 * (n.d - n.f)).floor() as i64;
                    // In the stack at the column: R from the level to the
                    // ground is the cost, less what the ground's rounding down
                    // to a 256th leaves (under one unit of height), or the
                    // ground is the top of the hard layer the climb ends in.
                    let end = stack.r(level - tilt) + (cost << 16);
                    if let Some((_, top)) = stack.hard_layer_at(stack.rinv(end)) {
                        assert_eq!(
                            i64::from(ground) - tilt,
                            top,
                            "{kind:?}: {x} {z} is not on its hard layer's top"
                        );
                        ledges += 1;
                    } else {
                        let climbed = stack.r(i64::from(ground) - tilt) - end;
                        assert!(
                            climbed <= 0 && climbed > -stack.max_inverse(),
                            "{kind:?}: {x} {z} climbed {climbed} off its cost"
                        );
                    }
                    checked += 1;
                    tilts.push(tilt);
                    levels.push(level);
                }
            }
        }
        let spread = |v: &[i64]| v.iter().max().unwrap() - v.iter().min().unwrap();
        eprintln!(
            "{kind:?}: {checked} wall columns ({ledges} on a hard layer's top), tilts over {} blocks, levels over {}",
            spread(&tilts) / 256,
            spread(&levels) / 256
        );
        assert!(checked > 5_000, "{kind:?}: {checked}");
        // The ledges are there (1,592 and 1,121 when written).
        assert!(ledges > 500, "{kind:?}: {ledges} ledges");
        // The river falls along the wall, so a wall made from its level up
        // would put each edge at a height of its own.
        assert!(spread(&levels) > 2 * 256, "{kind:?}: the river is level");
        match kind {
            Kind::Narrow => assert!(spread(&tilts) > 50 * 256, "the layers do not lean"),
            Kind::Wide => assert_eq!(spread(&tilts), 0, "the plain's layers lean"),
        }
    }
}

/// The ground the obstacle test walks on, made a tile of 256 at a time where
/// the walk first comes: per column its ground in blocks, doubled, plus one on
/// the rim (the lifted land, uncut), and `i16::MIN` outside the full lift;
/// and whether the walk has been there.
struct WalkGround<'a> {
    f: &'a Fixture,
    tiles: std::collections::HashMap<(i32, i32), (Vec<i16>, Vec<bool>)>,
}

impl WalkGround<'_> {
    const TILE: i32 = 256;

    fn cell(&mut self, x: i32, z: i32) -> (&mut (Vec<i16>, Vec<bool>), usize) {
        let t = Self::TILE;
        let key = (x.div_euclid(t), z.div_euclid(t));
        let f = self.f;
        let tile = self.tiles.entry(key).or_insert_with(|| {
            let c = f.canyon();
            let (x0, z0) = (key.0 * t, key.1 * t);
            let (min, max) = ([x0, z0], [x0 + t - 1, z0 + t - 1]);
            let s = crate::worldgen::map::maps::LATTICE;
            let view = f.maps.view(
                3,
                [min[0] - s, min[1] - s],
                [max[0] + 2 * s, max[1] + 2 * s],
            );
            let tile = view.tile(min, max);
            let patch = f
                .maps
                .canyon_patch(min, max, true, 0.0)
                .expect("maps with canyons");
            let mut v = Vec::with_capacity((t * t) as usize);
            for z in z0..z0 + t {
                for x in x0..x0 + t {
                    let lift = c.lift_at(x, z);
                    if lift < c.lift {
                        v.push(i16::MIN);
                        continue;
                    }
                    let g = tile.ground(x, z);
                    let ground = patch.ground(g, x, z);
                    let blocks = i16::try_from(ground.div_euclid(256)).expect("a height");
                    v.push(2 * blocks + i16::from(ground >= g + lift));
                }
            }
            (v, vec![false; (t * t) as usize])
        });
        (tile, ((z - key.1 * t) * t + (x - key.0 * t)) as usize)
    }

    /// The column's ground in blocks and whether it is the rim; `None`
    /// outside the full lift.
    fn height(&mut self, x: i32, z: i32) -> Option<(i32, bool)> {
        let (tile, k) = self.cell(x, z);
        let v = tile.0[k];
        (v != i16::MIN).then(|| (i32::from(v.div_euclid(2)), v.rem_euclid(2) == 1))
    }

    /// Whether the walk comes to the column for the first time (it has now).
    fn first_time(&mut self, x: i32, z: i32) -> bool {
        let (tile, k) = self.cell(x, z);
        !std::mem::replace(&mut tile.1[k], true)
    }
}

#[test]
fn a_ledge_is_as_wide_as_the_wall_stands_still() {
    // Up a wall, a unit of its cost at a time, from under each hard layer and from
    // inside it: where the wall stands at the layer's top, it does so for the run the
    // ledge's width is made of.
    let f = fixture(Kind::Wide);
    let walls = f.walls();
    let stack = walls.climb().stack();
    let mut tops: Vec<_> = (-512..512)
        .filter_map(|k| stack.hard_layer_at(k * 256))
        .collect();
    tops.dedup();
    assert!(tops.len() > 3, "{tops:?}");
    let (mut bare, mut green) = (0, 0);
    for (foot, top) in tops {
        let whole = stack.ledge_run(foot, top);
        for from in [foot - 700, foot, foot + (top - foot) / 3, top - 40] {
            let at_top = |cost: &i64| stack.up_cliff(0, from, *cost) == top;
            let stood = (1..400 * 256)
                .skip_while(|cost| !at_top(cost))
                .take_while(at_top)
                .count() as i64;
            let said = stack.ledge_run(from, top);
            assert!(
                (said - stood).abs() <= 4,
                "{from} to {top}: {said}, not {stood}"
            );
            assert_eq!(
                said < whole,
                from > foot,
                "{from} to {top}: {said} of {whole}"
            );
            // Grass on a ledge of 8 blocks or wider, bare rock on a narrower one.
            let wide = said as f64 / (walls.steep * 256.0) >= 8.0;
            let expect = if wide { Cover::Bench } else { Cover::Bare };
            assert_eq!(walls.cover(top as i32, from, 0), expect, "{from} to {top}");
            *if wide { &mut green } else { &mut bare } += 1;
        }
    }
    assert!(bare > 3 && green > 3, "{bare} bare, {green} green");
}

#[test]
fn a_cliff_is_bare_and_a_bench_is_green() {
    // What covers a wall (§12.21.2): where the wall at a column rises
    // `s * H >= 1` a block (45 degrees or more: a cliff) the column is bare
    // rock from its surface down; where it rises less (a bench) grass lies
    // straight on the rock, as it does on a hard layer's top, where the wall
    // does not rise at all (a ledge) and is wide enough; a wall has no soil, and no tree grows on
    // bare rock. The floor and the lifted land keep the land's own cover.
    // Each column's cover is worked out here from the rock itself -- `R`'s
    // slope at the column's height in the stack -- and checked where every
    // reader of a column reads it: the column record, level 0's blocks (one
    // at a time and a chunk at once), a coarse node's cells, the far
    // terrain's tops and sides, and where a tree may grow.
    use crate::worldgen::{Column, GroundLayer, SOIL_DEPTH};
    let blocks = crate::worldgen::tests::tree_blocks();
    // The layer a block of the ground is of (the test palette has no ores).
    let layer_of = |b: cubara_voxel::BlockId| -> GroundLayer {
        if b == blocks.grass {
            GroundLayer::Surface
        } else if b == blocks.soil {
            GroundLayer::Soil
        } else {
            assert_eq!(b, blocks.stone, "a block of the ground");
            GroundLayer::Stone
        }
    };
    // What a dry column wearing `cover` is made of `depth` blocks under its
    // surface: the rule in words.
    let made_of = |cover: Cover, depth: i32| match (cover, depth) {
        (Cover::Land | Cover::Bench, 0) => GroundLayer::Surface,
        (Cover::Land, d) if d <= SOIL_DEPTH => GroundLayer::Soil,
        _ => GroundLayer::Stone,
    };
    // Whether a stretch of columns wears one cover, dry, with no pit: what a
    // coarser cell or a far quad over them is checked on.
    let one_cover = |columns: &[Column]| -> Option<Cover> {
        let first = columns[0].cover;
        columns
            .iter()
            .all(|c| c.cover == first && c.top == c.surface && c.water_top.is_none())
            .then_some(first)
    };
    // The cells a node is made of, by step.
    const STEP: i32 = 4;
    let size = 16 * STEP;
    // By cover: columns, level 0's blocks, pits' floors, coarse cells, far
    // quads and trees checked.
    let (mut columns, mut level0, mut pits, mut cells, mut quads, mut trees) =
        ([[0usize; 3]; 2], [0; 3], [0; 3], [0; 3], [0; 3], [0; 3]);
    for (n, kind) in [Kind::Narrow, Kind::Wide].into_iter().enumerate() {
        let f = fixture(kind);
        let (gen, walls, c) = (f.gen(), f.walls(), f.canyon());
        let stack = walls.climb().stack();
        for [x0, z0] in f.wall_points(6) {
            // The node of cells `STEP` wide that holds the point, and one job's
            // patch over it and a ring around it.
            let (ox, oz) = (x0.div_euclid(size) * size, z0.div_euclid(size) * size);
            let tile = gen.tiled(
                [ox - 2 * STEP, oz - 2 * STEP],
                [ox + size + 2 * STEP, oz + size + 2 * STEP],
            );
            let patch = tile.canyon.as_ref().expect("the tile reads the canyons");
            for z in oz..oz + size {
                for x in ox..ox + size {
                    let g = f.g(x, z);
                    let (ground, cover) = patch.column(g, x, z);
                    let tilt = walls.tilt(x, z);
                    let land = ground == g + c.lift_at(x, z)
                        || walls.listed(x, z).iter().any(|&p| {
                            let n = walls.near(p, f64::from(x), f64::from(z));
                            ground == g + n.u.floor() as i32
                                && walls.term(p, g, x, z, tilt) == ground
                        });
                    let expect = if land {
                        Cover::Land
                    } else {
                        let h = i64::from(ground) - walls.tilt(x, z);
                        let layer = stack.hard_layer_at(h - 1).filter(|&(_, top)| top == h);
                        if let Some((foot, top)) = layer {
                            // The run its slope would have taken, at `s` a block,
                            // from the line's level where that lies in the layer.
                            let level = walls.listed(x, z).iter().filter_map(|&p| {
                                let n = walls.near(p, f64::from(x), f64::from(z));
                                (walls.term(p, g, x, z, tilt) == ground).then(|| n.l.floor() as i64)
                            });
                            let level = level.min().expect("the wall's line") - tilt;
                            let run = (stack.r(top) - stack.r(foot.max(level))) as f64;
                            let wide = run / (walls.steep * 256.0 * 65_536.0);
                            if wide >= GRASS_LEDGE {
                                Cover::Bench
                            } else {
                                Cover::Bare
                            }
                        } else {
                            // 1/H of the rock the wall climbs on from here, 16.16.
                            let inv = stack.r(h + 1) - stack.r(h);
                            if walls.steep * 65_536.0 >= inv as f64 {
                                Cover::Bare
                            } else {
                                Cover::Bench
                            }
                        }
                    };
                    assert_eq!(cover, expect, "{kind:?}: the cover at {x} {z}");
                    let column = tile.column(x, z);
                    assert_eq!(column.cover, expect, "{kind:?}: the record at {x} {z}");
                    columns[n][expect as usize] += 1;
                    if column.water_top.is_some() {
                        continue;
                    }
                    for depth in 0..=SOIL_DEPTH + 1 {
                        let y = column.surface - depth;
                        // `None` where a cave has opened the block.
                        if let Some(b) = tile.terrain_block_at(x, y, z, blocks) {
                            assert_eq!(
                                layer_of(b),
                                made_of(expect, depth),
                                "{kind:?}: level 0 at {x} {y} {z}, {expect:?}"
                            );
                            level0[expect as usize] += 1;
                        }
                    }
                    if column.top < column.surface {
                        // A pit a cave has opened: its floor, seen from above.
                        let floor = tile.from_above(x, z, column, blocks).expect("a pit");
                        assert_eq!(
                            layer_of(floor),
                            made_of(expect, column.surface - column.top),
                            "{kind:?}: the pit at {x} {z}, {expect:?}"
                        );
                        pits[expect as usize] += 1;
                        continue;
                    }
                    assert_eq!(
                        tile.tree_may_grow(x, z, column.surface, false, blocks),
                        expect != Cover::Bare,
                        "{kind:?}: a tree at {x} {z}, {expect:?}"
                    );
                }
            }
            // The trees of the node's chunk columns stand on grass.
            for k in 0..(size / 16) * (size / 16) {
                let (cx, cz) = (ox / 16 + k % (size / 16), oz / 16 + k / (size / 16));
                if let Some(t) = tile.tree_site(cx, cz, blocks) {
                    let cover = tile.column(t.x, t.z).cover;
                    assert_ne!(
                        cover,
                        Cover::Bare,
                        "{kind:?}: a tree on bare rock at {} {}",
                        t.x,
                        t.z
                    );
                    trees[cover as usize] += 1;
                }
            }
            // A chunk of level 0 at once: where the point stands.
            let s0 = tile.surface_height(x0, z0);
            let origin = [
                x0.div_euclid(16) * 16,
                s0.div_euclid(16) * 16,
                z0.div_euclid(16) * 16,
            ];
            let chunk = gen.generate(origin, 1, blocks);
            for (lz, lx, ly) in
                (0..16).flat_map(|z| (0..16).flat_map(move |x| (0..16).map(move |y| (z, x, y))))
            {
                let (x, y, z) = (
                    origin[0] + lx as i32,
                    origin[1] + ly as i32,
                    origin[2] + lz as i32,
                );
                let (b, column) = (chunk.get(lx, ly, lz), tile.column(x, z));
                if y <= column.surface && blocks.is_solid(b) && column.water_top.is_none() {
                    assert_eq!(
                        layer_of(b),
                        made_of(column.cover, column.surface - y),
                        "{kind:?}: the chunk at {x} {y} {z}, {:?}",
                        column.cover
                    );
                }
            }
            // A coarse node's cells, over cells of one cover: bare rock is
            // stone in every row; on grass the top cell is grass, and a bench
            // shows no soil.
            for step in [2, STEP] {
                let per = STEP / step;
                for (i, j) in (0..per).flat_map(|i| (0..per).map(move |j| (i, j))) {
                    let (nx, nz) = (ox + i * 16 * step, oz + j * 16 * step);
                    let ground = tile.node_ground(nx, nz, step);
                    for at in 0..256usize {
                        let (x, z) = (nx + (at % 16) as i32 * step, nz + (at / 16) as i32 * step);
                        let under: Vec<Column> = (0..step * step)
                            .map(|k| tile.column(x + k % step, z + k / step))
                            .collect();
                        let Some(cover) = one_cover(&under) else {
                            continue;
                        };
                        // A river's cell is drawn whole at its width (§12.20),
                        // wet over the dry columns beside the river too: its
                        // top is the bed under the water, whatever they wear.
                        if tile.touches_a_river(x, z, step) || tile.river_cell(x, z, step).is_some()
                        {
                            continue;
                        }
                        let top = ground.cell(at).top;
                        let low = under
                            .iter()
                            .enumerate()
                            .flat_map(|(k, c)| {
                                let (cx, cz) = (x + k as i32 % step, z + k as i32 / step);
                                [(1, 0), (-1, 0), (0, 1), (0, -1)]
                                    .map(|(dx, dz)| tile.column(cx + dx, cz + dz).top)
                                    .into_iter()
                                    .chain([c.top])
                            })
                            .min()
                            .expect("a cell covers a column")
                            - step;
                        let rocks = Rocks::alone(&tile, blocks);
                        for y in (low.div_euclid(step)..=top.div_euclid(step)).map(|k| k * step) {
                            let b = tile.coarse_cell([x, y, z], &ground, at, &rocks, step);
                            if !blocks.is_solid(b) {
                                continue;
                            }
                            let wears = layer_of(b);
                            let at =
                                format!("{kind:?}: step {step} cell ({x}, {y}, {z}), {cover:?}");
                            if top < y + step {
                                let grass = wears == GroundLayer::Surface;
                                assert_eq!(grass, cover != Cover::Bare, "{at}: the top cell");
                            }
                            match cover {
                                Cover::Bare => assert_eq!(wears, GroundLayer::Stone, "{at}"),
                                Cover::Bench => assert_ne!(wears, GroundLayer::Soil, "{at}"),
                                _ => {}
                            }
                            cells[cover as usize] += 1;
                        }
                    }
                }
            }
            // The far terrain's quads of 8 over columns of one cover: their
            // top, the share a tree may grow on, and their sides.
            for k in 0..(size / 8) * (size / 8) {
                let (sx, sz) = (ox + 8 * (k % (size / 8)), oz + 8 * (k / (size / 8)));
                let under: Vec<Column> = (0..64)
                    .map(|k| tile.column(sx + k % 8, sz + k / 8))
                    .collect();
                let Some(cover) = one_cover(&under) else {
                    continue;
                };
                let top = under.iter().map(|c| c.top).max().expect("columns");
                let (layer, share) = tile.top_cover(sx, sz, 8, 8, top, Some(blocks));
                let at = format!("{kind:?}: the quad at {sx} {sz}, {cover:?}");
                let bare = cover == Cover::Bare;
                assert_eq!(layer == GroundLayer::Surface, !bare, "{at}: its top");
                assert_eq!(share, if bare { 0.0 } else { 1.0 }, "{at}: its trees");
                let faces = tile.ground_faces(sx, sz, 8, 8);
                for side in faces.sides {
                    let soil = side[GroundLayer::Soil as usize];
                    let grass = side[GroundLayer::Surface as usize];
                    match cover {
                        Cover::Bare => assert!(soil == 0.0 && grass == 0.0, "{at}: {side:?}"),
                        Cover::Bench => assert!(soil == 0.0, "{at}: {side:?}"),
                        _ => {}
                    }
                }
                quads[cover as usize] += 1;
            }
        }
        let [_, bench, bare] = columns[n];
        eprintln!(
            "{kind:?}: of {} wall columns {:.0}% bare rock",
            bench + bare,
            100.0 * bare as f64 / (bench + bare) as f64
        );
    }
    eprintln!(
        "columns {columns:?}, level 0 {level0:?}, pits {pits:?}, cells {cells:?}, \
         quads {quads:?}, trees {trees:?}"
    );
    // Every cover on the walls of each kind, and every reader asked of each.
    for by in columns {
        assert!(by[1] > 100 && by[2] > 100, "wall columns by cover: {by:?}");
    }
    for (what, by) in [("level 0", level0), ("cells", cells), ("quads", quads)] {
        assert!(by.iter().all(|n| *n > 0), "{what} by cover: {by:?}");
    }
}

#[test]
#[ignore = "a measurement over the test canyons' whole walls: release build"]
fn a_canyon_is_an_obstacle() {
    // From the floor, a walk that never steps up more than a block (down by
    // any amount), inside the land the canyon lifts in full: the ways it finds
    // up to the rim (the lifted land, uncut). A way is a square of 512 blocks
    // that holds rim columns it came to, so a wall one can walk up all along
    // counts once every 512 blocks, not once. At most 2 per 10 km of wall
    // (§12.21.10; chosen, and PROVISIONAL: the owner's answer of 2026-12-21
    // is "few ways down", and not one every few hundred blocks).
    use std::collections::{BTreeSet, VecDeque};
    //
    // With a floor of its own in the canyon as well (§12.21.13): the rock fallen
    // from the walls is no way up either.
    const WAY: i32 = 512;
    let of = |bottom: FloorKind| Maps::with_canyon_floors(SEED, Floors::All(bottom));
    let worlds = [
        Maps::with_canyons(SEED),
        of(FloorKind::River),
        of(FloorKind::Green),
        of(FloorKind::Dry),
    ];
    for (maps, kind) in worlds
        .into_iter()
        .flat_map(|m| [(m.clone(), Kind::Narrow), (m, Kind::Wide)])
    {
        let f = fixture_in(maps, kind);
        let mut ground = WalkGround {
            f: &f,
            tiles: Default::default(),
        };
        let (line, length) = trunk_in_full_lift(&f);
        let mut queue = VecDeque::new();
        for (x, z) in line {
            if ground.height(x, z).is_some_and(|(_, rim)| !rim) && ground.first_time(x, z) {
                queue.push_back((x, z));
            }
        }
        let (mut ways, mut rim, mut walked) = (BTreeSet::new(), 0usize, 0usize);
        while let Some((x, z)) = queue.pop_front() {
            walked += 1;
            let (h, _) = ground.height(x, z).expect("a walk stays inside the lift");
            for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                let Some((nh, on_rim)) = ground.height(nx, nz) else {
                    continue;
                };
                if nh > h + 1 || !ground.first_time(nx, nz) {
                    continue;
                }
                if on_rim {
                    rim += 1;
                    ways.insert((nx.div_euclid(WAY), nz.div_euclid(WAY)));
                } else {
                    queue.push_back((nx, nz));
                }
            }
        }
        let per_10km = ways.len() as f64 * 10_000.0 / length;
        let kind = (kind, f.canyon().bottom);
        eprintln!(
            "{kind:?}: walked {walked} columns over {:.1} km of wall, came to {rim} rim columns in {} squares of {WAY}: {per_10km:.2} ways per 10 km",
            length / 1000.0,
            ways.len()
        );
        assert!(length > 8_000.0, "{kind:?}: {length} blocks of wall");
        assert!(walked > 50_000, "{kind:?}: the walk went nowhere: {walked}");
        assert!(
            per_10km <= 2.0,
            "{kind:?}: {} ways up in {:.1} km of wall",
            ways.len(),
            length / 1000.0
        );
    }
}

/// The trunk's line where the land is lifted in full, and the length of wall along it,
/// on either side.
fn trunk_in_full_lift(f: &Fixture) -> (Vec<(i32, i32)>, f64) {
    let (walls, c) = (f.walls(), f.canyon());
    let (mut line, mut length) = (Vec::new(), 0.0);
    for p in walls.pieces().iter().filter(|p| p.trunk) {
        let pts = walls.points_of(p);
        for (k, q) in pts.iter().enumerate() {
            let (x, z) = (q.x.floor() as i32, q.z.floor() as i32);
            if c.lift_at(x, z) < c.lift {
                continue;
            }
            if let Some(n) = pts.get(k + 1) {
                length += 2.0 * ((n.x - q.x).powi(2) + (n.z - q.z).powi(2)).sqrt();
            }
            line.push((x, z));
        }
    }
    (line, length)
}

/// The blocks of a canyon's land and of the caves in it, made as a walk comes to them:
/// which are solid, and at which a person has stood.
struct WalkBlocks {
    gen: WorldGen,
    chunks: std::collections::HashMap<[i32; 3], [[u64; 64]; 2]>,
}

impl WalkBlocks {
    /// The chunk of a block, with the word and the bit that it has there.
    fn at(&mut self, at: [i32; 3]) -> (&mut [[u64; 64]; 2], usize, u64) {
        let Self { gen, chunks } = self;
        let [x, y, z] = at.map(|v| v.rem_euclid(16) as usize);
        let bit = (y * 16 + z) * 16 + x;
        let key = at.map(|v| v.div_euclid(16));
        let chunk = chunks.entry(key).or_insert_with(|| {
            let blocks = crate::worldgen::tests::tree_blocks();
            let made = gen.generate(key.map(|v| v * 16), 1, blocks);
            let mut solid = [0; 64];
            for k in 0..4_096 {
                let is_solid = blocks.is_solid(made.get(k % 16, k / 256, k / 16 % 16));
                solid[k / 64] |= u64::from(is_solid) << (k % 64);
            }
            [solid, [0; 64]]
        });
        (chunk, bit / 64, 1 << (bit % 64))
    }

    fn is_solid(&mut self, at: [i32; 3]) -> bool {
        let (chunk, word, bit) = self.at(at);
        chunk[0][word] & bit != 0
    }

    fn first_time(&mut self, at: [i32; 3]) -> bool {
        let (chunk, word, bit) = self.at(at);
        let is_first = chunk[1][word] & bit == 0;
        chunk[1][word] |= bit;
        is_first
    }

    /// Where a person stands who goes from a place to the column beside it: on the
    /// same row, one up, or as far down as it falls. `None` where there is no room.
    fn step(&mut self, [x, y, z]: [i32; 3], [dx, dz]: [i32; 2]) -> Option<[i32; 3]> {
        let [nx, nz] = [x + dx, z + dz];
        if self.is_solid([nx, y, nz]) {
            let room = [[x, y + 2, z], [nx, y + 1, nz], [nx, y + 2, nz]];
            let is_free = room.into_iter().all(|at| !self.is_solid(at));
            return is_free.then_some([nx, y + 1, nz]);
        }
        if self.is_solid([nx, y + 1, nz]) {
            return None;
        }
        let floor = (y - 1_000..y).rev().find(|&y| self.is_solid([nx, y, nz]))?;
        Some([nx, floor + 1, nz])
    }
}

/// **The caves in its walls make few more ways up it** (`docs/CAVES.md` §8.4): the walk
/// of [`a_canyon_is_an_obstacle`] block by block, on the land without the caves and with
/// them, into every mouth and out of every other.
#[test]
#[ignore = "a measurement over the test canyons' whole walls: release build"]
fn the_ways_up_a_canyon_through_its_caves() {
    use std::collections::BTreeSet;
    const WAY: i32 = 512;
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (line, length) = trunk_in_full_lift(&f);
        let [without, with] = [f.gen().without_caves(), f.gen()].map(|gen| {
            let mut ground = WalkGround {
                f: &f,
                tiles: Default::default(),
            };
            let mut blocks = WalkBlocks {
                gen,
                chunks: Default::default(),
            };
            let mut stack = Vec::new();
            for &(x, z) in &line {
                let at = [x, blocks.gen.column_top(x, z) + 1, z];
                if ground.height(x, z).is_some_and(|(_, rim)| !rim) && blocks.first_time(at) {
                    stack.push(at);
                }
            }
            let (mut ways, mut walked) = (BTreeSet::new(), 0usize);
            while let Some(at) = stack.pop() {
                walked += 1;
                for way in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                    let Some(next @ [x, y, z]) = blocks.step(at, way) else {
                        continue;
                    };
                    let Some((land, on_rim)) = ground.height(x, z) else {
                        continue;
                    };
                    if on_rim && y >= land {
                        ways.insert((x.div_euclid(WAY), z.div_euclid(WAY)));
                    } else if blocks.first_time(next) {
                        stack.push(next);
                    }
                }
            }
            let made = blocks.chunks.len();
            eprintln!("{kind:?}: walked {walked} places in {made} chunks, ways up {ways:?}");
            ways
        });
        let per_10km = with.len() as f64 * 10_000.0 / length;
        eprintln!(
            "{kind:?}: over {:.1} km of wall {} ways up without the caves and {} with them, {} of those through a cave alone: {per_10km:.2} per 10 km",
            length / 1000.0,
            without.len(),
            with.len(),
            with.difference(&without).count()
        );
        assert!(per_10km <= 2.0, "{kind:?}: {with:?}");
    }
}

#[test]
fn a_river_the_lift_raises_holds_no_water_at_any_level() {
    // The lift comes after the rivers have carved (§12.21.1), and the water is
    // not lifted with the land until §12.21.11's 3b: a river's column the lift
    // raises is dry, and so is every coarse cell whose middle column it raises.
    // A cell still drawn as the river's stood its water where the river was
    // before the lift and cut the cell down to it: a trench as deep as the
    // lift, at every distance but the nearest. Where the lift leaves the
    // middle where it was, the cell is the river's exactly as without the
    // canyons.
    let plain = plain_gen();
    let (mut raised, mut kept) = ([0usize; 2], [0usize; 2]);
    for (n, kind) in [Kind::Narrow, Kind::Wide].into_iter().enumerate() {
        let f = fixture(kind);
        let gen = f.gen();
        for [x, z] in f.wall_points(4) {
            let (min, max) = ([x - 128, z - 128], [x + 127, z + 127]);
            let (tile, bare) = (gen.tiled(min, max), plain.tiled(min, max));
            for w in [2, 4, 8, 16] {
                let cells = |a: i32, b: i32| {
                    ((a + w - 1).div_euclid(w) * w..=b + 1 - w).step_by(w as usize)
                };
                for z0 in cells(min[1], max[1]) {
                    for x0 in cells(min[0], max[0]) {
                        let Some(y) = bare.river_cell(x0, z0, w) else {
                            assert_eq!(tile.river_cell(x0, z0, w), None, "({x0}, {z0}) w {w}");
                            continue;
                        };
                        let (mx, mz) = (x0 + w / 2, z0 + w / 2);
                        let lifted =
                            tile.ground_at(mx, mz).surface > bare.ground_at(mx, mz).surface;
                        let at = format!("{kind:?}: the cell at ({x0}, {z0}) w {w}");
                        if lifted {
                            assert_eq!(tile.river_cell(x0, z0, w), None, "{at}: raised");
                            assert_eq!(tile.ground_at(mx, mz).water, None, "{at}: its middle");
                            raised[n] += 1;
                        } else {
                            assert_eq!(tile.river_cell(x0, z0, w), Some(y), "{at}: where it was");
                            kept[n] += 1;
                        }
                    }
                }
            }
        }
    }
    // (Round the narrow canyon's wall points every river is one the lift
    // leaves: the trunk and the side rivers on their floors.)
    eprintln!("river cells over the walls: raised {raised:?}, kept {kept:?}");
    assert!(
        raised.iter().sum::<usize>() > 100,
        "rivers the lift raises: {raised:?}"
    );
    assert!(
        kept.iter().all(|n| *n > 0),
        "rivers the lift leaves: {kept:?}"
    );
}
