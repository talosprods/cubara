//! Places for the tests to stand on, **found by rule from the generator**, never
//! written down as coordinates: the maps put the sea, the mountains and the
//! cliffs wherever the seed says, so a test that wants dry land, a steep
//! flank or a coast asks for one and gets the nearest to the origin, in a fixed
//! order (rings of a lattice outward), the same on every machine.

use super::{WorldGen, SEA_LEVEL};

/// Columns of the lattice `step` blocks apart, in rings out from the origin
/// (up to `rings`), each ring in a fixed order.
pub(crate) fn rings(step: i32, rings: i32) -> impl Iterator<Item = (i32, i32)> {
    (0..=rings).flat_map(move |r| {
        (-r..=r).flat_map(move |k| {
            let cells = if r == 0 {
                vec![(0, 0)]
            } else {
                vec![(k, -r), (k, r), (-r, k), (r, k)]
            };
            cells
                .into_iter()
                .map(move |(i, j)| (i * step, j * step))
                .collect::<Vec<_>>()
        })
    })
}

/// How much the ground varies within 64 blocks of a column: the highest and
/// lowest of a 5 x 5 lattice of 16, apart.
pub(crate) fn relief(gen: &WorldGen, x: i32, z: i32) -> i32 {
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for dz in (-32..=32).step_by(16) {
        for dx in (-32..=32).step_by(16) {
            let h = gen.surface_height(x + dx, z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    hi - lo
}

/// Whether a column and the ground round it (a 64-block lattice of 9) is dry
/// land, `margin` above the sea.
pub(crate) fn is_inland(gen: &WorldGen, x: i32, z: i32, margin: i32) -> bool {
    (-64..=64).step_by(64).all(|dz| {
        (-64..=64)
            .step_by(64)
            .all(|dx| gen.surface_height(x + dx, z + dz) >= SEA_LEVEL + margin)
    })
}

/// The dry land nearest the origin that lies inland (a lattice of 64 blocks):
/// where a test that wants "ordinary ground" stands.
pub(crate) fn dry_land(gen: &WorldGen) -> (i32, i32) {
    rings(64, 4000)
        .find(|&(x, z)| is_inland(gen, x, z, 6))
        .expect("the seed has dry land")
}

/// The first place, nearest the origin on a lattice of `step`, whose ground
/// varies by at least `relief` within 64 blocks and which lies inland.
pub(crate) fn steep_place(gen: &WorldGen, step: i32, min_relief: i32) -> Option<(i32, i32)> {
    rings(step, 20_000 / step.max(1))
        .find(|&(x, z)| is_inland(gen, x, z, 6) && relief(gen, x, z) >= min_relief)
}

/// A coast, found by rule: the first column, nearest the origin on a lattice
/// of 64, whose ground stands 0 to 3 blocks over the sea and which has open
/// sea `reach` blocks off one way along an axis and dry land `reach` off the
/// opposite way. What a test of water at the shore stands on.
pub(crate) fn coast(gen: &WorldGen, reach: i32) -> (i32, i32) {
    rings(64, 4000)
        .find(|&(x, z)| {
            let h = gen.surface_height(x, z);
            (SEA_LEVEL..=SEA_LEVEL + 3).contains(&h)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| {
                    gen.surface_height(x + dx * reach, z + dz * reach) < SEA_LEVEL - 2
                        && gen.surface_height(x - dx * reach, z - dz * reach) > SEA_LEVEL + 3
                })
        })
        .expect("the seed has a coast")
}

/// A line of `columns` columns along z, at an `x` that is a multiple of 16,
/// that crosses a coast: the nearest to the origin on a lattice of 128 where
/// at least 100 of them are open sea (a body of water to tell the far water
/// from the voxels' by) and at least 400 are dry land. Returns `(x, z0)`.
pub(crate) fn coast_line(gen: &WorldGen, columns: i32) -> (i32, i32) {
    rings(128, 200)
        .map(|(x, z)| (x.div_euclid(16) * 16, z - columns / 2))
        .find(|&(x, z0)| {
            let (mut sea, mut dry) = (0, 0);
            for z in (z0..z0 + columns).step_by(4) {
                let h = gen.surface_height(x, z);
                sea += (h < SEA_LEVEL - 3) as i32 * 4;
                dry += (h > SEA_LEVEL + 3) as i32 * 4;
            }
            sea >= 100 && dry >= 400
        })
        .expect("the seed has a coast to cross")
}

/// The first column, nearest the origin on a lattice of `step`, with a step
/// of at least `min_step` blocks to the column beside it: a cliff. `None`
/// where the ground has none within `rings` rings (the game's, without rock).
pub(crate) fn cliff(
    gen: &WorldGen,
    step: i32,
    rings_out: i32,
    min_step: i32,
) -> Option<(i32, i32)> {
    rings(step, rings_out).find(|&(x, z)| {
        let h = gen.surface_height(x, z);
        // Dry round it for the 16-block windows the tests count in (a cliff
        // on a coast is not inland, which a 64-block rule would ask).
        (-16..=16).step_by(8).all(|dz| {
            (-16..=16)
                .step_by(8)
                .all(|dx| gen.surface_height(x + dx, z + dz) > SEA_LEVEL + 6)
        }) && ((gen.surface_height(x + 1, z) - h).abs() >= min_step
            || (gen.surface_height(x, z + 1) - h).abs() >= min_step)
    })
}

/// The `n` highest summits on a lattice of 64 within 9.6 km: columns higher
/// than the eight round them at 64, inland, highest first. Where a cell
/// holds a summit (a coarse cell's top rule) is found only on such ground.
pub(crate) fn peaks(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let h = |x: i32, z: i32| gen.surface_height(x, z);
    let mut found: Vec<(i32, i32, i32)> = rings(64, 150)
        .filter(|&(x, z)| {
            (-1..=1).all(|dz| {
                (-1..=1).all(|dx| (dx, dz) == (0, 0) || h(x + dx * 64, z + dz * 64) < h(x, z))
            }) && is_inland(gen, x, z, 6)
        })
        .map(|(x, z)| (h(x, z), x, z))
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.into_iter().take(n).map(|(_, x, z)| (x, z)).collect()
}

/// The first `n` places in a wide crack, **found by rule**: the cracks of the
/// sets near the origin ([`super::cracks::Cracks::around`]; no scan of
/// columns), the widest first, and along each the points of its line whose
/// column and eight round it (one block off) are all in the crack, its sky
/// seeing a floor under the surface. What the tests of a pit's walls and
/// floors stand on.
pub(crate) fn pits(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let pit = |x: i32, z: i32| {
        let c = gen.column(x, z);
        c.top < c.surface
    };
    let cracks = super::cracks::Cracks::around(gen.seed(), 0, 0, 8000);
    let mut lines: Vec<_> = cracks.cracks().iter().collect();
    lines.sort_by(|a, b| b.widest().0.total_cmp(&a.widest().0));
    lines
        .into_iter()
        // Along each line, every few blocks, not only at its corners.
        .flat_map(|c| {
            c.points.windows(2).flat_map(|w| {
                (0..4).map(move |k| {
                    let t = f64::from(k) / 4.0;
                    (
                        (w[0].x + (w[1].x - w[0].x) * t).floor() as i32,
                        (w[0].z + (w[1].z - w[0].z) * t).floor() as i32,
                    )
                })
            })
        })
        // (Cracks are dry land by rule: no inland test.)
        .filter(|&(x, z)| (-1..=1).all(|dz| (-1..=1).all(|dx| pit(x + dx, z + dz))))
        .take(n)
        .collect()
}

/// Where the land is cut by the most cracks: the middle of the window of 1,024
/// blocks (centred on the middle of one of the 12 widest dry cracks within 6 km of
/// the origin) that holds the most columns in a crack, found by rule from the
/// cracks' own lines. What the tests that used to stand on pitted mountains
/// stand on.
pub(crate) fn cracked(gen: &WorldGen) -> (i32, i32) {
    const SPAN: i32 = 1024;
    let all = super::cracks::Cracks::around(gen.seed(), 0, 0, 6000);
    let mut lines: Vec<_> = all.cracks().iter().collect();
    lines.sort_by(|a, b| b.widest().0.total_cmp(&a.widest().0));
    // Dry for 2,048 blocks round (the far tests count tops over a window that
    // wide, and a sea floor wears soil): a lattice of 32 over it.
    let dry = |c: &&super::cracks::Crack| {
        let p = c.points[c.points.len() / 2];
        let (cx, cz) = (p.x as i32, p.z as i32);
        (-1024..=1024).step_by(64).all(|dz| {
            (-1024..=1024)
                .step_by(64)
                .all(|dx| gen.surface_height(cx + dx, cz + dz) >= SEA_LEVEL + 10)
        })
    };
    lines
        .into_iter()
        .filter(dry)
        .take(12)
        .map(|c| {
            let p = c.points[c.points.len() / 2];
            let (cx, cz) = (p.x as i32, p.z as i32);
            let (lo, hi) = (
                [cx - SPAN / 2, cz - SPAN / 2],
                [cx + SPAN / 2 - 1, cz + SPAN / 2 - 1],
            );
            let here = super::cracks::Cracks::over(gen.seed(), lo, hi);
            let mut columns = std::collections::BTreeSet::new();
            for c in here.cracks() {
                let (blo, bhi) = c.bounds();
                for z in blo[1].max(lo[1])..=bhi[1].min(hi[1]) {
                    for x in blo[0].max(lo[0])..=bhi[0].min(hi[0]) {
                        if here.floor(x, z, 100, &|| f64::MAX) < 100 {
                            columns.insert((x, z));
                        }
                    }
                }
            }
            (columns.len(), cx, cz)
        })
        .max()
        .map(|(_, x, z)| (x, z))
        .expect("a crack on dry land within 6 km")
}

/// The ground the tests of coarse risers stand on: a cliff where the world
/// has one, else the steepest slope that has 40, 20 or 10 blocks of relief
/// within 64.
pub(crate) fn mountain(gen: &WorldGen) -> (i32, i32) {
    // Dry for 96 blocks each way: the windows of nodes the tests count in are
    // up to 128 wide, and a seabed's top is soil by the owner's rule.
    let dry = |x: i32, z: i32| {
        (-96..=96).step_by(32).all(|dz| {
            (-96..=96)
                .step_by(32)
                .all(|dx| gen.surface_height(x + dx, z + dz) > SEA_LEVEL + 6)
        })
    };
    cliff(gen, 32, 250, 5)
        .or_else(|| {
            [40, 20, 10].into_iter().find_map(|min| {
                rings(128, 150).find(|&(x, z)| dry(x, z) && relief(gen, x, z) >= min)
            })
        })
        .expect("ground that rises")
}

/// The two eyes of the acceptance tour, found by rule: on the highest peak
/// near the origin (`peaks`), and at the foot of the steepest face beside it
/// (the lowest column within 40 blocks of the most uneven place within 800 of
/// the peak, on a lattice of 32). Eye height is the ground's and 1.62.
pub(crate) fn tour_eyes(gen: &WorldGen) -> [[f32; 3]; 2] {
    let (px, pz) = peaks(gen, 1)[0];
    let steepest = rings(32, 25)
        .map(|(dx, dz)| (px + dx, pz + dz))
        .filter(|&(x, z)| is_inland(gen, x, z, 6))
        .max_by_key(|&(x, z)| relief(gen, x, z))
        .expect("ground beside the peak");
    let foot = (-40..=40)
        .step_by(8)
        .flat_map(|dz| {
            (-40..=40)
                .step_by(8)
                .map(move |dx| (steepest.0 + dx, steepest.1 + dz))
        })
        .min_by_key(|&(x, z)| gen.surface_height(x, z))
        .expect("a foot");
    let eye = |(x, z): (i32, i32)| {
        [
            x as f32 + 0.5,
            gen.surface_height(x, z) as f32 + 1.62,
            z as f32 + 0.5,
        ]
    };
    [eye((px, pz)), eye(foot)]
}

/// A crack's floor at the top row of a level-0 node whose chunk row is even (so
/// that its level-1 parent has it in its lower half, as the low flight's
/// does): five columns in a row along x at one `z`, whose floor is `y`
/// with `y % 32 == 15` and whose sky sees that floor (a crack under an open
/// sky). Found by rule: along the widest cracks near the origin
/// ([`pits`]'s), the first that has one. Returns `(x0, y, z)` for the columns
/// `x0..x0 + 5`.
pub(crate) fn pit_floor(gen: &WorldGen) -> Option<(i32, i32, i32)> {
    let cracks = super::cracks::Cracks::around(gen.seed(), 0, 0, 8000);
    let mut lines: Vec<_> = cracks.cracks().iter().collect();
    lines.sort_by(|a, b| b.widest().0.total_cmp(&a.widest().0));
    for c in lines.into_iter().filter(|c| c.widest().0 >= 1.5) {
        let (lo, hi) = c.bounds();
        let tile = gen.tiled(lo, hi);
        for z in lo[1]..=hi[1] {
            for x0 in lo[0]..=hi[0] - 4 {
                let first = tile.column(x0, z);
                let y = first.top;
                // In one chunk, an even one along x and an odd one along z:
                // the low flight's floor was in chunk (22, 0, 5).
                let (cx, cz) = (x0.div_euclid(16), z.div_euclid(16));
                if first.top >= first.surface
                    || y.rem_euclid(32) != 15
                    || x0.rem_euclid(16) > 11
                    || cx.rem_euclid(2) != 0
                    || cz.rem_euclid(2) != 1
                {
                    continue;
                }
                if (1..5).all(|k| {
                    let c = tile.column(x0 + k, z);
                    c.top == y && c.top < c.surface
                }) {
                    return Some((x0, y, z));
                }
            }
        }
    }
    None
}

#[cfg(test)]
/// A stretch of river at least `2 * min_half_width` across, found by rule: the
/// nearest to the origin on a lattice of 1,024 blocks (squares of 1,024 asked of
/// the query), as the points of its line, every one a wet point of that width,
/// in order along the line, `None` if no square within `rings` has one.
pub(crate) fn wide_river(
    gen: &WorldGen,
    min_half_width: f32,
    rings_out: i32,
) -> Option<Vec<[f64; 2]>> {
    use super::hydro::{Hydro, Near};
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    for (x, z) in rings(1024, rings_out) {
        hydro.near_area(
            [f64::from(x), f64::from(z)],
            [f64::from(x + 1024), f64::from(z + 1024)],
            0,
            &mut near,
        );
        for (_, pts) in near.pieces() {
            let run: Vec<[f64; 2]> = pts
                .iter()
                .take_while(|p| p.state == 1 && p.half_width >= min_half_width)
                .map(|p| [p.x, p.z])
                .collect();
            if run.len() >= 6 {
                return Some(run);
            }
        }
    }
    None
}

#[cfg(test)]
mod probe {
    use super::*;
    #[test]
    #[ignore]
    fn probe_continent() {
        let seed = crate::worldgen::tests::DEFAULT_TEST_SEED;
        let blocks = crate::worldgen::tests::tree_blocks();
        let mut kept: Vec<(i32, u64, i32, i32, i32, i32, bool)> = vec![];
        let (mut dry, mut gentle, mut nopit, mut high) = (0, 0, 0, 0);
        let n: u64 = std::env::var("CONTINENTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let first: u64 = std::env::var("FIRST")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        for k in first..first + n {
            let mix = if k == 0 {
                0
            } else {
                let mut z = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            };
            let maps = crate::worldgen::map::maps::Maps::new(seed ^ mix);
            let gen = WorldGen::with_maps(seed ^ mix, maps);
            let h0 = gen.surface_height(0, 0);
            if h0 <= SEA_LEVEL + 2 {
                continue;
            }
            dry += 1;
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            for dz in (-128..=128).step_by(32) {
                for dx in (-128..=128).step_by(32) {
                    let h = gen.surface_height(dx, dz);
                    lo = lo.min(h);
                    hi = hi.max(h);
                }
            }
            let nopit_here = (-32..=32).step_by(8).all(|dz| {
                (-32..=32).step_by(8).all(|dx| {
                    let c = gen.column(dx, dz);
                    c.top == c.surface
                })
            });
            gentle += (hi - lo <= 16) as i32;
            nopit += nopit_here as i32;
            if hi - lo > 40 {
                continue;
            }
            let (mut sea, mut tall) = (f64::MAX, i32::MIN);
            for (x, z) in rings(500, 50) {
                let h = gen.surface_height(x, z);
                let d = ((x as f64) * (x as f64) + (z as f64) * (z as f64)).sqrt();
                if h < SEA_LEVEL {
                    sea = sea.min(d);
                }
                tall = tall.max(h - h0);
            }
            high += (tall >= 600) as i32;
            let trees = (-6..=6)
                .flat_map(|cz| (-6..=6).map(move |cx| (cx, cz)))
                .filter(|&(cx, cz)| gen.tree_site(cx, cz, blocks).is_some())
                .count() as i32;
            kept.push((hi - lo, mix, h0, sea as i32, tall, trees, nopit_here));
        }
        kept.sort();
        eprintln!("of {n} mixes from {first}: dry {dry}, relief <= 16 {gentle}, no pit {nopit}; kept (relief <= 40) {}, with mountains {high}", kept.len());
        for (relief, mix, h0, sea, tall, trees, nopit) in kept.iter().take(14) {
            eprintln!("mix {mix:#018x}: relief in 256 {relief}, start {h0}, sea {sea}, highest {tall} over, trees in 169 chunks {trees}, no pit {nopit}");
        }
    }

    #[test]
    #[ignore]
    fn probe_window() {
        let gen = WorldGen::new(crate::worldgen::tests::DEFAULT_TEST_SEED);
        let (mx, mz) = mountain(&gen);
        let (ox, oz) = (mx.div_euclid(32) * 32, mz.div_euclid(32) * 32);
        let (mut lo, mut hi, mut steps) = (i32::MAX, i32::MIN, 0);
        for z in oz..oz + 32 {
            for x in ox..ox + 32 {
                let h = gen.surface_height(x, z);
                lo = lo.min(h);
                hi = hi.max(h);
                steps += (gen.surface_height(x + 1, z) != h) as i32;
            }
        }
        eprintln!("mountain {mx},{mz}; window {ox},{oz}: heights {lo}..{hi}, {steps} columns with a step along x; relief {}", relief(&gen, mx, mz));
        let row: Vec<i32> = (0..40)
            .map(|k| gen.surface_height(ox + k * 2, oz))
            .collect();
        eprintln!("a row every 2 blocks: {row:?}");
    }

    #[test]
    #[ignore]
    fn probe_cliffs() {
        for seed in [42u64, 0x5EED, 7, 0x005E_ED00_00C0_FFEE] {
            let gen = WorldGen::with_maps(seed, crate::worldgen::map::maps::Maps::with_rock(seed));
            let (mut all, mut inland, mut dry, mut first) = (0, 0, 0, None);
            for (x, z) in rings(16, 400) {
                let h = gen.surface_height(x, z);
                let d = (gen.surface_height(x + 1, z) - h).abs();
                if d >= 5 {
                    all += 1;
                    if h > SEA_LEVEL + 6 {
                        dry += 1;
                        first.get_or_insert((x, z, d, h));
                    }
                    if is_inland(&gen, x, z, 6) {
                        inland += 1;
                    }
                }
            }
            eprintln!("seed {seed:#x}: steps>=5 on lattice 16 within 6.4 km: {all}, on dry ground {dry}, inland-6 {inland}; first dry {first:?}");
        }
    }
}

/// A place a river runs by, found by rule: the first column, nearest the origin
/// on a lattice of 128, within `reach` blocks of a wet line of map level 3 whose
/// bed is at least 4 blocks over the sea. Where a test of rivers stands.
pub(crate) fn river(gen: &WorldGen, reach: f64) -> Option<(i32, i32)> {
    let hydro = super::hydro::Hydro::new(gen.maps().clone());
    let mut near = super::hydro::Near::default();
    rings(128, 80).find(|&(x, z)| {
        hydro
            .nearest_river(f64::from(x), f64::from(z), reach, &mut near)
            .is_some()
            && gen.surface_height(x, z) >= SEA_LEVEL + 4
    })
}

/// A stretch of river at least `2 * min_half_width` across, found by rule: the
/// nearest to the origin on a lattice of 1,024 blocks (squares of 1,024 asked of
/// the query), as the points of its line, every one a wet point of that width,
/// in order along the line, `None` if no square within `rings` has one.
pub(crate) fn wide_river(
    gen: &WorldGen,
    min_half_width: f32,
    rings_out: i32,
) -> Option<Vec<[f64; 2]>> {
    use super::hydro::{Hydro, Near};
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    for (x, z) in rings(1024, rings_out) {
        hydro.near_area(
            [f64::from(x), f64::from(z)],
            [f64::from(x + 1024), f64::from(z + 1024)],
            0,
            &mut near,
        );
        for (_, pts) in near.pieces() {
            let run: Vec<[f64; 2]> = pts
                .iter()
                .take_while(|p| p.state == 1 && p.half_width >= min_half_width)
                .map(|p| [p.x, p.z])
                .collect();
            if run.len() >= 6 {
                return Some(run);
            }
        }
    }
    None
}
