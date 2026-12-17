//! The path of the canyon film (tour only, never merged): over the flat top,
//! over the rim and down, along the river, and out again over the far wall.
//!
//! ```text
//! cargo run --release -p cubara-world --example canyon_path -- <file.txt> [start along, blocks] [side +1 or -1]
//! ```
//!
//! File: the seconds between two rows (0.1), then `x y z yaw pitch roll` a
//! row (radians), as `--tour` reads it. Prints the canyon it chose, the least
//! distance to the ground, the fastest turn and the most roll.

use cubara_world::{WorldGen, SEA_LEVEL, DEFAULT_SEED};

const DT: f64 = 0.1;
const SECONDS: f64 = 18.0;
/// The least distance to the ground or a wall, blocks (the brief asks 8).
const CLEAR: f64 = 11.0;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let file = a.get(1).expect("the file to write");
    let gen = WorldGen::new(DEFAULT_SEED);
    let table = gen.maps().canyon_table([-6000, -6000], [6000, 24000]);
    // The canyon of the pictures (v3/v4 `1-wide-rim-along`): the wide one whose
    // line passes nearest the point (3097, 449).
    let near = |c: &cubara_world::map::canyon::Summary| {
        c.line
            .iter()
            .map(|p| ((p[0] - 3097.0).powi(2) + (p[1] - 449.0).powi(2)).sqrt())
            .fold(f64::MAX, f64::min)
    };
    let c = table
        .iter()
        .filter(|c| !c.narrow)
        .min_by(|x, y| near(x).total_cmp(&near(y)))
        .expect("a wide canyon");
    let line = &c.line;
    let n = line.len();
    println!(
        "canyon: start ({:.0}, {:.0}) end ({:.0}, {:.0}) length {:.0} depth {:.0} floor half {:.1} wall {:.0} rim to rim {:.0}; {n} line samples",
        c.start[0], c.start[1], c.end[0], c.end[1], c.length, c.depth, c.half_floor, c.wall_w, c.rim_to_rim
    );
    // Side canyons: narrow ones whose start or end lies within 500 of the line.
    for (k, s) in table.iter().enumerate().filter(|(_, s)| s.narrow) {
        for e in [s.start, s.end] {
            let (i, d) = line
                .iter()
                .enumerate()
                .map(|(i, p)| (i, ((p[0] - e[0]).powi(2) + (p[1] - e[1]).powi(2)).sqrt()))
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .unwrap();
            if d < 500.0 {
                println!("side canyon {k}: an end {d:.0} from the line at along {}", i * 40);
            }
        }
    }
    let rim_half = c.half_floor + c.wall_w;
    let (near_i, near_d) = line
        .iter()
        .enumerate()
        .map(|(i, p)| (i, ((p[0] - 3097.0).powi(2) + (p[1] - 449.0).powi(2)).sqrt()))
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .unwrap();
    println!("nearest to the picture's point: along {} at {near_d:.0}; land mid {:.0} (CANYON_TOP)", near_i * 40, c.land_mid);
    let s0: f64 = a
        .get(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or((near_i as f64 * 40.0 - 300.0).max(0.0));
    let side: f64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(-1.0);

    // The line as a smooth curve of `along` (blocks): Catmull-Rom over its samples.
    let at = |s: f64| -> [f64; 4] {
        let f = (s / 40.0).clamp(0.0, (n - 1) as f64);
        let (i, k) = (f.floor() as i64, f.fract());
        let row = |j: i64| line[j.clamp(0, n as i64 - 1) as usize];
        std::array::from_fn(|d| {
            let (p, q, r, t) = (row(i - 1)[d], row(i)[d], row(i + 1)[d], row(i + 2)[d]);
            q + 0.5 * k * (r - p + k * (2.0 * p - 5.0 * q + 4.0 * r - t + k * (3.0 * (q - r) + t - p)))
        })
    };
    let heading = |s: f64| {
        let (p, q) = (at(s - 20.0), at(s + 20.0));
        (q[1] - p[1]).atan2(q[0] - p[0])
    };
    // The place at `along` and `across` (positive to the right of the travel).
    let place = |s: f64, o: f64| -> (f64, f64) {
        let p = at(s);
        let h = heading(s);
        (p[0] - side * o * h.sin(), p[1] + side * o * h.cos())
    };
    let abs = |v: f64| v + f64::from(SEA_LEVEL);
    let land = |s: f64| abs(at(s)[3]);
    let floor = |s: f64| abs(at(s)[2]);

    // Keyframes: (seconds, along, across, height over sea in blocks). Across is
    // measured from the line, the rim at `rim_half`.
    let r = rim_half;
    // The eye begins 230 before the rim, 18 above the grass, nearly square to the
    // rim; the dive turns into the canyon; by the river 17 above the floor
    // (14 to 20 above the water); the climb ends 60 above the rim, held a second.
    // 18 above the grass where the eye is, not above the line's land value.
    let top = |s: f64, o: f64| {
        let (x, z) = place(s, o);
        f64::from(gen.surface_height(x.round() as i32, z.round() as i32)) + 1.0 + 18.0
    };
    let by = |s: f64| floor(s) + 17.0;
    let k: Vec<(f64, f64, f64, f64)> = vec![
        (0.0, s0, r + 230.0, top(s0, r + 230.0)),
        (2.0, s0 + 15.0, r + 120.0, top(s0 + 15.0, r + 120.0)),
        (4.0, s0 + 45.0, r + 10.0, top(s0 + 45.0, r + 10.0)),
        (6.0, s0 + 110.0, 0.5 * r, 0.5 * (top(s0 + 110.0, 0.5 * r).max(land(s0 + 110.0) - 100.0) + by(s0 + 170.0))),
        (7.5, s0 + 170.0, 0.2 * r, by(s0 + 170.0) + 12.0),
        (9.0, s0 + 230.0, 0.05 * r, by(s0 + 230.0)),
        (11.0, s0 + 280.0, -0.1 * r, by(s0 + 280.0)),
        (13.0, s0 + 330.0, 0.1 * r, by(s0 + 330.0)),
        (15.0, s0 + 395.0, -0.45 * r, 0.5 * (by(s0 + 395.0) + land(s0 + 395.0)) - 20.0),
        (17.0, s0 + 440.0, -0.95 * r, land(s0 + 440.0) + 60.0),
        (18.0, s0 + 450.0, -0.98 * r, land(s0 + 450.0) + 62.0),
    ];
    let spline = |col: &dyn Fn(&(f64, f64, f64, f64)) -> f64| natural_spline(&k.iter().map(|q| (q.0, col(q))).collect::<Vec<_>>());
    let (fs, fo, fy) = (spline(&|q| q.1), spline(&|q| q.2), spline(&|q| q.3));

    for sd in [1.0, -1.0] {
        let mut line = format!("side {sd}: ground over sea by across (land {:.0}):", land(s0) - 20.0);
        for o in [0.0, 100.0, 200.0, 300.0, 348.0, 400.0, 500.0, 580.0, 700.0] {
            let p = at(s0);
            let h = heading(s0);
            let (x, z) = (p[0] - sd * o * h.sin(), p[1] + sd * o * h.cos());
            line += &format!(" {o:.0}:{}", gen.surface_height(x as i32, z as i32) - SEA_LEVEL);
        }
        println!("{line}");
    }
    let rows = (SECONDS / DT).round() as usize + 1;
    let mut pos: Vec<[f64; 3]> = (0..rows)
        .map(|i| {
            let t = i as f64 * DT;
            let (x, z) = place(fs(t), fo(t));
            [x, fy(t), z]
        })
        .collect();

    // Distance to the ground or a wall: the surface within 28 blocks, 3D.
    let ground = |x: f64, z: f64| f64::from(gen.surface_height(x.round() as i32, z.round() as i32)) + 1.0;
    let clearance = |p: &[f64; 3]| -> f64 {
        let mut least = f64::MAX;
        let mut dz = -28.0;
        while dz <= 28.0 {
            let mut dx = -28.0;
            while dx <= 28.0 {
                let g = ground(p[0] + dx, p[2] + dz);
                // A column above the eye is a wall: its horizontal distance. One
                // below: the distance to its top.
                let h2 = dx * dx + dz * dz;
                least = least.min(if g > p[1] { h2.sqrt() } else { (h2 + (p[1] - g).powi(2)).sqrt() });
                dx += 4.0;
            }
            dz += 4.0;
        }
        least
    };
    // Raise the eye where it is too close, smooth, and look again.
    for round in 0..12 {
        let mut worst = f64::MAX;
        let mut need = vec![0.0f64; rows];
        for (i, p) in pos.iter().enumerate() {
            let cl = clearance(p);
            worst = worst.min(cl);
            if cl < CLEAR {
                need[i] = CLEAR - cl + 2.0;
            }
        }
        println!("round {round}: least distance {worst:.1}");
        if worst >= CLEAR {
            break;
        }
        // Lift with a soft shoulder: spread each lift over +-1 s.
        let mut lift = vec![0.0f64; rows];
        for i in 0..rows {
            for j in i.saturating_sub(12)..(i + 13).min(rows) {
                let w = 1.0 - (i as f64 - j as f64).abs() / 13.0;
                lift[i] = lift[i].max(need[j] * w.max(0.0).powf(0.5) + need[j] * 0.0);
            }
        }
        for i in 0..rows {
            pos[i][1] += lift[i];
        }
        smooth(&mut pos, 1, 3);
    }
    // Final smoothing of the height only keeps the clearance (it is a mean of
    // values that all cleared with room), and the least distance is printed.
    let least = pos.iter().map(&clearance).fold(f64::MAX, f64::min);
    println!("LEAST DISTANCE to the ground or a wall over the whole path: {least:.1} blocks");

    // The look. Heading of travel, the canyon's own along it: from the start the
    // eye looks where it goes, and from the rim on along the canyon.
    let travel: Vec<f64> = (0..rows)
        .map(|i| {
            let (a, b) = (pos[i.saturating_sub(2)], pos[(i + 2).min(rows - 1)]);
            (b[2] - a[2]).atan2(b[0] - a[0])
        })
        .collect();
    let mut yaw: Vec<f64> = Vec::new();
    for i in 0..rows {
        let t = i as f64 * DT;
        // Where the canyon runs, at the along of the row, in the travel's sense.
        let canyon = heading(fs(t) + 120.0);
        let w = smoothstep((t - 3.0) / 4.0);
        let mut y = travel[i];
        let d = angle_diff(canyon, y);
        y += d * w;
        if let Some(&prev) = yaw.last() {
            y = prev + angle_diff(y, prev);
        }
        yaw.push(y);
    }
    // Limit the turn to 28 degrees a second, then smooth (the limit is kept by
    // the smoothing, which only lowers rates).
    let max_step = 28f64.to_radians() * DT;
    for i in 1..rows {
        let d = (yaw[i] - yaw[i - 1]).clamp(-max_step, max_step);
        yaw[i] = yaw[i - 1] + d;
    }
    for _ in 0..3 {
        let copy = yaw.clone();
        for i in 1..rows - 1 {
            yaw[i] = 0.25 * copy[i - 1] + 0.5 * copy[i] + 0.25 * copy[i + 1];
        }
    }
    let pitch: Vec<f64> = (0..rows)
        .map(|i| {
            let t = i as f64 * DT;
            let deg = if t < 3.0 {
                -8.0
            } else if t < 4.0 {
                -8.0 - 5.0 * (t - 3.0)
            } else if t < 8.0 {
                -13.0 - 6.0 * smoothstep((t - 4.0) / 2.0) * (1.0 - smoothstep((t - 6.0) / 2.0))
            } else if t < 13.0 {
                -13.0
            } else {
                -13.0 + 4.0 * smoothstep((t - 13.0) / 5.0)
            };
            deg.to_radians()
        })
        .collect();
    let mut roll: Vec<f64> = (0..rows)
        .map(|i| {
            let (a, b) = (yaw[i.saturating_sub(1)], yaw[(i + 1).min(rows - 1)]);
            let rate = (b - a) / (2.0 * DT);
            (0.35 * rate).clamp(-7f64.to_radians(), 7f64.to_radians())
        })
        .collect();
    for _ in 0..4 {
        let copy = roll.clone();
        for i in 1..rows - 1 {
            roll[i] = 0.25 * copy[i - 1] + 0.5 * copy[i] + 0.25 * copy[i + 1];
        }
    }
    let rate = (1..rows)
        .map(|i| ((yaw[i] - yaw[i - 1]) / DT).abs())
        .fold(0.0, f64::max);
    let speed: Vec<f64> = (1..rows)
        .map(|i| {
            let d = [0, 1, 2].map(|c| pos[i][c] - pos[i - 1][c]);
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / DT
        })
        .collect();
    let jerk = (2..speed.len())
        .map(|i| (speed[i] - speed[i - 1]).abs() / DT)
        .fold(0.0, f64::max);
    println!(
        "turn at most {:.1} deg/s, roll at most {:.1} deg, speed {:.0} to {:.0} blocks/s (mean {:.0}), speed changes at most {:.0} blocks/s^2",
        rate.to_degrees(),
        roll.iter().fold(0.0f64, |m, v| m.max(v.abs())).to_degrees(),
        speed.iter().cloned().fold(f64::MAX, f64::min),
        speed.iter().cloned().fold(0.0, f64::max),
        speed.iter().sum::<f64>() / speed.len() as f64,
        jerk
    );
    let mut out = format!("{DT}\n");
    for i in 0..rows {
        out += &format!(
            "{:.4} {:.4} {:.4} {:.5} {:.5} {:.5}\n",
            pos[i][0], pos[i][1], pos[i][2], yaw[i], pitch[i], roll[i]
        );
    }
    std::fs::write(file, out).expect("the file is written");
    println!("wrote {file}: {rows} rows, {SECONDS} s; first eye {:.0} {:.0} {:.0}", pos[0][0], pos[0][1], pos[0][2]);
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn angle_diff(a: f64, b: f64) -> f64 {
    let d = (a - b) % std::f64::consts::TAU;
    if d > std::f64::consts::PI {
        d - std::f64::consts::TAU
    } else if d < -std::f64::consts::PI {
        d + std::f64::consts::TAU
    } else {
        d
    }
}

/// `passes` times a three-point mean of the column `col` of the rows (the ends fixed).
fn smooth(pos: &mut [[f64; 3]], col: usize, passes: usize) {
    for _ in 0..passes {
        let copy: Vec<f64> = pos.iter().map(|p| p[col]).collect();
        for i in 1..pos.len() - 1 {
            pos[i][col] = 0.25 * copy[i - 1] + 0.5 * copy[i] + 0.25 * copy[i + 1];
        }
    }
}

/// A natural cubic spline through `(t, v)` points: a function of `t`.
fn natural_spline(pts: &[(f64, f64)]) -> impl Fn(f64) -> f64 {
    let n = pts.len();
    let h: Vec<f64> = (0..n - 1).map(|i| pts[i + 1].0 - pts[i].0).collect();
    let mut m = vec![0.0; n];
    // Tridiagonal system for the second derivatives, the ends zero.
    let mut a = vec![0.0; n];
    let mut b = vec![1.0; n];
    let mut c = vec![0.0; n];
    let mut d = vec![0.0; n];
    for i in 1..n - 1 {
        a[i] = h[i - 1];
        b[i] = 2.0 * (h[i - 1] + h[i]);
        c[i] = h[i];
        d[i] = 6.0 * ((pts[i + 1].1 - pts[i].1) / h[i] - (pts[i].1 - pts[i - 1].1) / h[i - 1]);
    }
    for i in 1..n {
        let w = a[i] / b[i - 1];
        b[i] -= w * c[i - 1];
        d[i] -= w * d[i - 1];
    }
    m[n - 1] = d[n - 1] / b[n - 1];
    for i in (0..n - 1).rev() {
        m[i] = (d[i] - c[i] * m[i + 1]) / b[i];
    }
    let pts = pts.to_vec();
    move |t: f64| {
        let i = (0..n - 1).rev().find(|&i| t >= pts[i].0).unwrap_or(0);
        let (x0, x1) = (pts[i].0, pts[i + 1].0);
        let (hh, u, v) = (x1 - x0, x1 - t, t - x0);
        m[i] * u.powi(3) / (6.0 * hh)
            + m[i + 1] * v.powi(3) / (6.0 * hh)
            + (pts[i].1 / hh - m[i] * hh / 6.0) * u
            + (pts[i + 1].1 / hh - m[i + 1] * hh / 6.0) * v
    }
}
