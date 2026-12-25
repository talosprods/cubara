//! `--biomes wood` (`docs/BIOMES.md` §15, step 1): the land under one giant forest of
//! oaks. Off, the game is what it is without it, to the bit.

use cubara_voxel::StructureRegistry;
use cubara_world::wood::Wood;
use cubara_world::World;

/// What grows in the world: with `wood` its oak is the larger one of the woods.
pub fn structures(wood: bool) -> StructureRegistry {
    let structures = crate::game::load_structure_registry();
    if wood {
        structures.in_a_wood()
    } else {
        structures
    }
}

/// A new world: the game's own, or with `wood` that land under the forest.
pub fn new_world(wood: bool) -> World {
    let world = World::new();
    if wood {
        world.in_a_wood(forest())
    } else {
        world
    }
}

/// The forest: the oaks of `assets/biomes`' giant forest, over all of the land.
pub fn forest() -> Wood {
    let registry = cubara_server::assets::load_block_registry();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/biomes");
    let biomes = cubara_voxel::BiomeRegistry::load(&dir, &registry, &structures(false))
        .expect("assets/biomes must load");
    Wood::giant_forest(&biomes, &structures(true)).expect("a giant forest of oaks")
}
