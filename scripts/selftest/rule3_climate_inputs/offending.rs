// ARCHITECTURE.md Rule 3 (#361): the climate reads only what is made before it.
// Trips check-architecture.sh's grep over `worldgen/climate.rs` for the maps'
// river, lake and network types: a climate that read a river would be a loop with
// the rivers' water, which is made from the climate.
use super::map::river_line::LineEnv;
