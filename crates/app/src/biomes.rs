//! `--biomes off|wood|on`: the lands of `docs/BIOMES.md` before the game has them. `wood`
//! is the land under one giant forest of oaks (that design's step 1), `on` the land with
//! the biomes and what their ground wears (its steps 2 and 3). With `--screenshot`, and
//! for the window with a test world (`--world <dir>`); the wood with the benches too. It
//! goes with step 8.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubara_render::aggregate::Materials;
use cubara_render::materials::Palette;
use cubara_voxel::{BiomeRegistry, Face, StructureRegistry};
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
    /// The biomes, each on its own ground.
    On,
}

impl Biomes {
    /// Whether woods grow there: other trees than the game's, in colours of their own.
    pub fn has_woods(self) -> bool {
        self == Self::Wood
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

/// The forest: the oaks of `assets/biomes`' giant forest, over all of the land.
fn forest() -> Wood {
    let registry = cubara_server::assets::load_block_registry();
    let biomes = BiomeRegistry::load(&assets().join("biomes"), &registry, &structures(false))
        .expect("assets/biomes must load");
    Wood::giant_forest(&biomes, &structures(true)).expect("a giant forest of oaks")
}

/// `world` on the land asked for, or as it is.
pub fn world(world: World, biomes: Biomes) -> World {
    match biomes {
        Biomes::Off => world,
        Biomes::Wood => world.with_wood(forest()),
        Biomes::On => world.with_biomes(Arc::new(surfaces())),
    }
}

/// The two worlds `--bench wood` lays side by side: the game's, and that under the forest.
pub fn world_of_the_bench(wood: bool) -> World {
    let biomes = if wood { Biomes::Wood } else { Biomes::Off };
    world(World::new(), biomes)
}

/// What the far terrain draws the world of `gen` in, under `palette`: what every world
/// is drawn in ([`far_streaming::far_materials`](crate::far_streaming::far_materials)),
/// the grounds of its biomes where it has them, and under a wood the wood's own colours.
pub fn far_materials(gen: &WorldGen, palette: &Palette) -> Materials {
    let palette = &Palette {
        wood: gen.wood().is_some(),
        ..*palette
    };
    let materials = cubara_render::far::ground_materials_in(SOIL_DEPTH as f32, palette);
    let Some(surfaces) = gen.surfaces() else {
        return materials;
    };
    let registry = cubara_render::load_registry();
    let texture = |id, face| registry.texture_for_face(id, face).unwrap_or("");
    let own = surfaces.own().map(|(id, ground)| {
        let textures = [
            texture(ground.top, Face::PosY),
            texture(ground.top, Face::PosX),
            texture(ground.sub, Face::PosX),
        ];
        (id.0, textures)
    });
    cubara_render::far::with_grounds(materials, own, palette)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut seen = 0;
        for (id, ground) in table.own().filter(|(_, ground)| !ground.rock) {
            let texture = registry.texture_for_face(ground.top, Face::PosY);
            let own = cubara_render::materials::mean_color(texture.expect("a texture"));
            let drawn = cubara_render::far::ground_of(&materials, id.0).top;
            assert_eq!(Some(drawn.to_array()), own, "{id:?}");
            seen += 1;
        }
        assert!(seen >= 10, "a ground for each biome: {seen}");
        let every = cubara_render::far::LUSH;
        assert_eq!(
            materials.grounds.0[..=usize::from(every)],
            plain.grounds.0[..=usize::from(every)],
            "a biome recoloured a canyon's floor"
        );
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
            let wood = biomes.has_woods().then(forest);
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
