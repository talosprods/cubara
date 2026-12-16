//! The maps with ranges and plateau rings: timing, dumps and pictures
//! (`docs/PHASE3_ARCHITECTURE.md` §12.4, issue #351).
//!
//! The same commands as `map_regions`, with the steepness named first:
//! `plain`, `ranges` (the prototype's ranges, no plateau rings: what the
//! comparison with the prototype runs on), `full` (ranges and rings) or `rock`
//! (`ranges` with the rock layers, #519: compared with the prototype's `ROCK=13`).
//!
//! ```text
//! cargo run --release -p cubara-world --example map_ranges -- time <plain|ranges|full> [seed]
//! cargo run --release -p cubara-world --example map_ranges -- sites <plain|ranges|full> <seed>
//! cargo run --release -p cubara-world --example map_ranges -- dump <plain|ranges|full> <seed> <level> <rx> <rz> <file>
//! cargo run --release -p cubara-world --example map_ranges -- picture <plain|ranges|full> <seed> <x km> <z km> <width km> <file.png> [exaggeration]
//! ```

#[path = "map_regions/picture.rs"]
mod picture;
#[path = "map_regions/png.rs"]
mod png;

use std::time::Instant;

use cubara_world::map::{
    check, LandField, PlainSteepness, RangeSteepness, RegionBuilder, Steepness, MARGIN,
};

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

/// Run `$body` with `$b` a builder of the steepness `$kind` names.
macro_rules! with_builder {
    ($kind:expr, $seed:expr, |$b:ident| $body:expr) => {
        match $kind {
            "plain" => {
                let mut $b = RegionBuilder::new($seed, PlainSteepness::new($seed));
                $body
            }
            "ranges" => {
                let mut $b = RegionBuilder::new($seed, RangeSteepness::ranges_only($seed));
                $body
            }
            "full" => {
                let mut $b = RegionBuilder::new($seed, RangeSteepness::new($seed));
                $body
            }
            "rock" => {
                let mut $b =
                    RegionBuilder::new($seed, RangeSteepness::ranges_only($seed).with_rock());
                $body
            }
            "rock1" | "rock5" | "rock9" => {
                let (folds, faults) = (matches!($kind, "rock5"), matches!($kind, "rock9"));
                let mut $b = RegionBuilder::new(
                    $seed,
                    RangeSteepness::ranges_only($seed).with_rock_parts(folds, faults),
                );
                $body
            }
            other => panic!("plain, ranges, full or rock, not {other}"),
        }
    };
}

fn time<S: Steepness>(b: &mut RegionBuilder<S>) {
    for (level, &margin) in MARGIN.iter().enumerate() {
        let _ = b.build(level, 0, 0, margin);
        let mut best = f64::MAX;
        for _ in 0..3 {
            let t = Instant::now();
            let _ = b.build(level, 0, 0, margin);
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("map level {level}: {best:.1} ms a region (best of three)");
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let kind = a.get(1).map(String::as_str).unwrap_or("full");
    match a.first().map(String::as_str) {
        Some("time") => {
            let seed = arg(&a, 2, 1000u64);
            with_builder!(kind, seed, |b| time(&mut b));
        }
        Some("climb") => {
            // What the maps add when they make a region of map level 1 or 2: the
            // climb above each of its 64 x 64 nodes (`climb_above`, one land
            // field sample each), best of three.
            let seed = arg(&a, 2, 1000u64);
            let (s, land) = (RangeSteepness::new(seed), LandField::new(seed));
            for (level, spacing) in [(1usize, 2048.0f64), (2, 256.0)] {
                let (lo, hi) = (
                    [-2.0 * spacing, -2.0 * spacing],
                    [66.0 * spacing, 66.0 * spacing],
                );
                let mut best = f64::MAX;
                for _ in 0..3 {
                    let t = Instant::now();
                    let near = s.near(lo, hi);
                    let mut sum = 0.0;
                    for j in 0..64 {
                        for i in 0..64 {
                            let (x, z) = (i as f64 * spacing, j as f64 * spacing);
                            let coast = land.sample(x, z).0.max(0.0);
                            sum += s.climb_above(&near, level, x, z, coast);
                        }
                    }
                    std::hint::black_box(sum);
                    best = best.min(t.elapsed().as_secs_f64() * 1e3);
                }
                println!("map level {level}: {best:.1} ms the climb of a region's nodes");
            }
        }
        Some("sites") => {
            let seed = arg(&a, 2, 1000u64);
            with_builder!(
                kind,
                seed,
                |b| for (level, rx, rz) in check::sites(&mut b) {
                    println!("{level} {rx} {rz}");
                }
            );
        }
        Some("mountains") => {
            // The first regions of a map level in the mountains, the places the
            // rock is compared at: `mountains <seed> <level> <count>`.
            let (seed, level, count) =
                (arg(&a, 2, 1000u64), arg(&a, 3, 3usize), arg(&a, 4, 4usize));
            let s = RangeSteepness::new(seed);
            let near = s.near([0.0, 0.0], [0.0, 0.0]);
            let size =
                (cubara_world::map::REGION_NODES as f64 * cubara_world::map::SPACING[level]) as i64;
            let mut out: Vec<(i64, i64)> = vec![];
            'scan: for ring in 0..200i64 {
                for k in -ring..=ring {
                    for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                        let (x, z) = ((i * 6000) as f64, (j * 6000) as f64);
                        if s.range_weight(&near, x, z) > 0.8 && s.ring_weight(&near, x, z) < 0.05 {
                            let r = ((x as i64).div_euclid(size), (z as i64).div_euclid(size));
                            if !out.contains(&r) {
                                out.push(r);
                                println!("{level} {} {}", r.0, r.1);
                                if out.len() == count {
                                    break 'scan;
                                }
                            }
                        }
                    }
                }
            }
        }
        Some("tilt") => {
            // The fold tilt and the relief at six places 1,500 blocks apart.
            let seed = arg(&a, 2, 1000u64);
            let (x0, z0) = (arg(&a, 3, 0.0f64), arg(&a, 4, 0.0f64));
            let s = RangeSteepness::ranges_only(seed).with_rock_parts(true, false);
            let near = s.near([x0, z0], [x0 + 9000.0, z0 + 1.0]);
            for k in 0..6 {
                let x = x0 + k as f64 * 1500.0;
                let (m, age) = s.range_and_age(&near, x, z0);
                println!(
                    "{x} {z0} m {m:.6} age {age:.6} tilt {:.6}",
                    s.tilt(&near, 2, x, z0) as f64 / 256.0
                );
            }
        }
        Some("rtab") => {
            let stack = cubara_world::map::rock::Stack::new(arg(&a, 2, 1000u64), false);
            for k in -12..=12i64 {
                println!(
                    "{} {:.4}",
                    k * 25,
                    stack.r(k * 25 * 256) as f64 / (256.0 * 65536.0)
                );
            }
        }
        Some("dump") => {
            let (seed, level, rx, rz) = (
                arg(&a, 2, 1000u64),
                arg(&a, 3, 0usize),
                arg(&a, 4, 0i64),
                arg(&a, 5, 0i64),
            );
            with_builder!(kind, seed, |b| {
                let region = b.region(level, rx, rz);
                std::fs::write(&a[6], region.to_bytes()).expect("write");
                println!("{:016x}", region.fingerprint());
            });
        }
        Some("picture") => {
            let seed = arg(&a, 2, 1000u64);
            let view = picture::View {
                x: arg(&a, 3, 0.0),
                z: arg(&a, 4, 0.0),
                km: arg(&a, 5, 1000.0),
                w: 1200,
                h: 900,
            };
            let exaggeration = arg(&a, 7, 5.0);
            with_builder!(kind, seed, |b| {
                let rgb = picture::draw(&mut b, &view, exaggeration);
                std::fs::write(&a[6], png::encode(view.w, view.h, &rgb)).expect("write");
            });
        }
        _ => eprintln!("see the top of this file"),
    }
}
