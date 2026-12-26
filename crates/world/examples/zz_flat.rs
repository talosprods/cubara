//! Scratch: where level ground lies in wet land, and how much swamp there is.
//!   zz_flat dump <worlds> <squares> <out dir> <a world>   zz_flat count <worlds>
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cubara_voxel::BlockRegistry;
use cubara_world::biome::{bend_at, Surfaces};
use cubara_world::climate::ClimateView;
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};

fn gen(seed: u64) -> WorldGen {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).unwrap();
    WorldGen::new(seed).with_biomes(Arc::new(Surfaces::load(&assets, &blocks).unwrap()))
}

fn hash(seed: u64, k: u64) -> impl FnMut() -> u64 {
    let mut h = seed ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    move || {
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        h
    }
}

const S: i32 = 1024;

fn all(n: usize, f: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                if k >= n {
                    break;
                }
                f(k);
            });
        }
    });
}

/// Of a square: land, wet land, level wet land, the last with water in reach and under 3 blocks up; swamp as it is.
type Five = [u32; 5];

fn look(gen: &WorldGen, [x0, z0]: [i32; 2]) -> Five {
    let mut f = [0; 5];
    let view = ClimateView::over(gen.maps(), [x0 - 1, z0 - 1], [x0 + S, z0 + S]);
    let wet = (0..16).any(|k| view.at(x0 + k % 4 * 300 + 60, z0 + k / 4 * 300 + 60).wet > 700);
    let plane = |x: i32, z: i32| f64::from(gen.maps().ground(x, z)) / 256.0;
    if !(0..16).any(|k| plane(x0 + k % 4 * 300 + 60, z0 + k / 4 * 300 + 60) > 0.0) {
        return f;
    }
    let tile = wet.then(|| gen.tiled([x0 - 1, z0 - 1], [x0 + S, z0 + S]));
    let names = gen.surfaces().unwrap();
    let swamp = names.named("cubara:swamp").unwrap();
    for k in 0..24 * 24 {
        let (x, z) = (x0 + 20 + k % 24 * 42, z0 + 20 + k / 24 * 42);
        let h = plane(x, z);
        if h <= 0.0 {
            continue;
        }
        f[0] += 1;
        let Some(tile) = tile.as_ref() else { continue };
        let c = tile.column(x, z);
        let climate = view.at(x, z);
        if c.water_top.is_some() || climate.wet < 700 || climate.t_at(c.surface) < 300 {
            continue;
        }
        f[1] += 1;
        f[4] += u32::from(tile.biome_at(x, z) == Some(swamp));
        let rise = [(24, 0), (-24, 0), (0, 24), (0, -24)].map(|(a, b)| (plane(x + a, z + b) - h).abs() / 24.0);
        if rise.iter().copied().fold(0.0, f64::max) > 0.03 {
            continue;
        }
        f[2] += 1;
        f[3] += u32::from(tile.wetted_by(x, z).is_some_and(|l| l.up < 3.0));
    }
    f
}

/// Ten fields a column, 16-bit little-endian: surface, water, off * 8, reach * 32, up * 8, humidity, warmth at the ground,
/// patch, ground * 16, plane * 16.
fn dump(gen: &WorldGen, [x0, z0]: [i32; 2], side: i32, step: i32, to: &Path) {
    let n = (side / step) as usize;
    let out = Mutex::new(vec![0i16; n * n * 10]);
    let view = ClimateView::over(gen.maps(), [x0 - 1, z0 - 1], [x0 + side, z0 + side]);
    let across = side / 512;
    all((across * across) as usize, |k| {
        let (a, b) = (k as i32 % across, k as i32 / across);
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
                    clip(tile.land_height(x, z) * 16.0),
                    clip(f64::from(gen.maps().ground(x, z)) / 16.0),
                ]);
            }
            rows.push(row);
        }
        let mut all = out.lock().unwrap();
        for (j, row) in rows.iter().enumerate() {
            let at = ((b * m) as usize + j) * n + (a * m) as usize;
            all[at * 10..at * 10 + row.len()].copy_from_slice(row);
        }
    });
    let bytes: Vec<u8> = out.into_inner().unwrap().iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(to, bytes).unwrap();
}

/// The places `every_biome_occurs` asks, on the maps' own lattice and off it: land, wet enough, swamp among those.
fn count(seed: u64) {
    let gen = gen(seed);
    let names = gen.surfaces().unwrap();
    let swamp = names.named("cubara:swamp").unwrap();
    for (what, off) in [("on the lattice", [0, 0]), ("off it", [3_001, 1_717]), ("off it again", [-2_333, 4_099])] {
        let sums = [0; 3].map(|_| AtomicUsize::new(0));
        all(64 * 64, |k| {
            let (x, z) = ((k as i32 % 64 - 32) * 8_192 + off[0], (k as i32 / 64 - 32) * 8_192 + off[1]);
            if gen.maps().ground(x, z) <= 0 {
                return;
            }
            sums[0].fetch_add(1, Ordering::Relaxed);
            if gen.maps().climate_at(x, z).wet < 670 {
                return;
            }
            sums[1].fetch_add(1, Ordering::Relaxed);
            if gen.biome_at(x, z) == Some(swamp) {
                sums[2].fetch_add(1, Ordering::Relaxed);
            }
        });
        let [land, wet, in_a_swamp] = sums.map(|s| s.into_inner());
        println!("COUNT {seed} {what}: land {land}, wet {wet}, swamp {in_a_swamp}: {:.2}%", 100.0 * in_a_swamp as f64 / land as f64);
    }
}

/// Of the places `count` asks, everything a rule about level ground goes by, a line each: so the shares of any rule can be
/// worked out without building it. `S <seed> <x> <z> <humidity> <warmth> <off * 8> <reach> <up * 8> <patch>`, then how
/// steep the land is at the four points round it (thousandths) and where it lies between them (24ths).
fn shares(seed: u64) {
    let gen = gen(seed);
    let plane = |x: i32, z: i32| f64::from(gen.maps().ground(x, z)) / 256.0;
    let rise = |i: i32, j: i32| {
        let (x, z) = (i * 24, j * 24);
        let own = plane(x, z);
        let beside = [(24, 0), (-24, 0), (0, 24), (0, -24)].map(|(a, b)| (plane(x + a, z + b) - own).abs());
        (beside.into_iter().fold(0.0, f64::max) / 24.0 * 1000.0).round() as i32
    };
    let land = AtomicUsize::new(0);
    let lines = Mutex::new(Vec::new());
    for off in [[0, 0], [3_001, 1_717]] {
        all(64 * 64, |k| {
            let (x, z) = ((k as i32 % 64 - 32) * 8_192 + off[0], (k as i32 / 64 - 32) * 8_192 + off[1]);
            if gen.maps().ground(x, z) <= 0 {
                return;
            }
            land.fetch_add(1, Ordering::Relaxed);
            let climate = gen.maps().climate_at(x, z);
            if climate.wet < 600 {
                return;
            }
            let Some(l) = gen.wetted_by(x, z) else { return };
            let (i, j) = (x.div_euclid(24), z.div_euclid(24));
            let r = [rise(i, j), rise(i + 1, j), rise(i, j + 1), rise(i + 1, j + 1)];
            lines.lock().unwrap().push(format!(
                "S {seed} {x} {z} {} {} {:.0} {:.0} {:.0} {} {} {} {} {} {} {}",
                climate.wet, climate.t_at(gen.surface_height(x, z)), l.off * 8.0, l.reach, l.up * 8.0,
                bend_at(gen.maps().seed(), x, z).patch, r[0], r[1], r[2], r[3], x.rem_euclid(24), z.rem_euclid(24)
            ));
        });
    }
    println!("L {seed} {}", land.into_inner());
    println!("{}", lines.into_inner().unwrap().join("\n"));
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let worlds: u64 = a[1].parse().unwrap();
    if a[0] == "shares" {
        for w in 0..=worlds {
            shares(if w == 0 { DEFAULT_SEED } else { w * 1000 });
        }
        return;
    }
    if a[0] == "count" {
        for w in 1..=worlds {
            count(w * 1000);
        }
        return;
    }
    let (squares, dir, each) = (a[2].parse::<usize>().unwrap(), Path::new(&a[3]).to_path_buf(), a[4].parse::<usize>().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let mut index = std::fs::File::create(dir.join("index.txt")).unwrap();
    for w in 0..worlds {
        let seed = if w == 0 { DEFAULT_SEED } else { w * 1000 };
        let gen = gen(seed);
        let found = Mutex::new(Vec::new());
        all(squares, |k| {
            let mut next = hash(seed, k as u64);
            let at = [0; 2].map(|_: i32| (next() % 293) as i32 * 1024 - 146 * 1024 + 333);
            let f = look(&gen, at);
            if f[0] > 0 {
                found.lock().unwrap().push((f, at));
            }
        });
        let mut found = found.into_inner().unwrap();
        found.sort();
        let sum = |i: usize| found.iter().map(|(f, _)| f[i]).sum::<u32>();
        let [land, wet, level, by_water, swamp] = [0, 1, 2, 3, 4].map(sum);
        let share = |v: u32, of: u32| 100.0 * f64::from(v) / f64::from(of.max(1));
        let mut say = |line: String| {
            println!("{line}");
            writeln!(index, "{line}").unwrap();
        };
        say(format!(
            "FLAT world {seed}: land {land} in {} squares, wet {:.1}% of it, level {:.1}% of the wet, by water {:.1}% of that; swamp now {:.2}% of the land",
            found.len(), share(wet, land), share(level, wet), share(by_water, level), share(swamp, land)
        ));
        found.sort_by_key(|(f, at)| (std::cmp::Reverse(f[2]), *at));
        say(format!("  the most level: {:?}", found.iter().take(8).map(|(f, at)| (*at, f[2], f[3])).collect::<Vec<_>>()));
        for (i, (f, at)) in found.iter().take(each).enumerate() {
            let file = format!("flat_{seed}_{i}.bin");
            dump(&gen, at.map(|v| v - 512), 2048, 4, &dir.join(&file));
            say(format!("{file} from {} {} level {} by water {}", at[0] - 512, at[1] - 512, f[2], f[3]));
        }
        // And one that is middling: a tenth of it level.
        if let Some((f, at)) = found.iter().filter(|(f, _)| f[2] > 60 && f[2] < 160).nth(1) {
            let file = format!("some_{seed}.bin");
            dump(&gen, at.map(|v| v - 512), 2048, 4, &dir.join(&file));
            say(format!("{file} from {} {} level {} by water {}", at[0] - 512, at[1] - 512, f[2], f[3]));
        }
    }
    let _ = SEA_LEVEL;
}
