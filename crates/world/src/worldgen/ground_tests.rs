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
use super::{Cover, GroundLayer, TerrainBlocks, WorldGen, SEA_LEVEL, SOIL_DEPTH};
use crate::far::{self, PatchKey};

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
            beside: [surface, surface, beside, surface],
        };
        surfaces.get(surfaces.pick(biome, climate, at, Bend::default))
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
    let place = |cover, water, step| Place {
        surface: SEA_LEVEL + 40,
        water,
        cover,
        beside: [SEA_LEVEL + 40 + step; 4],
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
            let at = place(cover, water, step);
            let mild = climate(1200, 380, 100);
            let wears = surfaces.pick(BiomeId(biome), &mild, at, Bend::default);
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
            let answer = tile.biome_of_chunk(x0, z0, lo, hi);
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
