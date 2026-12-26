//! The tests of wet ground (`docs/BIOMES.md` §15, step 6): what the water beside a column
//! makes of its land.

use std::path::PathBuf;
use std::sync::Arc;

use cubara_voxel::{BlockRegistry, Chunk, ChunkCoord};

use super::biome::{BiomeId, Surfaces};
use super::climate::Climate;
use super::hydro::{segment_distance, Hydro, Near, PiecePoint};
use super::map::lakes::SPRING_LEVEL;
use super::map::node::wet_state;
use super::places::is_desert_air;
use super::{places, ChunkCells, WorldGen, GROUND_DIRECTIONS, SEA_LEVEL};

fn world(seed: u64) -> WorldGen {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let surfaces = Surfaces::load(&assets, &blocks).expect("surfaces");
    WorldGen::new(seed).with_biomes(Arc::new(surfaces))
}

fn named(gen: &WorldGen, name: &str) -> BiomeId {
    let surfaces = gen.surfaces().expect("a world with biomes");
    surfaces
        .named(name)
        .unwrap_or_else(|| panic!("no biome {name}"))
}

fn climate(gen: &WorldGen, [x, z]: [i32; 2]) -> Climate {
    gen.maps().climate_square(x, z).at(x, z)
}

/// A place by a river through a desert: the points of all lines round it, and one of them.
struct Reach {
    lines: Vec<Vec<PiecePoint>>,
    at: [i32; 2],
}

/// The first `n` places on river lines of `state` that run through a desert, at most two in a square of
/// 2,048 blocks.
fn rivers_in_the_desert(gen: &WorldGen, state: u8, n: usize) -> Vec<Reach> {
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut found = Vec::new();
    for [x, z] in places::squares_with_a_climate(gen, 60, is_desert_air) {
        if found.len() >= n {
            break;
        }
        let corner = [x, z].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        // (A bed that has lost its water is a good deal narrower than the river was.)
        let least = if state == wet_state::WET { 3.0 } else { 1.0 };
        let points: Vec<PiecePoint> = (near.pieces())
            .flat_map(|(_, pts)| pts.iter().copied())
            .filter(|p| p.state == state && p.half_width >= least)
            .collect();
        for p in points.iter().step_by(points.len().div_ceil(2).max(1)) {
            let at = [p.x, p.z].map(|v| v as i32);
            let (from, to) = (
                at.map(|v| f64::from(v - 300)),
                at.map(|v| f64::from(v + 300)),
            );
            hydro.near_area(from, to, 0, &mut near);
            let lines = near.pieces().map(|(_, pts)| pts.to_vec()).collect();
            found.push(Reach { lines, at });
        }
    }
    found
}

impl Reach {
    /// How far the edge of the nearest line of `state` is from a column, and how high its
    /// water stands or stood.
    fn nearest(&self, state: u8, [x, z]: [i32; 2]) -> (f64, f64) {
        let at = [x, z].map(f64::from);
        (self.lines.iter())
            .flat_map(|line| line.windows(2))
            .filter(|w| w[1].state == state)
            .map(|w| {
                let d = segment_distance(at, [w[0].x, w[0].z], [w[1].x, w[1].z]);
                (d - f64::from(w[1].half_width), f64::from(w[1].bed) / 256.0)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((f64::MAX, 0.0))
    }
}

/// The columns within `half` of a place, every `step`th.
fn round([x, z]: [i32; 2], half: i32, step: usize) -> impl Iterator<Item = [i32; 2]> {
    let line = move || (-half..=half).step_by(step);
    line().flat_map(move |dz| line().map(move |dx| [x + dx, z + dz]))
}

/// **The green follows the water, not the map**: beside a river through a desert the low
/// ground is green, and as soon as the land stands well over the water it is sand again,
/// however near.
#[test]
fn the_strip_stops_where_the_land_rises() {
    let gen = world(crate::DEFAULT_SEED);
    let desert = named(&gen, "cubara:desert");
    let grass = gen.surfaces().unwrap().all()[0].top;
    let (mut green, mut low, mut sand, mut high) = (0, 0, 0, 0);
    for reach in rivers_in_the_desert(&gen, wet_state::WET, 24) {
        let half = 96;
        let tile = gen.tiled(
            reach.at.map(|v| v - half - 2),
            reach.at.map(|v| v + half + 2),
        );
        for at @ [x, z] in round(reach.at, half, 6) {
            let c = tile.column(x, z);
            let (off, level) = reach.nearest(wet_state::WET, at);
            if c.water_top.is_some() || !is_desert_air(&climate(&gen, at)) {
                continue;
            }
            let up = f64::from(c.surface - SEA_LEVEL) - level;
            let land = tile.biome_at(x, z).unwrap();
            if up < 1.0 && (0.0..12.0).contains(&off) {
                low += 1;
                let top = gen.surfaces().unwrap();
                green += u32::from(top.get(top.of_biome(land)).top == grass);
            }
            // (A block of slack: the level is that of the line's next point.)
            if up > 12.0 && off < 64.0 {
                high += 1;
                sand += u32::from(land == desert);
            }
        }
    }
    println!("{green} of {low} low columns by the water green, {sand} of {high} high ones sand");
    assert!(low > 200 && high > 200, "too little of either to tell");
    assert!(
        green * 10 >= low * 9,
        "{green} of {low} columns at the water are green"
    );
    assert_eq!(sand, high, "green high over the water");
}

/// A river that has lost its water leaves a bed, and nothing grows along it.
#[test]
fn a_dry_bed_wets_nothing() {
    let gen = world(crate::DEFAULT_SEED);
    let desert = named(&gen, "cubara:desert");
    let mut asked = 0;
    for reach in rivers_in_the_desert(&gen, wet_state::DRY, 30) {
        for at @ [x, z] in round(reach.at, 24, 6) {
            // (A pond with a spring, or a river that still runs, may lie near by.)
            let wetted = gen.with_soaks(x, z, |soaks| soaks.may_wet(x, z));
            let near = reach.nearest(wet_state::WET, at).0 < 260.0;
            if near || !is_desert_air(&climate(&gen, at)) {
                continue;
            }
            assert!(!wetted || a_pond_near(&gen, at), "a dry bed wets {at:?}");
            if !wetted {
                asked += 1;
                assert_eq!(gen.biome_at(x, z), Some(desert), "at {at:?}, by a dry bed");
            }
        }
    }
    assert!(asked > 300, "only {asked} columns by a dry bed");
}

/// Whether a lake that holds water lies within reach of a column.
fn a_pond_near(gen: &WorldGen, at: [i32; 2]) -> bool {
    let mut near = Near::default();
    let (from, to) = (
        at.map(|v| f64::from(v) - 300.0),
        at.map(|v| f64::from(v) + 300.0),
    );
    Hydro::new(gen.maps().clone()).lakes_area(from, to, 0, &mut near);
    near.lakes().iter().any(|l| !l.dry)
}

/// **In a desert water is far, but not too far** (§9.1): of nine places in ten an oasis or a
/// river lies within 10 km, and there are places where none does. It sets
/// [`SPRING`](super::climate::SPRING).
#[test]
fn a_desert_has_water_within_ten_km_nine_times_in_ten() {
    const FAR: f64 = 10_000.0;
    let worlds: Vec<(usize, usize, Vec<i32>)> = std::thread::scope(|s| {
        let worlds: Vec<_> = (0..8)
            .map(|w| {
                s.spawn(move || {
                    let gen = world(if w == 0 {
                        crate::DEFAULT_SEED
                    } else {
                        w * 1000 + 7
                    });
                    let hydro = Hydro::new(gen.maps().clone());
                    let mut near = Near::default();
                    let (mut within, mut asked, mut km) = (0, 0, Vec::new());
                    // Every eleventh square: places kilometres apart.
                    let squares =
                        places::squares_with_a_climate(&gen, 64, |c| c.t_sl > 1700 && c.wet < 150);
                    for at in squares.step_by(11).take(16) {
                        let at = at.map(|v| f64::from(v + 1024));
                        let (from, to) = (at.map(|v| v - FAR), at.map(|v| v + FAR));
                        // (Rivers of 8 blocks wide and more: nobody drinks a trickle dry.)
                        hydro.near_area(from, to, 256, &mut near);
                        let mut nearest = f64::MAX;
                        let mut meet = |x: f64, z: f64| {
                            let [dx, dz] = [x - at[0], z - at[1]];
                            nearest = nearest.min((dx * dx + dz * dz).sqrt());
                        };
                        let wet = |p: &&PiecePoint| p.state == wet_state::WET;
                        (near.pieces())
                            .flat_map(|(_, pts)| pts)
                            .filter(wet)
                            .for_each(|p| meet(p.x, p.z));
                        hydro.lakes_area(from, to, 64, &mut near);
                        near.lakes()
                            .iter()
                            .filter(|l| !l.dry)
                            .for_each(|l| meet(l.x, l.z));
                        asked += 1;
                        within += usize::from(nearest <= FAR);
                        km.push((nearest / 1000.0).min(99.0) as i32);
                    }
                    (within, asked, km)
                })
            })
            .collect();
        worlds.into_iter().map(|w| w.join().unwrap()).collect()
    });
    for (within, asked, km) in &worlds {
        println!("{within} of {asked} within 10 km: {km:?}");
    }
    let (within, asked) = worlds.iter().fold((0, 0), |(a, b), w| (a + w.0, b + w.1));
    println!("in all {within} of {asked}");
    assert!(asked >= 60, "too little desert to tell: {asked} places");
    assert!(
        within * 100 >= asked * 85,
        "{within} of {asked} within 10 km: too dry"
    );
    assert!(
        within * 100 <= asked * 99,
        "{within} of {asked} within 10 km: water everywhere"
    );
}

/// An oasis is a pond of the maps with its own place and level, and green round it.
#[test]
fn an_oasis_is_a_pond_with_green_round_it() {
    let gen = world(crate::DEFAULT_SEED);
    let hydro = Hydro::new(gen.maps().clone());
    let (mut near, mut seen) = (Near::default(), 0);
    let desert = named(&gen, "cubara:desert");
    for [x, z] in places::squares_with_a_climate(&gen, 60, is_desert_air) {
        let corner = [x, z].map(f64::from);
        hydro.lakes_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        let ponds: Vec<_> = near
            .lakes()
            .iter()
            .filter(|l| !l.dry && l.level == SPRING_LEVEL)
            .copied()
            .collect();
        for l in ponds {
            let at = [l.x, l.z].map(|v| v as i32);
            if !is_desert_air(&climate(&gen, at)) || (gen.column(at[0], at[1]).water_top).is_none()
            {
                continue;
            }
            let lands = |far: i32| {
                let ring = [
                    (1, 0),
                    (0, 1),
                    (-1, 0),
                    (0, -1),
                    (1, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                ];
                let at = ring.map(|(a, b)| [at[0] + a * far, at[1] + b * far]);
                at.map(|[x, z]| gen.biome_at(x, z) != Some(desert))
            };
            // Green within a few steps of the water, and desert again a few hundred off.
            assert!(
                lands(l.r as i32).iter().filter(|g| **g).count() >= 6,
                "sand by {l:?}"
            );
            seen += 1;
        }
        if seen >= 6 {
            break;
        }
    }
    assert!(seen >= 3, "only {seen} oases");
}

/// **A swamp's pools** stand level and are closed all round: beside a pool's water lies ground
/// at least as high or water that stands as high.
#[test]
fn a_swamps_pools_are_level_and_closed() {
    let gen = world(crate::DEFAULT_SEED);
    let swamp = named(&gen, "cubara:swamp");
    let at = places::in_land(&gen, |biome| biome == swamp).expect("a swamp");
    let tile = gen
        .tiled(at.map(|v| v - 130), at.map(|v| v + 130))
        .remembering();
    let (mut pools, mut land) = (0, 0);
    for [x, z] in round(at, 128, 1) {
        let own = tile.ground_at(x, z);
        land += u32::from(tile.biome_at(x, z) == Some(swamp));
        if !own.pool {
            continue;
        }
        pools += 1;
        let top = own.water.expect("a pool holds water");
        assert_eq!(top, own.surface + 1, "a pool is a block deep");
        for [dx, dz] in GROUND_DIRECTIONS {
            let n = tile.ground_at(x + dx, z + dz);
            let held = n.surface >= top || n.pool && n.water == Some(top);
            assert!(
                held,
                "the pool at {x}, {z} runs out to {dx}, {dz}: {own:?} by {n:?}"
            );
        }
    }
    println!("{pools} columns of pool in {land} of swamp at {at:?}");
    assert!(
        pools * 20 >= land && pools * 3 <= land,
        "{pools} of {land} are pools"
    );
}

/// **What a column beside a river costs**, counted: of the hundreds of stretches a river lies
/// near by in, a column works out a few.
#[test]
fn a_column_by_a_river_asks_few_waters() {
    let gen = world(crate::DEFAULT_SEED);
    for reach in rivers_in_the_desert(&gen, wet_state::WET, 4) {
        let [x, z] = reach.at.map(|v| v.div_euclid(16) * 16);
        for side in [16, 128] {
            let tile = gen.tiled([x - 1, z - 1], [x + side, z + side]);
            let (mut asked, mut there) = (0, 0);
            for k in 0..side * side {
                let (x, z) = (x + k % side, z + k / side);
                let [asks, all] = tile.with_soaks(x, z, |soaks| soaks.asks(x, z));
                (asked, there) = (asked + asks, there.max(all));
            }
            let each = asked as f64 / f64::from(side * side);
            println!("{side} wide at {x}, {z}: {each:.1} waters a column of {there}");
            assert!(there >= 40, "{there} waters near a river");
            assert!(each <= 16.0, "{each:.1} waters a column of {there}");
        }
    }
}

/// **One answer**: a column by the water wears the same whoever asks: alone, from a tile, from its
/// chunk, wherever the tile begins.
#[test]
fn wet_ground_is_the_same_from_every_question() {
    let gen = world(crate::DEFAULT_SEED);
    let swamp = named(&gen, "cubara:swamp");
    let mut middles: Vec<[i32; 2]> = rivers_in_the_desert(&gen, wet_state::WET, 3)
        .iter()
        .map(|r| r.at)
        .collect();
    middles.extend(places::in_land(&gen, |biome| biome == swamp));
    let mut kinds = std::collections::BTreeSet::new();
    for [x, z] in middles {
        const SIZE: i32 = Chunk::SIZE as i32;
        let alone = |x, z| (gen.ground_at(x, z), gen.surface_at(x, z));
        let chunk = ChunkCoord::from_block(x, gen.surface_height(x, z), z);
        let origin = [chunk.x * SIZE, chunk.y * SIZE, chunk.z * SIZE];
        let wide = gen.tiled([x - 300, z - 200], [x + 200, z + 300]);
        let cells = ChunkCells::over(&gen, origin).wears();
        for (k, wears) in (0..).zip(cells) {
            let (cx, cz) = (origin[0] + k % SIZE, origin[2] + k / SIZE);
            let want = alone(cx, cz);
            assert_eq!(
                (wide.ground_at(cx, cz), wide.surface_at(cx, cz)),
                want,
                "at {cx}, {cz}"
            );
            if (origin[1]..origin[1] + SIZE).contains(&want.0.surface) {
                assert_eq!(wears, want.1, "the chunk's own at {cx}, {cz}");
                kinds.insert(want.1);
            }
        }
    }
    assert!(
        kinds.len() >= 4,
        "only {} grounds: no edge in any chunk",
        kinds.len()
    );
}

/// **Walking up to it, wet ground stays where it was** (§10): over deserts with a river and
/// round a swamp the wide far quads, whose own land has no river in it, stand in the land
/// that the ground at their middle turns out to be in.
#[test]
fn far_quads_show_wet_ground_where_it_is() {
    let gen = world(crate::DEFAULT_SEED);
    let swamp = named(&gen, "cubara:swamp");
    let desert = named(&gen, "cubara:desert");
    let mut middles: Vec<([i32; 2], bool)> = rivers_in_the_desert(&gen, wet_state::WET, 6)
        .iter()
        .map(|r| (r.at, false))
        .collect();
    middles.extend(places::in_land(&gen, |biome| biome == swamp).map(|at| (at, true)));
    for w in [32, 64, 128] {
        // Of the desert's rivers and of the swamp: quads, those of the right land, and of the wet ones.
        let mut counts = [[0u32; 4]; 2];
        for &(at, in_swamp) in &middles {
            let min = at.map(|v| (v - 1024).div_euclid(w) * w);
            let max = min.map(|v| v + 2047);
            let far = gen.lod(w, min, max);
            let near = gen.tiled(min, max);
            for [x0, z0] in (0..2048 / w)
                .flat_map(|j| (0..2048 / w).map(move |i| [min[0] + i * w, min[1] + j * w]))
            {
                let (x, z) = (x0 + w / 2, z0 + w / 2);
                let ours = near.biome_at(x, z).expect("a land");
                let theirs = far.sky_of_quad([x0, z0], w).expect("a wide quad").biome;
                let wet = |land| {
                    if in_swamp {
                        land == swamp
                    } else {
                        land != desert
                    }
                };
                let count = &mut counts[usize::from(in_swamp)];
                count[0] += 1;
                count[1] += u32::from(wet(ours) == wet(theirs));
                count[2] += u32::from(wet(ours));
                count[3] += u32::from(wet(ours) && wet(theirs));
            }
        }
        for (what, [all, same, wet, shown]) in ["deserts", "a swamp"].iter().zip(counts) {
            println!("{w} wide, {what}: {same} of {all} the same, {shown} of {wet} wet ones shown");
            assert!(
                same * 100 >= all * 85,
                "{w} wide, {what}: {same} of {all} are right"
            );
            // (A strip too narrow for a chain of quads is left out whole: at 128 nearly all.)
            assert!(
                w > 64 || shown * 100 >= wet * 60,
                "{w} wide, {what}: {shown} of {wet} wet ones"
            );
        }
    }
}
