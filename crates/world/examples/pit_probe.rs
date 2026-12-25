//! A tool of the pictures, not for main: what the columns of a place are, with the lake and river beside them.
use cubara_world::hydro::{lake_top, Hydro};
use cubara_world::WorldGen;
fn main() {
    let a: Vec<i64> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (seed, x0, x1, z0, z1, detail) = (
        a[0] as u64,
        a[1] as i32,
        a[2] as i32,
        a[3] as i32,
        a[4] as i32,
        a[5],
    );
    let gen = WorldGen::new(seed);
    let hydro = Hydro::new(gen.maps().clone());
    let near = hydro.near(f64::from((x0 + x1) / 2), f64::from((z0 + z1) / 2), 300.0);
    for l in near.lakes() {
        println!(
            "LAKE x {:.1} z {:.1} r {:.1} h/256 {:.2} top {:?} dry {} level {} id {:x}",
            l.x,
            l.z,
            l.r,
            l.h as f64 / 256.0,
            lake_top(l).map(|t| f64::from(t) / 256.0),
            l.dry,
            l.level,
            l.id
        );
    }
    for z in (z0..=z1).rev() {
        let mut line = String::new();
        for x in x0..=x1 {
            let c = gen.column(x, z);
            let (fx, fz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
            // The nearest river line (segment between two points of a piece).
            let mut best: Option<(f64, f64, u8, f32, u8, f64)> = None; // dist, bed, state, hw, level, q
            for (p, pts) in near.pieces() {
                for w in pts.windows(2) {
                    let (ax, az, bx, bz) = (w[0].x, w[0].z, w[1].x, w[1].z);
                    let (dx, dz) = (bx - ax, bz - az);
                    let len2 = dx * dx + dz * dz;
                    let t = if len2 > 0.0 {
                        (((fx - ax) * dx + (fz - az) * dz) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let d = ((fx - ax - t * dx).powi(2) + (fz - az - t * dz).powi(2)).sqrt();
                    if best.is_none_or(|b| d < b.0) {
                        let bed =
                            (f64::from(w[0].bed) * (1.0 - t) + f64::from(w[1].bed) * t) / 256.0;
                        let k = if t < 0.5 { 0 } else { 1 };
                        best = Some((d, bed, w[k].state, w[k].half_width, p.level, w[k].q as f64));
                    }
                }
            }
            let ch = match c.water_top {
                Some(_) if c.flow != 0 => 'r',
                Some(_) => '~',
                None => {
                    let d = 236 - c.top;
                    if d <= 0 {
                        '.'
                    } else {
                        char::from_digit(d.min(9) as u32, 10).unwrap()
                    }
                }
            };
            line.push(ch);
            if detail != 0 {
                let lk: Vec<String> = near
                    .lakes()
                    .iter()
                    .map(|l| {
                        format!(
                            "sdf {:.1} laketop {:?}",
                            l.sdf(fx, fz),
                            lake_top(l).map(|t| f64::from(t) / 256.0)
                        )
                    })
                    .collect();
                println!("COL {x} {z} surface {} top {} water {:?} fill16 {} flow {} | {} | line: dist {:.1} bed {:.2} state {} hw {:.1} lvl {} q {:.0}", c.surface, c.top, c.water_top, c.fill16, c.flow, lk.join("; "), best.map_or(-1.0, |b| b.0), best.map_or(-1.0, |b| b.1), best.map_or(9, |b| b.2), best.map_or(0.0, |b| b.3), best.map_or(9, |b| b.4), best.map_or(0.0, |b| b.5));
            }
        }
        if detail == 0 {
            println!("{z:8} {line}");
        }
    }
}
