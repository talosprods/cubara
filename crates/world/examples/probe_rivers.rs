//! Scratch: places for the river pictures, by rule. Not committed.
use cubara_world::hydro::Hydro;
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};
fn main() {
    let g = WorldGen::new(DEFAULT_SEED);
    let h = Hydro::new(g.maps().clone());
    let mut near = cubara_world::hydro::Near::default();
    let mut best: [Option<(f64, [f64; 8])>; 3] = [None; 3]; // wide, brook, dry: (dist, x,z,dx,dz,hw)
    for gz in -40..=40 {
        for gx in -40..=40 {
            let (cx, cz) = (gx as f64 * 512.0, gz as f64 * 512.0);
            h.near_area([cx, cz], [cx + 512.0, cz + 512.0], 0, &mut near);
            for (_, pts) in near.pieces() {
                for w in pts.windows(2) {
                    let (p, q) = (&w[0], &w[1]);
                    let d = p.x.hypot(p.z);
                    let (dx, dz) = (q.x - p.x, q.z - p.z);
                    let l = dx.hypot(dz).max(1e-9);
                    let kind = if q.state == 1 && q.half_width >= 3.0 && p.bed > 256 * 3 {
                        0
                    } else if q.state == 1 && (1.0..=2.5).contains(&q.half_width) && p.bed > 256 * 3
                    {
                        1
                    } else if q.state == 2 && q.half_width >= 0.5 && p.bed > 256 * 3 {
                        2
                    } else {
                        continue;
                    };
                    // the point of the bank: 6 blocks beyond the edge, perpendicular
                    let hw = q.half_width as f64;
                    if best[kind].is_some_and(|b| d >= b.0) {
                        continue;
                    }
                    let (nx, nz) = (-dz / l, dx / l);
                    let (bx, bz) = (p.x + nx * (hw + 6.0), p.z + nz * (hw + 6.0));
                    let clean = (-6..=6).step_by(3).all(|a| {
                        (-6..=6).step_by(3).all(|b| {
                            let c = g.column(bx as i32 + a, bz as i32 + b);
                            c.top == c.surface
                        })
                    });
                    let ok = clean
                        && g.column(bx as i32, bz as i32).water_top.is_none()
                        && g.surface_height(bx as i32, bz as i32) > SEA_LEVEL + 3;
                    if ok && best[kind].map_or(true, |b| d < b.0) {
                        best[kind] = Some((
                            d,
                            [bx, bz, -nx, -nz, hw, p.bed as f64 / 256.0, dx / l, dz / l],
                        ));
                    }
                }
            }
        }
    }
    for (n, b) in ["WIDE", "BROOK", "DRYBED"].iter().zip(best) {
        match b {
            Some((d, v)) => println!("{n}: dist {d:.0} stand {},{} look {:.2},-0.08,{:.2} hw {:.1} bed {:.1} flow {:.2},{:.2}", v[0] as i32, v[1] as i32, v[2], v[3], v[4], v[5], v[6], v[7]),
            None => println!("{n}: none"),
        }
    }
}
