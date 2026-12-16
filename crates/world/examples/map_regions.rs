//! The maps the land is grown from: timing, dumps and pictures
//! (`docs/PHASE3_ARCHITECTURE.md` §12, issue #350).
//!
//! ```text
//! cargo run --release -p cubara-world --example map_regions -- time [seed]
//! cargo run --release -p cubara-world --example map_regions -- sites <seed>
//! cargo run --release -p cubara-world --example map_regions -- dump <seed> <level> <rx> <rz> <file>
//! cargo run --release -p cubara-world --example map_regions -- picture <seed> <x km> <z km> <width km> <file.png>
//! ```
//!
//! `time` prints the milliseconds one region of each map level takes with its
//! parents already made (the prototype: 95 / 17 / 6.4 / 5.7). `sites` prints the
//! regions the oracle comparison uses. `dump` writes one region's bytes, the format
//! the prototype's `dump` writes too. `picture` draws a map of the heights.

use std::time::Instant;

use cubara_world::map::{
    PlainSteepness, RegionBuilder, LEVELS, REGION_NODES, SPACING,
};

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn builder(seed: u64) -> RegionBuilder<PlainSteepness> {
    RegionBuilder::new(seed, PlainSteepness::new(seed))
}

/// The regions the comparison with the prototype uses: one near a coast and one
/// well inland, at every map level.
fn sites(b: &RegionBuilder<PlainSteepness>) -> Vec<(usize, i64, i64)> {
    let mut out = vec![];
    for (lo, hi) in [(0.03, 0.08), (0.25, 0.40)] {
        let (x, z) = b
            .land()
            .find_place(lo, hi, 16_000.0)
            .expect("a place of that kind");
        for level in 0..LEVELS {
            let r = REGION_NODES as f64 * SPACING[level];
            out.push((level, (x / r).floor() as i64, (z / r).floor() as i64));
        }
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("time") => {
            let seed = arg(&a, 1, 1000u64);
            let mut b = builder(seed);
            for (level, rx, rz) in sites(&b).into_iter().skip(LEVELS) {
                // Once to make the parents, once for the region's own time.
                let _ = b.build(level, rx, rz, cubara_world::map::MARGIN[level]);
                let t = Instant::now();
                let _ = b.build(level, rx, rz, cubara_world::map::MARGIN[level]);
                println!(
                    "map level {level}: {:.1} ms a region (region {rx} {rz})",
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        Some("sites") => {
            let b = builder(arg(&a, 1, 1000u64));
            for (level, rx, rz) in sites(&b) {
                println!("{level} {rx} {rz}");
            }
        }
        Some("dump") => {
            let (seed, level, rx, rz) = (
                arg(&a, 1, 1000u64),
                arg(&a, 2, 0usize),
                arg(&a, 3, 0i64),
                arg(&a, 4, 0i64),
            );
            let region = builder(seed).region(level, rx, rz);
            std::fs::write(&a[5], region.to_bytes()).expect("write");
            println!("{:016x}", region.fingerprint());
        }
        _ => eprintln!("see the top of this file"),
    }
}
