// ARCHITECTURE.md Rule 3 (docs/BIOMES.md §4.1): the water is made before the ground it wets.
// Trips check-architecture.sh's grep over `worldgen/map/`: a river that read how wet its own
// banks are would be a loop.
use crate::worldgen::soak::Lies;
