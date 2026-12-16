//! Scratch: where do the sight rays of some pixels meet the sea? Not committed.
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};

fn main() {
    let g = WorldGen::new(DEFAULT_SEED);
    let (sx, sz) = (22000, -23024);
    let eye = [
        sx as f64 + 0.5,
        (g.column_top(sx, sz) + 1) as f64 + 1.62,
        sz as f64 + 0.5,
    ];
    println!("eye {eye:?}, ground there {}", g.surface_height(sx, sz));
    let l = (1.0f64 + 0.0025).sqrt();
    let f = [1.0 / l, -0.05 / l, 0.0];
    let right = [0.0, 0.0, 1.0];
    let up = [
        right[1] * f[2] - right[2] * f[1],
        right[2] * f[0] - right[0] * f[2],
        right[0] * f[1] - right[1] * f[0],
    ];
    let t = (30f64).to_radians().tan();
    for (px, py) in [
        (410, 414),
        (310, 412),
        (632, 411),
        (955, 412),
        (1060, 413),
        (520, 413),
        (300, 414),
        (700, 414),
        (200, 414),
    ] {
        let nx = (px as f64 + 0.5 - 800.0) / 800.0 * t * 16.0 / 9.0;
        let ny = (450.0 - (py as f64 + 0.5)) / 450.0 * t;
        let d: Vec<f64> = (0..3).map(|i| f[i] + nx * right[i] + ny * up[i]).collect();
        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let d: Vec<f64> = d.iter().map(|v| v / n).collect();
        // march
        let (mut dist, mut min_clear, mut at) = (1.0f64, f64::MAX, 0.0);
        let mut hit = None;
        while dist < 120_000.0 {
            let p = [
                eye[0] + d[0] * dist,
                eye[1] + d[1] * dist,
                eye[2] + d[2] * dist,
            ];
            let s = g.surface_height(p[0].floor() as i32, p[2].floor() as i32);
            let top = (s.max(SEA_LEVEL)) as f64 + 1.0;
            let clear = p[1] - top;
            if clear < min_clear {
                min_clear = clear;
                at = dist;
            }
            if clear <= 0.0 {
                hit = Some((dist, p, s));
                break;
            }
            dist *= 1.003;
            dist += 0.5;
        }
        match hit {
            Some((dist, p, s)) => println!("pixel ({px},{py}): hits at {dist:.0} blocks, ({:.0},{:.0}); ground {s} (sea {SEA_LEVEL}): {}", p[0], p[2], if s >= SEA_LEVEL { "LAND" } else { "sea" }),
            None => println!("pixel ({px},{py}): no hit within 120 km; closest approach {min_clear:.1} above the water/ground top at {at:.0}"),
        }
    }
}
