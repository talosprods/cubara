//! One large lake on the four map levels side by side (§12.18, #353 part 2): the
//! nodes coloured by their height against the lake's water level (blue: inside the
//! lake; pale: outside but at the water level or under it; green to brown: above it), the lake's outline in
//! white, every node as a red dot.
//!
//! ```text
//! cargo run --release -p cubara-world --example lake_levels -- <seed> <file.ppm>
//! ```

use cubara_world::map::lakes::Lake;
use cubara_world::map::{flag, RangeSteepness, RegionBuilder, REGION_NODES};

const SPACING: [f64; 4] = [16384.0, 2048.0, 256.0, 32.0];

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed: u64 = a[0].parse().unwrap();
    let mut b = RegionBuilder::new(seed, RangeSteepness::ranges_only(seed))
        .without_water()
        .with_lakes();
    let mut best: Option<Lake> = None;
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in &b.region(0, rx, rz).grid.lakes {
                if l.level == 0 && best.is_none_or(|m| l.r > m.r) {
                    best = Some(*l);
                }
            }
        }
    }
    let lake = best.expect("a lake");
    let span_all = 9.0 * lake.r;
    let px = 420usize;
    let gap = 8usize;
    let mut img = vec![255u8; (4 * px + 3 * gap) * px * 3];
    for level in 0..4 {
        let sp = SPACING[level];
        // Map level 3 is cut from a patch of 128 nodes: its panel shows the middle.
        let span = if level == 3 {
            span_all.min(3900.0)
        } else {
            span_all
        };
        let (x0, z0) = (lake.x - span / 2.0, lake.z - span / 2.0);
        let (i0, j0) = ((x0 / sp).floor() as i64 - 2, (z0 / sp).floor() as i64 - 2);
        let cells = (span / sp).ceil() as usize + 5;
        let g = b.patch(
            level,
            i0,
            j0,
            cells.min(REGION_NODES * 2),
            cells.min(REGION_NODES * 2),
        );
        for py in 0..px {
            for pxl in 0..px {
                let (x, z) = (
                    x0 + (pxl as f64 + 0.5) * span / px as f64,
                    z0 + (py as f64 + 0.5) * span / px as f64,
                );
                let (ci, cj) = ((x / sp).floor() as i64 - i0, (z / sp).floor() as i64 - j0);
                // The nearest node among the cell and its neighbours.
                let mut nearest = None;
                for dj in -1..=1 {
                    for di in -1..=1 {
                        let (i, j) = (ci + di, cj + dj);
                        if i < 0 || j < 0 || i >= g.w as i64 || j >= g.h as i64 {
                            continue;
                        }
                        let n = &g.nodes[j as usize * g.w + i as usize];
                        let d = (n.x - x).hypot(n.z - z);
                        if nearest.is_none_or(|(e, _)| d < e) {
                            nearest = Some((d, n));
                        }
                    }
                }
                let col = match nearest {
                    None => [200, 200, 200],
                    Some((_, n)) if n.flags & flag::SEA != 0 => [30, 70, 120],
                    Some((_, n)) => {
                        let over = ((n.key >> 20) - lake.h) as f64 / 256.0;
                        if lake.sdf(n.x, n.z) < 0.0 {
                            [40, 110, 210]
                        } else if over <= 0.0 {
                            [150, 200, 200]
                        } else {
                            let t = (over / 60.0).clamp(0.0, 1.0);
                            [
                                (110.0 + 90.0 * t) as u8,
                                (170.0 - 50.0 * t) as u8,
                                (80.0 - 30.0 * t) as u8,
                            ]
                        }
                    }
                };
                let mut col = col;
                if lake.sdf(x, z).abs() < 0.03 * lake.r {
                    col = [255, 255, 255];
                }
                let o = (py * (4 * px + 3 * gap) + level * (px + gap) + pxl) * 3;
                img[o..o + 3].copy_from_slice(&col);
            }
        }
        for n in &g.nodes {
            let (dx, dz) = ((n.x - x0) / span * px as f64, (n.z - z0) / span * px as f64);
            if dx >= 1.0 && dz >= 1.0 && dx < px as f64 - 2.0 && dz < px as f64 - 2.0 {
                for (ox, oz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let o = ((dz as usize + oz) * (4 * px + 3 * gap)
                        + level * (px + gap)
                        + dx as usize
                        + ox)
                        * 3;
                    img[o..o + 3].copy_from_slice(&[220, 0, 0]);
                }
            }
        }
    }
    let w = 4 * px + 3 * gap;
    let mut out = format!("P6\n{w} {px}\n255\n").into_bytes();
    out.extend_from_slice(&img);
    std::fs::write(&a[1], out).unwrap();
    println!(
        "lake at ({:.0}, {:.0}), radius {:.0} blocks, water level {:.1} blocks, window {:.0} blocks",
        lake.x, lake.z, lake.r, lake.h as f64 / 256.0, span_all
    );
}
