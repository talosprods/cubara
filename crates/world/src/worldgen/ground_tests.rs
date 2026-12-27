//! The tests of what the ground wears (`docs/BIOMES.md` §15, step 3).

use std::path::PathBuf;
use std::sync::Arc;

use cubara_voxel::biome::{
    BeachDef, BiomeDef, BiomePoint, BiomeRegistry, GroundDef, SurfaceRules, SurfaceRulesDef,
    TreesDef,
};
use cubara_voxel::{BlockRegistry, Chunk, StructureRegistry};

use super::biome::{patch_over, Air, Bend, BiomeId, Place, Surface, SurfaceId, Surfaces};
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
        let air = || Air::at_height(climate, surface);
        surfaces.get(surfaces.pick(at, || biome, beside, || climate.inland, air))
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

/// **A rule is asked only where it can hold** (§11): the biome, the four columns beside,
/// how far inland and the air cost more than all the rules together, and most columns
/// come to none of the rules that want them.
#[test]
fn a_rule_is_asked_only_where_it_can_hold() {
    let registry = blocks();
    let surfaces = surfaces();
    let grassland = biome(&registry, "cubara:grassland");
    let tundra = biome(&registry, "cubara:tundra");
    let asked = |surface: i32, water, cover, step: i32, biome, inland| {
        let asked = [0; 4].map(std::cell::Cell::new);
        let ask = |k: usize| asked[k].set(asked[k].get() + 1);
        let at = Place {
            surface,
            water,
            cover,
        };
        surfaces.pick(
            at,
            || {
                ask(0);
                biome
            },
            || {
                ask(1);
                [surface + step; 4]
            },
            || {
                ask(2);
                inland
            },
            || {
                ask(3);
                Air::at_height(&climate(1200, 380, inland), surface)
            },
        );
        asked.map(|asks| asks.get())
    };
    let (hill, sea) = (SEA_LEVEL + 40, Some(SEA_LEVEL));
    let (land, far) = (Cover::Land, 9_000);
    #[rustfmt::skip]
    let cases = [
        ("a canyon's sand", asked(hill, None, Cover::Sand, 0, grassland, 0), [0, 0, 0, 0]),
        ("a canyon's wall", asked(hill, None, Cover::Bare, 0, grassland, 0), [0, 0, 0, 0]),
        ("a deep bed", asked(SEA_LEVEL - 9, sea, land, 0, grassland, 0), [1, 0, 0, 0]),
        ("the shallows", asked(SEA_LEVEL - 2, sea, land, 0, grassland, 0), [1, 0, 0, 1]),
        ("a cliff", asked(hill, None, land, 5, grassland, 0), [0, 1, 0, 0]),
        ("a hill", asked(hill, None, land, 0, grassland, 0), [1, 1, 0, 0]),
        ("a hill of a land with patches", asked(hill, None, land, 0, tundra, 0), [1, 1, 0, 1]),
        ("a beach", asked(SEA_LEVEL, None, land, 0, grassland, 0), [1, 1, 1, 1]),
        ("low land", asked(SEA_LEVEL, None, land, 0, grassland, far), [1, 1, 1, 0]),
    ];
    for (what, asks, want) in cases {
        assert_eq!(
            asks, want,
            "{what} asked its biome, neighbours, sea and air"
        );
    }
}

/// **A land's patches lie where the air's patch value is over the line of their share**
/// (§7.1), on dry ground: another ground, three deep. A land without them has none, a
/// rule that goes before the biome goes before them, and a wide far quad wears neither
/// but the mean of both.
#[test]
fn a_land_wears_its_patches() {
    let registry = blocks();
    let id = |name: &str| registry.id_of(name).expect("a block");
    let surfaces = surfaces();
    let of = |name: &str, patch: i32, surface: i32, water| {
        let at = Place {
            surface,
            water,
            cover: Cover::Land,
        };
        let land = biome(&registry, name);
        let bend = Bend {
            t: 0,
            wet: 0,
            patch,
        };
        let air = || Air::at_height(&climate(1200, 380, 0), surface).bent(bend);
        let near = surfaces.pick(at, || land, || [surface; 4], || 0, air);
        let far = surfaces.pick_from_afar(at, land, 0, air);
        [near, far].map(|id| surfaces.get(id))
    };
    let hill = SEA_LEVEL + 40;
    // Under each patch itself, three deep; but a turf lies over its soil, as in its own land.
    for (land, top, sub, patch, share, under, deep) in [
        (
            "cubara:tundra",
            "cubara:tundra_lichen",
            "cubara:soil",
            "cubara:tundra_heath",
            300,
            "cubara:soil",
            2,
        ),
        (
            "cubara:alpine_meadow",
            "cubara:alpine_grass",
            "cubara:soil",
            "cubara:alpine_flowers",
            500,
            "cubara:soil",
            1,
        ),
        (
            "cubara:taiga",
            "cubara:podzol",
            "cubara:soil",
            "cubara:forest_moss",
            600,
            "cubara:soil",
            4,
        ),
        (
            "cubara:swamp",
            "cubara:grass",
            "cubara:mud",
            "cubara:mud",
            500,
            "cubara:mud",
            3,
        ),
    ] {
        let line = patch_over(share);
        let [bare, far] = of(land, line, hill, None);
        assert_eq!([bare.top, bare.sub], [id(top), id(sub)], "{land}");
        assert_eq!(far.mixed, Some((id(patch), share)), "{land}");
        assert_eq!(Surface { mixed: None, ..far }, bare, "{land}");
        let [patched, far] = of(land, line + 1, hill, None);
        assert_eq!([patched.top, patched.sub], [id(patch), id(under)], "{land}");
        assert_eq!(patched.sub_depth, deep, "{land}");
        assert_eq!(far.mixed, Some((id(patch), share)), "{land}");
        // Under water the land's bed, patch or no patch.
        let wet = of(land, line + 1, hill, Some(hill + 9));
        assert_eq!(wet[0], wet[1], "{land}");
        assert_eq!(wet[0], of(land, line, hill, Some(hill + 9))[0], "{land}");
    }
    let [near, far] = of("cubara:steppe", 9_999, hill, None);
    assert_eq!((near.top, near), (id("cubara:dry_grass"), far));
    // A beach goes before the land.
    assert_eq!(
        of("cubara:tundra", 9_999, SEA_LEVEL, None)[0].top,
        id("cubara:sand")
    );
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
            let mild = || Air::at_height(&climate(1200, 380, 100), at.surface);
            let beside = || [at.surface + step; 4];
            let wears = surfaces.pick(at, || BiomeId(biome), beside, || 100, mild);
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
                pools: 0,
                bed: "cubara:soil".into(),
                trees: TreesDef {
                    share: 1,
                    groves: 0,
                    mix: vec![("cubara:oak".into(), 1)],
                },
                by_water: None,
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

/// Places on the borders of two biomes, to the column, at least 2 km from each other: along
/// rows 3 km apart through the middle of the world.
fn borders(gen: &WorldGen, n: usize) -> Vec<[i32; 2]> {
    let mut out: Vec<[i32; 2]> = Vec::new();
    for z in (0..).map(|k| (k + 1) / 2 * (k % 2 * 2 - 1) * 3_000) {
        let at = |x: i32| gen.biome_at(x, z);
        let mut last = at(-60_000);
        for x in (-59_744..60_000).step_by(256) {
            let here = at(x);
            if here == std::mem::replace(&mut last, here) {
                continue;
            }
            let (mut west, mut east) = (x - 256, x);
            while east - west > 1 {
                let mid = west + (east - west) / 2;
                if at(mid) == here {
                    east = mid;
                } else {
                    west = mid;
                }
            }
            let far = |&[a, b]: &[i32; 2]| (a - east).abs().max((b - z).abs()) >= 2_000;
            if out.iter().all(far) {
                out.push([east, z]);
            }
            if out.len() == n {
                return out;
            }
        }
    }
    out
}

/// **A chunk that asks once is right** (§6.3): where the points round it say one biome,
/// every column of the chunk has it, asked for itself. 4,000 chunks on and beside borders.
#[test]
fn a_chunk_that_asks_once_is_right() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let grounds = Arc::clone(gen.surfaces().expect("biomes"));
    let (mut once, mut per_column, mut mixed) = (0, 0, 0);
    for [x, z] in borders(&gen, 32) {
        let [x0, z0] = [x - 96, z - 80].map(|v| v.div_euclid(16) * 16);
        let tile = gen.tiled([x0, z0], [x0 + 191, z0 + 175]);
        for (i, j) in (0..11).flat_map(|j| (0..12).map(move |i| (i * 16, j * 16))) {
            let [cx, cz] = [x0 + i, z0 + j];
            let columns = || (0..256).map(|k| [cx + k % 16, cz + k / 16]);
            let lowest = columns().map(|[x, z]| tile.surface_height(x, z)).min();
            let answer = tile.biome_of_square([cx, cz], 16, lowest.expect("columns"));
            let all: std::collections::BTreeSet<u8> = columns()
                .map(|at| grounds.biomes().pick(&tile.soaked_air(at)).0)
                .collect();
            mixed += usize::from(all.len() > 1);
            match answer {
                Some(biome) => {
                    once += 1;
                    let all: Vec<u8> = all.into_iter().collect();
                    assert_eq!(all, [biome.0], "the chunk at {cx}, {cz}");
                }
                None => per_column += 1,
            }
        }
    }
    eprintln!("once {once}, per column {per_column}, of those with two biomes {mixed}");
    assert!(once + per_column >= 4_000 && mixed > 300 && once > 2_000);
    // Hardly more columns are asked one by one than a border runs through.
    assert!(per_column <= 2 * mixed, "{per_column} for {mixed}");
}

/// **A border is bent and clean** (§6.3): over 256 blocks round each of 24 places on the
/// borders of two worlds no column and no handful of them lies loose in the other land,
/// the line runs straight for 64 blocks nowhere, and it is a good deal longer than the
/// shortest way: it has bays and tongues.
#[test]
fn a_border_is_bent_and_clean() {
    const SIDE: i32 = 256;
    /// The least columns a patch of one land in another has.
    const HANDFUL: usize = 16;
    let (mut length, mut shortest, mut longest) = (0, 0, (0, [0; 2]));
    let mut loose = Vec::new();
    for seed in [7, 1_234] {
        let gen = WorldGen::new(seed).with_biomes(Arc::new(surfaces()));
        for [x, z] in borders(&gen, 12) {
            let [x0, z0] = [x - SIDE / 2, z - SIDE / 2];
            let tile = gen.tiled([x0, z0], [x0 + SIDE - 1, z0 + SIDE - 1]);
            let land: Vec<u8> = (0..SIDE * SIDE)
                .map(|k| tile.biome_at(x0 + k % SIDE, z0 + k / SIDE))
                .map(|biome| biome.expect("a biome").0)
                .collect();
            let of = |x: i32, z: i32| land[(z * SIDE + x) as usize];
            // The border's edges along both ways, and how far it gets by them.
            for across in [false, true] {
                let at = |along: i32, k: i32| if across { of(along, k) } else { of(k, along) };
                let mut ahead = 0;
                for k in 1..SIDE {
                    let mut run = 0;
                    for along in 0..SIDE {
                        let [a, b] = [at(along, k - 1), at(along, k)];
                        run = if a == b { 0 } else { run + 1 };
                        length += i32::from(a != b);
                        ahead += i32::from(a < b) - i32::from(a > b);
                        longest = longest.max((run, [x0, z0]));
                    }
                }
                shortest += ahead.abs();
            }
            // The patches that lie wholly inside the square.
            let mut seen = vec![false; land.len()];
            for start in 0..land.len() {
                if std::mem::replace(&mut seen[start], true) {
                    continue;
                }
                let (mut open, mut size, mut inside) = (vec![start], 0, true);
                let mut beside = land[start];
                while let Some(k) = open.pop() {
                    let [x, z] = [k as i32 % SIDE, k as i32 / SIDE];
                    size += 1;
                    for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                        let [x, z] = [x + dx, z + dz];
                        if !(0..SIDE).contains(&x) || !(0..SIDE).contains(&z) {
                            inside = false;
                            continue;
                        }
                        let next = (z * SIDE + x) as usize;
                        if land[next] != land[k] {
                            beside = land[next];
                        } else if !std::mem::replace(&mut seen[next], true) {
                            open.push(next);
                        }
                    }
                }
                if inside {
                    let [i, j] = [start as i32 % SIDE, start as i32 / SIDE];
                    let lands = [land[start], beside];
                    loose.push((size, seed, x0 + i, z0 + j, lands));
                }
            }
        }
    }
    loose.sort_unstable();
    eprintln!(
        "{length} blocks of border for {shortest}, the longest straight run {longest:?}, {} loose \
         patches: {:?}",
        loose.len(),
        &loose[..loose.len().min(12)]
    );
    assert!(
        loose.first().is_none_or(|l| l.0 > HANDFUL),
        "{:?}",
        loose[0]
    );
    assert!(
        longest.0 <= 64,
        "straight for {} at {:?}",
        longest.0,
        longest.1
    );
    assert!(length * 10 >= shortest * 12, "{length} for {shortest}");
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
            let (mut dry, mut foreign, mut most) = (0, Vec::new(), 0);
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
                    // A land with patches is named as one, and is both of its grounds.
                    let named_as = grounds.all()[usize::from(own.surface)];
                    if let Some((patch, _)) = named_as.mixed {
                        let of = |ground: &Surface| {
                            let own_top = Surface {
                                mixed: None,
                                ..named_as
                            } == *ground;
                            own_top || ground.top == patch
                        };
                        let ids = (0..).zip(grounds.all()).filter(|(_, ground)| of(ground));
                        let both: i32 = ids.map(|(id, _)| std::mem::take(&mut wear[id])).sum();
                        wear[usize::from(own.surface)] = both;
                    }
                    let has = wear[usize::from(own.surface)];
                    dry += 1;
                    if 4 * has < 36 - rock {
                        let worn = (0..)
                            .zip(wear)
                            .filter(|(_, n)| *n > 0)
                            .collect::<Vec<(u8, i32)>>();
                        foreign.push(([ox + i * q, oz + j * q], own.surface, worn));
                    }
                    most += i32::from(Some(&has) == wear.iter().max());
                    named.insert(own.surface);
                }
            }
            let [bare, shown] = [bare, shown].map(|sum| sum / f64::from(dry.max(1)));
            eprintln!(
                "quads of {q} at {name}: {dry} dry, {most} wear what most of their columns do, \
                 {} what under a quarter does; bare {shown:.3} for {bare:.3}",
                foreign.len()
            );
            assert!(
                foreign.len() as i32 * 50 <= dry,
                "quads of {q} at {name}: {foreign:?} of {dry}"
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

/// The table holds every ground the files name, each once, and the far face can name each.
#[test]
fn every_ground_has_a_number_under_32() {
    let surfaces = surfaces();
    let all = surfaces.all();
    eprintln!("{} grounds", all.len());
    // Four stay free, for a volcano's dark ground and what a later land may need (§10).
    // The woods' leaves take none: their colours are a table of their own.
    assert!(all.len() + 4 <= super::biome::MAX_SURFACES, "{}", all.len());
    assert_eq!(all.iter().filter(|s| s.rock).count(), 1);
    // Beside the biomes' own, which keep a number each, no ground is there twice.
    let first = usize::from(surfaces.of_biome(BiomeId(0)).0) + 10;
    for (k, ground) in all.iter().enumerate().skip(first) {
        let same = all.iter().position(|s| s == ground);
        assert_eq!(same, Some(k), "{ground:?}");
    }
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
/// its fall by the far tops, its lowest column, what the far quad says is stone of
/// its top and of its walls, and what the voxels have under those walls: a wall
/// stands for the ground from the middle of its quad to the middle of the one below,
/// so the share of stone in level 0's risers facing its way there, each wall by
/// its height as in the far quad's.
fn steep_quads(
    gen: &WorldGen,
    level: u32,
    [x, z]: [i32; 2],
    ring: i32,
    from: f64,
) -> Vec<(f64, [i32; 2], f64, f64, f64)> {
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
            let between: f64 = (0..4)
                .filter(|&d| down[d] > 0.0)
                .map(|d| {
                    let [dx, dz] = crate::worldgen::GROUND_DIRECTIONS[d];
                    let [x, z] = [x0 + dx * q / 2, z0 + dz * q / 2];
                    let tile = gen.tiled([x - 2, z - 2], [x + q + 1, z + q + 1]);
                    let [surface, soil, stone] =
                        tile.remembering().ground_faces(x, z, q, q).sides[d];
                    down[d] * f64::from(stone / (surface + soil + stone).max(1.0))
                })
                .sum();
            let [wall, between] = [wall, between].map(|v| v / shown.max(1.0));
            out.push((fall, [x0, z0], stone_of(own.top), wall, between));
        }
    }
    out
}

/// **A steep wide quad bares what the land under it does** (§10): it asks no column
/// for its neighbours, so its rock comes from its fall, and is held against what the
/// voxels bare under the same ground: the tops under the same quads and, far more,
/// the walls between the middles of the quads each stands between.
/// (Measured on these quads' walls when the far walls came to show both quads'
/// risers: 0.899 drawn, 0.798 in level 0 between the middles; 0.406 by the
/// quad's own risers alone, 0.505 in level 0 in the quad's own square.)
#[test]
fn a_steep_quad_bares_what_the_land_under_it_does() {
    let grounds = Arc::new(surfaces());
    let mut sum = [0.0f64; 5];
    for (seed, at) in STEEPEST {
        let gen = WorldGen::new(seed).with_biomes(Arc::clone(&grounds));
        for (_, from, top, wall, stone) in steep_quads(&gen, 5, at, 0, 0.75).into_iter().take(8) {
            let (bare, _) = as_the_voxels_bare(&gen, from, 32);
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
            for (fall, from, top, wall, _) in steep_quads(&gen, level, at, 1, 0.75) {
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

/// **A drift's flowers are strewn**: one column of three, in no pattern that a shift of a
/// few blocks lays over itself; every other ground stays what it is.
#[test]
fn the_flowers_of_a_drift_are_strewn() {
    let registry = blocks();
    let surfaces = surfaces();
    let flowers = registry.id_of("cubara:alpine_flowers").expect("a block");
    let drift = (0..surfaces.all().len() as u8)
        .map(SurfaceId)
        .find(|&s| surfaces.get(s).top == flowers)
        .expect("the flowers' ground");
    let has = |x, z| surfaces.strewn(drift, [x, z]) == drift;
    let square = || (-48..48).flat_map(|x| (-48..48).map(move |z| (x, z)));
    let kept = square().filter(|&(x, z)| has(x, z)).count();
    assert!((2700..3450).contains(&kept), "{kept} of 9216");
    for (dx, dz) in (0..8).flat_map(|dx| (0..8).map(move |dz| (dx, dz))).skip(1) {
        let same = square()
            .filter(|&(x, z)| has(x, z) && has(x + dx, z + dz))
            .count();
        assert!(
            same * 2 < kept,
            "{same} of {kept} over themselves at {dx}, {dz}"
        );
    }
    let meadow = surfaces.strewn(
        drift,
        (0..).map(|x| [x, 0]).find(|&[x, z]| !has(x, z)).unwrap(),
    );
    assert_eq!(
        surfaces.get(meadow).top,
        registry.id_of("cubara:alpine_grass").expect("a block")
    );
    for other in (0..surfaces.all().len() as u8)
        .map(SurfaceId)
        .filter(|&s| s != drift)
    {
        assert!(
            (0..8).all(|x| surfaces.strewn(other, [x, 0]) == other),
            "{other:?}"
        );
    }
}

#[test]
#[ignore]
fn a_whole_mountains_lines_on_steep_quads() {
    let grounds = Arc::new(surfaces());
    for line in [
        [0.45, 1.75, 0.9],
        [0.45, 1.75, 0.45],
        [0.75, 1.75, 0.9],
        [1.0, 1.75, 0.9],
        [1.25, 2.0, 0.9],
        [8.0, 9.0, 0.0],
    ] {
        *crate::worldgen::wears::WALL_LINE.lock().unwrap() = line;
        let mut sum = [0.0f64; 3];
        for (seed, at) in STEEPEST {
            let gen = WorldGen::new(seed).with_biomes(Arc::clone(&grounds));
            for (_, _, _, wall, between) in steep_quads(&gen, 5, at, 0, 0.75).into_iter().take(8) {
                let add = [1.0, wall, between];
                sum.iter_mut().zip(add).for_each(|(sum, v)| *sum += v);
            }
        }
        println!(
            "STEEP {line:?}: walls {:.3} for {:.3}",
            sum[1] / sum[0],
            sum[2] / sum[0]
        );
    }
}
