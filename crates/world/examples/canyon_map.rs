//! A map from above with the canyons in it, and a table of them (canyon trial).
//!
//! ```text
//! cargo run --release -p cubara-world --example canyon_map -- <seed> <x km> <z km> <width km> <file.png> [rock]
//! ```

#[path = "map_regions/png.rs"]
mod png;

use cubara_world::map::maps::Maps;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a[1].parse().unwrap();
    let (x0, z0, w): (f64, f64, f64) = (
        a[2].parse().unwrap(),
        a[3].parse().unwrap(),
        a[4].parse().unwrap(),
    );
    let maps = if a.get(6).is_some() {
        Maps::with_rock(seed)
    } else {
        Maps::new(seed)
    };
    let (min, max) = (
        [(x0 * 1000.0) as i32, (z0 * 1000.0) as i32],
        [((x0 + w) * 1000.0) as i32, ((z0 + w) * 1000.0) as i32],
    );
    let table = maps.canyon_table(min, max);
    println!("{} canyons touch the area", table.len());
    for (k, c) in table.iter().enumerate() {
        println!(
            "{k}: {} start ({:.0}, {:.0}) end ({:.0}, {:.0}) length {:.0} depth {:.0} floor half {:.1} rim to rim {:.0} floor {:.0} land {:.0} top {:.0}",
            if c.narrow { "narrow" } else { "wide" },
            c.start[0], c.start[1], c.end[0], c.end[1], c.length, c.depth, c.half_floor, c.rim_to_rim, c.floor_mid, c.land_mid, c.top
        );
    }
    if let Some(k) = std::env::var("CANYON")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        let c = &table[k];
        let (dx, dz) = (
            (c.end[0] - c.start[0]) / c.length,
            (c.end[1] - c.start[1]) / c.length,
        );
        let v = maps.view(
            2,
            [min[0] - 20000, min[1] - 20000],
            [max[0] + 20000, max[1] + 20000],
        );
        for p in &c.points {
            let (px, pz) = (p[0], p[1]);
            let mut line = format!("  ({px:.0}, {pz:.0}) floor {:.0} ground:", p[2]);
            let mut o = -600.0;
            while o <= 600.0 {
                let g = f64::from(v.ground_lod((px - dz * o) as i32, (pz + dx * o) as i32)) / 256.0;
                line += &format!(" {o:.0}:{g:.0}");
                o += 40.0;
            }
            println!("{line}");
            let mut far = String::from("    wide:");
            let mut o = -3000.0;
            while o <= 3000.0 {
                let g = f64::from(v.ground_lod((px - dz * o) as i32, (pz + dx * o) as i32)) / 256.0;
                far += &format!(" {o:.0}:{g:.0}");
                o += 250.0;
            }
            println!("{far}");
        }
        return;
    }
    if let Some(k) = std::env::var("POSE")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        // Poses for the shots of canyon k: the eye is the build's own ground
        // plus its height; refused when under the ground.
        let c = &table[k];
        let (p2, p3) = (c.points[2], c.points[3]);
        let dl = ((p3[0] - p2[0]).powi(2) + (p3[1] - p2[1]).powi(2)).sqrt();
        let dir = [(p3[0] - p2[0]) / dl, (p3[1] - p2[1]) / dl];
        let n = [-dir[1], dir[0]];
        let box_lo = [(p2[0] - 2500.0) as i32, (p2[1] - 2500.0) as i32];
        let box_hi = [(p2[0] + 2500.0) as i32, (p2[1] + 2500.0) as i32];
        let view = maps.view(3, box_lo, box_hi);
        let tile = view.tile(box_lo, box_hi);
        let g = |x: f64, z: f64| f64::from(tile.ground(x as i32, z as i32)) / 256.0 + 20.0;
        let (half, w) = (c.half_floor, c.wall_w);
        // The rim on one side: the first offset outward where the ground is on
        // the flat top (within 8 of the land) for three steps in a row.
        let rim = |s: f64| {
            let mut run = 0;
            let mut o = half;
            while o < half + 4.0 * w + 400.0 {
                let (x, z) = (p2[0] + s * n[0] * o, p2[1] + s * n[1] * o);
                if g(x, z) >= p2[3] + 20.0 - 8.0 {
                    run += 1;
                    if run == 3 {
                        return o - 8.0;
                    }
                } else {
                    run = 0;
                }
                o += 4.0;
            }
            half + w
        };
        let look = |from: [f64; 3], to: [f64; 3]| {
            let v = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            format!("{:.3},{:.3},{:.3}", v[0] / l, v[1] / l, v[2] / l)
        };
        let pitch = |d: [f64; 2], deg: f64| {
            let r = deg.to_radians();
            format!("{:.3},{:.3},{:.3}", d[0] * r.cos(), r.sin(), d[1] * r.cos())
        };
        let kind = if c.narrow { "narrow" } else { "wide" };
        let s = 1.0;
        let rim_h = p2[3] + 20.0;
        let at = |o: f64| (p2[0] + s * n[0] * o, p2[1] + s * n[1] * o);
        let aim = |along: f64| {
            let (ax, az) = (p2[0] + dir[0] * along, p2[1] + dir[1] * along);
            [ax, g(ax, az) - 1.0, az]
        };
        let mut shots: Vec<(String, [f64; 3], String)> = Vec::new();
        let o = half + 0.85 * w;
        if c.narrow {
            // Over the middle line, so both walls frame the picture.
            let e = [p2[0], rim_h + 10.0, p2[1]];
            shots.push(("5-narrow-over-line".into(), e, look(e, aim(260.0))));
            let fx = p2[0] + n[0] * (half * 0.6);
            let fz = p2[1] + n[1] * (half * 0.6);
            shots.push((
                "6-narrow-floor-up".into(),
                [fx, g(fx, fz) + 3.0, fz],
                pitch(dir, 20.0),
            ));
            let e = [p2[0], rim_h + 160.0, p2[1]];
            shots.push(("7-narrow-over-160".into(), e, look(e, aim(500.0))));
        } else {
            let (rx, rz) = at(o);
            let e = [rx, rim_h + 12.0, rz];
            shots.push(("1-wide-rim-along".into(), e, look(e, aim(700.0))));
            let (qx, qz) = at(half + 0.95 * w);
            let e2 = [qx, rim_h + 12.0, qz];
            let foot = [
                p2[0] - s * n[0] * (half + 6.0),
                0.0,
                p2[1] - s * n[1] * (half + 6.0),
            ];
            let foot = [foot[0], g(foot[0], foot[2]), foot[2]];
            shots.push(("2-wide-rim-across".into(), e2, look(e2, foot)));
            let bx = p2[0] + n[0] * (half * 0.5);
            let bz = p2[1] + n[1] * (half * 0.5);
            shots.push((
                "3-wide-river-along".into(),
                [bx, g(bx, bz) + 3.0, bz],
                pitch(dir, 5.0),
            ));
            let e = [rx, rim_h + 300.0, rz];
            shots.push(("4-wide-over-300".into(), e, pitch(dir, -30.0)));
        }
        for (name, e, l) in shots {
            let ground = g(e[0], e[2]);
            let ok = e[1] > ground;
            println!("{} {kind} {name}: --eye {:.0},{:.0},{:.0} --look {l} (ground {:.0}, rim offset {:.0})", if ok { "OK  " } else { "REFUSED" }, e[0], e[1], e[2], ground, o);
        }
        return;
    }
    if let Ok(size) = std::env::var("ZOOM") {
        // 2.4 km round the point (x0, z0) given in blocks, 1 pixel = 2 blocks.
        let _ = size;
        let (cx, cz) = (a[2].parse::<f64>().unwrap(), a[3].parse::<f64>().unwrap());
        let n = 1200usize;
        let (lo, hi) = (
            [(cx - 1200.0) as i32 - 8, (cz - 1200.0) as i32 - 8],
            [(cx + 1200.0) as i32 + 8, (cz + 1200.0) as i32 + 8],
        );
        let zoom_top = maps
            .canyon_table(lo, hi)
            .iter()
            .min_by(|a, b| {
                let d = |c: &cubara_world::map::canyon::Summary| {
                    (c.points[2][0] - cx).hypot(c.points[2][1] - cz)
                };
                d(a).total_cmp(&d(b))
            })
            .map_or(0.0, |c| c.top);
        let view = maps.view(3, lo, hi);
        let tile = view.tile(lo, hi);
        let h =
            |i: i32, j: i32| f64::from(tile.ground(lo[0] + 8 + 2 * i, lo[1] + 8 + 2 * j)) / 256.0;
        let mut rgb = vec![0u8; n * n * 3];
        for j in 0..n as i32 {
            for i in 0..n as i32 {
                let g = h(i, j);
                let shade = (0.62 + (h(i, j) - h(i + 1, j + 1)) / 5.0).clamp(0.25, 1.3);
                let (x, z) = (f64::from(lo[0] + 8 + 2 * i), f64::from(lo[1] + 8 + 2 * j));
                let col = if maps.canyon_bare(x, z, g) {
                    cubara_world::map::canyon::layer_colour(zoom_top, g)
                } else {
                    [0.36, 0.52, 0.28]
                };
                let o = (j as usize * n + i as usize) * 3;
                for c in 0..3 {
                    rgb[o + c] = (f64::from(col[c]) * shade * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
        std::fs::write(&a[5], png::encode(n, n, &rgb)).unwrap();
        return;
    }
    let px = 1024usize;
    let step = (max[0] - min[0]) as f64 / px as f64;
    let view = maps.view(2, min, max);
    let h = |i: usize, j: usize| {
        view.ground_lod(
            min[0] + (i as f64 * step) as i32,
            min[1] + (j as f64 * step) as i32,
        ) as f64
            / 256.0
    };
    let mut rgb = vec![0u8; px * px * 3];
    for j in 0..px - 1 {
        for i in 0..px - 1 {
            let g = h(i, j);
            // Hill shade: light from the north west.
            let shade =
                (0.5 + (h(i, j) - h(i + 1, j + 1)) / (step * 1.5 + 1.0) * 0.5).clamp(0.0, 1.0);
            let v = if g <= 0.5 {
                [40.0, 70.0, 130.0]
            } else {
                let k = (g / 1500.0).clamp(0.0, 1.0);
                [90.0 + 120.0 * k, 130.0 + 70.0 * k, 70.0 + 140.0 * k]
            };
            let o = (j * px + i) * 3;
            for c in 0..3 {
                rgb[o + c] = (v[c] * (0.4 + 0.9 * shade)).min(255.0) as u8;
            }
        }
    }
    // The lines.
    for c in &table {
        let n = 400;
        for s in 0..=n {
            let t = s as f64 / n as f64;
            let (x, z) = (
                c.start[0] + (c.end[0] - c.start[0]) * t,
                c.start[1] + (c.end[1] - c.start[1]) * t,
            );
            let (i, j) = (
                ((x - f64::from(min[0])) / step) as i64,
                ((z - f64::from(min[1])) / step) as i64,
            );
            for (di, dj) in [(0, 0), (1, 0), (0, 1)] {
                let (i, j) = (i + di, j + dj);
                if (0..px as i64).contains(&i) && (0..px as i64).contains(&j) {
                    let o = (j as usize * px + i as usize) * 3;
                    rgb[o..o + 3].copy_from_slice(if c.narrow {
                        &[255, 40, 40]
                    } else {
                        &[255, 220, 0]
                    });
                }
            }
        }
    }
    std::fs::write(&a[5], png::encode(px, px, &rgb)).unwrap();
}
