//! `--biomes on`: the world with the biomes and what their ground wears
//! (`docs/BIOMES.md`), before the game has them. With `--screenshot`, and for
//! the window with a test world (`--world <dir>`). It goes with that design's
//! step 8.

use std::path::Path;
use std::sync::Arc;

use cubara_render::aggregate::Materials;
use cubara_render::materials::Palette;
use cubara_world::biome::Surfaces;
use cubara_world::{World, WorldGen, SOIL_DEPTH};

/// Whether the command line asks for them.
pub fn asked_for(args: &[String]) -> Result<bool, String> {
    let Some(i) = args.iter().position(|a| a == "--biomes") else {
        return Ok(false);
    };
    match args.get(i + 1).map(String::as_str) {
        Some("on") => Ok(true),
        _ => Err("--biomes takes one word: --biomes on".into()),
    }
}

/// The game's table of grounds, from its files.
fn surfaces() -> Surfaces {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = cubara_render::load_registry();
    Surfaces::load(&assets, &registry).expect("assets/biomes and assets/worldgen must load")
}

/// `world` with the biomes, or as it is.
pub fn world(world: World, biomes: bool) -> World {
    if biomes {
        world.with_biomes(Arc::new(surfaces()))
    } else {
        world
    }
}

/// What the far terrain draws the world of `gen` in, under `palette`: what every world
/// is drawn in ([`far_streaming::far_materials`](crate::far_streaming::far_materials)),
/// and the grounds of its biomes where it has them.
pub fn far_materials(gen: &WorldGen, palette: &Palette) -> Materials {
    let materials = cubara_render::far::ground_materials_in(SOIL_DEPTH as f32, palette);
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
        assert_eq!(asked(&["cubara"]), Ok(false));
        assert_eq!(asked(&["cubara", "--biomes", "on"]), Ok(true));
        assert!(asked(&["cubara", "--biomes"]).is_err());
        assert!(asked(&["cubara", "--biomes", "off"]).is_err());
    }

    /// Switched on, the world wears its grounds and the far terrain has a colour
    /// for each; off, neither.
    #[test]
    fn the_flag_reaches_the_world_and_the_far_colours() {
        let off = world(World::new(), false);
        assert!(off.worldgen().surfaces().is_none());
        let plain = crate::far_streaming::far_materials();
        assert_eq!(far_materials(off.worldgen(), &Palette::default()), plain);
        let on = world(World::new(), true);
        let table = on.worldgen().surfaces().expect("grounds");
        let materials = far_materials(on.worldgen(), &Palette::default());
        let registry = cubara_render::load_registry();
        let mean = |block| {
            let texture = registry.texture_for_face(block, Face::PosY);
            let mean = cubara_render::materials::mean_color(texture.expect("a texture"));
            Vec3::from(mean.expect("its picture"))
        };
        let (mut seen, mut mixed) = (0, 0);
        for (id, ground) in table.own().filter(|(_, ground)| !ground.rock) {
            // A land with patches is, from afar, the mean of both.
            let own = mean(ground.top);
            let want = ground.mixed.map_or(own, |(patch, share)| {
                own.lerp(mean(patch), share as f32 / 1000.0)
            });
            let drawn = cubara_render::far::ground_of(&materials, id.0).top;
            assert_eq!(drawn, want, "{id:?}");
            seen += 1;
            mixed += usize::from(ground.mixed.is_some());
        }
        assert!(seen >= 10, "a ground for each biome: {seen}");
        assert_eq!(
            mixed, 3,
            "gravel on the tundra, moss in the taiga, mud in the swamp"
        );
        let every = cubara_render::far::LUSH;
        assert_eq!(
            materials.grounds.0[..=usize::from(every)],
            plain.grounds.0[..=usize::from(every)],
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
        let gen = world(World::new(), true).worldgen().clone();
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
    }

    /// **The client's copy of its server's world wears that world's ground**: from the
    /// start, after New World and after a load. Each time it is made anew, and made
    /// over the maps alone it had grass where the server has sand.
    #[test]
    fn the_clients_world_wears_the_servers_ground() {
        let root = std::env::temp_dir().join(format!("cubara-biomes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for biomes in [true, false] {
            let dir = root.join(biomes.to_string());
            let server = cubara_server::Server::over(world(World::new(), biomes));
            let mut game = crate::game::Game::over(crate::paths::SavePaths::for_tests(), server);
            let items = crate::game::load_item_registry();
            let recipes = crate::game::load_recipe_book(&items);
            game.set_assets(Arc::new(cubara_render::load_registry()), items, recipes);
            let has = |game: &crate::game::Game| game.world().worldgen().surfaces().is_some();
            assert_eq!(has(&game), biomes, "at the start");
            game.new_world_in(&dir, 5, "test").expect("a new world");
            assert_eq!(game.world().seed(), 5);
            assert_eq!(has(&game), biomes, "a new world");
            assert!(game.load_from(&dir));
            assert_eq!(has(&game), biomes, "loaded");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
