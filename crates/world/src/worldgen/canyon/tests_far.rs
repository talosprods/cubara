//! The far terrain over a canyon (§12.21.5): a far quad of map level 3 reads
//! the walls at its samples, a line's term only where its canyon is at least
//! half a quad across, rim to rim.

use super::ground::{ground_in, WIN};
use super::tests_walls::fixture;
use super::walls::SQUARE;
use super::*;
use crate::worldgen::SEA_LEVEL;

/// The quads of map level 3 wider than a tile.
const FAR: [i32; 4] = [32, 64, 128, 256];

/// How many quads a far patch's skirt hangs below its edge, at the least
/// (`far::PatchHeights::skirt`: `4.0 * quad + error_max`).
const SKIRT_QUADS: i32 = 4;

/// Lattice points round the record's points whose canyon is narrower than
/// `under` blocks, on the lifted land: where a width can change a winner.
fn narrow_points(f: &super::tests_walls::Fixture, under: f64, n: usize) -> Vec<[i32; 2]> {
    let (walls, c) = (f.walls(), f.canyon());
    let mut all = Vec::new();
    for (i, p) in walls.pieces().iter().enumerate() {
        for (k, q) in walls.points_of(p).iter().enumerate() {
            let (x, z) = (q.x.floor() as i32, q.z.floor() as i32);
            if walls.width_at(i as u32, k, 0.0) < under && c.lift_at(x, z) > 0 {
                all.push([x, z]);
            }
        }
    }
    assert!(!all.is_empty(), "no point narrower than {under}");
    let step = (all.len() / n).max(1);
    all.into_iter().step_by(step).take(n).collect()
}

#[test]
fn a_points_width_is_its_canyon_rim_to_rim() {
    // Every point of the record: its floor either side, and on each a wall at
    // the canyon's `s` up to the highest the lifted land stands over its
    // square of 256 (the maps' bound of the ground and the most `U * P` lifts
    // there), worked out again here.
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (walls, c) = (f.walls(), f.canyon());
        let (mut checked, mut trunk_least) = (0usize, f64::MAX);
        let mut deepest_dropped = [0.0f64; FAR.len()];
        for (i, p) in walls.pieces().iter().enumerate() {
            let mut widest = 0.0f64;
            for (k, q) in walls.points_of(p).iter().enumerate() {
                let a = [
                    (q.x.floor() as i32).div_euclid(SQUARE) * SQUARE,
                    (q.z.floor() as i32).div_euclid(SQUARE) * SQUARE,
                ];
                let b = [a[0] + SQUARE - 1, a[1] + SQUARE - 1];
                let lift = c.max_lift_in(a, b);
                let depth = if lift == 0 {
                    0.0
                } else {
                    (f64::from(f.maps.ground_bound(a, b).1 + lift) - q.l).max(0.0)
                };
                let want = 2.0 * (q.f + depth / (c.steep * 256.0));
                let got = walls.width_at(i as u32, k, 0.0);
                assert_eq!(got, want, "{kind:?}: piece {i} point {k}");
                widest = widest.max(want);
                // Where the land is lifted in full: at the front the trunk
                // runs in through a gully as narrow as its floor.
                if p.trunk && c.lift_at(q.x.floor() as i32, q.z.floor() as i32) == c.lift {
                    trunk_least = trunk_least.min(want);
                }
                // A line a quad drops is shallower than the quad's skirt
                // (`far::PatchHeights::skirt`, four quads and the patch's
                // error): the patch that keeps it and the one beside it that
                // drops it close on each other at any depth it can have.
                for (n, quad) in FAR.into_iter().enumerate() {
                    if want < f64::from(quad) / 2.0 {
                        let deep = depth / 256.0;
                        assert!(
                            deep < f64::from(SKIRT_QUADS * quad),
                            "{kind:?}: piece {i} point {k}: {deep} deep, dropped by a quad of {quad}"
                        );
                        deepest_dropped[n] = deepest_dropped[n].max(deep);
                    }
                }
                checked += 1;
            }
            assert_eq!(p.wmax, widest, "{kind:?}: piece {i}'s widest");
            // Between two points the width runs straight from one to the next.
            for k in 0..walls.points_of(p).len() - 1 {
                let (a, b) = (
                    walls.width_at(i as u32, k, 0.0),
                    walls.width_at(i as u32, k + 1, 0.0),
                );
                for t in [0.25, 0.5] {
                    let got = walls.width_at(i as u32, k, t);
                    assert!(
                        (got - (a + (b - a) * t)).abs() < 1e-9,
                        "{kind:?}: piece {i}, {t} of the way from point {k}: {got} between {a} and {b}"
                    );
                }
            }
        }
        eprintln!(
            "{kind:?}: {checked} points; the trunk at least {trunk_least:.0} across at the full lift; the deepest line dropped, by quad {FAR:?}: {deepest_dropped:.0?}"
        );
        assert!(checked > 1_000, "{kind:?}: {checked} points");
        // Where the land is lifted in full the trunk is kept by every quad of
        // map level 3.
        assert!(
            trunk_least >= f64::from(FAR[3]) / 2.0,
            "{kind:?}: the trunk {trunk_least} across"
        );
    }
}

#[test]
fn a_wide_winner_is_the_lowest_key_of_the_lines_wide_enough() {
    // At the lattice points round the walls, for each width a far quad of map
    // level 3 asks: the lowest key among the listed pieces that reach the
    // point and whose canyon is that wide at their point nearest it, ties to
    // the lower index, found here by looking at every one.
    let mut differ = [0usize; FAR.len()];
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let walls = f.walls();
        let mut checked = 0usize;
        let mut at = f.wall_points(4);
        at.extend(narrow_points(&f, f64::from(FAR[3]) / 2.0, 12));
        for [x0, z0] in at {
            let (x0, z0) = (x0.div_euclid(WIN) * WIN, z0.div_euclid(WIN) * WIN);
            for j in -12..=12 {
                for i in -12..=12 {
                    let (x, z) = (x0 + i * WIN, z0 + j * WIN);
                    let t = walls.tilt(x, z);
                    let plain = walls.winner(x, z);
                    for (n, q) in FAR.into_iter().enumerate() {
                        let w = f64::from(q) / 2.0;
                        let mut best: Option<(f64, u32)> = None;
                        for &p in walls.listed(x, z) {
                            let (near, at, along) = walls.near_at(p, f64::from(x), f64::from(z));
                            if near.d >= walls.pieces()[p as usize].reach
                                || walls.width_at(p, at, along) < w
                            {
                                continue;
                            }
                            let key = walls.key(&near, t);
                            if best.is_none_or(|(b, j)| key < b || (key == b && p < j)) {
                                best = Some((key, p));
                            }
                        }
                        let want = best.map(|(_, p)| p);
                        assert_eq!(
                            walls.winner_wide(x, z, w),
                            want,
                            "{kind:?}: at {x} {z}, {w} across"
                        );
                        differ[n] += usize::from(want != plain);
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 10_000, "{kind:?}: {checked} points");
    }
    eprintln!("lattice points whose winner a width changes, by quad {FAR:?}: {differ:?}");
    // (A quad of 32 drops no line: a line's floor alone, its channel and
    // banks either side, is 20 blocks across.)
    assert_eq!(differ[0], 0, "a quad of 32 drops a line");
    assert!(
        differ[1..].iter().all(|n| *n > 100),
        "a width changes no winner: {differ:?}"
    );
}

#[test]
fn a_far_quad_reads_the_walls_where_its_canyon_is_half_a_quad_across() {
    // A far quad of map level 3 asks a column the rule with the winners wide
    // enough for it, found for the column alone: what `ground_in` gives with
    // them, over the far generator's own ground. Against the rule with every
    // line (a tile's, over the same ground): the same where no line is too
    // narrow, and where one falls away the ground stands higher, but for the
    // winners' rare steps (a column whose corners' winners miss a lower term,
    // §12.21.4).
    let mut count = [[0usize; 3]; FAR.len()];
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let (gen, walls, c) = (f.gen(), f.walls(), f.canyon());
        let mut at = f.wall_points(4);
        at.extend(f.floor_points(2));
        at.extend(narrow_points(&f, f64::from(FAR[3]) / 2.0, 12));
        for [x, z] in at {
            for (n, q) in FAR.into_iter().enumerate() {
                let (min, max) = ([x - 96, z - 96], [x + 96, z + 96]);
                let far = gen.lod(q, min, max);
                let w = f64::from(q) / 2.0;
                for zz in (min[1]..=max[1]).step_by(3) {
                    for xx in (min[0]..=max[0]).step_by(3) {
                        let g = f.g(xx, zz);
                        let lift = c.lift_at(xx, zz);
                        let mut wide = |px, pz| walls.winner_wide(px, pz, w);
                        let shaped = ground_in(lift, Some(&walls), &mut wide, g, xx, zz);
                        let (ground, cover) = (shaped.ground, shaped.cover);
                        assert_eq!(
                            far.surface_cover(xx, zz),
                            (SEA_LEVEL + ground.div_euclid(256), cover),
                            "{kind:?}: quad of {q} at {xx} {zz}"
                        );
                        let mut every = |px, pz| walls.winner(px, pz);
                        let all = ground_in(lift, Some(&walls), &mut every, g, xx, zz).ground;
                        count[n][match ground.cmp(&all) {
                            std::cmp::Ordering::Equal => 0,
                            std::cmp::Ordering::Greater => 1,
                            std::cmp::Ordering::Less => 2,
                        }] += 1;
                    }
                }
            }
        }
    }
    eprintln!(
        "columns round the walls, by quad {FAR:?}, [as with every line, higher, lower]: {count:?}"
    );
    for (n, [same, higher, lower]) in count.into_iter().enumerate() {
        let q = FAR[n];
        assert!(same > 10_000, "quad of {q}: {same} as with every line");
        // A quad of 32 drops no line (a floor alone is 20 across); one of 64
        // only a brook's floor where the land is hardly lifted, at the front.
        match n {
            0 => assert_eq!(higher, 0, "quad of {q}"),
            1 => {}
            _ => assert!(higher > 500, "quad of {q}: {higher} higher"),
        }
        assert!(lower * 500 <= same + higher, "quad of {q}: {lower} lower");
    }
}

#[test]
fn a_far_patch_stands_on_a_canyons_floor() {
    // The far terrain itself (`far::generate`): the quad over the trunk, where
    // the land is lifted by half the lift or more, stands well under the
    // lifted land. With the lift alone, as a quad wider than a tile read the
    // canyons until §12.21.11's 4, it stood on it. Every width of map level 3
    // on the wide canyon's floor, which is wider than a quad of 256; the two
    // narrowest in the narrow one, which a wider quad holds rim to rim.
    use crate::far::{self, PatchKey, PATCH_QUADS, TOPS_SIDE};
    let mut looked = 0;
    for (kind, quads, share) in [(Kind::Wide, &FAR[..], 2), (Kind::Narrow, &FAR[..2], 4)] {
        let f = fixture(kind);
        let (gen, c) = (f.gen(), f.canyon());
        for [x, z] in f.floor_points(3) {
            for &q in quads {
                let key = PatchKey::containing(q.trailing_zeros(), i64::from(x), i64::from(z));
                assert_eq!(key.quad(), i64::from(q));
                far::prepare(&gen, key);
                let patch = far::generate(&gen, key);
                let [ox, oz] = key.origin();
                let (i, j) = (
                    (i64::from(x) - ox).div_euclid(i64::from(q)) as usize,
                    (i64::from(z) - oz).div_euclid(i64::from(q)) as usize,
                );
                assert!(i < PATCH_QUADS && j < PATCH_QUADS);
                let top = patch.tops[(j + 1) * TOPS_SIDE + i + 1];
                // The lifted land at the quad's middle.
                let (mx, mz) = (
                    (ox + i as i64 * i64::from(q)) as i32 + q / 2,
                    (oz + j as i64 * i64::from(q)) as i32 + q / 2,
                );
                let lift = c.lift_at(mx, mz);
                let plateau = SEA_LEVEL + (f.g(mx, mz) + lift).div_euclid(256);
                assert!(
                    top < plateau - lift / 256 / share,
                    "{kind:?}: the quad of {q} over the trunk at {x} {z} stands at {top}, the lifted land at {plateau}, lifted {}",
                    lift / 256
                );
                looked += 1;
            }
        }
    }
    assert_eq!(looked, 3 * 4 + 3 * 2);
}

/// **A far patch over a canyon wears the rock's colours** (§12.21.9): every
/// face that shows stone on land a canyon lifts wears the colour level 0's
/// blocks wear there -- a top its top block's at the tilt of its quad, a wall
/// one layer's from its foot to its top at the tilt of the land it stands on,
/// the lower quad's -- and the walls show several colours. Where the higher
/// quad's middle lies behind the rim, beyond the canyon's pieces, its own tilt
/// would give other colours: that happens in these patches. The cut loses none of a wall, and the same patch of a world
/// without canyons has no rock at all.
#[test]
fn a_far_patch_wears_the_rocks_colours() {
    use crate::far::{self, FaceDir, PatchKey};
    use crate::worldgen::map::maps::Maps;
    use crate::worldgen::map::rock::Stack;
    use crate::worldgen::{rock_height, WorldGen, CONTINENT_SEED_MIX};
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture(kind);
        let gen = f.gen();
        let plain = WorldGen::with_maps(4000 ^ CONTINENT_SEED_MIX, Maps::new(4000));
        let stack = Stack::new(f.maps.seed(), false);
        let (mut rock_faces, mut blocks) = (0, 0u64);
        let mut other_at_own_tilt = 0;
        let mut seen = [false; cubara_voxel::rock::COLOURS];
        for [x, z] in f.wall_points(2) {
            for q in [32i32, 128] {
                let key = PatchKey::containing(q.trailing_zeros(), i64::from(x), i64::from(z));
                far::prepare(&gen, key);
                let patch = far::generate(&gen, key);
                // A quad's rock is tilted as at its middle column.
                let [ox, oz] = key.origin();
                let tilt_at = |i: i32, j: i32| {
                    let middle = |o: i64, k: i32| (o + i64::from(k * q)) as i32 + q / 2;
                    gen.rock_tilt(middle(ox, i), middle(oz, j))
                };
                for face in &patch.faces {
                    // The quad a face is of -- a wall's is the higher one --
                    // and the quad on a wall's other side.
                    let (i, j) = (i32::from(face.i0), i32::from(face.j0));
                    let ((i, j), other) = match face.dir {
                        FaceDir::Top => ((i, j), None),
                        FaceDir::PosX => ((i - 1, j), Some((i, j))),
                        FaceDir::NegX => ((i, j), Some((i - 1, j))),
                        FaceDir::PosZ => ((i, j - 1), Some((i, j))),
                        FaceDir::NegZ => ((i, j), Some((i, j - 1))),
                    };
                    let stone = u32::from(face.mix[0]) + u32::from(face.mix[1]) < 255;
                    let Some(own) = tilt_at(i, j).filter(|_| stone && !face.water) else {
                        assert_eq!(face.rock, 0, "{kind:?}: {face:?}");
                        continue;
                    };
                    let tilt = other
                        .filter(|&(oi, oj)| patch.stands(oi, oj).0 < patch.stands(i, j).0)
                        .and_then(|(oi, oj)| tilt_at(oi, oj))
                        .unwrap_or(own);
                    let colour = |tilt, y| stack.colour_at(rock_height(y) - tilt) as u8 + 1;
                    let wears = |y: i32| colour(tilt, y);
                    let foot = face.top - face.rise as i32;
                    for y in foot.min(face.top - 1)..face.top {
                        assert_eq!(face.rock, wears(y), "{kind:?}: block {y} of {face:?}");
                        blocks += 1;
                        other_at_own_tilt += u32::from(colour(own, y) != wears(y));
                    }
                    rock_faces += 1;
                    seen[face.rock as usize - 1] = true;
                }
                // The cut loses none of a wall.
                let area = |faces: &[far::Face]| -> u64 {
                    faces
                        .iter()
                        .filter(|f| f.dir != FaceDir::Top)
                        .map(|f| u64::from(f.rise) * u64::from((f.i1 - f.i0).max(f.j1 - f.j0)))
                        .sum()
                };
                let uncut = far::mesh(key, &patch.tops, &patch.water, &patch.ground);
                assert_eq!(area(&patch.faces), area(&uncut), "{kind:?}: quads of {q}");
                // Without canyons: no rock.
                far::prepare(&plain, key);
                let flat = far::generate(&plain, key);
                assert!(flat.tilts.is_empty());
                assert!(flat.faces.iter().all(|f| f.rock == 0));
            }
        }
        let colours = seen.iter().filter(|s| **s).count();
        eprintln!("{kind:?}: {rock_faces} faces of rock over {blocks} blocks, {colours} colours");
        eprintln!(
            "{kind:?}: {other_at_own_tilt} blocks of another colour at the higher quad's tilt"
        );
        assert!(rock_faces > 500, "{kind:?}: {rock_faces} faces of rock");
        // On plain land the rock is level; across a range the folds tilt it.
        assert!(
            kind == Kind::Wide || other_at_own_tilt > 100,
            "a test of nothing"
        );
        assert!(colours >= 4, "{kind:?}: {colours} colours in the far walls");
    }
}

#[test]
fn a_canyons_patches_have_room_for_their_faces() {
    // A wall of rock is one face a layer (`far::mesh_rock`), so a patch over a
    // canyon has more faces than one of a top a quad and a wall a line. The
    // renderer refuses a patch over `far::PATCH_MAX_FACES`: the game would
    // stop. Every width of a far quad, over the walls and the floor of both
    // test canyons, stays under half of it, and some patch goes over the most
    // a patch without rock can have (or this looks at the wrong land).
    use crate::far::{self, PATCH_MAX_FACES, PATCH_QUADS};
    let plain = PATCH_QUADS * PATCH_QUADS + 2 * (PATCH_QUADS + 1) * PATCH_QUADS;
    let mut most = (0usize, String::new());
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture(kind);
        let gen = f.gen();
        let mut points = f.wall_points(12);
        points.extend(f.floor_points(4));
        for level in 2..=8u32 {
            let size = (PATCH_QUADS as i32) << level;
            let mut keys: Vec<_> = points
                .iter()
                .map(|p| (p[0].div_euclid(size), p[1].div_euclid(size)))
                .collect();
            keys.sort_unstable();
            keys.dedup();
            for (x, z) in keys {
                let key = far::PatchKey { level, x, z };
                let faces = far::generate(&gen, key).faces.len();
                if faces > most.0 {
                    most = (faces, format!("{kind:?} {key:?}"));
                }
            }
        }
    }
    println!("the most faces of a patch: {} at {}", most.0, most.1);
    assert!(
        most.0 > plain,
        "no patch over a wall has more than {plain}: {most:?}"
    );
    assert!(2 * most.0 <= PATCH_MAX_FACES, "{most:?}");
}

/// **A far patch makes nothing the list did not, and the ring round it is what
/// its neighbours draw**: with a canyon anywhere in or beside it, at every
/// width of quad from 32 on. A column read outside the patch's area is answered
/// alone, with the canyon's whole walls: for quads of 512 and wider, which read
/// the lift alone, that is another height than the neighbour's, and each made
/// a canyon's walls and a hundred regions of land, hundreds of kilometres off.
#[test]
fn a_far_patch_reads_nothing_outside_its_area() {
    use crate::far::{self, PatchKey, PATCH_QUADS};
    const N: i32 = PATCH_QUADS as i32;
    // Laid out as the tops, the ring with them; empty where no quad has rock.
    let tilt_at = |p: &far::PatchHeights, i: i32, j: i32| {
        let at = (j + 1) * (N + 2) + (i + 1);
        p.tilts.get(at as usize).copied().flatten()
    };
    let f = fixture(Kind::Wide);
    let gen = f.gen();
    let maps = gen.maps();
    let (min, max) = f.canyon().lifted_area();
    let mut tilted = 0;
    for level in [5, 8, 9, 10, 11, 12] {
        let mut ring = 0;
        let (lo, hi) = (
            PatchKey::containing(level, i64::from(min[0]), i64::from(min[1])),
            PatchKey::containing(level, i64::from(max[0]), i64::from(max[1])),
        );
        // The patches over the canyon's west and north edges and those beside
        // them, where the canyon is in a patch's margin alone; for the fine
        // levels a few of the many.
        let xs = (lo.x - 1..=hi.x + 1).take(4);
        for (x, z) in xs.flat_map(|x| (lo.z - 1..=hi.z + 1).take(3).map(move |z| (x, z))) {
            let [key, east] = [x, x + 1].map(|x| PatchKey::new(level, x, z));
            let [patch, beside] = [key, east].map(|key| {
                far::prepare(&gen, key);
                let before = maps.made_by_others();
                let patch = far::generate(&gen, key);
                assert_eq!(maps.made_by_others(), before, "{key:?} made land or walls");
                patch
            });
            for j in 0..N {
                assert_eq!(patch.top(N, j), beside.top(0, j), "{key:?}, row {j}");
                assert_eq!(beside.top(-1, j), patch.top(N - 1, j), "{key:?}, row {j}");
                // And the rock's tilt with it: the wall between the two wears
                // the lower one's, whichever patch draws it.
                let ([a, a_ring], [b, b_ring]) = (
                    [tilt_at(&patch, N - 1, j), tilt_at(&patch, N, j)],
                    [tilt_at(&beside, 0, j), tilt_at(&beside, -1, j)],
                );
                assert_eq!((a, b), (b_ring, a_ring), "{key:?}, row {j}");
                tilted += usize::from(a.is_some_and(|t| t != 0));
                ring += 2;
            }
        }
        assert!(ring > 0, "level {level}");
    }
    assert!(tilted > 0, "no canyon's rock on any edge");
}
