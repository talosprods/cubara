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
                        let (ground, cover) = ground_in(lift, Some(&walls), &mut wide, g, xx, zz);
                        assert_eq!(
                            far.surface_cover(xx, zz),
                            (SEA_LEVEL + ground.div_euclid(256), cover),
                            "{kind:?}: quad of {q} at {xx} {zz}"
                        );
                        let mut every = |px, pz| walls.winner(px, pz);
                        let (all, _) = ground_in(lift, Some(&walls), &mut every, g, xx, zz);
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
