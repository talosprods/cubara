//! The ten lands (`docs/BIOMES.md`) as the window, the pictures and the benches have them:
//! the game's world, and what it is drawn in from afar.

use cubara_render::aggregate::Materials;
use cubara_render::materials::Palette;
use cubara_voxel::StructureRegistry;
use cubara_world::{World, WorldGen, SOIL_DEPTH};

/// What grows in the world: with `woods` its oak is the larger one of those.
pub fn structures(woods: bool) -> StructureRegistry {
    if woods {
        cubara_server::assets::load_structure_registry()
    } else {
        cubara_server::assets::load_structure_files()
    }
}

/// **The game's world** of the default seed, as nobody has touched it: what the tests and
/// the benches stream, fly over and draw. (A `World::new()` is that land without its
/// grounds and its trees: enough for whoever asks how high it lies.)
pub fn the_games_world() -> World {
    cubara_server::assets::world(cubara_world::DEFAULT_SEED)
}

/// The world a bench measures: the game's, or its land without the `woods`, to see what
/// those cost.
pub fn world_of_the_bench(woods: bool) -> World {
    if woods {
        the_games_world()
    } else {
        World::new().with_biomes(std::sync::Arc::new(cubara_server::assets::load_surfaces()))
    }
}

/// The colours [`world_of_the_bench`] is drawn in.
pub fn palette_of_the_bench(woods: bool) -> Palette {
    Palette {
        wood: woods,
        ..Palette::GAME
    }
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
    use std::sync::Arc;

    /// The game's world wears its grounds and the far terrain has a colour for each; a
    /// land without them has neither.
    #[test]
    fn the_far_terrain_has_a_colour_for_every_ground() {
        let off = World::new();
        assert!(off.worldgen().surfaces().is_none());
        let plain = crate::far_streaming::far_materials();
        assert_eq!(far_materials(off.worldgen(), &Palette::default()), plain);
        let on = the_games_world();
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
        let gen = the_games_world().worldgen().clone();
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
        for lands in [false, true] {
            let dir = root.join(format!("{lands}"));
            let world = if lands {
                the_games_world()
            } else {
                World::new()
            };
            let server = cubara_server::Server::over(world);
            let mut game = crate::game::Game::over(crate::paths::SavePaths::for_tests(), server);
            let items = crate::game::load_item_registry();
            let recipes = crate::game::load_recipe_book(&items);
            game.set_assets(Arc::new(cubara_render::load_registry()), items, recipes);
            let wood = lands.then(cubara_server::assets::load_woods);
            let is_so = |game: &crate::game::Game, when: &str| {
                let land = game.world().worldgen();
                assert_eq!(land.surfaces().is_some(), lands, "{when}");
                assert_eq!(land.wood(), wood.as_ref(), "{lands}, {when}");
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
