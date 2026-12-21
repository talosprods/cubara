//! How far from a land column the nearest wet river is (`water_is_never_far`,
//! issue #353, decision 11: the density of the rivers is the owner's question; the
//! numbers are reported, never tuned for).
//!
//! ```text
//! cargo run --release -p cubara-world --example water_far -- [seeds] [half side km] [step blocks]
//! ```
//!
//! For each seed: a square of land round the first inland place the land field
//! offers, columns every `step` blocks, the distance to the nearest wet river line
//! of map level 3, which holds every river (the sea is not counted). With `LAKES=1`
//! the maps make lakes and a lake that holds water counts as water too.

use cubara_world::climate::ClimateView;
use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::{wanted, Maps};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seeds: u64 = a.first().and_then(|s| s.parse().ok()).unwrap_or(8);
    let half: f64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10.0) * 1000.0;
    let step: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(128.0);
    let limit = 20_000.0;
    let mut all: Vec<f64> = Vec::new();
    let mut out = Near::default();
    println!(
        "seed: samples, within 1500 blocks, median, p90, p99, worst (blocks); never within {limit}"
    );
    for k in 0..seeds {
        let seed = 1000 + 1000 * k;
        let lakes = std::env::var_os("LAKES").is_some();
        let m = if lakes {
            Maps::with_lakes(seed)
        } else {
            Maps::new(seed)
        };
        let (cx, cz) = m.land().find_place(0.25, 0.40, 16_000.0).expect("inland");
        let w = wanted([cx, cz], [0.0, 0.0], half + 4_000.0);
        while m.make_next(&w) {}
        let h = Hydro::new(m.clone());
        let mut d: Vec<f64> = Vec::new();
        let mut wetness: Vec<i32> = Vec::new();
        let clim = ClimateView::over(
            &m,
            [(cx - half) as i32, (cz - half) as i32],
            [(cx + half) as i32 + 1, (cz + half) as i32 + 1],
        );
        let (mut land, mut none) = (0usize, 0usize);
        let n = (2.0 * half / step) as i64;
        for j in 0..n {
            for i in 0..n {
                let (x, z) = (cx - half + i as f64 * step, cz - half + j as f64 * step);
                if m.land_field(x, z).0 <= 0.0 {
                    continue;
                }
                land += 1;
                wetness.push(clim.at(x as i32, z as i32).wet);
                // With lakes (`LAKES=1`) the water is the river or a lake that holds
                // water, whichever is nearer (the lake's signed distance, which is
                // approximate: an ellipse twice as long as wide).
                let river = h.nearest_river(x, z, limit, &mut out);
                let lake = out
                    .lakes()
                    .iter()
                    .filter(|l| !l.dry)
                    .map(|l| l.sdf(x, z).max(0.0))
                    .fold(f64::MAX, f64::min);
                match (river, lake < limit) {
                    (Some(v), _) => d.push(v.min(lake)),
                    (None, true) => d.push(lake),
                    (None, false) => none += 1,
                }
            }
        }
        d.sort_by(|a, b| a.total_cmp(b));
        wetness.sort();
        let dry = wetness.iter().filter(|&&w| w < 250).count();
        println!("   humidity of the land (per-mille): median {}, p10 {}, p90 {}; {:.1}% dry (under 250)", wetness[wetness.len() / 2], wetness[wetness.len() / 10], wetness[wetness.len() * 9 / 10], 100.0 * dry as f64 / wetness.len() as f64);
        let p = |q: usize| {
            d.get(d.len().saturating_sub(1) * q / 100)
                .copied()
                .unwrap_or(f64::NAN)
        };
        let within = d.iter().filter(|&&v| v <= 1500.0).count();
        println!(
            "{seed}: {land} land columns, {:.1}% within 1500, median {:.0}, p90 {:.0}, p99 {:.0}, worst {:.0}; {none} never within {limit}",
            100.0 * within as f64 / land.max(1) as f64,
            p(50),
            p(90),
            p(99),
            d.last().copied().unwrap_or(f64::NAN)
        );
        all.extend(d);
        let _ = none;
    }
    all.sort_by(|a, b| a.total_cmp(b));
    let p = |q: usize| all[(all.len() - 1) * q / 100];
    let within = all.iter().filter(|&&v| v <= 1500.0).count();
    println!(
        "all {} columns: {:.1}% within 1500 blocks, median {:.0}, p90 {:.0}, p95 {:.0}, p99 {:.0}, worst {:.0}",
        all.len(),
        100.0 * within as f64 / all.len() as f64,
        p(50),
        p(90),
        p(95),
        p(99),
        all.last().unwrap()
    );
}
