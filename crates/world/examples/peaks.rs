//! Throwaway: the summits as they stand on the land, drawn from the side.
//! cargo run --release -p cubara-world --example peaks -- <out dir> <seed>...
use cubara_world::map::maps::Maps;
use cubara_world::map::summits::{Summit, CELL};

#[path = "map_regions/png.rs"]
mod png;

const N: usize = 640;
const STEP: f64 = 16.0;

struct Grid {
    h: Vec<f32>,
    x0: f64,
    z0: f64,
}
impl Grid {
    fn of(maps: &Maps, s: &Summit) -> Self {
        let half = (N as f64 * STEP / 2.0) as i32;
        let (x0, z0) = (s.x as i32 - half, s.z as i32 - half);
        let rows: Vec<Vec<f32>> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..4)
                .map(|t| {
                    sc.spawn(move || {
                        let mut out = vec![];
                        let (a, b) = (N * t / 4, N * (t + 1) / 4);
                        let z = |j: usize| z0 + (j as f64 * STEP) as i32;
                        let v = maps.view(3, [x0, z(a)], [x0 + 2 * half, z(b)]);
                        for j in a..b {
                            for i in 0..N {
                                let x = x0 + (i as f64 * STEP) as i32;
                                out.push(v.ground(x, z(j)) as f32 / 256.0);
                            }
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        Self {
            h: rows.concat(),
            x0: x0 as f64,
            z0: z0 as f64,
        }
    }
    fn at(&self, x: f64, z: f64) -> Option<(f64, f64, f64)> {
        let (u, v) = ((x - self.x0) / STEP, (z - self.z0) / STEP);
        let (i, j) = (u.floor(), v.floor());
        if i < 1.0 || j < 1.0 || i >= N as f64 - 2.0 || j >= N as f64 - 2.0 {
            return None;
        }
        let (fu, fv) = (u - i, v - j);
        let g =
            |di: i64, dj: i64| self.h[((j as i64 + dj) * N as i64 + i as i64 + di) as usize] as f64;
        let h = (g(0, 0) * (1.0 - fu) + g(1, 0) * fu) * (1.0 - fv)
            + (g(0, 1) * (1.0 - fu) + g(1, 1) * fu) * fv;
        let (gx, gz) = (
            (g(1, 0) - g(-1, 0)) / (2.0 * STEP),
            (g(0, 1) - g(0, -1)) / (2.0 * STEP),
        );
        Some((h, gx, gz))
    }
}

fn view(
    g: &Grid,
    s: &Summit,
    base: f64,
    az: f64,
    dist: f64,
    w: usize,
    h: usize,
    fov: f64,
) -> Vec<u8> {
    let (ca, sa) = (az.to_radians().cos(), az.to_radians().sin());
    let (ex, ez) = (s.x - dist * ca, s.z - dist * sa);
    let ey = g.at(ex, ez).map_or(base + 20.0, |p| p.0 + 3.0);
    let f = w as f64 / 2.0 / (fov.to_radians() / 2.0).tan();
    let up = (s.high * 0.45 + base - ey) / dist; // look a little up
    let hor = h as f64 * 0.5 + up * f;
    let sun = [
        (az.to_radians() + 2.1).cos() * 0.72,
        0.62,
        (az.to_radians() + 2.1).sin() * 0.72,
    ];
    let mut px = vec![0u8; w * h * 3];
    for y in 0..h {
        let t = (y as f64 / h as f64).min(1.0);
        for x in 0..w {
            let q = (y * w + x) * 3;
            px[q..q + 3].copy_from_slice(&[
                (85.0 + 90.0 * t) as u8,
                (140.0 + 65.0 * t) as u8,
                (215.0 + 20.0 * t) as u8,
            ]);
        }
    }
    for x in 0..w {
        let a = (x as f64 - w as f64 / 2.0) / f;
        let (dx, dz) = (ca - a * sa, sa + a * ca);
        let (mut top, mut d) = (h as f64, 20.0);
        while d < dist + 5200.0 && top > 0.0 {
            if let Some((y, gx, gz)) = g.at(ex + dx * d, ez + dz * d) {
                let sy = hor - (y - ey) / d * f;
                if sy < top {
                    let l = (gx * gx + gz * gz + 1.0).sqrt();
                    let lit = ((-gx * sun[0] + sun[1] - gz * sun[2]) / l).max(0.0);
                    let slope = (gx * gx + gz * gz).sqrt();
                    let rock = ((slope - 0.55) / 0.2).clamp(0.0, 1.0);
                    let haze = ((d - 1500.0) / 26000.0).clamp(0.0, 1.0);
                    let b = 0.36 + 0.78 * lit;
                    let c = |g: f64, r: f64, s: f64| {
                        ((((1.0 - rock) * g + rock * r) * b).min(255.0) * (1.0 - haze) + s * haze)
                            as u8
                    };
                    let c = [
                        c(92.0, 152.0, 165.0),
                        c(158.0, 150.0, 205.0),
                        c(88.0, 148.0, 238.0),
                    ];
                    for yy in sy.max(0.0) as usize..(top.ceil() as usize).min(h) {
                        let q = (yy * w + x) * 3;
                        px[q..q + 3].copy_from_slice(&c);
                    }
                    top = sy;
                }
            }
            d += (d * 0.004).max(6.0);
        }
    }
    px
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::fs::create_dir_all(&a[0]).unwrap();
    for seed in a[1..].iter().map(|s| s.parse::<u64>().unwrap()) {
        let maps = Maps::for_the_game(seed);
        let reach = 6i64;
        let mut all: Vec<Summit> = (-reach..reach)
            .flat_map(|j| (-reach..reach).map(move |i| (i, j)))
            .filter_map(|(i, j)| maps.steepness().summit(i, j))
            .collect();
        let far = |s: &Summit| s.x.hypot(s.z);
        all.sort_by(|p, q| far(p).total_cmp(&far(q)));
        println!(
            "seed {seed}: {} summits in {} cells",
            all.len(),
            4 * reach * reach
        );
        let (w, h) = (460, 230);
        for (name, dist, fov) in [("far", 8000.0, 38.0), ("near", 2900.0, 80.0)] {
            let mut sheet: Vec<u8> = vec![];
            let mut rows = 0;
            for kind in 0..5 {
                let Some(s) = all.iter().find(|s| s.kind == kind) else {
                    continue;
                };
                let t = std::time::Instant::now();
                let g = Grid::of(&maps, s);
                let made = t.elapsed().as_millis();
                let ring: Vec<f64> = (0..48)
                    .filter_map(|q| {
                        let q = q as f64 / 48.0 * std::f64::consts::TAU;
                        g.at(s.x + 1.35 * s.foot * q.cos(), s.z + 1.35 * s.foot * q.sin())
                    })
                    .map(|p| p.0)
                    .collect();
                let base = ring.iter().sum::<f64>() / ring.len().max(1) as f64;
                let v = maps.view(
                    3,
                    [s.x as i32 - 300, s.z as i32 - 300],
                    [s.x as i32 + 300, s.z as i32 + 300],
                );
                let (mut top, mut at) = (f64::MIN, (0, 0));
                for dz in -300..=300 {
                    for dx in -300..=300 {
                        let y = v.ground(s.x as i32 + dx, s.z as i32 + dz) as f64 / 256.0;
                        if y > top {
                            (top, at) = (y, (dx, dz));
                        }
                    }
                }
                // How wide the top is 5, 20 and 60 blocks under it.
                let wide = |down: f64| {
                    let mut k = 0;
                    for dz in -300..=300 {
                        for dx in -300..=300 {
                            k += (v.ground(s.x as i32 + dx, s.z as i32 + dz) as f64 / 256.0
                                >= top - down) as i32;
                        }
                    }
                    (k as f64).sqrt()
                };
                let slopes: Vec<f64> = (0..32)
                    .map(|q| {
                        let q = q as f64 / 32.0 * std::f64::consts::TAU;
                        let mut d = 0.0;
                        while d < 5000.0
                            && g.at(s.x + d * q.cos(), s.z + d * q.sin())
                                .is_some_and(|p| p.0 > top - (top - base) / 3.0)
                        {
                            d += 8.0;
                        }
                        ((top - base) / 3.0 / d.max(1.0)).atan().to_degrees()
                    })
                    .collect();
                let mut sl = slopes.clone();
                sl.sort_by(f64::total_cmp);
                if name == "far" {
                    println!(
                        "kind {kind} at ({:.0}, {:.0}), form {:.0} high foot {:.0}: top {top:.0} at {at:?} of the middle, land round it {base:.0}, stands {:.0}; {:.0}/{:.0}/{:.0} wide at 5/20/60 under; upper third {:.0}/{:.0}/{:.0} degrees; {made} ms",
                        s.x, s.z, s.high, s.foot, top - base, wide(5.0), wide(20.0), wide(60.0), sl[2], sl[16], sl[29]
                    );
                }
                let mut views: Vec<Vec<u8>> = vec![];
                // From where the most of it is seen, 60 degrees apart or more.
                let open = |az: f64| {
                    let (c, sn) = (az.to_radians().cos(), az.to_radians().sin());
                    let (ex, ez) = (s.x - dist * c, s.z - dist * sn);
                    let ey = g.at(ex, ez).map_or(base + 20.0, |p| p.0 + 3.0);
                    let mut best = -1.0f64;
                    let mut d = 40.0;
                    while d < dist - 1.2 * s.foot {
                        if let Some(p) = g.at(ex + d * c, ez + d * sn) {
                            best = best.max((p.0 - ey) / d);
                        }
                        d += 16.0;
                    }
                    (top - ey) / dist - best.max((base - ey) / dist)
                };
                let mut ways: Vec<f64> = (0..24).map(|k| 15.0 * k as f64).collect();
                ways.sort_by(|a, b| open(*b).total_cmp(&open(*a)));
                let mut picked: Vec<f64> = vec![];
                for w in ways {
                    if picked.iter().all(|p| {
                        let d = (p - w).abs() % 360.0;
                        d.min(360.0 - d) >= 60.0
                    }) && picked.len() < 3
                    {
                        picked.push(w);
                    }
                }
                for az in picked {
                    views.push(view(&g, s, base, az, dist, w, h, fov));
                }
                for y in 0..h {
                    for v in &views {
                        sheet.extend_from_slice(&v[y * w * 3..(y + 1) * w * 3]);
                    }
                }
                rows += 1;
            }
            std::fs::write(
                format!("{}/{name}-{seed}.png", a[0]),
                png::encode(3 * w, rows * h, &sheet),
            )
            .unwrap();
        }
    }
    let _ = CELL;
}
