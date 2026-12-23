//! What the rock layers cost against the iron noise they are to replace
//! (`docs/ROCK_LAYERS.md` §1.5): a measurement, so ignored in CI and run in a
//! release build.
//!
//! ```text
//! cargo test --release -p cubara-world --test layers_cost -- --ignored --nocapture
//! ```

use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use cubara_voxel::{BlockRegistry, Chunk, OreRegistry};
use cubara_world::layers::{Bed, Layers};
use cubara_world::map::rock::Stack;
use cubara_world::{TerrainBlocks, WorldGen};

/// Chunks measured, and how many times over.
const CHUNKS: usize = 400;
const ROUNDS: usize = 7;

/// What chunks cost, µs.
struct Cost {
    /// The mean of the fastest round, which other work on the machine slowed the
    /// least.
    fastest: f64,
    /// Of each chunk's own fastest time.
    median: f64,
    p99: f64,
}

/// Several ways to make [`CHUNKS`] chunks by number, measured in turn within each
/// round, so that what else the machine does falls on all of them alike.
fn cost<const N: usize>(mut ways: [&mut dyn FnMut(usize); N]) -> [Cost; N] {
    let mut fastest = [f64::MAX; N];
    let mut each = [(); N].map(|()| vec![f64::MAX; CHUNKS]);
    for _ in 0..ROUNDS {
        for (w, way) in ways.iter_mut().enumerate() {
            let mut round = 0.0;
            for (chunk, best) in each[w].iter_mut().enumerate() {
                let started = Instant::now();
                way(chunk);
                let took = started.elapsed().as_secs_f64() * 1e6;
                *best = best.min(took);
                round += took;
            }
            fastest[w] = fastest[w].min(round / CHUNKS as f64);
        }
    }
    std::array::from_fn(|w| {
        each[w].sort_by(f64::total_cmp);
        Cost {
            fastest: fastest[w],
            median: each[w][CHUNKS / 2],
            p99: each[w][CHUNKS * 99 / 100],
        }
    })
}

/// The world's assets, for the iron the game has.
fn blocks() -> (TerrainBlocks, TerrainBlocks) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let ores = OreRegistry::load(&assets.join("ores")).expect("assets/ores");
    let plain = TerrainBlocks::from_registry(&registry);
    (plain, plain.with_ores(&ores, &registry))
}

/// **The layers of a chunk of rock cost no more than its iron noise does today**:
/// what `generate` takes with the iron less what it takes without.
#[test]
#[ignore = "a measurement: release build"]
fn the_layers_of_a_chunk_cost_no_more_than_its_iron_noise() {
    let (plain, iron) = blocks();
    for seed in [1000u64, 2000] {
        let gen = WorldGen::new(seed);
        let layers = Layers::new(&Stack::new(seed, false), seed);
        // The layers anywhere, to 1,000 blocks deep: how they wind is what a
        // chunk of them costs. The noise costs the same everywhere, so its chunks
        // lie under one stretch of land, whose maps are made once.
        let anywhere = |i: usize| {
            let step = |by: i32| (i as i32 * by).rem_euclid(4096) * 16;
            [
                step(1789) - 32_768,
                -16 - step(37) % 1024,
                step(2741) - 32_768,
            ]
        };
        let column = |i: usize| [i as i32 % 20 * 16, i as i32 / 20 * 16];
        let lowest = (0..CHUNKS).map(column).map(|[x, z]| {
            let corners = [(0, 0), (15, 0), (0, 15), (15, 15)];
            let ground = corners.map(|(dx, dz)| gen.surface_height(x + dx, z + dz));
            ground.into_iter().min().expect("four corners")
        });
        let y = (lowest.min().expect("chunks").min(0) - 128) & !15;
        let under = |i: usize| {
            let [x, z] = column(i);
            [x, y, z]
        };
        let (mut rock, mut ore) = (0, 0);
        for i in 0..CHUNKS {
            let chunk = gen.generate(under(i), 1, iron);
            for b in 0..Chunk::VOLUME {
                let block = chunk.get(b % 16, b / 16 % 16, b / 256);
                assert!(![plain.grass, plain.soil].contains(&block), "soil");
                rock += usize::from(iron.is_solid(block));
                ore += usize::from(iron.is_solid(block) && block != plain.stone);
            }
        }
        // Rock but for its caves, and iron in it.
        assert!(rock > CHUNKS * Chunk::VOLUME * 8 / 10, "{rock} of rock");
        assert!(ore > 1000, "{ore} of ore");

        let mut beds = [Bed::default(); Chunk::VOLUME];
        let [new, with, without] = cost([
            &mut |i| {
                layers.fill(anywhere(i), &mut beds);
                black_box(&beds);
            },
            &mut |i| {
                black_box(gen.generate(under(i), 1, iron));
            },
            &mut |i| {
                black_box(gen.generate(under(i), 1, plain));
            },
        ]);
        let old = with.fastest - without.fastest;
        eprintln!(
            "seed {seed}: the layers of a chunk {:.1} µs (median {:.1}, p99 {:.1}); its iron noise {old:.1} µs (generate: {:.1} with the iron, {:.1} without)",
            new.fastest, new.median, new.p99, with.fastest, without.fastest,
        );
        // A block alone, its eight corners made for it.
        let started = Instant::now();
        for i in 0..4000 {
            black_box(layers.bed_at(i * 37, -(i % 900), i * 11));
        }
        let alone = started.elapsed().as_secs_f64() * 1e6 / 4000.0;
        eprintln!("seed {seed}: a block alone {alone:.2} µs");
        assert!(new.fastest <= old, "{:.1} against {old:.1} µs", new.fastest);
    }
}
