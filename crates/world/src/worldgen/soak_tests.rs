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
use super::wears::SOAKED_QUAD;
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
    let (mut asked, mut beds) = (0, 0);
    for reach in rivers_in_the_desert(&gen, wet_state::DRY, 40) {
        let gen = gen.tiled(reach.at.map(|v| v - 26), reach.at.map(|v| v + 26));
        let before = asked;
        for at @ [x, z] in round(reach.at, 24, 4) {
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
        beds += u32::from(asked > before);
    }
    println!("{asked} columns by {beds} dry beds");
    assert!(
        asked > 300 && beds >= 3,
        "only {asked} columns by {beds} dry beds"
    );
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

/// **A swamp lies flat and wide** (§5): in each of three worlds one stands in the heart of one
/// and sees nothing else for 100 blocks to every side, on ground that hardly rises or falls.
/// Its water lies in single level sheets, closed all round: beside a pool's water lies ground
/// at least as high or water that stands as high, and no other sheet lies a step higher or
/// lower close by.
#[test]
fn a_swamp_lies_flat_and_wide() {
    const WIDE: i32 = 100;
    for seed in [crate::DEFAULT_SEED, 1_000, 2_000] {
        let gen = world(seed);
        let swamp = named(&gen, "cubara:swamp");
        let (at, far) = places::heart_of_a_swamp(&gen, WIDE).expect("a swamp");
        let (from, to) = (at.map(|v| v - WIDE - 12), at.map(|v| v + WIDE + 12));
        let tile = gen.tiled(from, to).remembering();
        let heart = tile.ground_at(at[0], at[1]).surface;
        let (mut all, mut land, mut level, mut pools) = (0, 0, 0, 0);
        for at @ [x, z] in round(at, WIDE, 1) {
            let own = tile.ground_at(x, z);
            all += 1;
            land += u32::from(tile.biome_at(x, z) == Some(swamp));
            let off = (x - from[0] - WIDE - 12)
                .abs()
                .max((z - from[1] - WIDE - 12).abs());
            level += u32::from((own.surface - heart).abs() <= 1 + off / 20);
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
                    "the pool at {at:?} runs out to {dx}, {dz}: {own:?} by {n:?}"
                );
                let n = tile.ground_at(x + 12 * dx, z + 12 * dz);
                let alike = !n.pool || n.water == Some(top);
                assert!(alike, "two sheets close by at {at:?}: {own:?} and {n:?}");
            }
        }
        println!(
            "seed {seed}: {far} blocks of swamp round {at:?} at {heart}; of {all} columns {land} \
             are of it, {level} about as high, {pools} pool"
        );
        assert!(far >= WIDE, "seed {seed}: {far} blocks wide at {at:?}");
        assert!(land * 100 >= all * 95, "seed {seed}: {land} of {all}");
        assert!(level * 100 >= all * 95, "seed {seed}: {level} of {all}");
        assert!(
            pools * 25 >= all && pools * 4 <= all,
            "seed {seed}: {pools} of {all} are pools"
        );
    }
}

/// **A swamp keeps off the slopes** (§5): of the wettest land that its water reaches, what lies
/// flat is swamp and what climbs is not, by the land's own height and no word of the rule's.
#[test]
fn a_swamp_keeps_off_the_slopes() {
    let gen = world(crate::DEFAULT_SEED);
    let swamp = named(&gen, "cubara:swamp");
    let (mut flat, mut steep) = ([0; 2], [0; 2]);
    let wettest = |c: &Climate| c.wet > 900 && (900..2200).contains(&c.t_sl);
    for [x, z] in places::squares_with_a_climate(&gen, 80, wettest).take(60) {
        let tile = gen.tiled([x, z], [x + 512, z + 512]);
        for [x, z] in round([x + 256, z + 256], 224, 32) {
            let own = tile.plane_height(x, z);
            // (Over 48 blocks to a side: 2 of them are 4 in 100, 7 are 15.)
            let climbs = GROUND_DIRECTIONS
                .map(|[a, b]| (tile.plane_height(x + 48 * a, z + 48 * b) - own).abs())
                .into_iter()
                .fold(0, i32::max);
            let near = tile
                .wetted_by(x, z)
                .is_some_and(|l| l.off < l.reach / 3.0 && l.up < 2.0);
            if !near || own <= SEA_LEVEL || !wettest(&climate(&gen, [x, z])) {
                continue;
            }
            let is_swamp = usize::from(tile.biome_at(x, z) == Some(swamp));
            match climbs {
                0..=2 => flat[is_swamp] += 1,
                7.. => steep[is_swamp] += 1,
                _ => {}
            }
        }
    }
    println!("flat land by the water: {flat:?} dry and swamp; steep: {steep:?}");
    assert!(
        flat[1] > 40 && steep[0] > 40,
        "too little of either to tell"
    );
    assert!(
        flat[1] * 10 >= (flat[0] + flat[1]) * 9,
        "{flat:?} on flat land"
    );
    assert!(steep[1] * 20 <= steep[0] + steep[1], "{steep:?} on slopes");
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
            assert!(there >= 20, "{there} waters near a river");
            assert!(
                each * 3.0 <= there as f64,
                "{each:.1} waters a column of {there}"
            );
        }
    }
}

/// **One answer**: a column by the water wears the same whoever asks: alone, from a tile that
/// remembers, from its chunk, and from a tile that cuts through the cells its air is kept by.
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
        let wide = gen
            .tiled([x - 300, z - 200], [x + 200, z + 300])
            .remembering();
        let cut = [origin[0] + 3, origin[2] + 5];
        let small = gen.tiled(cut, cut.map(|v| v + 9));
        let cells = ChunkCells::over(&gen, origin).wears();
        for (k, wears) in (0..).zip(cells) {
            let (cx, cz) = (origin[0] + k % SIZE, origin[2] + k / SIZE);
            let want = alone(cx, cz);
            for _ in 0..2 {
                let from_afar = (wide.ground_at(cx, cz), wide.surface_at(cx, cz));
                assert_eq!(from_afar, want, "at {cx}, {cz}");
            }
            if (0..10).contains(&(cx - cut[0])) && (0..10).contains(&(cz - cut[1])) {
                let cut_out = (small.ground_at(cx, cz), small.surface_at(cx, cz));
                assert_eq!(cut_out, want, "at {cx}, {cz}, from a tile's edge");
            }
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
/// that the ground at their middle turns out to be in; and those too wide to show it
/// ([`SOAKED_QUAD`]) show none of it.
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
            if w > SOAKED_QUAD {
                assert_eq!(shown, 0, "{w} wide, {what}");
                continue;
            }
            assert!(
                same * 100 >= all * 85,
                "{w} wide, {what}: {same} of {all} are right"
            );
            // (A strip too narrow for a chain of quads is left out whole.)
            assert!(
                shown * 100 >= wet * 60,
                "{w} wide, {what}: {shown} of {wet} wet ones"
            );
        }
    }
}
