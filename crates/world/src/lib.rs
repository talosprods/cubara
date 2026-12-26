//! World generation, streaming policy, and node meshing.
//!
//! [`World`] is a stateless source of [`Chunk`](cubara_voxel::Chunk)s generated on
//! demand from seeded noise terrain ([`WorldGen`]). [`region`] is save/load's
//! on-disk half (block 1.9, `docs/PHASE1_ARCHITECTURE.md` §7) -- the header
//! (seed/tick/RNG/player) lives in `cubara-sim` instead, since this crate
//! must never know about the player. [`node`] is the LOD region node tree's
//! addressing and streaming policy (block 1.10, §6); [`mesh`] turns a
//! [`node::NodeKey`] into world-space geometry, synchronously or on a worker
//! pool (block 1.10, sub-issue #110) -- this crate owns node meshing because
//! it is pure CPU work on chunk/node data, and a renderer's inputs should be
//! meshes, origins and a camera, nothing that knows what a `World` is (§1).
//! [`streaming`] is the older, chunk-only equivalent of [`node`]/[`mesh`],
//! kept only as the radius-64 baseline comparison (`BENCHMARKS.md`) -- no
//! production code streams through it anymore. [`fluid`] is how water moves:
//! the rule alone, over one byte a cell, with no world in it.

pub mod block_entity;
pub mod chunk_state;
pub mod coarse_light;
pub mod due;
pub mod durable;
pub mod far;
pub mod far_rock;
pub mod far_trees;
pub mod far_wood;
pub mod fluid;
mod keep;
pub mod light;
pub mod mesh;
pub mod morph;
pub mod node;
mod node_light;
mod noise;
pub mod raycast;
pub mod region;
pub mod streaming;
pub mod visibility;
mod wood_shade;
mod world;
mod worldgen;

pub use block_entity::{
    BlockEntities, BlockEntity, Chest, ChestStack, Furnace, FurnaceOutcome, SmeltCtx, TimedProcess,
    CHEST_PLACES,
};
pub use chunk_state::{ChunkState, ChunkStates, Woken};
pub use raycast::{raycast, RayHit};
pub use world::{
    placed_edits, simulation_box, ChunkEdits, EditMap, RegionEdits, RegionKey, World,
    WorldSnapshot, DEFAULT_SEED,
};
pub use worldgen::biome;
pub use worldgen::canyon;
pub use worldgen::climate;
pub use worldgen::cracks;
pub use worldgen::eyes;
pub use worldgen::hydro;
pub use worldgen::layers;
pub use worldgen::map;
/// Places to stand on, by rule, for the picture tests (`test-land` only).
#[cfg(feature = "test-land")]
pub use worldgen::places;
pub use worldgen::sinkholes;
pub use worldgen::start;
pub use worldgen::wood;
pub use worldgen::{
    maps_seed, CellGround, Column, Cover, GroundFaces, GroundLayer, OreGen, OreSet, TerrainBlocks,
    TopRule, TreeSite, WorldGen, CONTINENT_SEED_MIX, GROUND_DIRECTIONS, LUSH_TREES, MAX_ORES,
    SEA_LEVEL, SOIL_DEPTH, TOP_RULE, WORLDGEN_VERSION,
};
