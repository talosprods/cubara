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
        Some("columncost") => {
            // The time of a fit and of a tile column in the mountains, with and
            // without rock: `columncost <seed> <level> <rx> <rz>`.
            let (seed, level) = (arg(&a, 2, 1000u64), arg(&a, 3, 3usize));
            let (rx, rz) = (arg(&a, 4, 0i64), arg(&a, 5, 0i64));
            let size =
                (cubara_world::map::REGION_NODES as f64 * cubara_world::map::SPACING[level]) as i32;
            let (x0, z0) = (rx as i32 * size + size / 4, rz as i32 * size + size / 4);
            for (name, folds, faults) in [("folds only", true, false), ("faults only", false, true)]
            {
                let s = RangeSteepness::new(seed).with_rock_parts(folds, faults);
                let near = s.near(
                    [x0 as f64, z0 as f64],
                    [x0 as f64 + 1100.0, z0 as f64 + 1100.0],
                );
                let t = Instant::now();
                let mut sum = 0i64;
                for k in 0..40_000i32 {
                    sum += s.tilt(
                        &near,
                        level,
                        (x0 + (k % 200) * 5) as f64,
                        (z0 + (k / 200) * 5) as f64,
                    ) as i64;
                }
                println!(
                    "the tilt, {name}: {:.0} ns ({sum})",
                    t.elapsed().as_secs_f64() * 1e9 / 40_000.0
                );
            }
            for (name, maps) in [
                ("plain", cubara_world::map::maps::Maps::new(seed)),
                ("rock ", cubara_world::map::maps::Maps::with_rock(seed)),
            ] {
                let view = maps.view(level, [x0, z0], [x0 + 1100, z0 + 1100]);
                let _ = view.ground_fit(x0, z0); // the regions are made
                let mut best = f64::MAX;
                let mut sum = 0i64;
                for _ in 0..5 {
                    let t = Instant::now();
                    for k in 0..40_000i32 {
                        sum += view.ground_fit(x0 + (k % 200) * 5, z0 + (k / 200) * 5) as i64;
                    }
                    best = best.min(t.elapsed().as_secs_f64() * 1e9 / 40_000.0);
                }
                {
                    let near = maps.steepness().near(
                        [x0 as f64, z0 as f64],
                        [x0 as f64 + 1100.0, z0 as f64 + 1100.0],
                    );
                    let t = Instant::now();
                    let mut s = 0i64;
                    for k in 0..40_000i32 {
                        s += maps.steepness().tilt(
                            &near,
                            level,
                            (x0 + (k % 200) * 5) as f64,
                            (z0 + (k / 200) * 5) as f64,
                        ) as i64;
                    }
                    println!(
                        "{name} the tilt alone: {:.0} ns ({s})",
                        t.elapsed().as_secs_f64() * 1e9 / 40_000.0
                    );
                }
                print!("{name} level {level}: a fit {best:.0} ns");
                if level == 3 {
                    let mut best = f64::MAX;
                    for _ in 0..5 {
                        let t = Instant::now();
                        let tile = view.tile([x0, z0], [x0 + 1023, z0 + 1023]);
                        let mut s = 0i64;
                        for z in 0..1024 {
                            for x in 0..1024 {
                                s += tile.ground(x0 + x, z0 + z) as i64;
                            }
                        }
                        sum += s;
                        best = best.min(t.elapsed().as_secs_f64() * 1e9 / (1024.0 * 1024.0));
                    }
                    print!(", a tile column {best:.1} ns");
                }
                println!(" (check {sum})");
            }
        }
        Some("census") => {
            // Bytes a region keeps, with and without rock, in the mountains:
            // `census x <seed> <level> <rx> <rz>`.
            let (seed, level) = (arg(&a, 2, 1000u64), arg(&a, 3, 3usize));
            let (rx, rz) = (arg(&a, 4, 0i64), arg(&a, 5, 0i64));
            let size =
                (cubara_world::map::REGION_NODES as f64 * cubara_world::map::SPACING[level]) as i32;
            let (x0, z0) = (rx as i32 * size + 10, rz as i32 * size + 10);
            for (name, maps) in [
                ("plain", cubara_world::map::maps::Maps::new(seed)),
                ("rock ", cubara_world::map::maps::Maps::with_rock(seed)),
            ] {
                let view = maps.view(level, [x0, z0], [x0 + size - 20, z0 + size - 20]);
                let _ = view.ground_fit(x0, z0);
                let c = maps.census();
                println!(
                    "{name} level {level}: {} regions, {} bytes a region",
                    c[level].0,
                    c[level].1 / c[level].0.max(1)
                );
            }
        }
        Some("rangeplace") => {
            // The prototype's place for its pictures: the best young range within
            // 1,500 km of the origin, on a lattice of 25 km: `rangeplace x <seed>`.
            let seed = arg(&a, 2, 1000u64);
            let s = RangeSteepness::new(seed);
            let near = s.near([0.0, 0.0], [0.0, 0.0]);
            let land = LandField::new(seed);
            let (mut best, mut at) = (0.0f64, (0.0f64, 0.0f64));
            for j in -60..60i64 {
                for i in -60..60i64 {
                    let (x, z) = (i as f64 * 25_000.0, j as f64 * 25_000.0);
                    if land.sample(x, z).0 < 0.15 {
                        continue;
                    }
                    let (m, age) = s.range_and_age(&near, x, z);
                    let sc = m * (0.3 + age) - 1e-6 * (i * i + j * j) as f64;
                    if sc > best {
                        best = sc;
                        at = (x, z);
                    }
                }
            }
            println!("{} {}", at.0, at.1);
        }
        Some("heights") => {
            // The ground of map level 3 on a square, for a picture:
            // `heights x <seed> <plain|rock> <cx> <cz> <side blocks> <n> <file>`;
            // n x n little-endian i32, 1/256 block, row by row from the low z.
            let seed = arg(&a, 2, 1000u64);
            let rock = a.get(3).map(String::as_str) == Some("rock");
            let (cx, cz, side, n) = (
                arg(&a, 4, 0.0f64),
                arg(&a, 5, 0.0f64),
                arg(&a, 6, 16000.0f64),
                arg(&a, 7, 512usize),
            );
            let maps = if rock {
                cubara_world::map::maps::Maps::with_rock(seed)
            } else {
                cubara_world::map::maps::Maps::new(seed)
            };
            let (x0, z0) = ((cx - side / 2.0) as i32, (cz - side / 2.0) as i32);
            let view = maps.view(3, [x0, z0], [x0 + side as i32 + 8, z0 + side as i32 + 8]);
            let mut out = Vec::with_capacity(n * n * 4);
            for j in 0..n {
                for i in 0..n {
                    let (x, z) = (
                        x0 + (i as f64 * side / n as f64) as i32,
                        z0 + (j as f64 * side / n as f64) as i32,
                    );
                    out.extend_from_slice(
                        &view
                            .ground_fit(x - x.rem_euclid(4), z - z.rem_euclid(4))
                            .to_le_bytes(),
                    );
                }
            }
            std::fs::write(&a[8], out).expect("write");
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
