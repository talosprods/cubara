//! The tests of what the ground wears (`docs/BIOMES.md` §15, step 3).

use std::path::PathBuf;
use std::sync::Arc;

use cubara_voxel::biome::{
    BeachDef, BiomeDef, BiomePoint, BiomeRegistry, GroundDef, SurfaceRules, SurfaceRulesDef,
    TreesDef,
};
use cubara_voxel::{BlockRegistry, Chunk, StructureRegistry};

use super::biome::{Bend, BiomeId, Place, Surface, SurfaceId, Surfaces};
use super::climate::{Climate, LAPSE};
use super::{
    places, Cover, GroundLayer, TerrainBlocks, WorldGen, PICKED_GROUND, SEA_LEVEL, SOIL_DEPTH,
};
use crate::far::{self, PatchKey};
use crate::node::NodeKey;

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn blocks() -> BlockRegistry {
    BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks")
}

fn surfaces() -> Surfaces {
    Surfaces::load(&assets(), &blocks()).expect("surfaces")
}

fn terrain(registry: &BlockRegistry) -> TerrainBlocks {
    let trees = StructureRegistry::load(&assets().join("structures")).expect("assets/structures");
    TerrainBlocks::from_registry(registry).with_oak(&trees, registry)
}

fn climate(t_sl: i32, wet: i32, inland: i32) -> Climate {
    Climate {
        t_sl,
        amp: 800,
        wet,
        wet_amp: 0,
        inland,
        lapse: LAPSE,
    }
}

/// The id of the biome named `name` in the game's files.
fn biome(registry: &BlockRegistry, name: &str) -> BiomeId {
    let trees = StructureRegistry::load(&assets().join("structures")).expect("assets/structures");
    let biomes = BiomeRegistry::load(&assets().join("biomes"), registry, &trees).expect("biomes");
    let at = biomes.all().iter().position(|b| b.name == name);
    BiomeId(at.unwrap_or_else(|| panic!("no biome {name}")) as u8)
}

#[test]
fn rules_come_before_biomes() {
    let registry = blocks();
    let id = |name: &str| registry.id_of(name).expect("a block");
    let (grass, sand, gravel) = (id("cubara:grass"), id("cubara:sand"), id("cubara:gravel"));
    let surfaces = surfaces();
    let grassland = biome(&registry, "cubara:grassland");
    let swamp = biome(&registry, "cubara:swamp");
    let mild = climate(1200, 380, 100);
    let pick = |biome, climate: &Climate, surface, water, beside: i32| {
        let at = Place {
            surface,
            water,
            cover: Cover::Land,
        };
        let beside = || [surface, surface, beside, surface];
        let climate = || *climate;
        surfaces.get(surfaces.pick(at, Some(biome), beside, climate, Bend::default))
    };
    let top = |biome, climate: &Climate, surface, water, beside| {
        pick(biome, climate, surface, water, beside).top
    };
    let sea = Some(SEA_LEVEL);
    // Beds: sand in the shallows, the biome's own deeper and in a lake.
    for depth in 1..=4 {
        assert_eq!(
            top(grassland, &mild, SEA_LEVEL - depth, sea, SEA_LEVEL),
            sand
        );
    }
    assert_eq!(top(grassland, &mild, SEA_LEVEL - 5, sea, SEA_LEVEL), gravel);
    let lake = Some(SEA_LEVEL + 40);
    assert_eq!(
        top(grassland, &mild, SEA_LEVEL + 38, lake, SEA_LEVEL),
        gravel
    );
    // A bed comes before rock.
    assert_eq!(
        top(grassland, &mild, SEA_LEVEL - 20, sea, SEA_LEVEL),
        gravel
    );
    // Beaches: the sea's level and one above, near the coast, flat.
    for up in [0, 1] {
        let ground = pick(grassland, &mild, SEA_LEVEL + up, None, SEA_LEVEL);
        assert_eq!((ground.top, ground.sub, ground.sub_depth), (sand, sand, 3));
    }
    assert_eq!(top(grassland, &mild, SEA_LEVEL + 2, None, SEA_LEVEL), grass);
    let far_inland = climate(1200, 380, 1500);
    assert_eq!(
        top(grassland, &far_inland, SEA_LEVEL, None, SEA_LEVEL),
        grass
    );
    let cold = climate(199, 380, 0);
    assert_eq!(top(grassland, &cold, SEA_LEVEL, None, SEA_LEVEL), gravel);
    assert_eq!(top(swamp, &mild, SEA_LEVEL, None, SEA_LEVEL), grass);
    // Rock: a step of three either way, and before the beach.
    for beside in [-3, 3] {
        assert!(pick(grassland, &mild, 40, None, 40 + beside).rock);
        assert!(pick(grassland, &mild, SEA_LEVEL, None, SEA_LEVEL + beside).rock);
    }
    for beside in [-2, 2] {
        assert!(!pick(grassland, &mild, 40, None, 40 + beside).rock);
    }
    assert_eq!(top(grassland, &mild, 40, None, 40), grass);
}

/// **A rule is asked only where it can hold** (§11): the four columns beside, the
/// climate and the bend cost more than all the rules together, and most columns come
/// to none of the rules that want them.
#[test]
fn a_rule_is_asked_only_where_it_can_hold() {
    let registry = blocks();
    let surfaces = surfaces();
    let grassland = biome(&registry, "cubara:grassland");
    let asked = |surface: i32, water, cover, biome, inland| {
        let asked = [0; 3].map(std::cell::Cell::new);
        let ask = |k: usize| asked[k].set(asked[k].get() + 1);
        let at = Place {
            surface,
            water,
            cover,
        };
        let beside = || {
            ask(0);
            [surface; 4]
        };
        let here = || {
            ask(1);
            climate(1200, 380, inland)
        };
        let bend = || {
            ask(2);
            Bend::default()
        };
        surfaces.pick(at, biome, beside, here, bend);
        asked.map(|asks| asks.get())
    };
    let (hill, sea) = (SEA_LEVEL + 40, Some(SEA_LEVEL));
    let known = Some(grassland);
    let cases = [
        (
            "a canyon's sand",
            asked(hill, None, Cover::Sand, None, 0),
            [0, 0, 0],
        ),
        (
            "a canyon's wall",
            asked(hill, None, Cover::Bare, None, 0),
            [0, 0, 0],
        ),
        (
            "a deep bed",
            asked(SEA_LEVEL - 9, sea, Cover::Land, known, 0),
            [0, 0, 0],
        ),
        (
            "the shallows",
            asked(SEA_LEVEL - 2, sea, Cover::Land, known, 0),
            [0, 1, 1],
        ),
        (
            "a hill",
            asked(hill, None, Cover::Land, known, 0),
            [1, 0, 0],
        ),
        (
            "a beach",
            asked(SEA_LEVEL, None, Cover::Land, known, 0),
            [1, 1, 1],
        ),
        (
            "low land",
            asked(SEA_LEVEL, None, Cover::Land, known, 9_000),
            [1, 1, 0],
        ),
        (
            "a lone hill",
            asked(hill, None, Cover::Land, None, 0),
            [1, 1, 0],
        ),
    ];
    for (what, asks, want) in cases {
        assert_eq!(asks, want, "{what} asked its neighbours, climate and bend");
    }
}

/// **A canyon's own floor is the same in every land** (`docs/PHASE3_ARCHITECTURE.md`
/// §12.21.13): sand, gravel, rubble and lush grass lie there whatever the climate, wet
/// or dry and beside a step, in the blocks and to the depth they have in a world
/// without biomes. Its bare wall is rock; on a bench the land's own ground lies.
#[test]
fn a_canyons_floor_is_its_own_in_every_land() {
    let registry = blocks();
    let terrain = terrain(&registry);
    let surfaces = Arc::new(surfaces());
    let plain = WorldGen::new(7);
    let lands = plain.clone().with_grounds_only(surfaces.clone());
    let place = |cover, water| Place {
        surface: SEA_LEVEL + 40,
        water,
        cover,
    };
    let deserts = biome(&registry, "cubara:desert").0;
    let meadows = biome(&registry, "cubara:alpine_meadow").0;
    let mut floors = 0;
    for cover in (0..9).map(Cover::from_u8) {
        let own = SurfaceId::of_floor(cover);
        floors += usize::from(own.is_some());
        for (biome, wet, step) in [deserts, meadows]
            .into_iter()
            .flat_map(|b| [(b, false, 0), (b, true, 0), (b, false, 5), (b, true, -5)])
        {
            let water = wet.then_some(SEA_LEVEL + 42);
            let at = place(cover, water);
            let mild = || climate(1200, 380, 100);
            let beside = || [at.surface + step; 4];
            let wears = surfaces.pick(at, Some(BiomeId(biome)), beside, mild, Bend::default);
            match (own, cover) {
                (Some(own), _) => assert_eq!(wears, own, "{at:?} in {biome}"),
                (None, Cover::Bare) => assert!(surfaces.get(wears).rock, "{at:?}"),
                (None, _) => assert!(wears >= SurfaceId::COMMON || wet, "{at:?}: {wears:?}"),
            }
            if own.is_none() {
                continue;
            }
            for depth in 0..=SOIL_DEPTH + 1 {
                let layer = |gen: &WorldGen, wears| {
                    gen.layer_on(wears, at.surface, cover, wet, at.surface - depth)
                };
                let (here, there) = (
                    layer(&lands, wears),
                    layer(&plain, SurfaceId::of_cover(cover)),
                );
                assert_eq!(here, there, "{at:?}, {depth} under it");
                if here != GroundLayer::Stone {
                    let block = |gen: &WorldGen| gen.loose(wears, here, &terrain);
                    assert_eq!(block(&lands), block(&plain), "{at:?}, {depth} under it");
                }
            }
        }
    }
    assert_eq!(floors, 6, "five loose grounds and lush grass");
}

/// The first grounds of the table are those every world has, in the terrain's own
/// blocks: a number means the same ground with biomes and without.
#[test]
fn every_world_has_the_first_grounds() {
    let registry = blocks();
    let terrain = terrain(&registry);
    let surfaces = surfaces();
    for id in (0..SurfaceId::COMMON.0).map(SurfaceId) {
        let ground = surfaces.get(id);
        let (top, sub) = match id.loose() {
            Some(k) => (terrain.loose[k], terrain.loose[k]),
            None => (terrain.grass, terrain.soil),
        };
        assert_eq!((ground.top, ground.sub), (top, sub), "{id:?}");
        assert_eq!(i32::from(ground.sub_depth), SOIL_DEPTH, "{id:?}");
        // Trees stand on the land's grass and on lush grass, on nothing loose.
        assert_eq!(ground.grows, id.loose().is_none(), "{id:?}");
        assert_eq!(ground.turf, id.loose().is_none(), "{id:?}");
    }
    assert_eq!(
        surfaces.own().next().map(|(id, _)| id),
        Some(SurfaceId::COMMON)
    );
}

/// Grounds that say what the world without biomes says: grass, three of soil,
/// stone, soil under water, and no rule that ever holds.
fn plain_surfaces(registry: &BlockRegistry) -> Surfaces {
    let trees = StructureRegistry::load(&assets().join("structures")).expect("assets/structures");
    let points = [
        BiomePoint::Climate { t: 1200, wet: 500 },
        BiomePoint::AboveTheTrees,
        BiomePoint::TooColdForTrees,
    ];
    let defs = points
        .into_iter()
        .enumerate()
        .map(|(i, at)| {
            let def = BiomeDef {
                name: format!("test:{i}"),
                at,
                ground: GroundDef {
                    top: "cubara:grass".into(),
                    sub: "cubara:soil".into(),
                    sub_depth: 3,
                },
                patch: None,
                bed: "cubara:soil".into(),
                trees: TreesDef {
                    share: 1,
                    mix: vec![("cubara:oak".into(), 1)],
                },
            };
            (PathBuf::from("test"), def)
        })
        .collect();
    let biomes = BiomeRegistry::from_defs(defs, registry, &trees).expect("biomes");
    let rules = SurfaceRulesDef {
        beach: BeachDef {
            above: 1,
            inland: 0,
            sand: "cubara:soil".into(),
            gravel: "cubara:soil".into(),
            gravel_under: 0,
            depth: 3,
            never: (0..3).map(|i| format!("test:{i}")).collect(),
        },
        shallows: 0,
        rock_step: 1_000_000,
    };
    let rules = SurfaceRules::from_def(&rules, registry).expect("rules");
    Surfaces::new(&biomes, registry, &rules)
}

/// **The new path carries what there is and changes nothing**: the same blocks
/// and the same far faces, the ground's number aside.
#[test]
fn one_biome_leaves_every_block_as_it_was() {
    let registry = blocks();
    let terrain = terrain(&registry);
    let plain = WorldGen::new(7);
    let grounds = plain
        .clone()
        .with_grounds_only(Arc::new(plain_surfaces(&registry)));
    assert!(grounds.surfaces().is_some() && plain.surfaces().is_none());
    let (cx, cz) = plain.shore_chunk();
    let mut wore = std::collections::BTreeSet::new();
    for (dx, dz) in [(0, 0), (1, 0), (0, 3), (-40, 25), (90, -60)] {
        let [x, z] = [(cx + dx) * 16, (cz + dz) * 16];
        let ground = plain.surface_height(x + 8, z + 8).div_euclid(16) * 16;
        for y in [ground - 16, ground, ground + 16] {
            let (a, b) = (
                plain.generate([x, y, z], 1, terrain),
                grounds.generate([x, y, z], 1, terrain),
            );
            assert!(same(&a, &b), "the chunk at {x}, {y}, {z}");
        }
        let y = ground.div_euclid(64) * 64;
        let (a, b) = (
            plain.generate_aniso([x, y, z], 4, 4, terrain),
            grounds.generate_aniso([x, y, z], 4, 4, terrain),
        );
        assert_eq!(a, b, "the node at {x}, {y}, {z}");
        for (i, j) in [(0, 0), (5, 11), (15, 15)] {
            wore.insert(grounds.surface_at(x + i, z + j));
        }
    }
    assert!(
        wore.iter().any(|&w| w != SurfaceId::PLAIN),
        "no ground was asked"
    );
    for level in [0, 1, 4] {
        let side = 32 << level;
        let key = PatchKey::new(
            level,
            (cx * 16).div_euclid(side),
            (cz * 16).div_euclid(side),
        );
        let (a, b) = (far::generate(&plain, key), far::generate(&grounds, key));
        assert_eq!(a.tops, b.tops, "{key:?}");
        let bare: Vec<_> = b
            .faces
            .iter()
            .map(|f| far::Face { surface: 0, ..*f })
            .collect();
        // A wall or a top may merge less where two grounds meet; with one
        // biome the bed is another ground of the same blocks.
        let (one, other) = (covered(&a.faces), covered(&bare));
        let only = |of: &[far::Face], not: &[far::Face]| {
            let missing = of.iter().filter(|f| !not.contains(f));
            missing
                .take(6)
                .map(|f| format!("{f:?}"))
                .collect::<Vec<_>>()
        };
        assert!(
            one == other,
            "{key:?}: without grounds {:#?}, with them {:#?}",
            only(&one, &other),
            only(&other, &one)
        );
    }
}

fn same(a: &Chunk, b: &Chunk) -> bool {
    const N: usize = Chunk::SIZE;
    (0..N * N * N).all(|i| {
        let l = (i % N, i / N % N, i / (N * N));
        a.get(l.0, l.1, l.2) == b.get(l.0, l.1, l.2)
    })
}

/// The faces cut into their unit pieces along the grid, so that two meshes that
/// merge differently compare equal where they show the same.
fn covered(faces: &[far::Face]) -> Vec<far::Face> {
    let mut out: Vec<far::Face> = Vec::new();
    for f in faces {
        for j in f.j0..f.j1.max(f.j0 + 1) {
            for i in f.i0..f.i1.max(f.i0 + 1) {
                let (i1, j1) = (i + u8::from(f.i1 > f.i0), j + u8::from(f.j1 > f.j0));
                out.push(far::Face {
                    i0: i,
                    j0: j,
                    i1,
                    j1,
                    ..*f
                });
            }
        }
    }
    out.sort_by_key(|f| (f.dir as u8, f.i0, f.j0, f.top, f.rise, f.border));
    out
}

/// **A chunk that asks once is right** (§6.3): where the four corners and the
/// bend's bounds say one biome, every column of the chunk has it.
#[test]
fn a_chunk_that_asks_once_is_right() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let at_row = |x: i32, z: i32| gen.biome_at(x, z);
    // Borders along a line of columns, far apart.
    let at = |x: i32| at_row(x, 0);
    let mut borders = Vec::new();
    let mut last = at(0);
    let mut x = 0;
    while borders.len() < 12 && x < 1_000_000 {
        x += 256;
        let here = at(x);
        if here != last {
            borders.push(x - 128);
            x += 4_096;
            last = at(x);
        } else {
            last = here;
        }
    }
    assert!(borders.len() >= 4, "{} borders", borders.len());
    let (mut once, mut per_column, mut mixed) = (0, 0, 0);
    // Along each border, row after row: the chunks right at it, where only
    // the bend says which side a column is on.
    for &border in borders.iter().take(8) {
        for (row, c) in (0..24).flat_map(|row| (-3..=3).map(move |c| (row, c))) {
            let z0 = (row - 12) * 48;
            // Where the biome changes along this row, to the column.
            let (mut west, mut east) = (border - 384, border + 384);
            let first = at_row(west, z0);
            while east - west > 1 {
                let mid = west + (east - west) / 2;
                if at_row(mid, z0) == first {
                    west = mid;
                } else {
                    east = mid;
                }
            }
            let x0 = (east + c * 16).div_euclid(16) * 16;
            let tile = gen.tiled([x0, z0], [x0 + 15, z0 + 15]);
            let columns = (0..256).map(|i| (x0 + i % 16, z0 + i / 16));
            let heights: Vec<i32> = columns
                .clone()
                .map(|(x, z)| tile.surface_height(x, z))
                .collect();
            let lo = *heights.iter().min().expect("256 columns");
            let hi = *heights.iter().max().expect("256 columns");
            let answer = tile.biome_of_square([x0, z0], 16, lo, hi);
            let all: std::collections::BTreeSet<u8> = columns
                .map(|(x, z)| tile.biome_at(x, z).expect("a biome").0)
                .collect();
            mixed += usize::from(all.len() > 1);
            match answer {
                Some(biome) => {
                    once += 1;
                    assert_eq!(
                        all.iter().copied().collect::<Vec<_>>(),
                        vec![biome.0],
                        "the chunk at {x0}, {z0}"
                    );
                }
                None => per_column += 1,
            }
        }
    }
    eprintln!("once {once}, per column {per_column}, of those with two biomes {mixed}");
    assert!(once > 50 && mixed > 0, "once {once}, mixed {mixed}");
}

/// **A chunk's columns wear what they wear alone**: the chunk asks its biome once, its
/// climate by the row and the columns round it only where a rule comes to them, and
/// none of that may show. The chunks from the lowest ground to the highest over a beach
/// and its sea, a border, a cliff (whose top lies far over a chunk that holds its foot)
/// and a bank.
#[test]
fn a_chunk_wears_what_its_columns_do() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let deepest = gen.deepest_loose();
    let place = |eye: Option<places::Eye>| {
        let [x, _, z] = eye.expect("a place").at;
        [x as i32, z as i32]
    };
    let (from, to) = places::beach(&gen).expect("a beach");
    let bank = (0..)
        .map(|k| [k * 48, 9_000])
        .find(|&[x, z]| gen.column(x, z).flow > 0)
        .expect("a river");
    let spots = [
        place(Some(from)),
        place(Some(to)),
        place(places::biome_border(&gen)),
        place(places::bare_flank(&gen)),
        bank,
    ];
    let (mut wore, mut sheer) = (std::collections::BTreeSet::new(), 0);
    for [x, z] in spots {
        for (dx, dz) in (-2..3).flat_map(|i| (-2..3).map(move |j| (i, j))) {
            let [x0, z0] = [x + dx * 32, z + dz * 32].map(|v| v.div_euclid(16) * 16);
            let columns = (0..256).map(|i| [x0 + i % 16, z0 + i / 16]);
            let tile = gen.tiled([x0 - 1, z0 - 1], [x0 + 16, z0 + 16]);
            let alone: Vec<(i32, SurfaceId)> = columns
                .map(|[x, z]| (tile.surface_height(x, z), tile.surface_at(x, z)))
                .collect();
            let lowest = alone.iter().map(|c| c.0).min().expect("256 columns");
            let highest = alone.iter().map(|c| c.0).max().expect("256 columns");
            let chunks = (lowest - deepest).div_euclid(16)..=highest.div_euclid(16);
            for y0 in chunks.map(|y| y * 16) {
                let worn = gen.chunk_wears([x0, y0, z0]);
                let shown = |surface: i32| (y0..y0 + 16 + deepest).contains(&surface);
                sheer += usize::from(alone.iter().any(|c| shown(c.0)) && !shown(highest));
                for (i, &(surface, own)) in alone.iter().enumerate() {
                    if shown(surface) {
                        let at = (i % 16, i / 16);
                        assert_eq!(worn[i], own, "{at:?} of the chunk at {x0}, {y0}, {z0}");
                        wore.insert(own);
                    }
                }
            }
        }
    }
    assert!(wore.len() >= 5 && sheer > 0, "{wore:?}, {sheer} on a cliff");
}

/// **A wide far quad is the land that lies under it** (§10): it asks its climate once
/// and no column of it for its neighbours, so what it names is held against 36 of its
/// columns as the voxels have them. The ground it names is one that a good part of them
/// wear, and over a patch as much of its tops is bare rock as of theirs.
#[test]
fn a_wide_quad_is_the_land_under_it() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let grounds = Arc::clone(gen.surfaces().expect("biomes"));
    let place = |eye: Option<places::Eye>| {
        let [x, _, z] = eye.expect("a place").at;
        [x as i64, z as i64]
    };
    let spots = [
        ("a border", place(places::biome_border(&gen))),
        ("a flank", place(places::bare_flank(&gen))),
        ("a coast", place(places::beach(&gen).map(|(from, _)| from))),
    ];
    let mut named = std::collections::BTreeSet::new();
    for level in [5, 7] {
        for (name, [x, z]) in spots {
            let key = PatchKey::containing(level, x, z);
            let patch = far::generate(&gen, key);
            let q = key.quad() as i32;
            let [ox, oz] = key.origin().map(|v| v as i32);
            let (mut dry, mut foreign, mut most) = (0, 0, 0);
            let [mut bare, mut shown] = [0.0; 2];
            for k in 0..256 {
                let [i, j] = [k % 16 * 2, k / 16 * 2];
                if patch.water_at(i, j).is_some() {
                    continue;
                }
                let own = patch.ground[(j * 32 + i) as usize];
                let mut wear = [0; super::biome::MAX_SURFACES];
                for (x, z) in WorldGen::sample_columns(ox + i * q, oz + j * q, q, 6) {
                    wear[usize::from(gen.surface_at(x, z).0)] += 1;
                }
                let rock = (0..).zip(grounds.all()).filter(|(_, ground)| ground.rock);
                let rock: i32 = rock
                    .map(|(id, _): (usize, _)| std::mem::take(&mut wear[id]))
                    .sum();
                bare += f64::from(rock) / 36.0;
                shown += 1.0 - f64::from(own.top[0].max(own.top[1])) / 255.0;
                if rock < 30 {
                    let has = wear[usize::from(own.surface)];
                    dry += 1;
                    foreign += i32::from(4 * has < 36 - rock);
                    most += i32::from(Some(&has) == wear.iter().max());
                    named.insert(own.surface);
                }
            }
            let [bare, shown] = [bare, shown].map(|sum| sum / f64::from(dry.max(1)));
            eprintln!(
                "quads of {q} at {name}: {dry} dry, {most} wear what most of their columns do, \
                 {foreign} what under a quarter does; bare {shown:.3} for {bare:.3}"
            );
            assert!(
                foreign * 50 <= dry,
                "quads of {q} at {name}: {foreign} of {dry}"
            );
            assert!(
                most * 10 >= dry * 9,
                "quads of {q} at {name}: {most} of {dry}"
            );
            assert!(
                (bare - shown).abs() <= 0.05,
                "quads of {q} at {name}: {shown} for {bare}"
            );
        }
    }
    assert!(named.len() >= 5, "only {named:?} were named");
}

/// **A coarse node's sand is sand under its top row too.** A node asks nothing of a
/// row deeper than any loose ground lies; every row above that it must ask, or a
/// desert's sides are the land's own soil from afar.
#[test]
fn a_coarse_node_in_the_desert_has_no_soil() {
    let registry = blocks();
    let terrain = terrain(&registry);
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let table = Arc::clone(gen.surfaces().expect("biomes"));
    let desert = |x: i32, z: i32| {
        gen.surface_height(x, z) > SEA_LEVEL + 8
            && table.get(gen.surface_at(x, z)).top == table.sand()
    };
    // A node of level 1 with desert all over it and round it.
    let round = [-4, 8, 16, 24, 36];
    let [x, z] = (0..200 * 200)
        .map(|k| [(k % 200 - 100) * 384, (k / 200 - 100) * 384])
        .find(|&[x, z]| {
            round
                .iter()
                .all(|&i| round.iter().all(|&j| desert(x + i, z + j)))
        })
        .expect("a desert");
    let pos = [x, gen.surface_height(x + 16, z + 16), z].map(|v| v.div_euclid(32));
    let node = NodeKey { level: 1, pos };
    let chunk = gen.generate_aniso(
        node.world_origin(),
        node.extent_chunks(),
        node.cell_height_blocks(),
        terrain,
    );
    let (mut sand, mut soil) = (0, 0);
    for k in 0..16 * 16 * 16 {
        let block = chunk.get(k % 16, k / 256, k / 16 % 16);
        sand += u32::from(block == table.sand());
        soil += u32::from(block == terrain.soil || block == terrain.grass);
    }
    assert!(sand > 0, "no sand in the node at {x}, {z}");
    assert_eq!(soil, 0, "{sand} of sand in the node at {x}, {z}");
}

/// The table holds every ground the files name, and the far face can name each.
#[test]
fn every_ground_has_a_number_under_32() {
    let surfaces = surfaces();
    let all = surfaces.all();
    assert!(all.len() <= super::biome::MAX_SURFACES, "{}", all.len());
    assert_eq!(all.iter().filter(|s| s.rock).count(), 1);
    let distinct: Vec<&Surface> = all.iter().collect();
    eprintln!("{} grounds", distinct.len());
}

/// **A wide quad turns to rock with its fall** (§10), by the steeper of its two ways,
/// its walls far more than its top, and a quad whose columns are asked one by one
/// not at all.
#[test]
fn a_wide_quad_turns_to_rock_with_its_fall() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    // Tops to the east, west, south and north of a quad of 64: a fall of `f` blocks a
    // block stands `128 f` between two of them.
    let of = |drop: i32| gen.bare_rock(64, [drop, 0, 7, 7]);
    let near = |drop: i32, [top, wall]: [f32; 2]| {
        let [t, w] = of(drop);
        assert!(
            (t - top).abs() < 1e-3 && (w - wall).abs() < 1e-3,
            "{drop}: {t} {w}"
        );
    };
    near(0, [0.0, 0.0]);
    near(32, [0.0, 0.0]);
    near(128, [0.035, 0.3808]);
    near(256, [0.1, 0.9]);
    near(999, [0.1, 0.9]);
    assert_eq!(gen.bare_rock(64, [7, 7, 0, 128]), of(128));
    assert_eq!(gen.bare_rock(PICKED_GROUND, [999, 0, 0, 0]), [0.0, 0.0]);
    assert_eq!(WorldGen::new(7).bare_rock(64, [999, 0, 0, 0]), [0.0, 0.0]);
}

/// Where the steepest dry wide quads of three worlds lie, by seed, as a search through
/// 49 km square of each found them: the land of its own, no canyon's, falls up to two
/// and a half blocks a block over 32 blocks there. Seed 7 has none that passes one.
const STEEPEST: [(u64, [i32; 2]); 3] = [
    (77, [-14_560, -23_904]),
    (1_234, [19_808, -23_008]),
    (9_001, [-12_704, -23_392]),
];

/// Of the columns of a wide quad: the share that wears bare rock, and the share of its
/// risers that is stone, **as the voxels have them**: asked in squares of 16, where
/// every column is asked for its neighbours.
fn as_the_voxels_bare(gen: &WorldGen, [x0, z0]: [i32; 2], q: i32) -> (f64, f64) {
    let tile = gen.tiled([x0 - 2, z0 - 2], [x0 + q + 1, z0 + q + 1]);
    let tile = tile.remembering();
    let grounds = tile.surfaces().expect("biomes");
    let rock = WorldGen::sample_columns(x0, z0, q, q)
        .filter(|&(x, z)| grounds.get(tile.surface_at(x, z)).rock)
        .count();
    let (mut stone, mut all) = (0.0, 0.0);
    for k in 0..(q / 16) * (q / 16) {
        let [x, z] = [x0 + k % (q / 16) * 16, z0 + k / (q / 16) * 16];
        for side in tile.ground_faces(x, z, 16, 16).sides {
            stone += f64::from(side[2]);
            all += side.iter().map(|&a| f64::from(a)).sum::<f64>();
        }
    }
    (rock as f64 / f64::from(q * q), stone / f64::max(all, 1.0))
}

/// The dry steep quads of the patches of `level` round a place, the land's own: of each
/// its fall by the far tops, its lowest column, and what the far quad says is stone of
/// its top and of its walls.
fn steep_quads(
    gen: &WorldGen,
    level: u32,
    [x, z]: [i32; 2],
    ring: i32,
    from: f64,
) -> Vec<(f64, [i32; 2], f64, f64)> {
    let q = 1i32 << level;
    let mut out = Vec::new();
    let side = 2 * ring + 1;
    for k in 0..side * side {
        let [px, pz] = [
            x.div_euclid(32 * q) + k % side - ring,
            z.div_euclid(32 * q) + k / side - ring,
        ];
        let patch = far::generate(gen, PatchKey::new(level, px, pz));
        for k in 0..1_024 {
            let (i, j) = (k % 32, k / 32);
            let row = far::TOPS_SIDE;
            let at = (j as usize + 1) * row + i as usize + 1;
            let top = |k: usize| f64::from(patch.tops[k]);
            let along = |step: usize| (top(at + step) - top(at - step)).abs();
            let fall = along(1).max(along(row)) / f64::from(2 * q);
            if fall < from || patch.water_at(i, j).is_some() {
                continue;
            }
            let [x0, z0] = [(px * 32 + i) * q, (pz * 32 + j) * q];
            let own_land = WorldGen::sample_columns(x0, z0, q, 8)
                .filter(|&(x, z)| gen.column(x, z).cover == Cover::Land)
                .count();
            if own_land < 58 {
                continue;
            }
            let own = patch.ground[(j * 32 + i) as usize];
            let stone_of =
                |[surface, soil]: [u8; 2]| 1.0 - (f64::from(surface) + f64::from(soil)) / 255.0;
            let down = [at + 1, at - 1, at + row, at - row];
            let down = down.map(|beside| (top(at) - top(beside)).max(0.0));
            let shown: f64 = down.iter().sum();
            let walls = down.iter().zip(own.sides);
            let wall: f64 = walls.map(|(d, side)| d * stone_of(side)).sum();
            out.push((fall, [x0, z0], stone_of(own.top), wall / shown.max(1.0)));
        }
    }
    out
}

/// **A steep wide quad bares what the land under it does** (§10): it asks no column
/// for its neighbours, so its rock comes from its fall, and is held against what the
/// voxels bare under the same quads: the tops and, far more, the walls.
#[test]
fn a_steep_quad_bares_what_the_land_under_it_does() {
    let grounds = Arc::new(surfaces());
    let mut sum = [0.0f64; 5];
    for (seed, at) in STEEPEST {
        let gen = WorldGen::new(seed).with_biomes(Arc::clone(&grounds));
        for (_, from, top, wall) in steep_quads(&gen, 5, at, 0, 0.75).into_iter().take(8) {
            let (bare, stone) = as_the_voxels_bare(&gen, from, 32);
            let add = [1.0, bare, stone, top, wall];
            sum.iter_mut().zip(add).for_each(|(sum, v)| *sum += v);
        }
    }
    let [quads, bare, stone, top, wall] = sum;
    let [bare, stone, top, wall] = [bare, stone, top, wall].map(|v| v / quads);
    eprintln!("{quads} steep quads: tops {top:.3} for {bare:.3}, walls {wall:.3} for {stone:.3}");
    assert!(quads >= 12.0, "only {quads} steep quads");
    assert!((bare - top).abs() <= 0.04, "tops {top} for {bare}");
    assert!((stone - wall).abs() <= 0.15, "walls {wall} for {stone}");
}

/// **How much bare rock a steep slope of level 0 shows, by the fall of the wide quad
/// over it**: what the far quads' line is drawn through ([`WorldGen::bare_rock`]),
/// at the places of [`STEEPEST`].
#[test]
#[ignore = "a measurement; prints its table"]
fn what_a_slope_bares() {
    let grounds = Arc::new(surfaces());
    for level in [5, 6] {
        let q = 1i32 << level;
        // By the fall in quarters of a block a block: quads, then the sums.
        let mut bins = std::collections::BTreeMap::<i32, [f64; 5]>::new();
        for (seed, at) in STEEPEST {
            let gen = WorldGen::new(seed).with_biomes(Arc::clone(&grounds));
            for (fall, from, top, wall) in steep_quads(&gen, level, at, 1, 0.75) {
                let (bare, stone) = as_the_voxels_bare(&gen, from, q);
                let bin = bins.entry((fall * 4.0).floor() as i32).or_default();
                let add = [1.0, bare, stone, top, wall];
                bin.iter_mut().zip(add).for_each(|(sum, v)| *sum += v);
            }
        }
        println!(
            "\nquads of {q}: fall | quads | bare tops | stone walls | the quad's: tops, walls"
        );
        for (fall, [quads, bare, stone, top, wall]) in bins {
            println!(
                "{:.2} | {quads} | {:.3} | {:.3} | {:.3} {:.3}",
                f64::from(fall) / 4.0,
                bare / quads,
                stone / quads,
                top / quads,
                wall / quads,
            );
        }
    }
}
