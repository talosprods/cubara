//! What the rock layers cost against the iron noise they are to replace
//! (`docs/ROCK_LAYERS.md` §1.5): a measurement, so ignored in CI and run in a
//! release build.
//!
//! ```text
//! cargo test --release -p cubara-world --test layers_cost -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use cubara_voxel::{BlockRegistry, Chunk, OreRegistry};
use cubara_world::canyon::calm::Calms;
use cubara_world::far::{self, PatchHeights, PatchKey};
use cubara_world::layers::{Bed, Layers, Open, Squares};
use cubara_world::map::maps::Maps;
use cubara_world::map::rock::Stack;
use cubara_world::{maps_seed, places, TerrainBlocks, WorldGen, CONTINENT_SEED_MIX};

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

/// **The layers of a chunk of rock and the ore in them cost no more than its iron
/// noise does today**: what `generate` takes with the iron less what it takes
/// without.
#[test]
#[ignore = "a measurement: release build"]
fn the_layers_of_a_chunk_and_their_ore_cost_no_more_than_its_iron_noise() {
    let (plain, iron) = blocks();
    for seed in [1000u64, 2000] {
        let gen = WorldGen::new(seed);
        let layers = Layers::new(&Stack::new(seed, false), seed);
        // The layers anywhere, to 1,000 blocks deep: how they wind is what a
        // chunk of them costs. The noise costs the same everywhere, so its chunks
        // lie under one stretch of land, whose maps are made once. 4,096 blocks
        // are five of the longer folds, and as far as the kept heights go.
        let anywhere = |i: usize| {
            let step = |by: i32| (i as i32 * by).rem_euclid(256) * 16;
            [step(1789), -16 - step(37) % 1024, step(2741)]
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

        // The ore as the game will ask it, by a chunk's job that has its tile: under
        // the same land, to 1,000 blocks deep. The heights round it are kept from
        // one round to the next.
        let world = WorldGen::with_maps(seed, Maps::with_layers(maps_seed(seed)));
        let deep = |i: usize| {
            let [x, z] = column(i);
            [x, (y + 128 - 16 * (i as i32 * 37 % 64)) & !15, z]
        };
        let jobs: Vec<WorldGen> = (0..CHUNKS)
            .map(deep)
            .map(|[x, _, z]| {
                world
                    .tiled([x - 16, z - 16], [x + 31, z + 31])
                    .remembering()
            })
            .collect();
        let squares = Squares::default();
        let mut beds = [Bed::default(); Chunk::VOLUME];
        let (mut beds_1, mut beds_2) = (beds, beds);
        let mut ore = [false; Chunk::VOLUME];
        let mut ore_1 = ore;
        let [new, flat, land, with, without] = cost([
            &mut |i| {
                layers.fill(anywhere(i), &mut beds);
                black_box(&beds);
            },
            &mut |i| {
                let mut open = Open::new(&squares, |_, _| 100);
                layers.fill_with_ore(
                    Calms::default(),
                    anywhere(i),
                    &mut open,
                    &mut beds_1,
                    &mut ore,
                );
                black_box((&beds_1, &ore));
            },
            &mut |i| {
                let mut open = jobs[i].open().expect("a world with layers");
                layers.fill_with_ore(
                    Calms::default(),
                    deep(i),
                    &mut open,
                    &mut beds_2,
                    &mut ore_1,
                );
                black_box((&beds_2, &ore_1));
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
        for (name, cost) in [("under level ground", &flat), ("under the land", &land)] {
            eprintln!(
                "seed {seed}: with their ore, {name}, {:.1} µs (median {:.1}, p99 {:.1})",
                cost.fastest, cost.median, cost.p99,
            );
        }
        // A block alone, its eight corners made for it.
        let started = Instant::now();
        for i in 0..4000 {
            black_box(layers.bed_at(i * 37, -(i % 900), i * 11));
        }
        let alone = started.elapsed().as_secs_f64() * 1e6 / 4000.0;
        let started = Instant::now();
        for i in 0..4000 {
            let mut open = Open::new(&squares, |_, _| 100);
            black_box(layers.block_at(Calms::default(), [i * 37, -(i % 900), i * 11], &mut open));
        }
        let with_ore = started.elapsed().as_secs_f64() * 1e6 / 4000.0;
        eprintln!("seed {seed}: a block alone {alone:.2} µs, {with_ore:.2} with its ore");
        for cost in [&new, &flat, &land] {
            let took = cost.fastest;
            assert!(took <= old, "{took:.1} against {old:.1} µs");
        }
    }
}

/// What it costs to read the ground's heights of a square of 256 blocks, once for
/// all the ore round it: 64 columns without the rivers' cut, and with it for
/// comparison. On plain land, and where a river's water stands in the square. And
/// what a job waits for them: the first chunk of rock in a land whose maps are made
/// and whose heights nobody has read, less the same chunk asked again.
#[test]
#[ignore = "a measurement: release build"]
fn what_the_ground_of_a_square_costs() {
    let (blocks, _) = blocks();
    let seed = 1000;
    let gen = WorldGen::new(seed);
    let layers = Layers::new(&Stack::new(seed, false), seed);
    let world = gen.clone();
    let (mut plain, mut river) = (Vec::new(), Vec::new());
    gen.prepare([-5200; 2], [5200; 2], 1);
    for k in 0..32 * 32 {
        let [x0, z0] = [k % 32 - 16, k / 32 - 16].map(|v| v * 256);
        let (mut wet, mut land) = (false, true);
        for i in 0..32 * 32 {
            let (x, z) = (x0 + i % 32 * 8, z0 + i / 32 * 8);
            let above = gen.surface_height(x, z) + 1;
            land &= above > 21;
            wet |= above > 21 && gen.block_at(x, above, z, blocks) == Some(blocks.water);
        }
        if !wet && !land {
            continue;
        }
        // A generator of its own: nothing it kept of the search.
        let lone = WorldGen::with_maps(seed, gen.maps().clone());
        let started = Instant::now();
        for i in 0..64 {
            black_box(lone.surface_height(x0 + i % 8 * 32, z0 + i / 8 * 32));
        }
        let with_rivers = started.elapsed().as_secs_f64() * 1e6;
        let maps = gen.maps();
        let started = Instant::now();
        for i in 0..64 {
            let (x, z) = (x0 + i % 8 * 32, z0 + i / 8 * 32);
            black_box(maps.canyon_ground(maps.ground(x, z), x, z));
        }
        let without = started.elapsed().as_secs_f64() * 1e6;
        let first = first_chunk(&world, &layers, [x0 + 112, z0 + 112]);
        let all = if wet { &mut river } else { &mut plain };
        all.push([with_rivers, without, first[0], first[1]]);
    }
    for (name, all) in [("on plain land", plain), ("by a river", river)] {
        assert!(all.len() > 10, "{} squares {name}", all.len());
        eprintln!("{name}, {} squares, µs:", all.len());
        for (k, what) in [
            "the heights of a square with the rivers' cut",
            "the heights of a square without, as the ore reads them",
            "what the first chunk waits with the rivers' cut",
            "what the first chunk waits",
        ]
        .into_iter()
        .enumerate()
        {
            let mut took: Vec<f64> = all.iter().map(|all| all[k]).collect();
            took.sort_by(f64::total_cmp);
            let at = |part: usize| took[(took.len() - 1) * part / 100];
            eprintln!(
                "  {what}: median {:.0}, p99 {:.0}, most {:.0}",
                at(50),
                at(99),
                at(100)
            );
        }
    }
}

/// What a chunk 600 blocks under the ground of a column takes longer the first time
/// than the second, µs: with heights as the rivers cut them, and without.
fn first_chunk(world: &WorldGen, layers: &Layers, [x, z]: [i32; 2]) -> [f64; 2] {
    let origin = [x, (world.surface_height(x, z) - 600) & !15, z];
    let mut beds = [Bed::default(); Chunk::VOLUME];
    let mut ore = [false; Chunk::VOLUME];
    let mut twice = |squares: &Squares, ground: &dyn Fn(i32, i32) -> i32| {
        let [first, again] = [(); 2].map(|()| {
            let mut open = Open::new(squares, ground);
            let started = Instant::now();
            layers.fill_with_ore(Calms::default(), origin, &mut open, &mut beds, &mut ore);
            black_box((&beds, &ore));
            started.elapsed().as_secs_f64() * 1e6
        });
        first - again
    };
    // Nothing kept from the chunk before.
    let lone = WorldGen::with_maps(world.seed(), world.maps().clone());
    let maps = world.maps();
    let cut = |x, z| lone.surface_height(x, z);
    let uncut = |x, z| 20 + maps.canyon_ground(maps.ground(x, z), x, z).div_euclid(256);
    [
        twice(&Squares::default(), &cut),
        twice(&Squares::default(), &uncut),
    ]
}

/// What the patches `keys` take in each world, and the patches: the fastest of three
/// rounds after a warm one, the worlds in turn.
fn patches(gens: &[WorldGen; 2], keys: &BTreeSet<PatchKey>) -> [(Duration, Vec<PatchHeights>); 2] {
    for gen in gens {
        for &key in keys {
            far::prepare(gen, key);
        }
    }
    let mut out = [(); 2].map(|()| (Duration::MAX, Vec::new()));
    for round in 0..4 {
        for (gen, out) in gens.iter().zip(&mut out) {
            let started = Instant::now();
            let made: Vec<_> = keys.iter().map(|&key| far::generate(gen, key)).collect();
            if round > 0 {
                out.0 = out.0.min(started.elapsed());
            }
            out.1 = made;
        }
    }
    out
}

/// What the layers cost a far patch (§3) against the same patch as the game makes it:
/// over a canyon, where their beds lie straight, some way from it, where they wind, and
/// on the slopes under the highest summits, which show rock where steep land is bare.
#[test]
#[ignore = "a measurement: release build"]
fn a_far_patch_of_layers() {
    // The maps' seed of the test canyons (`canyon_cost.rs`).
    const SEED: u64 = 4000;
    let maps = Maps::for_the_game(SEED);
    let plan = maps.canyon_cell(0, -2).expect("maps with canyons");
    let gens = [Maps::with_layers(SEED), maps.clone()]
        .map(|maps| WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps));
    let mut spots: Vec<(String, Vec<[i32; 2]>)> = Vec::new();
    for (k, canyon) in plan.canyons.iter().enumerate() {
        let walls = maps.canyon_walls(&plan, k);
        let trunk = walls.pieces().iter().filter(|piece| piece.trunk);
        let trunk: Vec<[i32; 2]> = trunk
            .map(|piece| walls.points_of(piece)[0])
            .map(|at| [at.x as i32, at.z as i32])
            .collect();
        let twelve = trunk.iter().step_by((trunk.len() / 12).max(1)).copied();
        let twelve: Vec<[i32; 2]> = twelve.collect();
        let aside = twelve.iter().map(|&[x, z]| [x + 1_000, z]).collect();
        spots.push((format!("{:?} canyon", canyon.kind), twelve));
        spots.push((
            format!("1,000 blocks from the {:?} one", canyon.kind),
            aside,
        ));
    }
    let slopes = places::peaks(&gens[1], 12);
    let slopes = slopes.iter().map(|&(x, z)| [x + 400, z]).collect();
    spots.push(("mountains".to_string(), slopes));
    for (spot, points) in &spots {
        // Quads of 16 to 256.
        for level in 4..=8u32 {
            let keys: BTreeSet<PatchKey> = points
                .iter()
                .map(|&[x, z]| PatchKey::containing(level, i64::from(x), i64::from(z)))
                .collect();
            let made = patches(&gens, &keys);
            let n = keys.len() as f64;
            let ms = [0, 1].map(|w| made[w].0.as_secs_f64() * 1e3 / n);
            let faces = [0, 1].map(|w| made[w].1.iter().map(|p| p.faces.len()).sum::<usize>());
            let rock = made[0].1.iter().flat_map(|p| &p.faces);
            let rock = rock.filter(|f| f.rock != 0).count();
            eprintln!(
                "{spot}, quads of {}: {:.2} ms a patch against {:.2} ms, {:.0} faces against {:.0}, {:.0} of them of rock",
                1 << level,
                ms[0],
                ms[1],
                faces[0] as f64 / n,
                faces[1] as f64 / n,
                rock as f64 / n,
            );
        }
    }
}
