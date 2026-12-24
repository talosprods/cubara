//! The division of land and sea as pictures and numbers (`docs/LAND.md`, issue
//! #569): the before and the after of every step.
//!
//! ```text
//! cargo run --release -p cubara-world --example land_map -- map <rules> <seed> <cx km> <cz km> <km> <px> <file.png>
//! cargo run --release -p cubara-world --example land_map -- shape <rules> [km] [step km]
//! cargo run --release -p cubara-world --example land_map -- sight <rules>
//! cargo run --release -p cubara-world --example land_map -- inland <rules> [disc steps]
//! cargo run --release -p cubara-world --example land_map -- slope <rules>
//! cargo run --release -p cubara-world --example land_map -- bias <rules> [share] [km] [step km]
//! cargo run --release -p cubara-world --example land_map -- way <rules>
//! cargo run --release -p cubara-world --example land_map -- islands <rules> <seed> <cx km> <cz km> <km>
//! ```
//!
//! `<rules>` is `as-built` (the land the game has) or `decided` (the owner's
//! division, as far as it is built). `map` draws a square of
//! `<km>` round a centre, with no text in the picture: the sea by its depth, the
//! land by its height with the light from the north-west. It reads map level 1
//! for a square over 200 km, map level 2 down to 100 km and map level 3 under
//! that (the islands stand on map level 3 only), and the land field itself
//! for where the shore is. `islands` lists the islands of a square with the
//! height of each; a seed of 0 there is the game's own world. `shape` prints the
//! sea's share and how the sea lies against the land on eight seeds; `sight`
//! how much of the sea has land in sight (§4.1); `inland` the inland seas of
//! 2,304 cells; `way` what a young and an old range cost to climb (§6.1).

#[path = "map_regions/png.rs"]
mod png;

use std::sync::Arc;

use cubara_world::map::check;
use cubara_world::map::land::{LandField, LandRules};
use cubara_world::map::maps::Maps;
use cubara_world::map::provisional::BOAT_BLOCKS;
use cubara_world::map::Steepness;

const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

fn arg<T: std::str::FromStr>(a: &[String], i: usize, default: T) -> T {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
}

/// The maps of a seed under the named rules.
fn maps_for(rules: &str, seed: u64) -> Arc<Maps> {
    match rules {
        "as-built" => Maps::new(seed),
        "decided" => Maps::with_rules(seed, LandRules::DECIDED),
        other => panic!("rules are as-built or decided, not {other}"),
    }
}

/// A colour on a ramp of `(at, rgb)` stops.
fn ramp(stops: &[(f64, [f64; 3])], v: f64) -> [f64; 3] {
    if v <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if v <= w[1].0 {
            let t = (v - w[0].0) / (w[1].0 - w[0].0);
            return [0, 1, 2].map(|k| w[0].1[k] + t * (w[1].1[k] - w[0].1[k]));
        }
    }
    stops[stops.len() - 1].1
}

const LAND: [(f64, [f64; 3]); 7] = [
    (0.0, [196.0, 190.0, 138.0]),
    (12.0, [128.0, 168.0, 88.0]),
    (120.0, [88.0, 140.0, 70.0]),
    (400.0, [150.0, 150.0, 92.0]),
    (900.0, [146.0, 116.0, 84.0]),
    (1600.0, [176.0, 168.0, 162.0]),
    (2600.0, [248.0, 248.0, 250.0]),
];
const SEA: [(f64, [f64; 3]); 4] = [
    (-3000.0, [14.0, 34.0, 82.0]),
    (-600.0, [28.0, 62.0, 124.0]),
    (-80.0, [52.0, 104.0, 168.0]),
    (0.0, [108.0, 164.0, 206.0]),
];

fn map(rules: &str, seed: u64, cx: f64, cz: f64, km: f64, px: usize, file: &str) {
    let maps = maps_for(rules, seed);
    let level = if km > 200.0 {
        1
    } else if km > 100.0 {
        2
    } else {
        3
    };
    let side = km * 1000.0;
    let (x0, z0) = (cx * 1000.0 - side / 2.0, cz * 1000.0 - side / 2.0);
    let mpp = side / px as f64;
    // One more row and column than the picture, for the light.
    let n = px + 1;
    let mut h = vec![0f64; n * n];
    let rows = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let band = 32usize;
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let j0 = next.fetch_add(band, std::sync::atomic::Ordering::Relaxed);
                if j0 >= n {
                    break;
                }
                let j1 = (j0 + band).min(n);
                let min = [x0 as i32 - 64, (z0 + j0 as f64 * mpp) as i32 - 64];
                let max = [(x0 + side) as i32 + 64, (z0 + j1 as f64 * mpp) as i32 + 64];
                let view = maps.view(level, min, max);
                let mut out = Vec::with_capacity((j1 - j0) * n);
                for j in j0..j1 {
                    for i in 0..n {
                        let (x, z) = (x0 + i as f64 * mpp, z0 + j as f64 * mpp);
                        // The shore is the field's own, whatever the map level.
                        let k = maps.land_field(x, z).0;
                        let g = f64::from(view.ground_lod(x as i32, z as i32)) / 256.0;
                        out.push(if k < 0.0 { g.min(-1.0) } else { g.max(0.0) });
                    }
                }
                rows.lock().unwrap().push((j0, out));
            });
        }
    });
    for (j0, out) in rows.into_inner().unwrap() {
        h[j0 * n..j0 * n + out.len()].copy_from_slice(&out);
    }
    let mut rgb = Vec::with_capacity(px * px * 3);
    for j in 0..px {
        for i in 0..px {
            let g = h[j * n + i];
            let c = if g < 0.0 {
                ramp(&SEA, g)
            } else {
                // Light from the north-west, the relief drawn four times as high
                // as it is wide so that hills read at this scale.
                let (dx, dz) = (
                    (h[j * n + i + 1].max(0.0) - g) / mpp,
                    (h[(j + 1) * n + i].max(0.0) - g) / mpp,
                );
                let e = 4.0 * (level as f64 * 2.0).max(1.0);
                let shade =
                    (1.0 + 0.7 * e * (dx + dz)) / (1.0 + e * e * (dx * dx + dz * dz)).sqrt();
                ramp(&LAND, g).map(|v| v * (0.55 + 0.45 * shade.clamp(0.0, 1.6)))
            };
            rgb.extend(c.iter().map(|v| v.clamp(0.0, 255.0) as u8));
        }
    }
    std::fs::write(file, png::encode(px, px, &rgb)).expect("write the picture");
    let sea = h.iter().filter(|&&g| g < 0.0).count() as f64 / h.len() as f64;
    println!(
        "{file}: seed {seed}, {km} km round ({cx}, {cz}) km, map level {level}, sea {:.1}%",
        sea * 100.0
    );
}

/// The islands of a square of `km` round a centre: the middle of each, its
/// radius and how high the ground stands there, and how far the nearest other
/// land of a ring of 2 to 8 km is. Seed 0 is the game's own world.
fn islands(rules: &str, seed: u64, cx: f64, cz: f64, km: f64) {
    let seed = if seed == 0 {
        cubara_world::maps_seed(cubara_world::DEFAULT_SEED)
    } else {
        seed
    };
    let maps = maps_for(rules, seed);
    let f = maps.land();
    let cell = cubara_world::map::provisional::ISLAND_CELL;
    let at = |v: f64| (v * 1000.0 / cell).floor() as i64;
    let mut count = 0;
    for j in at(cz - km / 2.0)..=at(cz + km / 2.0) {
        for i in at(cx - km / 2.0)..=at(cx + km / 2.0) {
            let Some(isle) = f.island(i, j) else { continue };
            count += 1;
            let top = maps.ground(isle.x as i32, isle.z as i32) / 256;
            println!(
                "island at {:.0}, {:.0}: radius {:.0}, {top} blocks high",
                isle.x, isle.z, isle.radius
            );
        }
    }
    println!("{rules} seed {seed}: {count} islands in {km} km round ({cx}, {cz}) km");
}

/// The islands of a square of `km` round `(cx, cz)` km by size: the land the
/// sea without islands does not have, sampled every 32 blocks, and what hangs
/// together counted as one island.
fn sizes(rules: &str, seed: u64, cx: f64, cz: f64, km: f64) {
    let maps = maps_for(rules, seed);
    let f = maps.land();
    let step = 32.0;
    let n = (km * 1000.0 / step) as usize;
    let at = |c: f64, v: usize| c * 1000.0 + (v as f64 - n as f64 / 2.0) * step;
    let rows: Vec<Vec<(bool, bool)>> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..3)
            .map(|t| {
                s.spawn(move || {
                    (t..n)
                        .step_by(3)
                        .map(|j| {
                            (0..n)
                                .map(|i| {
                                    let (x, z) = (at(cx, i), at(cz, j));
                                    let sea = f.seas(x, z).0 < 0.0;
                                    (sea, sea && f.sample(x, z).0 >= 0.0)
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let parts: Vec<Vec<Vec<(bool, bool)>>> =
            hands.into_iter().map(|h| h.join().unwrap()).collect();
        (0..n).map(|j| parts[j % 3][j / 3].clone()).collect()
    });
    let sea = rows.iter().flatten().filter(|c| c.0).count();
    let mut seen = vec![false; n * n];
    // Across, in blocks: under 100, to 300, to 1,000, to 3,000, over.
    let mut by_size = [0usize; 5];
    let mut stack = Vec::new();
    for j in 0..n {
        for i in 0..n {
            if !rows[j][i].1 || seen[j * n + i] {
                continue;
            }
            let mut cells = 0usize;
            seen[j * n + i] = true;
            stack.push((i, j));
            while let Some((a, b)) = stack.pop() {
                cells += 1;
                for (da, db) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                    let (u, v) = (a as i64 + da, b as i64 + db);
                    if u < 0 || v < 0 || u >= n as i64 || v >= n as i64 {
                        continue;
                    }
                    let (u, v) = (u as usize, v as usize);
                    if rows[v][u].1 && !seen[v * n + u] {
                        seen[v * n + u] = true;
                        stack.push((u, v));
                    }
                }
            }
            // As wide as a square of the same area.
            let across = (cells as f64).sqrt() * step;
            let k = [100.0, 300.0, 1000.0, 3000.0]
                .iter()
                .position(|&w| across < w)
                .unwrap_or(4);
            by_size[k] += 1;
        }
    }
    println!(
        "{rules} seed {seed}, {km} km round ({cx}, {cz}) km, {:.0} km2 of sea: islands under 100 blocks across {}, to 300 {}, to 1,000 {}, to 3,000 {}, over {}",
        sea as f64 * step * step / 1e6,
        by_size[0], by_size[1], by_size[2], by_size[3], by_size[4]
    );
}

/// TEMP: what the place finders find on the default world.
fn place() {
    for seed in [cubara_world::DEFAULT_SEED, 0x005E_ED00_00C0_FFEE] {
        let gen = cubara_world::WorldGen::new(seed);
        let (x, z) = cubara_world::places::mountain(&gen);
        println!("seed {seed:x}: mountain at ({x}, {z}) h {} relief {}", gen.surface_height(x, z), cubara_world::places::relief(&gen, x, z));
        for dz in (-96..=96).step_by(32) {
            let row: Vec<i32> = (-96..=96).step_by(32).map(|dx| gen.surface_height(x + dx, z + dz)).collect();
            println!("   {row:?}");
        }
        for dz in -3..=3 {
            let row: Vec<i32> = (-3..=3).map(|dx| gen.surface_height(x + dx, z + dz)).collect();
            println!("   near {row:?}");
        }
        println!("   steep {:?}", [40, 20, 10].map(|m| cubara_world::places::steep_place(&gen, 128, m)));
        println!("   peaks {:?}", cubara_world::places::peaks(&gen, 3));
    }
}

/// Which worlds start at sea: for the world seeds 1 to 80, the decided land's
/// field at the origin and how far the nearest land is (up to 24 km).
fn origins() {
    for seed in 1u64..=80 {
        let f = cubara_world::map::LandField::with_rules(
            cubara_world::maps_seed(seed),
            cubara_world::map::LandRules::DECIDED,
        );
        let c = f.sample(0.0, 0.0).0;
        let mut land = None;
        'out: for ring in 1..=48 {
            let d = 500.0 * f64::from(ring);
            for k in 0..32 {
                let (a, b) = [
                    (1.0, 0.0),
                    (0.98, 0.2),
                    (0.92, 0.38),
                    (0.83, 0.56),
                    (0.71, 0.71),
                    (0.56, 0.83),
                    (0.38, 0.92),
                    (0.2, 0.98),
                ][k % 8];
                let (a, b) = match k / 8 {
                    0 => (a, b),
                    1 => (-b, a),
                    2 => (-a, -b),
                    _ => (b, -a),
                };
                if f.seas(a * d, b * d).0 >= 0.0 {
                    land = Some(d);
                    break 'out;
                }
            }
        }
        if c < 0.0 {
            println!("seed {seed}: at sea, field {c:.3}, land {land:?} blocks off");
        }
    }
}

/// The smoothest stretches of shore of three seeds: 512 km round the origin,
/// a sample every 250 blocks, windows of 20 km, the sea without its islands.
fn smooth(rules: &str) {
    for seed in [1000u64, 2000, 3000] {
        let maps = maps_for(rules, seed);
        let f = maps.land();
        let mut found = cubara_world::map::check::shore_smoothness(
            &|x, z| f.seas(x, z).0 < 0.0,
            2048,
            250.0,
            80,
        );
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let low: Vec<String> = found
            .iter()
            .take(8)
            .map(|w| format!("{:.1} at ({:.0}, {:.0})", w.0, w.1 / 1000.0, w.2 / 1000.0))
            .collect();
        let at = |q: f64| found[(q * (found.len() - 1) as f64) as usize].0;
        println!(
            "{rules} seed {seed}: {} windows of shore; change from line to line p1 {:.1}, p10 {:.1}, p50 {:.1} blocks; under 10: {}; lowest (km of the window's corner): {}",
            found.len(),
            at(0.01),
            at(0.1),
            at(0.5),
            found.iter().filter(|w| w.0 < 10.0).count(),
            low.join(", ")
        );
    }
}

/// The sea of a square of `km` round the origin, sampled every `step` km.
fn sea_grid(maps: &Maps, km: f64, step: f64) -> (Vec<bool>, usize) {
    let n = (km / step) as usize;
    let mut sea = vec![false; n * n];
    let rows: Vec<(usize, Vec<bool>)> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..3)
            .map(|t| {
                s.spawn(move || {
                    (t..n)
                        .step_by(3)
                        .map(|j| {
                            let row = (0..n)
                                .map(|i| {
                                    let at = |v: usize| (v as f64 * step - km / 2.0) * 1000.0;
                                    maps.land_field(at(i), at(j)).0 < 0.0
                                })
                                .collect();
                            (j, row)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for (j, row) in rows {
        sea[j * n..(j + 1) * n].copy_from_slice(&row);
    }
    (sea, n)
}

fn shape(rules: &str, km: f64, step: f64) {
    println!("{rules}: {km} km round the origin, a sample every {step} km");
    println!("seed   sea%  coast km/1000km2  land->sea p50/p95 km  sea->land p50/p99/max km  sea within 10 km");
    let mut sum = check::SeaShape::default();
    for seed in SEEDS {
        let maps = maps_for(rules, seed);
        let (sea, n) = sea_grid(&maps, km, step);
        let s = check::sea_shape(&sea, n, step);
        println!(
            "{seed}  {:5.1}  {:6.1}  {:5.0} / {:4.0}  {:5.0} / {:4.0} / {:4.0}  {:5.1}%",
            s.sea * 100.0,
            s.coast_km_per_1000,
            s.land_to_sea_p50,
            s.land_to_sea_p95,
            s.sea_to_land_p50,
            s.sea_to_land_p99,
            s.sea_to_land_max,
            s.sea_within_10km * 100.0
        );
        sum.sea += s.sea / 8.0;
        sum.coast_km_per_1000 += s.coast_km_per_1000 / 8.0;
        sum.land_to_sea_p50 += s.land_to_sea_p50 / 8.0;
        sum.sea_to_land_p50 += s.sea_to_land_p50 / 8.0;
        sum.sea_to_land_p99 += s.sea_to_land_p99 / 8.0;
        sum.sea_within_10km += s.sea_within_10km / 8.0;
    }
    println!(
        "mean  {:5.1}  {:6.1}  {:5.0}         {:5.0} / {:4.0}         {:5.1}%",
        sum.sea * 100.0,
        sum.coast_km_per_1000,
        sum.land_to_sea_p50,
        sum.sea_to_land_p50,
        sum.sea_to_land_p99,
        sum.sea_within_10km * 100.0
    );
}

/// Land in sight on the nodes of map level 1 of 512 km round the origin, as the
/// design measured it: 82 km of reach, so the middle 348 km are asked.
fn sight(rules: &str) {
    for seed in &SEEDS[..3] {
        let maps = maps_for(rules, *seed);
        let n = 256usize;
        let mut h = vec![-1f32; n * n];
        for rz in -2..2i64 {
            for rx in -2..2i64 {
                let r = maps.region(1, rx, rz);
                for z in 0..64i64 {
                    for x in 0..64i64 {
                        let (gx, gz) = (rx * 64 + x, rz * 64 + z);
                        let node = r.node(gx, gz).unwrap();
                        if !node.is_sea() {
                            h[(gz + 128) as usize * n + (gx + 128) as usize] =
                                (node.height_256() as f32 / 256.0).max(0.0);
                        }
                    }
                }
            }
        }
        let s = check::sight(&h, n, 2048.0, 40, BOAT_BLOCKS + 2048.0);
        println!(
            "{rules} seed {seed}: {} sea nodes of map level 1; land in sight {:.1}%; land within 3,488 blocks {:.1}%",
            s.sea,
            s.seen as f64 / s.sea.max(1) as f64 * 100.0,
            s.near as f64 / s.sea.max(1) as f64 * 100.0
        );
    }
}

fn inland(rules: &str, steps: i64) {
    let decided = rules == "decided";
    for seed in SEEDS {
        let field = match (decided, steps) {
            (false, 0) => LandField::new(seed),
            (true, 0) => LandField::with_rules(seed, LandRules::DECIDED),
            (false, _) => LandField::with_inland_disc(seed, steps),
            (true, _) => LandField::with_rules_and_disc(seed, LandRules::DECIDED, steps),
        };
        let n = (-24..24)
            .flat_map(|j| (-24..24).map(move |i| (i, j)))
            .filter(|&(i, j)| field.inland_sea(i, j).is_some())
            .count();
        println!("{rules} seed {seed}, disc {steps} (0: the rules' own): {n} inland seas in 2,304 cells of 196 km");
    }
}

/// The nearest place to the origin in the middle of a young (or an old) range.
fn range_site(maps: &Maps, young: bool) -> Option<(f64, f64)> {
    let st = maps.steepness();
    let near = st.near([-900_000.0, -900_000.0], [900_000.0, 900_000.0]);
    for ring in 0..200i64 {
        for k in -ring..=ring {
            for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                let (x, z) = (i as f64 * 4000.0, j as f64 * 4000.0);
                let (m, age) = st.range_and_age(&near, x, z);
                let wanted = if young {
                    age > 0.85
                } else {
                    age < 0.2 && age > 0.02
                };
                if m > 0.97 && wanted && maps.land_field(x, z).0 > 0.3 {
                    return Some((x, z));
                }
            }
        }
    }
    None
}

fn way(rules: &str) {
    for seed in &SEEDS[..3] {
        let maps = maps_for(rules, *seed);
        for young in [true, false] {
            let name = if young { "young" } else { "old" };
            let Some((cx, cz)) = range_site(&maps, young) else {
                println!("{rules} seed {seed}: no {name} range found");
                continue;
            };
            let n = 4096usize;
            let (x0, z0) = (cx as i32 - n as i32 / 2, cz as i32 - n as i32 / 2);
            let (min, max) = ([x0 - 4, z0 - 4], [x0 + n as i32 + 4, z0 + n as i32 + 4]);
            let tile = maps.view(3, min, max).tile(min, max);
            let h: Vec<i32> = (0..n * n)
                .map(|q| {
                    tile.ground(x0 + (q % n) as i32, z0 + (q / n) as i32)
                        .div_euclid(256)
                })
                .collect();
            let w = check::way_up(&h, n, 2048);
            println!(
                "{rules} seed {seed} {name} range at ({cx:.0}, {cz:.0}): foot {} ridge {}; blocks to take away {}; per 2 km front {:?}; over 45 degrees {:.1}%, over 60 {:.1}%",
                w.foot, w.ridge, w.cost, w.fronts, w.over_45 * 100.0, w.over_60 * 100.0
            );
        }
    }
}

/// How fast the field rises at its shores, per km: an open coast rises by
/// about 1 in 130 km, and an arm's shore is meant to be no steeper.
fn slope(rules: &str) {
    for seed in &SEEDS[..3] {
        let maps = maps_for(rules, *seed);
        let f = |x: f64, z: f64| maps.land_field(x, z).0;
        let mut g = vec![];
        let n = 1024;
        for j in 0..n {
            for i in 0..n {
                let (x, z) = ((i as f64 - 512.0) * 500.0, (j as f64 - 512.0) * 500.0);
                let c = f(x, z);
                if (c < 0.0) != (f(x + 500.0, z) < 0.0) {
                    let (dx, dz) = (
                        (f(x + 350.0, z) - f(x + 150.0, z)) / 0.2,
                        (f(x + 250.0, z + 100.0) - f(x + 250.0, z - 100.0)) / 0.2,
                    );
                    g.push((dx * dx + dz * dz).sqrt());
                }
            }
        }
        g.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| 1.0 / g[((g.len() - 1) as f64 * q) as usize];
        println!(
            "{rules} seed {seed}: {} shore crossings; the field rises by 1 in p10 {:.0} / p50 {:.0} / p90 {:.0} / p99 {:.0} km",
            g.len(), p(0.1), p(0.5), p(0.9), p(0.99)
        );
    }
}

/// The sea's share over the eight seeds at an offset of the field, and the
/// offset that gives `want`, by bisection.
fn bias(rules: &str, want: f64, km: f64, step: f64) {
    let rules = match rules {
        "decided" => LandRules::DECIDED,
        _ => LandRules::AS_BUILT,
    };
    let n = (km / step) as usize;
    let share = |bias: f64| -> (f64, f64, f64) {
        let shares: Vec<f64> = std::thread::scope(|s| {
            let hands: Vec<_> = SEEDS
                .iter()
                .map(|&seed| {
                    s.spawn(move || {
                        let f = LandField::with_rules(seed, rules).with_bias(bias);
                        let at = |v: usize| (v as f64 * step - km / 2.0) * 1000.0;
                        let sea = (0..n * n)
                            .filter(|q| f.sample(at(q % n), at(q / n)).0 < 0.0)
                            .count();
                        sea as f64 / (n * n) as f64
                    })
                })
                .collect();
            hands.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let lo = shares.iter().copied().fold(1.0, f64::min);
        let hi = shares.iter().copied().fold(0.0, f64::max);
        (shares.iter().sum::<f64>() / 8.0, lo, hi)
    };
    let (mut lo, mut hi) = (0.0, 0.8);
    for _ in 0..9 {
        let mid = (lo + hi) / 2.0;
        let (mean, a, b) = share(mid);
        println!(
            "offset {mid:.4}: sea {:.2}% ({:.1} to {:.1})",
            mean * 100.0,
            a * 100.0,
            b * 100.0
        );
        if mean > want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
}

/// What stands at a place: the field, the ground, and the inland sea or the
/// plateau it belongs to.
fn probe(rules: &str, seed: u64, x_km: f64, z_km: f64) {
    let maps = maps_for(rules, seed);
    let (x, z) = (x_km * 1000.0, z_km * 1000.0);
    let (k, inland) = maps.land_field(x, z);
    // The field and the arm along 12 km to the east, every 500 blocks.
    for step in 0..24 {
        let qx = x_km + 0.5 * f64::from(step);
        let f = maps.land().seas(qx * 1000.0, z).0;
        match maps.land().arm_probe(qx, z_km) {
            Some([base, fine, depth, off, width, shore]) => println!(
                "  {qx:.1}: field {f:.3}, base {base:.3} (fine {fine:.3}), arm depth {depth:.2} off {off:.3} width {width:.3} shore {shore:.2}"
            ),
            None => println!("  {qx:.1}: field {f:.3}, no arm"),
        }
    }
    let g = maps
        .view(
            1,
            [x as i32 - 64, z as i32 - 64],
            [x as i32 + 64, z as i32 + 64],
        )
        .ground_lod(x as i32, z as i32);
    println!("{rules} seed {seed} at ({x_km}, {z_km}) km: field {k:.3}, inland sea {inland}, ground of map level 1 {:.0} blocks", f64::from(g) / 256.0);
    for j in -1..=1 {
        for i in -1..=1 {
            let (ci, cj) = (
                (x_km / 196.0).floor() as i64 + i,
                (z_km / 196.0).floor() as i64 + j,
            );
            if let Some(s) = maps.land().inland_sea(ci, cj) {
                let d = ((s.cx - x_km) * (s.cx - x_km) + (s.cz - z_km) * (s.cz - z_km)).sqrt();
                println!(
                    "  an inland sea at ({:.0}, {:.0}) km, radius {:.0} km, {d:.0} km away",
                    s.cx, s.cz, s.radius
                );
            }
            let (pi, pj) = (
                (x_km / 230.0).floor() as i64 + i,
                (z_km / 230.0).floor() as i64 + j,
            );
            if let Some(p) = maps.steepness().plateau(pi, pj) {
                let d = ((p.cx - x_km) * (p.cx - x_km) + (p.cz - z_km) * (p.cz - z_km)).sqrt();
                println!(
                    "  a plateau at ({:.0}, {:.0}) km, radius {:.0} km, {d:.0} km away",
                    p.cx, p.cz, p.radius
                );
            }
        }
    }
}

/// The closed basins, the inland seas and the plateaus of the 2,098 km round
/// the origin (four regions of map level 0), and how many basins have their
/// floor under the sea.
fn basins(rules: &str) {
    for seed in SEEDS {
        let maps = maps_for(rules, seed);
        let mut seen = std::collections::BTreeMap::new();
        for (rx, rz) in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
            for b in &maps.region(0, rx, rz).grid.basins {
                seen.insert(b.id, (b.floor, b.rim));
            }
        }
        let under = seen.values().filter(|b| b.0 < 0).count();
        let deepest = seen.values().map(|b| b.0).min().unwrap_or(0) as f64 / 256.0;
        let found: Vec<_> = (-5..5)
            .flat_map(|j| (-5..5).map(move |i| (i, j)))
            .filter_map(|(i, j)| maps.steepness().plateau(i, j))
            .collect();
        let plateaus = found.len();
        for p in found
            .iter()
            .filter(|p| p.cx.abs() < 300.0 && p.cz.abs() < 300.0)
        {
            println!(
                "  a plateau at ({:.0}, {:.0}) km, radius {:.0} km",
                p.cx, p.cz, p.radius
            );
        }
        println!(
            "{rules} seed {seed}: {} closed basins, {under} with the floor under the sea (deepest {deepest:.0}); {plateaus} plateaus in 100 cells of 230 km",
            seen.len()
        );
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rules = a.get(2).map_or("as-built", String::as_str);
    match a.get(1).map(String::as_str) {
        Some("map") => map(
            rules,
            arg(&a, 3, 1000),
            arg(&a, 4, 0.0),
            arg(&a, 5, 0.0),
            arg(&a, 6, 512.0),
            arg(&a, 7, 1024),
            a.get(8).map_or("land.png", String::as_str),
        ),
        Some("shape") => shape(rules, arg(&a, 3, 2048.0), arg(&a, 4, 4.0)),
        Some("sight") => sight(rules),
        Some("inland") => inland(rules, arg(&a, 3, 0)),
        Some("way") => way(rules),
        Some("slope") => slope(rules),
        Some("probe") => probe(rules, arg(&a, 3, 1000), arg(&a, 4, 0.0), arg(&a, 5, 0.0)),
        Some("basins") => basins(rules),
        Some("place") => place(),
        Some("origins") => origins(),
        Some("smooth") => smooth(rules),
        Some("sizes") => sizes(
            rules,
            arg(&a, 3, 1000),
            arg(&a, 4, 0.0),
            arg(&a, 5, 0.0),
            arg(&a, 6, 64.0),
        ),
        Some("islands") => islands(
            rules,
            arg(&a, 3, 0),
            arg(&a, 4, 0.0),
            arg(&a, 5, 0.0),
            arg(&a, 6, 32.0),
        ),
        Some("bias") => bias(
            rules,
            arg(&a, 3, 0.275),
            arg(&a, 4, 2048.0),
            arg(&a, 5, 4.0),
        ),
        _ => eprintln!("see the top of this file"),
    }
}
