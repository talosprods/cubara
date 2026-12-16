//! Scratch: the places for the pictures, by rule. Not committed.
use cubara_world::map::steepness::{RangeSteepness, Steepness};
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};

fn main() {
    let seed = DEFAULT_SEED;
    let g = WorldGen::new(seed);
    let st = RangeSteepness::new(seed);
    let near = st.near([-100_000.0, -100_000.0], [100_000.0, 100_000.0]);
    let w = |x: f64, z: f64| st.range_weight(&near, x, z);
    let h = |x: i32, z: i32| g.surface_height(x, z);
    let clean = |x: i32, z: i32| {
        // column_top == surface and no pit within 12 blocks
        (-12..=12).step_by(3).all(|dz| {
            (-12..=12).step_by(3).all(|dx| {
                let c = g.column(x + dx, z + dz);
                c.top == c.surface
            })
        })
    };

    // 1. nearest young range: weight > 0.8, scanned on a 250 m grid out to 60 km
    let mut best: Option<(f64, f64, f64)> = None;
    for gz in -240..=240 {
        for gx in -240..=240 {
            let (x, z) = (gx as f64 * 250.0, gz as f64 * 250.0);
            let d = x.hypot(z);
            if d > 60_000.0 || best.is_some_and(|b| d >= b.0) {
                continue;
            }
            if w(x, z) > 0.8 {
                best = Some((d, x, z));
            }
        }
    }
    let (d, px, pz) = best.expect("a range within 60 km");
    println!(
        "nearest range point (w>0.8): ({px}, {pz}) at {d:.0} blocks; weight {:.2}",
        w(px, pz)
    );
    // standing point 4 km in front: toward the origin along the ray, first dry clean column near 4 km
    let (ux, uz) = (-px / d, -pz / d); // from P toward origin
    let back = 4000.0f64.min(d);
    for k in 0..40 {
        let t = back + (k as f64 % 2.0 * 2.0 - 1.0) * (k as f64 / 2.0).floor() * 64.0;
        let (x, z) = ((px + ux * t) as i32, (pz + uz * t) as i32);
        if h(x, z) >= SEA_LEVEL + 2 && clean(x, z) {
            println!("BERGEN: --stand {x},{z} --look {:.3},-0.05,{:.3}   (ground {}, {t:.0} blocks in front, weight there {:.2})", -ux, -uz, h(x, z), w(x as f64, z as f64));
            break;
        }
    }
    // range axis: principal axis of weight>0.5 points within 6 km of P (250 m grid)
    let (mut sx, mut sz, mut sxx, mut szz, mut sxz, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for gz in -24..=24 {
        for gx in -24..=24 {
            let (x, z) = (px + gx as f64 * 250.0, pz + gz as f64 * 250.0);
            if w(x, z) > 0.5 {
                sx += x;
                sz += z;
                sxx += x * x;
                szz += z * z;
                sxz += x * z;
                n += 1.0;
            }
        }
    }
    let (mx, mz) = (sx / n, sz / n);
    let (cxx, czz, cxz) = (sxx / n - mx * mx, szz / n - mz * mz, sxz / n - mx * mz);
    let ang = 0.5 * (2.0 * cxz).atan2(cxx - czz);
    let (ax, az) = (ang.cos(), ang.sin());
    println!("range axis near P: ({ax:.3}, {az:.3}), {n} cells over 0.5");
    // 2. top: highest column of the 4 km square centred on P (32 block step)
    let mut top = (i32::MIN, 0, 0);
    for dz in (-2000..2000).step_by(32) {
        for dx in (-2000..2000).step_by(32) {
            let (x, z) = (px as i32 + dx, pz as i32 + dz);
            let s = h(x, z);
            if s > top.0 {
                top = (s, x, z);
            }
        }
    }
    println!(
        "highest of the 4 km square: {} at ({}, {})",
        top.0, top.1, top.2
    );
    'o: for r in 0..20i32 {
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dz.abs()) != r {
                    continue;
                }
                let (x, z) = (top.1 + dx * 8, top.2 + dz * 8);
                if h(x, z) >= top.0 - 12 && clean(x, z) {
                    println!(
                        "TOP: --stand {x},{z} --look {ax:.3},-0.15,{az:.3}   (ground {})",
                        h(x, z)
                    );
                    break 'o;
                }
            }
        }
    }
    // 3. valley: 2 km squares within 8 km of P: lowest column with ground >= 250 higher within 1 km
    let mut val: Option<(i32, i32, i32, i32, i32)> = None; // (relief, x, z, lowx, lowz) of the best
    for sz in -4..4 {
        for sx in -4..4 {
            let (x0, z0) = (px as i32 + sx * 2000, pz as i32 + sz * 2000);
            let mut low = (i32::MAX, 0, 0);
            for dz in (0..2000).step_by(40) {
                for dx in (0..2000).step_by(40) {
                    let s = h(x0 + dx, z0 + dz);
                    if s < low.0 {
                        low = (s, x0 + dx, z0 + dz);
                    }
                }
            }
            let mut hi = (i32::MIN, 0, 0);
            for k in 0..16 {
                for r in [300.0f64, 600.0, 1000.0] {
                    let a = k as f64 * std::f64::consts::TAU / 16.0;
                    let (x, z) = (low.1 + (a.cos() * r) as i32, low.2 + (a.sin() * r) as i32);
                    let s = h(x, z);
                    if s > hi.0 {
                        hi = (s, x, z);
                    }
                }
            }
            let relief = hi.0 - low.0;
            if low.0 >= SEA_LEVEL + 2 && relief >= 250 && val.is_none_or(|v| relief > v.0) {
                val = Some((relief, low.1, low.2, hi.1, hi.2));
            }
        }
    }
    match val {
        Some((rel, x, z, hx, hz)) => {
            // nearest clean column to the low point
            let mut done = false;
            'v: for r in 0..30i32 {
                for dz in -r..=r {
                    for dx in -r..=r {
                        if dx.abs().max(dz.abs()) != r || done {
                            continue;
                        }
                        let (cx, cz) = (x + dx * 4, z + dz * 4);
                        if h(cx, cz) <= h(x, z) + 6 && clean(cx, cz) {
                            let (lx, lz) = ((hx - cx) as f64, (hz - cz) as f64);
                            let l = lx.hypot(lz);
                            println!("DAL: --stand {cx},{cz} --look {:.3},0.12,{:.3}   (ground {}, relief {rel} within 1 km)", lx / l, lz / l, h(cx, cz));
                            done = true;
                            break 'v;
                        }
                    }
                }
            }
        }
        None => println!(
            "DAL: no square within 8 km of P has a column with 250 blocks of ground within 1 km"
        ),
    }
    // 4. coast: surface 1..=3 above the sea, clean, water at 24, 32 and 40 blocks in the look direction
    let dirs: [(i32, i32); 8] = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];
    let mut coast = None;
    let mut firsts: Vec<(f64, i32, i32)> = vec![];
    for &(rx, rz) in &dirs {
        let l = ((rx * rx + rz * rz) as f64).sqrt();
        for k in 0..1200 {
            let (x, z) = (
                (rx as f64 / l * k as f64 * 64.0) as i32,
                (rz as f64 / l * k as f64 * 64.0) as i32,
            );
            if h(x, z) < SEA_LEVEL {
                firsts.push((k as f64 * 64.0, x, z));
                break;
            }
        }
    }
    firsts.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("first sea along the 8 rays: {:?}", firsts);
    'c: for &(_, sx, sz) in &firsts {
        for dz in (-800..=800).step_by(16) {
            for dx in (-800..=800).step_by(16) {
                let (x, z) = (sx + dx, sz + dz);
                let s = h(x, z);
                if !(SEA_LEVEL + 1..=SEA_LEVEL + 3).contains(&s) || !clean(x, z) {
                    continue;
                }
                for &(ddx, ddz) in &dirs {
                    let l = ((ddx * ddx + ddz * ddz) as f64).sqrt();
                    let at = |d: f64| {
                        (
                            (x as f64 + ddx as f64 / l * d) as i32,
                            (z as f64 + ddz as f64 / l * d) as i32,
                        )
                    };
                    if [24.0, 32.0, 40.0].iter().all(|&d| {
                        let (a, b) = at(d);
                        h(a, b) < SEA_LEVEL
                    }) && [4.0, 8.0, 12.0].iter().all(|&d| {
                        let (a, b) = at(d);
                        h(a, b) >= SEA_LEVEL
                    }) {
                        coast = Some((x, z, ddx, ddz, l));
                        break 'c;
                    }
                }
            }
        }
    }
    match coast {
        Some((x, z, dx, dz, l)) => {
            let (lx, lz) = (dx as f64 / l, dz as f64 / l);
            println!(
                "ZEE: --stand {x},{z} --look {lx:.3},-0.05,{lz:.3}   (surface {})",
                h(x, z)
            );
            println!("STRAND: --stand {x},{z} --look {:.3},-0.05,{:.3}", -lz, lx);
        }
        None => println!("ZEE: no column found in the scan window"),
    }
    // 5. overview: sea left of the range's side -- eye over the coast point pulled 3 km seaward, looking at P
    if let Some((x, z, dx, dz, l)) = coast {
        let (ex, ez) = (
            x as f64 + dx as f64 / l * 3000.0,
            z as f64 + dz as f64 / l * 3000.0,
        );
        let (lx, lz) = (px - ex, pz - ez);
        let dist = lx.hypot(lz);
        println!("OVERZICHT: --eye {},{},{} --look {:.3},-0.25,{:.3}   (range point {dist:.0} blocks away)", ex as i32, 1500 + SEA_LEVEL, ez as i32, lx / dist, lz / dist);
    }

    // --- second pass: look where the ground stands lowest against the horizon
    let angle_of = |ex: i32, ey: i32, ez: i32, a: f64| -> f64 {
        let (dx, dz) = (a.cos(), a.sin());
        let mut worst = f64::NEG_INFINITY;
        let mut d = 30.0;
        while d <= 2500.0 {
            let (x, z) = ((ex as f64 + dx * d) as i32, (ez as f64 + dz * d) as i32);
            worst = worst.max((h(x, z) + 1 - ey) as f64 / d);
            d += 16.0;
        }
        worst
    };
    let reach = |ex: i32, ez: i32, a: f64| -> i32 {
        let (dx, dz) = (a.cos(), a.sin());
        let mut m = i32::MIN;
        let mut d = 100.0;
        while d <= 1000.0 {
            m = m.max(h((ex as f64 + dx * d) as i32, (ez as f64 + dz * d) as i32));
            d += 50.0;
        }
        m
    };
    let tau = std::f64::consts::TAU;
    let angles = |ex: i32, ey: i32, ez: i32| -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> = (0..16)
            .map(|k| {
                let a = k as f64 * tau / 16.0;
                (angle_of(ex, ey, ez, a), a)
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    };
    // top: the summit, eye 3 blocks above the ground
    let (tx, tz) = (top.1, top.2);
    let ty = h(tx, tz) + 1 + 3;
    let v = angles(tx, ty, tz);
    let a = v[0].1;
    println!("TOP2: --eye {tx},{ty},{tz} --look {:.3},{:.3},{:.3}   (lowest horizon angle {:.3}, summit {})", a.cos(), -(10.0f64.to_radians().tan()), a.sin(), v[0].0, h(tx, tz));
    // valley
    if let Some((_, x, z, _, _)) = val {
        let vy = h(x, z) + 70;
        let v = angles(x, vy, z);
        let mut best = None;
        for &(ang, a) in v.iter().take(4) {
            let sides = [60.0f64, 90.0, 120.0].map(|deg| {
                let r = deg.to_radians();
                (reach(x, z, a - r), reach(x, z, a + r))
            });
            let left = sides.iter().map(|s| s.0).max().unwrap();
            let right = sides.iter().map(|s| s.1).max().unwrap();
            let score = left.min(right);
            if best.is_none_or(|b: (i32, f64, f64)| score > b.0) {
                best = Some((score, a, ang));
            }
        }
        let (score, a, ang) = best.unwrap();
        println!("DAL2: --eye {x},{vy},{z} --look {:.3},{:.3},{:.3}   (floor {}, lower side wall {score}, horizon angle {ang:.3})", a.cos(), -(5.0f64.to_radians().tan()), a.sin(), h(x, z));
    }
    // foot of the range, 6 km away, 900 above: eye over the BERGEN-like point, looking at P
    {
        let (ex, ez) = ((px + ux * 6000.0) as i32, (pz + uz * 6000.0) as i32);
        let ey = h(ex, ez) + 900;
        let (lx, lz) = (px - ex as f64, pz - ez as f64);
        let l = lx.hypot(lz);
        println!(
            "BERGEN-HOOG: --eye {ex},{ey},{ez} --look {:.3},-0.12,{:.3}   (ground there {})",
            lx / l,
            lz / l,
            h(ex, ez)
        );
    }
}
