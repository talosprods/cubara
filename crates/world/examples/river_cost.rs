//! Scratch: what a mesh job and a far patch cost on dry land, beside a river and
//! over a wide one, so that a branch and its base can be set side by side. Not
//! committed. `cargo run --release -p cubara-world --example river_cost -- [reps]`
use std::path::Path;
use std::time::Instant;

use cubara_voxel::{BlockRegistry, ChunkCoord, OreRegistry, StructureRegistry};
use cubara_world::far::{self, PatchKey};
use cubara_world::mesh::build_node;
use cubara_world::node::{desired_nodes_3d, schedule_for_radius, NodeKey};
use cubara_world::{TerrainBlocks, World, WorldGen, DEFAULT_SEED};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let reps: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(15);
    let ex: i32 = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(8);
    let ez: i32 = std::env::args().nth(3).and_then(|a| a.parse().ok()).unwrap_or(8);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("blocks");
    let structures = StructureRegistry::load(&root.join("assets/structures")).expect("structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);
    let layer_of = |_: &str| 0;
    let world = World::new();
    let snap = world.snapshot();
    let maps = world.maps().clone();
    maps.follow([ex as f64, ez as f64], [0.0, 0.0], 30_000.0);

    // Mesh jobs on dry land: 200 nodes of one level round the origin, built once
    // to warm the regions, then timed.
    let eye = ChunkCoord::from_block(ex, 40, ez);
    let all: Vec<NodeKey> = match std::env::var("DRY_NODES") {
        // Node keys, one per line `level x y z`: the nodes with no river in reach.
        Ok(path) => std::fs::read_to_string(path)
            .expect("the node list")
            .lines()
            .map(|l| {
                let v: Vec<i32> = l.split(' ').map(|t| t.parse().unwrap()).collect();
                NodeKey::new(v[0] as u32, [v[1], v[2], v[3]])
            })
            .chain(
                desired_nodes_3d(eye, 2, &schedule_for_radius(64))
                    .into_iter()
                    .filter(|n| n.level == 0),
            )
            .collect(),
        Err(_) => desired_nodes_3d(eye, 2, &schedule_for_radius(64)),
    };
    for level in [0u32, 3] {
        let of: Vec<NodeKey> = all.iter().copied().filter(|n| n.level == level).collect();
        let step = (of.len() / 200).max(1);
        let of: Vec<NodeKey> = of.into_iter().step_by(step).take(200).collect();
        for n in &of {
            snap.prepare_node(*n);
            let _ = build_node(&snap, &registry, &layer_of, *n, blocks);
        }
        let ms: Vec<f64> = of
            .iter()
            .map(|n| {
                let t = Instant::now();
                let b = build_node(&snap, &registry, &layer_of, *n, blocks);
                std::hint::black_box(&b);
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        println!(
            "NODE L{level}: {} nodes, median {:.3} ms, mean {:.3} ms",
            ms.len(),
            median(ms.clone()),
            ms.iter().sum::<f64>() / ms.len() as f64
        );
    }

    // Far patches of quads 4, 8 and 16 at three places.
    let gen = WorldGen::new(DEFAULT_SEED);
    let places = [
        ("dry", 0i64, 0i64),
        ("brook", 3143, -5037),
        ("wide", 3143, -5037),
    ];
    let _ = places;
    let at: Vec<(&str, i64, i64)> = std::env::args()
        .skip(4)
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|c| {
            (
                Box::leak(c[0].clone().into_boxed_str()) as &str,
                c[1].parse().unwrap(),
                c[2].parse().unwrap(),
            )
        })
        .collect();
    for (name, x, z) in at {
        for level in [2u32, 3, 4] {
            let key = PatchKey::containing(level, x, z);
            far::prepare(&gen, key);
            let _ = far::generate(&gen, key);
            let ms: Vec<f64> = (0..reps)
                .map(|_| {
                    let t = Instant::now();
                    std::hint::black_box(far::generate(&gen, key));
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            println!(
                "PATCH {name} q{}: median {:.2} ms (n {reps})",
                1 << level,
                median(ms)
            );
        }
    }
}
