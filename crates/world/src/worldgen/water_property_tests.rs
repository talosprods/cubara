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
        // A ray out to the n-th point of a square's rim (no trigonometry in here).
        let q = k as f64 / n as f64 * 4.0;
        let f = q.fract() * 2.0 - 1.0;
        let (dx, dz) = match q as u32 {
            0 => (1.0, f),
            1 => (-f, 1.0),
            2 => (-1.0, -f),
            _ => (f, -1.0),
        };
        let at = |t: f64| (l.x + t * dx, l.z + t * dz);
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

/// A basin of the maps and the box of blocks its nodes lie in.
struct Pan {
    basin: Basin,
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
                    min: [f(b.bounds[0], 0), f(b.bounds[1], 0)],
                    max: [f(b.bounds[2], 1), f(b.bounds[3], 1)],
                });
            }
        }
    }
    all.sort_by_key(|p| (std::cmp::Reverse(p.area()), p.basin.id));
    all
}

/// The water level (1/256 block over the sea) of a basin if it holds any.
fn level_of(gen: &WorldGen, p: &Pan) -> Option<i64> {
    gen.maps().basin_level(&p.basin)
}

/// Columns on the edge of a basin's water: where a grid of about 48 steps across the
/// basin's box has a wet column beside a dry one, the wet column of the pair a
/// bisection finds next to its dry one.
fn pan_shore(gen: &WorldGen, p: &Pan) -> Vec<(i32, i32)> {
    let side = (p.max[0] - p.min[0]).max(p.max[1] - p.min[1]);
    let step = (side / 48).max(32);
    let wet = |x: i32, z: i32| gen.column(x, z).water_top.is_some();
    let row = |z: i32| -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        let mut x = p.min[0];
        while x <= p.max[0] {
            if wet(x, z) {
                if let Some(&(dx, dz)) = [(step, 0), (-step, 0), (0, step), (0, -step)]
                    .iter()
                    .find(|&&(dx, dz)| !wet(x + dx, z + dz))
                {
                    let ((mut ax, mut az), (mut bx, mut bz)) = ((x, z), (x + dx, z + dz));
                    while (ax - bx).abs() + (az - bz).abs() > 1 {
                        let (mx, mz) = ((ax + bx).div_euclid(2), (az + bz).div_euclid(2));
                        if wet(mx, mz) {
                            (ax, az) = (mx, mz);
                        } else {
                            (bx, bz) = (mx, mz);
                        }
                    }
                    out.push((ax, az));
                }
            }
            x += step;
        }
        out
    };
    // The rows are worked out side by side (the columns are the slow part) and joined
    // in order, so the result is the same as one after the other.
    let mut zs = Vec::new();
    let mut z = p.min[1];
    while z <= p.max[1] {
        zs.push(z);
        z += step;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut rows: Vec<Vec<(i32, i32)>> = vec![Vec::new(); zs.len()];
    std::thread::scope(|sc| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                sc.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= zs.len() {
                            return mine;
                        }
                        mine.push((i, row(zs[i])));
                    }
                })
            })
            .collect();
        for w in workers {
            for (i, r) in w.join().expect("a row") {
                rows[i] = r;
            }
        }
    });
    rows.into_iter().flatten().collect()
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
    let at = |run: &Vec<PiecePoint>, every: f64| -> Vec<(i32, i32)> {
        along(run, every)
            .into_iter()
            .map(|(x, z, _)| (x.floor() as i32, z.floor() as i32))
            .collect()
    };
    // The first ten rivers, every 16 blocks; then the others, spread.
    let mut out: Vec<(i32, i32)> = f.rivers.iter().take(10).flat_map(|r| at(r, 16.0)).collect();
    let rest: Vec<(i32, i32)> = f.rivers.iter().skip(10).flat_map(|r| at(r, 8.0)).collect();
    out.extend(spread(&rest, n));
    out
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

/// Places on the shores of the three widest and the three highest lakes of a seed that
/// hold water.
fn lake_places(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let lakes = wet_lakes(gen);
    let mut high: Vec<Lake> = lakes.clone();
    high.sort_by_key(|l| (std::cmp::Reverse(super::hydro::lake_top(l)), l.id));
    let mut all: Vec<(i32, i32)> = Vec::new();
    for l in lakes.iter().take(3).chain(high.iter().take(3)) {
        all.extend(shore(l, n));
    }
    spread(&all, n * 6)
}

/// Places on the shore of the biggest closed basin that holds water; those with a river
/// within 300 blocks (its mouths) first, the others after.
fn basin_places(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let all = pans(gen);
    let shore = all
        .iter()
        .find(|p| level_of(gen, p).is_some())
        .map(|p| pan_shore(gen, p))
        .unwrap_or_default();
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let (mut mouths, mut rest) = (Vec::new(), Vec::new());
    for &(x, z) in &shore {
        let river = hydro
            .nearest_river(f64::from(x), f64::from(z), 300.0, &mut near)
            .is_some();
        if river {
            mouths.push((x, z));
        } else {
            rest.push((x, z));
        }
    }
    eprintln!(
        "basin shore: {} points, {} by a river",
        shore.len(),
        mouths.len()
    );
    mouths.extend(rest);
    mouths.truncate(n);
    mouths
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
    walls(gen, seed, [cx, cy, cz], seen, true);
}

/// The walk of [`assert_no_water_wall`], counting; it asks for no wall when `check` is false.
fn walls(gen: &WorldGen, seed: u64, [cx, cy, cz]: [i32; 3], seen: &mut Seen, check: bool) {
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
        if !check {
            continue;
        }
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
#[ignore = "fault A: waterfall not built (running water), seed 1000 (182, 630, 52)"]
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
/// half): 120 chunks on channels and at lake shores, made by a generator that has
/// made nothing, by one that first made the first of them 50 km away, and by one whose
/// cache keeps a handful of regions and was warmed there as well (so that it has
/// evicted and made again what it gave): bit for bit the same chunks.
#[test]
fn a_chunk_is_the_same_with_a_cold_cache_and_a_warm_one() {
    const SEED: u64 = 1000;
    // The places are found by a generator of their own, so that `cold` has made nothing.
    let finder = WorldGen::new(SEED);
    // Chunks on channels and at shores, with the rows that hold the water.
    let mut spots: Vec<[i32; 3]> = Vec::new();
    for (list, n) in [
        (river_places(&finder, 400), 70),
        (lake_places(&finder, 60), 45),
        (basin_places(&finder, 40), 30),
    ] {
        for (cx, cz) in chunk_columns(&list).into_iter().take(n) {
            if let Some(rows) = rows_of_water(&finder, cx * 16 + 8, cz * 16 + 8) {
                spots.push([cx, *rows.end() - 1, cz]);
            }
        }
    }
    assert!(
        spots.len() >= 100,
        "{} chunks on channels and shores",
        spots.len()
    );
    spots.truncate(120);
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
    let cold = WorldGen::new(SEED);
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
    assert!(water >= 5_000, "{water} water cells in the chunks: too few");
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

/// A column inside a lake's outline where the column record says still water stands at the
/// lake's top: the deepest on a grid of a sixteenth of its radius. Still, because a river
/// runs on at that level, a block deep, through a lake that a canyon's lift took.
fn lake_water_column(gen: &WorldGen, l: &Lake) -> Option<(i32, i32, i32)> {
    let top = SEA_LEVEL + super::hydro::lake_top(l)?.div_euclid(256);
    let step = ((l.r / 16.0) as i32).max(1);
    let mut best: Option<(i32, i32, i32)> = None;
    for k in -8..=8 {
        for j in -8..=8 {
            let (x, z) = (l.x as i32 + k * step, l.z as i32 + j * step);
            if l.sdf(f64::from(x), f64::from(z)) > -20.0 {
                continue;
            }
            let c = gen.column(x, z);
            let deep = top - c.surface;
            let still = c.water_top == Some(top) && c.flow == 0;
            if still && best.is_none_or(|(deepest, _, _)| deep > deepest) {
                best = Some((deep, x, z));
            }
        }
    }
    best.map(|(_, x, z)| (x, z, top))
}

/// **Water stands where the column says, a mountain lake** (issue #354 done-when): the
/// highest lake that holds water, of three seeds and the lakes of map level 0, lies
/// well over the sea. Where its column says water, the chunk holds water up to the
/// column's top and air above it; the generator's bound on water lets the chunk be
/// asked at all; and the chunks round its shore have caves beside the lake sealed (ground
/// where a cave would open into the lake). (Walls of water at a river's mouth are the
/// lake test's.)
#[test]
fn a_mountain_lake_holds_water_and_seals_the_caves_beside_it() {
    let gens = SEEDS.map(|seed| (seed, WorldGen::new(seed)));
    let mut all: Vec<(i32, u64, Lake)> = Vec::new();
    for (seed, gen) in &gens {
        for l in wet_lakes(gen) {
            if let Some(top) = super::hydro::lake_top(&l) {
                all.push((top.div_euclid(256), *seed, l));
            }
        }
    }
    all.sort_by_key(|&(top, seed, l)| (std::cmp::Reverse(top), seed, l.id));
    let blocks = blocks();
    // From the highest lake down, until their shores held enough to tell.
    let mut seen = Seen::default();
    let mut lakes = 0;
    for (over_sea, seed, lake) in all.into_iter().take(12) {
        let gen = &gens.iter().find(|(s, _)| *s == seed).expect("its seed").1;
        // (A lake under a canyon's lift holds none: the highest of these seeds is one.)
        let Some((x, z, top)) = lake_water_column(gen, &lake) else {
            continue;
        };
        lakes += 1;
        println!(
            "seed {seed}: a lake of radius {:.0}, its water {over_sea} blocks over the sea",
            lake.r
        );
        assert!(over_sea >= 50, "a high lake is {over_sea} over the sea");
        let [cx, cz] = [x.div_euclid(16), z.div_euclid(16)];
        let tile = gen.tiled([cx * 16 - 1, cz * 16 - 1], [cx * 16 + 16, cz * 16 + 16]);
        assert!(
            tile.water_bound() >= top,
            "the bound on water ({}) is under the lake's water {top}",
            tile.water_bound()
        );
        let cell = |y: i32| {
            let chunk = gen.generate([cx * 16, y.div_euclid(16) * 16, cz * 16], 1, blocks);
            chunk.get(
                x.rem_euclid(16) as usize,
                y.rem_euclid(16) as usize,
                z.rem_euclid(16) as usize,
            )
        };
        // Water from its floor up to its top, however deep it is there, ground under it
        // and air over it.
        let floor = gen.column(x, z).surface;
        assert!(top - floor >= 2, "{} deep at its deepest", top - floor);
        for y in floor + 1..=top {
            assert_eq!(
                cell(y),
                blocks.water,
                "({x}, {y}, {z}) in a lake of top {top}"
            );
        }
        assert_eq!(cell(top + 1), BlockId::AIR, "air over it");
        assert!(
            ![blocks.water, BlockId::AIR].contains(&cell(floor)),
            "ground under it"
        );
        // The shore.
        for (sx, sz) in chunk_columns(&shore(&lake, 48)) {
            let Some(rows) = rows_of_water(gen, sx * 16 + 8, sz * 16 + 8) else {
                continue;
            };
            for cy in rows {
                walls(gen, seed, [sx, cy, sz], &mut seen, false);
            }
        }
        if seen.water >= 500 && seen.sealed >= 1 {
            break;
        }
    }
    eprintln!("{lakes} lakes, their shores: {seen:?}");
    assert!(
        seen.water >= 500,
        "{} water cells at the shores",
        seen.water
    );
    assert!(
        seen.sealed >= 1,
        "no cave cell beside a lake was sealed: nothing tested"
    );
}

/// The basin of the seed with the lowest dry floor under the sea: `(floor column,
/// surface)`.
fn deepest_dry_floor(gen: &WorldGen) -> Option<(i32, i32, i32)> {
    let mut best: Option<(i32, i32, i32)> = None;
    for p in pans(gen).iter().take(10) {
        if level_of(gen, p).is_some() {
            continue;
        }
        let side = (p.max[0] - p.min[0]).max(p.max[1] - p.min[1]);
        let step = (side / 16).max(32);
        eprintln!("a basin of side {side}, dry");
        let mut z = p.min[1];
        while z <= p.max[1] {
            let mut x = p.min[0];
            while x <= p.max[0] {
                let c = gen.column(x, z);
                if c.surface < SEA_LEVEL - 30
                    && best.is_none_or(|(_, _, s)| c.surface < s)
                    && gen.maps().ground(x, z) < 0
                {
                    best = Some((x, z, c.surface));
                }
                x += step;
            }
            z += step;
        }
    }
    best
}

/// **Water stands where the column says, a dry basin under the sea** (issue #354
/// done-when; §12.6: below the sea's level is not the same as under water): a closed
/// basin that holds no water, whose floor lies well under the sea's level, has none in
/// its voxels: the column says no water, and the chunks from its floor up to the sea's
/// level are ground and air. Found by rule, the lowest floor of the dry basins of three
/// seeds.
#[test]
#[ignore = "no dry floor under the sea found by rule within 30 s: the basins are far from the origin and each column costs ms (needs a cheaper dry-basin map)"]
fn a_dry_basin_floor_under_the_sea_holds_no_water() {
    let mut best: Option<(u64, i32, i32, i32)> = None;
    for seed in SEEDS {
        if let Some((x, z, s)) = deepest_dry_floor(&WorldGen::new(seed)) {
            if best.is_none_or(|(_, _, _, bs)| s < bs) {
                best = Some((seed, x, z, s));
            }
        }
    }
    let (seed, x, z, surface) = best.expect("a dry basin with its floor under the sea");
    println!("seed {seed}: a dry floor at ({x}, {z}), surface {surface}, sea {SEA_LEVEL}");
    let gen = WorldGen::new(seed);
    let blocks = blocks();
    let (mut air, mut ground) = (0u32, 0u32);
    for dz in [0, 5, 11] {
        for dx in [0, 5, 11] {
            let (x, z) = (x + dx, z + dz);
            let c = gen.column(x, z);
            assert_eq!(c.water_top, None, "({x}, {z}): the column says water");
            let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
            for cy in (c.surface - 8).div_euclid(16)..=(SEA_LEVEL + 1).div_euclid(16) {
                let chunk = gen.generate([cx * 16, cy * 16, cz * 16], 1, blocks);
                let (lx, lz) = (x.rem_euclid(16) as usize, z.rem_euclid(16) as usize);
                for ly in 0..16 {
                    let b = chunk.get(lx, ly, lz);
                    assert_ne!(
                        b,
                        blocks.water,
                        "water at ({x}, {}, {z})",
                        cy * 16 + ly as i32
                    );
                    let y = cy * 16 + ly as i32;
                    if y > c.surface && y <= SEA_LEVEL {
                        air += (b == BlockId::AIR) as u32;
                    } else if y <= c.surface - 8 {
                        ground += blocks.is_solid(b) as u32;
                    }
                }
            }
        }
    }
    println!("{air} cells of air between the floor and the sea's level, {ground} of ground");
    assert!(air >= 100, "{air} cells of air over the floors: too few");
}

// ---- still water beside a river (faults B and C) ----

/// Still water (flow 0, not the sea) within a few blocks of a river column at `(x, z)`:
/// `(still_top, river_top)` of the widest step, if both are there.
fn meeting(gen: &WorldGen, x: i32, z: i32) -> Option<(i32, i32)> {
    let c = gen.column(x, z);
    let river_top = (c.flow != 0).then_some(c.water_top).flatten()?;
    let mut best: Option<(i32, i32)> = None;
    for r in [1, 2, 4] {
        for (dx, dz) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, 1),
            (1, -1),
            (-1, -1),
        ] {
            let o = gen.column(x + dx * r, z + dz * r);
            if let (0, Some(t)) = (o.flow, o.water_top) {
                if t != SEA_LEVEL
                    && best.map_or(true, |b| (t - river_top).abs() > (b.0 - b.1).abs())
                {
                    best = Some((t, river_top));
                }
            }
        }
    }
    best
}

/// Meetings round one shore point: river points within 160 blocks, every 6 blocks.
fn meetings_at(
    gen: &WorldGen,
    hydro: &Hydro,
    near: &mut Near,
    (sx, sz): (i32, i32),
) -> Vec<(i32, i32, i32, i32)> {
    hydro.near_into(f64::from(sx), f64::from(sz), 160.0, 0, near);
    let mut out = Vec::new();
    for (_, pts) in near.pieces() {
        let mut run: Vec<PiecePoint> = Vec::new();
        let mut runs = Vec::new();
        for p in pts {
            if p.state == 1 {
                run.push(*p);
            } else if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
        for r in runs {
            for (x, z, _) in along(&r, 6.0) {
                let (x, z) = (x.floor() as i32, z.floor() as i32);
                if (x - sx).abs() > 160 || (z - sz).abs() > 160 {
                    continue;
                }
                if let Some((s, r)) = meeting(gen, x, z) {
                    out.push((x, z, s, r));
                }
            }
        }
    }
    out
}

/// All meetings round the shore points, in parallel; then clustered within 64 blocks
/// (the widest step of a cluster kept). Returns `(x, z, still_top, river_top)` per place.
fn places_of_meeting(gen: &WorldGen, shores: &[(i32, i32)]) -> Vec<(i32, i32, i32, i32)> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut all: Vec<(i32, i32, i32, i32)> = Vec::new();
    std::thread::scope(|sc| {
        let ws: Vec<_> = (0..8)
            .map(|_| {
                sc.spawn(|| {
                    let hydro = Hydro::new(gen.maps().clone());
                    let mut near = Near::default();
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= shores.len() {
                            return mine;
                        }
                        mine.extend(meetings_at(gen, &hydro, &mut near, shores[i]));
                    }
                })
            })
            .collect();
        for w in ws {
            all.extend(w.join().expect("a worker"));
        }
    });
    all.sort_by_key(|m| (m.0, m.1));
    all.dedup();
    all.sort_by_key(|m| (std::cmp::Reverse((m.2 - m.3).abs()), m.0, m.1));
    let mut places: Vec<(i32, i32, i32, i32)> = Vec::new();
    for m in all {
        if !places
            .iter()
            .any(|p| (p.0 - m.0).abs() <= 64 && (p.1 - m.1).abs() <= 64)
        {
            places.push(m);
        }
    }
    places
}

/// A place where still water and a river meet: `(x, z, still top, river top)`.
type Meeting = (i32, i32, i32, i32);

/// The meetings that are a fault: still water and a river two blocks apart or more.
fn faults(places: &[Meeting]) -> Vec<Meeting> {
    places
        .iter()
        .copied()
        .filter(|p| (p.2 - p.3).abs() > 1)
        .collect()
}

/// What a square holds: the places where a lake's water meets a river and where a
/// basin's does, and its lakes that hold water as `[lakes, with water at the middle,
/// with a shore point that is not the lake's water, such shore points, shore points]`.
struct Square {
    lakes: Vec<Meeting>,
    basins: Vec<Meeting>,
    census: [usize; 5],
}

/// **The counter** (issue #354, faults B and C): the square of `half` blocks each way
/// round `c`, the shores of its lakes that hold water and of its basins' water, and
/// every river within 160 blocks of them.
fn square(gen: &WorldGen, pan_list: &[Pan], c: [i32; 2], half: i32) -> Square {
    let hydro = Hydro::new(gen.maps().clone());
    let (x0, z0, x1, z1) = (c[0] - half, c[1] - half, c[0] + half, c[1] + half);
    let inside = |&(x, z): &(i32, i32)| x >= x0 && x < x1 && z >= z0 && z < z1;
    let mut lakes: Vec<Lake> = Vec::new();
    let mut near = Near::default();
    for z in (z0..z1).step_by(4096) {
        for x in (x0..x1).step_by(4096) {
            hydro.lakes_area(
                [f64::from(x), f64::from(z)],
                [f64::from(x + 4096), f64::from(z + 4096)],
                0,
                &mut near,
            );
            for l in near.lakes() {
                if !l.dry && !lakes.iter().any(|m| m.id == l.id) {
                    lakes.push(*l);
                }
            }
        }
    }
    let t0 = std::time::Instant::now();
    let (mut lshore, mut census) = (Vec::new(), [0usize; 5]);
    for l in &lakes {
        let mut pts = shore(l, ((l.r / 40.0) as usize).clamp(24, 160));
        pts.retain(inside);
        if pts.is_empty() {
            continue;
        }
        let top = super::hydro::lake_top(l).map(|t| t.div_euclid(256));
        let holds = |x: i32, z: i32| {
            let c = gen.column(x, z);
            c.flow == 0 && c.water_top.is_some() && c.water_top >= top
        };
        // (A shore point of a lake that another, higher lake covers is that lake's.)
        let drawn_in = pts.iter().filter(|p| !holds(p.0, p.1)).count();
        census[0] += 1;
        census[1] += usize::from(holds(l.x.floor() as i32, l.z.floor() as i32));
        census[2] += usize::from(drawn_in > 0);
        census[3] += drawn_in;
        census[4] += pts.len();
        lshore.extend(pts);
    }
    eprintln!("lakes' shores: {:.1} s", t0.elapsed().as_secs_f64());
    let mut bshore = Vec::new();
    for p in pan_list
        .iter()
        .filter(|p| p.min[0] < x1 && p.max[0] > x0 && p.min[1] < z1 && p.max[1] > z0)
    {
        // The part of the basin's box that lies in the square.
        let part = Pan {
            basin: p.basin,
            min: [p.min[0].max(x0), p.min[1].max(z0)],
            max: [p.max[0].min(x1), p.max[1].min(z1)],
        };
        bshore.extend(pan_shore(gen, &part));
    }
    bshore.retain(inside);
    eprintln!("basins' shores: {:.1} s", t0.elapsed().as_secs_f64());
    Square {
        lakes: places_of_meeting(gen, &lshore),
        basins: places_of_meeting(gen, &bshore),
        census,
    }
}

/// The basins of a seed that hold water, the biggest first.
fn wet_pans(gen: &WorldGen) -> Vec<Pan> {
    pans(gen)
        .into_iter()
        .filter(|p| level_of(gen, p).is_some())
        .collect()
}

fn report(what: &str, seed: u64, km2: f64, places: &[Meeting]) {
    let faults = faults(places);
    let worst = faults
        .iter()
        .max_by_key(|p| ((p.2 - p.3).abs(), -p.0, -p.1));
    println!(
        "RESULT {what} seed {seed}: {} meetings, {} faults ({} still-over-river, {} still-under), \
         {:.3} faults per 1000 km2 (area {km2:.0} km2); worst {:?}",
        places.len(),
        faults.len(),
        faults.iter().filter(|p| p.2 > p.3).count(),
        faults.iter().filter(|p| p.2 < p.3).count(),
        faults.len() as f64 / km2 * 1000.0,
        worst.map(|p| format!(
            "step {} at ({}, {}) still {} river {}",
            (p.2 - p.3).abs(),
            p.0,
            p.1,
            p.2,
            p.3
        )),
    );
    for p in &faults {
        println!(
            "FAULT {what} seed {seed} at ({}, {}) still {} river {}",
            p.0, p.1, p.2, p.3
        );
    }
}

/// The widest meeting of still water and a river within 120 blocks of `(x, z)`, and
/// how many columns of still water over the sea stand there (every other column).
fn widest_meeting(gen: &WorldGen, x: i32, z: i32) -> (Option<Meeting>, usize) {
    let (mut best, mut still): (Option<Meeting>, usize) = (None, 0);
    for dz in (-120..=120).step_by(2) {
        for dx in (-120..=120).step_by(2) {
            let c = gen.column(x + dx, z + dz);
            still += usize::from(c.flow == 0 && c.water_top.is_some_and(|t| t != SEA_LEVEL));
            if let Some((s, r)) = meeting(gen, x + dx, z + dz) {
                if best.is_none_or(|b| (s - r).abs() > (b.2 - b.3).abs()) {
                    best = Some((x + dx, z + dz, s, r));
                }
            }
        }
    }
    (best, still)
}

/// **Still water never stands two blocks or more over or under a river beside it**
/// (issue #354, faults B and C; §12.32): in the square of 24 km round the middle of
/// the biggest basin of seed 2000 that holds water, and in the square round the basin
/// and the lakes of seed 3000 where fault B was found, no column of still water lies
/// within four columns of a river's water at a level two blocks off its own. Before
/// the rule: a lake stood up to 14 blocks over a river along its shore (seed 2000) and
/// a basin 8 over the river that had run into it (seed 3000). A fault shows as a wall
/// of water beside a river. `the_still_water_beside_rivers_measured` has the squares
/// of 64 km.
#[test]
fn no_still_water_stands_two_blocks_off_a_river_beside_it() {
    for (seed, centre, least) in [(2000u64, None, 8), (3000, Some([469_000, -904_000]), 8)] {
        let gen = WorldGen::new(seed);
        let t0 = std::time::Instant::now();
        let pan_list = wet_pans(&gen);
        eprintln!("the basins: {:.1} s", t0.elapsed().as_secs_f64());
        let c = centre.unwrap_or_else(|| {
            let p = pan_list.first().expect("a basin that holds water");
            [(p.min[0] + p.max[0]) / 2, (p.min[1] + p.max[1]) / 2]
        });
        let sq = square(&gen, &pan_list, c, STEPS_HALF);
        let km2 = f64::from(2 * STEPS_HALF).powi(2) / 1.0e6;
        report("LAKES", seed, km2, &sq.lakes);
        report("BASINS", seed, km2, &sq.basins);
        println!("seed {seed}: the lakes {:?}, {:.1} s", sq.census, t0.elapsed().as_secs_f64());
        let all: Vec<Meeting> = sq.lakes.iter().chain(&sq.basins).copied().collect();
        assert!(
            all.len() >= least,
            "seed {seed}: only {} places where still water meets a river",
            all.len()
        );
        assert!(
            sq.census[0] >= 5 && sq.census[1] == sq.census[0],
            "seed {seed}: a lake lost its water: {:?}",
            sq.census
        );
        let bad = faults(&all);
        assert!(
            bad.is_empty(),
            "seed {seed}: still water two blocks or more off the river beside it at {} of {} \
             places, such as {:?} (x, z, still, river)",
            bad.len(),
            all.len(),
            bad.first()
        );
    }
}

/// Half the side of the squares the suite's test counts, blocks.
const STEPS_HALF: i32 = 12_000;

/// **The two places the faults were found at, by name** (issue #354): fault B2, a basin's
/// water 8 blocks over the river in it (seed 3000, still water at 121 against the river at
/// 113), and fault C, a lake 52 blocks over the river that leaves it, on the west side of a
/// cliff (seed 2000, 216 against 164). Within 120 blocks of each no still water stands two
/// blocks off a river beside it, and the still water is still there.
#[test]
fn the_basin_of_fault_b2_and_the_lake_of_fault_c_stand_behind_a_bank() {
    for (name, seed, x, z) in [
        ("B2", 3000u64, 469_031, -905_888),
        ("C", 2000, -534_323, 1_451_220),
    ] {
        let gen = WorldGen::new(seed);
        let (best, still) = widest_meeting(&gen, x, z);
        println!("{name}, seed {seed} ({x}, {z}): the widest meeting {best:?}, {still} columns of still water");
        assert!(still >= 200, "{name}: only {still} columns of still water");
        assert!(
            best.is_none_or(|b| (b.2 - b.3).abs() < 2),
            "{name}, seed {seed}: still water and a river {best:?} (x, z, still, river)"
        );
    }
}

/// The counter over squares of 64 km, by hand: round the origin and round the biggest
/// basin that holds water of every seed, and round fault B of seed 3000. `SEEDS`,
/// `HALF` and `CENTRE` (x,z) choose others.
#[test]
#[ignore = "a measurement, minutes: cargo test --release -p cubara-world --lib the_still_water_beside_rivers_measured -- --ignored --nocapture"]
fn the_still_water_beside_rivers_measured() {
    let half: i32 = std::env::var("HALF")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(32_000);
    let seeds: Vec<u64> = std::env::var("SEEDS")
        .map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect())
        .unwrap_or_else(|_| SEEDS.to_vec());
    for seed in seeds {
        let gen = WorldGen::new(seed);
        let pan_list = wet_pans(&gen);
        let mut areas: Vec<(&str, [i32; 2])> = vec![("origin", [0, 0])];
        if let Some(p) = pan_list.first() {
            areas.push((
                "biggest-basin",
                [(p.min[0] + p.max[0]) / 2, (p.min[1] + p.max[1]) / 2],
            ));
        }
        if seed == 3000 {
            areas.push(("fault-b", [467_000, -898_000]));
        }
        if let Ok(v) = std::env::var("CENTRE") {
            let v: Vec<i32> = v.split(',').filter_map(|t| t.parse().ok()).collect();
            areas = vec![("site", [v[0], v[1]])];
        }
        for (name, c) in areas {
            let t0 = std::time::Instant::now();
            let km2 = f64::from(2 * half).powi(2) / 1.0e6;
            let sq = square(&gen, &pan_list, c, half);
            report(&format!("{name} LAKES"), seed, km2, &sq.lakes);
            report(&format!("{name} BASINS"), seed, km2, &sq.basins);
            println!(
                "CENSUS {name} seed {seed} round {c:?}: lakes {}, with water at the middle {}, \
                 with a shore point drawn in {} ({} of {} shore points); {:.0} s",
                sq.census[0],
                sq.census[1],
                sq.census[2],
                sq.census[3],
                sq.census[4],
                t0.elapsed().as_secs_f64()
            );
        }
    }
}
