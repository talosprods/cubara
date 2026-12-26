//! Not for the repository: where the ground is wet, how much of each land there is, and the raw
//! fields of the best places, to tune the rule of `soak.rs` by eye.
//!   zz_wet <dump|shares> <worlds> <squares> <out dir>
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cubara_voxel::{BiomeRegistry, BlockRegistry, StructureRegistry};
use cubara_world::biome::{bend_at, Surfaces};
use cubara_world::climate::ClimateView;
use cubara_world::hydro::{Hydro, Near};
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};

fn assets() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn names() -> Vec<String> {
    let blocks = BlockRegistry::load(&assets().join("blocks")).unwrap();
    let trees = StructureRegistry::load(&assets().join("structures")).unwrap();
    let all = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).unwrap();
    all.all().iter().map(|b| b.name.replace("cubara:", "")).collect()
}

fn gen(seed: u64) -> WorldGen {
    let blocks = BlockRegistry::load(&assets().join("blocks")).unwrap();
    let surfaces = Surfaces::load(&assets(), &blocks).unwrap();
    WorldGen::new(seed).with_biomes(Arc::new(surfaces))
}

/// Squares of 1,024 spread over 300 km, the same for every run.
fn square(seed: u64, k: usize) -> [i32; 2] {
    let mut h = seed ^ (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        h
    };
    [0; 2].map(|_: i32| ((next() % 293) as i32 - 146) * 1024)
}

const S: i32 = 1024;

struct Found {
    at: [i32; 2],
    land: u32,
    of: BTreeMap<String, u32>,
    /// Columns on dry land in the design's swamp; in a desert's strip.
    swamp: u32,
    strip: u32,
}

fn look(gen: &WorldGen, names: &[String], at: [i32; 2]) -> Option<Found> {
    let [x0, z0] = at;
    let corner = |a: i32, b: i32| gen.maps().ground(x0 + a, z0 + b) > 0;
    if ![(512, 512), (100, 100), (900, 100), (100, 900), (900, 900)].into_iter().any(|(a, b)| corner(a, b)) {
        return None;
    }
    let (min, max) = ([x0 - 1, z0 - 1], [x0 + S, z0 + S]);
    let view = ClimateView::over(gen.maps(), min, max);
    let tile = gen.tiled(min, max);
    let mut f = Found { at, land: 0, of: BTreeMap::new(), swamp: 0, strip: 0 };
    for k in 0..32 * 32 {
        let (x, z) = (x0 + 16 + (k % 32) * 32, z0 + 16 + (k / 32) * 32);
        let c = tile.column(x, z);
        if c.surface < SEA_LEVEL && c.water_top == Some(SEA_LEVEL) || c.water_top.is_some() {
            continue;
        }
        f.land += 1;
        let biome = tile.biome_at(x, z).unwrap();
        *f.of.entry(names[usize::from(biome.0)].clone()).or_default() += 1;
        let climate = view.at(x, z);
        if let Some(lies) = tile.wetted_by(x, z) {
            // (By the rule as the design has it.)
            let half = (lies.reach - 180.0).max(0.0) / 0.5;
            let reach = (32.0 + 8.0 * half).min(240.0);
            let soak = 600.0 * (1.0 - lies.off.max(0.0) / reach) - 60.0 * lies.up;
            let t = climate.t_at(c.surface);
            if soak > 0.0 && f64::from(climate.wet) + soak > 1100.0 && (300..2300).contains(&t) {
                f.swamp += 1;
            }
            if soak > 150.0 && climate.wet < 150 && t > 1500 {
                f.strip += 1;
            }
        }
    }
    Some(f)
}

/// Eight fields a column, 16-bit little-endian: surface, water, off * 8, reach * 32, up * 8, humidity,
/// warmth at the ground, patch.
fn dump(gen: &WorldGen, [x0, z0]: [i32; 2], side: i32, step: i32, to: &Path) {
    let (min, max) = ([x0 - 1, z0 - 1], [x0 + side, z0 + side]);
    let tiles: Vec<[i32; 2]> = (0..side / 512).flat_map(|b| (0..side / 512).map(move |a| [a, b])).collect();
    let n = (side / step) as usize;
    let out = Mutex::new(vec![0i16; n * n * 8]);
    let next = AtomicUsize::new(0);
    let view = ClimateView::over(gen.maps(), min, max);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some([a, b]) = tiles.get(k) else { break };
                let (tx, tz) = (x0 + a * 512, z0 + b * 512);
                let tile = gen.tiled([tx - 1, tz - 1], [tx + 512, tz + 512]);
                let m = 512 / step;
                let mut rows = Vec::new();
                for j in 0..m {
                    let mut row = Vec::new();
                    for i in 0..m {
                        let (x, z) = (tx + i * step, tz + j * step);
                        let c = tile.column(x, z);
                        let l = tile.wetted_by(x, z);
                        let climate = view.at(x, z);
                        let clip = |v: f64| v.clamp(-32000.0, 32000.0) as i16;
                        row.extend([
                            c.surface as i16,
                            c.water_top.map_or(-32768, |y| y as i16),
                            l.map_or(32767, |l| clip(l.off * 8.0)),
                            l.map_or(0, |l| clip(l.reach * 32.0)),
                            l.map_or(0, |l| clip(l.up * 8.0)),
                            climate.wet as i16,
                            climate.t_at(c.surface) as i16,
                            bend_at(gen.maps().seed(), x, z).patch as i16,
                        ]);
                    }
                    rows.push(row);
                }
                let mut all = out.lock().unwrap();
                for (j, row) in rows.iter().enumerate() {
                    let at = ((*b * m) as usize + j) * n + (*a * m) as usize;
                    all[at * 8..at * 8 + row.len()].copy_from_slice(row);
                }
            });
        }
    });
    let bytes: Vec<u8> = out.into_inner().unwrap().iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(to, bytes).unwrap();
}

/// The ponds of dry land within `far` of the origin that hold water, nearest first.
fn oases(gen: &WorldGen, far: i32) -> (Vec<[f64; 4]>, u32) {
    let hydro = Hydro::new(gen.maps().clone());
    let (found, all) = (Mutex::new(Vec::new()), AtomicUsize::new(0));
    let n = far / 4096;
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed) as i32;
                if k >= 4 * n * n {
                    break;
                }
                let at = [(k % (2 * n) - n) * 4096, (k / (2 * n) - n) * 4096];
                let view = ClimateView::over(gen.maps(), at, at.map(|v| v + 4095));
                if view.at(at[0] + 2048, at[1] + 2048).wet >= 300 {
                    continue;
                }
                let mut near = Near::default();
                hydro.lakes_area(at.map(f64::from), at.map(|v| f64::from(v + 4096)), 64, &mut near);
                for l in near.lakes() {
                    let inside = [l.x, l.z].iter().zip(at).all(|(v, a)| (f64::from(a)..f64::from(a + 4096)).contains(v));
                    if l.level != 2 || !inside || view.at(l.x as i32, l.z as i32).wet >= 250 {
                        continue;
                    }
                    all.fetch_add(1, Ordering::Relaxed);
                    if !l.dry {
                        found.lock().unwrap().push([l.x, l.z, l.r, f64::from(view.at(l.x as i32, l.z as i32).t_sl)]);
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| (a[0] * a[0] + a[1] * a[1]).total_cmp(&(b[0] * b[0] + b[1] * b[1])));
    (found, all.into_inner() as u32)
}

/// For desert places of a world, km apart: how far the nearest water is without springs, by the lines at least 2 and
/// at least 8 wide, and every pond that lies dry (or has a spring of today's) with its id and how far it is.
fn springs(seed: u64, places: usize) -> String {
    use cubara_world::places::rings;
    const FAR: f64 = 10_000.0;
    let gen = gen(seed);
    let maps = gen.maps();
    let hydro = Hydro::new(maps.clone());
    let mut near = Near::default();
    let mut out = String::new();
    let squares = rings(2048, 64).filter(|&(x, z)| {
        let c = maps.climate_at(x + 1024, z + 1024);
        c.t_sl > 1700 && c.wet < 150 && maps.land_field(f64::from(x + 1024), f64::from(z + 1024)).0 > 0.0
    });
    for (x, z) in squares.step_by(11).take(places) {
        let at = [x + 1024, z + 1024].map(f64::from);
        let (from, to) = (at.map(|v| v - FAR), at.map(|v| v + FAR));
        let off = |x: f64, z: f64| ((x - at[0]) * (x - at[0]) + (z - at[1]) * (z - at[1])).sqrt();
        let mut lines = [1e9f64; 2];
        for (k, q) in [64, 256].into_iter().enumerate() {
            hydro.near_area(from, to, q, &mut near);
            for (_, pts) in near.pieces() {
                for p in pts.iter().filter(|p| p.state == 1) {
                    lines[k] = lines[k].min(off(p.x, p.z));
                }
            }
        }
        hydro.lakes_area(from, to, 64, &mut near);
        let (mut lake, mut ponds) = (1e9f64, Vec::new());
        for l in near.lakes() {
            let wet = maps.climate_at(l.x as i32, l.z as i32).wet;
            let today = l.level == 2 && wet < 250 && l.id % 20 == 0;
            if l.dry || today {
                if l.level == 2 && wet < 250 && off(l.x, l.z) < FAR {
                    ponds.push(format!("[{},{:.0}]", l.id % 5040, off(l.x, l.z)));
                }
            } else {
                lake = lake.min(off(l.x, l.z));
            }
        }
        out += &format!("[{seed},{x},{z},{:.0},{:.0},{:.0},[{}]]\n", lines[0], lines[1], lake, ponds.join(","));
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (what, worlds, squares) = (a[0].as_str(), a[1].parse::<u64>().unwrap(), a[2].parse::<usize>().unwrap());
    let dir = Path::new(&a[3]).to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    if what == "springs" {
        let all: Vec<String> = std::thread::scope(|s| {
            let of: Vec<_> = (0..worlds).map(|w| s.spawn(move || springs(if w == 0 { DEFAULT_SEED } else { w * 1000 + 7 }, squares))).collect();
            of.into_iter().map(|w| w.join().unwrap()).collect()
        });
        std::fs::write(dir.join("springs.txt"), all.concat()).unwrap();
        return;
    }
    let names = names();
    let mut index = std::fs::File::create(dir.join("index.txt")).unwrap();
    for w in 0..worlds {
        let seed = if w == 0 { DEFAULT_SEED } else { w * 1000 + 7 };
        let gen = gen(seed);
        let (found, next) = (Mutex::new(Vec::new()), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= squares {
                        break;
                    }
                    if let Some(f) = look(&gen, &names, square(seed, k)) {
                        found.lock().unwrap().push(f);
                    }
                });
            }
        });
        let mut found = found.into_inner().unwrap();
        found.sort_by_key(|f| f.at);
        let land: u32 = found.iter().map(|f| f.land).sum();
        let mut of: BTreeMap<String, u32> = BTreeMap::new();
        for f in &found {
            for (k, v) in &f.of {
                *of.entry(k.clone()).or_default() += v;
            }
        }
        let shares: Vec<String> = of.iter().map(|(k, v)| format!("{k} {:.2}%", 100.0 * f64::from(*v) / f64::from(land))).collect();
        let line = format!("world {seed}: {land} columns of land in {} squares: {}", found.len(), shares.join(", "));
        println!("{line}");
        writeln!(index, "{line}").unwrap();
        // How many squares hold a swamp, and how much of the fullest.
        let mut most: Vec<(u32, [i32; 2])> = found.iter().map(|f| (*f.of.get("swamp").unwrap_or(&0), f.at)).collect();
        most.sort_by_key(|m| std::cmp::Reverse(m.0));
        let with = most.iter().filter(|m| m.0 > 0).count();
        let line = format!("  a swamp in {with} squares; the fullest (of 1024): {:?}", &most[..most.len().min(6)]);
        println!("{line}");
        writeln!(index, "{line}").unwrap();
        if what == "dump" {
            let mut pick = |name: &str, by: &dyn Fn(&Found) -> u32, n: usize, k: &str| {
                let mut order: Vec<&Found> = found.iter().filter(|f| by(f) > 0).collect();
                order.sort_by_key(|f| std::cmp::Reverse(by(f)));
                for (i, f) in order.iter().take(n).enumerate() {
                    let file = format!("{name}_{seed}_{i}.bin");
                    dump(&gen, [f.at[0] - 512, f.at[1] - 512], 2048, 4, &dir.join(&file));
                    let line = format!("{file} from {} {} score {} {k}", f.at[0] - 512, f.at[1] - 512, by(f));
                    println!("{line}");
                    writeln!(index, "{line}").unwrap();
                }
            };
            pick("swamp", &|f| f.swamp, 3, "side 2048 step 4");
            pick("strip", &|f| f.strip, 3, "side 2048 step 4");
        }
        let (ponds, all) = oases(&gen, 65536);
        let line = format!("  oases within 65 km: {} of {all} dry ponds in dry land: {:?}", ponds.len(), &ponds[..ponds.len().min(5)]);
        println!("{line}");
        writeln!(index, "{line}").unwrap();
        if what == "dump" {
            for (i, p) in ponds.iter().filter(|p| p[3] > 1700.0).take(3).enumerate() {
                let at = [p[0] as i32 - 512, p[1] as i32 - 512];
                let file = format!("oasis_{seed}_{i}.bin");
                dump(&gen, at, 1024, 2, &dir.join(&file));
                writeln!(index, "{file} from {} {} score {:.0} side 1024 step 2", at[0], at[1], p[2]).unwrap();
            }
        }
    }
}
