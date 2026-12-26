//! Scratch: steps of the ground that lie along a straight line of columns.
//! `zz_wall <x> <z> <half>`: with the lands and without, alone and from a tile.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use cubara_voxel::BlockRegistry;
use cubara_world::biome::Surfaces;
use cubara_world::WorldGen;

fn main() {
    let v: Vec<i32> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let [x0, z0, half] = [v[0], v[1], v[2]];
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).unwrap();
    let surfaces = Arc::new(Surfaces::load(&assets, &blocks).unwrap());
    let off = WorldGen::new(cubara_world::DEFAULT_SEED);
    let on = off.clone().with_biomes(surfaces);
    for (name, gen) in [("off", &off), ("on", &on)] {
        let tile = gen
            .tiled(
                [x0 - half - 2, z0 - half - 2],
                [x0 + half + 2, z0 + half + 2],
            )
            .remembering();
        for (how, gen) in [("tile", &tile), ("alone", gen)] {
            let step = if how == "tile" { 1 } else { 7 };
            // Steps of 2 and more between a column and the next, by the line they lie on.
            let mut lines: BTreeMap<(char, i32), (u32, i32, i32, i32)> = BTreeMap::new();
            for a in (-half..half).step_by(step) {
                for b in -half..half {
                    for (axis, p, q) in [
                        ('z', [x0 + a, z0 + b], [x0 + a, z0 + b + 1]),
                        ('x', [x0 + b, z0 + a], [x0 + b + 1, z0 + a]),
                    ] {
                        if how == "alone" && !(axis == 'z' || axis == 'x') {
                            continue;
                        }
                        let [h, k] = [p, q].map(|[x, z]| gen.surface_height(x, z));
                        if (h - k).abs() >= 2 {
                            let (line, along) = if axis == 'z' {
                                (p[1], p[0])
                            } else {
                                (p[0], p[1])
                            };
                            let e = lines
                                .entry((axis, line))
                                .or_insert((0, i32::MAX, i32::MIN, 0));
                            e.0 += 1;
                            e.1 = e.1.min(along);
                            e.2 = e.2.max(along);
                            e.3 = e.3.max((h - k).abs());
                        }
                    }
                }
            }
            let mut most: Vec<_> = lines.into_iter().collect();
            most.sort_by_key(|(_, e)| std::cmp::Reverse(e.0));
            println!("biomes {name}, {how}: {:?}", &most[..most.len().min(6)]);
            if let Some(((axis, line), (_, from, to, _))) = most.first() {
                let mid = (from + to) / 2;
                let at = |k: i32| {
                    if *axis == 'z' {
                        [mid, line + k]
                    } else {
                        [line + k, mid]
                    }
                };
                for k in -6..=6 {
                    let [x, z] = at(k);
                    let c = gen.column(x, z);
                    println!(
                        "   {x} {z}: surface {} water {:?} bank {:?} land {:.2}",
                        c.surface,
                        c.water_top,
                        c.bank,
                        gen.land_height(x, z)
                    );
                }
            }
        }
    }
}
