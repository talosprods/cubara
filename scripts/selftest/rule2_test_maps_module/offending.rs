// ARCHITECTURE.md Rule 2: the maps a test process shares stay out of the game.
// Trips check-architecture.sh's awk scan of `worldgen/map/mod.rs`: the module
// with the process-wide table, without the `#[cfg(...)]` line above it.
pub mod climb;
pub mod computed;
