//! The climate as pictures and numbers (`docs/PHASE3_ARCHITECTURE.md` §12.16,
//! issue #361).
//!
//! ```text
//! cargo run --release -p cubara-world --example climate_map -- quantiles
//! cargo run --release -p cubara-world --example climate_map -- time [seed]
//! ```

use cubara_world::climate::raw_fields;

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("quantiles") => {
            // The quantiles of the two raw fields over eight seeds: what the
            // tables' knots are read from.
            let (mut t, mut w) = (Vec::new(), Vec::new());
            for seed in 0..8u64 {
                let seed = 1000 * (seed + 1);
                for j in 0..160 {
                    for i in 0..160 {
                        let (x, z) = (i as f64 * 25_000.0, j as f64 * 25_000.0);
                        let (a, b) = raw_fields(seed, x - 2.0e6, z - 2.0e6);
                        t.push(a);
                        w.push(b);
                    }
                }
            }
            t.sort_by(|a, b| a.partial_cmp(b).unwrap());
            w.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for q in [
                0.0, 1.0, 5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 70.0, 80.0, 85.0, 90.0, 95.0, 99.0,
                100.0,
            ] {
                let k = ((t.len() - 1) as f64 * q / 100.0) as usize;
                println!("{q:5.1}%  t {:+.3}  w {:+.3}", t[k], w[k]);
            }
        }
        _ => {
            let _ = arg::<u64>(&a, 1, 1000);
            eprintln!("modes: quantiles | time");
        }
    }
}
