//! The maps with ranges and plateau rings: timing, dumps and pictures
//! (`docs/PHASE3_ARCHITECTURE.md` §12.4, issue #351).
//!
//! The same commands as `map_regions`, with the steepness named first:
//! `plain`, `ranges` (the prototype's ranges, no plateau rings: what the
//! comparison with the prototype runs on) or `full` (ranges and rings).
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
    check, PlainSteepness, RangeSteepness, RegionBuilder, Steepness, LEVELS, MARGIN,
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
            other => panic!("plain, ranges or full, not {other}"),
        }
    };
}

fn time<S: Steepness>(b: &mut RegionBuilder<S>) {
    for level in 0..LEVELS {
        let _ = b.build(level, 0, 0, MARGIN[level]);
        let mut best = f64::MAX;
        for _ in 0..3 {
            let t = Instant::now();
            let _ = b.build(level, 0, 0, MARGIN[level]);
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
