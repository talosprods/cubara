//! Where the canyons go, as a picture (`docs/PHASE3_ARCHITECTURE.md` §12.21):
//! the ground shaded by height with the land lifted by `P` round each canyon's
//! stretch, the sea blue, the cells of 64 km as faint lines, each stretch drawn
//! over it (red the deep and narrow kind, yellow the wide one). The walls are
//! not cut yet (a later part of §12.21.11): what shows is where, how many and
//! how much land each lifts.
//!
//! ```text
//! cargo run --release -p cubara-world --example canyon_map -- <seed> <x km> <z km> <span km> <file.ppm> [width px]
//! ```
//! `<x km> <z km>` is the centre; `inland` as `<x km>` takes the first inland
//! place. A table of the canyons in the picture goes to standard output.

use std::sync::Arc;

use cubara_world::canyon::{cell_of, Kind, CELL};
use cubara_world::map::maps::{wanted, Maps};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed: u64 = a[0].parse().unwrap();
    let span = a[3].parse::<f64>().unwrap() * 1000.0;
    let w: usize = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let h = w;
    let m: Arc<Maps> = Maps::with_canyons(seed);
    let (cx, cz) = if a[1] == "inland" {
        m.land().find_place(0.25, 0.40, 16_000.0).expect("inland")
    } else {
        (
            a[1].parse::<f64>().unwrap() * 1000.0,
            a[2].parse::<f64>().unwrap() * 1000.0,
        )
    };
    let mpp = span / w as f64;
    let (x0, z0) = (cx - span / 2.0, cz - span / 2.0);
    let (x1, z1) = (x0 + span, z0 + span);
    let wn = wanted([cx, cz], [0.0, 0.0], span);
    while m.make_next(&wn) {}
    // The cells the picture shows, decided first.
    let (c0, d0) = cell_of(x0 as i64, z0 as i64);
    let (c1, d1) = cell_of(x1 as i64, z1 as i64);
    let mut plans = Vec::new();
    for cj in d0..=d1 {
        for ci in c0..=c1 {
            plans.push(m.canyon_cell(ci, cj).expect("maps with canyons"));
        }
    }
    let q = mpp.max(1.0) as i32;
    let view = m.view_lod(
        q,
        [x0 as i32 - 64, z0 as i32 - 64],
        [x1 as i32 + 64, z1 as i32 + 64],
    );
    let place = |i: usize, j: usize| {
        (
            (x0 + (i as f64 + 0.5) * mpp) as i32,
            (z0 + (j as f64 + 0.5) * mpp) as i32,
        )
    };
    let mut heights = vec![0.0f64; w * h];
    for j in 0..h {
        for i in 0..w {
            let (x, z) = place(i, j);
            let ground = view.ground_lod(x, z);
            let lift = if ground > 0 {
                plans
                    .iter()
                    .flat_map(|p| p.canyons.iter())
                    .map(|c| c.lift_at(x, z))
                    .max()
                    .unwrap_or(0)
            } else {
                0
            };
            heights[j * w + i] = f64::from(ground + lift) / 256.0;
        }
    }
    let g = |i: usize, j: usize| heights[j.min(h - 1) * w + i.min(w - 1)];
    let mut img = vec![0u8; w * h * 3];
    for j in 0..h {
        for i in 0..w {
            let e = g(i, j);
            let c = if e <= 0.0 {
                let d = (-e / 120.0).clamp(0.0, 1.0).sqrt();
                [
                    (120.0 - 90.0 * d) as u8,
                    (170.0 - 100.0 * d) as u8,
                    (200.0 - 80.0 * d) as u8,
                ]
            } else {
                let t = (e / 1200.0).clamp(0.0, 1.0);
                let shade = (1.0
                    + 0.6 * (g(i.saturating_sub(1), j) - g(i + 1, j)) / (2.0 * mpp)
                    + 0.6 * (g(i, j.saturating_sub(1)) - g(i, j + 1)) / (2.0 * mpp))
                    .clamp(0.55, 1.35);
                let base = [
                    196.0 - 86.0 * t.min(0.5) * 2.0 + 70.0 * (t - 0.5).max(0.0),
                    180.0 - 40.0 * t.min(0.5) * 2.0 + 40.0 * (t - 0.5).max(0.0),
                    120.0 - 40.0 * t.min(0.5) * 2.0 + 40.0 * (t - 0.5).max(0.0),
                ];
                [
                    (base[0] * shade).min(255.0) as u8,
                    (base[1] * shade).min(255.0) as u8,
                    (base[2] * shade).min(255.0) as u8,
                ]
            };
            img[(j * w + i) * 3..][..3].copy_from_slice(&c);
        }
    }
    let mut dot = |x: f64, z: f64, c: [u8; 3], r: i64| {
        let (i, j) = (((x - x0) / mpp) as i64, ((z - z0) / mpp) as i64);
        for dj in -r..=r {
            for di in -r..=r {
                let (a, b) = (i + di, j + dj);
                if a >= 0 && b >= 0 && (a as usize) < w && (b as usize) < h {
                    img[(b as usize * w + a as usize) * 3..][..3].copy_from_slice(&c);
                }
            }
        }
    };
    // The cells' edges, faint.
    for ci in c0..=c1 + 1 {
        let x = (ci * CELL) as f64;
        let mut z = z0;
        while z < z1 {
            dot(x, z, [90, 90, 90], 0);
            z += mpp * 3.0;
        }
    }
    for cj in d0..=d1 + 1 {
        let z = (cj * CELL) as f64;
        let mut x = x0;
        while x < x1 {
            dot(x, z, [90, 90, 90], 0);
            x += mpp * 3.0;
        }
    }
    println!(
        "| cell | kind | lift | steep | floor | half | km | km2 drained | joins from outside |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let mut count = 0;
    for plan in &plans {
        for c in &plan.canyons {
            count += 1;
            let colour = match c.kind {
                Kind::Narrow => [200, 30, 30],
                Kind::Wide => [240, 210, 40],
            };
            for p in c.stretch.windows(2) {
                let n = (((p[1][0] - p[0][0]).powi(2) + (p[1][1] - p[0][1]).powi(2)).sqrt()
                    / (mpp * 0.5))
                    .ceil() as usize;
                for k in 0..=n.max(1) {
                    let t = k as f64 / n.max(1) as f64;
                    dot(
                        p[0][0] + t * (p[1][0] - p[0][0]),
                        p[0][1] + t * (p[1][1] - p[0][1]),
                        colour,
                        1,
                    );
                }
            }
            let km: f64 = c
                .stretch
                .windows(2)
                .map(|p| ((p[1][0] - p[0][0]).powi(2) + (p[1][1] - p[0][1]).powi(2)).sqrt())
                .sum::<f64>()
                / 1000.0;
            println!(
                "| {:?} | {:?} | {} | {:.2} | {:.0} | {:.0} | {:.1} | {:.0} | {} |",
                plan.cell,
                c.kind,
                c.lift / 256,
                c.steep,
                c.floor,
                c.half,
                km,
                c.area as f64 / 976.5625,
                c.joins
            );
        }
    }
    println!(
        "{count} canyons in {:.0} x {:.0} km (seed {seed}, centre {:.1} {:.1} km)",
        span / 1000.0,
        span / 1000.0,
        cx / 1000.0,
        cz / 1000.0
    );
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend_from_slice(&img);
    std::fs::write(&a[4], out).expect("write the picture");
}
