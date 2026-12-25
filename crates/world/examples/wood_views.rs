//! TEMPORARY, not for main: finds places to look at the wood from.
use cubara_voxel::{BiomeRegistry, BlockRegistry, StructureRegistry};
use cubara_world::wood::Wood;
use cubara_world::{TerrainBlocks, World};
use std::collections::HashMap;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).unwrap();
    let plain = StructureRegistry::load(&root.join("assets/structures")).unwrap();
    let biomes = BiomeRegistry::load(&root.join("assets/biomes"), &registry, &plain).unwrap();
    let structures = plain.in_a_wood();
    let wood = Wood::giant_forest(&biomes, &structures).unwrap();
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let world = World::new().in_a_wood(wood);
    let gen = world.generator();
    println!("wood eye {:?}", cubara_world::eyes::wood_eye(gen));
    let land = cubara_world::eyes::resolve(gen);
    println!("{land:?}");

    // Heights on a lattice of 64, and whether a wood stands there.
    const HALF: i32 = 4096;
    const STEP: i32 = 64;
    let side = (2 * HALF / STEP + 1) as usize;
    let at = |i: usize| i as i32 * STEP - HALF;
    let grid: Vec<(i32, bool, bool)> = (0..side * side)
        .map(|k| {
            let (x, z) = (at(k / side), at(k % side));
            let c = gen.column(x, z);
            (c.top, gen.is_wooded(x, z), c.water_top.is_some())
        })
        .collect();
    // A picture of the land in letters: height in 16ths, water, bare.
    println!("the land, a letter 128 blocks, north up; a letter is 32 blocks of height from 0");
    for j in (0..side).step_by(2) {
        let line: String = (0..side)
            .step_by(2)
            .map(|i| {
                let (top, wooded, wet) = grid[i * side + j];
                let c = (b'a' + (top.max(0) / 32).min(25) as u8) as char;
                if wet {
                    '~'
                } else if wooded {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect();
        println!("z {:>6} {line}", at(j));
    }

    let mut memo: HashMap<(i32, i32), Vec<(i32, i32, i32, i32)>> = HashMap::new();
    let mut trees = |x: i32, z: i32| -> Vec<(i32, i32, i32, i32)> {
        let key = (x.div_euclid(16), z.div_euclid(16));
        memo.entry(key)
            .or_insert_with(|| {
                let mut out = Vec::new();
                gen.trees_of_column(
                    [key.0, key.1],
                    blocks,
                    |_, _| true,
                    |t| out.push((t.x, t.z, t.base, t.height)),
                );
                out
            })
            .clone()
    };
    let mut around = |x: i32, z: i32, r: i32| -> Vec<(i32, i32, i32, i32)> {
        let mut out = Vec::new();
        for cx in (x - r).div_euclid(16)..=(x + r).div_euclid(16) {
            for cz in (z - r).div_euclid(16)..=(z + r).div_euclid(16) {
                out.extend(trees(cx * 16, cz * 16));
            }
        }
        out.retain(|t| (t.0 - x).abs() <= r && (t.1 - z).abs() <= r);
        out
    };
    let relief = |x: i32, z: i32, r: i32| {
        let own = gen.surface_height(x, z);
        let mut worst = 0;
        for a in (-r..=r).step_by(4) {
            for b in (-r..=r).step_by(4) {
                worst = worst.max((gen.surface_height(x + a, z + b) - own).abs());
            }
        }
        worst
    };
    // Inside: many trees round, none close, level ground.
    let mut inside = Vec::new();
    let mut clearings = Vec::new();
    for i in -60..60 {
        for j in -60..60 {
            let (x, z) = (i * 16 + 4, j * 16 + 4);
            let c = gen.column(x, z);
            if c.water_top.is_some() || c.top != c.surface {
                continue;
            }
            let near = around(x, z, 40);
            let dist =
                |t: &(i32, i32, i32, i32)| (((t.0 - x).pow(2) + (t.1 - z).pow(2)) as f64).sqrt();
            let closest = near.iter().map(dist).fold(1e9, f64::min);
            if closest > 3.0 && closest < 8.0 && near.len() > 60 {
                let r = relief(x, z, 24);
                if r <= 5 {
                    inside.push((near.len() as i32 - 6 * r, x, z, near.len(), r, closest));
                }
            }
            if closest > 13.0 && near.len() > 25 {
                let r = relief(x, z, 24);
                if r <= 6 {
                    clearings.push((near.len() as i32 - 4 * r, x, z, near.len(), r, closest));
                }
            }
        }
    }
    inside.sort_by(|a, b| a.partial_cmp(b).unwrap());
    clearings.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("inside (score, x, z, trees within 40, relief, closest):");
    inside
        .iter()
        .rev()
        .take(8)
        .for_each(|c| println!("  {c:?}"));
    println!("clearings:");
    clearings
        .iter()
        .rev()
        .take(8)
        .for_each(|c| println!("  {c:?}"));

    // From a hill: what a player standing there sees of the wood.
    let mut hills = Vec::new();
    for k in 0..side * side {
        let (i, j) = (k / side, k % side);
        let (top, _, wet) = grid[k];
        if wet {
            continue;
        }
        for h in 0..16 {
            let a = f64::from(h) * std::f64::consts::PI / 8.0;
            let (dx, dz) = (a.cos(), a.sin());
            let eye = f64::from(top) + 2.62;
            let (mut slope, mut seen) = (f64::MIN, 0.0);
            let mut ok = true;
            for s in 1..=24 {
                let d = f64::from(s) * 64.0;
                let (gi, gj) = (
                    (i as f64 + dx * f64::from(s)).round(),
                    (j as f64 + dz * f64::from(s)).round(),
                );
                if gi < 0.0 || gj < 0.0 || gi >= side as f64 || gj >= side as f64 {
                    ok = false;
                    break;
                }
                let (t, wooded, w) = grid[gi as usize * side + gj as usize];
                let y = f64::from(t) + if wooded { 7.0 } else { 0.0 };
                let to = (y - eye) / d;
                if to > slope {
                    slope = to;
                    if d >= 256.0 && wooded && !w {
                        seen += 1.0;
                    }
                }
            }
            if ok && seen >= 6.0 {
                hills.push(((seen * 10.0) as i32, at(i), at(j), h, top));
            }
        }
    }
    hills.sort();
    println!("hills (seen, x, z, heading of 16, top), checked for trees in front:");
    let mut shown = 0;
    for &(seen, x, z, h, _) in hills.iter().rev().take(4000) {
        let a = f64::from(h) * std::f64::consts::PI / 8.0;
        // The best column within 24 blocks: no crown over the line of sight nearby.
        let mut best: Option<(i32, i32, i32, i32)> = None;
        for u in (-24..=24).step_by(4) {
            for v in (-24..=24).step_by(4) {
                let (x, z) = (x + u, z + v);
                let c = gen.column(x, z);
                if c.water_top.is_some() || c.top != c.surface {
                    continue;
                }
                let eye = f64::from(c.top) + 2.62;
                let mut free = 0;
                for side in [-0.45, -0.3, -0.15, 0.0, 0.15, 0.3, 0.45] {
                    let (dx, dz) = ((a + side as f64).cos(), (a + side as f64).sin());
                    let mut open = true;
                    for s in 1..40 {
                        let d = f64::from(s) * 3.0;
                        let (px, pz) = (f64::from(x) + dx * d, f64::from(z) + dz * d);
                        let (px, pz) = (px.round() as i32, pz.round() as i32);
                        let mut y = gen.surface_height(px, pz) + 1;
                        for t in around(px, pz, 3) {
                            y = y.max(t.2 + t.3 + 1);
                        }
                        if f64::from(y) > eye - 0.05 * d {
                            open = false;
                            break;
                        }
                    }
                    free += i32::from(open);
                }
                if best.is_none_or(|(f, ..)| free > f) {
                    best = Some((free, x, z, c.top));
                }
            }
        }
        if let Some((free, x, z, top)) = best.filter(|b| b.0 >= 5) {
            println!("  seen {seen} free {free}/7: --stand {x},{z} --look {:.2},-0.08,{:.2} (ground {top})", a.cos(), a.sin());
            shown += 1;
            if shown == 10 {
                break;
            }
        }
    }
}
