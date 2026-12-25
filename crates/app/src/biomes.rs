//! `--biomes on`: the world with the biomes and what their ground wears
//! (`docs/BIOMES.md`), before the game has them. With `--screenshot`, and for
//! the window with a test world (`--world <dir>`). It goes with that design's
//! step 8.

use std::path::Path;
use std::sync::Arc;

use cubara_render::materials::Palette;
use cubara_render::FarGrounds;
use cubara_voxel::Face;
use cubara_world::biome::Surfaces;
use cubara_world::{World, WorldGen};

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

/// The colours the far terrain draws the grounds of `gen` in: none in a world
/// without biomes.
pub fn far_grounds(gen: &WorldGen, palette: &Palette) -> FarGrounds {
    let Some(surfaces) = gen.surfaces() else {
        return FarGrounds::default();
    };
    let registry = cubara_render::load_registry();
    let texture = |id, face| registry.texture_for_face(id, face).unwrap_or("");
    let textures: Vec<[&str; 3]> = surfaces
        .all()
        .iter()
        .map(|s| {
            [
                texture(s.top, Face::PosY),
                texture(s.top, Face::PosX),
                texture(s.sub, Face::PosX),
            ]
        })
        .collect();
    cubara_render::far_grounds(&textures, palette)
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
        let gen = WorldGen::with_maps(off.seed(), off.maps().clone());
        assert_eq!(
            far_grounds(&gen, &Palette::default()),
            FarGrounds::default()
        );
        let on = world(World::new(), true);
        let gen = WorldGen::with_maps(on.seed(), on.maps().clone());
        let table = gen.surfaces().expect("the maps carry the grounds");
        let colours = far_grounds(&gen, &Palette::default());
        for (row, ground) in table.all().iter().enumerate().skip(1) {
            assert!(
                ground.rock || colours.0[row].top.length() > 0.0,
                "row {row}"
            );
        }
    }
}
