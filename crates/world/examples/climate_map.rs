//! The climate as pictures and numbers (`docs/PHASE3_ARCHITECTURE.md` §12.16,
//! issue #361).
//!
//! ```text
//! cargo run --release -p cubara-world --example climate_map -- quantiles
//! cargo run --release -p cubara-world --example climate_map -- time [seed]
//! cargo run --release -p cubara-world --example climate_map -- shares
//! cargo run --release -p cubara-world --example climate_map -- compare
//! cargo run --release -p cubara-world --example climate_map -- lands <world seed> <x km> <z km> <dir>
//! cargo run --release -p cubara-world --example climate_map -- mountain <world seed> <dir>
//! cargo run --release -p cubara-world --example climate_map -- lands-shares
//! cargo run --release -p cubara-world --example climate_map -- cost <world seed>
//! cargo run --release -p cubara-world --example climate_map -- map <seed> <x km> <z km> <km> <dir>
//! cargo run --release -p cubara-world --example climate_map -- --seed <n> --km 512 [--out <dir>]
//! ```
//!
//! `quantiles` prints the quantiles of the two raw fields (what the tables'
//! knots are read from). `time` prints what a lattice point costs. `shares`
//! prints how much of the land is polar, tropical and dry, over eight seeds.
//! `compare` sets the wavelengths of the issue beside the prototype's on the same
//! seeds. `map` writes `temperature.png`, `humidity.png`, `land.png`,
//! `seasons.png` and `preview.png` of an area into `<dir>`; the preview is a
//! rough picture of the two together, no decision about biomes. `map` takes the
//! seed of the maps; `--seed <n> --km <km>` (the issue's form, decision 6) takes
//! the seed of a *world*, as a player types it, and draws the `<km>` square round
//! that world's origin into `--out` (default `.`).
//!
//! `lands`, `mountain`, `lands-shares` and `cost` are the biomes'
//! (`docs/BIOMES.md`, `climate_map/lands.rs`): the ten lands from above, a
//! mountain from the side, the shares of the lands over eight worlds and what
//! their ground costs a chunk and a far patch, part by part
//! (`climate_map/ground_cost.rs`).

#[path = "climate_map/ground_cost.rs"]
mod ground_cost;
#[path = "climate_map/lands.rs"]
mod lands;
#[path = "map_regions/png.rs"]
mod png;

use std::time::Instant;

use cubara_world::climate::{
    at_point, raw_fields, ClimateRules, ClimateView, LAPSE_AS_BUILT, LATTICE,
};
use cubara_world::map::gradient::gradient_noise;
use cubara_world::map::land::{LandSampler, NearSeas};
use cubara_world::map::maps::Maps;

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

/// The prototype's own climate (`worldmap.rs`, `clim`): temperature in degrees
/// and humidity in 0..1, from noise of 780, 140, 560, 120 and 22 km.
fn prototype(seed: u64, x: f64, z: f64) -> (f64, f64) {
    let (qx, qz) = (x / 1000.0, z / 1000.0);
    let (rx, rz) = (0.8 * qx + 0.6 * qz, 0.8 * qz - 0.6 * qx);
    let g = |s: u64, u: f64, v: f64, w: f64| gradient_noise(seed + s, u / w, v / w);
    let t = 15.0 + 16.0 * g(51, rx, rz, 780.0) + 2.0 * g(52, qx, qz, 140.0);
    let h = 0.5
        + 0.85 * g(53, rx, rz, 560.0)
        + 0.16 * g(54, qx, qz, 120.0)
        + 0.05 * g(55, qx, qz, 22.0);
    (t, h.clamp(0.0, 1.0))
}

fn quantiles() {
    let (mut t, mut w) = (Vec::new(), Vec::new());
    for seed in SEEDS {
        for j in 0..160 {
            for i in 0..160 {
                let (x, z) = (i as f64 * 25_000.0 - 2.0e6, j as f64 * 25_000.0 - 2.0e6);
                let (a, b) = raw_fields(seed, x, z);
                t.push(a);
                w.push(b);
            }
        }
    }
    t.sort_by(|a, b| a.partial_cmp(b).unwrap());
    w.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for q in [
        0.0, 1.0, 5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 70.0, 80.0, 85.0, 90.0, 95.0, 99.0, 100.0,
    ] {
        let k = ((t.len() - 1) as f64 * q / 100.0) as usize;
        println!("{q:5.1}%  t {:+.3}  w {:+.3}", t[k], w[k]);
    }
}

fn time(seed: u64) {
    let maps = Maps::new(seed);
    // The first call makes the regions of map level 0; the cost of a lattice
    // point is what is left once they are made.
    let t0 = Instant::now();
    let _ = ClimateView::over(&maps, [0, 0], [LATTICE - 1, LATTICE - 1]);
    println!(
        "first call (makes map level 0 regions): {:.0} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let best = |min: [i32; 2], max: [i32; 2], runs: usize| {
        let mut best = f64::MAX;
        let mut points = 0;
        for _ in 0..runs {
            let t = Instant::now();
            let v = ClimateView::over(&maps, min, max);
            best = best.min(t.elapsed().as_secs_f64());
            points = v.point_count();
        }
        (best, points)
    };
    let (chunk, p) = best([5000, 5000], [5015, 5015], 200);
    println!(
        "a chunk (16 x 16 blocks, {p} points): {:.1} us ({:.1} us a point)",
        chunk * 1e6,
        chunk * 1e6 / p as f64
    );
    let (row, p) = best([0, 0], [64 * 256 - 1, 0], 5);
    println!(
        "one row of 64 cells ({p} points): {:.2} ms ({:.2} us a point)",
        row * 1e3,
        row * 1e6 / p as f64
    );
    let (region, p) = best([0, 0], [64 * 256 - 1, 64 * 256 - 1], 3);
    println!(
        "a map region of map level 2 (16 km, {p} points): {:.1} ms ({:.2} us a point)",
        region * 1e3,
        region * 1e6 / p as f64
    );
    let view = ClimateView::over(&maps, [0, 0], [64 * 256 - 1, 64 * 256 - 1]);
    let t = Instant::now();
    let mut sink = 0i64;
    for k in 0..1_000_000 {
        let c = view.at((k * 7) % 16000, (k * 13) % 16000);
        sink += c.wet as i64;
    }
    println!(
        "at(x, z) on a view: {:.0} ns  (checksum {sink})",
        t.elapsed().as_secs_f64() * 1e3
    );
}

/// Land points of a 6,000 km square at 25 km, with the climate at each, for
/// `shares` and `compare`.
fn land_points(seed: u64) -> Vec<(f64, f64)> {
    let maps = Maps::new(seed);
    let mut v = Vec::new();
    for j in 0..240 {
        for i in 0..240 {
            let (x, z) = (i as f64 * 25_000.0 - 3.0e6, j as f64 * 25_000.0 - 3.0e6);
            if maps.land_field(x, z).0 >= 0.0 {
                v.push((x, z));
            }
        }
    }
    v
}

fn shares() {
    println!("seed   land%  polar%  tropical%  dry%   (shares of land points, ranges and rain shadow in)");
    let (mut sp, mut st, mut sd, mut n) = (0.0, 0.0, 0.0, 0.0);
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let all = 240.0 * 240.0;
        let pts = land_points(seed);
        let (mut p, mut t, mut d) = (0, 0, 0);
        for &(x, z) in &pts {
            let c = cubara_world::climate::climate(&maps, x as i32, z as i32);
            p += (c.t_sl < 0) as i32;
            t += (c.t_sl > 2200) as i32;
            d += (c.wet < 250) as i32;
        }
        let l = pts.len() as f64;
        println!(
            "{seed}  {:5.1}  {:6.1}  {:9.1}  {:5.1}",
            100.0 * l / all,
            100.0 * p as f64 / l,
            100.0 * t as f64 / l,
            100.0 * d as f64 / l
        );
        sp += p as f64;
        st += t as f64;
        sd += d as f64;
        n += l;
    }
    println!(
        "all   {:>5}  {:6.1}  {:9.1}  {:5.1}",
        "",
        100.0 * sp / n,
        100.0 * st / n,
        100.0 * sd / n
    );
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// The median distance in km between crossings of freezing, along 1,000 lines of
/// 1,000 km over the eight seeds, for a temperature function.
fn zone_median(t: &dyn Fn(u64, f64, f64) -> f64, level: f64) -> (f64, usize) {
    let mut gaps = Vec::new();
    for seed in SEEDS {
        for l in 0..125u64 {
            let h = |s: u64| {
                let mut z = (seed * 7919 + l) ^ s;
                z = z.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                z ^= z >> 29;
                (z % 6_000_000) as f64 - 3_000_000.0
            };
            let (x0, z0, along_x) = (h(1), h(2), h(3) > 0.0);
            let (mut last, mut prev) = (None, t(seed, x0, z0) < level);
            for s in 1..=488 {
                let d = s as f64 * 2048.0;
                let (x, z) = if along_x { (x0 + d, z0) } else { (x0, z0 + d) };
                let now = t(seed, x, z) < level;
                if now != prev {
                    if let Some(at) = last {
                        gaps.push((d - at) / 1000.0);
                    }
                    last = Some(d);
                }
                prev = now;
            }
        }
    }
    let n = gaps.len();
    if n == 0 {
        return (f64::NAN, 0);
    }
    (median(gaps), n)
}

/// How wide the strip is between "cold" (`t_sl` under 2 degrees) and "tropical"
/// (over 22) where one runs straight into the other, along lines in x and z:
/// the distance from the last cold sample to the first hot one with nothing
/// else between. Lines of 1,000 km every 1,024 blocks over the eight seeds.
fn strip() {
    let mut widths = Vec::new();
    for seed in SEEDS {
        for l in 0..250u64 {
            let h = |s: u64| {
                let mut z = (seed * 7919 + l) ^ s;
                z = z.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                z ^= z >> 29;
                (z % 6_000_000) as f64 - 3_000_000.0
            };
            let (x0, z0, along_x) = (h(1), h(2), h(3) > 0.0);
            let mut last: Option<(f64, bool)> = None; // where, was it hot
            for s in 0..977 {
                let d = s as f64 * 1024.0;
                let (x, z) = if along_x { (x0 + d, z0) } else { (x0, z0 + d) };
                let t = cubara_world::climate::t_sl_at(seed, x, z);
                let class = if t < 200 {
                    Some(false)
                } else if t > 2200 {
                    Some(true)
                } else {
                    None
                };
                if let Some(hot) = class {
                    if let Some((at, was)) = last {
                        if was != hot {
                            widths.push((d - at) / 1000.0);
                        }
                    }
                    last = Some((d, hot));
                }
            }
        }
    }
    widths.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = widths.len();
    println!("{n} places where cold meets tropical along a line");
    for q in [0.0, 1.0, 5.0, 25.0, 50.0] {
        println!(
            "  {q:4.0}%: {:.1} km",
            widths[((n - 1) as f64 * q / 100.0) as usize]
        );
    }
}

fn compare() {
    println!("                        issue (this file)   prototype");
    let mine = |level: f64| {
        zone_median(
            &|s, x, z| cubara_world::climate::t_sl_at(s, x, z) as f64 / 100.0,
            level,
        )
    };
    let proto = |level: f64| zone_median(&|s, x, z| prototype(s, x, z).0, level);
    for (what, level) in [("freezing (0 degrees)", 0.0), ("14.5 degrees", 14.5)] {
        let (m, p) = (mine(level), proto(level));
        println!(
            "median zone width at {what}: {:.0} km ({} gaps) | prototype {:.0} km ({} gaps)",
            m.0, m.1, p.0, p.1
        );
    }
    let (mut n, mut mp, mut mt, mut md, mut pp, mut pt, mut pd) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let near = NearSeas::over([-3_100_000, -3_100_000], [3_100_000, 3_100_000]);
        let sampler = LandSampler::new(maps.land(), &near);
        for (x, z) in land_points(seed) {
            let c = at_point(
                ClimateRules::AS_BUILT,
                seed,
                x as i32,
                z as i32,
                sampler.sample(x, z).0,
                0,
                0,
            );
            let (t, h) = prototype(seed, x, z);
            n += 1.0;
            mp += (c.t_sl < 0) as u8 as f64;
            mt += (c.t_sl > 2200) as u8 as f64;
            md += (c.wet < 250) as u8 as f64;
            pp += (t < 0.0) as u8 as f64;
            pt += (t > 22.0) as u8 as f64;
            pd += (h < 0.25) as u8 as f64;
        }
    }
    let pc = |v: f64| 100.0 * v / n;
    println!(
        "land polar %            {:>12.1}   {:>12.1}   (t_sl < 0 degrees)",
        pc(mp),
        pc(pp)
    );
    println!(
        "land tropical %         {:>12.1}   {:>12.1}   (t_sl > 22 degrees)",
        pc(mt),
        pc(pt)
    );
    println!(
        "land dry %              {:>12.1}   {:>12.1}   (humidity < 0.25)",
        pc(md),
        pc(pd)
    );
}

fn lerp(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// A colour ramp through `(position, colour)` stops.
fn ramp(stops: &[(f64, [f64; 3])], v: f64) -> [f64; 3] {
    if v <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if v <= w[1].0 {
            return lerp(w[0].1, w[1].1, (v - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    stops[stops.len() - 1].1
}

/// What the preview calls a place: sea, cold, desert, steppe, tropics or
/// temperate. Thresholds (chosen for a rough look, no biome decision): cold is
/// an annual mean under 2 degrees at the ground; desert is humidity under 250
/// per-mille, steppe under 400; tropics is over 22 degrees with humidity from 400.
fn preview_class(t_ground: i32, wet: i32, land: bool) -> usize {
    if !land {
        0
    } else if t_ground < 200 {
        1
    } else if wet < 250 {
        2
    } else if wet < 400 {
        3
    } else if t_ground > 2200 {
        4
    } else {
        5
    }
}

const PREVIEW: [[f64; 3]; 6] = [
    [38.0, 74.0, 130.0],   // sea
    [226.0, 236.0, 244.0], // cold
    [226.0, 196.0, 120.0], // desert
    [180.0, 176.0, 96.0],  // steppe
    [24.0, 110.0, 46.0],   // tropics
    [112.0, 160.0, 78.0],  // temperate
];

fn map(seed: u64, x_km: f64, z_km: f64, km: f64, dir: &str) {
    const PX: usize = 500;
    let maps = Maps::new(seed);
    let mpp = km * 1000.0 / PX as f64;
    let (bx, bz) = (x_km * 1000.0, z_km * 1000.0);
    // The climate of every pixel: one view per tile of 16 km, so the lattice
    // points are made once per tile.
    let tile = 64usize;
    let tiles = PX
        .div_ceil((tile as f64 / (mpp / 250.0).max(1.0)) as usize + 1)
        .max(1);
    let _ = tiles;
    let per_tile = ((16_384.0 / mpp) as usize).max(1);
    let mut pixels = vec![(0i32, 0i32, 0i32, 0i32, false, 0i32); PX * PX];
    let rows: Vec<usize> = (0..PX).step_by(per_tile).collect();
    let results = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let r = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if r >= rows.len() {
                    break;
                }
                let py0 = rows[r];
                let near = NearSeas::over(
                    [bx as i32 - 1000, bz as i32 + py0 as i32 * mpp as i32 - 1000],
                    [
                        (bx + km * 1000.0) as i32 + 1000,
                        bz as i32 + (py0 + per_tile) as i32 * mpp as i32 + 1000,
                    ],
                );
                let sampler = LandSampler::new(maps.land(), &near);
                let mut out = Vec::new();
                for px0 in (0..PX).step_by(per_tile) {
                    let (px1, py1) = ((px0 + per_tile).min(PX), (py0 + per_tile).min(PX));
                    let min = [
                        (bx + px0 as f64 * mpp) as i32,
                        (bz + py0 as f64 * mpp) as i32,
                    ];
                    let max = [
                        (bx + px1 as f64 * mpp) as i32,
                        (bz + py1 as f64 * mpp) as i32,
                    ];
                    let view = ClimateView::over(&maps, min, max);
                    let heights = maps.view(0, min, max);
                    for py in py0..py1 {
                        for px in px0..px1 {
                            let (x, z) =
                                ((bx + px as f64 * mpp) as i32, (bz + py as f64 * mpp) as i32);
                            let c = view.at(x, z);
                            let land = sampler.sample(x as f64, z as f64).0 >= 0.0;
                            let g = heights.ground(x, z).max(0);
                            out.push((py * PX + px, c, land, g));
                        }
                    }
                }
                results.lock().unwrap().extend(out);
            });
        }
    });
    for (i, c, land, g) in results.into_inner().unwrap() {
        pixels[i] = (c.t_sl, c.amp, c.wet, c.wet_amp, land, g);
    }
    let write = |name: &str, f: &dyn Fn(i32, i32, i32, i32, bool, i32) -> [f64; 3]| {
        let mut rgb = Vec::with_capacity(PX * PX * 3);
        for &(t, a, w, wa, land, g) in &pixels {
            let c = f(t, a, w, wa, land, g);
            rgb.extend(c.iter().map(|v| v.clamp(0.0, 255.0) as u8));
        }
        std::fs::write(format!("{dir}/{name}.png"), png::encode(PX, PX, &rgb)).unwrap();
    };
    let sea = [38.0, 74.0, 130.0];
    // The annual mean at the ground: sea level temperature less the lapse.
    let ground_t = |t: i32, g: i32| t - (LAPSE_AS_BUILT * (g / 256)) / 100;
    write("temperature", &|t, _, _, _, land, g| {
        if !land {
            return sea;
        }
        ramp(
            &[
                (-2500.0, [250.0, 250.0, 255.0]),
                (-1000.0, [150.0, 190.0, 240.0]),
                (0.0, [70.0, 120.0, 220.0]),
                (700.0, [110.0, 190.0, 200.0]),
                (1450.0, [240.0, 230.0, 150.0]),
                (2200.0, [240.0, 150.0, 70.0]),
                (3000.0, [170.0, 30.0, 30.0]),
            ],
            ground_t(t, g) as f64,
        )
    });
    write("humidity", &|_, _, w, _, land, _| {
        if !land {
            return sea;
        }
        ramp(
            &[
                (0.0, [190.0, 140.0, 80.0]),
                (250.0, [225.0, 200.0, 120.0]),
                (500.0, [140.0, 190.0, 100.0]),
                (750.0, [50.0, 150.0, 120.0]),
                (1000.0, [20.0, 70.0, 150.0]),
            ],
            w as f64,
        )
    });
    write("land", &|_, _, _, _, land, g| {
        if !land {
            sea
        } else {
            lerp(
                [150.0, 190.0, 120.0],
                [120.0, 110.0, 90.0],
                g as f64 / 256.0 / 1500.0,
            )
        }
    });
    write("seasons", &|_, a, _, wa, land, _| {
        if !land {
            return sea;
        }
        ramp(
            &[
                (0.0, [240.0, 240.0, 230.0]),
                (800.0, [250.0, 220.0, 120.0]),
                (1600.0, [230.0, 110.0, 60.0]),
                (2400.0, [140.0, 30.0, 60.0]),
            ],
            (a + wa) as f64,
        )
    });
    write("preview", &|t, _, w, _, land, g| {
        PREVIEW[preview_class(ground_t(t, g), w, land)]
    });
    // Shares in the picture, for the caption.
    let mut counts = [0usize; 6];
    for &(t, _, w, _, land, g) in &pixels {
        counts[preview_class(ground_t(t, g), w, land)] += 1;
    }
    println!("preview shares of the picture (sea, cold, desert, steppe, tropics, temperate):");
    for (n, c) in ["sea", "cold", "desert", "steppe", "tropics", "temperate"]
        .iter()
        .zip(counts)
    {
        println!("  {n}: {:.1}%", 100.0 * c as f64 / (PX * PX) as f64);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        a.iter()
            .position(|s| s == name)
            .and_then(|i| a.get(i + 1))
            .map(String::as_str)
    };
    if let Some(seed) = flag("--seed") {
        // The issue's form: a world's seed, the square round its origin.
        let seed: u64 = seed.parse().expect("--seed takes a whole number");
        let km: f64 = flag("--km").map_or(512.0, |v| v.parse().expect("--km takes a number"));
        let dir = flag("--out").unwrap_or(".");
        map(cubara_world::maps_seed(seed), -km / 2.0, -km / 2.0, km, dir);
        return;
    }
    match a.first().map(String::as_str) {
        Some("quantiles") => quantiles(),
        Some("time") => time(arg(&a, 1, 1000u64)),
        Some("shares") => shares(),
        Some("lands") => lands::lands(
            arg(&a, 1, 7u64),
            arg(&a, 2, 0.0),
            arg(&a, 3, 0.0),
            a.get(4).map_or(".", String::as_str),
        ),
        Some("mountain") => {
            lands::mountain(arg(&a, 1, 7u64), a.get(2).map_or(".", String::as_str))
        }
        Some("lands-shares") => lands::lands_shares(),
        Some("cost") => ground_cost::print(arg(&a, 1, 7u64)),
        Some("places") => lands::places(arg(&a, 1, 7u64)),
        Some("compare") => compare(),
        Some("strip") => strip(),
        Some("map") => map(
            arg(&a, 1, 1000u64),
            arg(&a, 2, -500.0),
            arg(&a, 3, -500.0),
            arg(&a, 4, 1000.0),
            a.get(5).map_or(".", String::as_str),
        ),
        _ => eprintln!(
            "modes: quantiles | time [seed] | shares | lands <world seed> <x km> <z km> <dir> \
             | mountain <world seed> <dir> | lands-shares | cost <world seed> | compare | map <seed> <x km> <z km> <km> <dir> \
             | --seed <world seed> --km <km> [--out <dir>]"
        ),
    }
}
