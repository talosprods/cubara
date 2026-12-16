//! The maps the land is grown from: timing, dumps and pictures
//! (`docs/PHASE3_ARCHITECTURE.md` §12, issue #350).
//!
//! ```text
//! cargo run --release -p cubara-world --example map_regions -- time [seed]
//! cargo run --release -p cubara-world --example map_regions -- sites <seed>
//! cargo run --release -p cubara-world --example map_regions -- dump <seed> <level> <rx> <rz> <file>
//! cargo run --release -p cubara-world --example map_regions -- picture <seed> <x km> <z km> <width km> <file.png> [exaggeration]
//! ```
//!
//! `time` prints the milliseconds one region of each map level takes with its
//! parents already made (the prototype: 95 / 17 / 6.4 / 5.7). `sites` prints the
//! regions the oracle comparison uses. `dump` writes one region's bytes, the format
//! the prototype's `dump` writes too. `picture` draws a map of the heights.

mod picture;
mod png;

use std::time::Instant;

use cubara_world::map::{check, PlainSteepness, RegionBuilder, LEVELS, REGION_NODES};

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn builder(seed: u64) -> RegionBuilder<PlainSteepness> {
    RegionBuilder::new(seed, PlainSteepness::new(seed))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("time") => {
            // Region (0, 0) of every map level, as the prototype's `time` does, so
            // the two can be run one after the other on the same machine.
            let seed = arg(&a, 1, 1000u64);
            let mut b = builder(seed);
            for level in 0..LEVELS {
                // Once to make the parents, then the best of three for the region's own time.
                let margin = cubara_world::map::MARGIN[level];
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
        Some("sites") => {
            let mut b = builder(arg(&a, 1, 1000u64));
            for (level, rx, rz) in check::sites(&mut b) {
                println!("{level} {rx} {rz}");
            }
        }
        Some("downhill") => {
            // Walk down from every land node of the sites' regions.
            let seed = arg(&a, 1, 1000u64);
            let mut b = builder(seed);
            for (level, rx, rz) in check::sites(&mut b) {
                let r = REGION_NODES as i64;
                let rect = (rx * r, rz * r, rx * r + r, rz * r + r);
                println!(
                    "level {level} region {rx} {rz}: {:?}",
                    check::downhill(&mut b, level, rect)
                );
            }
        }
        Some("basins") => {
            // The lowest way in to every closed basin, on map level `level`, over
            // `radius` regions of level 0 around the origin.
            let (seed, level, radius) = (arg(&a, 1, 1000u64), arg(&a, 2, 1usize), arg(&a, 3, 1i64));
            let mut b = builder(seed);
            let regions: Vec<(i64, i64)> = (-radius..radius)
                .flat_map(|z| (-radius..radius).map(move |x| (x, z)))
                .collect();
            let ways = check::basin_ways(&mut b, level, &regions, arg(&a, 4, usize::MAX));
            let worst = ways.iter().map(|w| w.below_rim()).fold(f64::MIN, f64::max);
            let deepest = ways.iter().map(|w| w.floor).fold(0.0, f64::min);
            for w in ways.iter().filter(|w| w.below_rim() > 0.0) {
                println!(
                    "  under its rim by {:.2} blocks: basin {:016x} found in level-0 region {:?}",
                    w.below_rim(),
                    w.id,
                    w.region
                );
            }
            let under = ways.iter().filter(|w| w.below_rim() > 0.0).count();
            let into_sea = ways.iter().filter(|w| w.spill <= 0.0).count();
            let ratio = ways
                .iter()
                .map(|w| w.below_rim() / w.span)
                .fold(f64::MIN, f64::max);
            let mut under_by: Vec<f64> = ways.iter().map(|w| w.below_rim()).collect();
            under_by.sort_by(|p, q| q.partial_cmp(p).unwrap());
            println!(
                "  worst five: {:?}; worst share of the span: {ratio:.4}",
                &under_by[..under_by.len().min(5)]
            );
            println!("seed {seed} level {level}: {} basins with a floor below the sea, deepest {deepest:.0}; way in below sea level {into_sea}; way in below the rim {under} (worst {worst:.1} blocks under it)", ways.len());
        }
        Some("land") => {
            // The sea share the constant gives, and how often the inland-sea rule fires.
            for seed in [1000u64, 2000, 3000, 4000, 5000, 6000] {
                let field = cubara_world::map::LandField::new(seed);
                let (mut sea, mut total) = (0, 0);
                for j in -50..50 {
                    for i in -50..50 {
                        total += 1;
                        sea += (field.sample(i as f64 * 60_000.0, j as f64 * 60_000.0).0 < 0.0)
                            as usize;
                    }
                }
                let mut seas = vec![];
                for steps in [11, 8, 6, 4] {
                    let f = cubara_world::map::LandField::with_inland_disc(seed, steps);
                    let n = (-24..24)
                        .flat_map(|j| (-24..24).map(move |i| (i, j)))
                        .filter(|&(i, j)| f.inland_sea(i, j).is_some())
                        .count();
                    seas.push(format!("disc {steps}: {n}"));
                }
                println!("seed {seed}: sea share {:.3} of {total} samples 60 km apart; inland seas in 48 x 48 cells of 196 km: {}", sea as f64 / total as f64, seas.join(", "));
            }
        }
        Some("picture") => {
            // seed, x km, z km, width km, file
            let seed = arg(&a, 1, 1000u64);
            let view = picture::View {
                x: arg(&a, 2, 0.0),
                z: arg(&a, 3, 0.0),
                km: arg(&a, 4, 1000.0),
                w: 1200,
                h: 900,
            };
            let exaggeration = arg(&a, 6, 5.0);
            let rgb = picture::draw(&mut builder(seed), &view, exaggeration);
            std::fs::write(&a[5], png::encode(view.w, view.h, &rgb)).expect("write");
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
