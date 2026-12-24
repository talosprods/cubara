//! The properties of the water in the blocks (issue #354, gate item 2's voxel half):
//! what a player would see if they failed, asked of the real columns and the real
//! chunks over the game's own maps.
//!
//! **Places by a rule, never by coordinates**, so that they hold on another world
//! version: the first rivers of a seed in a fixed order, the lakes by their size, the
//! basins by theirs. Each test says what it was seen red with in the pull request.

use super::hydro::{Hydro, Near, PiecePoint};
use super::map::basin::Basin;
use super::map::cache::RegionKey;
use super::map::lakes::Lake;
use super::map::maps::Maps;
use super::{maps_seed, places, TerrainBlocks, WorldGen, SEA_LEVEL};
use cubara_voxel::{BlockId, Chunk};

/// The seeds the tests look at.
const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn blocks() -> TerrainBlocks {
    TerrainBlocks {
        oak: None,
        ores: super::OreSet::EMPTY,
        grass: BlockId(1),
        soil: BlockId(2),
        stone: BlockId(3),
        rock: TerrainBlocks::plain_rock(BlockId(3)),
        ore: TerrainBlocks::plain_rock(BlockId(3)),
        plant: BlockId::AIR,
        water: BlockId(u16::MAX),
        moving_water: TerrainBlocks::STILL_WATER,
    }
}

/// The water a seed has near its origin, found by rule.
struct Found {
    /// Wet runs of river lines, downstream, in the order the squares round the
    /// origin are walked (a ring of 1,024-block squares at a time).
    rivers: Vec<Vec<PiecePoint>>,
    /// The lakes that hold water, the widest first.
    lakes: Vec<Lake>,
}

fn found(gen: &WorldGen, rings_out: i32) -> Found {
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let (mut rivers, mut lakes) = (Vec::new(), Vec::<Lake>::new());
    let mut seen: Vec<(u8, i64, i64, u8)> = Vec::new();
    for (x, z) in places::rings(1024, rings_out) {
        hydro.near_area(
            [f64::from(x), f64::from(z)],
            [f64::from(x + 1024), f64::from(z + 1024)],
            0,
            &mut near,
        );
        for l in near.lakes() {
            if !l.dry && !lakes.iter().any(|m| m.id == l.id) {
                lakes.push(*l);
            }
        }
        for (piece, pts) in near.pieces() {
            let key = (piece.level, piece.gx, piece.gz, piece.arm);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let mut run: Vec<PiecePoint> = Vec::new();
            for p in pts {
                if p.state == 1 {
                    run.push(*p);
                } else {
                    if run.len() >= 8 {
                        rivers.push(std::mem::take(&mut run));
                    }
                    run.clear();
                }
            }
            if run.len() >= 8 {
                rivers.push(run);
            }
        }
    }
    lakes.sort_by(|a, b| b.r.total_cmp(&a.r).then(a.id.cmp(&b.id)));
    Found { rivers, lakes }
}

/// Points along a run of a river's line every `every` blocks, downstream:
/// `(x, z, bed in blocks over the sea)`.
fn along(run: &[PiecePoint], every: f64) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    let mut carry = 0.0;
    for w in run.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        let mut t = carry;
        while t < len {
            let f = t / len;
            out.push((
                a.x + f * (b.x - a.x),
                a.z + f * (b.z - a.z),
                (f64::from(a.bed) + f * f64::from(b.bed - a.bed)) / 256.0,
            ));
            t += every;
        }
        carry = t - len;
    }
    out
}

/// The points of a lake's shore, found by marching out from its middle along
/// `n` rays.
fn shore(l: &Lake, n: usize) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for k in 0..n {
        let a = k as f64 / n as f64 * std::f64::consts::TAU;
        let at = |t: f64| (l.x + t * a.cos(), l.z + t * a.sin());
        let (mut lo, mut hi) = (0.0, l.r * 4.0);
        let inside = |t: f64| {
            let (x, z) = at(t);
            l.sdf(x, z) < 0.0
        };
        if !inside(0.0) || inside(hi) {
            continue;
        }
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if inside(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (x, z) = at(lo);
        out.push((x.floor() as i32, z.floor() as i32));
    }
    out
}

/// A basin of the maps, with its water level (1/256 block over the sea) if it holds
/// any, and the box of blocks its nodes lie in.
struct Pan {
    basin: Basin,
    level: Option<i64>,
    min: [i32; 2],
    max: [i32; 2],
}

impl Pan {
    fn area(&self) -> i64 {
        i64::from(self.max[0] - self.min[0]) * i64::from(self.max[1] - self.min[1])
    }
}

/// The basins of the regions of map level 0 round the origin, by id.
fn pans(gen: &WorldGen) -> Vec<Pan> {
    let sp0 = super::map::SPACING[0];
    let mut all: Vec<Pan> = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for b in gen.maps().made(RegionKey::new(0, rx, rz)).ground.basins() {
                if b.bounds[0] > b.bounds[2] || all.iter().any(|w| w.basin.id == b.id) {
                    continue;
                }
                let f = |v: i64, d: i64| ((v + d) as f64 * sp0) as i32;
                all.push(Pan {
                    basin: *b,
                    level: gen.maps().basin_level(b),
                    min: [f(b.bounds[0], 0), f(b.bounds[1], 0)],
                    max: [f(b.bounds[2], 1), f(b.bounds[3], 1)],
                });
            }
        }
    }
    all.sort_by_key(|p| (std::cmp::Reverse(p.area()), p.basin.id));
    all
}

/// Columns on the edge of a basin's water: wet ones with a dry one a grid step
/// beside them, on a grid of about 160 steps across the basin's box.
fn pan_shore(gen: &WorldGen, p: &Pan) -> Vec<(i32, i32)> {
    let side = (p.max[0] - p.min[0]).max(p.max[1] - p.min[1]);
    let step = (side / 160).max(32);
    let wet = |x: i32, z: i32| gen.column(x, z).water_top.is_some();
    let mut out = Vec::new();
    let mut z = p.min[1];
    while z <= p.max[1] {
        let mut x = p.min[0];
        while x <= p.max[0] {
            if wet(x, z)
                && [(step, 0), (-step, 0), (0, step), (0, -step)]
                    .iter()
                    .any(|&(dx, dz)| !wet(x + dx, z + dz))
            {
                out.push((x, z));
            }
            x += step;
        }
        z += step;
    }
    out
}

/// `n` of `points`, evenly spread, in order.
fn spread<T: Copy>(points: &[T], n: usize) -> Vec<T> {
    if points.len() <= n {
        return points.to_vec();
    }
    (0..n).map(|k| points[k * points.len() / n]).collect()
}

/// The chunk columns of the places, without repeats, in order.
fn chunk_columns(points: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for &(x, z) in points {
        let c = (x.div_euclid(16), z.div_euclid(16));
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Places `(x, z)` on the first rivers of a seed: along its wet runs.
fn river_places(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let f = found(gen, 3);
    let all: Vec<(i32, i32)> = f
        .rivers
        .iter()
        .flat_map(|run| along(run, 8.0))
        .map(|(x, z, _)| (x.floor() as i32, z.floor() as i32))
        .collect();
    spread(&all, n)
}

/// The lakes that hold water of a seed: those of the first rings of squares round
/// the origin and those of map level 0 (the big ones), widest first.
fn wet_lakes(gen: &WorldGen) -> Vec<Lake> {
    let mut lakes = found(gen, 3).lakes;
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in gen.maps().made(RegionKey::new(0, rx, rz)).lakes.iter() {
                if !l.dry && !lakes.iter().any(|m| m.id == l.id) {
                    lakes.push(*l);
                }
            }
        }
    }
    lakes.sort_by(|a, b| b.r.total_cmp(&a.r).then(a.id.cmp(&b.id)));
    lakes
}

/// Places on the shores of the three widest lakes of a seed that hold water.
fn lake_places(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let all: Vec<(i32, i32)> = wet_lakes(gen)
        .iter()
        .take(3)
        .flat_map(|l| shore(l, n))
        .collect();
    spread(&all, n * 3)
}

/// Places on the shore of the biggest closed basin that holds water.
fn basin_places(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let t = std::time::Instant::now();
    let all = pans(gen);
    eprintln!("basins: {} in {:?}", all.len(), t.elapsed());
    let shore = all
        .iter()
        .find(|p| p.level.is_some())
        .map(|p| pan_shore(gen, p))
        .unwrap_or_default();
    eprintln!("basin shore: {} points in {:?}", shore.len(), t.elapsed());
    spread(&shore, n)
}

/// The rows of chunks (`y / 16`) that hold the water round a place: from 15 blocks under
/// the highest water within a few blocks of it to the row above.
fn rows_of_water(gen: &WorldGen, x: i32, z: i32) -> Option<std::ops::RangeInclusive<i32>> {
    let top = (-8..=8)
        .step_by(4)
        .flat_map(|dz| (-8..=8).step_by(4).map(move |dx| (dx, dz)))
        .filter_map(|(dx, dz)| gen.column(x + dx, z + dz).water_top)
        .max()?;
    Some((top - 15).div_euclid(16)..=(top + 1).div_euclid(16))
}

/// What a walk over chunks counted.
#[derive(Default, Debug)]
struct Seen {
    chunks: u32,
    water: u64,
    flooded: u64,
    sealed: u64,
    steps: u64,
}

/// **The wall check**: in the chunk at `(cx, cy, cz)`, every cell of water has solid ground
/// or water at its four horizontal neighbours and under it, and above it unless it is
/// the water's top; but for the riser of a step of a river's surface, one block, the
/// face of its top cell over the next column's lower water (#354 decision 3). No drop
/// is recorded in the world yet (decision 5, not built), so none is excepted.
fn assert_no_water_wall(gen: &WorldGen, seed: u64, [cx, cy, cz]: [i32; 3], seen: &mut Seen) {
    let blocks = blocks();
    let origin = [cx * 16, cy * 16, cz * 16];
    let chunk = gen.generate(origin, 1, blocks);
    seen.chunks += 1;
    for k in 0..Chunk::SIZE.pow(3) {
        let (lx, ly, lz) = (k % 16, k / 16 % 16, k / 256);
        let block = chunk.get(lx, ly, lz);
        let (x, y, z) = (
            origin[0] + lx as i32,
            origin[1] + ly as i32,
            origin[2] + lz as i32,
        );
        let (surface, _) = gen.surface_cover(x, z);
        if blocks.is_solid(block) && y <= surface && gen.cave_at(x, y, z) {
            seen.sealed += 1;
        }
        if block != blocks.water {
            continue;
        }
        seen.water += 1;
        seen.flooded += (y <= surface) as u64;
        let own = gen.column(x, z);
        let top = own.water_top.expect("water in a wet column");
        assert!(y <= top, "({x}, {y}, {z}): water over its column's top");
        let closed = |p: [i32; 3]| gen.terrain_block_at(p[0], p[1], p[2], blocks).is_some();
        let a_step = |p: [i32; 3]| {
            let next = gen.column(p[0], p[2]);
            y == top && own.flow != 0 && next.flow != 0 && next.water_top == Some(top - 1)
        };
        for (d, p) in [
            [x + 1, y, z],
            [x - 1, y, z],
            [x, y, z + 1],
            [x, y, z - 1],
            [x, y - 1, z],
        ]
        .into_iter()
        .enumerate()
        {
            if !closed(p) && d < 4 && a_step(p) {
                seen.steps += 1;
                continue;
            }
            assert!(
                closed(p),
                "seed {seed}: water at ({x}, {y}, {z}) faces air at {p:?} (side {d}), \
                 its column {own:?}, the other {:?}",
                gen.column(p[0], p[2])
            );
        }
        assert!(
            y == top || closed([x, y + 1, z]),
            "seed {seed}: air over water at ({x}, {y}, {z}) under its top {top}"
        );
    }
}

/// Walk the chunks round `places` of the seeds: the rows that hold the water.
fn walls_along(places: impl Fn(&WorldGen) -> Vec<(i32, i32)>, what: &str) {
    let mut seen = Seen::default();
    for seed in SEEDS {
        let gen = WorldGen::new(seed);
        let list = places(&gen);
        eprintln!("{what}, seed {seed}: {} places", list.len());
        for (cx, cz) in chunk_columns(&list) {
            let Some(rows) = rows_of_water(&gen, cx * 16 + 8, cz * 16 + 8) else {
                continue;
            };
            for cy in rows {
                assert_no_water_wall(&gen, seed, [cx, cy, cz], &mut seen);
            }
        }
    }
    println!("{what}: {seen:?}");
    assert!(seen.chunks >= 20, "{what}: {} chunks", seen.chunks);
    assert!(seen.water >= 500, "{what}: {} water cells", seen.water);
}

/// **Water never faces air below its top, along rivers** and not only at the coasts
/// (issue #354 done-when; `no_generated_water_faces_air_below_its_top` has the
/// coasts): chunks along the first rivers of three seeds, the rows that hold the
/// water. The one exception is the riser of a step of a block. A wall of water shows
/// as a sheet of water hanging over the land.
#[test]
fn no_river_water_faces_air_below_its_top() {
    walls_along(|gen| river_places(gen, 60), "rivers");
}

/// The same round the shores of the three widest lakes that hold water.
#[test]
fn no_lake_water_faces_air_below_its_top() {
    walls_along(|gen| lake_places(gen, 20), "lakes");
}

/// The same round the shore of the biggest closed basin that holds water.
#[test]
fn no_basin_water_faces_air_below_its_top() {
    walls_along(|gen| basin_places(gen, 60), "basins");
}

/// The wet runs of river lines of a seed, as the columns they stand on, downstream.
fn river_runs(gen: &WorldGen, runs: usize) -> Vec<Vec<(f64, f64, f64)>> {
    found(gen, 2)
        .rivers
        .iter()
        .take(runs)
        .map(|run| along(run, 4.0))
        .collect()
}

/// **River water never rises downstream** (issue #354 done-when): along the first rivers
/// of three seeds, sampled every 4 blocks on the columns (the line's own, as it lies in
/// the blocks), the level of the water, in sixteenths of a block, of a column that is a
/// river's never lies over that of the one upstream of it. A river that ran uphill would
/// show as water climbing a slope.
#[test]
fn river_water_never_rises_downstream() {
    let (mut samples, mut wet) = (0u32, 0u32);
    for seed in SEEDS {
        let gen = WorldGen::new(seed);
        for (r, run) in river_runs(&gen, 40).iter().enumerate() {
            let mut last: Option<(i32, i32, i32, f64, f64)> = None;
            for &(x, z, _) in run {
                let (bx, bz) = (x.floor() as i32, z.floor() as i32);
                let c = gen.column(bx, bz);
                samples += 1;
                let Some(top) = c.water_top else { continue };
                if c.flow == 0 {
                    continue;
                }
                wet += 1;
                let level = top * 16 + i32::from(c.fill16);
                if let Some((was, wx, wz, _, _)) = last {
                    assert!(
                        level <= was,
                        "seed {seed}, river {r}: the water rises from {was}/16 at ({wx}, {wz}) \
                         to {level}/16 at ({bx}, {bz}) downstream"
                    );
                }
                last = Some((level, bx, bz, x, z));
            }
        }
    }
    println!("{samples} samples, {wet} on a river's water");
    assert!(wet >= 300, "{wet} river columns: too few to tell");
}

/// **The ground never stands above a river's bed** (issue #354 done-when): on every
/// column of a river's line, sampled every 4 blocks over the first rivers of three
/// seeds, the surface block is not over the block of the bed the line holds there.
#[test]
fn the_ground_never_stands_above_a_river_bed() {
    let (mut samples, mut worst) = (0u32, i32::MIN);
    for seed in SEEDS {
        let gen = WorldGen::new(seed);
        for (r, run) in river_runs(&gen, 40).iter().enumerate() {
            for &(x, z, bed) in run {
                let (bx, bz) = (x.floor() as i32, z.floor() as i32);
                let c = gen.column(bx, bz);
                samples += 1;
                let over = c.surface - (SEA_LEVEL + bed.ceil() as i32);
                worst = worst.max(over);
                assert!(
                    over <= 0,
                    "seed {seed}, river {r}: the ground at ({x:.2}, {z:.2}) is {over} over the \
                     bed {bed:.3} (surface {})",
                    c.surface
                );
            }
        }
    }
    println!("{samples} samples, the ground at most {worst} over the bed");
    assert!(samples >= 300, "{samples} samples: too few to tell");
}

/// **A chunk is the same with a cold cache and a warm one** (gate item 2, the voxel
/// half): 200 chunks on channels and at lake shores, made by a generator that has
/// made nothing, by one that first made 200 chunks 50 km away, and by one whose
/// cache keeps a handful of regions and was warmed there as well (so that it has
/// evicted and made again what it gave): bit for bit the same chunks.
#[test]
fn a_chunk_is_the_same_with_a_cold_cache_and_a_warm_one() {
    const SEED: u64 = 1000;
    let cold = WorldGen::new(SEED);
    // Chunks on channels and at shores, with the rows that hold the water.
    let mut spots: Vec<[i32; 3]> = Vec::new();
    for (list, n) in [
        (river_places(&cold, 400), 110),
        (lake_places(&cold, 60), 70),
        (basin_places(&cold, 40), 20),
    ] {
        for (cx, cz) in chunk_columns(&list).into_iter().take(n) {
            if let Some(rows) = rows_of_water(&cold, cx * 16 + 8, cz * 16 + 8) {
                spots.push([cx, *rows.end() - 1, cz]);
            }
        }
    }
    assert!(
        spots.len() >= 150,
        "{} chunks on channels and shores",
        spots.len()
    );
    spots.truncate(200);
    let make = |gen: &WorldGen, at: &[[i32; 3]]| -> Vec<Chunk> {
        at.iter()
            .map(|&[cx, cy, cz]| gen.generate([cx * 16, cy * 16, cz * 16], 1, blocks()))
            .collect()
    };
    // The same chunks, 50 km away to the east and to the south, are what warms.
    let far: Vec<[i32; 3]> = spots
        .iter()
        .enumerate()
        .map(|(k, &[cx, cy, cz])| {
            if k % 2 == 0 {
                [cx + 3125, cy, cz]
            } else {
                [cx, cy, cz + 3125]
            }
        })
        .collect();
    let first = make(&cold, &spots);
    let warm = WorldGen::new(SEED);
    make(&warm, &far);
    let second = make(&warm, &spots);
    let keeping = WorldGen::with_maps(
        SEED,
        Maps::for_the_game_keeping(maps_seed(SEED), [4, 4, 5, 5]),
    );
    make(&keeping, &far);
    let third = make(&keeping, &spots);
    let mut water = 0u64;
    for (k, at) in spots.iter().enumerate() {
        water += (0..Chunk::SIZE.pow(3))
            .filter(|&i| first[k].get(i % 16, i / 16 % 16, i / 256) == blocks().water)
            .count() as u64;
        assert!(first[k] == second[k], "chunk {at:?}: cold and warm differ");
        assert!(
            first[k] == third[k],
            "chunk {at:?}: cold and a small warm cache differ"
        );
    }
    println!("{} chunks, {water} water cells", spots.len());
    assert!(
        water >= 10_000,
        "{water} water cells in the chunks: too few"
    );
}

/// Compare the apron of the chunk at `a`, which holds the columns of the neighbour at
/// `b` (one chunk beside it), with the neighbour's own: the ground and the column
/// record, from a tile of each as the chunks read them and from the lone column. The
/// count of columns compared.
fn same_border(gen: &WorldGen, a: (i32, i32), b: (i32, i32)) -> u32 {
    let tile =
        |c: (i32, i32)| gen.tiled([c.0 * 16 - 1, c.1 * 16 - 1], [c.0 * 16 + 16, c.1 * 16 + 16]);
    let (ta, tb) = (tile(a), tile(b));
    let mut compared = 0;
    for (from, to, c) in [(&ta, &tb, b), (&tb, &ta, a)] {
        for z in c.1 * 16..c.1 * 16 + 16 {
            for x in c.0 * 16..c.0 * 16 + 16 {
                // Only the columns of `c` that the other chunk's apron holds.
                let (o, _) = if c == b { (a, b) } else { (b, a) };
                if (x < o.0 * 16 - 1 || x > o.0 * 16 + 16)
                    || (z < o.1 * 16 - 1 || z > o.1 * 16 + 16)
                {
                    continue;
                }
                let own = to.ground_at(x, z);
                assert_eq!(
                    from.ground_at(x, z),
                    own,
                    "ground at ({x}, {z}), {a:?} {b:?}"
                );
                assert_eq!(from.column(x, z), to.column(x, z), "column ({x}, {z})");
                assert_eq!(gen.column(x, z), to.column(x, z), "lone column ({x}, {z})");
                compared += 1;
            }
        }
    }
    compared
}

/// Pairs of chunks that lie side by side on channels and at lake shores: each place's
/// chunk with the one east of it and the one south of it.
fn pairs(gen: &WorldGen, n: usize) -> Vec<((i32, i32), (i32, i32))> {
    let mut out = Vec::new();
    for list in [
        river_places(gen, n * 4),
        lake_places(gen, n),
        basin_places(gen, n),
    ] {
        for (cx, cz) in chunk_columns(&list) {
            out.push(((cx, cz), (cx + 1, cz)));
            out.push(((cx, cz), (cx, cz + 1)));
        }
    }
    out
}

fn borders_of(pairs_wanted: usize) {
    let mut done = 0;
    let mut compared = 0u32;
    'seeds: for seed in SEEDS {
        let gen = WorldGen::new(seed);
        for (a, b) in pairs(&gen, pairs_wanted / 2 / SEEDS.len() / 3 + 1) {
            compared += same_border(&gen, a, b);
            done += 1;
            if done >= pairs_wanted {
                break 'seeds;
            }
        }
    }
    println!("{done} pairs, {compared} columns compared");
    assert!(done >= pairs_wanted, "{done} pairs");
}

/// **Neighbouring chunks have identical borders** (gate item 2, the voxel half):
/// chunk pairs on channels and at lakes; each chunk's apron columns (the ring of
/// columns beside it that its seal reads) are the neighbour's own columns, in the
/// ground and in the column record, whether read from the tile of either chunk or
/// alone.
#[test]
fn neighbouring_chunks_have_identical_borders() {
    borders_of(200);
}

/// The full gate count of [`neighbouring_chunks_have_identical_borders`]: 1,000 pairs.
#[test]
#[ignore = "the 1,000 pairs of the gate, by hand: cargo test --release -p cubara-world --lib the_full_thousand -- --ignored"]
fn the_full_thousand_pairs_have_identical_borders() {
    borders_of(1000);
}
