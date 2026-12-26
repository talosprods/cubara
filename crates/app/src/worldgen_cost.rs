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
use cubara_world::light::FactsCache;
use cubara_world::map::maps::Maps;
use cubara_world::mesh::mesh_nodes_at_rest;
use cubara_world::node::NodeKey;
use cubara_world::{maps_seed, TerrainBlocks, WorldGen};

use crate::biomes::Biomes;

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

/// What the maps cost (#350 part 2): a region of each map level, a tile of
/// ground, the far levels, and a cold start with 1, 4 and 6 threads. Printed as
/// a second line, `MAPS:`, after the `WORLDGEN:` one, which is unchanged.
#[derive(Clone, Debug)]
pub struct MapsReport {
    /// One region of each map level, median and p99 of [`REGIONS`] distinct ones,
    /// parents made first (the region's own time).
    pub region: [Spread; 4],
    /// Bytes a region of each map level takes as kept.
    pub bytes: [usize; 4],
    /// A column of a 16 x 16 tile on map level 3 inland, on a coast and at sea,
    /// as one batch of 256 over a view taken once, divided by 256; and the time
    /// of taking the view.
    pub tile: [Spread; 3],
    /// The same columns by the direct fit, one fit a column (no lattice).
    pub direct: [Spread; 3],
    pub view: Spread,
    /// `ground_lod` per column at q = 16, 512 and 2,048.
    pub lod: [Spread; 3],
    /// Cold start from an eye with `1`, `4` and `6` threads: seconds until the
    /// regions under the first chunk are there, until map levels 0 to 2 cover the
    /// view, and until everything wanted is, and the bytes of all of it.
    pub cold: [(usize, [f64; 3], usize); 3],
}

/// Distinct regions timed per map level.
pub const REGIONS: usize = 20;
/// The view distance the cold start covers, in blocks.
pub const VIEW_REACH: f64 = 262_144.0;

impl MapsReport {
    pub fn line(&self) -> String {
        let ms = |s: Spread| format!("{:.2} ({:.2})", s.median * 1e3, s.p99 * 1e3);
        let us = |s: Spread| format!("{:.2} ({:.2})", s.median * 1e6, s.p99 * 1e6);
        let cold = self
            .cold
            .iter()
            .map(|(t, s, bytes)| {
                format!(
                    "{t} thr {:.2}/{:.2}/{:.2} s, {:.1} MB",
                    s[0],
                    s[1],
                    s[2],
                    *bytes as f64 / 1e6
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "MAPS: region L0/L1/L2/L3 {} / {} / {} / {} ms, bytes {} / {} / {} / {} kB | tile column inland/coast/sea \
             {} / {} / {} µs (direct fit {} / {} / {}), view {} µs | ground_lod q16/q512/q2048 {} / {} / {} µs | cold start (first chunk / \
             levels 0-2 / all) {} | median (p99), {} regions a level",
            ms(self.region[0]),
            ms(self.region[1]),
            ms(self.region[2]),
            ms(self.region[3]),
            self.bytes[0] / 1000,
            self.bytes[1] / 1000,
            self.bytes[2] / 1000,
            self.bytes[3] / 1000,
            us(self.tile[0]),
            us(self.tile[1]),
            us(self.tile[2]),
            us(self.direct[0]),
            us(self.direct[1]),
            us(self.direct[2]),
            us(self.view),
            us(self.lod[0]),
            us(self.lod[1]),
            us(self.lod[2]),
            cold,
            REGIONS,
        )
    }
}

/// Runs the maps bench on a fresh [`Maps`](cubara_world::map::maps::Maps) of
/// `gen`'s seed, in places of the land field (not the gate's eyes: the maps are
/// not drawn yet).
pub fn maps_run(gen: &WorldGen) -> MapsReport {
    use cubara_world::map::cache::RegionKey;
    use cubara_world::map::maps::{wanted, Maps};
    use cubara_world::map::{REGION_NODES, SPACING};
    let seed = gen.seed();
    let place = |lo: f64, hi: f64, step: f64| {
        Maps::new(seed)
            .land()
            .find_place(lo, hi, step)
            .expect("the seed has such a place")
    };
    let (inland, coast, sea) = (
        place(0.4, 0.9, 8192.0),
        place(0.03, 0.08, 4096.0),
        place(-0.9, -0.3, 8192.0),
    );
    let maps = Maps::new(seed);
    // A region of each map level: distinct ones, parents made first, so what is
    // timed is the region's own climb.
    let mut region = [Spread::of(vec![]); 4];
    for level in 0..4 {
        let size = (REGION_NODES as f64 * SPACING[level]) as i64;
        let (cx, cz) = (
            (inland.0 as i64).div_euclid(size),
            (inland.1 as i64).div_euclid(size),
        );
        let keys: Vec<RegionKey> = (0..REGIONS as i64)
            .map(|k| RegionKey::new(level, cx + k % 5 - 2, cz + k / 5 - 2))
            .collect();
        for k in &keys {
            for p in Maps::parents_of(*k) {
                maps.made(p);
            }
        }
        region[level] = time_each(&keys, |k| maps.made(k));
    }
    let census = maps.census();
    let bytes = [0, 1, 2, 3].map(|l| census[l].1 / census[l].0.max(1));
    // Tiles of 16 x 16 columns, a batch each.
    let tile_cost = |p: (f64, f64), direct: bool| {
        let (x0, z0) = (p.0 as i32, p.1 as i32);
        let timings: Vec<f64> = (0..200)
            .map(|k| {
                let (x, z) = (x0 + (k % 14) * 16, z0 + (k / 14) * 16);
                let started = Instant::now();
                let v = maps.view(3, [x, z], [x + 15, z + 15]);
                let mut sum = 0i64;
                if direct {
                    for dz in 0..16 {
                        for dx in 0..16 {
                            sum += v.ground_fit(x + dx, z + dz) as i64;
                        }
                    }
                } else {
                    let tile = v.tile([x, z], [x + 15, z + 15]);
                    for dz in 0..16 {
                        for dx in 0..16 {
                            sum += tile.ground(x + dx, z + dz) as i64;
                        }
                    }
                }
                std::hint::black_box(sum);
                started.elapsed().as_secs_f64() / 256.0
            })
            .collect();
        Spread::of(timings)
    };
    let tiles = [inland, coast, sea].map(|p| tile_cost(p, false));
    let direct = [inland, coast, sea].map(|p| tile_cost(p, true));
    let view = {
        let (x0, z0) = (inland.0 as i32, inland.1 as i32);
        time_each(&(0..200).collect::<Vec<i32>>(), |k| {
            maps.view(3, [x0 + k * 16, z0], [x0 + k * 16 + 15, z0 + 15])
        })
    };
    let lod = [16, 512, 2048].map(|q| {
        let (x0, z0) = (inland.0 as i32, inland.1 as i32);
        let pts: Vec<(i32, i32)> = (0..400)
            .map(|k| (x0 + (k % 20) * 61, z0 + (k / 20) * 53))
            .collect();
        for &(x, z) in &pts {
            maps.ground_lod(x, z, q);
        }
        time_each(&pts, |(x, z)| maps.ground_lod(x, z, q))
    });
    // Cold start from the inland eye, with 1, 4 and 6 threads.
    let cold = [1usize, 4, 6].map(|threads| {
        let maps = Maps::new(seed);
        let eye = [inland.0, inland.1];
        let w = wanted(eye, [1.0, 0.0], VIEW_REACH);
        let first_chunk = RegionKey::new(
            3,
            (eye[0] as i64).div_euclid(2048),
            (eye[1] as i64).div_euclid(2048),
        );
        let started = Instant::now();
        let marks = std::sync::Mutex::new([f64::NAN; 3]);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while maps.make_next(&w) {
                        let t = started.elapsed().as_secs_f64();
                        let mut m = marks.lock().unwrap();
                        let census = maps.census();
                        if m[0].is_nan()
                            && census[3].0 > 0
                            && maps.ready(
                                [eye[0] as i32, eye[1] as i32],
                                [eye[0] as i32, eye[1] as i32],
                                8,
                            )
                        {
                            m[0] = t;
                        }
                        let lower: usize = w.keys().iter().filter(|k| k.level < 3).count();
                        if m[1].is_nan() && census[0].0 + census[1].0 + census[2].0 >= lower {
                            m[1] = t;
                        }
                    }
                });
            }
        });
        let _ = first_chunk;
        let all = started.elapsed().as_secs_f64();
        let mut m = marks.into_inner().unwrap();
        m[2] = all;
        let bytes: usize = maps.census().iter().map(|c| c.1).sum();
        (threads, m, bytes)
    });
    MapsReport {
        region,
        bytes,
        tile: tiles,
        direct,
        view,
        lod,
        cold,
    }
}

/// What the climate costs (#361): a third line, `CLIMATE:`, after the `MAPS:`
/// one. The climate is not part of a column, a chunk or a patch yet (nothing a
/// frame draws reads it); the water of the maps and the search for a world's
/// start do. So what is timed is the climate itself, around the gate's eyes
/// with the maps they stand on made first:
/// - a lattice region: [`ClimateView::over`](cubara_world::climate::ClimateView::over)
///   of a square the size of a map region of level 2 (16 km, 65 x 65 lattice
///   points), [`CLIMATE_REGIONS`] distinct ones;
/// - one column alone: [`climate`](cubara_world::climate::climate), the call
///   that makes its four lattice points for it (the spawn search's way),
///   [`CLIMATE_COLUMNS`] of them;
/// - a column on a view taken once: [`ClimateView::at`](cubara_world::climate::ClimateView::at),
///   [`BATCHES`] batches of [`BATCH`], each batch timed and divided by `BATCH`.
#[derive(Clone, Debug)]
pub struct ClimateReport {
    pub region: Spread,
    pub column: Spread,
    pub at: Spread,
}

/// Distinct lattice regions timed (five round each eye).
pub const CLIMATE_REGIONS: usize = 20;
/// Columns timed alone.
pub const CLIMATE_COLUMNS: usize = 1_000;
/// The side of a lattice region, in blocks: a map region of level 2.
pub const CLIMATE_REGION: i32 = 64 * cubara_world::climate::LATTICE;

impl ClimateReport {
    pub fn line(&self) -> String {
        format!(
            "CLIMATE: region (65 x 65 points) {:.2} ({:.2}) ms, column alone {:.2} ({:.2}) µs, \
             column on a view {:.1} ({:.1}) ns | median (p99), {} regions, {} columns alone, {} columns on a view",
            self.region.median * 1e3,
            self.region.p99 * 1e3,
            self.column.median * 1e6,
            self.column.p99 * 1e6,
            self.at.median * 1e9,
            self.at.p99 * 1e9,
            CLIMATE_REGIONS,
            CLIMATE_COLUMNS,
            COLUMNS,
        )
    }
}

/// The lattice regions timed round `eyes`: for each eye, the 16 km square it
/// stands in and the four beside it, so no two are the same.
pub fn climate_regions(eyes: &[[f32; 3]; 4]) -> Vec<[i32; 2]> {
    let mut out: Vec<[i32; 2]> = Vec::new();
    for eye in eyes {
        let at = [eye[0], eye[2]].map(|v| (v.floor() as i32).div_euclid(CLIMATE_REGION));
        for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            let mut k = 0;
            // Eyes near each other share squares: walk on along x until free.
            loop {
                let min = [
                    (at[0] + dx + k) * CLIMATE_REGION,
                    (at[1] + dz) * CLIMATE_REGION,
                ];
                if !out.contains(&min) {
                    out.push(min);
                    break;
                }
                k += 2;
            }
        }
    }
    out
}

/// Runs the climate bench on `gen`'s maps around `eyes` (the four gate eyes).
pub fn climate_run(gen: &WorldGen, eyes: &[[f32; 3]; 4]) -> ClimateReport {
    use cubara_world::climate::{climate, ClimateView};
    let maps = gen.maps();
    let regions = climate_regions(eyes);
    let span = |min: [i32; 2]| [min[0] + CLIMATE_REGION - 1, min[1] + CLIMATE_REGION - 1];
    // The maps first (map level 0 and the land field the climate reads): what
    // is timed is the climate, not the regions it waits for.
    for &min in &regions {
        std::hint::black_box(ClimateView::over(maps, min, span(min)));
    }
    let region = time_each(&regions, |min| ClimateView::over(maps, min, span(min)));

    let mut mix = Mix(0xC11A_7E00_0000_0361);
    let columns: Vec<(i32, i32)> = (0..CLIMATE_COLUMNS)
        .map(|k| {
            let eye = eyes[k % 4];
            (
                eye[0] as i32 + mix.within(4096),
                eye[2] as i32 + mix.within(4096),
            )
        })
        .collect();
    for &(x, z) in &columns {
        std::hint::black_box(climate(maps, x, z));
    }
    let column = time_each(&columns, |(x, z)| climate(maps, x, z));

    let min = regions[0];
    let view = ClimateView::over(maps, min, span(min));
    let batches: Vec<[(i32, i32); BATCH]> = (0..BATCHES)
        .map(|_| {
            std::array::from_fn(|_| {
                let half = CLIMATE_REGION / 2 - 1;
                (
                    min[0] + half + mix.within(half),
                    min[1] + half + mix.within(half),
                )
            })
        })
        .collect();
    let per_batch = time_each(&batches, |batch| batch.map(|(x, z)| view.at(x, z)));
    ClimateReport {
        region,
        column,
        at: Spread {
            median: per_batch.median / BATCH as f64,
            p99: per_batch.p99 / BATCH as f64,
        },
    }
}

/// What a chunk wholly in rock costs: a fourth line, `ROCK:`. The chunks of the
/// `WORLDGEN:` line hold the surface, so they say little about what a block of
/// deep rock costs (its ore noise), and most chunks a player digs through are
/// nothing else.
#[derive(Clone, Debug)]
pub struct RockReport {
    pub chunk: Spread,
}

/// The height of the bottom of the chunks of rock timed.
pub const ROCK_Y: i32 = -64;
/// Chunks of rock timed around each eye.
pub const ROCK_CHUNKS_PER_EYE: usize = 100;

impl RockReport {
    pub fn line(&self) -> String {
        format!(
            "ROCK: chunk wholly in rock at y {ROCK_Y} {:.1} ({:.1}) µs | median (p99), {} chunks",
            self.chunk.median * 1e6,
            self.chunk.p99 * 1e6,
            4 * ROCK_CHUNKS_PER_EYE,
        )
    }
}

/// The [`ROCK_CHUNKS_PER_EYE`] chunks at [`ROCK_Y`] nearest `eye` that hold
/// nothing but rock and its ore: no cave, no soil, no water.
pub fn rock_chunks_around(gen: &WorldGen, blocks: TerrainBlocks, eye: [f32; 3]) -> Vec<[i32; 3]> {
    let c = [eye[0], eye[2]].map(|v| (v.floor() as i32).div_euclid(16));
    let rock = |b| blocks.is_solid(b) && ![blocks.grass, blocks.soil].contains(&b);
    nearest_offsets(17 * 17)
        .into_iter()
        .map(|[dx, dz]| [(c[0] + dx) * 16, ROCK_Y, (c[1] + dz) * 16])
        .filter(|&origin| {
            let chunk = gen.generate(origin, 1, blocks);
            (0..16 * 16 * 16).all(|i| rock(chunk.get(i % 16, i / 16 % 16, i / 256)))
        })
        .take(ROCK_CHUNKS_PER_EYE)
        .collect()
}

/// Runs the bench of the rock on `gen` around `eyes` (the four gate eyes).
pub fn rock_run(gen: &WorldGen, blocks: TerrainBlocks, eyes: &[[f32; 3]; 4]) -> RockReport {
    let chunks: Vec<[i32; 3]> = eyes
        .iter()
        .flat_map(|e| rock_chunks_around(gen, blocks, *e))
        .collect();
    assert_eq!(chunks.len(), 4 * ROCK_CHUNKS_PER_EYE, "chunks of rock");
    RockReport {
        chunk: time_each(&chunks, |origin| gen.generate(origin, 1, blocks)),
    }
}

/// What the rock layers cost in the world (`docs/ROCK_LAYERS.md` §7, PR 4): the
/// same chunks and nodes made without them and with them. Printed as a fifth line,
/// `LAYERS:`.
#[derive(Clone, Debug)]
pub struct LayersReport {
    pub places: [LayersCost; LAYERS_OF.len()],
}

/// The mean of a kind of work without the layers and with them, seconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayersCost {
    pub items: usize,
    pub without: f64,
    pub with: f64,
}

/// What is timed: at the four eyes, and across the walls of one giant canyon.
const LAYERS_OF: [&str; 8] = [
    "chunk",
    "node L1",
    "node L2",
    "node L3",
    "canyon chunk",
    "canyon node L1",
    "canyon node L2",
    "canyon node L3",
];
/// Each is timed this many times each way, in turn, and its fastest counts, so that
/// what else the machine does falls on both ways alike.
const LAYERS_ROUNDS: usize = 3;

impl LayersReport {
    pub fn line(&self) -> String {
        let one = |(name, cost): (&str, &LayersCost)| {
            format!(
                "{name} {:.3} -> {:.3} ms ({:.2}x of {})",
                cost.without * 1e3,
                cost.with * 1e3,
                cost.with / cost.without,
                cost.items
            )
        };
        let places: Vec<_> = LAYERS_OF.into_iter().zip(&self.places).map(one).collect();
        format!(
            "LAYERS: without -> with: {} | means of each one's fastest of {LAYERS_ROUNDS}, regions made first",
            places.join(", ")
        )
    }
}

/// Columns along the river of the first giant canyon round the origin whose walls
/// stand high there: its floor, its walls and the land behind them.
fn canyon_columns(maps: &Maps) -> Vec<[i32; 2]> {
    let plans = (0..12).flat_map(|r: i64| {
        let ring = (-r..=r).flat_map(move |a| (-r..=r).map(move |b| (a, b)));
        ring.filter(move |(a, b)| a.abs().max(b.abs()) == r)
    });
    let plan = plans
        .filter_map(|(ci, cj)| maps.canyon_cell(ci, cj))
        .find(|plan| !plan.canyons.is_empty())
        .expect("a canyon near the origin");
    let (canyon, walls) = (&plan.canyons[0], maps.canyon_walls(&plan, 0));
    let floor: Vec<[i32; 2]> = walls
        .pieces()
        .iter()
        .filter(|piece| piece.trunk)
        .map(|piece| walls.points_of(piece)[0])
        .map(|point| [point.x as i32, point.z as i32])
        .filter(|&[x, z]| canyon.lift_at(x, z) >= canyon.lift / 2)
        .collect();
    let along = (0..10).map(|k| floor[k * floor.len() / 10]);
    along
        .flat_map(|[x, z]| [-480, -240, -120, 0, 120, 240, 480].map(|by| [x + by, z]))
        .collect()
}

/// Runs the bench of the layers in the world `seed` around `eyes`.
pub fn layers_run(seed: u64, blocks: TerrainBlocks, eyes: &[[f32; 3]; 4]) -> LayersReport {
    let maps = [Maps::with_canyons, Maps::with_layers].map(|make| make(maps_seed(seed)));
    let canyon = canyon_columns(&maps[0]);
    let gens = maps.map(|maps| WorldGen::with_maps(seed, maps));
    let nearest = nearest_offsets(NODES_PER_EYE);
    let round = eyes.iter().flat_map(|eye| {
        let by = |[dx, dz]: [i32; 2]| [eye[0] as i32 + 64 * dx, eye[2] as i32 + 64 * dz];
        nearest.iter().copied().map(by)
    });
    let columns = [round.collect::<Vec<_>>(), canyon];
    let places = std::array::from_fn(|k| {
        let level = k as u32 % 4;
        let wide = 16 << level;
        let mut cost = LayersCost::default();
        for &[x, z] in &columns[k / 4] {
            let surface = gens[0].surface_height(x, z);
            let origin = [x, surface, z].map(|v| v.div_euclid(wide) * wide);
            let node = NodeKey::new(level, origin.map(|v| v / wide));
            let mut fastest = [f64::MAX; 2];
            for (gen, fastest) in gens.iter().zip(&mut fastest) {
                let (lo, hi) = ([origin[0], origin[2]], [0, 2].map(|a| origin[a] + wide));
                gen.prepare(lo.map(|v| v - 64), hi.map(|v| v + 64), wide / 16);
                for _ in 0..LAYERS_ROUNDS {
                    let started = Instant::now();
                    if level == 0 {
                        std::hint::black_box(gen.generate(origin, 1, blocks));
                    } else {
                        let rows = node.cell_height_blocks();
                        let made = gen.generate_aniso(origin, wide / 16, rows, blocks);
                        std::hint::black_box(made);
                    }
                    *fastest = fastest.min(started.elapsed().as_secs_f64());
                }
            }
            cost.items += 1;
            cost.without += fastest[0];
            cost.with += fastest[1];
        }
        cost.without /= cost.items as f64;
        cost.with /= cost.items as f64;
        cost
    });
    LayersReport { places }
}

/// What the jobs round one eye cost without a wood and with one: `--bench wood`.
#[derive(Clone, Debug)]
pub struct WoodReport {
    /// By kind of job: how many of them, and the seconds of one without and with it.
    pub jobs: Vec<(String, usize, [f64; 2])>,
}

impl WoodReport {
    pub fn line(&self) -> String {
        let job = |(name, n, [off, on]): &(String, usize, [f64; 2])| {
            let more = (on / off - 1.0) * 100.0;
            let [off, on] = [off, on].map(|s| s * 1e3);
            format!("{name} ({n}) {off:.3} > {on:.3} ms ({more:+.0}%)")
        };
        let jobs: Vec<String> = self.jobs.iter().map(job).collect();
        format!(
            "WOOD JOBS: {} | one job without > with, the fastest of {WOOD_ROUNDS} rounds by turns",
            jobs.join(", ")
        )
    }
}

/// Rounds of [`wood_run`], each side once a round: of a side the fastest counts.
pub const WOOD_ROUNDS: usize = 5;
/// Nodes and patches a side of [`wood_run`], round the eye.
const WOOD_NODES: i32 = 5;
const WOOD_PATCHES: i32 = 3;

/// Times what a wood asks of the workers round `eye` (`docs/BIOMES.md` §11), in the
/// game's land without `woods` and with them, one after the other: whole jobs of the levels 0
/// to 3, ground, blocks, light and mesh, over the nodes that hold the surface and the
/// ones over those; and far patches with their trees at quads of 8 to 64 blocks. A round
/// asks all of one kind with the facts of the land not known yet, as a game that streams
/// there does.
pub fn wood_run(eye: [f32; 3], woods: Biomes) -> WoodReport {
    let layer_of = |_: &str| 0;
    let sides = [Biomes::Off, woods].map(|biomes| {
        let structures = crate::biomes::structures(biomes.has_woods());
        let mut registry = cubara_render::load_registry();
        if biomes.has_woods() {
            registry = registry.with_the_leaves_of(&structures);
        }
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(&structures, &registry)
            .with_ores(&crate::game::load_ore_registry(), &registry);
        (crate::biomes::world_of_the_bench(biomes), registry, blocks)
    });
    let (x, z) = (eye[0] as i32, eye[2] as i32);
    let around = |n: i32| (0..n * n).map(move |k| [k % n - n / 2, k / n - n / 2]);
    let mut jobs = Vec::new();
    let mut by_turns = |name: String, n: usize, job: &dyn Fn(usize) -> f64| {
        let mut fastest = [f64::MAX; 2];
        for _ in 0..WOOD_ROUNDS {
            for (side, fastest) in fastest.iter_mut().enumerate() {
                *fastest = fastest.min(job(side) / n as f64);
            }
        }
        jobs.push((name, n, fastest));
    };
    let clocked = |work: &dyn Fn()| {
        let started = Instant::now();
        work();
        started.elapsed().as_secs_f64()
    };
    for level in 0..=3 {
        let wide = 16 << level;
        let nodes: Vec<NodeKey> = around(WOOD_NODES)
            .flat_map(|[dx, dz]| {
                let at = [x + dx * wide, z + dz * wide];
                let y = sides[0].0.column(at[0], at[1]).surface.div_euclid(wide);
                let pos = |up| [at[0].div_euclid(wide), y + up, at[1].div_euclid(wide)];
                [0, 1].map(|up| NodeKey::new(level, pos(up)))
            })
            .collect();
        by_turns(format!("level {level}"), nodes.len(), &|side| {
            let (world, registry, blocks) = &sides[side];
            let (snapshot, land) = (world.snapshot(), FactsCache::new(*blocks, registry));
            // As the game draws them: at rest, so with no parent made beside them.
            clocked(&|| {
                let nodes = nodes.clone();
                let land = Some(&land);
                let made = mesh_nodes_at_rest(&snapshot, registry, &layer_of, nodes, *blocks, land);
                std::hint::black_box(made);
            })
        });
    }
    for level in 3..=6 {
        let middle = PatchKey::containing(level, x.into(), z.into());
        let keys: Vec<PatchKey> = around(WOOD_PATCHES)
            .map(|[dx, dz]| PatchKey::new(level, middle.x + dx, middle.z + dz))
            .collect();
        by_turns(format!("quads of {}", 1 << level), keys.len(), &|side| {
            let (world, _, blocks) = &sides[side];
            let trees = far::WithTrees {
                blocks: *blocks,
                up_to_level: level,
            };
            clocked(&|| {
                for &key in &keys {
                    std::hint::black_box(far::generate_with(world.worldgen(), key, Some(trees)));
                }
            })
        });
    }
    WoodReport { jobs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_line_names_every_measure() {
        let cost = LayersCost {
            items: 7,
            without: 2e-3,
            with: 2.5e-3,
        };
        let line = LayersReport { places: [cost; 8] }.line();
        assert!(line.starts_with("LAYERS: without -> with: chunk 2.000 -> 2.500 ms (1.25x of 7), "));
        for name in LAYERS_OF {
            assert!(line.contains(&format!("{name} 2.000 ->")), "{line}");
        }
    }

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
    fn twenty_distinct_climate_regions_are_timed() {
        let regions = climate_regions(&recorded_eyes());
        let mut unique = regions.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), CLIMATE_REGIONS, "each region once");
        assert_eq!(regions.len(), CLIMATE_REGIONS);
        // Each is a whole region of map level 2, on its grid.
        for [x, z] in regions {
            assert_eq!([x, z].map(|v| v.rem_euclid(CLIMATE_REGION)), [0, 0]);
        }
    }

    #[test]
    fn the_climate_line_names_every_measure() {
        let line = ClimateReport {
            region: Spread {
                median: 0.004,
                p99: 0.005,
            },
            column: Spread {
                median: 2e-5,
                p99: 3e-5,
            },
            at: Spread {
                median: 6e-9,
                p99: 7e-9,
            },
        }
        .line();
        assert!(
            line.starts_with(
                "CLIMATE: region (65 x 65 points) 4.00 (5.00) ms, column alone 20.00 (30.00) µs, \
                 column on a view 6.0 (7.0) ns"
            ),
            "{line}"
        );
    }

    #[test]
    fn the_rock_line_names_its_measure() {
        let chunk = Spread {
            median: 8e-5,
            p99: 9e-5,
        };
        assert_eq!(
            RockReport { chunk }.line(),
            "ROCK: chunk wholly in rock at y -64 80.0 (90.0) µs | median (p99), 400 chunks"
        );
    }

    /// Every chunk of rock timed is there once, and holds rock alone.
    #[test]
    fn what_is_timed_as_rock_is_rock() {
        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_ores(&crate::game::load_ore_registry(), &registry);
        let gen = WorldGen::new(crate::bench::GATE_SEED);
        let mut ore = 0;
        for eye in recorded_eyes() {
            let mut chunks = rock_chunks_around(&gen, blocks, eye);
            for &origin in &chunks {
                let chunk = gen.generate(origin, 1, blocks);
                for i in 0..16 * 16 * 16 {
                    let block = chunk.get(i % 16, i / 16 % 16, i / 256);
                    assert!(blocks.is_solid(block), "{origin:?}");
                    assert!(![blocks.grass, blocks.soil].contains(&block), "{origin:?}");
                    ore += usize::from(block != blocks.stone);
                }
            }
            chunks.sort_unstable();
            chunks.dedup();
            assert_eq!(chunks.len(), ROCK_CHUNKS_PER_EYE);
        }
        assert!(ore > 0, "no ore: its noise is what the line is for");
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

    /// **What a mesh job costs, and how many columns it reads one at a time**
    /// (the cold start of the new world, `--ignored --nocapture`): per node
    /// level, over eight nodes round the spawn eye, the milliseconds of
    /// `build_node` and the single-column reads and fits it makes.
    #[test]
    #[ignore = "a measurement; prints its table"]
    fn what_a_node_job_reads_one_column_at_a_time() {
        use cubara_voxel::ChunkCoord;
        let registry = cubara_render::load_registry();
        let blocks = cubara_world::TerrainBlocks::from_registry(&registry);
        let textures: Vec<String> = registry
            .texture_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let layer_of = |name: &str| textures.iter().position(|t| t == name).unwrap() as u32;
        let world = cubara_world::World::new();
        let snap = world.snapshot();
        let maps = world.maps().clone();
        maps.follow([0.0, 0.0], [0.0, 0.0], 30_000.0);
        let eye = ChunkCoord::new(0, 48, 0);
        let all =
            cubara_world::node::desired_nodes_3d(eye, 2, cubara_world::node::DEFAULT_RING_SCHEDULE);
        for level in 0..=5u32 {
            let mut of: Vec<NodeKey> = all.iter().copied().filter(|n| n.level == level).collect();
            let step = (of.len() / 8).max(1);
            of = of.into_iter().step_by(step).take(8).collect();
            let mut built = 0;
            let (mut singles, mut ms) = (0u64, 0.0f64);
            for n in &of {
                snap.prepare_node(*n);
                let before = maps.single_reads();
                let t = Instant::now();
                let b = cubara_world::mesh::build_node(&snap, &registry, &layer_of, *n, blocks);
                ms += t.elapsed().as_secs_f64() * 1e3;
                singles += maps.single_reads() - before;
                built += usize::from(b.geometry.is_some());
            }
            let k = of.len().max(1) as f64;
            eprintln!(
                "NODE L{level}: {} nodes ({built} with ground), {:.1} ms and {:.0} single reads a node",
                of.len(),
                ms / k,
                singles as f64 / k
            );
        }
    }

    /// **What a far patch reads**, per level (`--ignored --nocapture`): the
    /// milliseconds of `far::generate`, and the single-column reads, views
    /// opened and regions in the cache it takes, after the regions of its area
    /// are made.
    #[test]
    #[ignore = "a measurement; prints its table"]
    fn what_a_far_patch_reads() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let maps = gen.maps().clone();
        let eyes = [[0.0f32, 773.0, 0.0]];
        for level in [3u32, 6, 9, 12] {
            let keys = patches_at(level, &eyes);
            let keys: Vec<PatchKey> = keys.into_iter().take(4).collect();
            let (mut ms, mut singles, mut views, mut regions) = (0.0, 0u64, 0u64, 0usize);
            for k in &keys {
                far::prepare(&gen, *k);
                let (s0, v0) = (maps.single_reads(), maps.views_opened());
                let r0: usize = maps.census().iter().map(|c| c.0).sum();
                let t = Instant::now();
                far::generate_with(&gen, *k, None);
                ms += t.elapsed().as_secs_f64() * 1e3;
                singles += maps.single_reads() - s0;
                views += maps.views_opened() - v0;
                regions += maps.census().iter().map(|c| c.0).sum::<usize>() - r0;
            }
            let n = keys.len() as f64;
            eprintln!(
                "PATCH L{level}: {:.1} ms, {:.0} single reads, {:.1} views, {:.1} regions made a patch",
                ms / n,
                singles as f64 / n,
                views as f64 / n,
                regions as f64 / n
            );
        }
    }

    /// What one `ground_lod` sample costs at each map level, on the regular grid
    /// a far patch samples (`--ignored --nocapture`).
    #[test]
    #[ignore = "a measurement; prints its table"]
    fn what_one_far_sample_costs() {
        use cubara_world::map::maps::{lod_level, Maps};
        let maps = Maps::new(0x005E_ED00_00C0_FFEE);
        for q in [8i32, 64, 512, 4096] {
            let side = 256;
            let step = (q / 4).max(1);
            let (min, max) = (
                [-60_000, -60_000],
                [-60_000 + side * step, -60_000 + side * step],
            );
            maps.prepare(min, max, q);
            let view = maps.view_lod(q, min, max);
            let t = Instant::now();
            let mut sum = 0i64;
            for j in 0..side {
                for i in 0..side {
                    sum += i64::from(view.ground_lod(min[0] + i * step, min[1] + j * step));
                }
            }
            let ns = t.elapsed().as_secs_f64() * 1e9 / f64::from(side * side);
            let t = Instant::now();
            for j in 0..side {
                for i in 0..side {
                    sum += i64::from(view.ground_fit(min[0] + i * step, min[1] + j * step));
                }
            }
            let fit = t.elapsed().as_secs_f64() * 1e9 / f64::from(side * side);
            let t = Instant::now();
            for j in 0..side {
                for i in 0..side {
                    sum += maps
                        .land_field(f64::from(min[0] + i * step), f64::from(min[1] + j * step))
                        .0 as i64;
                }
            }
            let land = t.elapsed().as_secs_f64() * 1e9 / f64::from(side * side);
            eprintln!(
                "SAMPLE q {q} (map level {}): {ns:.0} ns a sample with the rise, {fit:.0} ns the fit alone, {land:.0} ns the land field alone ({sum})",
                lod_level(q)
            );
        }
    }

    /// A loop of L6 patches for a profiler to watch (`--ignored`).
    #[test]
    #[ignore = "a profiler target"]
    fn l6_patches_for_a_profiler() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let key = patches_at(9, &[[0.0, 773.0, 0.0]])[0];
        far::prepare(&gen, key);
        let t = Instant::now();
        while t.elapsed().as_secs() < 12 {
            far::generate_with(&gen, key, None);
        }
    }
}
