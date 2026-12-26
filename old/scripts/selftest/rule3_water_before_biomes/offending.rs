// ARCHITECTURE.md Rule 3 (docs/BIOMES.md §4.1): the biome is made from the land,
// the climate and the water. Trips check-architecture.sh's grep over
// `worldgen/map/`: water that read a biome would be a loop.
use crate::worldgen::biome::BiomeId;
