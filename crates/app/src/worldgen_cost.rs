//! `--bench worldgen`: what generating the world costs (issue #349, decision
//! 2). CPU only, no window, one thread, after a one-second warm-up.
//!
//! Every terrain block of phase 3 makes [`WorldGen`] slower per column, per
//! chunk and per far patch, and slower far patches are more of the screen
//! still loading in flight (exit gate item 0). Nothing measured generation
//! before this; every later terrain PR adds a row to `BENCHMARKS.md`'s
//! Worldgen table with the delta against this baseline.
//!
//! What is timed, each call on its own with `Instant`, over the places the
//! gate looks at (the four resolved eyes, `bench::landscape_eyes`):
//! - [`WorldGen::column`]: 1,000 batches of 100 columns drawn from the eye
//!   square, each batch timed and divided by 100 (one call is three ticks of
//!   the M3's 24 MHz clock, so a call alone cannot show a 20% change);
//! - [`WorldGen::generate`]: 1,000 level-0 chunks, 250 around each eye, each
//!   the chunk that holds the surface of its column's middle (a chunk of air
//!   or of rock alone would time the shortcut, not generation);
//! - [`WorldGen::generate_aniso`]: 100 level-2 nodes, 25 around each eye, each
//!   the node that holds the surface of its column's middle;
//! - [`far::generate`]: 50 distinct patches at each of levels 3, 6, 9 and 12.

use std::time::{Duration, Instant};

use cubara_world::far::{self, PatchKey};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, WorldGen};

/// Columns per timed batch.
pub const BATCH: usize = 100;
/// Batches timed; a column's cost is a batch's time over [`BATCH`].
pub const BATCHES: usize = 1_000;
/// Columns timed.
pub const COLUMNS: usize = BATCH * BATCHES;
/// Level-0 chunks timed: [`CHUNKS_PER_EYE`] around each of the four eyes.
pub const CHUNKS_PER_EYE: usize = 250;
/// Level-2 nodes timed per eye.
pub const NODES_PER_EYE: usize = 25;
/// Patches timed per level.
pub const PATCHES: usize = 50;
/// The far levels timed.
pub const PATCH_LEVELS: [u32; 4] = [3, 6, 9, 12];
/// Warm-up before the first measurement. Chosen, not derived: long enough
/// for the clocks to settle, as the frame benches' warm-up is.
pub const WARM_UP: Duration = Duration::from_secs(1);

/// The median and the 99th percentile of a set of timings, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub median: f64,
    pub p99: f64,
}

impl Spread {
    /// Of the timings in `seconds`; zeros for none.
    pub fn of(mut seconds: Vec<f64>) -> Self {
        if seconds.is_empty() {
            return Self {
                median: 0.0,
                p99: 0.0,
            };
        }
        seconds.sort_by(f64::total_cmp);
        let at = |q: f64| seconds[((seconds.len() - 1) as f64 * q).round() as usize];
        Self {
            median: at(0.5),
            p99: at(0.99),
        }
    }
}

/// What one run measured.
#[derive(Clone, Debug)]
pub struct Report {
    pub column: Spread,
    pub chunk: Spread,
    pub node: Spread,
    /// One per [`PATCH_LEVELS`].
    pub patch: [Spread; 4],
}

impl Report {
    /// The summary line: medians, and the 99th percentile in brackets.
    pub fn line(&self) -> String {
        let ms = |s: Spread| format!("{:.2} ({:.2})", s.median * 1e3, s.p99 * 1e3);
        format!(
            "WORLDGEN: column {:.2} ({:.2}) µs (batches of 100), chunk {} ms, node {} ms, patch L3/L6/L9/L12 \
             {} / {} / {} / {} ms | median (p99), {} columns, {} chunks, {} nodes, {} patches a level",
            self.column.median * 1e6,
            self.column.p99 * 1e6,
            ms(self.chunk),
            ms(self.node),
            ms(self.patch[0]),
            ms(self.patch[1]),
            ms(self.patch[2]),
            ms(self.patch[3]),
            COLUMNS,
            4 * CHUNKS_PER_EYE,
            4 * NODES_PER_EYE,
            PATCHES,
        )
    }
}

/// SplitMix64: the columns are the seed's and not picked.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `-half..=half`.
    fn within(&mut self, half: i32) -> i32 {
        (self.next() % (2 * half as u64 + 1)) as i32 - half
    }
}

/// The 250 chunk columns nearest `eye`'s, as offsets, nearest first.
fn nearest_offsets(n: usize) -> Vec<[i32; 2]> {
    let mut all: Vec<[i32; 2]> = (-8..=8)
        .flat_map(|dx| (-8..=8).map(move |dz| [dx, dz]))
        .collect();
    all.sort_by_key(|[dx, dz]| (dx * dx + dz * dz, *dx, *dz));
    all.truncate(n);
    all
}

/// The level-0 chunks timed around `eye`: in each of the [`CHUNKS_PER_EYE`]
/// nearest chunk columns, the chunk that holds the surface of the column's
/// middle block. Chunks of air or of rock alone are not timed: they take the
/// generator's shortcut and say nothing about generating ground.
pub fn chunks_around(gen: &WorldGen, eye: [f32; 3]) -> Vec<[i32; 3]> {
    let c = [eye[0], eye[2]].map(|v| (v.floor() as i32).div_euclid(16));
    nearest_offsets(CHUNKS_PER_EYE)
        .into_iter()
        .map(|[dx, dz]| {
            let (x, z) = ((c[0] + dx) * 16, (c[1] + dz) * 16);
            let surface = gen.surface_height(x + 8, z + 8);
            [x, surface.div_euclid(16) * 16, z]
        })
        .collect()
}

/// The level-2 nodes timed around `eye`: the 5 x 5 square of node columns
/// round it, in each the node that holds the surface of the column's middle.
pub fn nodes_around(gen: &WorldGen, eye: [f32; 3]) -> Vec<NodeKey> {
    let c = [eye[0], eye[2]].map(|v| (v.floor() as i32).div_euclid(64));
    let mut out = Vec::with_capacity(NODES_PER_EYE);
    for dx in -2..=2 {
        for dz in -2..=2 {
            let (x, z) = ((c[0] + dx) * 64, (c[1] + dz) * 64);
            let surface = gen.surface_height(x + 32, z + 32);
            out.push(NodeKey::new(
                2,
                [c[0] + dx, surface.div_euclid(64), c[1] + dz],
            ));
        }
    }
    out
}

/// [`PATCHES`] distinct patches of `level`: the patch of each eye, then the
/// ring of patches round each, ring by ring, until there are enough. At the
/// coarse levels the eyes share patches and the first rings fall on each
/// other, so the rings widen.
pub fn patches_at(level: u32, eyes: &[[f32; 3]]) -> Vec<PatchKey> {
    let mut out: Vec<PatchKey> = Vec::new();
    for ring in 0..=PATCHES as i32 {
        for dz in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs().max(dz.abs()) != ring {
                    continue;
                }
                for eye in eyes {
                    let at =
                        PatchKey::containing(level, eye[0].floor() as i64, eye[2].floor() as i64);
                    let key = PatchKey::new(level, at.x + dx, at.z + dz);
                    if out.len() < PATCHES && !out.contains(&key) {
                        out.push(key);
                    }
                }
            }
        }
        if out.len() == PATCHES {
            break;
        }
    }
    out
}

/// Times `f` over `items`, each on its own.
fn time_each<T: Copy, R>(items: &[T], mut f: impl FnMut(T) -> R) -> Spread {
    Spread::of(
        items
            .iter()
            .map(|&i| {
                let started = Instant::now();
                std::hint::black_box(f(i));
                started.elapsed().as_secs_f64()
            })
            .collect(),
    )
}

/// Runs the bench on `gen` around `eyes` (the four gate eyes, in the
/// `bench::landscape_eyes` order).
pub fn run(gen: &WorldGen, blocks: TerrainBlocks, eyes: &[[f32; 3]; 4]) -> Report {
    let mut mix = Mix(0x57A7_1C00_C057_BEEF);
    // Warm up on columns, and until the clock has run its second.
    let warm = Instant::now();
    while warm.elapsed() < WARM_UP {
        let (x, z) = (mix.within(16_384), mix.within(16_384));
        std::hint::black_box(gen.column(x, z));
    }
    let mut mix = Mix(0x57A7_1C00_C057_BEEF);
    let batches: Vec<[(i32, i32); BATCH]> = (0..BATCHES)
        .map(|_| std::array::from_fn(|_| (mix.within(16_384), mix.within(16_384))))
        .collect();
    // The columns themselves go to `time_each`'s `black_box`: a batch whose
    // results nobody reads may be compiled away.
    let per_batch = time_each(&batches, |batch| batch.map(|(x, z)| gen.column(x, z)));
    let column = Spread {
        median: per_batch.median / BATCH as f64,
        p99: per_batch.p99 / BATCH as f64,
    };

    let chunks: Vec<[i32; 3]> = eyes.iter().flat_map(|e| chunks_around(gen, *e)).collect();
    let chunk = time_each(&chunks, |origin| gen.generate(origin, 1, blocks));

    let nodes: Vec<NodeKey> = eyes.iter().flat_map(|e| nodes_around(gen, *e)).collect();
    let node = time_each(&nodes, |n| {
        gen.generate_aniso(
            n.world_origin(),
            n.extent_chunks(),
            n.cell_height_blocks(),
            blocks,
        )
    });

    let patch = PATCH_LEVELS.map(|level| {
        let keys = patches_at(level, eyes);
        time_each(&keys, |k| far::generate(gen, k))
    });
    Report {
        column,
        chunk,
        node,
        patch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_and_the_p99_of_a_hundred_timings() {
        let s = Spread::of((1..=100).rev().map(f64::from).collect());
        assert_eq!(s.median, 51.0);
        assert_eq!(s.p99, 99.0);
        assert_eq!(
            Spread::of(vec![]),
            Spread {
                median: 0.0,
                p99: 0.0
            }
        );
    }

    /// The gate's four eyes as they are recorded (`bench::landscape_eyes`):
    /// the valley, the pass and the flight eye are far enough apart that the
    /// squares round them fall on each other only at the coarse levels.
    fn recorded_eyes() -> [[f32; 3]; 4] {
        crate::bench::landscape_eyes().0.map(|e| e.eye)
    }

    #[test]
    fn fifty_distinct_patches_are_timed_at_every_level() {
        let eyes = recorded_eyes();
        for level in PATCH_LEVELS {
            let keys = patches_at(level, &eyes);
            let mut unique = keys.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), PATCHES, "level {level}: each patch once");
            assert_eq!(keys.len(), PATCHES, "level {level}");
        }
    }

    /// Every chunk and node timed holds the surface of its column's middle,
    /// at every eye, the flight eye included (its own layer is air).
    #[test]
    fn what_is_timed_holds_ground() {
        let gen = WorldGen::new(crate::bench::GATE_SEED);
        for eye in recorded_eyes() {
            let chunks = chunks_around(&gen, eye);
            assert_eq!(chunks.len(), CHUNKS_PER_EYE);
            for [x, y, z] in chunks {
                let surface = gen.surface_height(x + 8, z + 8);
                assert!((y..y + 16).contains(&surface), "chunk at {x},{y},{z}");
            }
            let nodes = nodes_around(&gen, eye);
            assert_eq!(nodes.len(), NODES_PER_EYE);
            for n in nodes {
                let [x, y, z] = n.world_origin();
                let surface = gen.surface_height(x + 32, z + 32);
                assert!((y..y + 64).contains(&surface), "node at {x},{y},{z}");
            }
        }
    }

    #[test]
    fn the_line_names_every_measure() {
        let s = Spread {
            median: 0.002,
            p99: 0.004,
        };
        let line = Report {
            column: Spread {
                median: 2e-6,
                p99: 5e-6,
            },
            chunk: s,
            node: s,
            patch: [s; 4],
        }
        .line();
        assert!(line
            .starts_with("WORLDGEN: column 2.00 (5.00) µs (batches of 100), chunk 2.00 (4.00) ms"));
        assert!(
            line.contains("patch L3/L6/L9/L12 2.00 (4.00) / 2.00 (4.00)"),
            "{line}"
        );
    }
}
