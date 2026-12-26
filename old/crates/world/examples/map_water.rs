//! The water of the maps: dumps for the comparison with the prototype, timing and
//! counts (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353).
//!
//! ```text
//! cargo run --release -p cubara-world --example map_water -- dump <ranges|rock> <proto|lattice|exact> <seed> <level> <rx> <rz> <file>
//! cargo run --release -p cubara-world --example map_water -- sites <ranges|rock> <seed>
//! cargo run --release -p cubara-world --example map_water -- time <ranges|rock> [seed]
//! ```
//!
//! `dump` writes, for every node of the region in order, the water (8 bytes, little
//! endian), the state (1 byte: 0 never wet, 1 wet, 2 dried up) and the flags
//! (1 byte): what `worldmap dumpw` writes for the prototype's region.

use std::time::Instant;

use cubara_world::map::{check, RangeSteepness, RegionBuilder, Steepness, MARGIN, REGION_NODES};

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

/// A builder of the steepness `$kind` names, with the climate `$clim` names.
macro_rules! with_builder {
    ($kind:expr, $clim:expr, $seed:expr, |$b:ident| $body:expr) => {
        match $kind {
            "ranges" => {
                let mut $b = RegionBuilder::new($seed, RangeSteepness::ranges_only($seed));
                match $clim {
                    "proto" => $b = $b.with_prototype_climate(),
                    "exact" => $b = $b.with_exact_climate(),
                    _ => {}
                }
                $body
            }
            "rock" => {
                let mut $b =
                    RegionBuilder::new($seed, RangeSteepness::ranges_only($seed).with_rock());
                match $clim {
                    "proto" => $b = $b.with_prototype_climate(),
                    "exact" => $b = $b.with_exact_climate(),
                    _ => {}
                }
                $body
            }
            other => panic!("ranges or rock, not {other}"),
        }
    };
}

/// Nanoseconds this thread has run on a CPU (Linux: the scheduler's own count, so
/// other work on the machine does not count; hyper-threads still share a core),
/// else the wall clock.
fn cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse().ok())
        .unwrap_or_else(|| {
            static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            T0.get_or_init(Instant::now).elapsed().as_nanos() as u64
        })
}

fn time<S: Steepness>(b: &mut RegionBuilder<S>) {
    for (level, &margin) in MARGIN.iter().enumerate() {
        let _ = b.build(level, 0, 0, margin);
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = cpu_ns();
            let _ = b.build(level, 0, 0, margin);
            best = best.min((cpu_ns() - t) as f64 / 1e6);
        }
        println!("map level {level}: {best:.1} ms a region (CPU time, best of five)");
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let kind = a.get(1).map(String::as_str).unwrap_or("ranges");
    match a.first().map(String::as_str) {
        Some("sites") => {
            let seed = arg(&a, 2, 1000u64);
            with_builder!(
                kind,
                "lattice",
                seed,
                |b| for (level, rx, rz) in check::sites(&mut b) {
                    println!("{level} {rx} {rz}");
                }
            );
        }
        Some("lattice") => {
            // Region time of every map level for a lattice step, the same for
            // every level: `lattice <ranges|rock> <seed> <nodes>...`.
            let seed = arg(&a, 2, 1000u64);
            for n in a.iter().skip(3).filter_map(|s| s.parse::<i64>().ok()) {
                println!("lattice {n} nodes:");
                with_builder!(kind, "lattice", seed, |b| {
                    let mut b = b.with_lattice_nodes(n);
                    time(&mut b)
                });
            }
        }
        Some("time") => {
            // Best of three per map level: with the water, and without.
            let seed = arg(&a, 2, 1000u64);
            println!("with water:");
            with_builder!(kind, "lattice", seed, |b| time(&mut b));
            println!("with water and lakes:");
            with_builder!(kind, "lattice", seed, |b| {
                let mut b = b.with_lakes();
                time(&mut b)
            });
            println!("without water:");
            with_builder!(kind, "lattice", seed, |b| {
                let mut b = b.without_water();
                time(&mut b)
            });
        }
        Some("dump") => {
            let clim = a.get(2).map(String::as_str).unwrap_or("lattice");
            let (seed, level, rx, rz) = (
                arg(&a, 3, 1000u64),
                arg(&a, 4, 0usize),
                arg(&a, 5, 0i64),
                arg(&a, 6, 0i64),
            );
            let file = a.get(7).expect("a file");
            let lattice: Option<i64> = a.get(8).and_then(|s| s.parse().ok());
            with_builder!(kind, clim, seed, |b| {
                if let Some(n) = lattice {
                    b = b.with_lattice_nodes(n);
                }
                let r = b.region(level, rx, rz);
                let mut out = Vec::with_capacity(REGION_NODES * REGION_NODES * 10);
                for j in 0..REGION_NODES as i16 {
                    for i in 0..REGION_NODES as i16 {
                        let n = &r.grid.nodes[j as usize * REGION_NODES + i as usize];
                        let (q, s) = r.water.get(i, j).map_or((0, 0), |w| (w.q, w.state));
                        out.extend_from_slice(&q.to_le_bytes());
                        out.push(s);
                        out.push(n.flags);
                    }
                }
                std::fs::write(file, out).unwrap();
            });
        }
        other => panic!("dump, sites or time, not {other:?}"),
    }
}
