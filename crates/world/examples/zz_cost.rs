//! Scratch: what the lands cost at fixed places of world 7, one line a part, for several commits on one machine.
//!   zz_cost <label> [chunks|patches|all]
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use cubara_voxel::{BlockRegistry, StructureRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::far::{self, PatchKey, PATCH_QUADS};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, WorldGen};

const PLACES: [(&str, [i32; 2]); 16] = [
    ("level", [29184, 20000]),
    ("border", [5548, 224]),
    ("beach", [-21768, -17076]),
    ("flank", [-847, 8928]),
    ("r-alpine", [-22509, 9680]),
    ("r-desert", [35443, 10327]),
    ("r-giant", [-8173, -3379]),
    ("r-grass", [-8048, -1805]),
    ("r-rain", [71680, -18848]),
    ("r-savanna", [38442, -25683]),
    ("r-steppe", [11206, 3410]),
    ("r-swamp", [-12290, -7670]),
    ("r-taiga", [-9610, 10257]),
    ("r-tundra", [-22513, -20655]),
    ("flat-wet", [0, 0]),
    ("none", [0, 0]),
];

fn time(f: impl Fn()) -> f64 {
    f();
    let mut took: Vec<f64> = (0..7)
        .map(|_| {
            let from = Instant::now();
            f();
            from.elapsed().as_nanos() as f64 / 1e3
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[3]
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (label, what) = (a[0].clone(), a.get(1).map_or("all", String::as_str).to_string());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).unwrap();
    let trees = StructureRegistry::load(&assets.join("structures")).unwrap();
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&trees, &registry);
    let surfaces = Surfaces::load(&assets, &registry).unwrap();
    let on = WorldGen::new(7).with_biomes(Arc::new(surfaces));
    let bare = on.without_grounds();
    let line = |kind: &str, name: &str, part: &str, per: f64, f: &dyn Fn(&WorldGen)| {
        let [without, with] = [&bare, &on].map(|gen| time(|| f(gen)) / per);
        println!("COST {label} {kind} {name} {part} {without:.1} {with:.1}");
    };
    if what != "patches" {
        for (name, [x, z]) in PLACES.iter().filter(|p| p.1 != [0, 0]) {
            let origins: Vec<[i32; 3]> = (0..64)
                .map(|k| [x + (k % 8 - 4) * 16, z + (k / 8 - 4) * 16].map(|v| v.div_euclid(16) * 16))
                .map(|[x, z]| [x, on.surface_height(x + 8, z + 8).div_euclid(16) * 16, z])
                .collect();
            let each = |f: &dyn Fn([i32; 3])| origins.iter().for_each(|&o| f(o));
            line("chunk", name, "grounds", 64.0, &|gen| {
                each(&|o| {
                    let tile = gen.tiled([o[0] - 1, o[2] - 1], [o[0] + 16, o[2] + 16]);
                    for i in 0..256 {
                        black_box(tile.surface_height(o[0] + i % 16, o[2] + i / 16));
                    }
                })
            });
            line("chunk", name, "wears", 64.0, &|gen| {
                each(&|o| {
                    black_box(gen.chunk_wears(o));
                })
            });
            line("chunk", name, "chunk", 64.0, &|gen| {
                each(&|o| {
                    black_box(gen.generate(o, 1, blocks));
                })
            });
            line("chunk", name, "trees", 64.0, &|gen| {
                each(&|o| {
                    let [cx, _, cz] = o.map(|v| v.div_euclid(16));
                    for k in 0..9 {
                        black_box(gen.tree_site(cx + k % 3 - 1, cz + k / 3 - 1, blocks));
                    }
                })
            });
            for level in 1..=3u32 {
                line("node", name, &format!("L{level}"), 4.0, &|gen| {
                    for k in 0..4 {
                        let side = 16 << level;
                        let (x, z) = (x + k % 2 * side, z + k / 2 * side);
                        let at = [x, on.surface_height(x, z), z].map(|v| v.div_euclid(side));
                        let node = NodeKey { level, pos: at };
                        // (As the game's own job does, `WorldSnapshot::ground_for`: a tile round the node that
                        // remembers. Without it every cell asks its column alone, five times too dear.)
                        let around = (cubara_world::morph::PAD + 3) * node.extent_chunks() + 16;
                        let [x0, _, z0] = node.world_origin();
                        let gen = gen
                            .tiled([x0 - around, z0 - around], [x0 + side + around, z0 + side + around])
                            .remembering();
                        black_box(gen.generate_aniso(
                            node.world_origin(),
                            node.extent_chunks(),
                            node.cell_height_blocks(),
                            blocks,
                        ));
                    }
                });
            }
        }
    }
    if what != "chunks" {
        for (name, [x, z]) in PLACES.iter().filter(|p| ["level", "flank", "r-desert", "r-swamp"].contains(&p.0)) {
            for level in [1u32, 3, 4, 5, 7, 8, 9, 12] {
                let quads = PATCH_QUADS as i32;
                let side = quads << level;
                let key = PatchKey::new(level, x.div_euclid(side), z.div_euclid(side));
                line("patch", name, &format!("q{}", 1 << level), 1000.0, &|gen| {
                    black_box(far::generate(gen, key));
                });
            }
        }
    }
}
