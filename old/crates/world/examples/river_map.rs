//! The rivers of a seed as a picture (issue #353, step 5): the ground shaded by
//! height, the sea blue, wet rivers blue at their width (at least one pixel), dry
//! beds brown. Drawn from the query (`Hydro::near_area`), not from the maps.
//!
//! ```text
//! cargo run --release -p cubara-world --example river_map -- <seed> <x km> <z km> <span km> <file.ppm> [width px]
//! ```
//! `<x km> <z km>` is the centre; `inland` as `<x km>` takes the first inland place.

use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::cache::RegionKey;
use cubara_world::map::maps::{wanted, Maps};
use cubara_world::map::node::wet_state;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed: u64 = a[0].parse().unwrap();
    let span = a[3].parse::<f64>().unwrap() * 1000.0;
    let w: usize = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let h = w * 3 / 4;
    // `LAKES=1`: the maps make lakes, and the picture shows those of the query.
    let m = if std::env::var_os("LAKES").is_some() {
        Maps::with_lakes(seed)
    } else {
        Maps::new(seed)
    };
    let (cx, cz) = if a[1] == "outlet" {
        // Where the largest river that leaves the largest lake of map level 0
        // starts on its shore.
        let mut best: Option<cubara_world::map::lakes::Lake> = None;
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in m.made(RegionKey::new(0, rx, rz)).lakes.iter() {
                    if l.level == 0 && best.is_none_or(|b| l.r > b.r) {
                        best = Some(*l);
                    }
                }
            }
        }
        let l = best.expect("a lake of map level 0 (LAKES=1)");
        let wn = wanted([l.x, l.z], [0.0, 0.0], 6.0 * l.r);
        while m.make_next(&wn) {}
        let mut near = Near::default();
        let e = 4.0 * l.r;
        Hydro::new(m.clone()).near_area([l.x - e, l.z - e], [l.x + e, l.z + e], 0, &mut near);
        let mut at = (l.x, l.z, 0i64);
        for (_, pts) in near.pieces() {
            if l.sdf(pts[0].x, pts[0].z).abs() < 0.01 && pts[0].q > at.2 {
                at = (pts[0].x, pts[0].z, pts[0].q);
            }
        }
        println!(
            "outlet of the lake: water {} at {:.0} {:.0}",
            at.2, at.0, at.1
        );
        (at.0, at.1)
    } else if a[1] == "lake" {
        // The largest lake of map level 0 in the nine regions round the origin.
        let mut best: Option<cubara_world::map::lakes::Lake> = None;
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in m.made(RegionKey::new(0, rx, rz)).lakes.iter() {
                    if l.level == 0 && best.is_none_or(|b| l.r > b.r) {
                        best = Some(*l);
                    }
                }
            }
        }
        let l = best.expect("a lake of map level 0 (LAKES=1)");
        println!(
            "lake r {:.0} blocks, {}",
            l.r,
            if l.dry { "dry" } else { "water" }
        );
        (l.x, l.z)
    } else if a[1] == "inland" {
        m.land().find_place(0.25, 0.40, 16_000.0).expect("inland")
    } else {
        (
            a[1].parse::<f64>().unwrap() * 1000.0,
            a[2].parse::<f64>().unwrap() * 1000.0,
        )
    };
    let mpp = span / w as f64;
    let (x0, z0) = (cx - span / 2.0, cz - mpp * h as f64 / 2.0);
    let (x1, z1) = (x0 + span, z0 + mpp * h as f64);
    let wn = wanted([cx, cz], [0.0, 0.0], span);
    while m.make_next(&wn) {}
    let q = mpp.max(1.0) as i32;
    let view = m.view_lod(
        q,
        [x0 as i32 - 64, z0 as i32 - 64],
        [x1 as i32 + 64, z1 as i32 + 64],
    );
    let g = |i: usize, j: usize| {
        view.ground_lod(
            (x0 + (i as f64 + 0.5) * mpp) as i32,
            (z0 + (j as f64 + 0.5) * mpp) as i32,
        ) as f64
            / 256.0
    };
    let mut img = vec![0u8; w * h * 3];
    for j in 0..h {
        for i in 0..w {
            let e = g(i, j);
            let c = if e <= 0.0 {
                let d = (-e / 120.0).clamp(0.0, 1.0).sqrt();
                [
                    (120.0 - 90.0 * d) as u8,
                    (170.0 - 100.0 * d) as u8,
                    (200.0 - 80.0 * d) as u8,
                ]
            } else {
                let t = (e / 900.0).clamp(0.0, 1.0);
                let shade = (1.0
                    + 0.5 * (g(i.saturating_sub(1), j) - g((i + 1).min(w - 1), j)) / (2.0 * mpp))
                    .clamp(0.6, 1.3);
                let base = [
                    196.0
                        + (110.0 - 196.0) * t.min(0.5) * 2.0
                        + if t > 0.5 { 70.0 * (t - 0.5) } else { 0.0 },
                    180.0
                        + (140.0 - 180.0) * t.min(0.5) * 2.0
                        + if t > 0.5 { 40.0 * (t - 0.5) } else { 0.0 },
                    120.0
                        + (80.0 - 120.0) * t.min(0.5) * 2.0
                        + if t > 0.5 { 40.0 * (t - 0.5) } else { 0.0 },
                ];
                [
                    (base[0] * shade).min(255.0) as u8,
                    (base[1] * shade).min(255.0) as u8,
                    (base[2] * shade).min(255.0) as u8,
                ]
            };
            img[(j * w + i) * 3..][..3].copy_from_slice(&c);
        }
    }
    let hy = Hydro::new(m.clone());
    let mut near = Near::default();
    hy.near_area([x0, z0], [x1, z1], q, &mut near);
    // Lakes: water where the outline holds it, pale bare ground where it is dry.
    for l in near.lakes() {
        for j in 0..h {
            for i in 0..w {
                let (x, z) = (x0 + (i as f64 + 0.5) * mpp, z0 + (j as f64 + 0.5) * mpp);
                if l.sdf(x, z) < 0.0 {
                    let c = if l.dry {
                        [225, 215, 190]
                    } else {
                        [20, 70, 190]
                    };
                    img[(j * w + i) * 3..][..3].copy_from_slice(&c);
                }
            }
        }
    }
    let mut stamp = |x: f64, z: f64, r: f64, c: [u8; 3]| {
        let (px, pz) = ((x - x0) / mpp, (z - z0) / mpp);
        let r = r.max(0.5);
        for j in (pz - r).floor() as i64..=(pz + r).ceil() as i64 {
            for i in (px - r).floor() as i64..=(px + r).ceil() as i64 {
                if i >= 0
                    && j >= 0
                    && (i as usize) < w
                    && (j as usize) < h
                    && (i as f64 + 0.5 - px).hypot(j as f64 + 0.5 - pz) <= r + 0.3
                {
                    img[(j as usize * w + i as usize) * 3..][..3].copy_from_slice(&c);
                }
            }
        }
    };
    let (mut wet, mut dry) = (0usize, 0usize);
    // Dry beds first, so wet water lies over them.
    for pass in [wet_state::DRY, wet_state::WET] {
        for (pc, pts) in near.pieces() {
            for s in pts.windows(2) {
                if s[0].state != pass || s[1].state != pass {
                    continue;
                }
                let len = (s[1].x - s[0].x).hypot(s[1].z - s[0].z);
                let n = (len / (mpp * 0.5)).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    let (x, z) = (
                        s[0].x + t * (s[1].x - s[0].x),
                        s[0].z + t * (s[1].z - s[0].z),
                    );
                    let hw = (s[0].half_width as f64) * (1.0 - t) + s[1].half_width as f64 * t;
                    if pass == wet_state::WET {
                        let c = if std::env::var("BYLEVEL").is_ok() {
                            [[220, 0, 0], [240, 140, 0], [130, 0, 200], [20, 70, 190]]
                                [pc.level as usize]
                        } else {
                            [20, 70, 190]
                        };
                        stamp(x, z, hw / mpp, c);
                    } else {
                        stamp(x, z, hw / mpp * 0.6, [120, 70, 40]);
                    }
                }
                if pass == wet_state::WET {
                    wet += 1
                } else {
                    dry += 1
                }
            }
        }
    }
    // The outlets: where a river starts on the shore of a lake, a red ring.
    let mut ring = |x: f64, z: f64| {
        let (px, pz) = ((x - x0) / mpp, (z - z0) / mpp);
        let r = (w as f64 / 100.0).max(5.0);
        for j in (pz - r - 1.0).floor() as i64..=(pz + r + 1.0).ceil() as i64 {
            for i in (px - r - 1.0).floor() as i64..=(px + r + 1.0).ceil() as i64 {
                let d = ((i as f64 + 0.5 - px).powi(2) + (j as f64 + 0.5 - pz).powi(2)).sqrt();
                if i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h && (d - r).abs() < 1.5 {
                    img[(j as usize * w + i as usize) * 3..][..3].copy_from_slice(&[230, 20, 20]);
                }
            }
        }
    };
    for (_, pts) in near.pieces() {
        if near
            .lakes()
            .iter()
            .any(|l| l.sdf(pts[0].x, pts[0].z).abs() < 0.01)
        {
            ring(pts[0].x, pts[0].z);
        }
    }
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend_from_slice(&img);
    std::fs::write(&a[4], out).unwrap();
    println!(
        "centre {:.1} {:.1} km, {} px for {} km: {} wet and {} dry segments",
        cx / 1000.0,
        cz / 1000.0,
        w,
        span / 1000.0,
        wet,
        dry
    );
}
