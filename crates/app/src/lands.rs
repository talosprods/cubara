//! `--biomes wood` (`docs/BIOMES.md` §15, step 1): the land under one giant forest of
//! oaks. Off, the game is what it is without it, to the bit.

use cubara_world::worldgen::wood::Wood;
use cubara_world::World;

/// The forest: as many trees as `giant_forest.ron` says, shaped as `forest_oak.ron`.
/// `None` where either file is gone.
pub fn giant_forest() -> Option<Wood> {
    let structures = crate::game::load_structure_registry();
    let registry = cubara_server::assets::load_block_registry();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/biomes");
    let biomes = cubara_voxel::BiomeRegistry::load(&dir, &registry, &structures).ok()?;
    let share = biomes
        .all()
        .iter()
        .find(|b| b.name == "cubara:giant_forest")?
        .trees
        .share;
    let structures = structures.in_a_wood();
    let oak = structures.get("cubara:oak")?;
    Some(Wood {
        share,
        height: oak.trunk.height,
        crown: oak.canopy.crown(),
    })
}

/// A new world: the game's own, or with `wood` that land under the forest.
pub fn new_world(wood: bool) -> World {
    let world = World::new();
    match giant_forest().filter(|_| wood) {
        Some(forest) => world.in_a_wood(forest),
        None => world,
    }
}
