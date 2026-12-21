//! What a river costs the ground (`docs/PHASE3_ARCHITECTURE.md` §12.20, #354).
//!
//! ```text
//! cargo run --release -p cubara-world --example river_cost -- [reps] [name x z]...
//! ```
//!
//! At each place (by default the three of §12.20's table), on the game's world:
//!
//! - `PLACE`: the ground there, and the river line pieces within 264 blocks
//!   (`PAD` and a lattice square), the lines a column there is read from;
//! - `LONE`: a column asked alone, as the physics and a raycast ask it: 1,024
//!   columns, every second one of the 64 x 64 round the place, on a generator
//!   of its own, the first pass (which works the lines out) and the median of
//!   five after it, with the maps' regions already made;
//! - `SOLID`: a block asked alone with the trees round it
//!   (`World::is_solid_at`, the physics' own question), 512 blocks round the
//!   ground, the median of five passes after one;
//! - `PATCH`: the far patch of quads 4, 8 and 16 that holds the place, the
//!   median of `reps` (15 by default) after one.
//!
//! And first, `RANDOM`: the column `--bench worldgen` times (its draw, the
//! first 200 of its batches of 100 random columns of the 32 km square round
//! the origin), the median batch over 100, after one pass over them all.

use std::path::Path;
use std::time::Instant;

use cubara_voxel::{BlockRegistry, OreRegistry, StructureRegistry};
use cubara_world::far::{self, PatchKey};
use cubara_world::hydro::{Hydro, Near};
use cubara_world::{TerrainBlocks, World, WorldGen, DEFAULT_SEED};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Microseconds per item of `f` over `items`: the median of five passes.
fn per_item_us<T>(items: &[T], mut f: impl FnMut(&T)) -> f64 {
    median(
        (0..5)
            .map(|_| {
                let t = Instant::now();
                items.iter().for_each(&mut f);
                t.elapsed().as_secs_f64() * 1e6 / items.len() as f64
            })
            .collect(),
    )
}

/// `--bench worldgen`'s draw (`crates/app/src/worldgen_cost.rs`): SplitMix64.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn within(&mut self, half: i32) -> i32 {
        (self.next() % (2 * half as u64 + 1)) as i32 - half
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let reps: usize = args.first().and_then(|a| a.parse().ok()).unwrap_or(15);
    let mut places: Vec<(String, i32, i32)> = args
        .get(1..)
        .unwrap_or_default()
        .chunks(3)
        .map(|c| {
            let at = |i: usize| c.get(i).and_then(|v| v.parse().ok()).expect("name x z");
            (c[0].clone(), at(1), at(2))
        })
        .collect();
    if places.is_empty() {
        places = vec![
            ("dry".into(), 5440, 6080),
            ("brook".into(), 924, 120),
            ("wide".into(), 1862, -962),
        ];
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("blocks");
    let structures = StructureRegistry::load(&root.join("assets/structures")).expect("structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);

    let gen = WorldGen::new(DEFAULT_SEED);
    let hydro = Hydro::new(gen.maps().clone());
    let world = World::with_seed(DEFAULT_SEED);
    let mut near = Near::default();

    let mut mix = Mix(0x57A7_1C00_C057_BEEF);
    let batches: Vec<Vec<(i32, i32)>> = (0..200)
        .map(|_| {
            (0..100)
                .map(|_| (mix.within(16_384), mix.within(16_384)))
                .collect()
        })
        .collect();
    for batch in &batches {
        for &(x, z) in batch {
            std::hint::black_box(gen.column(x, z));
        }
    }
    let us = median(
        batches
            .iter()
            .map(|batch| {
                let t = Instant::now();
                for &(x, z) in batch {
                    std::hint::black_box(gen.column(x, z));
                }
                t.elapsed().as_secs_f64() * 1e6 / batch.len() as f64
            })
            .collect(),
    );
    println!("RANDOM: {us:.2} us a column (the median of 200 batches of 100)");

    for (name, x, z) in &places {
        let (x, z) = (*x, *z);
        let ground = gen.surface_height(x, z);
        let (fx, fz, r) = (f64::from(x), f64::from(z), 264.0);
        hydro.near_area([fx - r, fz - r], [fx + r, fz + r], 0, &mut near);
        println!(
            "PLACE {name} ({x}, {z}): ground {ground}, {} line pieces within {r} blocks",
            near.pieces().count()
        );

        let columns: Vec<(i32, i32)> = (0..32)
            .flat_map(|j| (0..32).map(move |i| (x - 32 + 2 * i, z - 32 + 2 * j)))
            .collect();
        // The maps' regions, made by another generator over the same maps.
        for &(cx, cz) in &columns {
            std::hint::black_box(gen.column(cx, cz));
        }
        let lone = WorldGen::with_maps(DEFAULT_SEED, gen.maps().clone());
        let t = Instant::now();
        let wet = columns
            .iter()
            .filter(|&&(cx, cz)| lone.column(cx, cz).water_top.is_some())
            .count();
        let first = t.elapsed().as_secs_f64() * 1e6 / columns.len() as f64;
        let after = per_item_us(&columns, |&(cx, cz)| {
            std::hint::black_box(lone.column(cx, cz));
        });
        println!(
            "LONE {name}: {first:.2} us a column the first time, {after:.2} after ({} columns, {wet} wet)",
            columns.len()
        );

        let cells: Vec<[i32; 3]> = (0..512)
            .map(|k| [x - 4 + k % 8, ground - 4 + (k / 8) % 8, z - 4 + k / 64])
            .collect();
        let solid = |c: &[i32; 3]| world.is_solid_at(c[0], c[1], c[2], blocks);
        let held = cells.iter().filter(|c| solid(c)).count();
        let us = per_item_us(&cells, |c| {
            std::hint::black_box(solid(c));
        });
        println!("SOLID {name}: {us:.3} us a block (512 round the ground, {held} solid)");

        for level in [2u32, 3, 4] {
            let key = PatchKey::containing(level, i64::from(x), i64::from(z));
            far::prepare(&gen, key);
            std::hint::black_box(far::generate(&gen, key));
            let ms = median(
                (0..reps)
                    .map(|_| {
                        let t = Instant::now();
                        std::hint::black_box(far::generate(&gen, key));
                        t.elapsed().as_secs_f64() * 1e3
                    })
                    .collect(),
            );
            println!(
                "PATCH {name} q{}: {ms:.2} ms (median of {reps})",
                1 << level
            );
        }
    }
}
