//! Voxel data structures and CPU-side meshing.
//!
//! This crate is the lowest engine layer: a chunk of blocks ([`Chunk`]) and the
//! greedy mesher that turns it into an indexed triangle [`Mesh`] of [`Vertex`]es.
//! It knows nothing about the GPU beyond the vertex-buffer layout, so worldgen and
//! the renderer can share these types without depending on each other.

pub mod angle;
pub mod aniso;
pub mod biome;
pub mod block;
pub mod bounds;
pub mod connectivity;
pub mod coord;
pub mod crowns;
pub mod face_light;
pub mod fingerprint;
pub mod fixed;
pub mod item;
pub mod late_cover;
pub mod light;
pub mod mesh;
pub mod ore;
pub mod parent;
pub mod recipe;
pub mod registry;
pub mod rock;
pub mod smelt;
pub mod storage;
pub mod stream;
pub mod structure;
pub mod torch;
pub mod tree_shape;
pub mod voxel;
pub mod water;
pub mod watertight;

pub use angle::Angle;
pub use aniso::{AnisoChunk, NodeChunk, NO_STAND, NO_WATER};
pub use biome::{
    Biome, BiomeDef, BiomeError, BiomePoint, BiomeRegistry, SurfaceRules, SurfaceRulesDef,
    TreesDef, MAX_BIOMES,
};
pub use block::BlockId;
pub use bounds::{
    build_mesh_bounded, build_mesh_bounded_occluded, build_mesh_bounded_occluded_node,
    build_node_bounded, Aabb, BoundedNode,
};
pub use connectivity::FaceLinks;
pub use coord::ChunkCoord;
pub use crowns::{
    leaf_light, turned, under_a_roof, Crown, CrownBox, CrownDef, Crowns, Species, Stature,
    TreeLook, CROWN_REACH, LEAF_SHADES, NEAR_BY, ROOF, UNDER_LEAVES, WIDE_BY,
};
pub use face_light::{sky_share, CellLight, MeshLight};
pub use fixed::{Fixed, FixedVec3, FRAC_BITS};
pub use item::{
    ItemDef, ItemId, ItemRegistry, ItemRegistryError, ItemStack, ItemState, Rarity, StackError,
    ToolKind,
};
pub use late_cover::{ColumnRows, CoverVertex, Envelope, LateCover, WallLayers, MAX_RISE};
pub use light::{Channel, ChunkLight, LightInput, MAX_LIGHT};
pub use mesh::{Face, Mesh, NodeMesh, Vertex, MAX_DROP_16THS, MAX_MORPH_DELTA, MORPH_DELTA_STEP};
pub use ore::{OreDef, OreError, OreRegistry};
pub use parent::{ParentFaces, ParentLook, ParentView};
pub use recipe::{Recipe, RecipeBook, RecipeDef, RecipeError, RecipeOutputDef, MAX_GRID};
pub use registry::{
    BlockRegistry, DropRule, Faces, FluidState, Interact, ItemDrop, LightPass, Material,
    RegistryError, RenderPass, Shape, Wood, FLUID_REACH, TORCH_FACES,
};
pub use smelt::{SmeltBook, SmeltError, SmeltRecipe, SmeltRecipeDef, Station};
pub use storage::{ChunkPayloadError, ChunkStorage};
pub use structure::{
    StructureDef, StructureError, StructureRegistry, DEFAULT_LEAF_REACH, MOST_GROUNDS,
};
pub use torch::Torch;
pub use tree_shape::{tree_bounds, tree_part_at, TreePart};
pub use voxel::{
    face_ao_of, riser_map, Beside, Chunk, MeshContext, MorphColumns, WATER_SURFACE_DROP_16THS,
};
pub use water::{GenWater, Sheet, WaterLook};
pub use watertight::{watertight, Split};
