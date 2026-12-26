//! Scratch: what wet ground costs with the trees on it, at fixed places of the game's own world: one line a part,
//! the lands' ground without trees and with them, for several commits on one machine.
//!   zz_cost <label> [chunks|patches|all]
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use cubara_voxel::{BiomeRegistry, BlockRegistry, ChunkCoord, StructureRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::far::{self, PatchKey};
use cubara_world::light::FactsCache;
use cubara_world::mesh::mesh_nodes_at_rest;
use cubara_world::node::NodeKey;
use cubara_world::wood::Wood;
use cubara_world::{TerrainBlocks, World};

/// (Those by the water begin with "r-", those far from any with "d-".)
const PLACES: &[(&str, [i32; 2])] = &[
    ("r-desert", [30870, 4488]),
    ("r-savanna", [-13570, 26599]),
    ("r-steppe", [1329, -5669]),
    ("r-grass", [4095, -3905]),
    ("r-giant", [2062, 14232]),
    ("r-rain", [-10139, 39605]),
    ("r-taiga", [-14374, -15362]),
    ("r-tundra", [-47113, -47532]),
    ("r-alpine", [-36883, 16472]),
    ("swamp", [-46656, 56544]),
    ("pond", [-67025, 105388]),
    ("d-giant", [5888, 28858]),
    ("d-rain", [-11007, 38586]),
    ("d-taiga", [-42681, 1210]),
    ("d-grass", [16710, 4282]),
    ("d-savanna", [41286, 24390]),
    ("d-desert", [36538, -18617]),
];

/// Those whose meshes and far patches are measured too: that takes a minute each.
const FEW: [&str; 6] = [
    "r-desert",
    "r-savanna",
    "swamp",
    "pond",
    "d-grass",
    "d-giant",
];

/// The middle one of so many, after one that does not count.
fn time(times: usize, mut f: impl FnMut()) -> f64 {
    f();
    let mut took: Vec<f64> = (0..times)
        .map(|_| {
            let from = Instant::now();
            f();
            from.elapsed().as_nanos() as f64 / 1e3
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[times / 2]
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (label, what) = (
        a[0].clone(),
        a.get(1).map_or("all", String::as_str).to_string(),
    );
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks_of = || BlockRegistry::load(&assets.join("blocks")).unwrap();
    let plain = blocks_of();
    let load = || StructureRegistry::load(&assets.join("structures")).unwrap();
    let biomes = BiomeRegistry::load(&assets.join("biomes"), &plain, &load()).unwrap();
    let woods = load().in_a_wood();
    let grounds = || Arc::new(Surfaces::load(&assets, &plain).unwrap());
    let of_lands = Wood::of_the_lands(&plain, &biomes, &woods).unwrap();
    let sides = [
        (
            World::new().with_biomes(grounds()),
            blocks_of(),
            TerrainBlocks::from_registry(&plain),
        ),
        (
            World::new().with_biomes(grounds()).with_wood(of_lands),
            blocks_of().with_the_leaves_of(&woods),
            TerrainBlocks::from_registry(&plain).with_oak(&woods, &plain),
        ),
    ];
    let layer_of = |_: &str| 0;
    for (name, [x, z]) in PLACES {
        let height = |x: i32, z: i32| sides[0].0.column(x, z).surface;
        let few = FEW.contains(name);
        if what != "patches" {
            // The chunks at the ground and one over it, as a worker makes them.
            let coords: Vec<ChunkCoord> = (0..64)
                .flat_map(|k| {
                    let [x, z] = [x + (k % 8 - 4) * 16, z + (k / 8 - 4) * 16];
                    let y = height(x + 8, z + 8);
                    [0, 16].map(|up| ChunkCoord::from_block(x, y + up, z))
                })
                .collect();
            let [bare, on] = [0, 1].map(|s| {
                let (world, _, blocks) = &sides[s];
                time(7, || {
                    coords.iter().for_each(|&c| {
                        black_box(world.chunk_at(c, *blocks));
                    })
                }) / 128.0
            });
            println!("COST {label} chunk {name} blocks {bare:.1} {on:.1}");
            for level in (0..=3u32).filter(|_| few && what != "chunks") {
                let wide = 16i32 << level;
                let n = [5, 4, 3, 2][level as usize];
                let nodes: Vec<NodeKey> = (0..n * n)
                    .flat_map(|k| {
                        let at = [x + (k % n - n / 2) * wide, z + (k / n - n / 2) * wide];
                        let y = height(at[0], at[1]).div_euclid(wide);
                        (0..2).map(move |up| {
                            NodeKey::new(
                                level,
                                [at[0].div_euclid(wide), y + up, at[1].div_euclid(wide)],
                            )
                        })
                    })
                    .collect();
                let [bare, on] = [0, 1].map(|s| {
                    let (world, registry, blocks) = &sides[s];
                    let count = nodes.len() as f64;
                    time(3, || {
                        let (snapshot, land) =
                            (world.snapshot(), FactsCache::new(*blocks, registry));
                        black_box(mesh_nodes_at_rest(
                            &snapshot,
                            registry,
                            &layer_of,
                            nodes.clone(),
                            *blocks,
                            Some(&land),
                        ));
                    }) / count
                });
                println!("COST {label} mesh {name} L{level} {bare:.1} {on:.1}");
            }
        }
        if what != "chunks" && few {
            for level in [1u32, 3, 4, 5, 6, 9] {
                let key = PatchKey::containing(level, (*x).into(), (*z).into());
                let [bare, on] = [0, 1].map(|s| {
                    let (world, _, blocks) = &sides[s];
                    let trees = far::WithTrees {
                        blocks: *blocks,
                        up_to_level: level,
                    };
                    let trees = Some(trees).filter(|_| s == 1);
                    time(3, || {
                        black_box(far::generate_with(world.worldgen(), key, trees));
                    }) / 1000.0
                });
                println!(
                    "COST {label} patch {name} q{} {bare:.1} {on:.1}",
                    1 << level
                );
            }
        }
    }
}
