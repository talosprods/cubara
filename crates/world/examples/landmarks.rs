//! How often a summit stands clear against the sky, how far off, and how long a
//! walk it is to the next one.
//!
//! ```bash
//! cargo run --release -p cubara-world --example landmarks -- [seed] [places] [walks]
//! ```
//!
//! From each place, at eye height, the skyline is taken every half degree out to 40
//! km. **A summit stands clear** when the skyline falls 2 degrees or more on both
//! sides of it, within 15 degrees, before anything higher; and it is a landmark when
//! it is 2 km off or more. Trees are left out, and so is the haze (about half at 20
//! km).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cubara_world::map::maps::Maps;
use cubara_world::map::summits;
use cubara_world::WorldGen;

const BEARINGS: usize = 720;
const REACH: f64 = 40_000.0;
/// From here on the skyline is read from the map level a far quad of 512 reads.
const COARSE_FROM: f64 = 4_000.0;
const STEP: f64 = 1.02;
/// What the walks count, degrees; the table starts at half of it.
const CLEAR: f64 = 2.0;
const BESIDE: usize = 30;

/// A summit that stands clear: where, how far, how high over the eye, and by how
/// many degrees.
#[derive(Clone, Copy)]
struct Clear {
    at: [f64; 2],
    away: f64,
    over: f64,
    by: f64,
}

struct Seen {
    ground: f64,
    /// The mean height of the skyline, degrees.
    skyline: f64,
    /// How much the skyline goes up and down, degrees (its standard deviation).
    uneven: f64,
    summits: Vec<Clear>,
}

/// What an eye at `(x, z)` sees; `None` in the sea.
fn look(maps: &Maps, x: f64, z: f64) -> Option<Seen> {
    let around = |r: f64| {
        (
            [(x - r) as i32, (z - r) as i32],
            [(x + r) as i32, (z + r) as i32],
        )
    };
    let ground = maps.ground(x as i32, z as i32) as f64 / 256.0;
    if ground < 2.0 {
        return None;
    }
    let (min, max) = around(COARSE_FROM);
    let near = maps.view_lod(8, min, max);
    let (min, max) = around(REACH);
    let far = maps.view_lod(512, min, max);
    let eye = ground + 2.6;
    let line: Vec<(f64, f64, f64)> = (0..BEARINGS)
        .map(|b| {
            let (s, c) = (b as f64 * std::f64::consts::TAU / BEARINGS as f64).sin_cos();
            let (mut best, mut d) = ((-90.0f64, 0.0, 0.0), 24.0);
            while d < REACH - 8.0 {
                let (px, pz) = ((x + d * c) as i32, (z + d * s) as i32);
                let g = if d < COARSE_FROM - 8.0 {
                    near.ground_lod(px, pz)
                } else {
                    far.ground_lod(px, pz)
                };
                let over = (g as f64 / 256.0).max(0.0) - eye;
                let up = over.atan2(d).to_degrees();
                if up > best.0 {
                    best = (up, d, over);
                }
                d *= STEP;
            }
            best
        })
        .collect();
    let mean = line.iter().map(|l| l.0).sum::<f64>() / BEARINGS as f64;
    let var = line.iter().map(|l| (l.0 - mean).powi(2)).sum::<f64>() / BEARINGS as f64;
    let mut summits = Vec::new();
    for b in 0..BEARINGS {
        let top = line[b];
        // The least it falls on the two sides before it is higher again.
        let fall = [1, BEARINGS - 1].map(|step| {
            let mut low = top.0;
            for k in 1..=BESIDE {
                let other = line[(b + k * step) % BEARINGS].0;
                // Of two bearings alike the first counts.
                if other > top.0 || (other == top.0 && step != 1) {
                    break;
                }
                low = low.min(other);
            }
            top.0 - low
        });
        let by = fall[0].min(fall[1]);
        if by >= CLEAR * 0.5 {
            let (s, c) = (b as f64 * std::f64::consts::TAU / BEARINGS as f64).sin_cos();
            summits.push(Clear {
                at: [x + top.1 * c, z + top.1 * s],
                away: top.1,
                over: top.2,
                by,
            });
        }
    }
    Some(Seen {
        ground,
        skyline: mean,
        uneven: var.sqrt(),
        summits,
    })
}

/// `f` of every one of `n`, on all cores but two.
fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let cores = std::thread::available_parallelism().map_or(4, |c| c.get().saturating_sub(4));
    std::thread::scope(|scope| {
        for _ in 0..cores.max(1) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let v = f(i);
                out.lock().unwrap().push((i, v));
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, v)| v).collect()
}

fn middle(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    let at = |p: f64| v[((v.len() as f64 * p) as usize).min(v.len() - 1)];
    if v.is_empty() {
        "none".into()
    } else {
        format!("{:.1} / {:.1} / {:.1}", at(0.1), at(0.5), at(0.9))
    }
}

/// A number from 0 to 1 for the `i`th draw.
fn draw(seed: u64, i: u64) -> f64 {
    let mut h = seed ^ i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((h ^ (h >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

fn main() {
    let a: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let seed = a.first().copied().unwrap_or(0x005E_ED00_00C0_FFEE);
    if let Ok(at) = std::env::var("AT") {
        let v: Vec<i32> = at.split(',').map(|s| s.parse().unwrap()).collect();
        return println!("{}", WorldGen::new(seed).surface_height(v[0], v[1]).max(0));
    }
    if std::env::var("CRAGS").is_ok() {
        use cubara_world::map::summits::hills_weight as crag_weight;
        let (maps, mut n) = (WorldGen::new(seed).maps().clone(), [0; 3]);
        let mut spots: Vec<(i64, i64, i64)> = Vec::new();
        for i in -200i64..200 {
            for j in -200i64..200 {
                let (x, z) = (i * 400, j * 400);
                let w = crag_weight(seed, x as f64, z as f64);
                n[0] += 1;
                n[1] += (w > 0.1) as i32;
                n[2] += (w > 0.9) as i32;
                if w > 0.95 {
                    spots.push((x * x + z * z, x, z));
                }
            }
        }
        spots.sort();
        println!(
            "share of the land over 0.1 / 0.9: {:.3} / {:.3}",
            n[1] as f64 / n[0] as f64,
            n[2] as f64 / n[0] as f64
        );
        let mut kept: Vec<(i64, i64)> = Vec::new();
        for (_, x, z) in spots {
            if kept
                .iter()
                .any(|k| (k.0 - x).abs() + (k.1 - z).abs() < 8000)
                || kept.len() > 11
            {
                continue;
            }
            kept.push((x, z));
            let h = |x: i64, z: i64| maps.ground(x as i32, z as i32) as f64 / 256.0;
            let (mut hs, mut sl) = (Vec::new(), Vec::new());
            for a in -20..20 {
                for b in -20..20 {
                    let (x, z) = (x + a * 60, z + b * 60);
                    hs.push(h(x, z));
                    sl.push(
                        (h(x + 16, z) - h(x, z))
                            .hypot(h(x, z + 16) - h(x, z))
                            .atan2(16.0)
                            .to_degrees(),
                    );
                }
            }
            hs.sort_by(f64::total_cmp);
            sl.sort_by(f64::total_cmp);
            println!(
                "at {x},{z}: ground {:.0} / {:.0} / {:.0}, slope {:.0} / {:.0} / {:.0} deg",
                hs[80], hs[800], hs[1520], sl[160], sl[800], sl[1440]
            );
        }
        return;
    }
    if std::env::var("HORNS").is_ok() {
        return horns(seed);
    }
    let places = a.get(1).copied().unwrap_or(200) as usize;
    let walks = a.get(2).copied().unwrap_or(6) as usize;
    let maps = WorldGen::new(seed).maps().clone();

    // Places anywhere on the land within 100 km of the middle of the map.
    let seen: Vec<Seen> = each(places * 2, |i| {
        let at = |k: u64| (draw(seed, 2 * i as u64 + k) - 0.5) * 200_000.0;
        look(&maps, at(0), at(1))
    })
    .into_iter()
    .flatten()
    .take(places)
    .collect();
    let n = seen.len() as f64;
    let share = |f: &dyn Fn(&Seen) -> bool| 100.0 * seen.iter().filter(|s| f(s)).count() as f64 / n;
    let within = |lo: f64, hi: f64, by: f64| {
        share(&move |s: &Seen| {
            s.summits
                .iter()
                .any(|c| c.away >= lo && c.away < hi && c.by >= by)
        })
    };
    println!("seed {seed}: {n} places on the land within 100 km of the middle");
    println!(
        "ground {} (p10 / p50 / p90), skyline {} degrees, uneven by {} degrees",
        middle(seen.iter().map(|s| s.ground).collect()),
        middle(seen.iter().map(|s| s.skyline).collect()),
        middle(seen.iter().map(|s| s.uneven).collect()),
    );
    println!("share of the places that see a summit standing clear, by degrees and how far off:");
    println!("  by      2-5 km  5-10 km  10-20 km  20-40 km  any from 2 km");
    for by in [1.0, 2.0, 3.0, 5.0] {
        println!(
            "  {by} deg  {:5.1}%  {:6.1}%  {:7.1}%  {:7.1}%  {:6.1}%",
            within(2e3, 5e3, by),
            within(5e3, 1e4, by),
            within(1e4, 2e4, by),
            within(2e4, 4e4, by),
            within(2e3, 4e4, by),
        );
    }
    let all = || {
        seen.iter()
            .flat_map(|s| &s.summits)
            .filter(|c| c.away >= 2e3 && c.by >= CLEAR)
    };
    println!(
        "those summits: {} km off, {} blocks over the eye",
        middle(all().map(|c| c.away / 1e3).collect()),
        middle(all().map(|c| c.over).collect()),
    );

    // Walks of 40 km in one direction: how long between one landmark and a new one.
    let eyes = 80;
    let legs = each(walks * eyes, |i| {
        let (w, k) = ((i / eyes) as u64, (i % eyes) as f64);
        let at = |k: u64| (draw(seed + 1, 3 * w + k) - 0.5) * 140_000.0;
        let (s, c) = (draw(seed + 1, 3 * w + 2) * std::f64::consts::TAU).sin_cos();
        look(&maps, at(0) + k * 500.0 * c, at(1) + k * 500.0 * s)
    });
    let (mut gaps, mut without, mut on_land) = (Vec::new(), 0, 0);
    for walk in legs.chunks(eyes) {
        let (mut known, mut last): (Vec<[f64; 2]>, usize) = (Vec::new(), 0);
        for (k, seen) in walk.iter().enumerate() {
            let Some(seen) = seen else { continue };
            on_land += 1;
            let marks: Vec<_> = seen
                .summits
                .iter()
                .filter(|c| c.away >= 2e3 && c.by >= CLEAR)
                .collect();
            without += usize::from(marks.is_empty());
            for m in marks {
                let far = |p: &[f64; 2]| (p[0] - m.at[0]).hypot(p[1] - m.at[1]) > 1_500.0;
                if known.iter().all(far) {
                    if k > last {
                        gaps.push((k - last) as f64 * 0.5);
                    }
                    last = k;
                    known.push(m.at);
                }
            }
        }
        gaps.push((eyes - last) as f64 * 0.5);
    }
    println!(
        "{walks} walks of 40 km: no landmark in sight on {:.0}% of the way over land, {} km between a new one and the next",
        100.0 * without as f64 / on_land.max(1) as f64,
        middle(gaps),
    );
}

/// Each lone summit within 100 km: how high, over what, how steep.
fn horns(seed: u64) {
    let maps = WorldGen::new(seed).maps().clone();
    let mut found = Vec::new();
    for j in -4..4 {
        for i in -4..4 {
            if let Some(s) = summits::summit(maps.seed(), i, j) {
                found.push([s.x, s.z, s.radius]);
            }
        }
    }
    let rows = each(found.len(), |k| {
        let [cx, cz, r] = found[k];
        let m = 1.6 * r;
        let v = maps.view_lod(
            8,
            [(cx - m) as i32 - 2600, (cz - m) as i32 - 2600],
            [(cx + m) as i32 + 2600, (cz + m) as i32 + 2600],
        );
        let g = |x: f64, z: f64| v.ground_lod(x as i32, z as i32) as f64 / 256.0;
        let (mut top, mut rim, mut slopes) = ((-1.0, cx, cz), Vec::new(), Vec::new());
        let n = 160;
        for a in 0..n {
            for b in 0..n {
                let (x, z) = (
                    cx - m + 2.0 * m * a as f64 / n as f64,
                    cz - m + 2.0 * m * b as f64 / n as f64,
                );
                let (h, d) = (g(x, z), (x - cx).hypot(z - cz));
                if d < r && h > top.0 {
                    top = (h, x, z);
                }
                if d > 1.45 * r && d < 1.6 * r {
                    rim.push(h);
                }
                if d < 0.8 * r {
                    let s = (g(x + 16.0, z) - h).hypot(g(x, z + 16.0) - h) / 16.0;
                    slopes.push(s.atan().to_degrees());
                }
            }
        }
        // How the ground falls from the top: the mean height at distances from it.
        let ring = |d: f64| {
            (0..32)
                .map(|k| {
                    let (s, c) = (k as f64 * std::f64::consts::TAU / 32.0).sin_cos();
                    g(top.1 + d * c, top.2 + d * s)
                })
                .sum::<f64>()
                / 32.0
        };
        // The most it falls within 1,152 blocks, anywhere on it: the voxels reach 1,024.
        let mut most = 0.0f64;
        for a in -12..=12 {
            for b in -12..=12 {
                let (x, z) = (top.1 + a as f64 * 200.0, top.2 + b as f64 * 200.0);
                let h = g(x, z);
                for k in 0..32 {
                    let (s, c) = (k as f64 * std::f64::consts::TAU / 32.0).sin_cos();
                    most = most.max(h - g(x + 1152.0 * c, z + 1152.0 * s));
                }
            }
        }
        let falls: Vec<String> = [250.0, 500.0, 1000.0, 1500.0, 2500.0]
            .iter()
            .map(|d| format!("{:.0}", top.0 - ring(*d)))
            .collect();
        format!(
            "horn at {:.0},{:.0} r {:.0}: top {:.0} at {:.0},{:.0}, land round it {}, slope {} deg, most in 1152: {most:.0}, falls {}",
            cx, cz, r, top.0, top.1, top.2, middle(rim), middle(slopes), falls.join(" ")
        )
    });
    for r in rows {
        println!("{r}");
    }
}
