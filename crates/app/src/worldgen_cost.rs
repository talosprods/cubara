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
//! - [`WorldGen::column`]: 100,000 columns drawn from the eye square;
//! - [`WorldGen::generate`]: 1,000 level-0 chunks, 250 around each eye;
//! - [`WorldGen::generate_aniso`]: 100 level-2 nodes, 25 around each eye;
//! - [`far::generate`]: 50 patches at each of levels 3, 6, 9 and 12.

use std::time::{Duration, Instant};

use cubara_world::far::{self, PatchKey};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, WorldGen};

/// Columns timed.
pub const COLUMNS: usize = 100_000;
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
            "WORLDGEN: column {:.2} ({:.2}) µs, chunk {} ms, node {} ms, patch L3/L6/L9/L12 \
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

/// The level-0 chunks timed around `eye`: a 5 x 5 square of chunk columns
/// and ten layers, from five under the eye's chunk to four over it.
pub fn chunks_around(eye: [f32; 3]) -> Vec<[i32; 3]> {
    let c = eye.map(|v| (v.floor() as i32).div_euclid(16));
    let mut out = Vec::with_capacity(CHUNKS_PER_EYE);
    for dy in -5..5 {
        for dx in -2..=2 {
            for dz in -2..=2 {
                out.push([(c[0] + dx) * 16, (c[1] + dy) * 16, (c[2] + dz) * 16]);
            }
        }
    }
    out
}

/// The level-2 nodes timed around `eye`: the 5 x 5 square of nodes in the
/// eye's layer, as node keys.
pub fn nodes_around(eye: [f32; 3]) -> Vec<NodeKey> {
    let c = eye.map(|v| (v.floor() as i32).div_euclid(64));
    let mut out = Vec::with_capacity(NODES_PER_EYE);
    for dx in -2..=2 {
        for dz in -2..=2 {
            out.push(NodeKey::new(2, [c[0] + dx, c[1], c[2] + dz]));
        }
    }
    out
}

/// [`PATCHES`] patches of `level`, from a square around each eye's patch,
/// each once, in a fixed order.
pub fn patches_at(level: u32, eyes: &[[f32; 3]]) -> Vec<PatchKey> {
    let mut out: Vec<PatchKey> = Vec::new();
    for dz in -2..=1 {
        for dx in -2..=1 {
            for eye in eyes {
                let at = PatchKey::containing(level, eye[0] as i64, eye[2] as i64);
                let key = PatchKey::new(level, at.x + dx, at.z + dz);
                if !out.contains(&key) && out.len() < PATCHES {
                    out.push(key);
                }
            }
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
    let columns: Vec<(i32, i32)> = (0..COLUMNS)
        .map(|_| (mix.within(16_384), mix.within(16_384)))
        .collect();
    let column = time_each(&columns, |(x, z)| gen.column(x, z));

    let chunks: Vec<[i32; 3]> = eyes.iter().flat_map(|e| chunks_around(*e)).collect();
    let chunk = time_each(&chunks, |origin| gen.generate(origin, 1, blocks));

    let nodes: Vec<NodeKey> = eyes.iter().flat_map(|e| nodes_around(*e)).collect();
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

    #[test]
    fn what_is_timed_is_the_count_the_issue_names() {
        let eye = [8.0, 40.0, 8.0];
        assert_eq!(chunks_around(eye).len(), CHUNKS_PER_EYE);
        assert_eq!(nodes_around(eye).len(), NODES_PER_EYE);
        for level in PATCH_LEVELS {
            let keys = patches_at(level, &[eye, [8.0, 300.0, 8.0], [9000.0, 90.0, -400.0]]);
            assert_eq!(keys.len(), PATCHES.min(keys.len()));
            let mut unique = keys.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), keys.len(), "each patch once");
        }
        // Four eyes a hundred columns apart fill a level's fifty patches.
        let four = [
            [8.0; 3],
            [5000.0, 0.0, 8.0],
            [8.0, 0.0, 5000.0],
            [-5000.0; 3],
        ];
        assert_eq!(patches_at(3, &four).len(), PATCHES);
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
        assert!(line.starts_with("WORLDGEN: column 2.00 (5.00) µs, chunk 2.00 (4.00) ms"));
        assert!(
            line.contains("patch L3/L6/L9/L12 2.00 (4.00) / 2.00 (4.00)"),
            "{line}"
        );
    }
}
