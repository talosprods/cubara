//! A map from above with the canyons in it, and a table of them (canyon trial).
//!
//! ```text
//! cargo run --release -p cubara-world --example canyon_map -- <seed> <x km> <z km> <width km> <file.png> [rock]
//! ```

#[path = "map_regions/png.rs"]
mod png;

use cubara_world::map::maps::Maps;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a[1].parse().unwrap();
    let (x0, z0, w): (f64, f64, f64) = (
        a[2].parse().unwrap(),
        a[3].parse().unwrap(),
        a[4].parse().unwrap(),
    );
    let maps = if a.get(6).is_some() {
        Maps::with_rock(seed)
    } else {
        Maps::new(seed)
    };
    let (min, max) = (
        [(x0 * 1000.0) as i32, (z0 * 1000.0) as i32],
        [((x0 + w) * 1000.0) as i32, ((z0 + w) * 1000.0) as i32],
    );
    let table = maps.canyon_table(min, max);
    println!("{} canyons touch the area", table.len());
    for (k, c) in table.iter().enumerate() {
        println!(
            "{k}: {} start ({:.0}, {:.0}) end ({:.0}, {:.0}) length {:.0} depth {:.0} floor half {:.1} rim to rim {:.0} floor {:.0} land {:.0}",
            if c.narrow { "narrow" } else { "wide" },
            c.start[0], c.start[1], c.end[0], c.end[1], c.length, c.depth, c.half_floor, c.rim_to_rim, c.floor_mid, c.land_mid
        );
    }
    if let Some(k) = std::env::var("CANYON").ok().and_then(|v| v.parse::<usize>().ok()) {
        let c = &table[k];
        let (dx, dz) = ((c.end[0] - c.start[0]) / c.length, (c.end[1] - c.start[1]) / c.length);
        let v = maps.view(2, [min[0] - 20000, min[1] - 20000], [max[0] + 20000, max[1] + 20000]);
        for p in &c.points {
            let (px, pz) = (p[0], p[1]);
            let mut line = format!("  ({px:.0}, {pz:.0}) floor {:.0} ground:", p[2]);
            let mut o = -600.0;
            while o <= 600.0 {
                let g = f64::from(v.ground_lod((px - dz * o) as i32, (pz + dx * o) as i32)) / 256.0;
                line += &format!(" {o:.0}:{g:.0}");
                o += 40.0;
            }
            println!("{line}");
            let mut far = String::from("    wide:");
            let mut o = -3000.0;
            while o <= 3000.0 {
                let g = f64::from(v.ground_lod((px - dz * o) as i32, (pz + dx * o) as i32)) / 256.0;
                far += &format!(" {o:.0}:{g:.0}");
                o += 250.0;
            }
            println!("{far}");
        }
        return;
    }
    let px = 1024usize;
    let step = (max[0] - min[0]) as f64 / px as f64;
    let view = maps.view(2, min, max);
    let h = |i: usize, j: usize| {
        view.ground_lod(min[0] + (i as f64 * step) as i32, min[1] + (j as f64 * step) as i32)
            as f64
            / 256.0
    };
    let mut rgb = vec![0u8; px * px * 3];
    for j in 0..px - 1 {
        for i in 0..px - 1 {
            let g = h(i, j);
            // Hill shade: light from the north west.
            let shade = (0.5 + (h(i, j) - h(i + 1, j + 1)) / (step * 1.5 + 1.0) * 0.5).clamp(0.0, 1.0);
            let v = if g <= 0.5 {
                [40.0, 70.0, 130.0]
            } else {
                let k = (g / 1500.0).clamp(0.0, 1.0);
                [90.0 + 120.0 * k, 130.0 + 70.0 * k, 70.0 + 140.0 * k]
            };
            let o = (j * px + i) * 3;
            for c in 0..3 {
                rgb[o + c] = (v[c] * (0.4 + 0.9 * shade)).min(255.0) as u8;
            }
        }
    }
    // The lines.
    for c in &table {
        let n = 400;
        for s in 0..=n {
            let t = s as f64 / n as f64;
            let (x, z) = (
                c.start[0] + (c.end[0] - c.start[0]) * t,
                c.start[1] + (c.end[1] - c.start[1]) * t,
            );
            let (i, j) = (
                ((x - f64::from(min[0])) / step) as i64,
                ((z - f64::from(min[1])) / step) as i64,
            );
            for (di, dj) in [(0, 0), (1, 0), (0, 1)] {
                let (i, j) = (i + di, j + dj);
                if (0..px as i64).contains(&i) && (0..px as i64).contains(&j) {
                    let o = (j as usize * px + i as usize) * 3;
                    rgb[o..o + 3].copy_from_slice(if c.narrow { &[255, 40, 40] } else { &[255, 220, 0] });
                }
            }
        }
    }
    std::fs::write(&a[5], png::encode(px, px, &rgb)).unwrap();
}
