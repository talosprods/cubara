//! The ten lands as pictures and shares (`docs/BIOMES.md` §14, questions 1 and
//! 8, and §6.4), and what a column costs with the switch on and off (§11).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cubara_voxel::biome::BiomeRegistry;
use cubara_voxel::{BlockRegistry, StructureRegistry};
use cubara_world::biome::{bend_at, Biomes, Surfaces};
use cubara_world::climate::{Climate, ClimateRules, ClimateView};
use cubara_world::far::{self, PatchKey};
use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::{Maps, View};
use cubara_world::map::node::wet_state;
use cubara_world::places::{self, Eye};
use cubara_world::TerrainBlocks;
use cubara_world::WorldGen;

use super::png;

const SEA_LEVEL: i32 = cubara_world::SEA_LEVEL;
/// White all summer below this in the warmest time (`SEASONS.md` §4.3).
const SNOW: i32 = 250;
const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

fn games() -> (BiomeRegistry, Biomes) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let trees = StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
    let registry = BiomeRegistry::load(&assets.join("biomes"), &blocks, &trees).expect("biomes");
    let biomes = Biomes::new(&registry);
    (registry, biomes)
}

/// The colour a land has on a map. A biome the table does not know is magenta.
fn colour(name: &str) -> [f64; 3] {
    match name.trim_start_matches("cubara:") {
        "tundra" => [158.0, 152.0, 128.0],
        "taiga" => [48.0, 92.0, 84.0],
        "giant_forest" => [46.0, 112.0, 38.0],
        "grassland" => [132.0, 180.0, 70.0],
        "steppe" => [196.0, 172.0, 92.0],
        "savanna" => [204.0, 140.0, 50.0],
        "desert" => [238.0, 214.0, 142.0],
        "rainforest" => [8.0, 70.0, 44.0],
        "swamp" => [92.0, 92.0, 60.0],
        "alpine_meadow" => [152.0, 178.0, 126.0],
        _ => [255.0, 0.0, 255.0],
    }
}

/// `f(j)` for every `j < n`, on three threads, in order.
fn rows<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let j = next.fetch_add(1, Ordering::Relaxed);
                if j >= n {
                    break;
                }
                let v = f(j);
                out.lock().unwrap().push((j, v));
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|p| p.0);
    out.into_iter().map(|p| p.1).collect()
}

/// The climate of an area by rules a picture asks for, over the maps' land and
/// the ground of map level 0: [`ClimateView::over`] with other numbers.
fn climate_over(rules: ClimateRules, maps: &Maps, min: [i32; 2], max: [i32; 2]) -> ClimateView {
    let heights = maps.view(
        0,
        [min[0] - 40_000, min[1] - 512],
        [max[0] + 512, max[1] + 512],
    );
    ClimateView::over_with(
        rules,
        maps.seed(),
        &|x, z| maps.land_field(x, z).0,
        &|x, z| heights.ground_lod(x, z),
        min,
        max,
    )
}

/// One column of a picture: its ground in blocks above the sea (under 0 at
/// sea), and its climate.
#[derive(Clone, Copy)]
struct Column {
    g: f64,
    sea: bool,
    climate: Climate,
}

/// `n` x `n` columns `step` apart from `(x0, z0)`, the ground of map level
/// `level`.
fn columns(
    rules: ClimateRules,
    maps: &Maps,
    level: usize,
    (x0, z0): (i32, i32),
    step: i32,
    n: usize,
) -> Vec<Column> {
    const BAND: usize = 32;
    let bands = rows(n.div_ceil(BAND), |b| {
        let j0 = b * BAND;
        let j1 = (j0 + BAND).min(n);
        let at = |i: usize, o: i32| o + i as i32 * step;
        let mut out = Vec::with_capacity((j1 - j0) * n);
        for i0 in (0..n).step_by(BAND) {
            let i1 = (i0 + BAND).min(n);
            let (min, max) = ([at(i0, x0), at(j0, z0)], [at(i1, x0), at(j1, z0)]);
            let view = climate_over(rules, maps, min, max);
            let heights: View<'_> = maps.view(level, min, max);
            for j in j0..j1 {
                for i in i0..i1 {
                    let (x, z) = (at(i, x0), at(j, z0));
                    let g = f64::from(heights.ground_lod(x, z)) / 256.0;
                    let sea = maps.land_field(x as f64, z as f64).0 < 0.0;
                    let climate = view.at(x, z);
                    out.push((j * n + i, Column { g, sea, climate }));
                }
            }
        }
        out
    });
    let mut all: Vec<(usize, Column)> = bands.into_iter().flatten().collect();
    all.sort_by_key(|p| p.0);
    all.into_iter().map(|p| p.1).collect()
}

/// The land of a column (its id) and whether it is white all summer.
fn land_of(biomes: &Biomes, seed: u64, x: i32, z: i32, c: &Column) -> (usize, bool) {
    let y = SEA_LEVEL + c.g.max(0.0) as i32;
    let id = biomes.pick(&c.climate, y, bend_at(seed, x, z)).0 as usize;
    (id, c.climate.t_at(y) + c.climate.amp < SNOW)
}

/// **Question 1: how large a land is.** 200 x 200 km of the world of `seed`
/// round `(cx, cz)` km from above, three times: as built, at half the scale and
/// at a third. The rivers and lakes are those of the half.
pub fn lands(seed: u64, cx: f64, cz: f64, out: &str) {
    const KM: f64 = 200.0;
    const PX: usize = 1000;
    std::fs::create_dir_all(out).expect("the folder for the pictures");
    let (registry, biomes) = games();
    let maps = Maps::for_the_game(cubara_world::maps_seed(seed)).with_biomes();
    let side = KM * 1000.0;
    let (x0, z0) = (cx * 1000.0 - side / 2.0, cz * 1000.0 - side / 2.0);
    let step = (side / PX as f64) as i32;
    let mpp = f64::from(step);
    let hydro = Hydro::new(Arc::clone(&maps));
    let mut near = Near::default();
    hydro.near_area_of_level([x0, z0], [x0 + side, z0 + side], 1, &mut near);
    for (file, shrink) in [
        ("lands_a_as_built", 1.0),
        ("lands_b_half", 2.0),
        ("lands_c_third", 3.0),
    ] {
        let rules = ClimateRules {
            shrink,
            ..ClimateRules::BIOMES
        };
        let n = PX + 1;
        let cols = columns(rules, &maps, 2, (x0 as i32, z0 as i32), step, n);
        let mut rgb = vec![0u8; PX * PX * 3];
        let mut count = vec![0usize; registry.all().len() + 1];
        for j in 0..PX {
            for i in 0..PX {
                let c = &cols[j * n + i];
                let (x, z) = (x0 as i32 + i as i32 * step, z0 as i32 + j as i32 * step);
                let col = if c.sea {
                    let d = (-c.g / 600.0).clamp(0.0, 1.0);
                    [70.0 - 45.0 * d, 130.0 - 70.0 * d, 180.0 - 60.0 * d]
                } else {
                    let (id, white) = land_of(&biomes, maps.seed(), x, z, c);
                    count[id] += 1;
                    let base = if white {
                        count[registry.all().len()] += 1;
                        [244.0, 246.0, 250.0]
                    } else {
                        colour(&registry.all()[id].name)
                    };
                    // Light from the north-west, the relief drawn several times
                    // as high as it is wide so that hills read at this scale.
                    let g = c.g.max(0.0);
                    let dx = (cols[j * n + i + 1].g.max(0.0) - g) / mpp;
                    let dz = (cols[(j + 1) * n + i].g.max(0.0) - g) / mpp;
                    let e = 6.0;
                    let shade =
                        (1.0 + 0.7 * e * (dx + dz)) / (1.0 + e * e * (dx * dx + dz * dz)).sqrt();
                    base.map(|v| v * (0.6 + 0.4 * shade.clamp(0.0, 1.5)))
                };
                put(&mut rgb, PX, i, j, col);
            }
        }
        let river = [40.0, 110.0, 215.0];
        for l in near.lakes().iter().filter(|l| !l.dry) {
            for j in 0..PX {
                for i in 0..PX {
                    let (x, z) = (x0 + i as f64 * mpp, z0 + j as f64 * mpp);
                    if l.sdf(x, z) < 0.0 {
                        put(&mut rgb, PX, i, j, river);
                    }
                }
            }
        }
        // The rivers of map level 1: every brook would cover the land.
        for (_, points) in near.pieces() {
            for s in points.windows(2) {
                if s[0].state != wet_state::WET || s[1].state != wet_state::WET {
                    continue;
                }
                let len = (s[1].x - s[0].x).hypot(s[1].z - s[0].z);
                let parts = (len / (mpp * 0.5)).ceil().max(1.0) as usize;
                for k in 0..=parts {
                    let t = k as f64 / parts as f64;
                    let x = s[0].x + t * (s[1].x - s[0].x);
                    let z = s[0].z + t * (s[1].z - s[0].z);
                    let (i, j) = (((x - x0) / mpp) as i64, ((z - z0) / mpp) as i64);
                    let wide = f64::from(s[0].half_width) / mpp > 0.7;
                    for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (i, j) = (i + a, j + b);
                        let one = a == 0 && b == 0;
                        if (one || wide) && i >= 0 && j >= 0 && i < PX as i64 && j < PX as i64 {
                            put(&mut rgb, PX, i as usize, j as usize, river);
                        }
                    }
                }
            }
        }
        std::fs::write(format!("{out}/{file}.png"), png::encode(PX, PX, &rgb)).expect("write");
        let land: usize = count[..registry.all().len()].iter().sum();
        let shares: Vec<String> = registry
            .all()
            .iter()
            .enumerate()
            .map(|(i, b)| {
                format!(
                    "{} {:.1}",
                    &b.name[7..],
                    100.0 * count[i] as f64 / land as f64
                )
            })
            .collect();
        println!(
            "{file}: world seed {seed}, {KM} km round ({cx}, {cz}) km, land {:.0}%, white {:.1}%: {}",
            100.0 * land as f64 / (PX * PX) as f64,
            100.0 * count[registry.all().len()] as f64 / land as f64,
            shares.join(", ")
        );
    }
}

fn put(rgb: &mut [u8], width: usize, i: usize, j: usize, c: [f64; 3]) {
    for k in 0..3 {
        rgb[(j * width + i) * 3 + k] = c[k].clamp(0.0, 255.0) as u8;
    }
}

/// **Question 8: a mountain in summer**, from its foot to its top, seen from the
/// side and a little from above, with the fall of 0.65, 1.0 and 1.5 degrees in
/// 100 blocks. The mountain is the one of 400 km round the world's origin that
/// stands highest over its own valleys, where the year at sea level is mild
/// (13 to 19 °C) and not dry; it is looked at from its lowest side.
pub fn mountain(seed: u64, out: &str) {
    const W: usize = 1200;
    const H: usize = 760;
    const SPAN: f64 = 14_000.0;
    /// How many times as high as wide the ground is drawn.
    const UP: f64 = 2.0;
    const WIDE: usize = 401;
    std::fs::create_dir_all(out).expect("the folder for the pictures");
    let (registry, biomes) = games();
    let maps = Maps::for_the_game(cubara_world::maps_seed(seed)).with_biomes();
    let rules = ClimateRules::BIOMES;
    const APART: i32 = 1000;
    let origin = -APART * (WIDE as i32 - 1) / 2;
    let wide = columns(rules, &maps, 2, (origin, origin), APART, WIDE);
    // The lowest ground within 7 km of a place.
    let foot_of = |at: usize| {
        let (i, j) = (at % WIDE, at / WIDE);
        let mut low = f64::MAX;
        for b in j.saturating_sub(7)..(j + 8).min(WIDE) {
            for a in i.saturating_sub(7)..(i + 8).min(WIDE) {
                low = low.min(wide[b * WIDE + a].g.max(0.0));
            }
        }
        low
    };
    let (best, _) = (0..wide.len())
        .filter(|&k| {
            let c = &wide[k];
            !c.sea && c.g > 1400.0 && (1300..1900).contains(&c.climate.t_sl) && c.climate.wet > 500
        })
        .map(|k| (k, wide[k].g - foot_of(k)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a mild mountain in 200 km");
    let (px, pz) = (
        origin + (best % WIDE) as i32 * APART,
        origin + (best / WIDE) as i32 * APART,
    );
    let step = (SPAN / W as f64) as i32;
    let n = W + 1;
    let (x0, z0) = (px - step * W as i32 / 2, pz - step * W as i32 / 2);
    // Where the column `i` across and `j` from the back stands in the square,
    // looked at from each of its four sides.
    let turned = |side: usize, i: usize, j: usize| match side {
        0 => (i, j),
        1 => (W - i, W - j),
        2 => (j, W - i),
        _ => (W - j, i),
    };
    let ground = columns(rules, &maps, 3, (x0, z0), step, n);
    let near_third = |side: usize| {
        let mut sum = 0.0;
        for j in (2 * n / 3..n).step_by(8) {
            for i in (0..n).step_by(8) {
                let (a, b) = turned(side, i, j);
                sum += ground[b * n + a].g.max(0.0);
            }
        }
        sum
    };
    let side = (0..4)
        .min_by(|&a, &b| near_third(a).total_cmp(&near_third(b)))
        .unwrap_or(0);
    for (file, lapse) in [
        ("mountain_a_065", 65),
        ("mountain_b_100", 100),
        ("mountain_c_150", 150),
    ] {
        let rules = ClimateRules { lapse, ..rules };
        let cols = columns(rules, &maps, 3, (x0, z0), step, n);
        let top = cols.iter().map(|c| c.g).fold(0.0, f64::max);
        let foot = cols.iter().map(|c| c.g.max(0.0)).fold(top, f64::min);
        // The picture stands on the lowest ground of the side it is seen from.
        let front = (0..n)
            .map(|i| {
                let (a, b) = turned(side, i, W);
                cols[b * n + a].g.max(0.0)
            })
            .fold(top, f64::min);
        let up = UP / f64::from(step);
        let tilt = 0.28;
        let base = (H as f64 - 24.0) + front * up;
        let mut rgb = vec![0u8; W * H * 3];
        for j in 0..H {
            let t = j as f64 / H as f64;
            for i in 0..W {
                let sky = [120.0 + 90.0 * t, 165.0 + 65.0 * t, 225.0 + 20.0 * t];
                put(&mut rgb, W, i, j, sky);
            }
        }
        let at = |i: usize, j: usize| {
            let (a, b) = turned(side, i, j);
            (a, b, &cols[b * n + a])
        };
        // From far to near, each column painted down over what lies behind it.
        for j in 0..W {
            let depth = (W - 1 - j) as f64;
            for i in 0..W {
                let (a, b, c) = at(i, j);
                let (x, z) = (x0 + a as i32 * step, z0 + b as i32 * step);
                let g = c.g.max(0.0);
                let dx = (at(i + 1, j).2.g.max(0.0) - g) / f64::from(step);
                let dz = (at(i, j + 1).2.g.max(0.0) - g) / f64::from(step);
                let steep = (dx * dx + dz * dz).sqrt();
                let (id, white) = land_of(&biomes, maps.seed(), x, z, c);
                let name = &registry.all()[id].name;
                let y = SEA_LEVEL + g as i32;
                let bare = c.climate.t_at(y) + c.climate.amp < 1000;
                // Woods speckled by their crowns, bare ground grey where steep.
                let mixed =
                    (x as u32).wrapping_mul(0x9e37_79b9) ^ (z as u32).wrapping_mul(0x85eb_ca6b);
                let speckle = (mixed.wrapping_mul(0xc2b2_ae35) >> 16) % 13;
                let mut col = if c.sea {
                    [50.0, 100.0, 170.0]
                } else if white {
                    [246.0, 248.0, 252.0]
                } else if bare {
                    let rock = (steep * 1.6).clamp(0.0, 1.0);
                    [172.0 - 52.0 * rock, 164.0 - 52.0 * rock, 112.0 - 2.0 * rock]
                } else if name.ends_with("forest") || name.ends_with("taiga") {
                    let dark = if speckle < 5 { 0.72 } else { 1.0 };
                    colour(name).map(|v| v * dark)
                } else {
                    colour(name)
                };
                if !c.sea {
                    let e = 1.2;
                    let shade =
                        (1.0 + e * (dx + 0.5 * dz)) / (1.0 + e * e * (dx * dx + dz * dz)).sqrt();
                    col = col.map(|v| v * (0.55 + 0.45 * shade.clamp(0.0, 1.5)));
                }
                // The farther, the more of the sky's colour.
                let haze = depth / W as f64 * 0.35;
                let sky = [180.0, 205.0, 235.0];
                col = [0, 1, 2].map(|k| col[k] + haze * (sky[k] - col[k]));
                let screen = base - g * up - depth * tilt;
                let from = screen.max(0.0) as usize;
                // Down to where the nearer columns will paint over it; the front
                // row stands on the cut through the earth.
                let under = if j == W - 1 {
                    H
                } else {
                    (from + 2 + (g * up) as usize).min(H)
                };
                for py in from..under {
                    let cut = j == W - 1 && py > from + 3;
                    put(
                        &mut rgb,
                        W,
                        i,
                        py,
                        if cut { [74.0, 60.0, 48.0] } else { col },
                    );
                }
            }
        }
        std::fs::write(format!("{out}/{file}.png"), png::encode(W, H, &rgb)).expect("write");
        println!(
            "{file}: world seed {seed}, {} km square round ({px}, {pz}), seen from side {side}, \
             {foot:.0} to {top:.0} blocks, warmth at sea level there {:.1} °C",
            SPAN / 1000.0,
            f64::from(wide[best].climate.t_sl) / 100.0
        );
    }
}

/// The shares of the ten lands over eight worlds of 524 km (`docs/BIOMES.md`
/// §6.4).
pub fn lands_shares() {
    const STEP: i32 = 2048;
    const N: usize = 256;
    let (registry, biomes) = games();
    let kinds = registry.all().len();
    let mut shares = vec![Vec::new(); kinds + 1];
    for seed in SEEDS {
        let maps = Maps::for_the_game(seed).with_biomes();
        let at = |i: usize| (i as i32 - N as i32 / 2) * STEP;
        let counts = rows(N, |j| {
            let z = at(j);
            let heights = maps.view(1, [at(0), z], [at(N - 1), z]);
            let mut count = vec![0usize; kinds + 2];
            for i in 0..N {
                let x = at(i);
                if maps.land_field(x as f64, z as f64).0 < 0.0 {
                    continue;
                }
                let column = Column {
                    g: f64::from(heights.ground_lod(x, z)) / 256.0,
                    sea: false,
                    climate: ClimateView::over(&maps, [x, z], [x, z]).at(x, z),
                };
                let (id, white) = land_of(&biomes, maps.seed(), x, z, &column);
                count[id] += 1;
                count[kinds] += white as usize;
                count[kinds + 1] += 1;
            }
            count
        });
        let mut all = vec![0usize; kinds + 2];
        for row in counts {
            for (a, b) in all.iter_mut().zip(row) {
                *a += b;
            }
        }
        for k in 0..=kinds {
            shares[k].push(100.0 * all[k] as f64 / all[kinds + 1] as f64);
        }
        println!("seed {seed}: {} land points", all[kinds + 1]);
    }
    println!("land | share of the land | the least of the eight worlds");
    for (k, v) in shares.iter().enumerate() {
        let name = registry
            .all()
            .get(k)
            .map_or("white all summer", |b| &b.name);
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let least = v.iter().copied().fold(f64::INFINITY, f64::min);
        println!("{name} | {mean:.1}% | {least:.1}%");
    }
}

/// What a column costs with the switch off and on, in nanoseconds: the median of
/// five passes over the same 64 chunks.
pub fn cost(seed: u64) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let surfaces = Surfaces::load(&assets, &blocks).expect("surfaces");
    let off = WorldGen::new(seed);
    let on = off.clone().with_biomes(Arc::new(surfaces));
    // The same maps as `on` with nothing worn: `on` less this is the grounds'.
    let bare = on.without_grounds();
    let chunks: Vec<[i32; 2]> = (0..64).map(|k| [(k % 8) * 16, (k / 8) * 16]).collect();
    let columns = (chunks.len() * 256) as f64;
    let time = |f: &dyn Fn()| {
        f();
        let mut t: Vec<f64> = (0..5)
            .map(|_| {
                let t0 = Instant::now();
                f();
                t0.elapsed().as_nanos() as f64
            })
            .collect();
        t.sort_by(f64::total_cmp);
        t[2]
    };
    let over = |gen: &WorldGen, f: &dyn Fn(&WorldGen, i32, i32)| {
        for &[x0, z0] in &chunks {
            let tile = gen.tiled([x0, z0], [x0 + 15, z0 + 15]);
            for z in z0..z0 + 16 {
                for x in x0..x0 + 16 {
                    f(&tile, x, z);
                }
            }
        }
    };
    for (name, gen) in [("off", &off), ("on", &on)] {
        let ground = time(&|| {
            over(gen, &|g, x, z| {
                std::hint::black_box(g.surface_height(x, z));
            })
        });
        let climate = time(&|| {
            over(gen, &|g, x, z| {
                std::hint::black_box(g.maps().climate_at(x, z));
            })
        });
        let biome = time(&|| {
            over(gen, &|g, x, z| {
                std::hint::black_box(g.biome_at(x, z));
            })
        });
        println!(
            "switch {name}: ground {:.0} ns a column, climate {:.0} ns, biome (climate, ground, bend, \
             nearest) {:.0} ns",
            ground / columns,
            climate / columns,
            biome / columns
        );
    }
    // The biome as it was asked before a chunk asked once: every column its own
    // climate, height, bend and nearest point.
    let table = on.surfaces().expect("surfaces").biomes().clone();
    let each = time(&|| {
        over(&on, &|g, x, z| {
            let climate = g.maps().climate_at(x, z);
            let bend = bend_at(g.maps().seed(), x, z);
            std::hint::black_box(table.pick(&climate, g.surface_height(x, z), bend));
        })
    });
    let asked = time(&|| {
        over(&on, &|g, x, z| {
            std::hint::black_box(g.surface_at(x, z));
        })
    });
    println!(
        "every column by itself, as before: {:.0} ns a column; its ground (surface_at, \
         four neighbours and all): {:.0} ns",
        each / columns,
        asked / columns
    );
    // A chunk that holds the surface, made: what its ground costs (§11).
    let terrain = TerrainBlocks::from_registry(&blocks);
    let worlds = [("off", &off), ("on, grounds left out", &bare), ("on", &on)];
    for (name, gen) in worlds {
        let origins: Vec<[i32; 3]> = chunks
            .iter()
            .map(|&[x, z]| {
                let y = gen.surface_height(x + 8, z + 8).div_euclid(16) * 16;
                [x, y, z]
            })
            .collect();
        let made = time(&|| {
            for &o in &origins {
                std::hint::black_box(gen.generate(o, 1, terrain));
            }
        });
        println!(
            "switch {name}: a chunk at the surface {:.1} us",
            made / chunks.len() as f64 / 1e3
        );
    }
    for (name, gen) in worlds {
        for level in [1u32, 4, 7] {
            let key = PatchKey::new(level, 3, 3);
            let made = time(&|| {
                std::hint::black_box(far::generate(gen, key));
            });
            println!(
                "switch {name}: a far patch of level {level} {:.1} ms",
                made / 1e6
            );
        }
    }
    // The heights a kept square's rain shadow walks: 17 rows of its 17 points
    // and the 128 lattice points upwind, from map level 0.
    let walk = time(&|| {
        let view = off.maps().view(0, [4096 - 32_768, 4096], [8448, 8448]);
        for j in 0..17 {
            for i in -128..17 {
                std::hint::black_box(view.ground_lod(4096 + i * 256, 4096 + j * 256));
            }
        }
    });
    println!(
        "the 2,465 heights of one square's shadow walk: {:.2} ms",
        walk / 1e6
    );
    let bend = time(&|| {
        over(&on, &|g, x, z| {
            std::hint::black_box(bend_at(g.maps().seed(), x, z));
        })
    });
    println!("bend alone: {:.0} ns a column", bend / columns);
    for (name, gen) in [("off", &off), ("on", &on)] {
        let square = [4096, 4096];
        let view = time(&|| {
            std::hint::black_box(ClimateView::over(
                gen.maps(),
                square,
                [square[0] + 4095, square[1] + 4095],
            ));
        });
        println!(
            "a kept square of 17 x 17 points, switch {name}: {:.2} ms",
            view / 1e6
        );
    }
}

/// Where step 3's pictures are taken from, as `--screenshot` takes it.
pub fn places(seed: u64) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let surfaces = Surfaces::load(&assets, &blocks).expect("surfaces");
    let gen = WorldGen::new(seed).with_biomes(Arc::new(surfaces));
    let say = |name: &str, eye: Option<Eye>| match eye {
        Some(Eye { at, look }) => println!(
            "{name}: --eye {:.1},{:.1},{:.1} --look {:.2},{:.2},{:.2}",
            at[0],
            at[1],
            at[2],
            look[0] / 100.0,
            look[1] / 100.0,
            look[2] / 100.0
        ),
        None => println!("{name}: none found"),
    };
    let beach = places::beach(&gen);
    say("beach", beach.map(|b| b.0));
    say("coast", beach.map(|b| b.1));
    say("border", places::biome_border(&gen));
    say("flank", places::bare_flank(&gen));
    // The ground round the beach's eye, seen from above (x east, z down): what
    // the top block is, and how high it stands over the sea.
    let Some((eye, _)) = beach else { return };
    let table = gen.surfaces().expect("surfaces");
    let [ex, ez] = [eye.at[0].floor() as i32, eye.at[2].floor() as i32];
    let stone = blocks.id_of("cubara:gravel");
    let grass = blocks.id_of("cubara:grass");
    for heights in [false, true] {
        for z in (ez - 24..=ez + 24).step_by(2) {
            let line: String = (ex - 32..=ex + 32)
                .map(|x| {
                    let ground = table.get(gen.surface_at(x, z));
                    let over = gen.surface_height(x, z) - SEA_LEVEL;
                    if (x, z) == (ex, ez) {
                        '@'
                    } else if heights {
                        match over {
                            ..=-1 => char::from(b'a' + (-over - 1).min(25) as u8),
                            _ => char::from(b'0' + over.min(9) as u8),
                        }
                    } else if ground.rock {
                        'R'
                    } else if ground.top == table.sand() {
                        if over < 0 {
                            '~'
                        } else {
                            's'
                        }
                    } else if Some(ground.top) == stone {
                        if over < 0 {
                            '='
                        } else {
                            'v'
                        }
                    } else if Some(ground.top) == grass {
                        'G'
                    } else {
                        '.'
                    }
                })
                .collect();
            println!("{line}");
        }
        println!();
    }
}
