//! `--biomes off|wood|on`: the lands of `docs/BIOMES.md` before the game has them. `wood`
//! is the land under one giant forest of oaks (that design's step 1), `on` the land with
//! the biomes, what their ground wears and their own trees (its steps 2 to 5). With `--screenshot`, and
//! for the window with a test world (`--world <dir>`); the wood with the benches too. It
//! goes with step 8.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubara_render::aggregate::Materials;
use cubara_render::materials::Palette;
use cubara_voxel::{BiomeRegistry, StructureRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::wood::Wood;
use cubara_world::{World, WorldGen, SOIL_DEPTH};

/// Which land the worlds of this run have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Biomes {
    /// The game's own.
    #[default]
    Off,
    /// The game's own under one giant forest.
    Wood,
    /// The biomes, each on its own ground with its own trees.
    On,
}

impl Biomes {
    /// Whether woods grow there: other trees than the game's, in colours of their own.
    pub fn has_woods(self) -> bool {
        self != Self::Off
    }

    /// The colours it is drawn in.
    pub fn palette(self) -> Palette {
        Palette {
            wood: self.has_woods(),
            lands: self == Self::On,
            ..Palette::default()
        }
    }
}

/// What the command line asks for.
pub fn asked_for(args: &[String]) -> Result<Biomes, String> {
    let Some(i) = args.iter().position(|a| a == "--biomes") else {
        return Ok(Biomes::Off);
    };
    match args.get(i + 1).map(String::as_str) {
        Some("off") => Ok(Biomes::Off),
        Some("wood") => Ok(Biomes::Wood),
        Some("on") => Ok(Biomes::On),
        _ => Err("--biomes takes one word: off, wood or on".into()),
    }
}

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// The game's table of grounds, from its files.
fn surfaces() -> Surfaces {
    let registry = cubara_render::load_registry();
    Surfaces::load(&assets(), &registry).expect("assets/biomes and assets/worldgen must load")
}

/// What grows in the world: with `woods` its oak is the larger one of those.
pub fn structures(woods: bool) -> StructureRegistry {
    let structures = crate::game::load_structure_registry();
    if woods {
        structures.in_a_wood()
    } else {
        structures
    }
}

/// The trees of a world: one forest of the oaks of `assets/biomes`' giant forest over all
/// of the land, or with `lands` those each land names.
fn forest(lands: bool) -> Wood {
    let registry = cubara_server::assets::load_block_registry();
    let biomes = BiomeRegistry::load(&assets().join("biomes"), &registry, &structures(false))
        .expect("assets/biomes must load");
    let of = if lands {
        Wood::of_the_lands
    } else {
        Wood::giant_forest
    };
    of(&registry, &biomes, &structures(true)).expect("the trees the biomes name")
}

/// `world` on the land asked for, or as it is.
pub fn world(world: World, biomes: Biomes) -> World {
    match biomes {
        Biomes::Off => world,
        Biomes::Wood => world.with_wood(forest(false)),
        Biomes::On => world
            .with_biomes(Arc::new(surfaces()))
            .with_wood(forest(true)),
    }
}

/// The world a bench measures: the game's own, and under `--biomes` what that asks for.
pub fn world_of_the_bench(biomes: Biomes) -> World {
    world(World::new(), biomes)
}

/// What the far terrain draws the world of `gen` in, under `palette`: what every world
/// is drawn in ([`far_streaming::far_materials`](crate::far_streaming::far_materials)),
/// the grounds of its biomes where it has them, and under a wood the wood's own colours.
pub fn far_materials(gen: &WorldGen, palette: &Palette) -> Materials {
    let palette = &Palette {
        wood: gen.wood().is_some(),
        lands: gen.surfaces().is_some(),
        ..*palette
    };
    let mut materials = cubara_render::far::ground_materials_in(SOIL_DEPTH as f32, palette);
    if let Some(wood) = gen.wood() {
        let registry = cubara_render::load_registry();
        let trees = structures(true);
        // (A kind counts by its weight and by how much of the sky its crowns take.)
        let lands = (0u8..).zip(wood.lands.iter()).map(|(land, stock)| {
            let wide = |kind: u8| wood.crowns.bounds_of(kind.into()).1.pow(2) as f32;
            let of = |&(kind, weight): &(u8, u32)| (kind.into(), weight as f32 * wide(kind));
            let row = cubara_world::far_wood::row_of(cubara_world::wood::Whose::Land(land), 0);
            (row, stock.mix.iter().map(of).collect())
        });
        materials = cubara_render::far::with_woods(materials, &trees, &registry, lands, palette);
    }
    let Some(surfaces) = gen.surfaces() else {
        return materials;
    };
    let own = surfaces.own().map(|(id, ground)| {
        let blocks = cubara_render::far::GroundBlocks {
            top: ground.top,
            sub: ground.sub,
            patches: ground.mixed,
        };
        (id.0, blocks)
    });
    let registry = cubara_render::load_registry();
    cubara_render::far::with_grounds(materials, own, &registry, palette)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::Face;
    use glam::Vec3;

    /// A word it does not know is refused: a picture of the world without them
    /// would look like an answer.
    #[test]
    fn the_flag_takes_one_word() {
        let asked = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            asked_for(&args)
        };
        assert_eq!(asked(&["cubara"]), Ok(Biomes::Off));
        assert_eq!(asked(&["cubara", "--biomes", "off"]), Ok(Biomes::Off));
        assert_eq!(asked(&["cubara", "--biomes", "wood"]), Ok(Biomes::Wood));
        assert_eq!(asked(&["cubara", "--biomes", "on"]), Ok(Biomes::On));
        assert!(asked(&["cubara", "--biomes"]).is_err());
        assert!(asked(&["cubara", "--biomes", "woods"]).is_err());
    }

    /// Switched on, the world wears its grounds and the far terrain has a colour
    /// for each; off, neither.
    #[test]
    fn the_flag_reaches_the_world_and_the_far_colours() {
        let off = world(World::new(), Biomes::Off);
        assert!(off.worldgen().surfaces().is_none());
        let plain = crate::far_streaming::far_materials();
        assert_eq!(far_materials(off.worldgen(), &Palette::default()), plain);
        let on = world(World::new(), Biomes::On);
        let table = on.worldgen().surfaces().expect("grounds");
        let materials = far_materials(on.worldgen(), &Palette::default());
        let registry = cubara_render::load_registry();
        let mean = |block, face| {
            let texture = registry.texture_for_face(block, face);
            let mean = cubara_render::materials::mean_color(texture.expect("a texture"));
            Vec3::from(mean.expect("its picture"))
        };
        let (mut seen, mut mixed) = (0, 0);
        for (id, ground) in table.own().filter(|(_, ground)| !ground.rock) {
            // A land with patches is, from afar, the mean of both: on its top and on
            // the sides of its steps.
            let drawn = cubara_render::far::ground_of(&materials, id.0);
            for (face, drawn) in [(Face::PosY, drawn.top), (Face::PosX, drawn.side)] {
                let own = mean(ground.top, face);
                let want = ground.mixed.map_or(own, |(patch, share)| {
                    own.lerp(mean(patch, face), share as f32 / 1000.0)
                });
                assert_eq!(drawn, want, "{id:?} {face:?}");
            }
            seen += 1;
            mixed += usize::from(ground.mixed.is_some());
        }
        assert!(seen >= 10, "a ground for each biome: {seen}");
        assert_eq!(
            mixed, 4,
            "heath on the tundra, moss in the taiga, flowers in the high meadow, mud in the swamp"
        );
        // (Of its lush grass the colours: where woods stand its trees are the land's.)
        let every = usize::from(cubara_render::far::LUSH);
        let mut old = plain.grounds.0;
        old[every].trees = 1.0;
        assert_eq!(
            materials.grounds.0[..=every],
            old[..=every],
            "a biome recoloured a canyon's floor"
        );
    }

    /// **The ten lands are told apart at a glance** (`docs/BIOMES.md` §7.4), by the colour
    /// the far terrain draws each in: no two closer than 0.035 in OKLab, where 0.02 is what
    /// an eye just sees. Chosen, not derived: the closest are the moss of the giant forest
    /// and the swamp from afar, its grass and its mud in one colour.
    #[test]
    fn no_two_lands_have_nearly_the_same_colour() {
        const APART: f32 = 0.035;
        let gen = world(World::new(), Biomes::On).worldgen().clone();
        let table = gen.surfaces().expect("grounds").clone();
        let materials = far_materials(&gen, &Palette::default());
        // A linear colour as the eye weighs it.
        let seen = |c: Vec3| {
            let cones = Vec3::new(
                c.dot(Vec3::new(0.412_221_5, 0.536_332_5, 0.051_446)),
                c.dot(Vec3::new(0.211_903_5, 0.680_699_5, 0.107_397)),
                c.dot(Vec3::new(0.088_302_5, 0.281_718_8, 0.629_978_7)),
            )
            .map(f32::cbrt);
            Vec3::new(
                cones.dot(Vec3::new(0.210_454_3, 0.793_617_8, -0.004_072)),
                cones.dot(Vec3::new(1.977_998_5, -2.428_592_2, 0.450_593_7)),
                cones.dot(Vec3::new(0.025_904, 0.782_771_8, -0.808_675_8)),
            )
        };
        let lands: Vec<Vec3> = (0..10)
            .map(|k| table.from_afar(cubara_world::biome::BiomeId(k)))
            .map(|id| seen(cubara_render::far::ground_of(&materials, id.0).top))
            .collect();
        for (a, one) in lands.iter().enumerate() {
            for (b, other) in lands.iter().enumerate().skip(a + 1) {
                let apart = one.distance(*other);
                assert!(apart > APART, "lands {a} and {b}: {apart:.3} apart");
            }
        }
        // Near by, the pictures themselves: no turf may be taken for the bare soil or
        // for sand, nor the meadow's grass above the trees for the plain one.
        let tile = |name: &str| {
            seen(Vec3::from(
                cubara_render::materials::mean_color(name).expect("its picture"),
            ))
        };
        let turfs = [
            "grass_top",
            "alpine_grass_top",
            "podzol_top",
            "forest_moss_top",
            "jungle_grass_top",
            "savanna_grass_top",
            "dry_grass_top",
            "tundra_lichen_top",
            "tundra_heath_top",
        ];
        let pairs = turfs
            .iter()
            .flat_map(|&turf| [(turf, "soil"), (turf, "sand")])
            .chain([("alpine_grass_top", "grass_top")]);
        for (one, other) in pairs {
            let apart = tile(one).distance(tile(other));
            assert!(apart > APART, "{one} and {other}: {apart:.3} apart");
        }
    }

    /// **The client's copy of its server's world is of that world's land**: from the
    /// start, after New World and after a load. Each time it is made anew, and made over
    /// the maps alone it had grass where the server has sand, and no wood where the server
    /// has one.
    #[test]
    fn the_clients_world_has_the_servers_land() {
        let root = std::env::temp_dir().join(format!("cubara-biomes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for biomes in [Biomes::Off, Biomes::Wood, Biomes::On] {
            let dir = root.join(format!("{biomes:?}"));
            let server = cubara_server::Server::over(world(World::new(), biomes));
            let mut game = crate::game::Game::over(crate::paths::SavePaths::for_tests(), server);
            let items = crate::game::load_item_registry();
            let recipes = crate::game::load_recipe_book(&items);
            game.set_assets(Arc::new(cubara_render::load_registry()), items, recipes);
            let wood = biomes.has_woods().then(|| forest(biomes == Biomes::On));
            let is_so = |game: &crate::game::Game, when: &str| {
                let land = game.world().worldgen();
                assert_eq!(land.surfaces().is_some(), biomes == Biomes::On, "{when}");
                assert_eq!(land.wood(), wood.as_ref(), "{biomes:?}, {when}");
            };
            is_so(&game, "at the start");
            game.new_world_in(&dir, 5, "test").expect("a new world");
            assert_eq!(game.world().seed(), 5);
            is_so(&game, "a new world");
            assert!(game.load_from(&dir));
            is_so(&game, "loaded");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
