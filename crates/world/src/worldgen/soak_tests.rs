//! The tests of wet ground (`docs/BIOMES.md` §15, step 6): what the water beside a column
//! makes of its land.

use std::path::PathBuf;
use std::sync::Arc;

use cubara_voxel::{BiomeRegistry, BlockRegistry, Chunk, ChunkCoord, StructureRegistry, TreeLook};

use super::biome::{BiomeId, Surfaces};
use super::climate::Climate;
use super::hydro::{segment_distance, Hydro, Near, PiecePoint};
use super::map::lakes::{Lake, SPRING_LEVEL, SPRING_WET};
use super::map::node::wet_state;
use super::places::is_desert_air;
use super::wears::SOAKED_QUAD;
use super::wood::{Wood, SQUARE};
use super::{places, ChunkCells, TerrainBlocks, WorldGen, GROUND_DIRECTIONS, SEA_LEVEL};
use crate::far::{PatchKey, PATCH_QUADS, TOPS_SIDE};
use crate::far_trees::{patch_trees, FarTree};
use crate::node::NodeKey;

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn world(seed: u64) -> WorldGen {
    let blocks = BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks");
    let surfaces = Surfaces::load(&assets(), &blocks).expect("surfaces");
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
    let blocks = BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks");
    // (Not the dry turfs of a steppe and a savanna: those come between the green and the sand.)
    let green_ones = ["cubara:grass", "cubara:jungle_grass", "cubara:forest_moss"]
        .map(|name| blocks.id_of(name).expect("a turf"));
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
                let grounds = gen.surfaces().unwrap();
                let top = grounds.get(grounds.of_biome(land)).top;
                green += u32::from(green_ones.contains(&top));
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
/// river lies within 10 km, and there are places where none does. Of the ponds of its dry
/// air one in five holds water. It sets [`SPRING`](super::climate::SPRING).
#[test]
fn a_desert_has_water_within_ten_km_nine_times_in_ten() {
    const FAR: f64 = 10_000.0;
    // Places asked, those by water, ponds in dry air, those of them with water.
    let in_a_world = |seed: u64| -> [usize; 4] {
        let gen = world(seed);
        let hydro = Hydro::new(gen.maps().clone());
        let mut near = Near::default();
        let mut counts = [0; 4];
        // Every eleventh square: places kilometres apart.
        let squares = places::squares_with_a_climate(&gen, 64, |c| c.t_sl > 1700 && c.wet < 150);
        for at in squares.step_by(11).take(16) {
            let at = at.map(|v| f64::from(v + 1024));
            let (from, to) = (at.map(|v| v - FAR), at.map(|v| v + FAR));
            let is_near = |x: f64, z: f64| {
                let (dx, dz) = (x - at[0], z - at[1]);
                dx * dx + dz * dz <= FAR * FAR
            };
            // (Rivers of 8 blocks wide and more: nobody drinks a trickle dry.)
            hydro.near_area(from, to, 256, &mut near);
            let mut within = (near.pieces())
                .flat_map(|(_, points)| points)
                .any(|p| p.state == wet_state::WET && is_near(p.x, p.z));
            // Where a river is nobody looks for a pond: their maps are the finer ones.
            if !within {
                hydro.lakes_area(from, to, 64, &mut near);
                for l in near.lakes() {
                    within |= !l.dry && is_near(l.x, l.z);
                    let air = climate(&gen, [l.x, l.z].map(|v| v as i32));
                    let dry_air = air.wet < i32::from(SPRING_WET);
                    if l.level == SPRING_LEVEL && dry_air {
                        counts[2] += 1;
                        counts[3] += usize::from(!l.dry);
                    }
                }
            }
            counts[0] += 1;
            counts[1] += usize::from(within);
        }
        counts
    };
    let worlds: Vec<[usize; 4]> = std::thread::scope(|s| {
        let seeds = [crate::DEFAULT_SEED, 1007, 2007, 3007];
        let worlds = seeds.map(|seed| s.spawn(move || in_a_world(seed)));
        worlds.into_iter().map(|w| w.join().unwrap()).collect()
    });
    println!("places, by water, ponds, with water: {worlds:?}");
    let [asked, within, ponds, oases] =
        [0, 1, 2, 3].map(|k| worlds.iter().map(|w| w[k]).sum::<usize>());
    println!("{within} of {asked} within 10 km, {oases} of {ponds} ponds hold water");
    assert!(asked >= 50, "too little desert to tell: {asked} places");
    assert!(
        within * 100 >= asked * 85,
        "{within} of {asked} within 10 km: too dry"
    );
    assert!(
        within * 100 <= asked * 99,
        "{within} of {asked} within 10 km: water everywhere"
    );
    assert!(ponds >= 100, "too few ponds to tell: {ponds}");
    assert!(
        (ponds * 10..=ponds * 35).contains(&(oases * 100)),
        "{oases} of {ponds} ponds hold water, not one in five"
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
/// lower close by. A stream runs past it between banks, never behind a dam of single blocks.
#[test]
fn a_swamp_lies_flat_and_wide() {
    const WIDE: i32 = 100;
    let mut by_a_stream = 0;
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
                let runs = |k| {
                    let n = tile.ground_at(x + k * dx, z + k * dz);
                    n.water.is_some() && !n.pool
                };
                assert!(!runs(2), "the pool at {at:?} lies behind a dam: {dx}, {dz}");
                by_a_stream += u32::from((3..=12).any(runs));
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
    println!("{by_a_stream} times a stream runs close by a pool");
    assert!(by_a_stream >= 100, "only {by_a_stream} streams by a pool");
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
    const SIZE: i32 = Chunk::SIZE as i32;
    // Straight on from a place, the first edge of its land that lies well inside a chunk.
    let edge_from = |[x, z]: [i32; 2]| {
        let row = gen.tiled([x, z], [x + 2047, z]);
        let inside = |x: &i32| (SIZE / 4..SIZE * 3 / 4).contains(&x.rem_euclid(SIZE));
        let mut edges = (x + 1..x + 2048).filter(inside);
        let edge = edges.find(|&x| row.biome_at(x - 1, z) != row.biome_at(x, z));
        [edge.expect("another land close by"), z]
    };
    let rivers = rivers_in_the_desert(&gen, wet_state::WET, 3);
    let (heart, _) = places::heart_of_a_swamp(&gen, 100).expect("a swamp");
    // Rivers through a desert, the edges of their strips, and the edge of a swamp.
    let mut middles: Vec<[i32; 2]> = rivers.iter().map(|r| r.at).collect();
    middles.extend(rivers.iter().map(|r| edge_from(r.at)));
    middles.push(edge_from(heart));
    let mut kinds = std::collections::BTreeSet::new();
    for [x, z] in middles {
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
            let from_afar = || (wide.ground_at(cx, cz), wide.surface_at(cx, cz));
            let want = from_afar();
            assert_eq!(from_afar(), want, "at {cx}, {cz}, remembered");
            // (Alone a column works out all that these share: every third, in each row others.)
            if k % 3 == 0 {
                assert_eq!(alone(cx, cz), want, "at {cx}, {cz}, alone");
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
    println!("{} grounds in the chunks: {kinds:?}", kinds.len());
    assert!(
        kinds.len() >= 4,
        "only {} grounds: no edge in any chunk",
        kinds.len()
    );
}

/// **Walking up to it, wet ground stays where it was** (§10): over deserts with a river and
/// round a swamp the wide far quads, whose own land has no river in it, stand in the land
/// that the ground at their middle turns out to be in: what is wet is shown, and hardly
/// anything that is not. Those too wide to show it ([`SOAKED_QUAD`]) show none of it.
#[test]
fn far_quads_show_wet_ground_where_it_is() {
    const WIDE: i32 = 1024;
    let gen = world(crate::DEFAULT_SEED);
    let swamp = named(&gen, "cubara:swamp");
    let desert = named(&gen, "cubara:desert");
    let mut middles: Vec<([i32; 2], bool)> = rivers_in_the_desert(&gen, wet_state::WET, 4)
        .iter()
        .map(|r| (r.at, false))
        .collect();
    middles.extend(places::heart_of_a_swamp(&gen, 100).map(|(at, _)| (at, true)));
    let mut middles: Vec<([i32; 2], usize)> = (middles.into_iter())
        .map(|(at, in_swamp)| (at, usize::from(in_swamp)))
        .collect();
    // And the rivers through the desert whose banks are steepest: there a wide quad's land,
    // which no river has cut, stands high over the water.
    let mut steep: Vec<[i32; 2]> = rivers_in_the_desert(&gen, wet_state::WET, 24)
        .iter()
        .map(|r| r.at)
        .collect();
    steep.sort_by_key(|&[x, z]| std::cmp::Reverse(places::relief(&gen, x, z)));
    middles.extend(steep.into_iter().take(3).map(|at| (at, 2)));
    for w in [32, 64, 128] {
        // Of the desert's rivers and of the swamp: quads, those of the right land, the wet
        // ones, those of them that are shown, and all that are shown as wet.
        let mut counts = [[0u32; 5]; 3];
        for &(at, of) in &middles {
            let in_swamp = of == 1;
            let min = at.map(|v| (v - WIDE / 2).div_euclid(w) * w);
            let max = min.map(|v| v + WIDE - 1);
            let far = gen.lod(w, min, max);
            let near = gen.tiled(min, max);
            for [x0, z0] in (0..WIDE / w)
                .flat_map(|j| (0..WIDE / w).map(move |i| [min[0] + i * w, min[1] + j * w]))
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
                let count = &mut counts[of];
                count[0] += 1;
                count[1] += u32::from(wet(ours) == wet(theirs));
                count[2] += u32::from(wet(ours));
                count[3] += u32::from(wet(ours) && wet(theirs));
                count[4] += u32::from(wet(theirs));
            }
        }
        let names = ["deserts", "a swamp", "steep banks"];
        for (what, [all, same, wet, shown, as_wet]) in names.iter().zip(counts) {
            println!(
                "{w} wide, {what}: {same} of {all} the same, {shown} of {wet} wet ones shown, \
                 {as_wet} shown as wet"
            );
            if w > SOAKED_QUAD {
                // (Steep land may be another land than desert with no water at all.)
                assert!(*what == "steep banks" || as_wet == 0, "{w} wide, {what}");
                continue;
            }
            assert!(
                same * 100 >= all * 85,
                "{w} wide, {what}: {same} of {all} are right"
            );
            // (A strip too narrow for a chain of quads is left out whole.)
            assert!(
                shown * 100 >= wet * 90,
                "{w} wide, {what}: {shown} of {wet} wet ones"
            );
            // (By steep banks a wide quad takes the slope for the bank of a river, and
            // shows green on land that is sand close up: a quarter of it at 32 wide.)
            assert!(
                *what == "steep banks" || shown * 100 >= as_wet * 85,
                "{w} wide, {what}: {shown} of {as_wet} shown as wet are"
            );
        }
    }
}

/// The same world with the trees that its lands name.
struct Grown {
    gen: WorldGen,
    blocks: TerrainBlocks,
    /// The names of the kinds of tree, by [`cubara_voxel::Crown::kind`].
    kinds: Vec<String>,
}

fn grown(seed: u64) -> Grown {
    let registry = BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&assets().join("structures")).expect("assets/structures");
    let biomes = BiomeRegistry::load(&assets().join("biomes"), &registry, &structures)
        .expect("assets/biomes");
    let structures = structures.in_a_wood();
    let wood = Wood::of_the_lands(&registry, &biomes, &structures).expect("trees");
    Grown {
        gen: world(seed).with_wood(wood),
        blocks: TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry),
        kinds: structures.kinds().map(|kind| kind.name.clone()).collect(),
    }
}

impl Grown {
    fn kind(&self, look: TreeLook) -> &str {
        let crowns = &self.gen.wood().expect("a world with trees").crowns;
        &self.kinds[crowns.get(look).kind()]
    }

    /// Counts the square of a place by a desert's water, whose shore lies `off` blocks away,
    /// in `counts`: of the squares of green ground close by it, of those farther off and of
    /// those of sand how many there are, and how many hold a tree. A tree stands on no sand,
    /// and is one of a dry land's river.
    fn count_by_water(
        &self,
        tile: &WorldGen,
        square: [i32; 2],
        off: f64,
        counts: &mut [[u32; 2]; 3],
    ) {
        let desert = named(tile, "cubara:desert");
        let [x, z] = middle_of(square);
        let tree = tile.tree_in_square(square);
        if let Some(tree) = tree {
            let (at, kind) = ([tree.x, tree.z], self.kind(tree.look));
            let ground = tile.biome_at(tree.x, tree.z);
            assert_ne!(ground, Some(desert), "a {kind} on the sand at {at:?}");
            let by_a_river = ["cubara:acacia", "cubara:oak"].contains(&kind);
            assert!(by_a_river, "a {kind} by a desert's water at {at:?}");
        }
        if tile.column(x, z).water_top.is_some() {
            return;
        }
        let count = match tile.biome_at(x, z) == Some(desert) {
            true => &mut counts[2],
            false => &mut counts[usize::from(off >= 16.0)],
        };
        count[0] += 1;
        count[1] += u32::from(tree.is_some());
    }
}

fn middle_of(square: [i32; 2]) -> [i32; 2] {
    square.map(|v| v * SQUARE + SQUARE / 2)
}

/// Of so many squares with so many trees how many in 1,000 hold one.
fn in_1000(what: &str, [all, with]: [u32; 2]) -> u32 {
    let share = with * 1000 / all.max(1);
    println!("{what}: {with} of {all} squares with a tree, {share} in 1,000");
    assert!(all > 100, "{what}: too few squares to tell");
    share
}

/// The squares of trees within `half` blocks of a place.
fn squares_round(at: [i32; 2], half: i32) -> impl Iterator<Item = [i32; 2]> {
    let [i, j] = at.map(|v| v.div_euclid(SQUARE));
    let n = half / SQUARE;
    (j - n..j + n).flat_map(move |j| (i - n..i + n).map(move |i| [i, j]))
}

/// The ponds with water in the desert's heart, at most `n`.
fn oases(gen: &WorldGen, n: usize) -> Vec<Lake> {
    let desert = named(gen, "cubara:desert");
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut found = Vec::new();
    for [x, z] in places::squares_with_a_climate(gen, 60, is_desert_air) {
        let corner = [x, z].map(f64::from);
        hydro.lakes_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        for l in near.lakes().iter().filter(|l| !l.dry) {
            let at = [l.x, l.z].map(|v| v as i32);
            let holds_water = gen.column(at[0], at[1]).water_top.is_some();
            let all_sand = GROUND_DIRECTIONS
                .iter()
                .all(|[a, b]| gen.biome_at(at[0] + a * 300, at[1] + b * 300) == Some(desert));
            if holds_water && all_sand {
                found.push(*l);
            }
        }
        if found.len() >= n {
            break;
        }
    }
    found.truncate(n);
    found
}

/// **By the water stand the trees of the ground there** (§8.1). In the heart of a swamp only
/// its own; along a desert's river acacias and low broad trees, more of them close to the
/// water, and in the sand beside it none; round a pond in the desert a small dense grove.
#[test]
fn by_the_water_stand_the_trees_of_the_ground_there() {
    let world = grown(crate::DEFAULT_SEED);
    let gen = &world.gen;
    let around = |at: [i32; 2], half: i32| {
        let tile = gen.tiled(at.map(|v| v - half - 40), at.map(|v| v + half + 40));
        tile.remembering()
    };

    let (heart, wide) = places::heart_of_a_swamp(gen, 100).expect("a swamp");
    let (tile, mut own) = (around(heart, wide), [0; 2]);
    for square in squares_round(heart, wide - 8) {
        own[0] += 1;
        if let Some(tree) = tile.tree_in_square(square) {
            own[1] += 1;
            let kind = world.kind(tree.look);
            let its_own = ["cubara:oak", "cubara:birch"].contains(&kind);
            assert!(its_own, "a {kind} in a swamp at {}, {}", tree.x, tree.z);
        }
    }
    let in_a_swamp = in_1000("a swamp", own);
    assert!(
        (60..400).contains(&in_a_swamp),
        "a swamp is neither bare nor a dense wood: {in_a_swamp} in 1,000"
    );

    let mut counts = [[0; 2]; 3];
    for reach in rivers_in_the_desert(gen, wet_state::WET, 8) {
        let tile = around(reach.at, 96);
        for square in squares_round(reach.at, 96) {
            let at = middle_of(square);
            if is_desert_air(&climate(gen, at)) {
                let off = reach.nearest(wet_state::WET, at).0;
                world.count_by_water(&tile, square, off, &mut counts);
            }
        }
    }
    let close = in_1000("close to a desert's river", counts[0]);
    let farther = in_1000("16 blocks and more from it", counts[1]);
    assert_eq!(in_1000("the sand beside it", counts[2]), 0);
    assert!(
        close >= 100 && close * 2 >= farther * 3,
        "more trees close to the water: {close} against {farther} in 1,000"
    );

    let mut counts = [[0; 2]; 3];
    for lake in oases(gen, 6) {
        let at = [lake.x, lake.z].map(|v| v as i32);
        let half = lake.r as i32 * 2 + 48;
        let tile = around(at, half);
        for square in squares_round(at, half) {
            let [x, z] = middle_of(square).map(f64::from);
            world.count_by_water(&tile, square, lake.off_shore(x, z), &mut counts);
        }
    }
    let grove = in_1000("the shore of an oasis", counts[0]);
    assert_eq!(in_1000("the sand round it", counts[2]), 0);
    assert!(
        grove >= 250 && grove > close,
        "a grove by a pond: {grove} in 1,000"
    );
}

/// **A tree by the water is one tree, whoever asks** (§8.1): the square alone, its chunk, the
/// coarse node and a far patch of quads up to 16 wide have the same trees; and a patch of
/// wider quads, whose own ground has no river in it, has those of the ground it shows. And by
/// the water of a dry land each stays a tree in a node of level 3 too: a wood's squares stand
/// up there, and a river's acacias were a hedge.
#[test]
fn a_tree_by_the_water_is_the_same_from_every_question() {
    const HALF: i32 = 128;
    type Tree = (i32, i32, i32, TreeLook);
    let world = grown(crate::DEFAULT_SEED);
    let gen = &world.gen;
    let mut middles: Vec<([i32; 2], bool)> = rivers_in_the_desert(gen, wet_state::WET, 3)
        .iter()
        .map(|r| (r.at, true))
        .collect();
    middles.extend((oases(gen, 2).iter()).map(|l| ([l.x as i32, l.z as i32], true)));
    middles.extend(places::heart_of_a_swamp(gen, 100).map(|(at, _)| (at, false)));
    let mut from_afar = [[0; 3]; 2];
    for (at, in_a_desert) in middles {
        // Of whole nodes of level 3: 128 blocks a side.
        let from = at.map(|v| (v - HALF).div_euclid(128) * 128);
        let to = from.map(|v| v + 2 * HALF - 1);
        let near = gen.tiled(from.map(|v| v - 24), to.map(|v| v + 24));
        let near = near.remembering();
        let of = |gen: &WorldGen, square: [i32; 2]| -> Option<Tree> {
            let tree = gen.tree_in_square(square)?;
            Some((tree.x, tree.z, tree.height, tree.look))
        };
        let squares: Vec<[i32; 2]> = squares_round(from.map(|v| v + HALF), HALF).collect();
        let trees: Vec<Option<Tree>> = squares.iter().map(|&s| of(&near, s)).collect();
        let count = trees.iter().flatten().count();
        println!("round {at:?}: {count} trees");
        assert!(count >= 5, "round {at:?}: {count} trees");

        let with_one = (0..squares.len()).filter(|&k| trees[k].is_some());
        for k in (with_one.step_by(9)).chain((0..squares.len()).step_by(151)) {
            let square = squares[k];
            assert_eq!(of(gen, square), trees[k], "the square {square:?} alone");
            let across = Chunk::SIZE as i32 / SQUARE;
            let [i, j] = square.map(|v| v.rem_euclid(across));
            let kept = gen.trees_in_chunk(square.map(|v| v.div_euclid(across)));
            let by_its_chunk =
                kept[(j * across + i) as usize].map(|t| (t.x, t.z, t.height, t.look));
            assert_eq!(by_its_chunk, trees[k], "{square:?} by its chunk");
        }

        let ground = near.column(at[0], at[1]).surface;
        for level in 1..=if in_a_desert { 3 } else { 2 } {
            let w = 16 << level;
            let node = NodeKey::new(level, [from[0], ground, from[1]].map(|v| v.div_euclid(w)));
            let mut theirs: Vec<Tree> = (gen.node_trees(node, world.blocks).iter())
                .map(|t| (t.x, t.z, t.height, t.look))
                .collect();
            let inside = |t: &&Tree| t.0 - from[0] < w && t.1 - from[1] < w;
            let mut ours: Vec<Tree> = trees.iter().flatten().filter(inside).copied().collect();
            theirs.sort_unstable();
            ours.sort_unstable();
            assert_eq!(theirs, ours, "the node of level {level} at {from:?}");
        }

        for q in [4, 16, 32, 64] {
            let far = gen.lod(q, from.map(|v| v - 160), to.map(|v| v + 160));
            let far = far.remembering();
            let theirs: Vec<Option<Tree>> = squares.iter().map(|&s| of(&far, s)).collect();
            if q <= 16 {
                assert_eq!(theirs, trees, "round {at:?}, quads of {q}");
                continue;
            }
            let counts = &mut from_afar[usize::from(q == 64)];
            for (theirs, ours) in theirs.iter().zip(&trees) {
                counts[0] += u32::from(ours.is_some());
                counts[1] += u32::from(theirs.is_some());
                counts[2] += u32::from(ours.is_some() && theirs.is_some());
                if let Some(tree) = theirs.filter(|_| in_a_desert) {
                    let kind = world.kind(tree.3);
                    let by_a_river = ["cubara:acacia", "cubara:oak"].contains(&kind);
                    assert!(by_a_river, "quads of {q}: a {kind} at {tree:?}");
                }
            }
        }
    }
    for (q, [near, far, both]) in [32, 64].iter().zip(from_afar) {
        println!("quads of {q}: {near} trees near by, {far} from afar, {both} in both");
        assert!(
            both * 10 >= near * 7,
            "quads of {q}: {both} of {near} shown"
        );
        assert!(
            both * 10 >= far * 7,
            "quads of {q}: {both} of {far} are there"
        );
    }
}

/// **Weighing a draw under the dry air loses no tree** (`Wood::room_under`): by rivers, ponds
/// and a swamp, in every land found there, each square has the tree it has when its water is
/// asked whatever the draw.
#[test]
fn a_draw_weighed_under_the_dry_air_loses_no_tree() {
    let world = grown(crate::DEFAULT_SEED);
    let gen = &world.gen;
    let biomes = gen.surfaces().expect("a world of biomes").biomes();
    let land = |at: [i32; 2]| biomes.pick(&gen.dry_air_over(at, 1));

    // Places by rivers, at most six of a land, then ponds and a swamp.
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut places: Vec<([i32; 2], BiomeId)> = Vec::new();
    for (i, j) in places::rings(2048, 30) {
        let corner = [i, j].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 512.0), 0, &mut near);
        let mut points = near.pieces().flat_map(|(_, pts)| pts.iter().copied());
        let wet = |p: &PiecePoint| p.state == wet_state::WET && p.half_width >= 3.0;
        if let Some(p) = points.find(wet) {
            let at = [p.x, p.z].map(|v| v as i32);
            let of = land(at);
            if places.iter().filter(|p| p.1 == of).count() < 6 {
                places.push((at, of));
            }
        }
        if places.len() >= 30 {
            break;
        }
    }
    let ponds = oases(gen, 3).into_iter().map(|l| [l.x as i32, l.z as i32]);
    let swamp = places::heart_of_a_swamp(gen, 100).map(|(at, _)| at);
    for at in ponds.chain(swamp) {
        places.push((at, land(at)));
    }

    let (mut squares, mut trees) = (0, 0);
    let mut lands = std::collections::BTreeSet::new();
    for &(at, of) in &places {
        lands.insert(of.0);
        let tile = gen.tiled(at.map(|v| v - 128), at.map(|v| v + 128));
        let tile = tile.remembering();
        for square in squares_round(at, 96) {
            let [weighed, asked] = [true, false].map(|weighed| {
                let most = gen.wood().expect("woods").room();
                let drawn = tile.drawn(square, most, weighed);
                drawn.map(|tree| format!("{tree:?}"))
            });
            assert_eq!(weighed, asked, "{square:?} in land {}", of.0);
            squares += 1;
            trees += u32::from(asked.is_some());
        }
    }
    println!(
        "{squares} squares, {trees} trees, lands {lands:?} round {} places",
        places.len()
    );
    let dry = ["cubara:desert", "cubara:savanna", "cubara:steppe"];
    let all_dry = dry.iter().all(|name| lands.contains(&named(gen, name).0));
    assert!(squares >= 15_000 && trees >= 500 && lands.len() >= 6 && all_dry);
}

/// **A far patch keeps the trees along a dry land's river**: what it knows of a whole quad
/// without asking its squares (`WorldGen::room_over`) holds for wetted ground too, where
/// the dry air alone has room for none.
#[test]
fn a_far_patch_keeps_the_trees_by_the_water() {
    let world = grown(crate::DEFAULT_SEED);
    let gen = &world.gen;
    let most = gen.wood().expect("woods").room();
    // Rivers through a desert, and rivers whose air is that of a land that names no trees by
    // its water: there water makes another land of the ground.
    let surfaces = gen.surfaces().expect("a world of biomes");
    let open = ["cubara:grassland", "cubara:tundra", "cubara:alpine_meadow"];
    let open = open.map(|name| surfaces.named(name).expect(name));
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut elsewhere = Vec::new();
    for (i, j) in places::rings(2048, 20) {
        let corner = [i, j].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 512.0), 0, &mut near);
        let mut points = near.pieces().flat_map(|(_, pts)| pts.iter().copied());
        let wet = |p: &PiecePoint| p.state == wet_state::WET && p.half_width >= 3.0;
        if let Some(p) = points.find(wet) {
            let at = [p.x, p.z].map(|v| v as i32);
            if open.contains(&surfaces.biomes().pick(&gen.dry_air_over(at, 1))) {
                elsewhere.push(at);
            }
        }
        if elsewhere.len() >= 6 {
            break;
        }
    }
    let desert = rivers_in_the_desert(gen, wet_state::WET, 3);
    let mut trees = 0;
    for [x, z] in desert.iter().map(|r| r.at).chain(elsewhere) {
        let key = PatchKey::containing(4, x.into(), z.into());
        let (q, min) = (key.quad() as i32, key.origin().map(|v| v as i32));
        let max = min.map(|v| v + PATCH_QUADS as i32 * q);
        assert!(q <= SOAKED_QUAD, "quads of {q} show no wet ground");
        gen.prepare(min, max, q);
        let gen = gen.lod(q, min.map(|v| v - 200), max.map(|v| v + 200));
        let tops = vec![0; TOPS_SIDE * TOPS_SIDE];
        let quick = patch_trees(&gen, key, &tops, world.blocks, |_| false);
        let mut slow = Vec::new();
        for k in 0..(PATCH_QUADS * PATCH_QUADS) as i32 {
            let quad = [k % PATCH_QUADS as i32, k / PATCH_QUADS as i32];
            let first = [0, 1].map(|a| (min[a] + quad[a] * q) / SQUARE);
            gen.trees_of_squares(
                first,
                q / SQUARE,
                most,
                |_, _| true,
                |tree| {
                    slow.push(FarTree {
                        x: tree.x,
                        z: tree.z,
                        base: 0,
                        height: tree.height,
                        look: tree.look,
                    });
                },
            );
        }
        println!("round {:?}: {} trees", [x, z], slow.len());
        assert_eq!(quick, slow, "quads of {q} at {min:?}");
        trees += slow.len();
    }
    assert!(trees > 100, "{trees} trees");
}
