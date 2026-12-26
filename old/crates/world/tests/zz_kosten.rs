//! Throwaway: what the workers pay for the woods of the lands, beside the same lands
//! without trees and beside the world without biomes. `ZZ` picks what is timed: `near`,
//! `far`, `pieces`, `digest`.
use std::sync::Arc;
use std::time::Instant;

use cubara_voxel::{BiomeRegistry, BlockRegistry, StructureRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::far::{self, PatchKey};
use cubara_world::light::FactsCache;
use cubara_world::mesh::{build_node_shared, mesh_nodes_at_rest, JobCache};
use cubara_world::node::NodeKey;
use cubara_world::wood::Wood;
use cubara_world::{TerrainBlocks, World};

/// By piece: its own milliseconds, and how often.
fn pieces() -> Vec<(&'static str, f64, u64)> {
    Vec::new() // PIECES
}

const PLACES: [(&str, i32, i32); 6] = [
    ("rainforest", -11007, 38586),
    ("giants", 5888, 28858),
    ("taiga", -42681, 1210),
    ("grassland", 16710, 4282),
    ("savanna", 41286, 24390),
    ("wood_eye", 5808, 28842),
];

type Side = (World, BlockRegistry, TerrainBlocks);

/// The world without biomes, the lands without trees, the lands with theirs.
fn sides() -> [Side; 3] {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks_of = || BlockRegistry::load(&assets.join("blocks")).expect("blocks");
    let plain = blocks_of();
    let load = || StructureRegistry::load(&assets.join("structures")).expect("structures");
    let biomes = BiomeRegistry::load(&assets.join("biomes"), &plain, &load()).expect("biomes");
    let woods = load().in_a_wood();
    let grounds = || Arc::new(Surfaces::load(&assets, &plain).expect("grounds"));
    let of_lands = Wood::of_the_lands(&plain, &biomes, &woods).expect("lands");
    let bare = |world: World| {
        let blocks = TerrainBlocks::from_registry(&plain).with_oak(&load(), &plain);
        (world, blocks_of(), blocks)
    };
    let wooded = (
        World::new().with_biomes(grounds()).with_wood(of_lands),
        blocks_of().with_the_leaves_of(&woods),
        TerrainBlocks::from_registry(&plain).with_oak(&woods, &plain),
    );
    [bare(World::new()), bare(World::new().with_biomes(grounds())), wooded]
}

fn rounds() -> usize {
    std::env::var("ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(5)
}

fn asked(what: &str) -> bool {
    std::env::var("ZZ").map_or(what == "near" || what == "far", |v| v.split('+').any(|v| v == what))
}

fn nodes_at(ground: &World, level: u32, [x, z]: [i32; 2], n: i32) -> Vec<NodeKey> {
    let wide = 16i32 << level;
    let ups = [6, 4, 3, 2][level as usize];
    (0..n * n)
        .flat_map(|k| {
            let at = [x + (k % n - n / 2) * wide, z + (k / n - n / 2) * wide];
            let y = ground.column(at[0], at[1]).surface.div_euclid(wide);
            let of = move |up| [at[0].div_euclid(wide), y + up, at[1].div_euclid(wide)];
            (0..ups).map(move |up| NodeKey::new(level, of(up)))
        })
        .collect()
}

fn near_job((world, registry, blocks): &Side, nodes: &[NodeKey], as_the_game: bool) -> f64 {
    // A world keeps the trees its jobs have made for as long as it lives: without this every
    // round but the first finds them ready, and the fastest never paid for one. The maps are
    // shared, and stay warm.
    let fresh = match world.worldgen().wood() {
        Some(wood) => world.clone().with_wood(wood.clone()),
        None => world.clone(),
    };
    let (snapshot, land) = (fresh.snapshot(), FactsCache::new(*blocks, registry));
    let layer_of = |_: &str| 0;
    let nodes = nodes.to_vec();
    let began = Instant::now();
    if as_the_game {
        let (snapshot, cache) = (Arc::new(snapshot), JobCache::default());
        for node in nodes {
            std::hint::black_box(build_node_shared(
                &snapshot, registry, &layer_of, node, *blocks, &cache, false, Some(&land),
            ));
        }
    } else {
        std::hint::black_box(mesh_nodes_at_rest(
            &snapshot, registry, &layer_of, nodes, *blocks, Some(&land),
        ));
    }
    began.elapsed().as_secs_f64() * 1e3
}

fn far_job((world, _, blocks): &Side, level: u32, keys: &[PatchKey]) -> f64 {
    let trees = far::WithTrees { blocks: *blocks, up_to_level: level };
    let began = Instant::now();
    for &key in keys {
        std::hint::black_box(far::generate_with(world.worldgen(), key, Some(trees)));
    }
    began.elapsed().as_secs_f64() * 1e3
}

/// The fastest of the rounds, the sides by turns.
fn by_turns(sides: &[Side; 3], job: impl Fn(&Side) -> f64) -> [f64; 3] {
    let mut fastest = [f64::MAX; 3];
    for _ in 0..rounds() {
        for (side, fastest) in sides.iter().zip(&mut fastest) {
            *fastest = fastest.min(job(side));
        }
    }
    fastest
}

fn show(what: &str, [off, bare, wood]: [f64; 3], n: usize) {
    let of = |v: f64| v / n as f64;
    let more = wood / bare;
    println!(
        "KOSTEN {what}: off {:.3} | bare {:.3} | wood {:.3} ms | {more:.2} x bare, {:.2} x off",
        of(off), of(bare), of(wood), wood / off
    );
}

fn show_pieces(what: &str, n: usize) {
    let mut all = pieces();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let line: Vec<String> = all
        .iter()
        .filter(|p| p.1 / n as f64 > 0.002)
        .map(|(name, ms, k)| format!("{name} {:.3} ({})", ms / n as f64, k / n as u64))
        .collect();
    println!("PIECES {what}: {}", line.join(", "));
}

fn places() -> impl Iterator<Item = (&'static str, i32, i32)> {
    let only = std::env::var("PLACES").unwrap_or_default();
    PLACES.into_iter().filter(move |p| only.is_empty() || only.split('+').any(|o| o == p.0))
}

#[test]
fn near() {
    if !asked("near") {
        return;
    }
    let sides = sides();
    for (name, x, z) in places() {
        for level in 0..=2u32 {
            let nodes = nodes_at(&sides[0].0, level, [x, z], 5);
            for (how, game) in [("alone", false), ("shared", true)] {
                let ms = by_turns(&sides, |side| near_job(side, &nodes, game));
                show(&format!("{name} level {level} {how}"), ms, 25);
            }
        }
    }
}

#[test]
fn far() {
    if !asked("far") {
        return;
    }
    let sides = sides();
    for (name, x, z) in places() {
        for level in 3..=6u32 {
            let key = PatchKey::containing(level, x.into(), z.into());
            let keys = [key, PatchKey::new(level, key.x + 1, key.z)];
            let ms = by_turns(&sides, |side| far_job(side, level, &keys));
            show(&format!("{name} quads of {}", 1 << level), ms, 2);
        }
    }
}

#[test]
fn by_pieces() {
    if !asked("pieces") {
        return;
    }
    let sides = sides();
    for (name, x, z) in places() {
        for (level, side) in [(0, 1), (0, 2), (1, 1), (1, 2)] {
            let nodes = nodes_at(&sides[0].0, level, [x, z], 5);
            for (how, game) in [("alone", false), ("shared", true)] {
                near_job(&sides[side], &nodes, game);
                pieces();
                let ms = near_job(&sides[side], &nodes, game) / 25.0;
                let of = ["off", "bare", "wood"][side];
                show_pieces(&format!("{name} level {level} {how} {of}, all {ms:.3}"), 25);
            }
        }
        for (level, side) in [(5, 0), (5, 1), (5, 2), (6, 0), (6, 1), (6, 2)] {
            let keys = [PatchKey::containing(level, x.into(), z.into())];
            far_job(&sides[side], level, &keys);
            pieces();
            let ms = far_job(&sides[side], level, &keys);
            let of = ["off", "bare", "wood"][side];
            show_pieces(&format!("{name} quads of {} {of}, all {ms:.1}", 1 << level), 1);
        }
    }
}

fn mesh(of: &cubara_voxel::Mesh) -> String {
    format!("{:?} {:?} {:?}", of.vertices, of.indices, of.torches)
}

/// Everything the workers make round the places, as one number a kind: the same before and
/// after, or something else is drawn.
#[test]
fn digest() {
    if !asked("digest") {
        return;
    }
    let of = |text: String| {
        text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    };
    let sides = sides();
    let layer_of = |_: &str| 0;
    for (name, x, z) in places() {
        for (which, (world, registry, blocks)) in ["off", "bare", "wood"].iter().zip(&sides) {
            for level in 0..=3u32 {
                let snapshot = world.snapshot();
                let land = FactsCache::new(*blocks, registry);
                let nodes = nodes_at(&sides[0].0, level, [x, z], [7, 5, 3, 3][level as usize]);
                let made = mesh_nodes_at_rest(&snapshot, registry, &layer_of, nodes, *blocks, Some(&land));
                let all: Vec<String> = made
                    .iter()
                    .map(|n| format!("{:?} {:?} {:?} {:?} {:?}", n.node, n.geometry.as_ref().map(|g| mesh(&g.mesh)), n.water.as_ref().map(mesh), n.trees, n.links))
                    .collect();
                println!("DIGEST {name} {which} level {level}: {:016x}", of(all.join("\n")));
            }
            for level in 3..=6u32 {
                let trees = far::WithTrees { blocks: *blocks, up_to_level: level };
                let key = PatchKey::containing(level, x.into(), z.into());
                let all: Vec<String> = [key, PatchKey::new(level, key.x + 1, key.z)]
                    .iter()
                    .map(|&key| {
                        let p = far::generate_with(world.worldgen(), key, Some(trees));
                        format!("{:?} {:?} {:?} {:?}", p.tops, p.water, p.faces, p.trees)
                    })
                    .collect();
                println!("DIGEST {name} {which} quads of {}: {:016x}", 1 << level, of(all.join("\n")));
            }
        }
    }
}
