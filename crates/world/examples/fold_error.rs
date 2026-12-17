//! How far the fold of the rock's tilt, mixed from the corners of a lattice, is from the exact one, by lattice width.
//! A measurement, never merged.
use cubara_world::map::maps::Maps;
use cubara_world::map::steepness::Steepness;

fn main() {
    for seed in [1000u64, 2000, 3000, cubara_world::World::new().seed()] {
        let maps = Maps::with_rock(seed);
        let s = maps.steepness();
        let near = s.near([0.0, 0.0], [0.0, 0.0]);
        // Places in the ranges: a coarse scan for a strong fold.
        let mut places = vec![];
        for i in -60..60i64 {
            for j in -60..60i64 {
                let (x, z) = (i as f64 * 9_000.0 + 137.0, j as f64 * 9_000.0 + 911.0);
                let f = s.fold(&near, 3, x, z);
                if f.abs() > 100.0 {
                    places.push((x, z, f));
                }
            }
        }
        let n = places.len();
        println!("seed {seed}: {n} places with a fold over 100 blocks");
        for h in [16.0f64, 32.0, 64.0, 128.0, 256.0, 512.0] {
            let mut errors = vec![];
            for (k, &(px, pz, _)) in places.iter().enumerate().step_by((n / 400).max(1)) {
                for m in 0..24 {
                    // Spread over 1,500 blocks round the place.
                    let a = (k * 31 + m * 101) as f64 * 0.618;
                    let b = (k * 17 + m * 211) as f64 * 0.414;
                    let (x, z) = (
                        px + (a.fract() - 0.5) * 1500.0,
                        pz + (b.fract() - 0.5) * 1500.0,
                    );
                    let (cx, cz) = ((x / h).floor() * h, (z / h).floor() * h);
                    let (u, v) = ((x - cx) / h, (z - cz) / h);
                    let c = |dx: f64, dz: f64| s.fold(&near, 3, cx + dx * h, cz + dz * h);
                    let mix = (c(0.0, 0.0) * (1.0 - u) + c(1.0, 0.0) * u) * (1.0 - v)
                        + (c(0.0, 1.0) * (1.0 - u) + c(1.0, 1.0) * u) * v;
                    errors.push((mix - s.fold(&near, 3, x, z)).abs());
                }
            }
            errors.sort_by(f64::total_cmp);
            let at = |q: f64| errors[((errors.len() - 1) as f64 * q) as usize];
            println!(
                "  lattice {h:4}: error p50 {:.4} p99 {:.4} max {:.4} blocks over {} points",
                at(0.5),
                at(0.99),
                at(1.0),
                errors.len()
            );
        }
    }
}
