//! What the query of the rivers costs (`docs/PHASE3_ARCHITECTURE.md` §12.17, #353).
//!
//! ```text
//! cargo run --release -p cubara-world --example hydro_cost -- near <seed> [rock]
//! cargo run --release -p cubara-world --example hydro_cost -- bytes <seed>
//! cargo run --release -p cubara-world --example hydro_cost -- start <seed> <reach blocks>
//! ```
//!
//! `near`: the time of `Hydro::near` with a warm cache, median and percentiles,
//! over points scattered round the spawn. `bytes`: what the lists of river nodes
//! take per region on every map level. `start`: which regions a start at the
//! spawn makes (the count per map level).

use std::sync::Arc;
use std::time::Instant;

use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::{wanted, Maps};
use cubara_world::map::{REGION_NODES, SPACING};

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn maps(seed: u64, rock: bool) -> Arc<Maps> {
    if std::env::var_os("LAKES").is_some() {
        Maps::with_lakes(seed)
    } else if rock {
        Maps::with_rock(seed)
    } else {
        Maps::new(seed)
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed = arg(&a, 1, 1000u64);
    match a.first().map(String::as_str) {
        Some("near") => {
            let m = maps(seed, a.get(2).is_some_and(|s| s == "rock"));
            // The view's regions of all levels, made first (a warm cache).
            let w = wanted([0.0, 0.0], [0.0, 0.0], 24_000.0);
            while m.make_next(&w) {}
            let h = Hydro::new(m);
            let mut out = Near::default();
            for radius in [8.0, 64.0, 512.0] {
                let mut times = Vec::new();
                let (mut with, mut x) = (0usize, 0x2545f4914f6cdd1du64);
                for _ in 0..20_000 {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    let (px, pz) = (
                        (x % 40_000) as f64 - 20_000.0,
                        ((x >> 20) % 40_000) as f64 - 20_000.0,
                    );
                    let t = Instant::now();
                    h.near_into(px, pz, radius, 0, &mut out);
                    times.push(t.elapsed().as_nanos() as u64);
                    with += !out.is_empty() as usize;
                }
                times.sort_unstable();
                let p = |q: usize| times[times.len() * q / 100] as f64 / 1e3;
                println!(
                    "radius {radius}: median {:.2} us, p90 {:.2} us, p99 {:.1} us; {:.1}% of the points find a river",
                    p(50),
                    p(90),
                    p(99),
                    with as f64 / 200.0
                );
            }
        }
        Some("walk") => {
            // Tiles of 16 x 16 blocks one after the other (a walk, or the chunks of
            // a row), with one `Near` kept: the lines met are remembered.
            let m = maps(seed, false);
            let w = wanted([0.0, 0.0], [0.0, 0.0], 24_000.0);
            while m.make_next(&w) {}
            let h = Hydro::new(m);
            let mut out = Near::default();
            for row in 0..4 {
                let z = -8_000.0 + row as f64 * 5_000.0;
                let mut times = Vec::new();
                let mut with = 0usize;
                for k in 0..1250 {
                    let x = -10_000.0 + k as f64 * 16.0;
                    let t = Instant::now();
                    h.near_area([x, z], [x + 16.0, z + 16.0], 0, &mut out);
                    times.push(t.elapsed().as_nanos() as u64);
                    with += !out.is_empty() as usize;
                }
                times.sort_unstable();
                let p = |q: usize| times[times.len() * q / 100] as f64 / 1e3;
                println!(
                    "row {row}: median {:.2} us, p90 {:.2} us, p99 {:.1} us; {:.1}% of the tiles hold a river",
                    p(50), p(90), p(99), with as f64 / 12.5
                );
            }
        }
        Some("bytes") => {
            let m = maps(seed, false);
            let w = wanted([0.0, 0.0], [0.0, 0.0], 24_000.0);
            while m.make_next(&w) {}
            // Per map level: regions made, nodes in their lists, bytes.
            let mut per = [(0usize, 0usize, 0usize); 4];
            for k in w.keys() {
                let made = m.made(*k);
                let l = k.level as usize;
                per[l].0 += 1;
                per[l].1 += made.water.nodes.len();
                per[l].2 += made.water.bytes();
            }
            // A full view (§12.7): map level 3 to 30 km, 2 to 90 km, 1 to 262 km, 0 beyond.
            let full = [4usize, 13, 94, 674];
            let mut total = 0.0;
            for l in 0..4 {
                let (n, nodes, bytes) = per[l];
                if n == 0 {
                    continue;
                }
                let avg = bytes as f64 / n as f64;
                println!(
                    "map level {l}: {n} regions, {:.0} river nodes and {:.1} KB a region",
                    nodes as f64 / n as f64,
                    avg / 1024.0
                );
                total += avg * full[l] as f64;
            }
            println!(
                "a full view (4 + 13 + 94 + 674 regions of map levels 0 to 3): {:.1} MB; one node is {} bytes",
                total / 1e6,
                std::mem::size_of::<cubara_world::map::rivers::RiverNode>()
            );
            let _ = (REGION_NODES, SPACING);
        }
        Some("start") => {
            let reach = arg(&a, 2, 30_000.0f64);
            let m = maps(seed, false);
            let t = Instant::now();
            let w = wanted([0.0, 0.0], [0.0, 0.0], reach);
            let listed = w.keys().len();
            while m.make_next(&w) {}
            let c = m.census();
            println!(
                "reach {reach}: {listed} regions wanted, made in {:.1} s; kept per map level (regions, bytes): {:?}",
                t.elapsed().as_secs_f64(),
                c
            );
        }
        other => panic!("near, bytes or start, not {other:?}"),
    }
}
