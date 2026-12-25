// ARCHITECTURE.md Rule 2: the caves of the picture tests' old land stay out of the
// game. Trips check-architecture.sh's awk scan of `worldgen/mod.rs`: the frozen module
// without the `#[cfg(feature = "test-land")]` line above it.
mod trees;
mod test_caves;
