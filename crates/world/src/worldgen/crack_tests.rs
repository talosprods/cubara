//! The cave roof and the cracks (issue #535, `docs/PHASE3_ARCHITECTURE.md`
//! §12.18): what the world must be, asked of both worlds the ground tests use.

use super::cracks::{self, Cracks};
use super::tests::worlds;
use super::*;

/// The `n` widest cracks on dry land within 8 km of the origin (a crack
/// whose middle stands 20 or more over the sea), widest first.
fn widest(gen: &WorldGen, n: usize) -> Vec<cracks::Crack> {
    let mut all = Cracks::around(gen.seed(), 0, 0, 8000).cracks().to_vec();
    all.sort_by(|a, b| b.widest().0.total_cmp(&a.widest().0));
    all.into_iter()
        .filter(|c| {
            let p = c.points[c.points.len() / 2];
            gen.surface_height(p.x as i32, p.z as i32) >= SEA_LEVEL + 20
        })
        .take(n)
        .collect()
}

/// Every column of the box round a crack, with its ground, from one tile.
fn columns_of(gen: &WorldGen, c: &cracks::Crack) -> (WorldGen, Vec<(i32, i32, Ground)>) {
    let (lo, hi) = c.bounds();
    let (min, max) = ([lo[0] - 4, lo[1] - 4], [hi[0] + 4, hi[1] + 4]);
    let tile = gen.tiled(min, max);
    let mut out = Vec::new();
    for z in min[1]..=max[1] {
        for x in min[0]..=max[0] {
            out.push((x, z, tile.ground_at(x, z)));
        }
    }
    (tile, out)
}

fn level(gen: &WorldGen, x: i32, y: i32, z: i32) -> Level0 {
    let own = gen.ground_at(x, z);
    gen.level0(x, y, z, own, &gen.beside(x, z))
}

/// (a) Where no crack runs the top is the surface and the eight blocks under
/// it are solid: over some 400,000 columns of both worlds, windows by rule
/// and windows on the widest cracks. Red without the roof.
#[test]
fn where_no_crack_runs_the_top_is_the_surface_and_eight_blocks_are_solid() {
    for (name, gen) in worlds() {
        let mut centres: Vec<(i32, i32)> = places::rings(1500, 5).skip(1).take(6).collect();
        for (i, c) in widest(&gen, 6).into_iter().enumerate() {
            let p = c.points[c.points.len() / 2];
            // On the crack, and (for the others) off it.
            centres.push((p.x as i32 + if i % 2 == 0 { 0 } else { 300 }, p.z as i32));
        }
        let (mut seen, mut in_crack, mut open) = (0u64, 0u64, 0u64);
        for (cx, cz) in centres {
            let tile = gen.tiled([cx - 64, cz - 64], [cx + 63, cz + 63]);
            for z in cz - 64..cz + 64 {
                for x in cx - 64..cx + 64 {
                    let own = tile.ground_at(x, z);
                    let beside = tile.beside(x, z);
                    seen += 1;
                    if own.floor < own.surface {
                        in_crack += 1;
                        continue;
                    }
                    let col = tile.column_over(x, z, own);
                    assert_eq!(col.top, col.surface, "{name}: a pit at ({x}, {z})");
                    for y in own.surface - 7..=own.surface {
                        let cell = tile.level0(x, y, z, own, &beside);
                        assert!(
                            matches!(cell, Level0::Ground | Level0::Water),
                            "{name}: ({x}, {y}, {z}) is {cell:?} under a surface at {}",
                            own.surface
                        );
                        open += (cell == Level0::Air) as u64;
                    }
                }
            }
        }
        eprintln!("{name}: {seen} columns, {in_crack} in a crack, {open} open blocks");
        assert!(seen >= 150_000 && open == 0);
    }
}

/// (b) Over every column of twenty cracks, from the floor to the surface all
/// air; at and under the floor ground, or a cave deeper than the roof. No
/// floating blocks.
#[test]
fn a_crack_is_air_to_its_floor_and_ground_under_it() {
    for (name, gen) in worlds() {
        let (mut columns, mut deep) = (0u64, 0u64);
        let mut with_columns = 0;
        for c in widest(&gen, 20) {
            let (tile, cols) = columns_of(&gen, &c);
            let mut here = 0;
            for (x, z, g) in cols {
                if g.floor >= g.surface {
                    continue;
                }
                here += 1;
                columns += 1;
                for y in g.floor + 1..=g.surface {
                    assert_eq!(
                        tile.level0(x, y, z, g, &tile.beside(x, z)),
                        Level0::Air,
                        "{name}: ({x}, {y}, {z}) over the floor {} of a crack",
                        g.floor
                    );
                }
                let top = tile.column_over(x, z, g).top;
                if top == g.floor {
                    assert!(matches!(
                        tile.level0(x, g.floor, z, g, &tile.beside(x, z)),
                        Level0::Ground | Level0::Sealed
                    ));
                } else {
                    // A cave right under the floor: deeper than the roof.
                    deep += 1;
                    assert!(
                        top < g.floor && g.floor <= g.surface - 8,
                        "{name}: ({x}, {z}) top {top}"
                    );
                    assert!(tile.cave_in(x, g.floor, z, g.surface));
                }
                // The top is ground, and nothing stands over it but air.
                assert!(matches!(
                    tile.level0(x, top, z, g, &tile.beside(x, z)),
                    Level0::Ground | Level0::Sealed
                ));
            }
            with_columns += (here > 0) as u32;
        }
        eprintln!("{name}: {columns} crack columns, {deep} with a cave under the floor, {with_columns} cracks cut land");
        assert!(columns > 500, "{name}: only {columns} columns in 20 cracks");
    }
}

/// (c) From the deepest column of a crack a walk with steps up of at most one
/// block reaches ground that no crack has taken. The walk is over the floors.
/// **Measured, not promised**: a crack rises to the ground over the outer half of
/// each arm (the owner's shape), and on a mountain the ground rises as well, so
/// steps of two blocks turn up: how many cracks have a way out at steps of 1 and
/// of 2 is held between bounds.
#[test]
fn who_falls_in_can_walk_out() {
    for (name, gen) in worlds() {
        let (mut walked, mut out) = (0u32, [0u32; 2]);
        let mut stuck = Vec::new();
        for c in widest(&gen, 40) {
            let (_, cols) = columns_of(&gen, &c);
            let floors: std::collections::BTreeMap<(i32, i32), (i32, i32)> = cols
                .iter()
                .map(|&(x, z, g)| ((x, z), (g.floor, g.surface)))
                .collect();
            let deepest = cols
                .iter()
                .filter(|(_, _, g)| g.floor < g.surface)
                .max_by_key(|&&(x, z, g)| (g.surface - g.floor, x, z));
            let Some(&(sx, sz, _)) = deepest else {
                continue;
            };
            walked += 1;
            for (k, step) in [1, 2].into_iter().enumerate() {
                let mut seen = std::collections::BTreeSet::from([(sx, sz)]);
                let mut todo = vec![(sx, sz)];
                let mut reached = false;
                while let Some((x, z)) = todo.pop() {
                    let (f, surface) = floors[&(x, z)];
                    if f == surface {
                        reached = true;
                        break;
                    }
                    for [dx, dz] in GROUND_DIRECTIONS {
                        let n = (x + dx, z + dz);
                        if let Some(&(nf, _)) = floors.get(&n) {
                            if nf - f <= step && seen.insert(n) {
                                todo.push(n);
                            }
                        }
                    }
                }
                out[k] += reached as u32;
                if !reached && k == 1 {
                    stuck.push((sx, sz));
                }
            }
        }
        eprintln!("{name}: {walked} cracks walked; a way out at steps of 1: {}, of 2: {}; none at 2: {stuck:?}", out[0], out[1]);
        assert!(walked >= 10, "{name}: {walked} cracks");
        assert!(
            out[0] * 10 >= walked * 3,
            "{name}: a way out at steps of 1 in only {} of {walked}",
            out[0]
        );
        assert!(
            out[1] * 10 >= walked * 8,
            "{name}: a way out at steps of 2 in only {} of {walked}",
            out[1]
        );
    }
}

/// (d) Dry: no water in or beside a crack; none under the sea's level plus 4;
/// none within 16 blocks of a wet river's edge.
#[test]
fn a_crack_is_dry() {
    for (name, gen) in worlds() {
        let (mut near_river, mut checked) = (0, 0);
        for c in widest(&gen, 40) {
            let (tile, cols) = columns_of(&gen, &c);
            let wet: Vec<(i32, i32)> = cols
                .iter()
                .filter(|(_, _, g)| g.water.is_some())
                .map(|&(x, z, _)| (x, z))
                .collect();
            near_river += (!wet.is_empty()) as u32;
            for &(x, z, g) in &cols {
                if g.floor >= g.surface {
                    continue;
                }
                checked += 1;
                assert!(g.water.is_none(), "{name}: water in a crack at ({x}, {z})");
                assert!(
                    g.surface >= SEA_LEVEL + 12 && g.floor >= SEA_LEVEL + 4,
                    "{name}: ({x}, {z}) {g:?}"
                );
                for &(wx, wz) in &wet {
                    let d = (((wx - x).pow(2) + (wz - z).pow(2)) as f64).sqrt();
                    assert!(
                        d >= 16.0,
                        "{name}: a crack column ({x}, {z}) is {d} from water at ({wx}, {wz})"
                    );
                }
                let _ = &tile;
            }
        }
        eprintln!("{name}: {checked} crack columns checked, {near_river} of 40 cracks have water in their box");
        assert!(checked > 500);
    }
}

/// (e) The same column from its own question, from a small tile and from a
/// big one; and two chunks side by side agree with the block one by one.
#[test]
fn a_column_is_the_same_from_any_tile_and_chunks_agree() {
    let blocks = super::tests::test_blocks();
    for (name, gen) in worlds() {
        for c in widest(&gen, 6) {
            let m = c.points[c.points.len() / 2];
            let (mx, mz) = (m.x as i32, m.z as i32);
            let big = gen.tiled([mx - 300, mz - 300], [mx + 300, mz + 300]);
            for dz in -8..8 {
                for dx in -8..8 {
                    let (x, z) = (mx + dx, mz + dz);
                    let own = gen.column(x, z);
                    let small = gen.tiled([x - 3, z - 3], [x + 3, z + 3]);
                    assert_eq!(
                        own,
                        small.column(x, z),
                        "{name}: a small tile at ({x}, {z})"
                    );
                    assert_eq!(own, big.column(x, z), "{name}: a big tile at ({x}, {z})");
                }
            }
            // Two chunks side by side, at the floor, against the block rule.
            let floor = gen.column(mx, mz).top;
            let (cy, cz) = (floor.div_euclid(16), mz.div_euclid(16));
            for cx in [mx.div_euclid(16) - 1, mx.div_euclid(16)] {
                let origin = [cx * 16, cy * 16, cz * 16];
                let chunk = gen.generate(origin, 1, blocks);
                for lz in 0..16 {
                    for ly in 0..16 {
                        for lx in 0..16 {
                            let (x, y, z) = (origin[0] + lx, origin[1] + ly, origin[2] + lz);
                            assert_eq!(
                                chunk.get(lx as usize, ly as usize, lz as usize),
                                gen.terrain_block_at(x, y, z, blocks)
                                    .unwrap_or(BlockId::AIR),
                                "{name}: ({x}, {y}, {z})"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// (f) How much: sets per km2 and the share of columns in a crack, held
/// between bounds measured on flat dry land (a surface of 100).
#[test]
fn cracks_are_rare_and_cover_a_small_share() {
    for (name, gen) in worlds() {
        let all = Cracks::around(gen.seed(), 0, 0, 10_000);
        // 20 km x 20 km is 400 km2; a set is 1 to 3 cracks, with their side cracks and forks.
        let km2 = 400.0;
        let cracks = all.cracks().len() as f64;
        let sets = Cracks::sets_in(gen.seed(), [-10_000, -10_000], [10_000, 10_000]) as f64 / km2;
        let mut in_crack = std::collections::BTreeSet::new();
        for c in all.cracks() {
            let (lo, hi) = c.bounds();
            for z in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    if all.floor(x, z, 100, &|| f64::MAX) < 100 {
                        in_crack.insert((x, z));
                    }
                }
            }
        }
        let share = in_crack.len() as f64 / (km2 * 1.0e6);
        eprintln!(
            "{name}: {cracks} cracks in 400 km2, {sets:.2} sets a km2, {:.4}% of columns",
            share * 100.0
        );
        assert!((0.9..=1.3).contains(&sets), "{name}: {sets} sets a km2");
        assert!((0.0002..=0.004).contains(&share), "{name}: {share}");
    }
}

/// Where the cracks of the game's own world are (prints; for the pictures).
#[test]
#[ignore]
fn probe_cracks_of_the_games_world() {
    let gen = WorldGen::new(crate::world::DEFAULT_SEED);
    let all = Cracks::around(gen.seed(), 0, 0, 3000);
    for c in all.cracks() {
        let (w, d) = c.widest();
        let mid = c.points[c.points.len() / 2];
        let (a, b) = (c.points[0], c.points[c.points.len() - 1]);
        let s = gen.ground_at(mid.x as i32, mid.z as i32);
        let near = gen.river_near(mid.x as i32, mid.z as i32);
        eprintln!(
            "crack mid ({:.0}, {:.0}) half {w:.1} depth {d:.0} surface {} floor {} river {:.0} from ({:.0}, {:.0}) to ({:.0}, {:.0}) len {}",
            mid.x, mid.z, s.surface, s.floor, near.min(9999.0), a.x, a.z, b.x, b.z, c.points.len() * 12 - 12
        );
    }
}

/// Why a way out is missing (prints; a probe).
#[test]
#[ignore]
fn probe_the_way_out() {
    let (_, gen) = worlds().remove(0);
    for c in widest(&gen, 6) {
        let (tile, cols) = columns_of(&gen, &c);
        let g = |x: i32, z: i32| tile.ground_at(x, z);
        eprintln!(
            "crack with {} points, widest {:?}",
            c.points.len(),
            c.widest()
        );
        // The floor along the line: where the line passes, the floor and the surface.
        let line: Vec<String> = c
            .points
            .iter()
            .map(|p| {
                let a = g(p.x as i32, p.z as i32);
                format!("{}/{}", a.floor, a.surface)
            })
            .collect();
        eprintln!("  floor/surface at the corners: {}", line.join(" "));
        let _ = cols;
    }
}

/// No tree stands in a crack or beside one, on ground a tree grows on
/// elsewhere; and the far quads wider than 16 have no crack.
#[test]
fn no_tree_beside_a_crack_and_no_crack_in_the_far_quads() {
    let blocks = super::tests::tree_blocks();
    let (_, gen) = worlds().remove(0);
    let (mut elsewhere, mut beside) = (0u32, 0u32);
    for c in widest(&gen, 3) {
        let (tile, cols) = columns_of(&gen, &c);
        for &(x, z, g) in &cols {
            let ok = tile.tree_may_grow(x, z, g.surface, false, blocks);
            if g.floor < g.surface {
                assert!(!ok, "a tree may grow in the crack at ({x}, {z})");
            } else if tile.crack_near(x, z, 3) {
                assert!(!ok, "a tree may grow beside a crack at ({x}, {z})");
                beside += 1;
            } else {
                elsewhere += ok as u32;
            }
        }
        // The far quads (32 wide) leave the crack out.
        let m = c.points[c.points.len() / 2];
        let (mx, mz) = (m.x as i32, m.z as i32);
        let far = gen.lod(32, [mx - 64, mz - 64], [mx + 63, mz + 63]);
        for dz in -8..8 {
            for dx in -8..8 {
                let g = far.ground_at(mx + dx, mz + dz);
                assert_eq!(
                    g.floor,
                    g.surface,
                    "a crack in a far quad at ({}, {})",
                    mx + dx,
                    mz + dz
                );
            }
        }
    }
    assert!(
        elsewhere > 100 && beside > 100,
        "{elsewhere} trees may grow elsewhere, {beside} columns beside"
    );
}
