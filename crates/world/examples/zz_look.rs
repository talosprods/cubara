//! Scratch: finds eyes by what a picture from them would show, trees and all, and takes them.
//! `zz_look <out dir> [find] <name>[:<how many>]... [<name>=x,y,z/lx,ly,lz[/time]]...`
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use cubara_voxel::{BiomeRegistry, BlockRegistry, StructureRegistry};
use cubara_world::biome::{BiomeId, Surfaces};
use cubara_world::places::{self, Eye};
use cubara_world::wood::Wood;
use cubara_world::{TerrainBlocks, WorldGen};

struct World {
    gen: WorldGen,
    blocks: TerrainBlocks,
    from: [i32; 2],
    side: i32,
    cells: std::cell::RefCell<Vec<Option<Cell>>>,
}

/// A column as an eye sees it, worked out once.
#[derive(Clone, Copy)]
struct Cell {
    ground: i32,
    water: bool,
    land: u8,
    /// Of the 64 blocks over the ground: those of a tree, and which of them are leaves.
    tree: u64,
    leaves: u64,
    kind: u8,
}

impl World {
    fn cell(&self, [x, z]: [i32; 2]) -> Cell {
        let k = (z - self.from[1]) as usize * self.side as usize + (x - self.from[0]) as usize;
        if let Some(cell) = self.cells.borrow()[k] {
            return cell;
        }
        let c = self.gen.column(x, z);
        let water = c.water_top.is_some_and(|y| y > c.surface.min(c.top));
        let ground = c.top.max(c.water_top.unwrap_or(i32::MIN));
        let mut cell = Cell {
            ground,
            water,
            land: self.gen.biome_at(x, z).map_or(254, |l| l.0),
            tree: 0,
            leaves: 0,
            kind: 0,
        };
        for up in 0..64 {
            let block = self.gen.block_at(x, ground + 1 + up, z, self.blocks);
            if let Some((kind, leaf)) = block.and_then(|b| self.gen.wood()?.is_of(b)) {
                cell.tree |= 1 << up;
                cell.leaves |= u64::from(leaf) << up;
                cell.kind = kind as u8;
            }
        }
        self.cells.borrow_mut()[k] = Some(cell);
        cell
    }
}

#[derive(Debug, Default, Clone)]
struct Shot {
    sky: f64,
    water: f64,
    leaves: f64,
    trunk: f64,
    /// By land, dry ground.
    ground: BTreeMap<u8, f64>,
    /// What is a tree nearer than 7 blocks.
    near: f64,
    /// Leaves and trunks in the left, the middle and the right third.
    thirds: [f64; 3],
    /// How far off the ground or a tree is in the middle, in the mean.
    depth: f64,
    kinds: BTreeMap<usize, f64>,
}

impl Shot {
    fn land(&self, land: BiomeId) -> f64 {
        self.ground.get(&land.0).copied().unwrap_or(0.0)
    }
    fn lands(&self) -> f64 {
        self.ground.values().sum()
    }
}

/// What the picture from `eye` shows, by `n` rays across.
fn shot(w: &World, eye: &Eye, n: i32, reach: f64) -> Shot {
    let m = n * 9 / 16;
    let [dx, dy, dz] = eye.look.map(f64::from);
    let len = (dx * dx + dy * dy + dz * dz).sqrt();
    let f = [dx / len, dy / len, dz / len];
    let flat = (f[0] * f[0] + f[2] * f[2]).sqrt();
    let r = [-f[2] / flat, 0.0, f[0] / flat];
    let u = [
        r[1] * f[2] - r[2] * f[1],
        r[2] * f[0] - r[0] * f[2],
        r[0] * f[1] - r[1] * f[0],
    ];
    let mut out = Shot::default();
    let one = 1.0 / f64::from(n * m);
    let mut depths = (0.0, 0.0);
    for i in 0..n {
        for j in 0..m {
            let a = (f64::from(i) + 0.5) / f64::from(n) * 2.0 - 1.0;
            let b = 1.0 - (f64::from(j) + 0.5) / f64::from(m) * 2.0;
            let (a, b) = (a * 1.026, b * 0.577);
            let way: [f64; 3] = std::array::from_fn(|k| f[k] + a * r[k] - b * u[k]);
            let mut d = 0.6;
            let reach = reach / way[0].hypot(way[2]);
            let third = (i * 3 / n) as usize;
            loop {
                if d > reach {
                    // Far: what lies there is land or sky.
                    if way[1] >= 0.0 {
                        out.sky += one
                    } else {
                        *out.ground.entry(255).or_default() += one
                    }
                    break;
                }
                let at = [0, 1, 2].map(|k| (eye.at[k] + d * way[k]).floor() as i32);
                let c = w.cell([at[0], at[2]]);
                if at[1] <= c.ground {
                    if c.water {
                        out.water += one;
                    } else {
                        *out.ground.entry(c.land).or_default() += one;
                    }
                    if third == 1 {
                        depths.0 += d;
                        depths.1 += 1.0;
                    }
                    break;
                }
                let up = at[1] - c.ground - 1;
                if up < 64 && c.tree >> up & 1 == 1 {
                    if c.leaves >> up & 1 == 1 {
                        out.leaves += one
                    } else {
                        out.trunk += one
                    }
                    *out.kinds.entry(c.kind.into()).or_default() += one;
                    out.thirds[third] += one * 3.0;
                    if d < 7.0 {
                        out.near += one
                    }
                    if third == 1 {
                        depths.0 += d;
                        depths.1 += 1.0;
                    }
                    break;
                }
                if way[1] > 0.02 && up > 90 {
                    out.sky += one;
                    break;
                }
                d += (d * 0.012).clamp(0.45, 4.0);
            }
        }
    }
    out.depth = depths.0 / f64::max(depths.1, 1.0);
    out
}

fn enough(share: f64, wanted: f64) -> f64 {
    (share / wanted).clamp(0.0, 1.0)
}
/// 1 between `a` and `b`, less outside.
fn between(v: f64, a: f64, b: f64) -> f64 {
    enough(v, a)
        * if v > b {
            (1.0 - (v - b) / b).max(0.0)
        } else {
            1.0
        }
}

const WAYS: i32 = 16;
fn way(k: i32) -> [f64; 2] {
    let a = f64::from(k) * std::f64::consts::TAU / f64::from(WAYS);
    [a.cos(), a.sin()]
}

fn eye_at(gen: &WorldGen, [x, z]: [i32; 2], above: f64, k: i32, pitch: f64) -> Eye {
    let c = gen.column(x, z);
    let ground = c.top.max(c.water_top.unwrap_or(i32::MIN));
    let [a, b] = way(k);
    Eye {
        at: [
            f64::from(x) + 0.5,
            f64::from(ground) + 1.0 + above,
            f64::from(z) + 0.5,
        ],
        look: [a as f32, pitch as f32, b as f32],
    }
}

/// The best `n` of `eyes`, no two alike: first by few rays, then the best hundred by many.
fn best(
    w: &World,
    eyes: Vec<Eye>,
    n: usize,
    reach: f64,
    apart: f64,
    score: impl Fn(&Shot) -> f64,
) -> Vec<(f64, Eye, Shot)> {
    let all = eyes.len();
    let mut first: Vec<(f64, Eye)> = eyes
        .into_iter()
        .map(|e| (score(&shot(w, &e, 16, reach)), e))
        .collect();
    first.sort_by(|a, b| b.0.total_cmp(&a.0));
    first.truncate(160);
    let mut then: Vec<(f64, Eye, Shot)> = first
        .into_iter()
        .map(|(_, e)| {
            let s = shot(w, &e, 48, reach);
            (score(&s), e, s)
        })
        .collect();
    then.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<(f64, Eye, Shot)> = Vec::new();
    for t in then {
        let alike = |o: &(f64, Eye, Shot)| {
            let d = [0, 2].map(|k| o.1.at[k] - t.1.at[k]);
            let turned = o.1.look[0] * t.1.look[0] + o.1.look[2] * t.1.look[2];
            (d[0] * d[0] + d[1] * d[1]).sqrt() < apart && turned > 0.5
        };
        if out.len() < n && !out.iter().any(alike) {
            out.push(t)
        }
    }
    println!("  of {all} eyes");
    out
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let out = args.next().expect("a folder");
    let only_find = args.peek().is_some_and(|a| a == "find");
    if only_find {
        args.next();
    }
    let wanted: Vec<String> = args.collect();
    std::fs::create_dir_all(&out).unwrap();
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
    let biomes =
        BiomeRegistry::load(&assets.join("biomes"), &registry, &structures).expect("biomes");
    let structures = structures.in_a_wood();
    let wood = Wood::of_the_lands(&registry, &biomes, &structures).expect("trees");
    let surfaces = Surfaces::load(&assets, &registry).expect("surfaces");
    let bare = WorldGen::new(cubara_world::DEFAULT_SEED).with_biomes(Arc::new(surfaces));
    let gen = bare.clone().with_wood(wood);
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let named = |n: &str| gen.surfaces().unwrap().named(n).unwrap();
    let (swamp, desert) = (named("cubara:swamp"), named("cubara:desert"));
    let since = std::time::Instant::now();
    let mut eyes: Vec<(String, Eye, String)> = Vec::new();
    for want in &wanted {
        if let Some((name, at)) = want.split_once('=') {
            let mut parts = at.split('/');
            let mut three = || -> [f64; 3] {
                let v: Vec<f64> = parts
                    .next()
                    .expect("x,y,z")
                    .split(',')
                    .map(|v| v.parse().unwrap())
                    .collect();
                [v[0], v[1], v[2]]
            };
            let (at, look) = (three(), three().map(|v| v as f32));
            let time = parts.next().unwrap_or("11:00").to_string();
            eyes.push((name.into(), Eye { at, look }, time));
            continue;
        }
        let (name, many) = want
            .split_once(':')
            .map_or((want.as_str(), 1), |(n, k)| (n, k.parse().unwrap()));
        let found = match name {
            "swamp" => {
                let (at, far) = places::heart_of_a_swamp(&bare, 120).expect("a swamp");
                println!("the heart of a swamp at {at:?}, {far} to every side");
                let w = over(&gen, blocks, at, 330);
                let mut eyes = Vec::new();
                for i in -11..=11 {
                    for j in -11..=11 {
                        let p = [at[0] + i * 9, at[1] + j * 9];
                        if w.gen.column(p[0], p[1]).water_top.is_some() {
                            continue;
                        }
                        for k in 0..WAYS {
                            eyes.push(eye_at(&w.gen, p, 1.62, k, -0.07))
                        }
                    }
                }
                best(&w, eyes, many, 200.0, 40.0, |s| {
                    let sides = s.thirds[0].min(s.thirds[2]);
                    enough(s.water, 0.14)
                        * between(s.leaves, 0.2, 0.42)
                        * enough(s.sky, 0.1)
                        * enough(s.trunk, 0.012)
                        * (1.0 - enough(s.near - 0.005, 0.03))
                        * (0.4 + 0.6 * enough(sides, 0.2))
                        * enough(s.depth, 35.0)
                })
            }
            "swamp_hill" => {
                let (at, _) = places::heart_of_a_swamp(&bare, 120).expect("a swamp");
                let w = over(&gen, blocks, at, 800);
                let heart = w.gen.surface_height(at[0], at[1]);
                // The highest ground round it, or else a good way up.
                let mut stands = Vec::new();
                for k in 0..48 {
                    let a = f64::from(k) * std::f64::consts::TAU / 48.0;
                    for off in [180, 220, 260, 300, 340] {
                        let p = [
                            at[0] + (a.cos() * f64::from(off)) as i32,
                            at[1] + (a.sin() * f64::from(off)) as i32,
                        ];
                        stands.push(p);
                    }
                }
                stands.sort_by_key(|p| -w.gen.surface_height(p[0], p[1]));
                println!(
                    "highest beside it {} over it",
                    w.gen.surface_height(stands[0][0], stands[0][1]) - heart
                );
                let mut eyes = Vec::new();
                for p in stands {
                    let up = w.gen.surface_height(p[0], p[1]) - heart;
                    let above = f64::from((38 - up).max(24));
                    for k in 0..WAYS {
                        let [a, b] = way(k);
                        let to = [f64::from(at[0] - p[0]), f64::from(at[1] - p[1])];
                        let len = (to[0] * to[0] + to[1] * to[1]).sqrt();
                        if (a * to[0] + b * to[1]) / len > 0.85 {
                            eyes.push(eye_at(&w.gen, p, above, k, -0.2))
                        }
                    }
                }
                best(&w, eyes, many, 450.0, 60.0, |s| {
                    enough(s.water, 0.06)
                        * enough(s.land(swamp), 0.25)
                        * between(s.leaves, 0.12, 0.4)
                        * enough(s.sky, 0.12)
                        * (1.0 - enough(s.near, 0.03))
                })
            }
            "oasis" | "oasis_air" => {
                let ponds = ponds(&bare, desert, 24);
                println!("{} ponds", ponds.len());
                // By heights alone first: how high sand stands over the pond, 90 to 230 blocks off.
                let mut by_height: Vec<(i32, [i32; 2])> = ponds
                    .iter()
                    .map(|&at| {
                        let water = bare.column(at[0], at[1]).water_top.unwrap_or(0);
                        let mut most = 0;
                        for k in 0..WAYS {
                            for off in (90..=230).step_by(20) {
                                let [a, b] = way(k);
                                let p = [
                                    at[0] + (a * f64::from(off)) as i32,
                                    at[1] + (b * f64::from(off)) as i32,
                                ];
                                most = most.max(bare.surface_height(p[0], p[1]) - water);
                            }
                        }
                        (most, at)
                    })
                    .collect();
                by_height.sort_by_key(|(up, _)| -*up);
                println!(
                    "sand over the ponds: {:?}",
                    by_height.iter().take(12).collect::<Vec<_>>()
                );
                let mut found = Vec::new();
                for (_, at) in by_height.into_iter().take(7) {
                    let w = over(&gen, blocks, at, 660);
                    let mut eyes = Vec::new();
                    for k in 0..48 {
                        let a = f64::from(k) * std::f64::consts::TAU / 48.0;
                        for off in (90..=230).step_by(10) {
                            let p = [
                                at[0] + (a.cos() * f64::from(off)) as i32,
                                at[1] + (a.sin() * f64::from(off)) as i32,
                            ];
                            let c = w.gen.column(p[0], p[1]);
                            if c.water_top.is_some()
                                || (name == "oasis" && w.gen.biome_at(p[0], p[1]) != Some(desert))
                            {
                                continue;
                            }
                            let above = if name == "oasis" { 1.62 } else { 70.0 };
                            let ground = f64::from(c.top) + 1.0 + above;
                            let water =
                                f64::from(w.gen.column(at[0], at[1]).water_top.unwrap_or(0));
                            let to = [f64::from(at[0] - p[0]), f64::from(at[1] - p[1])];
                            let len = (to[0] * to[0] + to[1] * to[1]).sqrt();
                            let pitch = (water - ground) / len;
                            eyes.push(Eye {
                                at: [f64::from(p[0]) + 0.5, ground, f64::from(p[1]) + 0.5],
                                look: [
                                    (to[0] / len) as f32,
                                    (pitch * 0.8) as f32,
                                    (to[1] / len) as f32,
                                ],
                            });
                        }
                    }
                    found.extend(best(&w, eyes, 1, 420.0, 60.0, |s| {
                        let green = s.lands() - s.land(desert) - s.land(BiomeId(255));
                        enough(s.water, 0.05)
                            * enough(green, 0.12)
                            * enough(s.land(desert), 0.2)
                            * enough(s.leaves, 0.05)
                            * (1.0 - enough(s.near, 0.03))
                            * enough(s.sky, 0.15)
                    }));
                }
                found.sort_by(|a, b| b.0.total_cmp(&a.0));
                found.truncate(many);
                found
            }
            "rivers" => {
                // Where to measure and to look: a river through each land, ponds and the swamp.
                for (land, at) in places::rivers_by_land(&bare) {
                    println!(
                        "river {} {at:?}",
                        gen.surfaces().unwrap().names()[land as usize]
                    );
                }
                println!("ponds {:?}", ponds(&bare, desert, 8));
                println!("swamp {:?}", places::heart_of_a_swamp(&bare, 120));
                let eye = places::desert_river(&bare).expect("a desert's river");
                println!("desert_river {eye:?}");
                Vec::new()
            }
            _ if name.starts_with("river") => {
                // `river`, `river_low`, `river_air` of the desert, `river_low-savanna` of another land.
                let (view, land) = name
                    .split_once('-')
                    .map_or((name, "desert"), |(v, l)| (v, l));
                let dry = named(&format!("cubara:{land}"));
                let at = if land == "desert" {
                    let eye = places::desert_river(&bare).expect("a desert's river");
                    [0, 2].map(|k| {
                        (eye.at[k]
                            + 100.0 * f64::from(eye.look[k])
                                / f64::from(eye.look[0].hypot(eye.look[2])))
                            as i32
                    })
                } else if land == "steppe" {
                    // (The first one lies where the bank is a desert's: a steppe is cold.)
                    river_in(&bare, dry, 500..1100).expect("a river in the cold steppe")
                } else {
                    places::rivers_by_land(&bare)[&dry.0]
                };
                println!("{name}: round {at:?}");
                let w = over(&gen, blocks, at, 760);
                let above: &[f64] = match view {
                    "river" => &[18.0, 26.0],
                    "river_low" => &[1.62],
                    _ => &[70.0],
                };
                let pitch = match view {
                    "river" => -0.16,
                    "river_low" => -0.04,
                    _ => -0.35,
                };
                let mut eyes = Vec::new();
                for i in -12..=12 {
                    for j in -12..=12 {
                        let p = [at[0] + i * 16, at[1] + j * 16];
                        if w.gen.column(p[0], p[1]).water_top.is_some() {
                            continue;
                        }
                        for k in 0..WAYS {
                            for &up in above {
                                eyes.push(eye_at(&w.gen, p, up, k, pitch))
                            }
                        }
                    }
                }
                let far = BiomeId(255);
                best(&w, eyes, many, 480.0, 60.0, |s| {
                    let green = s.lands() - s.land(dry) - s.land(far);
                    enough(s.water, 0.09)
                        * enough(green, 0.18)
                        * enough(s.land(dry), 0.2)
                        * between(s.leaves, 0.05, 0.3)
                        * (1.0 - enough(s.near, 0.02))
                        * enough(s.sky, 0.12)
                })
            }
            _ => panic!("no view called {name}"),
        };
        for (n, (score, eye, s)) in found.into_iter().enumerate() {
            let name = if n == 0 {
                name.to_string()
            } else {
                format!("{name}-{}", n + 1)
            };
            println!("{name}: {score:.3} {eye:?}\n    sky {:.2} water {:.2} leaves {:.2} trunk {:.3} near {:.3} thirds {:.2?} depth {:.0} ground {:.2?} kinds {:.2?}",
                s.sky, s.water, s.leaves, s.trunk, s.near, s.thirds, s.depth, s.ground, s.kinds);
            eyes.push((name, eye, "11:00".into()));
        }
        println!("{want}: {:?}", since.elapsed());
    }
    if only_find {
        return;
    }
    for two in eyes.chunks(2) {
        let running: Vec<_> = two
            .iter()
            .map(|(name, eye, time)| {
                let three = |v: [f64; 3]| v.map(|v| format!("{v:.2}")).join(",");
                Command::new("cargo")
                    .args([
                        "run",
                        "--release",
                        "-q",
                        "-p",
                        "cubara",
                        "--",
                        "--biomes",
                        "on",
                        "--time",
                        time,
                    ])
                    .args([
                        "--size",
                        "1440x810",
                        "--radius",
                        "64",
                        "--eye",
                        &three(eye.at),
                    ])
                    .args(["--look", &three(eye.look.map(f64::from))])
                    .args(["--screenshot", &format!("{out}/{name}.png")])
                    .spawn()
                    .expect("cargo")
            })
            .collect();
        for mut shot in running {
            println!("{:?} after {:?}", shot.wait(), since.elapsed());
        }
    }
}

fn over(gen: &WorldGen, blocks: TerrainBlocks, at: [i32; 2], far: i32) -> World {
    let gen = gen.tiled(at.map(|v| v - far), at.map(|v| v + far));
    let side = 2 * far + 1;
    World {
        gen: gen.remembering(),
        blocks,
        from: at.map(|v| v - far),
        side,
        cells: vec![None; (side * side) as usize].into(),
    }
}

/// Ponds with water in the desert, nearest the origin first.
fn ponds(gen: &WorldGen, desert: BiomeId, many: usize) -> Vec<[i32; 2]> {
    use cubara_world::hydro::{Hydro, Near};
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut found = Vec::new();
    'all: for ring in 0..90i32 {
        for i in -ring..=ring {
            for j in -ring..=ring {
                if i.abs().max(j.abs()) != ring {
                    continue;
                }
                let [x, z] = [i * 2048, j * 2048];
                let c = gen
                    .maps()
                    .climate_square(x + 1024, z + 1024)
                    .at(x + 1024, z + 1024);
                if c.t_sl <= 1900 || c.wet >= 110 {
                    continue;
                }
                let corner = [f64::from(x), f64::from(z)];
                hydro.lakes_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
                for l in near.lakes().iter().filter(|l| !l.dry) {
                    let at = [l.x as i32, l.z as i32];
                    let sand = (0..8).all(|k| {
                        let [a, b] = way(2 * k);
                        gen.biome_at(at[0] + (a * 400.0) as i32, at[1] + (b * 400.0) as i32)
                            == Some(desert)
                    });
                    if sand && gen.column(at[0], at[1]).water_top.is_some() {
                        found.push(at)
                    }
                    if found.len() >= many {
                        break 'all;
                    }
                }
            }
        }
    }
    found
}

/// A river with water, 8 blocks wide or more, whose land it is for 300 blocks to all sides, under air this warm.
fn river_in(gen: &WorldGen, land: BiomeId, warm: std::ops::Range<i32>) -> Option<[i32; 2]> {
    use cubara_world::hydro::{Hydro, Near};
    use cubara_world::map::node::wet_state;
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    for ring in 0..90i32 {
        for i in -ring..=ring {
            for j in -ring..=ring {
                if i.abs().max(j.abs()) != ring {
                    continue;
                }
                let [x, z] = [i * 2048, j * 2048];
                let c = gen
                    .maps()
                    .climate_square(x + 1024, z + 1024)
                    .at(x + 1024, z + 1024);
                if !warm.contains(&c.t_sl) || !(80..200).contains(&c.wet) {
                    continue;
                }
                let corner = [f64::from(x), f64::from(z)];
                hydro.near_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
                let points = near.pieces().flat_map(|(_, points)| points);
                let wet = points.filter(|p| p.state == wet_state::WET && p.half_width >= 4.0);
                for p in wet.step_by(8) {
                    let at = [p.x as i32, p.z as i32];
                    let all_round = (0..8).all(|k| {
                        let [a, b] = way(2 * k);
                        gen.biome_at(at[0] + (a * 300.0) as i32, at[1] + (b * 300.0) as i32) == Some(land)
                    });
                    if all_round {
                        println!("river at {at:?}: {} warm, {} wet", c.t_sl, c.wet);
                        return Some(at);
                    }
                }
            }
        }
    }
    None
}
