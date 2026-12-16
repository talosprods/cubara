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
#[allow(dead_code)]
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

/// The first `n` wide pits, nearest the origin on a lattice of 16: a column
/// whose sky sees a floor under its surface, with the eight round it at 4
/// blocks the same. What the tests of a pit's walls and floors stand on.
pub(crate) fn pits(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let pit = |x: i32, z: i32| {
        let c = gen.column(x, z);
        c.top < c.surface
    };
    // Inland only (a sea floor is not a pit of the ground, and nothing of it
    // morphs): coarse lattice of 128 first, then the fine one of 16 round it.
    rings(128, 150)
        .filter(|&(x, z)| is_inland(gen, x, z, 6))
        .flat_map(|(cx, cz)| {
            (-64..=64)
                .step_by(16)
                .flat_map(move |dz| (-64..=64).step_by(16).map(move |dx| (cx + dx, cz + dz)))
        })
        .filter(|&(x, z)| (-1..=1).all(|dz| (-1..=1).all(|dx| pit(x + dx * 4, z + dz * 4))))
        .take(n)
        .collect()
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

/// A pit floor at the top row of a level-0 node whose chunk row is even (so
/// that its level-1 parent has it in its lower half, as the low flight's
/// does): five columns in a row along x at one `z`, whose floor is `y`
/// with `y % 32 == 15` and whose sky sees that floor (a pit under an open
/// sky). The nearest to the origin by `pits`' lattice. Returns
/// `(x0, y, z)` for the columns `x0..x0 + 5`.
pub(crate) fn pit_floor(gen: &WorldGen) -> Option<(i32, i32, i32)> {
    for (px, pz) in pits(gen, 400) {
        for z in pz - 24..=pz + 24 {
            for x0 in px - 24..=px + 24 {
                let first = gen.column(x0, z);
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
                    let c = gen.column(x0 + k, z);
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
mod probe {
    use super::*;
    #[test]
    #[ignore]
    fn probe_relief() {
        let seed = crate::worldgen::tests::DEFAULT_TEST_SEED;
        let relief9 = |gen: &WorldGen, x: i32, z: i32| {
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            for dz in (-128..=128).step_by(32) {
                for dx in (-128..=128).step_by(32) {
                    let h = gen.surface_height(x + dx, z + dz);
                    lo = lo.min(h);
                    hi = hi.max(h);
                }
            }
            hi - lo
        };
        let mut rng = 0x1234_5678_9ABC_DEF1u64;
        let mut next = move |m: i32| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % (2 * m as u64 + 1)) as i32 - m
        };
        let q = |v: &mut Vec<i32>| {
            v.sort();
            let at = |p: usize| v[(v.len() * p / 100).min(v.len() - 1)];
            format!(
                "n {} p1 {} p5 {} p10 {} p25 {} median {}",
                v.len(),
                at(1),
                at(5),
                at(10),
                at(25),
                at(50)
            )
        };
        for mix in [
            0u64,
            0x9E37_79B9_7F4A_7C15,
            0xBF58_476D_1CE4_E5B9,
            0x94D0_49BB_1331_11EB,
        ] {
            let gen = WorldGen::with_maps(
                seed ^ mix,
                crate::worldgen::map::maps::Maps::new(seed ^ mix),
            );
            let mut places = vec![];
            while places.len() < 500 {
                let (x, z) = (next(16_000), next(16_000));
                if gen.surface_height(x, z) > SEA_LEVEL + 2 {
                    places.push(relief9(&gen, x, z));
                }
            }
            let mut at = |step: i32, reach: i32, n: usize| {
                let mut v = vec![];
                let mut tries = 0;
                while v.len() < n && tries < 100_000 {
                    tries += 1;
                    let (x, z) = (next(reach) / step * step, next(reach) / step * step);
                    if gen.surface_height(x, z) > SEA_LEVEL + 2 {
                        v.push(relief9(&gen, x, z));
                    }
                }
                v
            };
            let (mut n32, mut n256, mut n2048) = (
                at(32, 16_000, 50),
                at(256, 16_000, 50),
                at(2048, 16_000, 50),
            );
            eprintln!("mix {mix:#x}: random dry places: {}", q(&mut places));
            eprintln!(
                "   on the 32 lattice: {}; 256: {}; 2048: {}",
                q(&mut n32),
                q(&mut n256),
                q(&mut n2048)
            );
            let mut origin = vec![relief9(&gen, 0, 0)];
            eprintln!("   origin: {origin:?} {}", q(&mut origin));
        }
    }

    /// The server's start rule (`world_spawn`, gentle pass) on a world made
    /// by `seed ^ mix`: the first land point of the 256-rings that is gentle.
    fn gentle_start(gen: &WorldGen) -> Option<(i32, i32, u32, i32)> {
        let (mut seen, mut best): (u32, Option<(i32, i32, i32)>) = (0, None);
        for ring in 0..=256i32 {
            for lz in -ring..=ring {
                for lx in -ring..=ring {
                    if lx.abs().max(lz.abs()) != ring {
                        continue;
                    }
                    let (cx, cz) = (lx * 256, lz * 256);
                    if gen.surface_height(cx, cz) < SEA_LEVEL + 2 {
                        continue;
                    }
                    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
                    for dz in (-128..=128).step_by(32) {
                        for dx in (-128..=128).step_by(32) {
                            let h = gen.surface_height(cx + dx, cz + dz);
                            lo = lo.min(h);
                            hi = hi.max(h);
                        }
                    }
                    seen += 1;
                    if best.is_none_or(|b| hi - lo < b.2)
                        && (-32..=32).step_by(8).all(|dz| {
                            (-32..=32).step_by(8).all(|dx| {
                                let c = gen.column(cx + dx, cz + dz);
                                c.top == c.surface
                            })
                        })
                    {
                        best = Some((cx, cz, hi - lo));
                    }
                    if best.is_some_and(|b| b.2 <= 24) || seen >= 64 {
                        return best.map(|b| (b.0, b.1, seen, b.2));
                    }
                }
            }
        }
        best.map(|b| (b.0, b.1, seen, b.2))
    }

    #[test]
    #[ignore]
    fn probe_start() {
        let seed = crate::worldgen::tests::DEFAULT_TEST_SEED;
        let blocks = crate::worldgen::tests::tree_blocks();
        let n: u64 = std::env::var("CONTINENTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let first: u64 = std::env::var("FIRST")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let (mut dry, mut found, mut sea5, mut sea16, mut high, mut all5) = (0, 0, 0, 0, 0, 0);
        let mut good: Vec<(i32, u64, i32, i32, i32, i32, i32, u32, i32)> = vec![];
        for k in first..first + n {
            let mix = if let Ok(m) = std::env::var("MIX") {
                u64::from_str_radix(m.trim_start_matches("0x"), 16).unwrap()
            } else if k == 0 {
                0
            } else {
                let mut z = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            };
            let gen = WorldGen::with_maps(seed, crate::worldgen::map::maps::Maps::new(seed ^ mix));
            if gen.surface_height(0, 0) <= SEA_LEVEL + 2 {
                continue;
            }
            dry += 1;
            eprintln!("k {k}: dry");
            let Some((sx, sz, examined, relief)) = gentle_start(&gen) else {
                continue;
            };
            found += 1;
            eprintln!("k {k}: start ({sx}, {sz}) relief {relief}, {examined} examined");
            let h0 = gen.surface_height(sx, sz);
            let (mut sea, mut tall) = (i32::MAX, i32::MIN);
            for (dx, dz) in rings(500, 50) {
                let (x, z) = (sx + dx, sz + dz);
                let h = gen.surface_height(x, z);
                let d = ((dx as f64).powi(2) + (dz as f64).powi(2)).sqrt() as i32;
                if h < SEA_LEVEL && d < sea {
                    sea = d;
                }
                tall = tall.max(h - h0);
            }
            sea5 += (sea <= 5_000) as i32;
            sea16 += (sea <= 16_000) as i32;
            high += (tall >= 600) as i32;
            if sea > 16_000 || tall < 600 {
                continue;
            }
            let trees = (-6..=6)
                .flat_map(|cz| (-6..=6).map(move |cx| (cx, cz)))
                .filter(|&(cx, cz)| {
                    gen.tree_site(sx.div_euclid(16) + cx, sz.div_euclid(16) + cz, blocks)
                        .is_some()
                })
                .count() as u32;

            good.push((sea, mix, sx, sz, h0, tall, examined as i32, trees, relief));
        }
        good.sort();
        eprintln!("of {n} mixes from {first}: dry origin {dry}, gentle start found {found}; sea<=5km {sea5}, <=16km {sea16}, mountains {high}; all of these {}", good.len());
        for (sea, mix, sx, sz, h0, tall, examined, trees, relief) in good.iter().take(14) {
            eprintln!("mix {mix:#018x}: start ({sx}, {sz}) h {h0}, sea {sea}, highest {tall} over, relief {relief}, {examined} land points examined, trees in 169 chunks {trees}");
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
            let gen = WorldGen::with_maps(
                seed,
                crate::worldgen::map::maps::Maps::with_rock(crate::worldgen::maps_seed(seed)),
            );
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
