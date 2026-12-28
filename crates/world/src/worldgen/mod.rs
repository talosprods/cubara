//! Seeded terrain + cave generation (`docs/PHASE1_ARCHITECTURE.md` §8).
//!
//! [`WorldGen`] replaces the old fixed rolling-hills formula with a seeded
//! noise height field, plus a second 3D noise field subtracted from it for
//! caves (§8.3). Every sample [`WorldGen::generate`] produces is a pure
//! function of `(seed, x, y, z)` alone -- no neighbouring chunk's state, no
//! generation order, no shared scratch (§8.1) -- which is what lets an
//! unedited chunk be regenerated instead of saved (§7.4) and a far LOD node
//! sample its own volume with no neighbours to ask (§6).

use cubara_voxel::rock::{LOOSE, ROCKS};
use cubara_voxel::{
    AnisoChunk, BlockId, BlockRegistry, Chunk, Face, FluidState, OreRegistry, StructureRegistry,
    NO_STAND, NO_WATER, TORCH_FACES,
};

pub mod biome;
#[cfg(test)]
mod biome_tests;
pub mod canyon;
mod caves;
#[cfg(test)]
mod cliff_tests;
pub mod climate;
mod columns;
pub mod cracks;
pub mod eyes;
pub mod flats;
pub mod hydro;
pub mod layers;
pub mod map;
mod ores;
/// Places to stand on, by rule: for this crate's tests, and -- with the
/// `test-land` feature, which only a dev-dependency switches on -- for the
/// picture tests of the crates above.
#[cfg(any(test, feature = "test-land"))]
pub mod places;
pub(crate) mod river_ground;
mod rocks;
mod salts;
pub mod sinkholes;
pub mod soak;
pub mod start;
#[cfg(feature = "test-land")]
mod test_caves;
#[cfg(feature = "test-land")]
mod test_land;
mod trees;
mod waters;
mod wears;
pub mod wood;

pub use self::ores::{OreGen, OreSet, MAX_ORES};
use self::rocks::Rocks;
pub use self::trees::{Oak, TreeSite, LUSH_TREES};
#[allow(unused_imports)]
use self::{caves::*, ores::*, trees::*};

/// The saplings in the order of [`TerrainBlocks::other_plants`].
const OTHER_PLANTS: [&str; 5] = [
    "birch_sapling",
    "spruce_sapling",
    "acacia_sapling",
    "jungle_sapling",
    "giant_sapling",
];

/// The three block ids unedited terrain is layered with by depth below the
/// surface -- resolved by the caller from its own loaded registry by name
/// (e.g. `registry.id_of("cubara:grass")`) rather than assumed as fixed
/// numbers. `BlockId`s are assigned by sorted name per registry (§3.4), so a
/// hardcoded id would silently mean a different material the moment the
/// loaded registry's material set changed -- exactly the bug block 1.4b
/// found and fixed in the old placeholder terrain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainBlocks {
    /// The exposed surface block of unedited terrain.
    pub grass: BlockId,
    /// The `SOIL_DEPTH` blocks directly beneath the surface.
    pub soil: BlockId,
    /// Everything deeper than that (including cave walls, which sit well
    /// past `SOIL_DEPTH`), and every player-placed block -- edits don't
    /// carry a material choice yet, since there's no inventory/build system
    /// to choose one from.
    pub stone: BlockId,
    /// Water (block 3.1, issue #340): what stands over every column whose
    /// ground is below [`SEA_LEVEL`], and in the caves under it. **The one
    /// material that is not solid** ([`is_solid`](Self::is_solid)).
    pub water: BlockId,
    /// The same water on the move (`docs/WATER_FLOW.md` §4.1): the blocks of
    /// [`FluidState::ALL`] after its source, in that order.
    /// [`STILL_WATER`](Self::STILL_WATER) for a world in which none moves.
    pub moving_water: [BlockId; FluidState::ALL.len() - 1],
    /// The oak's trunk and canopy, and the shape it grows in. `None` when no
    /// structure data was supplied -- a world with no trees, which every test
    /// that predates block 2.3 still expects.
    pub oak: Option<Oak>,
    /// The ores that replace deep material, checked in slot order with the
    /// first match winning. Empty when no ore data was supplied -- a world of
    /// plain stone, which every test that predates block 2.3b still expects.
    pub ores: OreSet,
    /// **The rocks of the world** (`docs/ROCK_LAYERS.md` §4.1): stone in other
    /// colours, one block for each of `cubara_voxel::rock::ROCKS`. Where the rock
    /// lies in layers, stone is the block of its bed. Elsewhere only a giant canyon
    /// shows them (`docs/PHASE3_ARCHITECTURE.md` §12.21.9), and only the first
    /// `COLOURS`: stone is the block of its band's colour ([`WorldGen::stone_at`]).
    /// [`plain_rock`](Self::plain_rock) for a world whose rock is all stone.
    pub rock: [BlockId; ROCKS.len()],
    /// The ore whose clusters lie in each of those rocks, where the rock lies in
    /// layers; the rock itself where it holds none.
    pub ore: [BlockId; ROCKS.len()],
    /// **What lies loose on a canyon's own floor** (§12.21.13), one block for each of
    /// `cubara_voxel::rock::LOOSE`. [`no_loose`](Self::no_loose) for a world without.
    pub loose: [BlockId; LOOSE.len()],
    /// **The sapling** (`docs/SEASONS.md` §8.2): a block that is neither air
    /// nor solid, which the ray can still find (to dig it) and the body walks
    /// through. `AIR` in a world with no plants. The oak's: the one the land's
    /// plants are asked for by.
    pub plant: BlockId,
    /// The saplings of the other kinds of a wood (`docs/BIOMES.md` §7.5), plants as
    /// the oak's is; `AIR` where a registry has none.
    pub other_plants: [BlockId; 5],
    /// The torch on each of the faces of [`TORCH_FACES`], in that order: found
    /// by the ray and walked through, as the sapling is.
    /// [`NO_TORCHES`](Self::NO_TORCHES) for a world that has none.
    pub torches: [BlockId; TORCH_FACES.len()],
}

impl TerrainBlocks {
    /// The block a wood standing on a wide cell shows at the block row `y`: leaves in
    /// its crowns, trunks under them.
    fn of_a_stand(self, stand: wood::Stand, wood: Option<&wood::Wood>, y: i32) -> BlockId {
        let plain = (self.grass, self.grass);
        let kind = match stand.whose {
            wood::Whose::Kind(kind) if kind > 0 => wood.and_then(|w| w.blocks.get(kind as usize)),
            _ => None,
        };
        let (log, leaves) = match (kind, self.oak) {
            (Some(tree), _) => (tree.log, tree.leaves),
            (None, Some(oak)) => (oak.log, oak.leaves),
            (None, None) => plain,
        };
        if y < stand.from {
            log
        } else {
            leaves
        }
    }

    /// Resolve `cubara:grass`/`cubara:soil`/`cubara:stone` from `registry` by
    /// name -- the one place every real caller (the live renderer, the
    /// headless bench/screenshot paths) gets its `TerrainBlocks` from, so the
    /// "resolve by name, not a hardcoded id" rule lives in one spot instead
    /// of being repeated at each call site.
    pub fn from_registry(registry: &BlockRegistry) -> Self {
        let id = |name: &str| {
            registry
                .id_of(name)
                .unwrap_or_else(|| panic!("assets/blocks must define {name}"))
        };
        Self {
            oak: None,
            ores: OreSet::EMPTY,
            grass: id("cubara:grass"),
            soil: id("cubara:soil"),
            stone: id("cubara:stone"),
            water: id("cubara:water"),
            // A registry whose water is one block (a test's) has none that
            // moves.
            moving_water: std::array::from_fn(|i| {
                registry
                    .fluid_block("cubara:water", FluidState::ALL[i + 1])
                    .unwrap_or(BlockId::AIR)
            }),
            // A registry without the rocks' blocks (a test's, of a few materials)
            // has plain stone in their place: a canyon's wall is stone there. The
            // game's own has all of them (`the_real_assets_define_every_rock`).
            rock: ROCKS.map(|rock| registry.id_of(rock.block).unwrap_or(id("cubara:stone"))),
            ore: ROCKS.map(|rock| {
                let block = rock.ore.unwrap_or(rock.block);
                registry.id_of(block).unwrap_or(id("cubara:stone"))
            }),
            loose: LOOSE.map(|it| registry.id_of(it.block).unwrap_or(id("cubara:soil"))),
            plant: registry.id_of("cubara:oak_sapling").unwrap_or(BlockId::AIR),
            other_plants: OTHER_PLANTS.map(|name| {
                let sapling = registry.id_of(&format!("cubara:{name}"));
                sapling.unwrap_or(BlockId::AIR)
            }),
            torches: TORCH_FACES.map(|(face, _)| {
                let floor = registry.id_of("cubara:torch");
                let torch = floor.and_then(|floor| registry.torch_on(floor, face));
                torch.unwrap_or(BlockId::AIR)
            }),
        }
    }

    /// No torch is a block of this world: for a set of blocks made without the
    /// registry (a test's).
    pub const NO_TORCHES: [BlockId; TORCH_FACES.len()] = [BlockId::AIR; TORCH_FACES.len()];

    /// Water that never moves: for a set of blocks made without the registry
    /// (a test's), which has no block for it.
    pub const STILL_WATER: [BlockId; FluidState::ALL.len() - 1] =
        [BlockId::AIR; FluidState::ALL.len() - 1];

    /// Rocks, or their ores, that are all `stone`: for a set of blocks made without
    /// the registry (a test's), in which a canyon's wall is plain stone.
    pub const fn plain_rock(stone: BlockId) -> [BlockId; ROCKS.len()] {
        [stone; ROCKS.len()]
    }

    /// What lies loose on a canyon's floor when it is all `soil`: for a set of blocks
    /// made without the registry (a test's).
    pub const fn no_loose(soil: BlockId) -> [BlockId; LOOSE.len()] {
        [soil; LOOSE.len()]
    }

    /// Whether `block` is solid: anything but air, water, a plant and a torch.
    ///
    /// **Solidity without a registry** (issue #340 decision 6). `World` is
    /// registry-free on purpose (`docs/PHASE1_ARCHITECTURE.md` §1), and those
    /// are all that is not solid, so their ids answer it.
    /// Every reader of a block that asks "is something standing here" asks
    /// this, an edit and a generated cell alike.
    pub fn is_solid(self, block: BlockId) -> bool {
        block != BlockId::AIR
            && !self.is_water(block)
            && !self.is_plant(block)
            && self.torch_face(block).is_none()
    }

    /// Whether `block` is a plant: there to be seen and dug, not stood on.
    pub fn is_plant(self, block: BlockId) -> bool {
        self.plant_name(block).is_some()
    }

    /// The name of the plant `block`, which is also the name of the picture it is
    /// drawn with; `None` for a block that is no plant.
    pub fn plant_name(self, block: BlockId) -> Option<&'static str> {
        if block == BlockId::AIR {
            return None;
        }
        if block == self.plant {
            return Some("oak_sapling");
        }
        let at = self.other_plants.iter().position(|&p| p == block)?;
        Some(OTHER_PLANTS[at])
    }

    /// The face of the block that holds it which the torch `block` is on;
    /// `None` for a block that is no torch.
    pub fn torch_face(self, block: BlockId) -> Option<Face> {
        if block == BlockId::AIR {
            return None;
        }
        let at = self.torches.iter().position(|&torch| torch == block)?;
        Some(TORCH_FACES[at].0)
    }

    /// Whether `block` is water (issue #343 decision 1), standing or moving.
    /// What [`is_solid`](Self::is_solid) leaves out beside air, and what an
    /// edit is asked by [`World::is_water_at`](crate::World::is_water_at).
    pub fn is_water(self, block: BlockId) -> bool {
        block == self.water || (block != BlockId::AIR && self.moving_water.contains(&block))
    }

    /// Whether there are blocks for water that moves: not in
    /// [`STILL_WATER`](Self::STILL_WATER), whose water stays where it is.
    pub fn water_moves(self) -> bool {
        self.moving_water != Self::STILL_WATER
    }
}

/// The widest cell whose top wears the ground of the one column it picks, blocks
/// (`docs/BIOMES.md` §10).
pub const PICKED_GROUND: i32 = 16;

/// What the top of a far cell wears ([`WorldGen::top_wears`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopWears {
    pub layer: GroundLayer,
    /// The share of the sampled columns a tree may grow on.
    pub trees: f32,
    pub surface: biome::SurfaceId,
    /// Of a wide cell (over [`PICKED_GROUND`]) in a world with biomes: the share of
    /// the sampled columns that is a canyon's bare rock, besides what `layer` says,
    /// and the share a slope can bare ([`WorldGen::bare_rock`]), the land's own dry
    /// ground. 0 for any other cell.
    pub bare: f32,
    pub sloping: f32,
}

/// What a column of unedited ground is made of at one depth below **its own**
/// surface: the one answer every level of detail reads ([`WorldGen::ground_layer`];
/// issue #423 decision 2, `docs/PHASE3_ARCHITECTURE.md` "Render consistency").
/// The discriminants index [`GroundFaces::sides`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundLayer {
    /// The surface block (grass): its top on a top face, its side on a riser.
    Surface = 0,
    /// The [`SOIL_DEPTH`] blocks under it.
    Soil = 1,
    /// Everything deeper.
    Stone = 2,
}

/// **What a column's surface wears** (`docs/PHASE3_ARCHITECTURE.md` §12.21.2,
/// "What covers it"): the land's own -- grass, [`SOIL_DEPTH`] of soil, stone
/// -- or, on a giant canyon's wall, grass straight on the rock (a bench, or a
/// ledge on a hard layer's top) or bare rock from the surface down (a cliff).
/// A field of the column record; [`WorldGen::layer_at`] reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cover {
    /// The land's own cover: the depth rule ([`WorldGen::ground_layer`]).
    #[default]
    Land = 0,
    /// Grass on the rock: no soil.
    Bench = 1,
    /// Rock from the surface down.
    Bare = 2,
    /// The floor of a giant canyon (§12.21.13): pale sand, gravel, red sand, the rock
    /// that fell from its walls and (`Mud`) the cracked mud of a pool that dried up,
    /// each [`SOIL_DEPTH`] deep over the canyon's rock, under water as above it.
    Sand = 3,
    Gravel = 4,
    RedSand = 5,
    Rubble = 6,
    /// The land's own cover where a canyon's floor is lush: its trees stand closer.
    Lush = 7,
    Mud = 8,
}

impl Cover {
    /// The cover a [`Cover`] `as u8` stands for (`Land` for any other).
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Cover::Bench,
            2 => Cover::Bare,
            3 => Cover::Sand,
            4 => Cover::Gravel,
            5 => Cover::RedSand,
            6 => Cover::Rubble,
            7 => Cover::Lush,
            8 => Cover::Mud,
            _ => Cover::Land,
        }
    }

    /// Which of `cubara_voxel::rock::LOOSE` it is; `None` for a cover whose surface
    /// block is the land's grass.
    pub const fn loose(self) -> Option<usize> {
        match self {
            Cover::Sand => Some(0),
            Cover::Gravel => Some(1),
            Cover::RedSand => Some(2),
            Cover::Rubble => Some(3),
            Cover::Mud => Some(4),
            Cover::Land | Cover::Bench | Cover::Bare | Cover::Lush => None,
        }
    }
}

/// The four ways a riser can face, as `(dx, dz)`: the order of
/// [`GroundFaces::sides`] and [`GroundFaces::side_open`].
pub const GROUND_DIRECTIONS: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// What level 0 shows over a square of ground, from its columns alone
/// ([`WorldGen::ground_faces`], over [`WorldGen::column`]): the faces a
/// coarser representation of that square stands for, so that it can show
/// the same mix.
///
/// A pit is in it -- its floor is its column's top, and its walls are the
/// risers of the columns around it, stone below the soil -- since every
/// level draws one (`docs/PHASE3_ARCHITECTURE.md` §9.9). A cave under an
/// intact top is not: these are the faces of what the sky sees, which is
/// what a level too coarse to draw a cave's inside can know.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct GroundFaces {
    /// Columns counted: one top face each.
    pub columns: u32,
    /// The riser area level 0 draws, in block faces, per direction
    /// ([`GROUND_DIRECTIONS`]) and per [`GroundLayer`]: a column standing
    /// `k` blocks above its neighbour shows that neighbour one surface-block
    /// side, then up to [`SOIL_DEPTH`] of soil, then stone -- each row by
    /// its depth below the column's own surface, so the wall of a pit under
    /// a floor column is stone from its first row.
    pub sides: [[f32; 3]; 4],
    /// How open level 0's top faces are to the sky, 0 to 1: the mean over
    /// their corners of the baked ambient occlusion level
    /// (`cubara_voxel::face_ao_of`) divided by 3. A renderer lights a face
    /// `ao_floor + (1 - ao_floor) * open` of the way (`mesh.wgsl`).
    pub top_open: f32,
    /// The same for each direction's risers, weighted by area. 1 where a
    /// direction has none.
    pub side_open: [f32; 4],
}

impl GroundFaces {
    /// The share of direction `d`'s risers that is `layer`, or `None` where
    /// level 0 has no riser facing that way.
    pub fn share(&self, d: usize, layer: GroundLayer) -> Option<f32> {
        let area: f32 = self.sides[d].iter().sum();
        (area > 0.0).then(|| self.sides[d][layer as usize] / area)
    }
}

/// How many blocks of soil separate the grass surface from stone beneath --
/// a simple, fixed depth rule (carried over from block 1.4c). Real layered
/// biomes with varying depth are out of phase 1's scope (§8's own "out of
/// scope" list). Public because the far terrain's colours follow it: a tall
/// riser shows soil, then stone (`cubara_render::aggregate::riser_colour`).
pub const SOIL_DEPTH: i32 = 3;

/// Which of the level-0 side faces under a coarse cell speaks for it
/// ([`WorldGen::coarse_block`]): its own hash stream, so retuning caves or
/// trees cannot move it. Arbitrary, as every mix constant is.
const COARSE_FACE_SEED_MIX: u64 = 0x423B_10C5_A11E_7E15;

/// Which of a coarse cell's columns its top shows from above
/// ([`WorldGen::top_block`]): its own hash stream, apart from the sides'.
/// Arbitrary, as every mix constant is.
const COARSE_TOP_SEED_MIX: u64 = 0x7E0F_5A6B_2C19_D4E3;

/// How far [`WorldGen::pit_floor`] looks down a pit for its floor, in
/// blocks. **Chosen, not derived**: a pit deeper than this stands at the
/// block the search stops at. A pit column near the spawn is 9 blocks deep
/// at the median and 28 at the 90th percentile, but a cave can run on
/// under a pit's mouth: the deepest found on the default seed is 73 blocks
/// around the spawn, 80 along the forest line and 118 on the highest
/// mountain. This was 48 until the floor became the column's top
/// (`docs/PHASE3_ARCHITECTURE.md` §9.9): a colour could stop short of the
/// floor, a height that every level is held to may not. The search walks
/// only while it is in the cave, so the room costs nothing where a pit is
/// shallow.
pub(crate) const PIT_FLOOR_SEARCH: i32 = 256;

/// The `y` of the highest water block of the sea (block 3.1, issue #340
/// decision 2; `docs/PHASE3_ARCHITECTURE.md` §1). Altitude for every
/// climate, hydrology and biome calculation is `y - SEA_LEVEL`, never raw
/// `y`: every later block refers to this constant and never to the number.
pub const SEA_LEVEL: i32 = 20;

/// The highest the ground rises above [`SEA_LEVEL`] anywhere, in blocks.
/// **Provisional, chosen, not derived**: #351's ranges supply the real
/// maximum (the highest steepness times the widest spacing); until then
/// nothing in the maps reaches near it.
pub const SURFACE_MAX: i32 = 4096;

/// How far down from the bed a cave is kept shut under a river and beside it, and from a
/// lake's level in its bank, blocks. *Chosen, not derived*: the lead's "at least 4".
const RIVER_SEAL: i32 = 4;

/// The sea's level as a bound: no sea water stands above it. **Not a bound on
/// all generated water** (issue #354 decision 15): a river or a lake stands
/// above the sea, and what lets a cell skip the question is
/// [`WorldGen::water_bound`], per area.
const SEA_WATER: i32 = SEA_LEVEL;

/// What one cell of unedited level-0 terrain is ([`WorldGen::level0`]): the
/// one cell rule every generation path reads (issue #340 decision 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level0 {
    /// Solid by the height field, and no cave has carved it.
    Ground,
    /// A cave cell in a dry column, beside a cell of water: ground all the
    /// same, so that no water stands beside air (decision 5, the seal).
    Sealed,
    /// Not solid, in a column that holds water, at or under its water's top.
    Water,
    Air,
}

/// The side of a chunk's columns with an apron of one column on each side.
const APRON: usize = Chunk::SIZE + 2;

/// **The cell rule over one chunk**: its columns worked out once for all its cells.
struct ChunkCells {
    /// The generator over the chunk's tile.
    gen: WorldGen,
    origin: [i32; 3],
    /// The chunk's columns and an apron of one column on each side (issue #340
    /// decision 5): the seal asks a cave cell's four neighbours whether they hold
    /// water beside it. Only a chunk that reaches down to the water asks, so one
    /// above it works out its own 256 columns only.
    columns: [[Ground; APRON]; APRON],
    /// Whether the apron was asked for.
    has_apron: bool,
}

impl ChunkCells {
    /// For the chunk whose lowest block is `origin`: one tile, one river query for its
    /// columns (issue #354), not one per block.
    fn over(gen: &WorldGen, origin: [i32; 3]) -> Self {
        let size = Chunk::SIZE as i32;
        let gen = gen
            .tiled(
                [origin[0] - 1, origin[2] - 1],
                [origin[0] + size, origin[2] + size],
            )
            .over_caves(origin, origin.map(|v| v + size - 1));
        let has_apron = origin[1] <= gen.water_bound();
        let mut columns = [[Ground::of_surface(i32::MAX); APRON]; APRON];
        for (az, row) in columns.iter_mut().enumerate() {
            let z = origin[2] + az as i32 - 1;
            for (ax, column) in row.iter_mut().enumerate() {
                let inside = (1..=Chunk::SIZE).contains(&ax) && (1..=Chunk::SIZE).contains(&az);
                if inside || has_apron {
                    *column = gen.ground_at(origin[0] + ax as i32 - 1, z);
                }
            }
        }
        Self {
            gen,
            origin,
            columns,
            has_apron,
        }
    }

    /// Where the chunk's cell `l` is in the world.
    fn block(&self, l: [usize; 3]) -> [i32; 3] {
        std::array::from_fn(|i| self.origin[i] + l[i] as i32)
    }

    /// What the chunk's cell `l` is, and the ground of its column.
    fn at(&self, l: [usize; 3]) -> (Level0, Ground) {
        let [lx, _, lz] = l;
        let [x, y, z] = self.block(l);
        let beside = |d: usize| {
            let [dx, dz] = GROUND_DIRECTIONS[d];
            self.columns[(lz as i32 + 1 + dz) as usize][(lx as i32 + 1 + dx) as usize]
        };
        let own = self.columns[lz + 1][lx + 1];
        (self.gen.level0(x, y, z, own, &beside), own)
    }
}

/// **The column record** (`docs/PHASE3_ARCHITECTURE.md` §2; issue #340
/// decision 3): one level-0 column, as the voxels and every coarser level
/// read it ([`WorldGen::column`]). Every world feature from block 3.1 on is
/// a field of this or a pure function of one; rivers and lakes add their
/// own water levels to `water_top` in 3.4b.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    /// The `y` of its surface block: the height field
    /// ([`WorldGen::surface_height`]), before caves. What the column is
    /// made of is by depth below this ([`WorldGen::ground_layer`]).
    pub surface: i32,
    /// The `y` of the highest block of ground the sky sees in it
    /// ([`WorldGen::column_top`]): the surface block, or the floor of the
    /// pit a cave has opened there. Where the column stands, to every
    /// level.
    pub top: i32,
    /// The `y` of the highest block of water standing in it, or `None` for
    /// a dry column ([`WorldGen::water_top`]): `Some(SEA_LEVEL)` exactly
    /// where `surface < SEA_LEVEL`. Every cell of the column that is not
    /// solid and at or under it is water.
    pub water_top: Option<i32>,
    /// How full the water's top block is, in sixteenths (1 to 16): the top
    /// face stands `fill16 / 16` up its block. 16 for the sea and every
    /// column of still water; a river's surface lies in sixteenths
    /// ([`river_ground::blocks`]). 0 for a dry column.
    pub fill16: u8,
    /// The direction a river's water runs in, 1 to 8 counter-clockwise from
    /// east ([`river_ground::compass`]); 0 where it does not run.
    pub flow: u8,
    /// What its surface wears ([`Cover`]): the land's own cover but on a
    /// giant canyon's wall (§12.21.2), where it is grass on the rock or bare
    /// rock. What it is made of is by depth below `surface` and this
    /// ([`WorldGen::layer_at`]).
    pub cover: Cover,
    /// The `y` of the top block of the still water a dry column holds back, where it is
    /// the bank or the shore of a lake (§12.32), else `None`: no cave opens in it under
    /// that ([`WorldGen::level0`]).
    pub bank: Option<i32>,
}

/// What the world decides of a column before a cave is asked: its surface
/// block, what that wears, and where water stands in it
/// ([`WorldGen::ground_at`], the one place). The seal reads the neighbours'
/// of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ground {
    pub(crate) surface: i32,
    pub(crate) water: Option<i32>,
    pub(crate) fill16: u8,
    pub(crate) flow: u8,
    /// Whether that water is a pool of a canyon's river ([`cubara_voxel::GenWater::pool`]).
    pub(crate) pool: bool,
    /// A river's dry bed (water it has lost): no tree stands in it.
    pub(crate) dry_bed: bool,
    /// Whether the land has sunk here into a cave ([`sinkholes`]): no tree stands in
    /// the way of who walks down.
    pub(crate) sunk: bool,
    /// What the surface wears ([`Column::cover`]).
    pub(crate) cover: Cover,
    /// The top of the still water it holds back ([`Column::bank`]).
    pub(crate) bank: Option<i32>,
}

impl Ground {
    /// Whether the column is a river's: under its water, or in its dry bed.
    pub(crate) const fn in_a_river(&self) -> bool {
        self.flow != 0 || self.dry_bed
    }

    /// A column known by its surface and its water top: what a node's records
    /// keep of it for the seal (a river's sixteenths and direction, and what
    /// the surface wears, are not the seal's).
    pub(crate) const fn dry_or_sea(surface: i32, water: Option<i32>, flow: u8) -> Self {
        Self {
            surface,
            water,
            fill16: if water.is_some() { 16 } else { 0 },
            flow,
            pool: false,
            dry_bed: false,
            sunk: false,
            cover: Cover::Land,
            bank: None,
        }
    }

    /// The ground of the sea and the land the maps give: water where it is
    /// under the sea, and the land's own cover.
    pub(crate) const fn of_surface(surface: i32) -> Self {
        Self {
            surface,
            water: WorldGen::sea_water_top(surface),
            fill16: if surface < SEA_LEVEL { 16 } else { 0 },
            flow: 0,
            pool: false,
            dry_bed: false,
            sunk: false,
            cover: Cover::Land,
            bank: None,
        }
    }
}

impl Column {
    /// A dry column no cave has opened: its top is its surface block, and
    /// it holds no water whatever its height -- ground made by hand for a
    /// test of the ground alone.
    pub const fn whole(surface: i32) -> Self {
        Self {
            surface,
            top: surface,
            water_top: None,
            fill16: 0,
            flow: 0,
            cover: Cover::Land,
            bank: None,
        }
    }

    /// The column in one word, never 0: what a job remembers of it
    /// ([`columns::Columns`]). From the low bits: the surface, the top and
    /// the water's height (16 bits each), whether there is water, the water's
    /// fill (5 bits) and flow (4 bits), the cover (4 bits), whether it is a bank, and
    /// bit 63 always set. A bank is dry, so the height of the water it holds back stands
    /// where a wet column has its own.
    fn packed(self) -> u64 {
        let height = |y: i32| {
            debug_assert!(i16::try_from(y).is_ok(), "a height of {y}");
            u64::from(y as i16 as u16)
        };
        let water = match (self.water_top, self.bank) {
            (Some(y), _) => 1 << 16 | height(y),
            (None, Some(y)) => height(y),
            (None, None) => 0,
        };
        debug_assert!(self.water_top.is_none() || self.bank.is_none());
        debug_assert!(self.flow < 16, "a flow of {}", self.flow);
        // Bits 49..=53 the water's fill (0..=16), 54..=57 its flow (0..=8),
        // 58..=61 what the surface wears, 62 a bank.
        1 << 63
            | u64::from(self.bank.is_some()) << 62
            | (self.cover as u64) << 58
            | u64::from(self.flow) << 54
            | u64::from(self.fill16) << 49
            | water << 32
            | height(self.top) << 16
            | height(self.surface)
    }

    /// [`packed`](Self::packed), back.
    fn unpacked(word: u64) -> Self {
        let height = |at: u32| i32::from((word >> at) as u16 as i16);
        Self {
            surface: height(0),
            top: height(16),
            water_top: (word >> 48 & 1 == 1).then(|| height(32)),
            fill16: (word >> 49 & 0x1f) as u8,
            flow: (word >> 54 & 0xf) as u8,
            cover: Cover::from_u8((word >> 58 & 0xf) as u8),
            bank: (word >> 62 & 1 == 1).then(|| height(32)),
        }
    }
}

// Every cover fits the 4 bits a column packs it in.
const _: () = assert!((Cover::Mud as u64) < 16);

// Every height a column can hold fits the 16 bits it is packed in.
const _: () = assert!(
    SEA_LEVEL + map::maps::SEA_FLOOR_MIN as i32 - PIT_FLOOR_SEARCH >= i16::MIN as i32
        && SEA_LEVEL + SURFACE_MAX <= i16::MAX as i32
);

/// One level-0 column under a coarse cell ([`NodeGround`]): the `y` of its
/// surface block (what it is made of is by depth below that), of its top
/// -- the highest block of ground the sky sees in it
/// ([`WorldGen::column_top`]) -- and of its four neighbours' tops and
/// surfaces, which is where it shows a side at level 0: every row above a
/// neighbour's top and at or under its own. Above the neighbour's
/// *surface* that side is a riser of the height field; from the surface
/// down to the neighbour's top it is the wall of the pit a cave has opened
/// there. And where in the cell it stands.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Covered {
    pub(crate) surface: i32,
    pub(crate) top: i32,
    /// What its surface wears ([`Column::cover`]).
    pub(crate) cover: Cover,
    /// The four neighbours' tops.
    pub(crate) around: [i32; 4],
    /// The four neighbours' surfaces.
    pub(crate) beside: [i32; 4],
    /// The column's own water top, and the four neighbours', blocks above the sea
    /// ([`NO_COVERED_WATER`] for none): small ints, as a level-3 node holds 16,384 of
    /// these. Read by [`Covered::water`] and [`Covered::beside_water`].
    wet: [i16; 5],
    /// The top of the still water the column holds back ([`Column::bank`]), as `wet`.
    holds: i16,
    /// And their flow directions (a river's water: non-zero): own, then beside.
    flows: [u8; 5],
    /// Blocks from the cell's corner, along x and along z.
    pub(crate) at: [u8; 2],
}

/// "No water" in a [`Covered`] record's water tops.
const NO_COVERED_WATER: i16 = i16::MIN;

impl Covered {
    /// The water top of the column itself.
    pub(crate) fn water(&self) -> Option<i32> {
        (self.wet[0] != NO_COVERED_WATER).then(|| SEA_LEVEL + i32::from(self.wet[0]))
    }

    /// The record of the column at `(i, j)` of `column`, `at` blocks from its
    /// cell's corner.
    fn of(column: &impl Fn(i32, i32) -> Column, [i, j]: [i32; 2], at: [u8; 2]) -> Self {
        let own = column(i, j);
        let near =
            [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(di, dj): (i32, i32)| column(i + di, j + dj));
        Covered {
            surface: own.surface,
            top: own.top,
            cover: own.cover,
            around: near.map(|c| c.top),
            beside: near.map(|c| c.surface),
            wet: [
                Covered::pack_water(own.water_top),
                Covered::pack_water(near[0].water_top),
                Covered::pack_water(near[1].water_top),
                Covered::pack_water(near[2].water_top),
                Covered::pack_water(near[3].water_top),
            ],
            holds: Covered::pack_water(own.bank),
            flows: [
                own.flow,
                near[0].flow,
                near[1].flow,
                near[2].flow,
                near[3].flow,
            ],
            at,
        }
    }

    /// The column as the cell rule reads it.
    pub(crate) fn ground(&self) -> Ground {
        Ground {
            bank: (self.holds != NO_COVERED_WATER).then(|| SEA_LEVEL + i32::from(self.holds)),
            ..Ground::dry_or_sea(self.surface, self.water(), self.flow())
        }
    }

    /// The water top of the neighbour `d`.
    pub(crate) fn beside_water(&self, d: usize) -> Option<i32> {
        (self.wet[d + 1] != NO_COVERED_WATER).then(|| SEA_LEVEL + i32::from(self.wet[d + 1]))
    }

    /// The flow direction of the column itself.
    pub(crate) fn flow(&self) -> u8 {
        self.flows[0]
    }

    /// The flow direction of the neighbour `d`.
    pub(crate) fn beside_flow(&self, d: usize) -> u8 {
        self.flows[d + 1]
    }

    /// The packed form of a water top.
    fn pack_water(water: Option<i32>) -> i16 {
        water.map_or(NO_COVERED_WATER, |w| (w - SEA_LEVEL) as i16)
    }
}

/// The ground under a coarse node, cell by cell: what
/// [`WorldGen::generate_aniso`] makes the node of.
pub(crate) struct NodeGround<'a> {
    /// The node's corner column, `(x, z)`, and its cells' width in blocks.
    corner: [i32; 2],
    step: i32,
    /// Any level-0 column, by its offset from the corner: the node's own and
    /// the ring around it asked once, anything further worked out when asked
    /// -- what the cave rule asks of the ground around a cell
    /// ([`WorldGen::cave_opens_only_where_level_0_does`]).
    column: Box<dyn Fn(i32, i32) -> Column + 'a>,
    /// The tops of cells other than the node's own, by corner and width, as
    /// they are worked out: an accelerator only (§3).
    other_tops: std::cell::RefCell<std::collections::HashMap<(i32, i32, i32), i32>>,
    /// The columns of cells outside the node, by corner, as a riser along its
    /// edge asks for them: an accelerator only, like `other_tops`.
    other_cells: std::cell::RefCell<std::collections::HashMap<(i32, i32), Vec<Covered>>>,
    /// Columns per cell: the cell's width squared.
    per_cell: usize,
    /// Every cell's level-0 columns, **sorted by top, ascending**, cell
    /// after cell (`z` outer). All of them say what the cell's sides are
    /// made of ([`WorldGen::coarse_block`]).
    columns: Vec<Covered>,
    /// Every cell's top ([`WorldGen::cell_top`]).
    tops: Vec<i32>,
    /// What each cell draws of the wood on it ([`WorldGen::stand_over`]): over its top,
    /// so the cell reaches to the top of that. Empty in a node without any.
    stands: Vec<Option<wood::Stand>>,
    /// Every cell's envelope ([`WorldGen::cell_envelope`]): its highest
    /// column top, what the node's top faces rise to when it is drawn late
    /// (issue #423).
    envelopes: Vec<i32>,
    /// Every cell's floor ([`WorldGen::cell_floor`]): its lowest column
    /// top, which no finer level stands ground -- or a tree -- under: how
    /// far down a late node's tree is swept (issue #423).
    floors: Vec<i32>,
    /// Every cell's water top: the highest among its columns'
    /// ([`Column::water_top`]), `None` where all of them are dry.
    waters: Vec<Option<i32>>,
    /// Per cell, the lowest top among its columns' neighbours: at or
    /// under it none of the cell's columns shows a side face at level 0.
    lows: Vec<i32>,
    /// The highest water there is over the node ([`WorldGen::water_bound`]).
    bound: i32,
    /// Per cell, the lowest top among the four cells beside it **as they
    /// stand with no cave in the ground** (the rule over the surfaces):
    /// where its own risers end. Beside a cell of the next node, whose top
    /// this node does not work out, [`OUTSIDE_FOOT`] cells' widths under
    /// the lowest surface along that edge. Under this a row facing lower
    /// ground is the wall of a pit, not part of a riser.
    feet: Vec<i32>,
}

/// How far under the lowest column along a node's edge the foot of a riser
/// is taken to be, in cells' widths, where the cell beyond the edge belongs
/// to the next node and its top is not worked out. **Chosen, not derived**:
/// deep enough for a slope of four blocks to the block across that cell; a
/// row taken for part of a riser that is in fact buried is never seen.
const OUTSIDE_FOOT: i32 = 2;

/// One cell of a [`NodeGround`].
#[derive(Clone, Copy)]
struct CellColumns<'a> {
    columns: &'a [Covered],
    top: i32,
    low: i32,
    foot: i32,
}

impl<'a> NodeGround<'a> {
    /// The ground of a node of 16 x 16 cells, each `step` blocks wide, whose
    /// corner column is `corner`, over the columns `column(i, j)`, asked in
    /// blocks from that corner: from one cell's width outside the node to
    /// one cell's width past its far side to work the cells out (a column's
    /// neighbours, and the cells around a cell that might hold a summit),
    /// and further for the cave rule's cells around a cave. The world's own
    /// columns for a real node ([`WorldGen::node_ground`]); a test hands in
    /// ones made by hand.
    pub(crate) fn over(
        corner: [i32; 2],
        step: i32,
        column: impl Fn(i32, i32) -> Column + 'a,
        river: impl Fn(i32, i32, i32) -> Option<i32>,
    ) -> Self {
        let height = |i: i32, j: i32| column(i, j).top;
        let surface = |i: i32, j: i32| column(i, j).surface;
        let cells = Chunk::SIZE as i32;
        let per_cell = (step * step) as usize;
        let count = (cells * cells) as usize;
        let mut columns = Vec::with_capacity(count * per_cell);
        let (mut tops, mut lows) = (Vec::with_capacity(count), Vec::with_capacity(count));
        let (mut envelopes, mut floors) = (Vec::with_capacity(count), Vec::with_capacity(count));
        let mut waters = Vec::with_capacity(count);
        // Every cell's top with no cave in the ground: the feet's.
        let mut whole = Vec::with_capacity(count);
        for cz in 0..cells {
            for cx in 0..cells {
                let start = columns.len();
                let mut water = None;
                for dz in 0..step {
                    for dx in 0..step {
                        let (i, j) = (cx * step + dx, cz * step + dz);
                        let own = column(i, j);
                        // (A river's water is the cell's as a whole, below.)
                        if step == 1 || own.flow == 0 {
                            water = water.max(own.water_top);
                        }
                        columns.push(Covered::of(&column, [i, j], [dx as u8, dz as u8]));
                    }
                }
                let cell = &mut columns[start..];
                // A fixed order among columns as high as each other: the
                // hash that picks a cell's face walks them in this order.
                cell.sort_unstable_by_key(|c| (c.top, c.at[1], c.at[0]));
                lows.push(
                    cell.iter()
                        .flat_map(|c| c.around)
                        .min()
                        .expect("a cell covers a column"),
                );
                // The cell's columns are sorted by top: its lowest first.
                floors.push(cell[0].top);
                let top = WorldGen::top_over(&height, cx * step, cz * step, step, step);
                let wet = river(cx * step, cz * step, step);
                let top = wet.map_or(top, |y| top.min(y - 1));
                water = water.max(wet);
                if let Some(y) = wet {
                    let k = floors.len() - 1;
                    let lowest = floors[k];
                    floors[k] = lowest.min(y - 1);
                }
                tops.push(top);
                envelopes.push(WorldGen::top_over_by(
                    TopRule::Max,
                    &height,
                    cx * step,
                    cz * step,
                    step,
                    step,
                ));
                waters.push(water);
                // The same over the surfaces: the same number wherever no
                // cave has opened a column of the cells around.
                whole.push(WorldGen::top_over(
                    &surface,
                    cx * step,
                    cz * step,
                    step,
                    step,
                ));
            }
        }
        // Where each cell's risers end: the lowest ground beside it.
        let feet = (0..count as i32)
            .map(|at| {
                let (cx, cz) = (at % cells, at / cells);
                GROUND_DIRECTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(d, [dx, dz])| {
                        let (nx, nz) = (cx + dx, cz + dz);
                        if (0..cells).contains(&nx) && (0..cells).contains(&nz) {
                            return whole[(nz * cells + nx) as usize];
                        }
                        // The next node's cell: from the columns of it that
                        // stand along this edge.
                        let edge = |c: &&Covered| {
                            let along = c.at[if dx != 0 { 0 } else { 1 }] as i32;
                            along == if dx + dz > 0 { step - 1 } else { 0 }
                        };
                        columns[at as usize * per_cell..][..per_cell]
                            .iter()
                            .filter(edge)
                            .map(|c| c.beside[d])
                            .min()
                            .expect("a cell has a column on every edge")
                            - OUTSIDE_FOOT * step
                    })
                    .min()
                    .expect("four sides")
            })
            .collect();
        Self {
            corner,
            step,
            column: Box::new(column),
            other_tops: Default::default(),
            other_cells: Default::default(),
            per_cell,
            columns,
            tops,
            stands: Vec::new(),
            envelopes,
            floors,
            waters,
            bound: SEA_WATER,
            lows,
            feet,
        }
    }

    /// The top ([`WorldGen::column_top`]) of the level-0 column `(x, z)`, in
    /// world blocks.
    fn column_top(&self, x: i32, z: i32) -> i32 {
        (self.column)(x - self.corner[0], z - self.corner[1]).top
    }

    /// The top ([`WorldGen::cell_top`]) of the cell `w` blocks wide at
    /// corner `(x0, z0)`, in world blocks, over this ground: one of the
    /// node's own cells as it was worked out, any other by the one rule
    /// ([`WorldGen::top_over`]).
    fn cell_top(&self, x0: i32, z0: i32, w: i32) -> i32 {
        let (i, j) = (x0 - self.corner[0], z0 - self.corner[1]);
        let cells = Chunk::SIZE as i32;
        if w == self.step
            && (0..cells).contains(&i.div_euclid(w))
            && (0..cells).contains(&j.div_euclid(w))
        {
            return self.tops[(j / w * cells + i / w) as usize];
        }
        if let Some(&top) = self.other_tops.borrow().get(&(x0, z0, w)) {
            return top;
        }
        let top = WorldGen::top_over(&|x, z| self.column_top(x, z), x0, z0, w, w);
        self.other_tops.borrow_mut().insert((x0, z0, w), top);
        top
    }

    /// Hands `read` the columns of the cell of this width with its corner at
    /// `(x0, z0)`, in world blocks: one of the node's own, or one beside it.
    fn with_cell(&self, x0: i32, z0: i32, read: &mut dyn FnMut(&[Covered])) {
        let (i, j) = (x0 - self.corner[0], z0 - self.corner[1]);
        let (w, cells) = (self.step, Chunk::SIZE as i32);
        if (0..cells).contains(&i.div_euclid(w)) && (0..cells).contains(&j.div_euclid(w)) {
            return read(self.cell((j / w * cells + i / w) as usize).columns);
        }
        let mut others = self.other_cells.borrow_mut();
        let columns = others.entry((x0, z0)).or_insert_with(|| {
            (0..w)
                .flat_map(|dz| (0..w).map(move |dx| (dx, dz)))
                .map(|(dx, dz)| Covered::of(&self.column, [i + dx, j + dz], [dx as u8, dz as u8]))
                .collect()
        });
        read(columns);
    }

    fn stand(&self, at: usize) -> Option<wood::Stand> {
        self.stands.get(at).copied().flatten()
    }

    /// The top block the cell draws: its ground's, or that of the wood on it.
    fn drawn_top(&self, at: usize) -> i32 {
        self.stand(at).map_or(self.tops[at], |stand| stand.top)
    }

    fn cell(&self, at: usize) -> CellColumns<'_> {
        CellColumns {
            columns: &self.columns[at * self.per_cell..][..self.per_cell],
            top: self.tops[at],
            low: self.lows[at],
            foot: self.feet[at],
        }
    }
}

/// The level-0 columns one coarse cell covers and the top it draws
/// ([`WorldGen::cell_ground`]): what a neighbouring node needs to know what
/// the cell shows at a block, without generating its node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellGround {
    /// The cell's corner column, and its width in blocks.
    pub x0: i32,
    pub z0: i32,
    pub w: i32,
    /// The `y` of the top block the cell draws: its ground's
    /// ([`WorldGen::cell_top`]), or in a wood the top of what stands on it.
    pub top: i32,
    /// The `y` of the ground's own top block.
    pub ground: i32,
    /// The `y` of the highest top among its columns.
    pub peak: i32,
    /// The highest water top among its columns ([`Column::water_top`]).
    pub water_top: Option<i32>,
    /// Each column's top ([`WorldGen::column_top`]), row by row (`z` outer).
    tops: Vec<i32>,
    /// The highest water there is over the cell ([`WorldGen::water_bound`]).
    bound: i32,
}

/// `a / b` for `b > 0`, rounded to the nearest whole number, **a half to
/// the even one**: rounding halves one way would lift (or lower) every cell
/// whose columns split evenly, and that is a level of the whole ground
/// standing a fraction of a block off the next.
fn div_round_half_even(a: i64, b: i64) -> i64 {
    let (q, r) = (a.div_euclid(b), a.rem_euclid(b));
    match (2 * r).cmp(&b) {
        std::cmp::Ordering::Less => q,
        std::cmp::Ordering::Greater => q + 1,
        std::cmp::Ordering::Equal => q + (q & 1),
    }
}

/// Bumped whenever a change in this file could change already-generated
/// terrain's shape -- any of the constants above, `is_cave`,
/// `surface_height`, or the noise functions themselves. Save/load (block
/// 1.9, §7.2) refuses to load a world whose header disagrees with this: an
/// old save's *unedited* chunks are regenerated on load (§7.4), so a
/// changed generator would silently reshape the world around the player's
/// edits if this weren't checked -- the failure mode §7.4 names directly.
///
/// **4** (block 3.1, issue #340): water stands in every column below
/// [`SEA_LEVEL`], and a cave cell beside it is sealed.
///
/// **5** (issue #350): the ground is the maps' (coasts, ranges, rivers),
/// not the noise of the old height field, and the maps of a world are made
/// from its seed mixed with [`CONTINENT_SEED_MIX`]: every column of every
/// seed changes. An old save would load into new land, its buildings in the
/// air or under the ground, so the game sets it aside and starts afresh.
///
/// **6** (block 3.4, issue #354): the ground climbs from the river lines, a
/// channel is cut in it with the river's water in it, and no cave opens under
/// or beside a river.
///
/// **7** (block 3.3, issue #348): the giant canyons. The land round a chosen
/// river is lifted and cut by walls of rock, in its layers' colours.
///
/// **8** (issue #353): the lakes. A node of map levels 0 to 2 may have a lake (the climb
/// across it is cheaper, a river's line falls only outside it), its water and floor
/// are in the columns, and a closed basin holds water at its own level. Every map
/// level's heights near a lake move, so every column near one changes.
///
/// **9** (issue #569, `docs/LAND.md` steps 1 and 2): the land and the sea as the
/// owner decided them. The sea is 27% of the world and not 45%, it winds into the
/// land in arms, and islands stand in it. The land field of every seed is another
/// one, so every column changes.
///
/// **12** (issue #614, `docs/LAND.md` §4.2): the islands of the new land repaired.
/// The sea floor off an island's beach goes down as on any other coast, its
/// streams end in the sea, and no island of a group is under 32 blocks across. The
/// land field, the shores of the islands' streams and so the columns near an
/// island change. (10 and 11 are other work's numbers.)
///
/// **13** (issues #354 and #609, `docs/PHASE3_ARCHITECTURE.md` §12.31 and §12.32): still
/// water is held by a bank. A lake's column beside a river at another level is ground,
/// but where that river enters or leaves; a basin's water takes the lower river that
/// runs into it; no cave opens in the bank or the shore of a lake under its level; and
/// a river that leaves a lake is held at the lake's level across the joints of its
/// line. Columns beside lakes and basins change, and the beds of rivers that leave a
/// lake.
///
/// **16** (issue #535, `docs/CAVES.md`): the caves lie along cracks
/// in the rock, under a roof, and open in walls of rock and where the land has sunk onto
/// one. The tunnels of a noise are gone, and with them the round pits they opened in the
/// ground. A cave under a sea or a lake is dry. Every chunk that holds rock may change.
/// (14 and 15 are other work's numbers.)
///
/// **17** (issue #348, §12.21.13): every giant canyon has a floor of its own, a
/// river from wall to wall, a green valley or red sand. Only columns inside a
/// canyon change.
///
/// **18** (issue #357, `docs/MOUNTAINS.md` §8): the mountains. The rock is in the climb, so
/// they have cliffs and ledges; summits stand alone, and hills are suddenly steep in
/// patches. A canyon's ledges under 8 blocks wide are bare rock. The climb of every map
/// level changes, so every column does.
///
/// **19** (issue #365, `docs/BIOMES.md`): the ten lands. The climate has half the scale
/// and a steeper fall with height, so the rivers, the lakes and the canyons' floors that
/// it draws lie elsewhere; the ground wears what its land wears, and every land grows
/// trees of its own. Iron lies at every height. And a canyon's floor that narrows down to
/// its river goes by the arm of it whose bank is the nearest (issue #643). Every column may
/// change.
pub const WORLDGEN_VERSION: u32 = 19;

/// How a coarse cell's top is worked out from the level-0 columns it covers
/// ([`WorldGen::cell_top`]; issue #423). **A measurement switch, not a
/// setting**: the two rules are what the owner is deciding between, and the
/// build draws by one of them, [`TOP_RULE`].
///
/// Level 0 is the same under both (a cell one column wide is that column),
/// so the world itself -- what is simulated, saved and edited -- does not
/// change, and neither does [`WORLDGEN_VERSION`]. What changes is every
/// coarser level of detail: the voxel levels 1 to 3, the far terrain's quads
/// (`crate::far::quad_top`), and the coarse trees that stand on their cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopRule {
    /// The mean of the columns' tops, a half to the even block, and where the
    /// cell holds a summit the highest mean of its four half-width cells
    /// (`docs/PHASE3_ARCHITECTURE.md` §9.3). **What the game draws.** A slope
    /// neither sinks nor rises at a ring edge; a ridge stands up to a few
    /// blocks under level 0's, so a coarser level's skyline is lower than a
    /// finer one's.
    Mean,
    /// The highest of the columns' tops: #423 decision 1 as written, and the
    /// first version of #432. A coarser level's skyline is never under a
    /// finer one's where every column is visited (cells up to 8 blocks; a
    /// far quad wider than that takes the highest of its samples). Every
    /// slope stands higher the coarser the level (§9.4's study).
    Max,
}

/// The rule this build draws by: [`TopRule::Mean`], or [`TopRule::Max`] when
/// built with the `top-rule-max` feature (`cargo build --release --features
/// top-rule-max`), so the two can be flown and measured against each other.
/// Fixed at build time, so every caller -- voxels, far terrain, trees, a
/// server -- draws by the same rule and none can be handed the other.
pub const TOP_RULE: TopRule = if cfg!(feature = "top-rule-max") {
    TopRule::Max
} else {
    TopRule::Mean
};

/// Seeded terrain + cave generator. See the module docs and
/// `docs/PHASE1_ARCHITECTURE.md` §8 for the contract this must hold to.
///
/// Cloning is cheap: the maps of the seed are shared (`Arc`) by every clone and
/// every thread. Two are equal when their seeds are.
#[derive(Clone, Debug)]
pub struct WorldGen {
    seed: u64,
    maps: std::sync::Arc<map::maps::Maps>,
    /// Set on the value [`lod`](Self::lod) makes for one far patch: the
    /// surface is then the ground that patch's quads are drawn from.
    lod: Option<std::sync::Arc<LodGround>>,
    /// Set on the value [`tiled`](Self::tiled) makes for one chunk or node: the
    /// fits of its columns, taken once.
    tile: Option<std::sync::Arc<map::maps::Tile>>,
    /// Set with `tile`: the river lines within reach of its area, asked once
    /// (issue #354); `None` where the tile has none. A column no line reaches is
    /// the maps' own.
    rivers: Option<std::sync::Arc<river_ground::Rivers>>,
    /// The scratch the single-column path asks the river lines with: kept, so
    /// that a walk along a river costs a scan (a speed, never a result).
    scratch: std::sync::Arc<Scratch>,
    /// Set with `tile` or `lod` when the maps have the giant canyons (§12.21):
    /// what the job's area reads of them, the winners found once.
    canyon: Option<std::sync::Arc<canyon::ground::Patch>>,
    /// The canyons' rock (§12.21.9): the stack whose layers colour their
    /// walls. `None` in a world without canyons, where rock is stone.
    rock: Option<std::sync::Arc<canyon::walls::Climb>>,
    /// Set by [`remembering`](Self::remembering): the columns of the tile's
    /// area that were asked for.
    columns: Option<std::sync::Arc<columns::Columns>>,
    /// The caves along the cracks. `None` on the picture tests' land, which has its own
    /// ([`over_test_land`](Self::over_test_land)), and where the land is asked as it lay
    /// before any of it sank into one ([`sinkholes`]).
    cracks: Option<CrackCaves>,
    /// The table of grounds, and of biomes, in a world that has them
    /// ([`with_biomes`](Self::with_biomes)), as the game's does.
    surfaces: Option<std::sync::Arc<biome::Surfaces>>,
    /// What this job's area knows of the climate ([`wears`]).
    skies: wears::Skies,
    /// The woods on the land ([`with_wood`](Self::with_wood)): the game's are the lands'.
    wood: Option<wood::Wood>,
    /// Their trees that the jobs of this world have worked out. Of this land with these
    /// woods: who changes either begins with none.
    grown: std::sync::Arc<wood::Grown>,
    /// Set by [`over_test_land`](Self::over_test_land): the height is the old
    /// land's frozen formula (`test_land.rs`), the maps are not asked.
    #[cfg(feature = "test-land")]
    test_land: bool,
}

/// What the river queries keep between calls, and how many were made.
#[derive(Debug, Default)]
struct Scratch {
    pool: std::sync::Mutex<Vec<hydro::Near>>,
    queries: std::sync::atomic::AtomicU64,
    /// The river lines of the last [`LONE_SQUARES`] squares a column was asked
    /// alone in, the newest last ([`WorldGen::lone_rivers`]).
    squares: std::sync::Mutex<Vec<([i32; 2], std::sync::Arc<river_ground::Rivers>)>>,
}

/// The side, in columns, of the square whose river lines a column asked alone
/// is read from ([`WorldGen::lone_rivers`]). *Chosen:* a block the physics or a
/// raycast asks reads its own column, its four neighbours and the trees of the
/// nine chunk columns round it, some 48 blocks across: at most four squares of
/// 64, wherever it falls.
const LONE_SQUARE: i32 = 64;

/// How many of those squares the scratch keeps. *Chosen:* the four round each
/// of four players; a square with a river in reach keeps some 100 KB (its 4,096
/// columns' memo), so 16 are under 2 MB.
const LONE_SQUARES: usize = 16;

/// The widest far quad whose patch is read from a tile of the lattice
/// ([`WorldGen::lod`]). **Chosen**, from `what_a_far_patch_reads`: wider, a
/// patch's samples are sparser than the lattice and a tile would fit more
/// points than the samples read.
const TILED_LOD_QUAD: i32 = map::maps::TILED_QUAD;

/// The ground of one far patch: `q` is its quad width, `view` the regions of
/// the map level `q` reads, taken once for the patch's area (§12.7).
struct LodGround {
    q: i32,
    view: map::maps::View<'static>,
    /// The fits its columns were last mixed of: many are asked beside each other.
    last: map::maps::LastFits,
    /// The columns it was made for.
    area: ([i32; 2], [i32; 2]),
}

impl std::fmt::Debug for LodGround {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LodGround(q {})", self.q)
    }
}

/// **The same land**: of one seed, by the same rules, wearing the same and with the same
/// trees. The seed alone says none of the last three since the ten lands: a world loaded
/// without them was equal to the one that was saved with them.
impl PartialEq for WorldGen {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(feature = "test-land")]
        if self.test_land != other.test_land {
            return false;
        }
        self.seed == other.seed
            && self.maps.land().rules() == other.maps.land().rules()
            && self.surfaces.is_some() == other.surfaces.is_some()
            && self.wood == other.wood
    }
}

impl Eq for WorldGen {}

/// **Provisional** (#350 decision 9, the owner's open question where the new
/// world starts): the mix that puts the default seed's start on a coast with
/// mountains in reach, applied where a `WorldGen` makes its maps (so the maps'
/// own seeds, and everything pinned on them, do not move). Found by a search
/// over mixes of the default seed (program in the PR text): dry origin, sea
/// and 600 blocks of ground within reach of the start `world_spawn` picks.
pub const CONTINENT_SEED_MIX: u64 = 0x4fa9_fa73_2485_1729;

/// The height the rock of the block at `y` is read at, 1/256 block above the
/// sea: the block's middle (§12.21.9).
#[inline]
pub(crate) fn rock_height(y: i32) -> i64 {
    i64::from(y - SEA_LEVEL) * 256 + 128
}

/// The seed the maps of a world with this `seed` are made from.
pub const fn maps_seed(seed: u64) -> u64 {
    seed ^ CONTINENT_SEED_MIX
}

impl WorldGen {
    pub fn new(seed: u64) -> Self {
        Self::with_maps(seed, map::maps::Maps::for_the_game(maps_seed(seed)))
    }

    /// This seed's generator over `maps` made by someone else: **one set of
    /// maps per world**, shared by the server's world, the client's, the far
    /// terrain and every worker, so a region is made once and a cache is
    /// kept once. `maps` must be the maps of `seed` (`maps_seed(seed)`).
    pub fn with_maps(seed: u64, maps: std::sync::Arc<map::maps::Maps>) -> Self {
        debug_assert_eq!(maps.seed(), maps_seed(seed), "the maps of another seed");
        let rock = maps.canyon_rock();
        let cracks = Some(CrackCaves::over(&maps));
        Self {
            seed,
            maps,
            lod: None,
            tile: None,
            rivers: None,
            scratch: Default::default(),
            canyon: None,
            rock,
            columns: None,
            cracks,
            surfaces: None,
            skies: Default::default(),
            wood: None,
            grown: Default::default(),
            #[cfg(feature = "test-land")]
            test_land: false,
        }
    }

    /// **Another generator of the same world**: its seed, its maps (one set, shared)
    /// and everything it is switched to, with none of a job's views and its own
    /// scratch. What each other reader of a world is handed, a client's copy of it
    /// and the far terrain: made over the maps alone it would be another world, for
    /// the maps say neither what the ground wears nor whether it has caves.
    pub fn fresh(&self) -> Self {
        self.switched(self.maps.clone(), self.surfaces.clone())
    }

    /// A generator over `maps`, with the grounds `surfaces` and every other switch as
    /// it stands here.
    fn switched(
        &self,
        maps: std::sync::Arc<map::maps::Maps>,
        surfaces: Option<std::sync::Arc<biome::Surfaces>>,
    ) -> Self {
        let mut gen = Self::with_maps(self.seed, maps);
        gen.surfaces = surfaces;
        gen.wood = self.wood.clone();
        // A generator without caves (the picture tests' land) keeps none.
        if self.cracks.is_none() {
            gen.cracks = None;
        }
        #[cfg(feature = "test-land")]
        {
            gen.test_land = self.test_land;
        }
        gen
    }

    /// **The lands of `docs/BIOMES.md`**, as the game has them: the climate by
    /// [`ClimateRules::BIOMES`](climate::ClimateRules::BIOMES), so the water on
    /// it too, and a biome for every column. Asked where a generator is made,
    /// before any job's share of it.
    pub fn with_biomes(self, surfaces: std::sync::Arc<biome::Surfaces>) -> Self {
        self.switched(self.maps.with_biomes(), Some(surfaces))
    }

    /// **This land under woods** (`docs/BIOMES.md` §8): the maps stay as they are, for
    /// the trees move no ground.
    pub fn with_wood(mut self, wood: wood::Wood) -> Self {
        self.wood = Some(wood);
        self.grown = Default::default();
        self
    }

    /// This world without its grounds, over the same maps: the climate's water
    /// is kept, what the ground wears is not. What `climate_map -- cost` takes
    /// from the world with them to get what the grounds cost.
    #[doc(hidden)]
    pub fn without_grounds(&self) -> Self {
        let mut bare = self.clone();
        bare.surfaces = None;
        bare.grown = Default::default();
        bare
    }

    /// The table of grounds over **the maps as they are**: what a test compares
    /// with the same world without it, the climate's water left where it was.
    #[cfg(test)]
    pub(crate) fn with_grounds_only(mut self, surfaces: std::sync::Arc<biome::Surfaces>) -> Self {
        self.surfaces = Some(surfaces);
        self.grown = Default::default();
        self
    }

    /// This seed over **the old land**, the frozen formula of the picture
    /// tests (`test_land.rs`): `surface_height`, the bounds of a square and
    /// the lod and tile readers answer from it; the maps are never asked.
    /// Its caves are frozen too (`test_caves.rs`); trees and ores go by the plain seed as
    /// ever. Only with the
    /// `test-land` feature, which the game is never built with.
    #[cfg(feature = "test-land")]
    pub fn over_test_land(seed: u64) -> Self {
        let mut gen = Self::new(seed);
        gen.cracks = None;
        gen.test_land = true;
        gen
    }

    /// Whether this is the old land ([`over_test_land`](Self::over_test_land)):
    /// always `false` without the `test-land` feature.
    #[cfg(feature = "test-land")]
    pub(crate) fn on_test_land(&self) -> bool {
        self.test_land
    }

    #[cfg(not(feature = "test-land"))]
    #[inline(always)]
    pub(crate) fn on_test_land(&self) -> bool {
        false
    }

    /// The lowest and highest ground (1/256 block, as the maps' own) over
    /// `[min, max]` (blocks, inclusive): [`map::maps::Maps::surface_bound`],
    /// or the old land's whole range on the test land.
    pub fn surface_bound(&self, min: [i32; 2], max: [i32; 2]) -> (i32, i32) {
        #[cfg(feature = "test-land")]
        if self.test_land {
            return self.test_land_bound();
        }
        self.maps.surface_bound(min, max)
    }

    /// [`surface_bound`](Self::surface_bound) without making a region
    /// ([`map::maps::Maps::surface_bound_known`]); the test land's is always
    /// known.
    pub fn surface_bound_known(&self, min: [i32; 2], max: [i32; 2]) -> Option<(i32, i32)> {
        #[cfg(feature = "test-land")]
        if self.test_land {
            return Some(self.test_land_bound());
        }
        self.maps.surface_bound_known(min, max)
    }

    #[cfg(feature = "test-land")]
    fn test_land_bound(&self) -> (i32, i32) {
        let (lo, hi) = test_land::surface_range();
        ((lo - SEA_LEVEL) * 256, (hi - SEA_LEVEL) * 256)
    }

    /// Make what a job over `[min, max]` (blocks, inclusive) at cell width `q`
    /// reads, before it starts: [`map::maps::Maps::prepare`].
    pub fn prepare(&self, min: [i32; 2], max: [i32; 2], q: i32) {
        if self.on_test_land() {
            return;
        }
        self.maps.prepare(min, max, q);
        // The caves of a job's blocks go by the levels of the valleys round them. (A
        // coarser one reads caves only in a canyon's bare wall, and what that wall is
        // made from has the valleys round it, and in that of a sinkhole.)
        if self.cracks.is_some() && q <= 2 {
            let [first, last] = caves::valleys_round(min, max);
            self.maps.prepare_valleys(first, last);
        }
        if q <= TILED_LOD_QUAD {
            self.prepare_sinkholes(min, max);
        }
    }

    /// **Which far quad widths are drawn from the carved ground** (the tile path,
    /// where a river's bed and banks are in the heights): those of map level 3 up to
    /// [`TILED_LOD_QUAD`]. Wider quads read the plain ground until #355. The one
    /// condition: [`lod`](Self::lod) carves by it, and the far patches take the
    /// finer level's own ground by it where it differs
    /// (`far::finer_reads_other_ground`).
    pub fn far_quad_is_carved(q: i32) -> bool {
        map::maps::lod_level(q) == 3 && q <= TILED_LOD_QUAD
    }

    /// This generator for the far quads of width `q` over `[min, max]` (blocks,
    /// inclusive): its surface is the ground those quads are drawn from
    /// ([`map::maps::Maps::ground_lod`]), read from one view of the regions
    /// taken now -- no lock per column. Columns outside the area panic.
    pub fn lod(&self, q: i32, min: [i32; 2], max: [i32; 2]) -> WorldGen {
        if self.on_test_land() {
            return self.clone();
        }
        // Where quads sample the ground more than once a lattice cell (every
        // column of a quad of 8, a column in four of 16) the lattice is
        // fitted once for the patch -- a tile -- not four fits a column. On
        // map level 3 the lod ground *is* the ground, so a tile gives the
        // same bits. (Fits of its own: the ones the jobs share are the
        // voxels', a patch is as wide as their box, and nothing reads a
        // place again for the next one.)
        if Self::far_quad_is_carved(q) {
            return self.over_tile(min, max, |maps| maps.view(3, min, max).tile(min, max));
        }
        let view = self.maps.view_shared(map::maps::lod_level(q), min, max);
        // The lakes of the patch's map level, asked once for the whole patch (a wide
        // quad draws no river line until #355, but it draws a lake: water at the
        // lake's top and the ground under it as far as its columns show it).
        let lakes = self.maps.has_lakes().then(|| {
            self.with_near(|near| river_ground::Rivers::over_lakes(&self.maps, near, min, max, q))
        });
        WorldGen {
            seed: self.seed,
            maps: self.maps.clone(),
            lod: Some(std::sync::Arc::new(LodGround {
                q,
                view,
                last: Default::default(),
                area: (min, max),
            })),
            tile: None,
            rivers: lakes.filter(|l| !l.is_empty()).map(std::sync::Arc::new),
            scratch: self.scratch.clone(),
            // A far quad of map level 3 reads the canyons' walls at its
            // samples, a line's term only where its canyon is at least half a
            // quad across (§12.21.5); a wider one their lift alone, until
            // parts 1 and 2 hold their lines (§12.21.11).
            canyon: self
                .maps
                .canyon_patch(min, max, map::maps::reads_walls(q), f64::from(q) / 2.0),
            rock: self.rock.clone(),
            columns: None,
            cracks: self.cracks.clone(),
            surfaces: self.surfaces.clone(),
            skies: self.skies_of_patch(q, min, max),
            wood: self.wood.clone(),
            grown: self.grown.clone(),
            #[cfg(feature = "test-land")]
            test_land: false,
        }
    }

    /// **The way to the open** for the ore of a job (`docs/ROCK_LAYERS.md` §1.4):
    /// `None` in a world whose rock does not lie in layers. Every generator of the
    /// world gives the same ore.
    pub fn open(&self) -> Option<layers::Open<'_, impl Fn(i32, i32) -> i32 + '_>> {
        let squares = self.maps.layers()?;
        let ground = |x, z| self.height_without_rivers(x, z);
        Some(layers::Open::new(squares, ground))
    }

    /// The height of the highest block of a column's ground **as if no river had
    /// cut it**: the maps' plane and the giant canyons, walls and floor. What the
    /// ore measures its distance to the open from. Beside a river the ground lies
    /// lower than this, by as much as rivers cut; working their banks out for land
    /// far round a job took a hundred times as long as the rest of it.
    ///
    /// The job's tile gives a column to the bit; the ground of a far quad is
    /// another, and never read here.
    pub(crate) fn height_without_rivers(&self, x: i32, z: i32) -> i32 {
        #[cfg(feature = "test-land")]
        if self.test_land {
            return test_land::surface_height(self.seed, x, z);
        }
        // Not from the job's patch of the canyons: that keeps the first ground a
        // column is asked with, which must be the one the rivers have cut.
        let plane = self.plane_before_rivers(x, z);
        let ground = self.maps.canyon_ground(plane, x, z);
        SEA_LEVEL + ground.div_euclid(256)
    }

    /// The maps' plane at a column, 1/256 block above the sea: the land no river has cut
    /// and no canyon lifted, the same from every generator of the world.
    fn plane_before_rivers(&self, x: i32, z: i32) -> i32 {
        match &self.lod {
            Some(lod) => {
                let here = lod.view.land_here(x, z, &lod.last);
                here.unwrap_or_else(|| self.maps.ground(x, z))
            }
            None => self.plane_at(x, z).0,
        }
    }

    /// How many fits this generator's tile holds, `None` without a tile: what
    /// the tests count a chunk's or a node's ground by.
    pub fn tile_fits(&self) -> Option<usize> {
        self.tile.as_ref().map(|t| t.fits())
    }

    /// This generator for the columns of `[min, max]` (blocks, inclusive):
    /// the ground is fitted once every [`map::maps::LATTICE`] blocks for the
    /// whole area instead of once a column. A column outside the area is
    /// answered as ever, by the same definition, so the area is a speed and
    /// never a result.
    ///
    /// An area inside the tile this generator already has is read from it:
    /// **one tile per job**, however many readers ask inside it. The fits are
    /// the ones every job of the world shares ([`map::fits`]).
    pub fn tiled(&self, min: [i32; 2], max: [i32; 2]) -> WorldGen {
        self.over_tile(min, max, |maps| maps.tile(min, max))
    }

    /// This generator over the tile `make` makes for `[min, max]`, or over the
    /// one it has where that covers the area; itself on the test land, which
    /// has no tiles and no rivers.
    fn over_tile(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        make: impl FnOnce(&map::maps::Maps) -> map::maps::Tile,
    ) -> WorldGen {
        if self.on_test_land() {
            return self.clone();
        }
        if self.tile.as_ref().is_some_and(|t| t.covers(min, max)) {
            return self.clone();
        }
        let tile = make(&self.maps);
        let rivers = self.with_near(|near| {
            river_ground::Rivers::over(
                &self.maps,
                near,
                min,
                max,
                f64::from(tile.max_ground()) / 256.0,
            )
        });
        WorldGen {
            seed: self.seed,
            maps: self.maps.clone(),
            lod: None,
            tile: Some(std::sync::Arc::new(tile)),
            rivers: Some(std::sync::Arc::new(rivers)),
            scratch: self.scratch.clone(),
            canyon: self.maps.canyon_patch(min, max, true, 0.0),
            rock: self.rock.clone(),
            columns: None,
            cracks: self.cracks_with_sinkholes(min, max),
            surfaces: self.surfaces.clone(),
            skies: self.skies_of_tile(min, max),
            wood: self.wood.clone(),
            grown: self.grown.clone(),
            #[cfg(feature = "test-land")]
            test_land: false,
        }
    }

    /// This generator, **working each column of its tile out once**
    /// ([`Columns`](columns::Columns)): for a job that asks for the same
    /// columns again and again. Without a tile it has no area to remember and
    /// is returned as it is; with one it remembers already, what is there is
    /// kept, and every clone of it shares it ([`tiled`](Self::tiled) over an
    /// area inside is one). The generator of a wide far quad remembers the columns its
    /// quads are judged on: their tops ask them, and then what those wear.
    pub fn remembering(mut self) -> WorldGen {
        if let Some(lod) = self.lod.as_ref().filter(|_| self.columns.is_none()) {
            let (_, step, lead) = Self::sampling(lod.q, crate::far::TOP_SAMPLES);
            let columns = columns::Columns::of_quads(lod.area.0, lod.area.1, [step, lead]);
            self.columns = Some(std::sync::Arc::new(columns));
        }
        if self.columns.is_none() {
            self.columns = self.tile.as_ref().map(|tile| {
                let (min, max) = tile.area();
                let biomes = self.surfaces.is_some();
                std::sync::Arc::new(columns::Columns::over(min, max, biomes))
            });
        }
        self
    }

    /// How many columns this generator has worked out and remembered, `None`
    /// for one that remembers nothing: what the tests count a job's by.
    #[cfg(test)]
    pub(crate) fn columns_worked_out(&self) -> Option<usize> {
        self.columns.as_ref().map(|c| c.worked_out())
    }

    /// ...and of how many chunk columns the trees.
    #[cfg(test)]
    pub(crate) fn trees_worked_out(&self) -> Option<usize> {
        self.columns.as_ref().map(|c| c.trees_worked_out())
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The maps of this seed, shared with every clone (§12, #350 part 2).
    pub fn maps(&self) -> &std::sync::Arc<map::maps::Maps> {
        &self.maps
    }

    /// The surface a cell of `step` blocks at corner `(x, z)` is judged
    /// against: its top, [`cell_top`](Self::cell_top). At `step` 1 it is the
    /// block's own column's top ([`column_top`](Self::column_top)).
    ///
    /// (Main took the mean of four of the cell's columns, rounded down; the
    /// first version of issue #423 the highest of all of them. Why neither
    /// is in `cell_top`'s own doc comment.)
    pub fn cell_surface_height(&self, x: i32, z: i32, step: i32) -> i32 {
        self.cell_top(x, z, step.max(1))
    }

    /// The terrain height field in blocks: the row of a column's highest block of
    /// ground. A pure function of `(seed, x, z)` alone (§8.1).
    pub fn surface_height(&self, x: i32, z: i32) -> i32 {
        self.ground_at(x, z).surface
    }

    /// [`surface_height`](Self::surface_height), and what the surface wears
    /// ([`Cover`]): both come of the same ground ([`ground_at`](Self::ground_at)),
    /// worked out once.
    pub fn surface_cover(&self, x: i32, z: i32) -> (i32, Cover) {
        let g = self.ground_at(x, z);
        (g.surface, g.cover)
    }

    /// **The ground and the water of a column: the one place the world decides
    /// both** (issue #354 decision 1). The maps' ground is the plane; where a
    /// river line is within reach ([`river_ground`]) the ground climbs from it,
    /// a channel is cut in it and the river's water stands in the channel; every
    /// other column is the plane's, to the bit, and holds sea water where it is
    /// under the sea. The tile and the single column both end here, so a column
    /// is the same whichever asked.
    ///
    /// **The giant canyons' lift comes last** (§12.21.1: added after the rivers
    /// have carved, never to the plane), with what the surface wears
    /// ([`with_canyons`](Self::with_canyons)). A column whose surface block the
    /// lift raises holds no river's water: the water's own lift is §12.21.11's
    /// 3b. Maps without canyons (the game's, until §12.21.11's 4) leave every
    /// column as the rivers made it.
    ///
    /// **Last of all it may have sunk into a cave** ([`sinkholes`]), in a world with
    /// the caves along the cracks. The ground of a wide far quad is not the blocks',
    /// and lies there as it was.
    ///
    /// In a world with biomes **a swamp's shallow pools** stand in it after all that
    /// ([`with_pools`](Self::with_pools)).
    pub(crate) fn ground_at(&self, x: i32, z: i32) -> Ground {
        let ground = self.ground_without_pools(x, z);
        match &self.surfaces {
            Some(surfaces) => self.with_pools(surfaces, ground, [x, z]),
            None => ground,
        }
    }

    /// [`ground_at`](Self::ground_at) before a swamp's pools stand in it.
    fn ground_without_pools(&self, x: i32, z: i32) -> Ground {
        let land = self.land_at(x, z);
        match &self.cracks {
            Some(cracks) if self.lod.is_none() => self.sunk(cracks, land, [x, z]),
            _ => land,
        }
    }

    /// The ground of a column before any of it sank.
    fn land_at(&self, x: i32, z: i32) -> Ground {
        #[cfg(feature = "test-land")]
        if self.test_land {
            // The old land whole: its frozen height and the sea's water, no river.
            return Ground::of_surface(test_land::surface_height(self.seed, x, z));
        }
        let (carved, river) = self.carved_at(x, z);
        let shaped = self.with_canyons(carved, x, z);
        let (lifted, cover) = (shaped.ground.div_euclid(256), shaped.cover);
        if shaped.water != canyon::floor::Water::Land {
            // A canyon's own floor (§12.21.13): it says what stands here and what becomes of
            // a river of the land, which runs on until it is down at the canyon's own.
            let land = river.and_then(|b| b.water.map(|(top, fill)| (b.surface, top, fill)));
            let (ground, water) = shaped.water.meets(lifted, land);
            let runs = river.filter(|b| b.dir != 0 && water.is_some_and(|w| w.runs));
            let full = if water.is_some() { 16 } else { 0 };
            let cover = match ground.cmp(&lifted) {
                std::cmp::Ordering::Less => Cover::Sand,
                std::cmp::Ordering::Greater if cover == Cover::Land => Cover::RedSand,
                _ => cover,
            };
            // Where the land's own still water ends at a canyon (a lake's shore, a basin's
            // bank, §12.32) what is dry holds it back here too, and a wall the canyon's own.
            let bank = river.and_then(|b| b.bank).max(shaped.water.sill());
            let bank = bank.filter(|_| water.is_none());
            return Ground {
                surface: SEA_LEVEL + ground,
                water: water.map(|w| SEA_LEVEL + w.top),
                fill16: runs.and_then(|b| b.water).map_or(full, |(_, fill)| fill),
                flow: runs.map_or(0, |b| b.dir),
                pool: water.is_some() && runs.is_none(),
                dry_bed: false,
                cover,
                bank: bank.map(|y| SEA_LEVEL + y),
                sunk: false,
            };
        }
        let Some(b) = river.filter(|b| b.surface == lifted) else {
            return Ground {
                cover,
                ..Ground::of_surface(SEA_LEVEL + lifted)
            };
        };
        if let Some((top, fill)) = b.water {
            return Ground {
                surface: SEA_LEVEL + b.surface,
                water: Some(SEA_LEVEL + top),
                fill16: fill,
                flow: b.dir,
                pool: false,
                dry_bed: false,
                sunk: false,
                cover,
                bank: None,
            };
        }
        Ground {
            dry_bed: b.dry_bed,
            cover,
            bank: b.bank.map(|y| SEA_LEVEL + y),
            ..Ground::of_surface(SEA_LEVEL + b.surface)
        }
    }

    /// **The ground of a column before the giant canyons' lift**, 1/256 block
    /// above the sea, and the river's blocks where a river's line reaches it:
    /// the plane, or the river's bed where a river has carved it. The first
    /// two steps of [`ground_at`](Self::ground_at), and the `g` it hands the
    /// lift, which is worked out once per column whoever asks
    /// ([`with_canyons`](Self::with_canyons) keeps the first answer).
    fn carved_at(&self, x: i32, z: i32) -> (i32, Option<river_ground::Blocks>) {
        let (plane, in_tile) = self.plane_at(x, z);
        let river = if self.lod.is_some() {
            // (The far quads wider than a tile's lattice: the river is theirs to
            // draw, #355; the join at q <= 16 is the tile's. Their lakes are drawn:
            // `rivers` holds the lakes alone, asked once for the patch.)
            self.rivers
                .as_ref()
                .filter(|r| r.contains(x, z))
                .and_then(|r| r.column(x, z, plane))
        } else if let Some(r) = self.rivers.as_ref().filter(|r| in_tile && r.contains(x, z)) {
            r.column(x, z, plane)
        } else if plane < 0
            && !(self.maps.has_lakes() && self.maps.land_field(f64::from(x), f64::from(z)).0 >= 0.0)
        {
            // Under the sea no river is worked out; inland under the sea level (a
            // closed basin's floor, §12.26) the lakes' and basins' water is.
            None
        } else {
            self.lone_rivers(x, z).column(x, z, plane)
        };
        (river.map_or(plane, |b| b.ground), river)
    }

    /// Whether the giant canyons' lift raises the surface block of column
    /// `(x, z)` above where the rivers left it (§12.21.1). Such a column holds
    /// no river's water ([`ground_at`](Self::ground_at)), and a cell whose
    /// middle it is draws none ([`river_cell`](Self::river_cell)), until the
    /// water is lifted with the land (§12.21.11's 3b). Nor does one on a canyon's own
    /// floor whose water is the canyon's (§12.21.13).
    fn lifted_at(&self, x: i32, z: i32) -> bool {
        let (carved, _) = self.carved_at(x, z);
        let shaped = self.with_canyons(carved, x, z);
        shaped.water != canyon::floor::Water::Land
            || shaped.ground.div_euclid(256) != carved.div_euclid(256)
    }

    /// The ground at a column with the giant canyons (§12.21.2), `g` without
    /// them (1/256 block above the sea), and what it wears: from the job's
    /// patch where it covers the column, else for the column alone; `g` and
    /// the land's own cover for maps without canyons.
    #[inline]
    fn with_canyons(&self, g: i32, x: i32, z: i32) -> canyon::ground::Shaped {
        match &self.canyon {
            Some(p) if p.covers(x, z) => p.shaped(g, x, z),
            _ => self.maps.canyon_column(g, x, z),
        }
    }

    /// The maps' plane at `(x, z)` in 1/256 block above the sea, and whether this
    /// generator's tile gave it: the ground before any river climbs from it or
    /// cuts it ([`ground_at`](Self::ground_at)'s first step).
    fn plane_at(&self, x: i32, z: i32) -> (i32, bool) {
        match (&self.lod, &self.tile) {
            (Some(l), _) => (l.view.ground_lod_beside(x, z, &l.last), false),
            (None, Some(t)) => match t.get(x, z) {
                Some(g) => (g, true),
                None => (self.maps.ground(x, z), false),
            },
            (None, None) => (self.maps.ground(x, z), false),
        }
    }

    /// How high the land stands at a column with its rivers and canyons, in blocks above the
    /// sea, to the 256th: what its surface block is cut from.
    fn land_height(&self, x: i32, z: i32) -> f64 {
        let (carved, _) = self.carved_at(x, z);
        f64::from(self.with_canyons(carved, x, z).ground) / 256.0
    }

    /// **The height of the land before the rivers**: the maps' plane in blocks
    /// (the test land's own height on the test land). What the places of the
    /// tests are found by ([`places`]): where main has them, at the plane's cost,
    /// and not moved when the river rule is tuned; a test then reads the real
    /// ground at the place.
    #[cfg(any(test, feature = "test-land"))]
    pub(crate) fn plane_height(&self, x: i32, z: i32) -> i32 {
        #[cfg(feature = "test-land")]
        if self.test_land {
            return test_land::surface_height(self.seed, x, z);
        }
        SEA_LEVEL + self.plane_at(x, z).0.div_euclid(256)
    }

    /// **The river lines a column asked alone is read from**: those of the
    /// [`LONE_SQUARE`]-wide square that holds `(x, z)`, kept in the scratch for
    /// the next column asked in it. The physics asks a few dozen columns round a
    /// player each tick, and each would otherwise ask the lines over 529 blocks
    /// across for itself (some 70 to 100 us beside a river, 2026-12-21). A
    /// column is the same read from any area that holds it -- the lines are
    /// asked a square's width and `PAD` round the area, and a tile is the same
    /// rule over a larger one (`a_lone_column_is_the_one_its_own_lines_give`) --
    /// so this is a speed, never a result.
    fn lone_rivers(&self, x: i32, z: i32) -> std::sync::Arc<river_ground::Rivers> {
        let key = [x.div_euclid(LONE_SQUARE), z.div_euclid(LONE_SQUARE)];
        let kept = |squares: &mut Vec<([i32; 2], std::sync::Arc<river_ground::Rivers>)>| {
            let i = squares.iter().rposition(|(k, _)| *k == key)?;
            let hit = squares.remove(i);
            let rivers = hit.1.clone();
            squares.push(hit);
            Some(rivers)
        };
        let squares = || {
            self.scratch
                .squares
                .lock()
                .expect("the scratch is never held across a panic")
        };
        if let Some(rivers) = kept(&mut squares()) {
            return rivers;
        }
        // Worked out with the lock let go: two threads that miss the same square
        // at once each work it out, and the same lines either way.
        let min = [key[0] * LONE_SQUARE, key[1] * LONE_SQUARE];
        let max = [min[0] + LONE_SQUARE - 1, min[1] + LONE_SQUARE - 1];
        let rivers =
            std::sync::Arc::new(self.with_near(|near| {
                river_ground::Rivers::over(&self.maps, near, min, max, f64::MAX)
            }));
        let mut squares = squares();
        if kept(&mut squares).is_none() {
            if squares.len() == LONE_SQUARES {
                squares.remove(0);
            }
            squares.push((key, rivers.clone()));
        }
        rivers
    }

    /// The river column `(x, z)` of lines asked for that column alone, as the
    /// single-column path asked them before [`lone_rivers`](Self::lone_rivers)
    /// kept squares: what a test holds a square's column to.
    #[cfg(test)]
    fn rivers_of_the_column_alone(&self, x: i32, z: i32) -> Option<river_ground::Blocks> {
        let plane = self.maps.ground(x, z);
        if plane < 0 {
            return None;
        }
        self.with_near(|near| {
            river_ground::Rivers::over(&self.maps, near, [x, z], [x, z], f64::MAX)
        })
        .column(x, z, plane)
    }

    /// `f` over a scratch [`hydro::Near`] of the single-column path, taken from
    /// the generator's kept ones and put back.
    fn with_near<R>(&self, f: impl FnOnce(&mut hydro::Near) -> R) -> R {
        self.scratch
            .queries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut near = self
            .scratch
            .pool
            .lock()
            .expect("the scratch is never held across a panic")
            .pop()
            .unwrap_or_default();
        let out = f(&mut near);
        self.scratch
            .pool
            .lock()
            .expect("the scratch is never held across a panic")
            .push(near);
        out
    }

    /// How many river queries this generator (and its clones) has made: what a
    /// test counts a chunk's by (one per tile, never one per column).
    #[cfg(test)]
    pub(crate) fn river_queries(&self) -> u64 {
        self.scratch
            .queries
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// **A river's cell** (issue #354): the top block of a river's water in the
    /// cell of `w` x `w` columns at `(x0, z0)` if the cell is a river's at that
    /// width ([`river_ground::Rivers::wet_cell`]); `None` for a cell of one
    /// column, which is its column's own record, or none. A tile of this generator
    /// answers if it covers the cell, else the lines are asked for the cell. A far
    /// patch's generator of quads wider than 16 ([`lod`](Self::lod)) has none: its
    /// ground is the plain one until #355, its columns' too
    /// ([`ground_at`](Self::ground_at)). Nor has a cell whose middle column the
    /// giant canyons' lift raises ([`lifted_at`](Self::lifted_at)): that column
    /// holds no river's water either, until the water is lifted with the land
    /// (§12.21.11's 3b), and the cell would otherwise be cut down to where the
    /// river was before the lift. Where the river runs down on a canyon's own floor
    /// (§12.21.13) the cell's water stands as high as in that column.
    pub(crate) fn river_cell(&self, x0: i32, z0: i32, w: i32) -> Option<i32> {
        if w < 2 || self.on_test_land() || self.lod.is_some() {
            return None;
        }
        let (x1, z1) = (x0 + w - 1, z0 + w - 1);
        let held = self
            .rivers
            .as_ref()
            .filter(|r| r.contains(x0, z0) && r.contains(x1, z1))
            .cloned();
        let rivers = held.unwrap_or_else(|| {
            std::sync::Arc::new(self.with_near(|near| {
                river_ground::Rivers::over(&self.maps, near, [x0, z0], [x1, z1], f64::MAX)
            }))
        });
        let y = rivers.wet_cell(x0, z0, w)?;
        let (mx, mz) = (x0 + w / 2, z0 + w / 2);
        if self.maps.has_canyons() && self.lifted_at(mx, mz) {
            let own = self.ground_at(mx, mz);
            return own.water.filter(|_| own.flow != 0);
        }
        Some(SEA_LEVEL + y)
    }

    /// A cell's top and water once a river's cell is taken into account
    /// ([`river_cell`](Self::river_cell)): where the cell is a river's, its water
    /// stands at the river's level and its top a block under it, whatever mean
    /// its columns have; where it is not, the water of its columns that are
    /// **not** a river's (a river narrower than the cell is not drawn at its
    /// width). `columns_water` is the highest water over the cell's columns that
    /// are not a river's.
    pub(crate) fn river_cell_top(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        top: i32,
        columns_water: Option<i32>,
    ) -> (i32, Option<i32>) {
        match self.river_cell(x0, z0, w) {
            Some(y) => (top.min(y - 1), columns_water.max(Some(y))),
            None => (top, columns_water),
        }
    }

    /// Whether the cave cell at height `y` of the column `own` stays ground
    /// because a river's bed or its water is the column's or a neighbour's:
    /// within `RIVER_SEAL` blocks under the surface (the bed, in a wet column).
    fn sealed_by_a_river(&self, y: i32, own: Ground, beside: &impl Fn(usize) -> Ground) -> bool {
        y > own.surface - RIVER_SEAL
            && self.may_hold_rivers()
            && (own.flow != 0 || (0..GROUND_DIRECTIONS.len()).any(|d| beside(d).flow != 0))
    }

    /// Whether a river line lies within reach of the columns `[min, max]` (inclusive):
    /// the ground there is the rivers' (`river_ground::PAD` round a line), so the plain
    /// ground wide far quads are drawn from until #355 differs from the carved one
    /// the columns give. What those quads' tests skip.
    #[cfg(test)]
    pub(crate) fn has_a_river_in_reach(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        !self.on_test_land()
            && !self
                .with_near(|near| river_ground::Rivers::over(&self.maps, near, min, max, f64::MAX))
                .is_empty()
    }

    /// Whether any column of the cell of `w` x `w` at `(x0, z0)` is a river's.
    #[cfg(test)]
    pub(crate) fn touches_a_river(&self, x0: i32, z0: i32, w: i32) -> bool {
        (0..w * w).any(|k| self.in_a_river(x0 + k % w, z0 + k / w))
    }

    /// Whether the column `(x, z)` is a river's (under its water or in its dry
    /// bed): no tree grows there. The tree's own rule reads the column's
    /// [`Ground`] once for this and its water (`tree_may_grow`).
    #[cfg(test)]
    pub(crate) fn in_a_river(&self, x: i32, z: i32) -> bool {
        self.ground_at(x, z).in_a_river()
    }

    /// Whether a river may be in the columns this generator answers for: a tile
    /// asks it of its lines, a generator with no tile has no way to say.
    pub(crate) fn may_hold_rivers(&self) -> bool {
        match (&self.tile, &self.rivers) {
            _ if self.on_test_land() => false,
            (Some(_), Some(r)) => !r.is_empty(),
            (Some(_), None) => false,
            (None, _) => true,
        }
    }

    /// The highest block any generated water can stand at in the columns this
    /// generator answers for (issue #354 decision 15, in place of the old
    /// constant): the sea's level, or the highest river water within reach of its
    /// tile. A cell above it needs no question about water. A generator with no
    /// tile answers for any column, and so for none in particular: no bound.
    pub(crate) fn water_bound(&self) -> i32 {
        // A canyon's own water stands no higher than its river did, but where no
        // river's line may be in reach (§12.21.13).
        let pools = self.canyon.as_ref().and_then(|c| c.highest_water());
        let pools = pools.map_or(SEA_WATER, |y| SEA_LEVEL + y);
        match (&self.tile, &self.rivers) {
            _ if self.on_test_land() => SEA_WATER,
            (Some(_), Some(r)) => {
                // A swamp's pools stand higher than the water that makes it one.
                let over = self.surfaces.as_ref().map_or(0, |_| soak::HIGHEST_WET);
                SEA_WATER
                    .max(SEA_LEVEL + r.highest_water() + over)
                    .max(pools)
            }
            (Some(_), None) => SEA_WATER.max(pools),
            (None, _) => i32::MAX,
        }
    }

    /// The ground under the coarse node at `(x0, z0)` whose cells are `step`
    /// blocks wide: every cell's level-0 columns, its top and where its
    /// columns show their sides ([`NodeGround`]).
    ///
    /// Every column of the node's footprint and of one ring around it is
    /// asked once ([`column`](Self::column): its surface, and whether a
    /// cave has opened it) -- 1,156 columns at level 1, 16,900 at level 3
    /// -- and a
    /// cell at the node's edge that might hold a summit asks the cells
    /// beyond it as well (up to one cell's width out; few do). That is what
    /// deriving every level from level 0's own columns costs, and
    /// `generation_cost_report` (`crates/render/tests/lod_consistency`)
    /// measures it.
    fn node_ground(&self, x0: i32, z0: i32, step: i32) -> NodeGround<'static> {
        // The node's columns and a cell's width around them, each worked
        // out when it is first asked for; the few the cave rule asks
        // further out (`cave_opens_only_where_level_0_does`), whenever they
        // are asked. In a job they are the job's own: what the node reads
        // here its border and its morph find worked out.
        let side = (Chunk::SIZE as i32 + 2) * step;
        let gen = self
            .tiled([x0 - step, z0 - step], [x0 + side - step, z0 + side - step])
            .remembering();
        let bound = gen.water_bound();
        let rivers = gen.clone();
        let woods = gen.clone();
        let mut ground = NodeGround::over(
            [x0, z0],
            step,
            move |i, j| gen.column(x0 + i, z0 + j),
            move |i, j, w| rivers.river_cell(x0 + i, z0 + j, w),
        );
        ground.bound = bound;
        if woods.wood.is_some() && step >= wood::SQUARE {
            let cells = Chunk::SIZE as i32;
            ground.stands = (0..cells * cells)
                .map(|k| {
                    let [x, z] = [x0 + k % cells * step, z0 + k / cells * step];
                    let share = || woods.wood_over([x, z], step);
                    woods.stand_over([x, z], step, ground.tops[k as usize], share)
                })
                .collect();
            for at in 0..ground.tops.len() {
                ground.envelopes[at] = ground.envelopes[at].max(ground.drawn_top(at));
            }
        }
        ground
    }

    /// The block a coarse cell at corner `(x, y, z)` draws, or `None` for
    /// air: `v` blocks tall, over the level-0 columns of `cell`.
    ///
    /// **Solid** from the cell's top ([`cell_top`](Self::cell_top)) down: a
    /// row is solid while its lowest block is at or under the top, and the
    /// row that holds the top is cut off at it when the node is drawn
    /// ([`generate_aniso`](Self::generate_aniso)). **Air where a cave has
    /// carved all of it** ([`row_is_cave`](Self::row_is_cave)) and no level
    /// would open it through ground level 0 draws
    /// ([`cave_opens_only_where_level_0_does`](Self::cave_opens_only_where_level_0_does)).
    ///
    /// **Made of what level 0's faces show there** (issue #423 decision 2:
    /// "a coarse riser face takes the mix of materials that level 0's faces
    /// show over the same footprint"). At level 0 a column shows a side face
    /// at every row above a neighbour's *surface* and at or under its own
    /// top -- a riser of the height field -- made of
    /// [`ground_layer`](Self::ground_layer) at that row's depth below the
    /// column's **own** surface. A coarse cell's rows stand for all the side
    /// faces its columns show at those rows, and the cell wears the layer of
    /// **one of them, picked by a hash of the cell's position** -- so over
    /// many cells every layer shows in the share it has at level 0,
    /// whichever way the slope runs. A gentle slope's coarse
    /// riser is then the surface block's side nearly row after row, as its
    /// many one-block risers are at level 0; a steep one is about a third
    /// soil, as level 0's two- and three-block risers are; stone shows where
    /// a column stands more than `1 + SOIL_DEPTH` above a neighbour, which
    /// is a cliff at level 0 too.
    ///
    /// Two rules came before, and each was a measured error
    /// (`crates/render/tests/lod_consistency`, on steep ground, where level
    /// 0's sides are 66% surface block, 33% soil, 0.1% stone):
    /// - by depth below the *cell's* surface (main until #423): one grass
    ///   row, three of soil, then stone down a riser as tall as the cell is
    ///   wide times the slope -- 7 to 40% stone, the owner's "from afar it
    ///   is mostly stone";
    /// - by depth below the lowest covered surface at or above the row (the
    ///   first version of this function): never stone, but the *least*
    ///   depth any of the cell's columns offers, so 81 to 99% surface block
    ///   -- a mountain all grass side from afar and a third soil up close.
    ///
    /// **Where no covered column shows a riser at these rows.** A cell's top
    /// is the mean of its columns, so on a slope its riser reaches below the
    /// lowest of them, down to the top of the next cell as it stands with
    /// no cave in the ground (`cell.foot`): rows that level 0 shows from
    /// that cell's columns. Such a row wears **one of all the risers the
    /// cell's columns show, at any row**, by the same hash: the same slope,
    /// so the same mix.
    ///
    /// **The wall of a pit, under the cell's own risers.** A column beside
    /// a pit shows a side from the pit's floor up to where that neighbour's
    /// surface was ([`column_top`](Self::column_top)): stone under the
    /// soil. At or under the foot a cell's row faces lower ground only
    /// where a pit has sunk the cell beside it, and wears one of *those*
    /// faces its columns show at these rows, by the same hash. Where there
    /// is none either -- the inside of the ground -- it wears the layer
    /// below the lowest covered column at or above it, which is stone in
    /// the end.
    ///
    /// **Why the slope comes first.** A cell is one block a row, so its row
    /// is one material on all four sides. Picked from the slope's risers
    /// and a pit's wall together -- the faces level 0 shows there, in their
    /// shares -- a cell beside a pit wore the wall's stone on the side that
    /// faces the slope as well: 2.4% of a steep footprint's sides at level
    /// 3 where level 0 has 0.1%, and still 1.6% with the pit's wall taken
    /// wherever the slope showed no riser at those very rows (measured when
    /// §9.9 was built: `a_mountain_is_made_of_the_same_from_afar`, the
    /// stone of issue #423 again). So a row that is part of the cell's own
    /// riser wears the slope, and the top rows of a pit's wall on a slope
    /// wear it too. (By depth alone, these rows came out as bands of soil and
    /// stone along the foot of every riser on a slope that steepens: the
    /// stone of issue #423 again.)
    ///
    /// **The cell that holds the top** wears the surface block, as every
    /// real column's top does (#296): its top face is most of what is seen
    /// of it.
    ///
    /// `cell.low` is the lowest top among the covered columns' neighbours:
    /// at or under it no covered column shows a side, so those cells --
    /// most of a node -- are spared the count.
    fn coarse_block(
        &self,
        [x, y, z]: [i32; 3],
        ground: &NodeGround,
        at: usize,
        rocks: &Rocks,
        v: i32,
    ) -> Option<BlockId> {
        let CellColumns {
            columns: covered,
            top,
            low,
            foot,
        } = ground.cell(at);
        // The wood on it, from the first stored row over the ground: a row that holds the
        // ground's top stores ground, and the wood over that top is kept beside it
        // (`AnisoChunk::with_stands`).
        if let Some(stand) = ground.stand(at).filter(|_| y > top) {
            return (y <= stand.top)
                .then(|| rocks.blocks.of_a_stand(stand, self.wood(), y + v - 1));
        }
        if y > top {
            return None;
        }
        let peak = covered
            .last()
            .expect("a cell covers at least one column")
            .top;
        // The columns that reach this row: the others have no ground in it.
        let reaching = &covered[covered.partition_point(|c| c.top < y)..];
        let reaching_blocks = reaching
            .iter()
            .map(|c| (x + c.at[0] as i32, z + c.at[1] as i32, c.top));
        if self.row_is_cave(reaching_blocks, peak, top, y, v)
            && Self::cave_opens_only_where_level_0_does(
                &|x, z| ground.column_top(x, z),
                &|x0, z0, w| ground.cell_top(x0, z0, w),
                [x, z, ground.step],
                top,
                (y, v),
            )
        {
            return None;
        }
        // The cell that holds the top: under water where the water the cell
        // draws stands over it (the sea's, or a river's cell's), as level 0's
        // surface block is under its column's water.
        if top < y + v {
            let wet = Self::sea_water_top(top).is_some()
                || ground.waters[at].is_some_and(|water| water > top);
            return Some(self.top_block(x, z, top, covered, wet, rocks));
        }
        // The level-0 side faces at this cell's rows: one for every
        // neighbour a column stands above, at each row it reaches --
        // `beside` the neighbours' surfaces for the risers of the height
        // field, their tops for the walls of pits as well. One of them,
        // by the cell's hash; `None` where there is none.
        let hash = crate::noise::hash(self.seed ^ COARSE_FACE_SEED_MIX, x, y, z);
        let one_of_the_faces_here = |beside: fn(&Covered) -> [i32; 4]| -> Option<BlockId> {
            if y + v - 1 <= low {
                return None;
            }
            let faces = |c: &Covered, row: i32| -> u64 {
                if row > c.top {
                    return 0;
                }
                beside(c).iter().filter(|&&n| n < row).count() as u64
            };
            let shown: u64 = reaching
                .iter()
                .map(|c| (y..y + v).map(|row| faces(c, row)).sum::<u64>())
                .sum();
            if shown == 0 {
                return None;
            }
            let mut pick = hash % shown;
            for c in reaching {
                for row in y..y + v {
                    let n = faces(c, row);
                    if pick < n {
                        return Some(self.material_in_cell([x, z], c, row, rocks));
                    }
                    pick -= n;
                }
            }
            unreachable!("the pick is under the number of faces counted")
        };
        // A riser of the height field at these rows.
        if let Some(block) = one_of_the_faces_here(|c| c.beside) {
            return Some(block);
        }
        // No covered column shows a riser here.
        let row = y + v - 1;
        if row > foot {
            // Deeper under every side its own columns show than their own steps
            // account for, half a cell's width of the tallest of them: a cliff's edge,
            // where the drop begins in the cell beside. What level 0 shows at
            // these rows stands there, and where it shows nothing, the lowest
            // column's own ground at this depth. On a slope the steps account for
            // the whole riser, which wears all of its own, at every depth of them.
            let steps = covered
                .iter()
                .flat_map(|c| c.beside.map(|n| (c.top - n, n)));
            let (tallest, lowest) = steps.fold((0, i32::MAX), |(tall, low), (step, n)| {
                (tall.max(step), low.min(n))
            });
            if row <= lowest - tallest * ground.step / 2 {
                let beside = self.face_beside([x, y, z], ground, rocks, v, hash);
                return Some(
                    beside
                        .unwrap_or_else(|| self.material_in_cell([x, z], &covered[0], row, rocks)),
                );
            }
            // Part of the cell's own riser all the same: one of all its
            // risers on the height field. A column shows a neighbour one
            // face for every block it stands above that neighbour's
            // surface, the first of its own top block.
            let every =
                |c: &Covered| -> u64 { c.beside.iter().map(|&n| (c.top - n).max(0) as u64).sum() };
            let all: u64 = covered.iter().map(every).sum();
            if all > 0 {
                let mut pick = hash % all;
                for c in covered {
                    for &n in &c.beside {
                        let tall = (c.top - n).max(0) as u64;
                        if pick < tall {
                            let at = c.top - pick as i32;
                            let wet = c.water().is_some();
                            // What level 0 shows there; but a canyon's rock
                            // in the colour of the cell's own row, not of a
                            // block elsewhere on the riser.
                            let wears = self.wears_at_row([x, z], c, at);
                            let [x, z] = rocks.column([x, z], c.at);
                            let layer = self.layer_on(wears, c.surface, c.cover, wet, at);
                            return Some(match layer {
                                GroundLayer::Stone => rocks.stone([x, at, z], row),
                                layer => self.loose(wears, layer, &rocks.blocks),
                            });
                        }
                        pick -= tall;
                    }
                }
                unreachable!("the pick is under the number of faces counted")
            }
        }
        // Under the cell's own risers: the wall of a pit, where a column
        // shows one here.
        if let Some(block) = one_of_the_faces_here(|c| c.around) {
            return Some(block);
        }
        // The inside of the ground. Which rock of the layers it is, is worked out
        // only where a face can show it, and that the whole node says
        // ([`coarse_cells`](Self::coarse_cells)).
        if rocks.in_layers() {
            return Some(rocks.blocks.stone);
        }
        Some(self.inside_block([x, z], covered, row, rocks))
    }

    /// One of the level-0 side faces at the rows `y..y + v` of the cells beside
    /// the cell at `(x, z)` that stand lower than those rows, by `hash`; `None`
    /// where they show none.
    fn face_beside(
        &self,
        [x, y, z]: [i32; 3],
        ground: &NodeGround,
        rocks: &Rocks,
        v: i32,
        hash: u64,
    ) -> Option<BlockId> {
        let w = ground.step;
        let (row, own) = (y + v - 1, [x, z]);
        let lower = [(-1, 0), (1, 0), (0, -1), (0, 1)]
            .map(|(dx, dz)| [x + dx * w, z + dz * w])
            .map(|[x, z]| (ground.cell_top(x, z, w) < row).then_some([x, z]));
        let faces = |c: &Covered, row: i32| -> u64 {
            if row > c.top {
                return 0;
            }
            c.beside.iter().filter(|&&n| n < row).count() as u64
        };
        let mut shown = 0;
        for [x, z] in lower.into_iter().flatten() {
            ground.with_cell(x, z, &mut |columns| {
                for c in columns {
                    shown += (y..y + v).map(|row| faces(c, row)).sum::<u64>();
                }
            });
        }
        if shown == 0 {
            return None;
        }
        let mut pick = hash % shown;
        let mut found = None;
        for [x, z] in lower.into_iter().flatten() {
            ground.with_cell(x, z, &mut |columns| {
                for c in columns {
                    for row in y..y + v {
                        let n = faces(c, row);
                        if found.is_none() && pick < n {
                            // What the column there wears and is made of, in the
                            // colour of rock of this cell's own column and row.
                            let wears = self.wears_at_row([x, z], c, row);
                            let [x, z] = rocks.column(own, c.at);
                            found = Some(self.material_of(
                                [x, row, z],
                                c.surface,
                                c.cover,
                                c.water().is_some(),
                                wears,
                                rocks,
                            ));
                        }
                        if found.is_none() {
                            pick -= n;
                        }
                    }
                }
            });
        }
        found
    }

    /// What the inside of the coarse cell at `(x, z)` over the columns `covered` is
    /// made of at `row`.
    fn inside_block(
        &self,
        cell: [i32; 2],
        covered: &[Covered],
        row: i32,
        rocks: &Rocks,
    ) -> BlockId {
        let at = covered
            .partition_point(|c| c.top < row)
            .min(covered.len() - 1);
        self.material_in_cell(cell, &covered[at], row, rocks)
    }

    /// What the block at `row` of the column `c` of the coarse cell at `(x, z)` is
    /// made of.
    fn material_in_cell(&self, cell: [i32; 2], c: &Covered, row: i32, rocks: &Rocks) -> BlockId {
        let wears = self.wears_at_row(cell, c, row);
        let [x, z] = rocks.column(cell, c.at);
        let wet = c.water().is_some();
        self.material_of([x, row, z], c.surface, c.cover, wet, wears, rocks)
    }

    /// What the column `c` of the coarse cell at `(x, z)` wears, **for its block at
    /// the row `y`**: nothing is asked for a row deeper than any loose ground lies,
    /// or for bare rock, which are stone whatever the column wears. Most rows of a
    /// coarse node are such rows, and a node has hundreds of them a column of cells.
    fn wears_at_row(&self, cell: [i32; 2], c: &Covered, y: i32) -> biome::SurfaceId {
        if c.cover == Cover::Bare || c.surface - y > self.deepest_loose() {
            biome::SurfaceId::PLAIN
        } else {
            self.wears_of_covered(cell, c)
        }
    }

    /// What the column `c` of the coarse cell at `(x, z)` wears.
    fn wears_of_covered(&self, [x, z]: [i32; 2], c: &Covered) -> biome::SurfaceId {
        let at = biome::Place {
            surface: c.surface,
            water: c.water(),
            cover: c.cover,
        };
        let [x, z] = [x + i32::from(c.at[0]), z + i32::from(c.at[1])];
        self.wears([x, z], at, || c.beside)
    }

    /// The block a coarse cell's top wears, its top face being most of what
    /// is seen of it: **what level 0 shows from above over one of its
    /// columns, picked by a hash of the cell** ([`from_above`]) -- so over
    /// many cells each thing level 0 shows from above shows in the share it
    /// has there, as the cell's riser rows do for the sides.
    ///
    /// Until the colour morph every top cell wore the surface block (#296),
    /// and a coarse level showed a pit only where every column of a cell is
    /// one (`row_is_cave`, the nesting rule): on the default seed's
    /// mountains pits open 6.1% of level 0's columns, and the coarse levels
    /// showed 5.1, 3.4 and 1.3% of their ground as pit at cell widths 2, 4
    /// and 8 -- the grey patches a mountain lost from afar (the zoom pairs of
    /// 2026-11-21). A cell that is partly pit now wears the pit's floor in the
    /// share its columns are pit.
    ///
    /// Where no pit shows, the surface block: soil where `wet`, the cell's
    /// own water standing over its top (not the picked column's: a cell at
    /// the sea's level whose pick is a seabed column is dry ground, as on
    /// level 0 beside it, and a river's cell is under water whichever of its
    /// columns is picked).
    ///
    /// [`from_above`]: Self::from_above
    fn top_block(
        &self,
        x: i32,
        z: i32,
        top: i32,
        covered: &[Covered],
        wet: bool,
        rocks: &Rocks,
    ) -> BlockId {
        let c = covered[self.top_pick(x, z, top, covered.len())];
        let column = Column {
            surface: c.surface,
            top: c.top,
            water_top: c.water(),
            fill16: if c.water().is_some() { 16 } else { 0 },
            flow: 0,
            cover: c.cover,
            bank: None,
        };
        // Rock in layers. What level 0 shows from above there can lie farther above or
        // under the cell than the cell is wide: the rim of a cliff, the floor of a pit.
        // Its rock would be a speck of another colour on the wall; the cell shows the
        // rock of its own height, as level 0's wall does.
        let far_off = (c.top - top).abs() > covered.len().isqrt() as i32;
        let rock_at = |row: i32| {
            let [x, z] = rocks.column([x, z], c.at);
            rocks.stone([x, top, z], row)
        };
        let from_above = [x + c.at[0] as i32, z + c.at[1] as i32];
        let wears = self.wears_of_covered([x, z], &c);
        if let Some(floor) = self.pit_from_above(from_above[0], from_above[1], column, rocks) {
            let wet_column = column.water_top.is_some();
            let layer = self.layer_on(wears, c.surface, c.cover, wet_column, c.top);
            let of_rock = rocks.in_layers() && layer == GroundLayer::Stone;
            return if of_rock && far_off {
                rock_at(top)
            } else {
                floor
            };
        }
        // A dry cell can pick a column under water. Its top is land all the same:
        // it wears what flat dry ground at its height wears, not the bed.
        let wears = if !wet && c.water().is_some() {
            let flat = biome::Place {
                surface: top,
                water: None,
                cover: c.cover,
            };
            self.wears(from_above, flat, || [top; 4])
        } else {
            wears
        };
        match self.layer_on(wears, top, c.cover, wet, top) {
            GroundLayer::Stone if rocks.in_layers() && !far_off => rock_at(c.top),
            GroundLayer::Stone => rock_at(top),
            layer => self.loose(wears, layer, &rocks.blocks),
        }
    }

    /// Which of the `columns` level-0 columns of the cell at `(x, z)`, its
    /// top block at `top`, the cell's top shows from above: an index into
    /// them **sorted by surface, then `z`, then `x`** (the order a
    /// [`NodeGround`] keeps a cell's columns in), by a hash of the cell.
    /// The one pick: a voxel cell's top block ([`top_block`](Self::top_block))
    /// and a far quad's top ([`top_layer`](Self::top_layer)) both ask it, so
    /// a far quad over the columns of a voxel cell shows the same column.
    fn top_pick(&self, x: i32, z: i32, top: i32, columns: usize) -> usize {
        (crate::noise::hash(self.seed ^ COARSE_TOP_SEED_MIX, x, top, z) % columns as u64) as usize
    }

    /// [`top_block`](Self::top_block) for a representation that has no
    /// blocks -- the far terrain (#422): **the layer the top of the cell
    /// `[x0, x0 + w) x [z0, z0 + w)` wears**, its top block at `top`
    /// ([`cell_top_sampled`](Self::cell_top_sampled) with the same `n`).
    /// The surface block, or the layer of the pit floor level 0 shows from
    /// above one of its columns ([`pit_floor`](Self::pit_floor)), the column
    /// picked by the cell's hash ([`top_pick`](Self::top_pick)).
    ///
    /// The columns are the `n` x `n` grid `cell_top_sampled` visits, all of
    /// them when `n >= w`: there this is the layer of the block
    /// `generate_aniso` gives the same cell's top, column for column
    /// (`a_far_top_wears_what_the_voxel_cell_wears` holds the two together;
    /// an ore is stone here, as it is to every far face). Wider cells are
    /// sampled, as their tops are: over many cells a pit's floor still shows
    /// in the share the sampled columns are pit.
    pub fn top_layer(&self, x0: i32, z0: i32, w: i32, n: i32, top: i32) -> GroundLayer {
        self.top_cover(x0, z0, w, n, top, None).0
    }

    /// [`top_layer`](Self::top_layer), and **the share of the same columns
    /// a tree may grow on** ([`tree_may_grow`](Self::tree_may_grow)), 0 to
    /// 1 -- 0 for a world without trees (`blocks` `None`, or no oak). One
    /// pass over the columns for both: the far terrain asks for each quad's
    /// (issue #433 item 1), and a column's surface and pit are what both
    /// read.
    ///
    /// Where a tree may grow, one grows in a chunk column in `oak.density`
    /// ([`tree_site`](Self::tree_site)): this share times that chance is
    /// how densely the cell is wooded, in expectation -- what the far
    /// terrain's tint of a quad stands for where its trees are no longer
    /// drawn one by one.
    pub fn top_cover(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
        top: i32,
        blocks: Option<TerrainBlocks>,
    ) -> (GroundLayer, f32) {
        let cover = self.top_wears(x0, z0, w, n, top, blocks);
        (cover.layer, cover.trees)
    }

    /// [`top_cover`](Self::top_cover), and **which ground the cell's top wears**
    /// (`docs/BIOMES.md` §10): the picked column's, as in the voxel cell beside it
    /// ([`top_pick`](Self::top_pick)). In a world with biomes that holds up to cells
    /// of [`PICKED_GROUND`] blocks; a wider one asks the climate once and wears the
    /// ground most of the sampled columns have (equal: the lower id), and its bare
    /// rock is a share of the face, so that no quad of a hundred blocks stands out as
    /// a speck. Where the answer is bare rock, the ground named is the loose one the
    /// others wear: the rock itself is the face's stone.
    pub fn top_wears(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
        top: i32,
        blocks: Option<TerrainBlocks>,
    ) -> TopWears {
        let mut columns: Vec<(Column, i32, i32)> = Self::sample_columns(x0, z0, w, n)
            .map(|(x, z)| (self.column(x, z), z, x))
            .collect();
        let sky = self.sky_of_quad([x0, z0], w);
        let wears = |x: i32, z: i32, at: biome::Place| match &sky {
            Some(sky) => sky.wears(at),
            None => self.wears([x, z], at, || self.surfaces_beside(x, z)),
        };
        let grows = blocks.map_or(0, |blocks| {
            columns
                .iter()
                .filter(|&&(c, z, x)| {
                    // `column`'s top is under its surface exactly where a
                    // cave has carved the surface block away (`pit_floor`).
                    let carved = c.top < c.surface;
                    self.tree_may_grow_on([x, z], c.surface, carved, blocks, |own| {
                        wears(x, z, biome::Place::from(&own))
                    })
                })
                .count()
        });
        let mut trees = grows as f32 / columns.len() as f32;
        if self.wood.is_some() {
            trees *= self.wooded_over([x0, z0], w) as f32 / 1000.0;
        }
        columns.sort_unstable_by_key(|&(c, z, x)| (c.top, z, x));
        let worn = |&(c, z, x): &(Column, i32, i32)| wears(x, z, biome::Place::from(&c));
        let picked = columns[self.top_pick(x0, z0, top, columns.len())];
        let layer = |ground, cover| {
            let (c, wet) = (picked.0, picked.0.water_top.is_some());
            self.layer_on(ground, c.surface, cover, wet, c.top)
        };
        let own = worn(&picked);
        let mut out = TopWears {
            layer: layer(own, picked.0.cover),
            trees,
            surface: own,
            bare: 0.0,
            sloping: 0.0,
        };
        let Some(surfaces) = &self.surfaces else {
            return out;
        };
        if sky.is_none() && !surfaces.get(own).rock {
            return out;
        }
        let mut counts = [0u32; biome::MAX_SURFACES];
        for column in &columns {
            counts[usize::from(worn(column).0)] += 1;
        }
        let grounds = || (0..).map(biome::SurfaceId).zip(surfaces.all()).zip(counts);
        let most = grounds()
            .filter(|((_, ground), count)| !ground.rock && *count > 0)
            .max_by_key(|&((id, _), count)| (count, std::cmp::Reverse(id)));
        // (All of them rock: the picked column's, which shows nowhere.)
        let Some(((most, _), _)) = most else {
            return out;
        };
        out.surface = most;
        if sky.is_some() {
            let rock = grounds().filter(|((_, ground), _)| ground.rock);
            let rock: u32 = rock.map(|(_, count)| count).sum();
            out.bare = rock as f32 / columns.len() as f32;
            let sloping = |c: &Column| c.cover == Cover::Land && c.water_top.is_none();
            let sloping = columns.iter().filter(|(c, ..)| sloping(c)).count();
            out.sloping = sloping as f32 / columns.len() as f32;
            // The rock is a share of the face and not the layer it wears.
            let cover = Some(picked.0.cover).filter(|cover| *cover != Cover::Bare);
            out.layer = layer(most, cover.unwrap_or(Cover::Land));
        }
        out
    }

    /// What level 0 shows from directly above `column`, the column at
    /// `(x, z)` ([`column`](Self::column)), where that is not the surface
    /// block: the floor of the pit a cave has opened there, made of what
    /// that depth below the column's surface is made of. `None` where the
    /// column's surface block stands (no cave carves it): it shows the
    /// surface block.
    ///
    /// The one rule a coarser representation reads a column's top colour
    /// from: the voxel levels as a block (this), the far terrain as a layer
    /// ([`top_layer`](Self::top_layer), #422), both off the same floor.
    pub fn from_above(
        &self,
        x: i32,
        z: i32,
        column: Column,
        blocks: TerrainBlocks,
    ) -> Option<BlockId> {
        self.pit_from_above(x, z, column, &Rocks::alone(self, blocks))
    }

    /// [`from_above`](Self::from_above) in a job that has its rock.
    fn pit_from_above(&self, x: i32, z: i32, column: Column, rocks: &Rocks) -> Option<BlockId> {
        let Column {
            top,
            surface,
            cover,
            ..
        } = column;
        let wet = column.water_top.is_some();
        (top < surface).then(|| {
            let wears = if self.surfaces.is_none() {
                biome::SurfaceId::of_cover(cover)
            } else if surface - top <= self.deepest_loose() {
                self.surface_at(x, z)
            } else {
                biome::SurfaceId::PLAIN
            };
            self.material_of([x, top, z], surface, cover, wet, wears, rocks)
        })
    }

    /// The column at `(x, z)` as every level of detail reads it
    /// ([`Column`]): its surface, and its top -- **the highest block
    /// of ground the sky sees in it**. That is the surface block, or, where
    /// a cave has carved the surface block away, the floor of the pit
    /// ([`pit_floor`](Self::pit_floor)).
    ///
    /// **This is level 0's drawn top**, block for block
    /// (`a_columns_top_is_what_level_0_draws_from_above`), and every
    /// coarser top is the one rule over it ([`cell_top`](Self::cell_top)):
    /// so a pit is ground like any other, a coarse cell over one sinks by
    /// the share of its columns that are pit times their depth, and the
    /// distance morph slides it as it slides a slope
    /// (`docs/PHASE3_ARCHITECTURE.md` §9.9). Until then a top was the mean
    /// of the *surfaces* and a coarse cell was open only where all of its
    /// ground is cave, so a pit appeared out of flat grass on the way in.
    ///
    /// Costs one cave sample over the surface height, and a walk down the
    /// pit where there is one (about one column in fifteen) -- once, for a
    /// generator that is [`remembering`](Self::remembering).
    pub fn column(&self, x: i32, z: i32) -> Column {
        match &self.columns {
            Some(columns) => columns.get(x, z, || self.work_out_column(x, z)),
            None => self.work_out_column(x, z),
        }
    }

    fn work_out_column(&self, x: i32, z: i32) -> Column {
        self.column_over(x, z, self.ground_at(x, z))
    }

    /// [`column`](Self::column) of a ground already worked out.
    fn column_over(&self, x: i32, z: i32, ground: Ground) -> Column {
        Column {
            surface: ground.surface,
            top: self.pit_floor_over(x, z, ground).unwrap_or(ground.surface),
            water_top: ground.water,
            fill16: ground.fill16,
            flow: ground.flow,
            cover: ground.cover,
            bank: ground.bank,
        }
    }

    /// The `y` of the highest block of water in a column whose surface
    /// block is at `surface`, or `None` for a dry one: **the one place the
    /// world decides where water stands** (issue #340 decision 3).
    /// [`SEA_LEVEL`] exactly where the ground is below it. An integer
    /// compare and nothing else (decision 10: no floats added).
    pub const fn sea_water_top(surface: i32) -> Option<i32> {
        if surface < SEA_LEVEL {
            Some(SEA_LEVEL)
        } else {
            None
        }
    }

    /// The surfaces of the four columns beside `(x, z)`, by direction
    /// ([`GROUND_DIRECTIONS`]), worked out when the first is asked for: what
    /// a single-block path hands [`level0`](Self::level0), which asks only
    /// of a cave cell at or under the water.
    fn beside(&self, x: i32, z: i32) -> impl Fn(usize) -> Ground + '_ {
        let asked = std::cell::Cell::new(None::<[Ground; 4]>);
        move |d| {
            let all = asked.get().unwrap_or_else(|| {
                let all = GROUND_DIRECTIONS.map(|[dx, dz]| self.ground_at(x + dx, z + dz));
                asked.set(Some(all));
                all
            });
            all[d]
        }
    }

    /// **The cell rule** (issue #340 decision 4): what the cell `(x, y, z)`
    /// of unedited level-0 terrain is, in a column whose surface block is at
    /// `surface` and whose four neighbours' surfaces are `beside(d)`
    /// ([`GROUND_DIRECTIONS`]). One function, read by every path:
    /// [`generate`](Self::generate), [`block_at`](Self::block_at),
    /// [`terrain_block_at`](Self::terrain_block_at), and every question of
    /// solidity ([`is_solid`](Self::is_solid), [`solid_on`](Self::solid_on),
    /// [`pit_floor`](Self::pit_floor)).
    ///
    /// - solid by the height field and not carved by a cave: ground;
    /// - else, in the bank or on the shore of a lake (§12.32), within [`RIVER_SEAL`]
    ///   blocks down from the lake's level: ground, sealed as below -- the shore holds the
    ///   lake, and a cave opened in it a dry pit under the lake's level;
    /// - else, in a column that holds water, at or under its water's top:
    ///   water -- so a cave under the sea is flooded;
    /// - else, **the seal** (decision 5): a cave cell in a dry column, one
    ///   of whose four neighbours holds water in the cell beside it at this
    ///   `y`, stays ground -- the cave is not carved there. Generated water
    ///   never stands beside air below its own top: no sheet of water at
    ///   the edge of a dry cave. It is made of what its column is made of
    ///   at that depth ([`material_of`](Self::material_of)): stone under
    ///   the soil, which is where nearly every cave is, and soil or the
    ///   surface block where a cave reaches a shore. The issue says
    ///   "stone"; by depth, a sealed cell is ground like the ground around
    ///   it to every reader of a column (a top's colour from above, the far
    ///   terrain's, whether a tree may grow), none of which then needs to
    ///   know the seal exists;
    /// - else air.
    ///
    /// The seal is asked only of a cave cell at or under
    /// [`water_bound`](Self::water_bound), so ground above every water costs
    /// what it did.
    ///
    /// **A cave does not flood** (`docs/CAVES.md` §4.7): the water of a column stands
    /// over its bed and nowhere else, and under a sea lie eight blocks of rock and then a
    /// dry cave. (The picture tests' land's own do, up to the sea's level.)
    fn level0(
        &self,
        x: i32,
        y: i32,
        z: i32,
        own: Ground,
        beside: &impl Fn(usize) -> Ground,
    ) -> Level0 {
        let surface = own.surface;
        let wet = |g: Ground| g.water.is_some_and(|w| y <= w);
        if y > surface {
            // Air by the height field alone: no cave is asked, for it can only take
            // ground away, and water only ever fills what is not solid.
            return if wet(own) { Level0::Water } else { Level0::Air };
        }
        if !self.is_cave([x, y, z], own) {
            return Level0::Ground;
        }
        // No cave opens into a river, its bed or the column beside it: the
        // ground is whole from the bed (the surface of a wet column) down by
        // `RIVER_SEAL` blocks (issue #354).
        if self.sealed_by_a_river(y, own, beside) {
            return Level0::Ground;
        }
        if own.bank.is_some_and(|l| y <= l && y > l - RIVER_SEAL) {
            return Level0::Sealed;
        }
        let floods = self.cracks.is_none();
        if floods && wet(own) {
            return Level0::Water;
        }
        if y > self.water_bound() {
            return Level0::Air;
        }
        let water_beside = |d: usize| {
            let [dx, dz] = GROUND_DIRECTIONS[d];
            let there = beside(d);
            let is_flooded = || floods && self.is_test_cave([x + dx, y, z + dz]);
            wet(there) && (y > there.surface || is_flooded())
        };
        if (0..GROUND_DIRECTIONS.len()).any(water_beside) {
            Level0::Sealed
        } else {
            Level0::Air
        }
    }

    /// What a coarse cell is in a row [`coarse_block`](Self::coarse_block)
    /// leaves open -- above the cell's top, or carved by a cave under it:
    /// **the cell rule for a coarse cell** (issue #340 decisions 4 and 5).
    /// `own` is the cell's water top, the highest among the level-0 columns
    /// it covers, `bound` the highest water there is in its area
    /// ([`water_bound`](Self::water_bound)); `level_0_seals` whether level 0 seals a block of this row
    /// in this cell.
    ///
    /// - **Ground** where level 0 seals any block of the row -- asked first,
    ///   since a cell can cover a dry column beside a wet one, and level 0
    ///   seals the dry one's cave against the wet one's. So a coarse row
    ///   left open holds no block level 0 has sealed, in this cell or in
    ///   any finer one inside it: caves still nest (`coarse_caves_nest`).
    /// - **Water** where the row's middle block (`y + (v - 1) / 2`, the
    ///   issue's rule for a row taller than a block) is at or under the
    ///   cell's water top. A cell's top is the mean of its columns' tops and
    ///   its water top the highest of theirs, so a cell holds water exactly
    ///   where it is drawn under its water: no gap between the two.
    /// - Air otherwise.
    fn coarse_open(
        y: i32,
        v: i32,
        own: Option<i32>,
        bound: i32,
        level_0_seals: impl FnOnce() -> bool,
    ) -> Level0 {
        if y <= bound && level_0_seals() {
            Level0::Sealed
        } else if own.is_some_and(|w| y + (v - 1) / 2 <= w) {
            Level0::Water
        } else {
            Level0::Air
        }
    }

    /// The block a coarse cell at corner `(x, y, z)` stores:
    /// [`coarse_block`](Self::coarse_block)'s ground, and where that leaves
    /// the row open, water, the seal's ground or air
    /// ([`coarse_open`](Self::coarse_open)).
    fn coarse_cell(
        &self,
        [x, y, z]: [i32; 3],
        ground: &NodeGround,
        at: usize,
        rocks: &Rocks,
        v: i32,
    ) -> BlockId {
        if let Some(block) = self.coarse_block([x, y, z], ground, at, rocks, v) {
            return block;
        }
        let cell = ground.cell(at);
        // Only a row a cave has carved under the cell's top: above the top
        // is above the ground the cell draws, air or water and never stone.
        let level_0_seals = || {
            y <= cell.top
                && cell.columns.iter().any(|c| {
                    let (cx, cz) = (x + c.at[0] as i32, z + c.at[1] as i32);
                    (y..=(y + v - 1).min(cell.top)).any(|row| {
                        row <= c.top
                            && self.level0(cx, row, cz, c.ground(), &|d| {
                                Ground::dry_or_sea(c.beside[d], c.beside_water(d), c.beside_flow(d))
                            }) == Level0::Sealed
                    })
                })
        };
        match Self::coarse_open(y, v, ground.waters[at], ground.bound, level_0_seals) {
            Level0::Water => rocks.blocks.water,
            // Ground the cave did not carve: what the inside of the cell is
            // made of at this row, as `coarse_block` ends.
            Level0::Sealed => self.inside_block([x, z], cell.columns, y + v - 1, rocks),
            Level0::Ground | Level0::Air => BlockId::AIR,
        }
    }

    /// The cells of a coarse node, `dims` of them from `origin`, `step` wide and `v`
    /// tall, x first, then y, then z.
    ///
    /// In layered rock the inside of the ground is plain stone in it, but for the
    /// cells a face can show: those above ground beside them that the morph may lower,
    /// which is never under the lowest column of its parent's cell; those beside a
    /// cave; and those the node ends at, as deep as a cave can open beyond it, which
    /// is not known here.
    fn coarse_cells(
        &self,
        origin: [i32; 3],
        [nx, ny, nz]: [usize; 3],
        [step, v]: [i32; 2],
        ground: &NodeGround,
        rocks: &Rocks,
    ) -> Vec<BlockId> {
        let place = |i: usize, j: usize, k: usize| {
            let at = [i as i32 * step, j as i32 * v, k as i32 * step];
            std::array::from_fn(|a| origin[a] + at[a])
        };
        let mut cells = Vec::with_capacity(nx * ny * nz);
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    cells.push(self.coarse_cell(place(i, j, k), ground, k * nx + i, rocks, v));
                }
            }
        }
        if !rocks.in_layers() {
            return cells;
        }
        let parent = |i: usize, k: usize| {
            let (i, k) = (i & !1, k & !1);
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)];
            let floors = four.map(|(di, dk)| ground.floors[(k + dk) * nx + i + di]);
            floors.into_iter().min().expect("four cells")
        };
        for (k, i) in (0..nz).flat_map(|k| (0..nx).map(move |i| (k, i))) {
            let columns = ground.cell(k * nx + i).columns;
            let peak = columns.last().expect("a cell covers a column").top;
            let edge = i == 0 || k == 0 || i == nx - 1 || k == nz - 1;
            // Beyond the edge the foot of the cell's risers, which is taken low there.
            let beside = [(-1, 0), (1, 0), (0, -1), (0, 1)].into_iter();
            let beside = beside.filter_map(|(di, dk)| {
                let (i, k) = (i.checked_add_signed(di)?, k.checked_add_signed(dk)?);
                (i < nx && k < nz).then(|| parent(i, k))
            });
            let foot = ground.cell(k * nx + i).foot;
            let lowest = beside.min().expect("a cell beside it").min(foot);
            // A cave opens this far under the peak of its own cell, and that beyond
            // the edge may be lower than this one.
            let cut = peak - DISTANT_CAVE_DEPTH;
            let past = cut.min(foot - DISTANT_CAVE_DEPTH);
            for j in 0..ny {
                let at = i + nx * (j + ny * k);
                let [x, y, z] = place(i, j, k);
                if cells[at] != rocks.blocks.stone {
                    continue;
                }
                let row = y + v - 1;
                let open = |at: usize| !rocks.blocks.is_solid(cells[at]);
                let beside_a_cave = || {
                    let sides = [(i, nx, 1), (j, ny, nx), (k, nz, nx * ny)];
                    let mut sides = sides.into_iter();
                    sides.any(|(at_side, n, by)| {
                        at_side > 0 && open(at - by) || at_side + 1 < n && open(at + by)
                    })
                };
                let beyond = edge && y > past || (j == 0 || j == ny - 1) && y > cut;
                if row > lowest || beyond || beside_a_cave() {
                    cells[at] = self.inside_block([x, z], columns, row, rocks);
                }
            }
        }
        cells
    }

    /// The `y` of the highest block of ground the sky sees in the column
    /// `(x, z)`: [`column`](Self::column)`.top`. **Where a column stands,
    /// to every level**: `cell_top(x, z, 1)` is this.
    pub fn column_top(&self, x: i32, z: i32) -> i32 {
        self.column(x, z).top
    }

    /// The `y` of the floor of the pit a cave has opened in the column
    /// `(x, z)` whose surface block is at `surface`: the first block of
    /// ground under the carved surface, within [`PIT_FLOOR_SEARCH`] (a
    /// deeper pit shows the block the search stops at). `None` where no
    /// cave carves the surface block. **The one place a pit's floor is
    /// found**: [`column`](Self::column) reads it, and every top and every
    /// top's colour reads that.
    pub fn pit_floor(&self, x: i32, z: i32, surface: i32) -> Option<i32> {
        let own = self.ground_at(x, z);
        debug_assert_eq!(own.surface, surface, "the surface of this column");
        self.pit_floor_over(x, z, own)
    }

    /// [`pit_floor`](Self::pit_floor) of a ground already worked out.
    fn pit_floor_over(&self, x: i32, z: i32, own: Ground) -> Option<i32> {
        let surface = own.surface;
        // Ground is what the cell rule says is: rock, and the seal's.
        let beside = self.beside(x, z);
        let ground = |y: i32| {
            matches!(
                self.level0(x, y, z, own, &beside),
                Level0::Ground | Level0::Sealed
            )
        };
        if ground(surface) {
            return None;
        }
        Some(
            (1..=PIT_FLOOR_SEARCH)
                .map(|d| surface - d)
                .find(|&y| ground(y))
                .unwrap_or(surface - PIT_FLOOR_SEARCH),
        )
    }

    /// Whether `block` is what level 0 shows from above one of the columns
    /// `[x0, x0 + w) x [z0, z0 + w)` that a cave has opened ([`from_above`]):
    /// the other thing a coarse top may wear besides the surface block.
    ///
    /// [`from_above`]: Self::from_above
    #[cfg(test)]
    pub(crate) fn a_pit_under_shows(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        block: BlockId,
        blocks: TerrainBlocks,
    ) -> bool {
        (0..w * w).any(|k| {
            let (x, z) = (x0 + k % w, z0 + k / w);
            self.from_above(x, z, self.column(x, z), blocks) == Some(block)
        })
    }

    /// The level-0 columns the cell `w` blocks wide at corner `(x0, z0)`
    /// covers, and its top ([`CellGround`]): `w * w` surface heights, and
    /// for a cell that might hold a summit a look at the cells around it.
    pub fn cell_ground(&self, x0: i32, z0: i32, w: i32) -> CellGround {
        let w = w.max(1);
        // A cell of a few columns is fitted as ever; a wider one from a tile.
        let tiled;
        let this = if w >= map::maps::LATTICE {
            tiled = self.tiled([x0 - 1, z0 - 1], [x0 + w, z0 + w]);
            &tiled
        } else {
            self
        };
        let columns: Vec<Column> = (0..w * w)
            .map(|k| this.column(x0 + k % w, z0 + k / w))
            .collect();
        let tops: Vec<i32> = columns.iter().map(|c| c.top).collect();
        let top = Self::top_over(
            &|x: i32, z: i32| {
                if (x0..x0 + w).contains(&x) && (z0..z0 + w).contains(&z) {
                    tops[((z - z0) * w + x - x0) as usize]
                } else {
                    this.column_top(x, z)
                }
            },
            x0,
            z0,
            w,
            w,
        );
        let dry_water = columns
            .iter()
            .filter(|c| w == 1 || c.flow == 0)
            .map(|c| c.water_top)
            .max()
            .flatten();
        let (ground, water_top) = this.river_cell_top(x0, z0, w, top, dry_water);
        let share = || this.wood_over([x0, z0], w);
        let top = this
            .stand_over([x0, z0], w, ground, share)
            .map_or(ground, |stand| stand.top);
        CellGround {
            x0,
            z0,
            w,
            top,
            ground,
            peak: *tops.iter().max().expect("a cell covers a column"),
            water_top,
            tops,
            bound: this.water_bound(),
        }
    }

    /// Whether a coarse node whose rows are `v` blocks tall draws the block
    /// at row `y` of `cell` solid: at or under the cell's top, in a row no
    /// cave has carved away ([`row_is_cave`](Self::row_is_cave) and
    /// [`cave_opens_only_where_level_0_does`](Self::cave_opens_only_where_level_0_does),
    /// the rule [`generate_aniso`](Self::generate_aniso) builds the node by). For
    /// judging what a neighbouring node of another level of detail draws,
    /// without generating it.
    ///
    /// `y` is **a block row**, not a stored row's corner: the node is cut
    /// off at the cell's top as it is drawn, so a block above the top is air
    /// whatever row it is stored in.
    pub fn cell_draws_solid(&self, cell: &CellGround, y: i32, v: i32) -> bool {
        if y > cell.top {
            return false;
        }
        let row = y.div_euclid(v) * v;
        if row + v - 1 > cell.ground && cell.top > cell.ground {
            return true;
        }
        let w = cell.w;
        let columns = cell
            .tops
            .iter()
            .enumerate()
            .map(|(k, &top)| (cell.x0 + k as i32 % w, cell.z0 + k as i32 / w, top));
        if !self.row_is_cave(columns, cell.peak, cell.ground, row, v) {
            return true;
        }
        // The cell's own columns are at hand; any other is worked out once
        // (the cells around it share columns).
        let others = std::cell::RefCell::new(std::collections::HashMap::new());
        let column_top = |x: i32, z: i32| {
            let (i, j) = (x - cell.x0, z - cell.z0);
            if (0..w).contains(&i) && (0..w).contains(&j) {
                return cell.tops[(j * w + i) as usize];
            }
            if let Some(&top) = others.borrow().get(&(x, z)) {
                return top;
            }
            let top = self.column_top(x, z);
            others.borrow_mut().insert((x, z), top);
            top
        };
        if !Self::cave_opens_only_where_level_0_does(
            &column_top,
            &|x0, z0, cw| Self::top_over(&column_top, x0, z0, cw, cw),
            [cell.x0, cell.z0, w],
            cell.ground,
            (row, v),
        ) {
            return true;
        }
        // A carved row: open, unless level 0 seals a block of it.
        let level_0_seals = || {
            cell.tops.iter().enumerate().any(|(k, &top)| {
                let (x, z) = (cell.x0 + k as i32 % w, cell.z0 + k as i32 / w);
                let rows = row..=(row + v - 1).min(top).min(cell.ground);
                // The surface only where a row could be sealed at all.
                !rows.is_empty() && {
                    let own = self.ground_at(x, z);
                    let beside = self.beside(x, z);
                    rows.into_iter()
                        .any(|r| self.level0(x, r, z, own, &beside) == Level0::Sealed)
                }
            })
        };
        Self::coarse_open(row, v, cell.water_top, cell.bound, level_0_seals) == Level0::Sealed
    }

    /// Whether a coarse node whose rows are `v` blocks tall holds **water**
    /// at block row `y` of `cell`, where it does not draw the block solid
    /// ([`cell_draws_solid`](Self::cell_draws_solid), which is asked first):
    /// [`coarse_open`](Self::coarse_open), the rule
    /// [`generate_aniso`](Self::generate_aniso) fills a node's open rows by.
    /// What a neighbouring node needs to know whether its own water ends at
    /// the border or goes on (issue #341), without generating the node.
    ///
    /// Above the cell's top a node is read to the block -- rows one block
    /// tall are, and taller ones are cut there with the water over them
    /// ([`AnisoChunk::with_water`]) -- and under it, in a row a cave has
    /// carved, by the stored row.
    pub fn cell_holds_water(cell: &CellGround, y: i32, v: i32) -> bool {
        let (row, v) = if y > cell.top {
            (y, 1)
        } else {
            (y.div_euclid(v) * v, v)
        };
        Self::coarse_open(row, v, cell.water_top, cell.bound, || false) == Level0::Water
    }

    /// What a column is made of `depth` blocks below its own surface
    /// (`depth = surface - y`): the surface block at the surface, soil for
    /// the next [`SOIL_DEPTH`], stone beneath. **The one depth rule**: level
    /// 0's blocks ([`material_of`](Self::material_of)), a coarse riser and a
    /// far wall all read it, each from the surface of the column the face
    /// stands for and never from the height of the face itself (issue #423
    /// decision 2).
    ///
    /// Ground under water has no surface block of its own: see
    /// [`layer_at`](Self::layer_at), which every reader of a column's layers
    /// asks.
    pub fn ground_layer(depth: i32) -> GroundLayer {
        if depth <= 0 {
            GroundLayer::Surface
        } else if depth <= SOIL_DEPTH {
            GroundLayer::Soil
        } else {
            GroundLayer::Stone
        }
    }

    /// **What the block at `y` of a column whose surface block is at `surface`
    /// is made of**: [`ground_layer`](Self::ground_layer) of its depth, except
    /// that **no grass grows under water** (the owner's rule, of 15 December
    /// 2026): where the column holds water -- the sea's
    /// ([`sea_water_top`](Self::sea_water_top)) or a river's, `wet` -- the
    /// surface block is soil. That it is *soil* is a placeholder of #350
    /// (decision 7), until the sea floor's own materials (#362, #365) are
    /// chosen. The one place that rule lives -- level 0's blocks
    /// ([`material_of`](Self::material_of)), a coarse riser, a far quad's top
    /// and the trees (which grow on the block the oak grows on,
    /// [`tree_may_grow`](Self::tree_may_grow)) all read it. **The test land
    /// ([`over_test_land`](Self::over_test_land)) is the old land whole, its
    /// layers included: grass on its seabed.**
    ///
    /// **A giant canyon's wall** (§12.21.2) has no soil: where its column's
    /// [`Cover`] is `Bench` the surface block lies straight on stone, and
    /// where it is `Bare` the column is stone from its surface down. **On a canyon's
    /// own floor** (§12.21.13) what lies loose is as deep as soil, and the same under
    /// water.
    pub fn layer_at(&self, surface: i32, cover: Cover, wet: bool, y: i32) -> GroundLayer {
        let wears = biome::SurfaceId::of_cover(cover);
        self.layer_on(wears, surface, cover, wet, y)
    }

    /// [`layer_at`](Self::layer_at) of a column that wears `wears`
    /// ([`surface_at`](Self::surface_at)), which in a world with biomes its cover
    /// alone does not say: the loose ground is as deep as that is, bare rock has
    /// none, and only grass is turned to soil by water.
    pub fn layer_on(
        &self,
        wears: biome::SurfaceId,
        surface: i32,
        cover: Cover,
        wet: bool,
        y: i32,
    ) -> GroundLayer {
        let own = self.own_ground(wears);
        let loose = wears.loose().is_some();
        let depth = surface - y;
        let layer = match cover {
            Cover::Bare => GroundLayer::Stone,
            // A canyon's bench: the ground's top on bare rock.
            Cover::Bench if depth > 0 || own.is_some_and(|s| s.rock) => GroundLayer::Stone,
            Cover::Bench => GroundLayer::Surface,
            _ => match own {
                Some(ground) => ground.layer(depth),
                None if loose && depth <= SOIL_DEPTH => GroundLayer::Surface,
                None => Self::ground_layer(depth),
            },
        };
        let turf = own.map_or(!loose, |ground| ground.turf);
        match layer {
            GroundLayer::Surface if wet && turf && !self.on_test_land() => GroundLayer::Soil,
            layer => layer,
        }
    }

    /// The `y` of the top block a cell `w` blocks wide and deep draws over
    /// the columns `[x0, x0 + w) x [z0, z0 + w)`, by the rule this build
    /// draws by ([`TOP_RULE`]). What follows is the default,
    /// [`TopRule::Mean`]; a `top-rule-max` build stands every cell at its
    /// highest column instead ([`TopRule::Max`], issue #423's open
    /// decision). Under the mean: **the mean of their
    /// level-0 tops -- what the sky sees of each
    /// ([`column_top`](Self::column_top)) -- rounded to the nearest block
    /// (a half to the even one) -- and, where the cell holds a summit, the
    /// highest mean of the four half-width cells it splits into.** The top
    /// *face* is one above.
    ///
    /// **A cell holds a summit** when the highest column of the nine cells
    /// around -- itself and its eight neighbours -- is one of its own (the
    /// first of them, `z` then `x`, where several are as high).
    ///
    /// At `w = 1` this is [`column_top`](Self::column_top) itself: level 0
    /// is the same function, not a special case. At `w = 2` the half-width
    /// cells are single columns, so a level-1 summit stands at its highest
    /// column.
    ///
    /// **A column's top is its surface block, or the floor of the pit a
    /// cave has opened in it** -- so a cell over a pit stands lower by the
    /// share of its columns that are pit times how deep they are, and a pit
    /// is drawn at every level with the volume level 0 gives it, wider and
    /// shallower the coarser the cell (§9.9's study). Until then this was
    /// the mean of the *surfaces*, and a pit showed only where a cave had
    /// carved every column of a cell.
    ///
    /// **Why this rule** (issue #423, second round, and the summit study
    /// after it; `height_rule_study_report` in
    /// `crates/render/tests/lod_consistency`, the tables in
    /// `docs/PHASE3_ARCHITECTURE.md` §9.3 and §9.4). A swap replaces a cell
    /// by the four finer cells under it, so what changes on screen is the
    /// coarser top minus the finer ones.
    /// - The **mean** leaves that difference with no direction: the tops
    ///   under a cell stand as much above it as below, so a slope neither
    ///   sinks nor rises as a ring edge passes over it. The highest column
    ///   (the first version of #423) stood every slope higher the coarser
    ///   the level, and the slope sank 7 to 9 pixels at every edge; main's
    ///   mean of four columns rounded *down* stood it half a block low.
    /// - The mean alone lowers what stands out: a peak lost 6 blocks by
    ///   level 3 and grew back edge by edge. So a summit is lifted.
    /// - **Not to its highest column**: that turned one high column into a
    ///   tower the cell's width, and a crest into a row of them (18 and 12
    ///   cells standing alone at least their own width proud around the
    ///   owner's mountain at levels 2 and 3, against 6 and 2 now). The mean
    ///   of the highest half-width cell is what the next finer level would
    ///   draw there by the mean, so a coarse summit is never more than twice
    ///   as wide as ground that really stands that high, and a peak erodes
    ///   a step per level instead of jumping from its column to the cell:
    ///   0, 0.8 and 2.2 blocks under level 0 at levels 1 to 3 on steep
    ///   ground, where the plain mean was 0.8, 2.0 and 6.0.
    ///
    /// **It does not nest as the max did**: about half of a slope's columns
    /// stand above the coarser cell that covered them, half below, and a
    /// summit mostly rises a little as the player comes nearer. Nothing may
    /// assume a coarser level is at or above a finer one.
    ///
    /// **No rounding to rows.** Level 3 stores rows of four blocks, and the
    /// row that holds this top is cut off at it when the node is drawn
    /// ([`generate_aniso`](Self::generate_aniso)), so every level's top face
    /// is exactly one above this, and a far quad's is too.
    ///
    /// Costs `w * w` surface heights, and for a cell whose own columns are
    /// not level a look at its neighbours that stops at the first column
    /// above its highest. [`cell_top_sampled`](Self::cell_top_sampled) is
    /// the cheaper form for a cell too wide to visit every column of.
    pub fn cell_top(&self, x0: i32, z0: i32, w: i32) -> i32 {
        // (A summit is judged against the eight cells round it.)
        self.for_cell(x0, z0, w, w).cell_top_sampled(x0, z0, w, w)
    }

    /// This generator for the columns of one cell and `around` blocks round it
    /// ([`tiled`](Self::tiled)), and one column more: a column's rule reads its
    /// four neighbours' ground where a cave opens beside water or near a river
    /// (the seal, [`level0`](Self::level0), #354), and the columns at the edge
    /// have theirs outside. A cell asked for on its own -- by a probe, a
    /// test, the late cover of one node -- has its ground fitted once, not
    /// once a column under a lock all threads share. This one itself where it
    /// has a tile of the cell, or draws the ground of a far patch.
    fn for_cell(&self, x0: i32, z0: i32, w: i32, around: i32) -> std::borrow::Cow<'_, Self> {
        let (first, last) = ([x0, z0], [x0 + w - 1, z0 + w - 1]);
        let has = |t: &std::sync::Arc<map::maps::Tile>| t.covers(first, last);
        if w <= 1 || self.lod.is_some() || self.tile.as_ref().is_some_and(has) {
            return std::borrow::Cow::Borrowed(self);
        }
        let around = around + 1;
        let area = (first.map(|v| v - around), last.map(|v| v + around));
        std::borrow::Cow::Owned(self.tiled(area.0, area.1))
    }

    /// **A cell's envelope**: the y of the highest column top over the
    /// columns `[x0, x0 + w) x [z0, z0 + w)` -- the max rule's top
    /// ([`TopRule::Max`] through [`top_over_by`](Self::top_over_by), its one
    /// body), whatever rule this build draws by. No level finer than the
    /// cell draws ground above it there, at any morph factor: a finer cell
    /// stands at a mean of columns it covers, or the mean of one of its
    /// halves, and a morph moves it toward the cell that holds it. What a
    /// coarse node drawn late rises to (issue #423;
    /// `docs/PHASE3_ARCHITECTURE.md` §9.25). Costs `w * w` column tops.
    pub fn cell_envelope(&self, x0: i32, z0: i32, w: i32) -> i32 {
        let of = self.for_cell(x0, z0, w, 1);
        Self::top_over_by(TopRule::Max, &|x, z| of.column_top(x, z), x0, z0, w, w)
    }

    /// **A cell's floor**: the y of the lowest column top over the columns
    /// `[x0, x0 + w) x [z0, z0 + w)` -- the envelope's mirror. No level
    /// finer than the cell stands ground under it there, at any morph
    /// factor, for the same reason none stands over the envelope: a finer
    /// cell stands at a mean of columns it covers, or the mean of one of
    /// its halves, and a morph moves it toward the cell that holds it. A
    /// tree stands on its cell's top at every level, so no finer level
    /// stands the tree lower either: how far down a late node's tree is
    /// swept (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25). Costs
    /// `w * w` column tops.
    pub fn cell_floor(&self, x0: i32, z0: i32, w: i32) -> i32 {
        let w = w.max(1);
        let of = self.for_cell(x0, z0, w, 1);
        (0..w)
            .flat_map(|dz| (0..w).map(move |dx| (dx, dz)))
            .map(|(dx, dz)| of.column_top(x0 + dx, z0 + dz))
            .min()
            .expect("a cell covers a column")
    }

    /// [`cell_top`](Self::cell_top) over an `n` x `n` grid of the cell's
    /// columns instead of all of them: the mean of `min(n, w)^2` column
    /// tops, or the highest mean of the four quarters of the sample grid
    /// where the first highest sample of the nine cells around, each
    /// sampled on its own grid, is one of this cell's. **The one implementation** ([`top_over`](Self::top_over)) --
    /// `cell_top` is this at `n = w`, and for any `n >= w` the two are the
    /// same number.
    ///
    /// The sample columns are fixed by the cell alone
    /// ([`sample_columns`](Self::sample_columns)): `n` to a side, `w / n`
    /// apart, **centred in the cell**, so that the mean of a slope's samples
    /// is the slope at the cell's middle. So the answer is a pure function
    /// of `(seed, x0, z0, w, n)`, the same on every machine and whichever
    /// neighbour asks.
    ///
    /// It can miss a peak narrower than the spacing, and its mean is a
    /// sample of the cell's; by how much is measured, per cell width, by
    /// `stepped_top_rule_report` in `crates/render/tests/lod_consistency`.
    /// A cell half as wide sampled with the same `n` looks at columns its
    /// parent skips.
    pub fn cell_top_sampled(&self, x0: i32, z0: i32, w: i32, n: i32) -> i32 {
        let top = Self::top_over(&|x, z| self.column_top(x, z), x0, z0, w, n);
        if n >= w {
            self.river_cell_top(x0, z0, w, top, None).0
        } else {
            top
        }
    }

    /// [`cell_top_sampled`](Self::cell_top_sampled), and **the cell's water
    /// top**: the highest [`Column::water_top`] among the same sample
    /// columns, `None` where every one of them is dry -- a coarse cell's
    /// own rule ([`CellGround::water_top`], which this is for `n >= w`).
    /// Read off the column records the top is made from, in the one pass
    /// over them ([`top_over`](Self::top_over)): the water costs no column
    /// more. What a far quad is water or ground by (issue #342).
    pub fn cell_top_and_water_sampled(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
    ) -> (i32, Option<i32>) {
        let (top, water, _) = self.cell_sampled(x0, z0, w, n);
        (top, water)
    }

    /// [`cell_top_and_water_sampled`](Self::cell_top_and_water_sampled), and what the
    /// cell draws of the wood on it ([`stand_over`](Self::stand_over)), from the one
    /// pass over its columns.
    pub fn cell_sampled(
        &self,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
    ) -> (i32, Option<i32>, Option<wood::Stand>) {
        let side = w.max(1);
        // How thickly a cell is wooded that goes by its share: summed over its samples.
        let by_share = self.wood.is_some() && w > 2 * wood::SQUARE;
        // (The land is asked once, in the middle: the widest cells are narrower than it.)
        let stocked = if by_share {
            self.stocked_over([x0, z0], w).as_a_wood()
        } else {
            wood::Stocked::default()
        };
        let wooded = std::cell::Cell::new(0);
        let water = std::cell::Cell::new(None);
        // Inland water (over the sea) in a sampled cell: how many of the cell's samples
        // hold it, of how many, and the highest. A cell wider than the voxels' own
        // draws it only where it covers half of the samples: a lake 50 blocks across
        // under a quad of 512 is not a square of water that size (the coordinator's
        // review of #577, point 3). The sea keeps the rule of any sample.
        let (inland, inland_top, inside) = (
            std::cell::Cell::new(0u32),
            std::cell::Cell::new(None),
            std::cell::Cell::new(0u32),
        );
        let top = Self::top_over(
            &|x, z| {
                let column = self.column(x, z);
                // The cells around are asked too, where this one may hold a
                // summit: their water is theirs.
                if (x0..x0 + side).contains(&x) && (z0..z0 + side).contains(&z) {
                    inside.set(inside.get() + 1);
                    if by_share && self.carries_a_wood(&column) {
                        wooded.set(wooded.get() + self.grown_in(stocked, x, z));
                    }
                    // A river's water is the cell's as a whole, below.
                    if side == 1 || column.flow == 0 || n < w {
                        match column.water_top {
                            Some(t) if n < w && t > SEA_WATER => {
                                inland.set(inland.get() + 1);
                                inland_top.set(inland_top.get().max(Some(t)));
                            }
                            t => water.set(water.get().max(t)),
                        }
                    }
                }
                column.top
            },
            x0,
            z0,
            w,
            n,
        );
        if inland.get() * 2 >= inside.get().max(1) {
            water.set(water.get().max(inland_top.get()));
        }
        let (top, water) = if n >= w {
            self.river_cell_top(x0, z0, w, top, water.get())
        } else {
            (top, water.get())
        };
        let share = || wooded.get() / inside.get().max(1) as i32;
        let stand = self.stand_over([x0, z0], w, top, share);
        // (Water that stands over the ground is what the cell is.)
        (top, water, stand.filter(|_| water.is_none_or(|y| y <= top)))
    }

    /// Whether the column is dry ground that carries a wood, with no cave open in it: what
    /// a wide cell takes for ground a tree may stand on.
    fn carries_a_wood(&self, column: &Column) -> bool {
        column.water_top.is_none() && column.top == column.surface && wood::grows_on(column.cover)
    }

    /// **The rule for a cell's top**, over any height field: `height(x, z)`
    /// a column's top. [`cell_top`](Self::cell_top) and
    /// [`cell_top_sampled`](Self::cell_top_sampled) are this over the
    /// world's own field, and a node's cells are this over the heights the
    /// node has already asked for ([`NodeGround`]) -- one body, whoever
    /// calls (`ARCHITECTURE.md` Rule 5). It is [`top_over_by`](Self::top_over_by)
    /// under the rule this build draws by, [`TOP_RULE`].
    pub(crate) fn top_over(
        height: &impl Fn(i32, i32) -> i32,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
    ) -> i32 {
        Self::top_over_by(TOP_RULE, height, x0, z0, w, n)
    }

    /// [`top_over`](Self::top_over) under `rule`, whatever this build draws
    /// by: the one body of both rules, so that a test can hold either.
    pub(crate) fn top_over_by(
        rule: TopRule,
        height: &impl Fn(i32, i32) -> i32,
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
    ) -> i32 {
        let (count, step, lead) = Self::sampling(w, n);
        // Sample `(a, b)` of the cell `(ci, cj)` cells from this one.
        let sample = |ci: i32, cj: i32, a: i32, b: i32| {
            height(
                x0 + ci * w.max(1) + lead + a * step,
                z0 + cj * w.max(1) + lead + b * step,
            )
        };
        let (mut sum, mut high, mut first) = (0i64, i32::MIN, (0, 0));
        // The four half-width cells the cell splits into -- the cells the
        // next finer level draws here: each one's sum and count of samples.
        let half = count / 2;
        let (mut quarter, mut quarter_count) = ([0i64; 4], [0i64; 4]);
        for b in 0..count {
            for a in 0..count {
                let h = sample(0, 0, a, b);
                sum += h as i64;
                let q = (a >= half) as usize + 2 * (b >= half) as usize;
                quarter[q] += h as i64;
                quarter_count[q] += 1;
                if h > high {
                    (high, first) = (h, (a, b));
                }
            }
        }
        if rule == TopRule::Max {
            // #423 decision 1 as written: the highest column, no summit to
            // look for -- every cell stands at its own.
            return high;
        }
        let mean = div_round_half_even(sum, (count * count) as i64) as i32;
        if mean == high {
            // Level ground, or near enough that the summit changes nothing.
            return high;
        }
        // A summit: no sample of the eight cells around is higher, and none
        // that comes before this cell's first highest (`z`, then `x`) is as
        // high. The cells the highest sample leans towards are asked first:
        // on a slope the first sample uphill ends the search.
        let lean = (2 * first.0 - (count - 1), 2 * first.1 - (count - 1));
        let mut around = [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ];
        around.sort_by_key(|&(ci, cj)| -(ci * lean.0 + cj * lean.1));
        for (ci, cj) in around {
            for b in 0..count {
                for a in 0..count {
                    let h = sample(ci, cj, a, b);
                    let before = cj < 0 || (cj == 0 && (b < first.1 || (b == first.1 && ci < 0)));
                    if h > high || (h == high && before) {
                        return mean;
                    }
                }
            }
        }
        // A summit stands at the mean of its highest half-width cell: never
        // under its own mean (a mean of means), never over its highest
        // column. At two samples a side the halves are single columns, so
        // level 1 keeps the highest column itself. Every half has samples:
        // a cell whose mean is not its highest has at least two a side.
        (0..4)
            .map(|q| div_round_half_even(quarter[q], quarter_count[q]) as i32)
            .max()
            .expect("four halves")
    }

    /// How an `n` x `n` sampling of a cell `w` blocks wide is laid out: the
    /// samples to a side (`n`, but no more than `w`), the blocks between
    /// them (`w / n` rounded down, at least one) and the blocks from the
    /// cell's corner to the first (half of what one sample stands for, so
    /// the grid is centred in the cell).
    fn sampling(w: i32, n: i32) -> (i32, i32, i32) {
        let w = w.max(1);
        let count = n.clamp(1, w);
        let step = w / count;
        (count, step, (step - 1) / 2)
    }

    /// The columns an `n` x `n` sampling of a cell `w` blocks wide from
    /// `(x0, z0)` visits ([`sampling`](Self::sampling)): every column when
    /// `n >= w`. Shared by [`cell_top_sampled`](Self::cell_top_sampled) and
    /// [`ground_faces`](Self::ground_faces), so the top and the faces of one
    /// cell are judged on the same columns.
    pub(crate) fn sample_columns(
        x0: i32,
        z0: i32,
        w: i32,
        n: i32,
    ) -> impl Iterator<Item = (i32, i32)> {
        let (count, step, lead) = Self::sampling(w, n);
        (0..count).flat_map(move |b| {
            (0..count).map(move |a| (x0 + lead + a * step, z0 + lead + b * step))
        })
    }

    /// What level 0 shows over the columns `[x0, x0 + w) x [z0, z0 + w)`:
    /// see [`GroundFaces`]. An `n` x `n` grid of them is counted -- the
    /// columns [`cell_top_sampled`](Self::cell_top_sampled) visits, all of
    /// them when `n >= w` -- each with the eight columns around it: about
    /// `9 * n^2` surface heights sampled, `(w + 2)^2` exact.
    ///
    /// A riser is counted for the column it belongs to -- the higher one --
    /// whichever side of the square's edge its lower neighbour is on.
    ///
    /// Pure, like everything here: the far terrain's wall colours and any
    /// other aggregate of the ground are this, never a second rule that
    /// happens to agree (`ARCHITECTURE.md` Rule 5).
    pub fn ground_faces(&self, x0: i32, z0: i32, w: i32, n: i32) -> GroundFaces {
        // Heights are asked for more than once per column (a column is its
        // neighbours' neighbour); when every column is counted they are all
        // in the square and one ring around it, so they are worked out once.
        let exact = n >= w;
        let side = (w + 2) as usize;
        let grid: Vec<Column> = if exact {
            (0..side * side)
                .map(|k| self.column(x0 - 1 + (k % side) as i32, z0 - 1 + (k / side) as i32))
                .collect()
        } else {
            Vec::new()
        };
        let column = |x: i32, z: i32| -> Column {
            if exact {
                grid[(z - z0 + 1) as usize * side + (x - x0 + 1) as usize]
            } else {
                self.column(x, z)
            }
        };

        let mut out = GroundFaces::default();
        let (mut top_open, mut side_open) = (0f64, [0f64; 4]);
        // A wide quad's, once it is asked for.
        let sky = std::cell::OnceCell::new();
        for (x, z) in Self::sample_columns(x0, z0, w, n) {
            {
                // The nine tops this column's faces can be occluded by.
                let own = column(x, z);
                let (mut near, mut surfaces) = ([[0i32; 3]; 3], [[0i32; 3]; 3]);
                for (dz, row) in near.iter_mut().enumerate() {
                    for (dx, h) in row.iter_mut().enumerate() {
                        let c = if (dx, dz) == (1, 1) {
                            own
                        } else {
                            column(x + dx as i32 - 1, z + dz as i32 - 1)
                        };
                        *h = c.top;
                        surfaces[dz][dx] = c.surface;
                    }
                }
                let h = own.top;
                // What the column wears, asked only where it shows a side.
                let beside = |of: &[[i32; 3]; 3]| {
                    GROUND_DIRECTIONS.map(|[dx, dz]| of[(1 + dz) as usize][(1 + dx) as usize])
                };
                let wears = if beside(&near).into_iter().any(|below| below < h) {
                    let at = biome::Place::from(&own);
                    let sky = sky.get_or_init(|| self.sky_of_quad([x0, z0], w));
                    match sky {
                        Some(sky) => sky.wears(at),
                        None => self.wears([x, z], at, || beside(&surfaces)),
                    }
                } else {
                    biome::SurfaceId::PLAIN
                };
                // The ground as blocks: solid at and under a column's top.
                let solid = |bx: i32, by: i32, bz: i32| -> bool {
                    by <= near[(bz - z + 1) as usize][(bx - x + 1) as usize]
                };
                out.columns += 1;
                // The top face: the mesher's own sweep axes for `d = 1`.
                let ao = cubara_voxel::face_ao_of(&solid, 1, 2, 0, h + 1, z, x);
                top_open += ao.iter().map(|&a| a as f64).sum::<f64>() / 12.0;
                for (d, [dx, dz]) in GROUND_DIRECTIONS.into_iter().enumerate() {
                    let below = near[(1 + dz) as usize][(1 + dx) as usize];
                    for y in below + 1..=h {
                        out.sides[d][self.layer_on(
                            wears,
                            own.surface,
                            own.cover,
                            own.water_top.is_some(),
                            y,
                        ) as usize] += 1.0;
                        let ao = if dx != 0 {
                            cubara_voxel::face_ao_of(&solid, 0, 1, 2, x + dx, y, z)
                        } else {
                            cubara_voxel::face_ao_of(&solid, 2, 0, 1, z + dz, x, y)
                        };
                        side_open[d] += ao.iter().map(|&a| a as f64).sum::<f64>() / 12.0;
                    }
                }
            }
        }
        out.top_open = if out.columns > 0 {
            (top_open / out.columns as f64) as f32
        } else {
            1.0
        };
        for (d, open) in side_open.into_iter().enumerate() {
            let area: f32 = out.sides[d].iter().sum();
            out.side_open[d] = if area > 0.0 {
                (open / area as f64) as f32
            } else {
                1.0
            };
        }
        out
    }

    /// Whether a block is solid -- what a single-block
    /// solidity query (a raycast step, [`World::is_solid_at`]) needs,
    /// without pulling in [`TerrainBlocks`] just to ask a yes/no question.
    ///
    /// [`World::is_solid_at`]: crate::World::is_solid_at
    pub fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.solid_on(x, y, z, self.surface_height(x, z))
    }

    /// The material a solid position should render as, given an
    /// already-known `surface_height(x, z)`:
    /// `blocks.grass` at the surface, `blocks.soil` for the next
    /// [`SOIL_DEPTH`] blocks, `blocks.stone` deeper than that -- including
    /// cave walls, which sit far enough below the surface height that this
    /// never mistakes one for topsoil (`SOIL_DEPTH` is shallow, caves are
    /// not near the surface except at the rare mouth where a tunnel
    /// breaches it, and a breach is exactly where grass at a cave wall
    /// would be correct anyway).
    ///
    /// Which stone, or which ore in it, `rocks` says.
    #[allow(clippy::too_many_arguments)]
    fn material_of(
        &self,
        [x, y, z]: [i32; 3],
        surface: i32,
        cover: Cover,
        wet: bool,
        wears: biome::SurfaceId,
        rocks: &Rocks,
    ) -> BlockId {
        match self.layer_on(wears, surface, cover, wet, y) {
            GroundLayer::Stone => rocks.stone([x, y, z], y),
            layer => self.loose(wears, layer, &rocks.blocks),
        }
    }

    /// [`material_of`](Self::material_of) for a block asked for itself.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn material_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        surface: i32,
        cover: Cover,
        wet: bool,
        blocks: TerrainBlocks,
    ) -> BlockId {
        let rocks = Rocks::alone(self, blocks);
        let wears = self.surface_at(x, z);
        self.material_of([x, y, z], surface, cover, wet, wears, &rocks)
    }

    /// Deep material in a world whose rock does not lie in layers: the stone of the height
    /// `rock_y` ([`stone_at`](Self::stone_at)), the block's own for every block of level 0,
    /// or an ore where one replaces **plain** stone. A canyon's coloured rock holds none
    /// for the time being (§12.21.9): an ore's picture is grey stone, and would stand as a
    /// loose grey block in the band. The layers give each rock an ore of its own (#570).
    #[inline]
    fn stone_or_ore(&self, [x, y, z]: [i32; 3], rock_y: i32, blocks: TerrainBlocks) -> BlockId {
        match self.stone_at(x, rock_y, z, blocks) {
            stone if stone == blocks.stone => self.ore_or(x, y, z, stone, blocks.ores),
            rock => rock,
        }
    }

    /// **The stone of the block `(x, y, z)`** (§12.21.9): where a giant
    /// canyon lifts the land, the rock of its band's colour -- stone in
    /// another colour, the band read at the block's middle height under the
    /// column's tilt, so a colour band is a cliff or a slope of the wall --
    /// and plain stone everywhere else, and in a world without canyons. The
    /// one place that says which block the rock is: every level of detail
    /// reads it through [`material_of`](Self::material_of).
    #[inline]
    fn stone_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> BlockId {
        match self.rock_colour(x, y, z) {
            Some(colour) => blocks.rock[colour],
            None => blocks.stone,
        }
    }

    /// The colour of the rock at the block `(x, y, z)`, an index into
    /// `cubara_voxel::rock::ROCKS`; `None` where no canyon lifts the land.
    #[inline]
    pub fn rock_colour(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let rock = self.rock.as_ref()?;
        let tilt = self.rock_tilt(x, z)?;
        Some(rock.stack().colour_at(rock_height(y) - tilt))
    }

    /// The tilt of a canyon's rock at a column, 1/256 block; `None` where no
    /// canyon lifts the land. From the job's patch where it covers the
    /// column, else for the column alone, as the ground is
    /// ([`with_canyons`](Self::with_canyons)).
    #[inline]
    pub fn rock_tilt(&self, x: i32, z: i32) -> Option<i64> {
        self.rock.as_ref()?;
        match &self.canyon {
            Some(p) if p.covers(x, z) => p.rock_tilt(x, z),
            _ => self.maps.canyon_rock_tilt(x, z),
        }
    }

    /// The canyons' rock, whose layers colour their walls; `None` in a world
    /// without canyons.
    pub(crate) fn rock(&self) -> Option<&std::sync::Arc<canyon::walls::Climb>> {
        self.rock.as_ref()
    }

    /// The block at a world position in a column of that ground, or `None` for
    /// air: one block of level 0.
    /// (A coarse cell is [`coarse_block`](Self::coarse_block).)
    fn block_on(&self, [x, y, z]: [i32; 3], own: Ground, rocks: &Rocks) -> Option<BlockId> {
        let wears = if own.surface - y <= self.deepest_loose() {
            self.wears_over(x, z, own)
        } else {
            biome::SurfaceId::PLAIN
        };
        self.block_of(
            self.level0(x, y, z, own, &self.beside(x, z)),
            [x, y, z],
            own,
            wears,
            rocks,
        )
    }

    /// The block a cell the rule has judged ([`level0`](Self::level0)) is
    /// made of, or `None` for air.
    fn block_of(
        &self,
        cell: Level0,
        [x, y, z]: [i32; 3],
        own: Ground,
        wears: biome::SurfaceId,
        rocks: &Rocks,
    ) -> Option<BlockId> {
        match cell {
            Level0::Ground | Level0::Sealed => {
                let wet = own.water.is_some();
                Some(self.material_of([x, y, z], own.surface, own.cover, wet, wears, rocks))
            }
            Level0::Water => Some(rocks.blocks.water),
            Level0::Air => None,
        }
    }

    /// The block at a world position, or `None` for air. Exposed for
    /// callers that only need one block (a `World` cell with no edit
    /// overriding it) rather than a whole chunk; [`generate`](Self::generate)
    /// does not call this; see its doc comment for why.
    /// The terrain at a position, **without** consulting structures.
    ///
    /// What a caller uses when it has already resolved the trees for a whole
    /// chunk once (`World::build_chunk`) -- so the nine-hash structure lookup
    /// happens per chunk rather than per voxel. Getting that wrong is not a
    /// correctness bug, it is a 5x frame-time regression, which is how it was
    /// found.
    /// Whether the generated block at `(x, y, z)` is solid, given its
    /// column's `surface_height` -- [`is_solid`](Self::is_solid) for a
    /// caller that has the height already. Or its top: the morph's purity
    /// check gives a column's top, which under a pit is the pit's floor, and at
    /// or under the top the two give the same answer. The ground itself is
    /// [`ground_at`](Self::ground_at)'s either way; what is checked is that a
    /// caller's height is never over it -- the ground before the rivers cut it,
    /// say (`solid_on_takes_a_pits_top_for_its_surface`).
    pub fn solid_on(&self, x: i32, y: i32, z: i32, surface: i32) -> bool {
        let own = self.ground_at(x, z);
        debug_assert!(
            surface <= own.surface,
            "({x}, {z}): a surface of {surface} over the column's own {}",
            own.surface
        );
        matches!(
            self.level0(x, y, z, own, &self.beside(x, z)),
            Level0::Ground | Level0::Sealed
        )
    }

    /// The lowest and highest value [`surface_height`](Self::surface_height)
    /// can return anywhere: the deepest the sea floor goes
    /// ([`map::maps::SEA_FLOOR_MIN`]) to [`SURFACE_MAX`] above the sea. What
    /// the far terrain's roots are drawn from; **a place is judged by the
    /// maps' own bound for its area** ([`map::maps::Maps::surface_bound`]),
    /// never by this (#350 decision 7).
    pub fn surface_range() -> (i32, i32) {
        (
            SEA_LEVEL + map::maps::SEA_FLOOR_MIN as i32,
            SEA_LEVEL + SURFACE_MAX,
        )
    }

    /// The lowest and highest value [`column_top`](Self::column_top) can
    /// return: [`surface_range`](Self::surface_range), its floor lowered by
    /// the deepest pit floor [`pit_floor`](Self::pit_floor) finds. Every
    /// level's top -- a mean of these, or a summit among them -- is one of
    /// them plus one, so no ground any level draws stands outside it
    /// (`crate::far::ground_range`).
    pub fn column_top_range() -> (i32, i32) {
        let (lo, hi) = Self::surface_range();
        (lo - PIT_FLOOR_SEARCH, hi)
    }

    /// No block the generator places is ever higher than this: the tallest
    /// surface the height field can produce, plus the tallest tree on it.
    ///
    /// What lets a render distance with no height limit skip the sky: a node
    /// wholly above this, with no edits in it, is air without generating a
    /// single cell. Derived from the constants and the tree data rather than
    /// written down, so tuning either moves it; `nothing_generates_above_the_highest_y`
    /// holds it to the truth.
    pub fn highest_generated_y(blocks: TerrainBlocks) -> i32 {
        Self::highest_generated_over(Self::surface_range().1, blocks)
    }

    /// [`highest_generated_y`](Self::highest_generated_y) over an area whose
    /// surface is no higher than `surface`: the tallest block the generator
    /// puts there. What lets a node wholly above its area's own bound skip the
    /// sky ([`map::maps::Maps::surface_bound`]).
    pub fn highest_generated_over(surface: i32, blocks: TerrainBlocks) -> i32 {
        let surface = surface + 1;
        let highest = match blocks.oak {
            // A trunk starts one above the surface; the canopy reaches one
            // above the trunk's top. One more for good measure.
            Some(oak) => surface + 1 + oak.height.1 + oak.canopy_radius + 2,
            None => surface,
        };
        // Water is generated too (issue #340 decision 8).
        // (River water stands under the surface of its area, a bank is never
        // lower: only the sea needs the constant.)
        highest.max(SEA_WATER)
    }

    /// The lowest block of the land a coarse node shows over an area whose
    /// surface is no lower than `surface`: as deep as its caves are carved
    /// ([`DISTANT_CAVE_DEPTH`]). Under it there is rock, but for the caves of
    /// level 0 and the deepest pits.
    pub fn lowest_shown_under(surface: i32) -> i32 {
        surface - DISTANT_CAVE_DEPTH
    }

    pub fn terrain_block_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        blocks: TerrainBlocks,
    ) -> Option<BlockId> {
        let rocks = Rocks::alone(self, blocks);
        self.block_on([x, y, z], self.ground_at(x, z), &rocks)
    }

    pub fn block_at(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> Option<BlockId> {
        self.block_of_rocks([x, y, z], &Rocks::alone(self, blocks))
    }

    /// [`block_at`](Self::block_at), but the rock of a world's layers is not worked
    /// out and is plain stone.
    pub(crate) fn unnamed_block_at(
        &self,
        block: [i32; 3],
        blocks: TerrainBlocks,
    ) -> Option<BlockId> {
        self.block_of_rocks(block, &Rocks::unnamed(self, blocks))
    }

    fn block_of_rocks(&self, [x, y, z]: [i32; 3], rocks: &Rocks) -> Option<BlockId> {
        let blocks = rocks.blocks;
        // The ground is asked once, and a job has the heights of its columns.
        let known = self.columns.is_some().then(|| self.column(x, z));
        let ground = std::cell::OnceCell::new();
        let own = || *ground.get_or_init(|| self.ground_at(x, z));
        let surface = || known.map_or_else(|| own().surface, |column| column.surface);
        if let Some(oak) = blocks.oak {
            let trees = self.trees_over(x, z, blocks);
            // Trees sit *on* the terrain, so they win where they overlap air
            // and lose to nothing -- a trunk is never inside solid ground,
            // because it starts one block above the surface.
            if let Some(block) = self.tree_block_at(&trees, [x, y, z], surface, oak) {
                return Some(block);
            }
        }
        let over = |column: Column| y > column.surface.max(column.water_top.unwrap_or(i32::MIN));
        if known.is_some_and(over) {
            return None;
        }
        self.block_on([x, y, z], own(), rocks)
    }

    /// Whether `(x, y, z)` is solid **including trees**, given the ids that
    /// say what a tree is made of.
    ///
    /// Separate from [`is_solid`](Self::is_solid) because that one answers a
    /// yes/no question without needing a [`TerrainBlocks`], and most callers
    /// (the density field itself) genuinely do not want trees. Walking and
    /// raycasting do: you must not walk through a trunk you can see.
    pub fn is_solid_with_trees(&self, x: i32, y: i32, z: i32, blocks: TerrainBlocks) -> bool {
        if let Some(oak) = blocks.oak {
            let trees = self.trees_over(x, z, blocks);
            let surface = || self.surface_height(x, z);
            let block = || self.tree_block_at(&trees, [x, y, z], surface, oak);
            if !trees.is_empty() && block().is_some() {
                return true;
            }
        }
        self.is_solid(x, y, z)
    }

    /// Fill a `16³` lattice of samples, `step` world-blocks apart starting
    /// at `origin` -- `step = 1` for a full-resolution chunk, `step = 8` for
    /// a level-3 LOD node sampling the same fixed lattice across a 128³
    /// volume (§6.2's "every node is sampled on a fixed 16³ lattice").
    /// Nothing this returns depends on any other chunk having been
    /// generated first, in any order (§8.1) -- pinned by the isolation
    /// test, `tests::generation_is_isolated_from_neighbours` below.
    ///
    /// Returns a [`Chunk`], not the `ChunkStorage` §8.1's signature sketch
    /// names: `ChunkStorage::from_ids` is a deliberately crate-private fast
    /// path inside `cubara-voxel` (see its own doc comment), and
    /// `Chunk::from_fn` is the existing public entry point that already
    /// does exactly this -- no new hole needed in `cubara-voxel`'s
    /// encapsulation for it.
    ///
    /// Not yet called from the live streamed scene at a non-unit `step` --
    /// `World::chunk_at` always requests `step = 1` today, and
    /// `Chunk::build_mesh_lod` still downsamples an already-generated
    /// full-resolution chunk for distant LOD. Wiring far nodes to call this
    /// directly at their target `step` (skipping the full-resolution
    /// generation `step` exists to avoid) is block 1.10's region node tree,
    /// not this one -- this block's job is to make `step` correct and
    /// tested, ready for that to call.
    ///
    /// Precomputes `surface_height` once per `(x, z)` column (256 calls, not
    /// one per voxel) before sampling the lattice: the naive per-voxel
    /// version called it up to twice per voxel (once for density, once for
    /// material) -- 8,192 calls per chunk of the *same* 16 values, each one
    /// several octaves of hashing. That redundancy was the actual cause of
    /// a real regression the radius-64 smoke test caught (a debug-build
    /// generation pass that used to finish in ~1.3s no longer finished in
    /// the test's 120s budget) -- see `BENCHMARKS.md`.
    /// **No trees here, deliberately.** `PHASE1_ARCHITECTURE.md` §8.4:
    /// structures run at level 0 only, because "a tree sampled every 8 blocks
    /// is one stray voxel". This is the LOD path (`step > 1`), so growing trees
    /// in it would put single floating leaf blocks on the horizon. The two
    /// per-voxel routes -- `block_at` and `is_solid_with_trees` -- are the ones
    /// that do. They differ by design, and this comment is the design.
    pub fn generate(&self, origin: [i32; 3], step: i32, blocks: TerrainBlocks) -> Chunk {
        if step > 1 {
            // A coarse lattice of cubes: the one coarse rule, at `v = step`,
            // drawn whole (no cut at the tops). Only tests build one.
            let ground = self.node_ground(origin[0], origin[2], step);
            let highest = origin.map(|v| v + Chunk::SIZE as i32 * step - 1);
            let rocks = Rocks::cells(self, blocks, origin, highest);
            const N: usize = Chunk::SIZE;
            let cells = self.coarse_cells(origin, [N; 3], [step; 2], &ground, &rocks);
            return Chunk::from_fn(|lx, ly, lz| cells[lx + N * (ly + N * lz)]);
        }
        self.chunk_among(origin, blocks, |_, _| None)
    }

    /// The chunk whose lowest block is `origin`, with its trees: what
    /// [`block_at`](Self::block_at) gives block by block.
    pub(crate) fn chunk_with_trees(&self, origin: [i32; 3], blocks: TerrainBlocks) -> Chunk {
        let Some(oak) = blocks.oak else {
            return self.generate(origin, 1, blocks);
        };
        // Which trees can reach a block is up to its chunk column alone: asked once.
        let trees = self.trees_of_chunk(columns::chunk_of([origin[0], origin[2]]), blocks);
        if trees.is_empty() {
            return self.generate(origin, 1, blocks);
        }
        self.chunk_among(origin, blocks, |block, own| {
            self.tree_block_at(&trees, block, || own.surface, oak)
        })
    }

    /// The land's blocks of a chunk where `other` has none, which is told each block and
    /// the ground of its column.
    fn chunk_among(
        &self,
        origin: [i32; 3],
        blocks: TerrainBlocks,
        other: impl Fn([i32; 3], &Ground) -> Option<BlockId>,
    ) -> Chunk {
        let cells = ChunkCells::over(self, origin);
        let rocks = Rocks::chunk(&cells.gen, blocks, origin);
        let wears = cells.wears();
        Chunk::from_fn(|lx, ly, lz| {
            let l = [lx, ly, lz];
            let block = cells.block(l);
            if let Some(other) = other(block, &cells.columns[lz + 1][lx + 1]) {
                return other;
            }
            let (cell, own) = cells.at(l);
            let wears = wears[lz * Chunk::SIZE + lx];
            (cells.gen)
                .block_of(cell, block, own, wears, &rocks)
                .unwrap_or(BlockId::AIR)
        })
    }

    /// **What each column of the chunk at `origin` wears**, row by row, as the chunk
    /// asks it: [`surface_at`](Self::surface_at) of every column whose loose ground
    /// reaches the chunk.
    pub fn chunk_wears(&self, origin: [i32; 3]) -> [biome::SurfaceId; Chunk::SIZE * Chunk::SIZE] {
        ChunkCells::over(self, origin).wears()
    }

    /// [`generate`](Self::generate), for a coarse (level > 0) node's
    /// anisotropic lattice (R1b, issue #327 decisions 1/2): cells stay 16
    /// wide/deep at `step_h` (`2^level`) blocks each, but the 16 tall rows
    /// become `16 * step_h / v` rows of `v` blocks each.
    ///
    /// Every cell is [`coarse_block`](Self::coarse_block) over the level-0
    /// columns it covers ([`node_ground`](Self::node_ground)): its top is
    /// [`cell_top`](Self::cell_top), what it is made of is what level 0's
    /// faces show at its rows, and it is cave where all of its ground is
    /// (issue #423). Caves are asked only near the surface, so a node stays
    /// cheap deep below it regardless of how small `v` is.
    ///
    /// **Rows taller than a block are cut off at the top** (`v > 1`, level
    /// 3): the node carries each column's exact top
    /// ([`AnisoChunk::with_tops`]) and is drawn up to it and no further, so
    /// its top face is where the ground is, to the block, as at every other
    /// level.
    ///
    /// No trees, for the same reason [`generate`](Self::generate) has none.
    pub fn generate_aniso(
        &self,
        origin: [i32; 3],
        step_h: i32,
        v: i32,
        blocks: TerrainBlocks,
    ) -> AnisoChunk {
        let ground = self.node_ground(origin[0], origin[2], step_h);
        self.generate_aniso_over(origin, step_h, v, blocks, &ground)
    }

    /// [`generate_aniso`](Self::generate_aniso) over the ground `ground`
    /// instead of the world's own: the one body of the two, so that a test
    /// can hand in a height field made by hand -- a flat one, say
    /// ([`NodeGround::over`]) -- and get the node the game would make of it.
    pub(crate) fn generate_aniso_over(
        &self,
        origin: [i32; 3],
        step_h: i32,
        v: i32,
        blocks: TerrainBlocks,
        ground: &NodeGround,
    ) -> AnisoChunk {
        let nx = Chunk::SIZE;
        let nz = Chunk::SIZE;
        let ny = ((Chunk::SIZE as i32 * step_h) / v).max(1) as usize;
        assert_eq!(
            ground.per_cell,
            (step_h * step_h) as usize,
            "the ground of a node of this cell width"
        );
        let highest = origin.map(|v| v + Chunk::SIZE as i32 * step_h - 1);
        let rocks = Rocks::cells(self, blocks, origin, highest);
        let cells = self.coarse_cells(origin, [nx, ny, nz], [step_h, v], ground, &rocks);
        let chunk = AnisoChunk::from_fn([nx, ny, nz], [step_h, v, step_h], |lx, ly, lz| {
            cells[lx + nx * (ly + ny * lz)]
        });
        // Every cell's envelope, as the face row over its highest column in
        // the node's own block rows: what its top faces rise to when the
        // node is drawn late (issue #423, `cubara_voxel::LateCover::of`).
        // Beside it the cell's own top -- only a face standing there rises
        // -- and its lowest column, which its tree is swept down to.
        let row = |y: i32| (y + 1 - origin[1]).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let chunk = chunk.with_envelope(
            (0..ground.envelopes.len())
                .map(|i| cubara_voxel::ColumnRows {
                    top: row(ground.drawn_top(i)),
                    high: row(ground.envelopes[i]),
                    low: row(ground.floors[i]),
                })
                .collect(),
        );
        if v == 1 {
            // Rows one block tall end at the top already.
            return chunk;
        }
        // Rows of `v` blocks: the one that holds a cell's top is cut off
        // there, so the top face is where the ground is, to the block.
        let drawn: Vec<i32> = (0..ground.tops.len())
            .map(|i| ground.drawn_top(i))
            .collect();
        let tops = drawn
            .iter()
            .map(|top| (top - origin[1]).clamp(i16::MIN as i32, i16::MAX as i32) as i16)
            .collect();
        // And the water over them, to the block, for the reason the tops
        // are: what stands above a column's top is not read from the rows
        // (`AnisoChunk::with_water`).
        let local = |y: i32| (y - origin[1]).clamp(i16::MIN as i32 + 1, i16::MAX as i32) as i16;
        let waters = ground
            .waters
            .iter()
            .zip(&drawn)
            .map(|(water, &top)| match *water {
                Some(w) if w > top => local(w),
                _ => NO_WATER,
            })
            .collect();
        let stands = (0..ground.tops.len())
            .map(|i| match ground.stand(i) {
                Some(stand) => {
                    let land = ground.tops[i] - origin[1];
                    // The block the whole stored row would hold: by its highest row.
                    let end = origin[1] + land.div_euclid(v) * v + v - 1;
                    (
                        local(ground.tops[i]),
                        rocks.blocks.of_a_stand(stand, self.wood(), end),
                    )
                }
                None => (NO_STAND, BlockId::AIR),
            })
            .collect();
        chunk
            .with_tops(tops)
            .with_water(blocks.water, waters)
            .with_stands(stands)
    }
}

#[cfg(test)]
impl WorldGen {
    /// The chunk column of the coast nearest the origin ([`places::coasts`]).
    pub(crate) fn shore_chunk(&self) -> (i32, i32) {
        let (x, z) = places::coasts(self)
            .next()
            .expect("no shore within 82 km of the origin");
        (x.div_euclid(16), z.div_euclid(16))
    }
}

#[cfg(test)]
mod climate_tests;
#[cfg(test)]
mod ground_tests;
#[cfg(test)]
mod soak_tests;
#[cfg(test)]
mod wood_tests;

#[cfg(test)]
mod basin_water_tests;
#[cfg(test)]
mod lake_block_tests;
#[cfg(test)]
mod lake_edges_tests;
#[cfg(test)]
mod lake_lift_tests;
#[cfg(test)]
mod water_property_tests;

#[cfg(test)]
pub(crate) mod tests {
    /// **A cell asked for on its own fits its ground once**, a summit and the
    /// cells it is judged against too, and has the top, the envelope and the
    /// floor its columns give one by one. Its ground comes from the fits every
    /// job shares: a view is opened only for a patch of them nobody has made.
    #[test]
    fn a_cell_asked_for_alone_looks_at_the_maps_once() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let maps = gen.maps();
        let (mut pits, mut summits) = (0, 0);
        // The open walls of the sinkholes near the origin, each in a cell of every width
        // (a wall stands in ledges, so a cave opens few of its columns), and places all
        // over the land.
        let open = places::pits(&gen, 30);
        for k in 0..600 {
            let w = [2, 4, 8][k as usize % 3];
            let (x0, z0) = match open.get(k as usize / 3) {
                Some((x, z)) => (x.div_euclid(w) * w, z.div_euclid(w) * w),
                None => ((k * 37 % 900 - 450) * 8, (k * 101 % 900 - 450) * 8),
            };
            let of = |x: i32, z: i32| gen.column_top(x, z);
            let columns = (0..w * w).map(|i| (x0 + i % w, z0 + i / w));
            let tops: Vec<i32> = columns.clone().map(|(x, z)| of(x, z)).collect();
            let pit = |&(x, z): &(i32, i32)| of(x, z) < gen.surface_height(x, z);
            pits += columns.filter(pit).count();
            let top = WorldGen::top_over(&of, x0, z0, w, w);
            let mean = tops.iter().map(|&t| t as i64).sum::<i64>();
            // (Under the mean rule `top` is the mean itself: a summit is a cell whose
            // highest column stands above it, whichever rule the build draws by.)
            let high = tops.iter().copied().max().unwrap();
            summits += i32::from(top.max(high) as i64 > div_round_half_even(mean, (w * w) as i64));

            let fits = || maps.fits().made();
            // The regions the cell's river lines are read from (#354), made before
            // the count as the tops above made the land's: the cell's tile asks the
            // lines over its own area, `river_ground::PAD` round it, which can reach
            // a region of map level 1 or 2 the columns' squares did not, and making
            // one opens a view (the water's climate reads map level 0). A region is
            // made once a world, not once a cell.
            // And so are the sinkholes that can reach the tile decided once a world.
            gen.has_a_river_in_reach([x0 - w - 1, z0 - w - 1], [x0 + 2 * w, z0 + 2 * w]);
            gen.sinkholes([x0 - 64, z0 - 64], [x0 + w + 64, z0 + w + 64]);
            let before = (maps.views_opened(), maps.single_reads(), fits());
            let cell_top = gen.cell_top(x0, z0, w);
            // The patches of fits its top made: the envelope and the floor stand
            // on the same ground, inside the cells round it.
            let made = fits() - before.2;
            let ours = [
                cell_top,
                gen.cell_envelope(x0, z0, w),
                gen.cell_floor(x0, z0, w),
            ];
            let after = (maps.views_opened(), maps.single_reads(), fits());
            let [high, low] = [tops.iter().max(), tops.iter().min()].map(|v| *v.unwrap());
            // A river's cell stands a block under the river's water, whatever its
            // columns' tops (`river_cell_top`): on the land of world version 9
            // a river passes these cells, before it none did.
            let top = gen.river_cell_top(x0, z0, w, top, None).0;
            assert_eq!(ours, [top, high, low], "{w} wide at {x0}, {z0}");
            // A view for each patch of the shared fits the cell's ground needed and
            // no job had made yet ([`map::fits`]), none after its top, and no
            // single column.
            let want = (before.0 + made, before.1, before.2 + made);
            assert_eq!(after, want, "{w} wide at {x0}, {z0}");
        }
        println!(
            "{} open walls, {pits} columns with a pit, {summits} summits",
            open.len()
        );
        assert!(pits > 20, "only {pits} columns with a pit");
        assert!(summits > 20, "only {summits} summits");
    }

    /// **A far patch's generator answers a cell from the ground its quads are
    /// drawn from** ([`lod`](WorldGen::lod)), not from a tile of the maps:
    /// [`for_cell`](WorldGen::for_cell) leaves it as it is. Nothing asks one
    /// for a cell today; this keeps the answer right if something does.
    #[test]
    fn a_far_patch_answers_a_cell_from_its_own_ground() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        // Ground with relief: at sea the far ground and the maps' are one.
        let (cx, cz) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
        let (min, max) = ([cx - 512, cz - 512], [cx + 511, cz + 511]);
        let mut apart = 0;
        // Quads of 512 and wider read the coarser map levels, with their rise
        // (`map::maps::lod_level`): narrower ones read the maps' own ground.
        for q in [512, 1024, 2048] {
            let patch = gen.lod(q, min, max);
            for k in 0..60 {
                let w = [2, 4, 8][k as usize % 3];
                let (x0, z0) = (cx + (k * 37 % 90 - 45) * 8, cz + (k * 101 % 90 - 45) * 8);
                let of = |x: i32, z: i32| patch.column_top(x, z);
                let tops: Vec<i32> = (0..w * w).map(|i| of(x0 + i % w, z0 + i / w)).collect();
                let [high, low] = [tops.iter().max(), tops.iter().min()].map(|v| *v.unwrap());
                let ours = [
                    patch.cell_top(x0, z0, w),
                    patch.cell_envelope(x0, z0, w),
                    patch.cell_floor(x0, z0, w),
                ];
                let want = [WorldGen::top_over(&of, x0, z0, w, w), high, low];
                assert_eq!(ours, want, "quads of {q}, {w} wide at {x0}, {z0}");
                apart += usize::from(of(x0, z0) != gen.column_top(x0, z0));
            }
        }
        // Else the maps' ground would give the same answers, and this could
        // not tell them apart.
        assert!(
            apart > 20,
            "only {apart} cells where the far ground is not the maps'"
        );
    }

    /// **A generator with a tile asks for a cell outside it as one with none
    /// does**: it fits the cell's ground once and reads no single column of
    /// the maps, whether the cell is far from the tile or over its edge.
    #[test]
    fn a_cell_outside_the_tile_is_fitted_once_too() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let maps = gen.maps();
        let tiled = gen.tiled([0, 0], [63, 63]);
        for (x0, z0, w) in [(1000, 1000, 8), (-640, 96, 4), (60, 60, 8)] {
            // (The sinkholes that can reach it are decided once a world.)
            gen.sinkholes([x0 - 64, z0 - 64], [x0 + w + 64, z0 + w + 64]);
            let before = maps.single_reads();
            let ours = [
                tiled.cell_top(x0, z0, w),
                tiled.cell_envelope(x0, z0, w),
                tiled.cell_floor(x0, z0, w),
            ];
            assert_eq!(maps.single_reads(), before, "{w} wide at {x0}, {z0}");
            let plain = [
                gen.cell_top(x0, z0, w),
                gen.cell_envelope(x0, z0, w),
                gen.cell_floor(x0, z0, w),
            ];
            assert_eq!(ours, plain, "{w} wide at {x0}, {z0}");
        }
    }

    /// The area a generator is tiled for is a speed, never a result: the same
    /// column has the same surface inside it, outside it and on no tile at all.
    #[test]
    fn a_tiled_generator_gives_the_surface_of_an_untiled_one() {
        let gen = WorldGen::new(5);
        let tiled = gen.tiled([100, -200], [180, -120]);
        for z in (-230..-90).step_by(7) {
            for x in (70..210).step_by(5) {
                assert_eq!(
                    tiled.surface_height(x, z),
                    gen.surface_height(x, z),
                    "{x},{z}"
                );
            }
        }
    }

    /// A chunk's 18 x 18 apron, from a chunk origin (a multiple of 16), is 7 x 7
    /// fits: 49 fits instead of 324.
    #[test]
    fn a_chunk_makes_at_most_49_fits_for_its_apron() {
        let gen = WorldGen::new(5);
        for origin in [(0, 0), (16, -32), (-48, 160), (1600, 3200)] {
            let t = gen.tiled([origin.0 - 1, origin.1 - 1], [origin.0 + 16, origin.1 + 16]);
            assert_eq!(t.tile_fits(), Some(49), "{origin:?}");
        }
    }

    use super::*;

    /// `World::new`'s seed: the one a player gets.
    pub(crate) const DEFAULT_TEST_SEED: u64 = 0x005E_ED00_00C0_FFEE;

    /// `surface_range` is what the far terrain trusts before it has generated
    /// anything (`crate::far`), so a surface outside it would be a patch
    /// culled or split on the wrong distance.
    #[test]
    fn the_surface_stays_inside_its_range() {
        let (lo, hi) = WorldGen::surface_range();
        let (mut seen_lo, mut seen_hi) = (i32::MAX, i32::MIN);
        // The default seed is all land; the second has seas, so the low end
        // of the range is met as well.
        for seed in [DEFAULT_TEST_SEED, 42] {
            let gen = WorldGen::new(seed);
            for x in (-20_000..20_000).step_by(97) {
                for z in (-20_000..20_000).step_by(89) {
                    let h = gen.surface_height(x, z);
                    assert!(
                        (lo..=hi).contains(&h),
                        "{h} at ({x}, {z}) outside {lo}..={hi}"
                    );
                    seen_lo = seen_lo.min(h);
                    seen_hi = seen_hi.max(h);
                }
            }
        }
        // The range is a hard limit of the maps (`SEA_FLOOR_MIN`,
        // `SURFACE_MAX`), no longer a tight bound of the sample (#350
        // decision 7: a place is judged by its own area's bound, held tight
        // by `nothing_generates_above_the_highest_y`): the sample holds both
        // a sea floor and a mountain, or it tested nothing.
        assert!(
            seen_lo < SEA_LEVEL - 100,
            "no sea floor seen: lowest {seen_lo}"
        );
        assert!(
            seen_hi > SEA_LEVEL + 400,
            "no mountain seen: highest {seen_hi}"
        );
    }

    pub(crate) fn test_blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    fn chunks_equal(a: &Chunk, b: &Chunk) -> bool {
        for z in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for x in 0..Chunk::SIZE {
                    if a.get(x, y, z) != b.get(x, y, z) {
                        return false;
                    }
                }
            }
        }
        true
    }

    #[test]
    fn terrain_layers_by_depth() {
        // Block 1.4c's depth rule, carried over verbatim: grass at the
        // surface, soil for the next SOIL_DEPTH blocks, stone beyond that.
        // Tests `material_at` directly (not `block_at`/`generate`) so this
        // is exactly the depth mapping, with no cave noise able to
        // interfere by carving the probed cell to air.
        let gen = WorldGen::new(42);
        let blocks = test_blocks();
        // On dry land (nothing grows under water: the top of a sea floor is
        // soil), found by rule.
        let (x, z) = places::dry_land(&gen);
        let surface = gen.surface_height(x, z);

        assert_eq!(
            gen.material_at(x, surface, z, surface, Cover::Land, false, blocks),
            blocks.grass,
            "surface"
        );
        for depth in 1..=SOIL_DEPTH {
            assert_eq!(
                gen.material_at(x, surface - depth, z, surface, Cover::Land, false, blocks),
                blocks.soil,
                "depth {depth}"
            );
        }
        assert_eq!(
            gen.material_at(
                x,
                surface - SOIL_DEPTH - 1,
                z,
                surface,
                Cover::Land,
                false,
                blocks
            ),
            blocks.stone,
            "below the soil layer"
        );
    }

    #[test]
    fn surface_is_solid_and_the_block_above_is_air() {
        // The density/is_solid boundary should land exactly where
        // surface_height says, not off by one in either direction.
        let gen = WorldGen::new(7);
        // Over dry land (a sea floor is under water), found by rule: nine
        // columns round it.
        let (ox, oz) = places::dry_land(&gen);
        // Only where no cave has opened the surface (`column_top` is the
        // surface itself): a mouth there is ground gone by design.
        let mut checked = 0;
        for dz in -12..=12 {
            for dx in -12..=12 {
                let (x, z) = (ox + dx * 3, oz + dz * 3);
                let surface = gen.surface_height(x, z);
                if gen.column_top(x, z) != surface {
                    continue;
                }
                checked += 1;
                assert!(
                    gen.is_solid(x, surface, z),
                    "the surface block is solid at ({x}, {z})"
                );
                assert!(
                    !gen.is_solid(x, surface + 1, z),
                    "one block above the surface is air at ({x}, {z})"
                );
            }
        }
        assert!(checked >= 300, "only {checked} columns checked");
    }

    /// **The land in a range is steeper than the land between** (§12.4): at
    /// places with a high range weight the relief within 128 blocks (highest
    /// minus lowest over 9 x 9 columns 32 apart) has a larger median than at
    /// places with a low one. Dry places on a 512 lattice within 20 km, off the lone
    /// summits and the steep hills, which lie in and between the ranges alike.
    #[test]
    fn the_land_in_a_range_is_steeper_than_the_land_between() {
        let of_seed = |seed: u64| {
            let gen = WorldGen::new(seed);
            // The weights are the maps' own. (Mutation to see it red: XOR a
            // constant into this seed, and the same relief is judged by the
            // ranges of another world.)
            let maps = map::maps::Maps::new(maps_seed(seed));
            use map::steepness::Steepness as _;
            let steep = maps.steepness();
            let near = steep.near([-20_000.0, -20_000.0], [20_000.0, 20_000.0]);
            let game = gen.maps().steepness();
            let by = game.near([-20_000.0, -20_000.0], [20_000.0, 20_000.0]);
            let mut places: Vec<(f64, i32)> = vec![];
            for (x, z) in (-15..=15).flat_map(|i| (-15..=15).map(move |k| (i * 1344, k * 1344))) {
                let at = (f64::from(x), f64::from(z));
                if game.summit_weight(&by, at.0, at.1) > 0.0
                    || map::summits::hills_weight(maps.seed(), at.0, at.1) > 0.0
                {
                    continue;
                }
                let (mut lo, mut hi) = (i32::MAX, i32::MIN);
                for dz in (-128..=128).step_by(32) {
                    for dx in (-128..=128).step_by(32) {
                        let h = gen.surface_height(x + dx, z + dz);
                        lo = lo.min(h);
                        hi = hi.max(h);
                    }
                }
                if lo >= SEA_LEVEL + 6 {
                    places.push((steep.range_weight(&near, x as f64, z as f64), hi - lo));
                }
            }
            places.sort_by(|a, b| a.0.total_cmp(&b.0));
            // The tenth of the dry places with the highest weight against the
            // tenth with the lowest: this world has ranges nearly everywhere,
            // so "none" is not a place to find.
            let third = places.len() / 10;
            let median = |v: &[(f64, i32)]| {
                let mut r: Vec<i32> = v.iter().map(|p| p.1).collect();
                r.sort();
                r[r.len() / 2]
            };
            let (low, high) = (&places[..third], &places[places.len() - third..]);
            println!(
                "seed {seed:#x}: {} dry places; lowest tenth (weight up to {:.2}) median relief {}; highest tenth (weight from {:.2}) median relief {}",
                places.len(),
                low.last().unwrap().0,
                median(low),
                high[0].0,
                median(high)
            );
            f64::from(median(high)) / f64::from(median(low))
        };
        let seeds = [DEFAULT_TEST_SEED, 0x5EED, 119, 1, 2, 3, 4, 5];
        let mut steeper: Vec<f64> = std::thread::scope(|scope| {
            let asked = seeds.map(|seed| scope.spawn(move || of_seed(seed)));
            asked.map(|one| one.join().expect("a world")).to_vec()
        });
        steeper.sort_by(f64::total_cmp);
        println!("so many times as steep in the ranges: {steeper:.2?}");
        // **Chosen, not derived.** The middle one of eight worlds, for one alone says little: the
        // rock in the climb makes the land between steeper too, which is what it is for, and in
        // a world with ranges nearly everywhere there is little land between.
        assert!(steeper[3] >= 1.15, "{steeper:.2?}");
    }

    #[test]
    fn mountains_have_cliffs() {
        // Ridged, not rolling: the flanks of the game's mountains have faces that climb more
        // than fifty degrees. This is content, and the faces are the rock layers' (#531): the
        // maps' land without them has none.
        let seed = maps_seed(DEFAULT_TEST_SEED);
        let maps = [
            map::maps::Maps::new(seed),
            map::maps::Maps::for_the_game(seed),
        ];
        let [was, is] = maps.map(|m| places::steepest(&WorldGen::with_maps(DEFAULT_TEST_SEED, m)));
        let least = places::FACE[1];
        assert!(is.0 >= least && was.0 < least, "{was:?} -> {is:?}");
    }

    #[test]
    fn different_seeds_produce_different_terrain() {
        let a = WorldGen::new(1).surface_height(0, 0);
        let b = WorldGen::new(2).surface_height(0, 0);
        assert_ne!(
            a, b,
            "two different seeds landed on the same height by coincidence"
        );
    }

    /// The sky shortcut skips generating anything above its bound, so the bound
    /// has to be true: over the tallest columns of a wide area, found by rule,
    /// and the trees that may stand on them, nothing solid is ever above the
    /// global bound ([`WorldGen::highest_generated_y`]) nor above the bound of
    /// the area it stands in ([`map::maps::Maps::surface_bound`]: a place is
    /// judged by that one, #350 decision 7) -- and the tallest thing found is
    /// close to the area's, or the bound is so loose it saves nothing. The
    /// global bound is the tallest the maps could ever make (a hard limit,
    /// kilometres above any sample), so only the area's is held to be close.
    #[test]
    fn nothing_generates_above_the_highest_y() {
        let gen = WorldGen::new(0x5EED);
        let blocks = tree_blocks();
        let top = WorldGen::highest_generated_y(blocks);
        // Each check reads every block from the surface up to what a tree on
        // it can reach: above that is only air, and reading all the way up
        // to the global bound is what made this test take minutes.
        let check_area = |min: [i32; 2], max: [i32; 2], step: usize| -> (i32, i32) {
            let (_, hi) = gen.maps().surface_bound(min, max);
            let local =
                WorldGen::highest_generated_over(SEA_LEVEL + hi.div_euclid(256) + 1, blocks);
            let mut tallest = i32::MIN;
            for x in (min[0]..=max[0]).step_by(step) {
                for z in (min[1]..=max[1]).step_by(step) {
                    let surface = gen.surface_height(x, z);
                    // Worked out from the tree, not from the bound under test.
                    let reach =
                        surface + 1 + blocks.oak.map_or(0, |o| o.height.1 + o.canopy_radius) + 6;
                    for y in (surface - 2)..=reach.min(top + 4) {
                        if gen.block_at(x, y, z, blocks).is_some() {
                            assert!(y <= top, "solid at ({x}, {y}, {z}), above {top}");
                            assert!(
                                y <= local,
                                "solid at ({x}, {y}, {z}), above its area's bound {local}"
                            );
                            tallest = tallest.max(y);
                        }
                    }
                }
            }
            (tallest, local)
        };
        // Land round the origin, then the eight highest columns of a wide area:
        // every 64 blocks over 16 km, then every column round each.
        // Round dry land found by rule: the origin's 16 km may be all sea.
        let (ox, oz) = places::dry_land(&gen);
        check_area([ox - 400, oz - 400], [ox + 400, oz + 400], 31);
        let mut peaks: Vec<(i32, i32, i32)> = (ox - 8192..ox + 8192)
            .step_by(64)
            .flat_map(|x| (oz - 8192..oz + 8192).step_by(64).map(move |z| (x, z)))
            .map(|(x, z)| (gen.surface_height(x, z), x, z))
            .collect();
        peaks.sort_unstable_by(|a, b| b.cmp(a));
        let mut slack = vec![];
        for &(_, px, pz) in peaks.iter().take(8) {
            let (tallest, local) = check_area([px - 24, pz - 24], [px + 24, pz + 24], 1);
            slack.push(local - tallest);
        }
        eprintln!("the area bounds are above the tallest block by {slack:?}");
        // The area's bound also holds the finer levels' climb and a tree on it:
        // 46 to 97 above the tallest block over these eight (measured, so
        // 130 is **chosen, not derived**; the 40 it was is the old height
        // field's, whose one global bound was tight). A bound that stopped
        // being the area's own (the global one is 3,000 above) fails it.
        // On the land of world version 9 the eight are 73 to 370: the highest
        // columns round the start are steeper there (an island's, a range's
        // edge), and the bound of the finest level adds a share of its nodes'
        // spread (`OVERSHOOT`), so a steep top is bounded looser. 420 is
        // **chosen, not derived**, as 130 was. A summit is a point with flanks
        // of 45 degrees and more since version 18, so the nodes round its top
        // are spread wider still: 193 to 495, so 540.
        assert!(
            slack.iter().all(|&s| s <= 540),
            "an area's bound is more than 540 above what stands in it: {slack:?}"
        );
    }

    /// A terrain palette with trees, for the structure-pass tests.
    pub(crate) fn tree_blocks() -> TerrainBlocks {
        TerrainBlocks {
            oak: Some(Oak {
                log: BlockId(10),
                leaves: BlockId(11),
                grows_on: BlockId(1).into(),
                height: (4, 6),
                canopy_radius: 2,
                density: 4,
            }),
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        }
    }

    /// Where this seed actually puts a trunk, found by looking rather than
    /// assumed: a hardcoded coordinate would silently stop testing anything
    /// the moment the terrain noise is retuned.
    fn find_a_trunk(gen: &WorldGen, blocks: TerrainBlocks) -> (i32, i32, i32) {
        let oak = blocks.oak.expect("this fixture has trees");
        for (cx, cz) in places::rings(1, 48) {
            {
                let trees = gen.trees_near(cx, cz, blocks);
                for x in cx * 16..(cx + 1) * 16 {
                    for z in cz * 16..(cz + 1) * 16 {
                        let surface = gen.surface_height(x, z);
                        for y in surface..surface + 10 {
                            if gen.tree_block_at(&trees, [x, y, z], || surface, oak)
                                == Some(oak.log)
                            {
                                return (x, y, z);
                            }
                        }
                    }
                }
            }
        }
        panic!("this seed grows no trees at all -- density is wrong");
    }

    #[test]
    fn trees_grow_and_are_solid() {
        // The walk-through-a-trunk bug. `is_solid` answers from the density
        // field, which knows nothing about trees, so the tree-aware query is
        // the one physics and raycasting have to use.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        let (x, y, z) = find_a_trunk(&gen, blocks);

        assert_eq!(
            gen.block_at(x, y, z, blocks),
            Some(blocks.oak.unwrap().log),
            "the trunk is there"
        );
        assert!(
            gen.is_solid_with_trees(x, y, z, blocks),
            "and you cannot walk through it"
        );
        assert!(
            !gen.is_solid(x, y, z),
            "while the raw density field still says air -- which is exactly why              the tree-aware query has to exist"
        );
    }

    #[test]
    fn the_same_seed_grows_the_same_trees() {
        let blocks = tree_blocks();
        let survey = |g: &WorldGen| {
            (-3..3)
                .flat_map(|cx| (-3..3).map(move |cz| (cx, cz)))
                .map(|(cx, cz)| g.trees_near(cx, cz, blocks).count_for_test())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            survey(&WorldGen::new(DEFAULT_TEST_SEED)),
            survey(&WorldGen::new(DEFAULT_TEST_SEED)),
            "the same seed grows the same trees"
        );
        assert_ne!(
            survey(&WorldGen::new(DEFAULT_TEST_SEED)),
            survey(&WorldGen::new(0x77EE_5EEE)),
            "a different seed grows different ones -- otherwise the seed is not              reaching placement at all"
        );
    }

    #[test]
    fn trees_do_not_grow_on_stone_or_in_caves() {
        // `grows_on` is the whole rule. Point it at a block no surface ever
        // is, and nothing may grow anywhere.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let mut blocks = tree_blocks();
        blocks.oak = Some(Oak {
            grows_on: BlockId(99).into(),
            ..blocks.oak.unwrap()
        });
        for cz in -3..3 {
            for cx in -3..3 {
                assert!(
                    gen.trees_near(cx, cz, blocks).is_empty(),
                    "a tree grew on a surface it does not grow on, at chunk ({cx}, {cz})"
                );
            }
        }
    }

    #[test]
    fn lod_nodes_contain_no_tree_blocks() {
        // §8.4: structures run at level 0 only, because a tree sampled every
        // eight blocks is one stray voxel. `generate` is the LOD path.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        let oak = blocks.oak.unwrap();
        let node = gen.generate([0, 0, 0], 8, blocks);
        for z in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for x in 0..Chunk::SIZE {
                    let b = node.get(x, y, z);
                    assert_ne!(b, oak.log, "a log appeared in an LOD node");
                    assert_ne!(b, oak.leaves, "leaves appeared in an LOD node");
                }
            }
        }
    }

    #[test]
    fn node_trees_is_empty_at_level_zero() {
        // Level 0 already grows real voxel trees (`block_at`); `node_trees`
        // must not place a second, independent set on top of them.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        let node = crate::node::NodeKey::new(0, [0, 0, 0]);
        assert!(gen.node_trees(node, blocks).is_empty());
    }

    #[test]
    fn node_trees_is_exactly_one_per_tree_bearing_column_in_the_footprint() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        let node = crate::node::NodeKey::new(2, [1, 0, -1]); // level 2, extent 4
        let trees = gen.node_trees(node, blocks);

        let origin = node.chunk_origin();
        let extent = node.extent_chunks();
        let mut expected = 0usize;
        for cz in origin.z..origin.z + extent {
            for cx in origin.x..origin.x + extent {
                if gen.tree_site(cx, cz, blocks).is_some() {
                    expected += 1;
                }
            }
        }
        assert_eq!(
            trees.len(),
            expected,
            "wrong count of trees in the footprint"
        );
        // Every tree's (x, z) is genuinely inside the node's own chunk
        // footprint, in blocks -- a tree outside it would be a column some
        // *other* node is responsible for, drawn twice.
        let size = Chunk::SIZE as i32;
        for t in &trees {
            assert!(
                (origin.x * size..(origin.x + extent) * size).contains(&t.x),
                "{t:?} outside the node's own x span"
            );
            assert!(
                (origin.z * size..(origin.z + extent) * size).contains(&t.z),
                "{t:?} outside the node's own z span"
            );
        }
    }

    /// **A tree stands on the ground its node draws under it** (issue #332,
    /// R2 decision 1; issue #423): at every coarse level its base is one
    /// above the top of the cell that holds its trunk -- the mean of the
    /// tops of the level-0 columns that cell covers (what the sky sees of
    /// each: a tree beside a pit stands in the dent its cell draws, §9.9),
    /// or its summit -- and not one above its own column's surface, which
    /// the cell's top face can stand over or under. Held on every tree of
    /// sixteen node columns a level, and each level must show trees for
    /// which the two differ, or the test could not tell them apart.
    ///
    /// **A river's cell** stands a block under the river's water, whatever
    /// mean its columns have (§12.20, `river_cell`): a tree on the bank
    /// whose cell that is stands on it, in the water the cell draws, as a
    /// tree on the shore does in a cell the sea covers.
    #[test]
    fn a_tree_stands_on_the_top_of_the_cell_that_draws_its_ground() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        for level in 1..=3u32 {
            let (mut trees, mut lifted, mut in_a_rivers_cell) = (0, 0, 0);
            // The nodes round the mountain found by rule (`places::mountain`):
            // trees on slopes are the ones the two tops differ for.
            let (mx, mz) = places::mountain(&gen);
            let w = crate::node::NodeKey::new(level, [0, 0, 0]).extent_chunks();
            let (bx, bz) = (mx.div_euclid(16 * w), mz.div_euclid(16 * w));
            // (Level 1's nodes are 32 blocks wide: 12 each way there, as wide a
            // square as level 3's 4, or the flank the rule finds on the land of
            // world version 9 shows no tree for which the two tops differ.)
            let r = if level == 1 { 6 } else { 2 };
            for nx in bx - r..bx + r {
                for nz in bz - r..bz + r {
                    let node = crate::node::NodeKey::new(level, [nx, 0, nz]);
                    let w = node.extent_chunks();
                    for t in gen.node_trees(node, blocks) {
                        let (cx, cz) = (t.x.div_euclid(w) * w, t.z.div_euclid(w) * w);
                        let (top, _, _, _) = top_by_hand(&|x, z| gen.column_top(x, z), cx, cz, w);
                        let top = match gen.river_cell(cx, cz, w) {
                            Some(water) => {
                                in_a_rivers_cell += 1;
                                top.min(water - 1)
                            }
                            None => top,
                        };
                        assert_eq!(
                            t.base,
                            top + 1,
                            "level {level}: the tree at ({}, {}) does not stand on its cell's top",
                            t.x,
                            t.z
                        );
                        trees += 1;
                        if t.base != gen.surface_height(t.x, t.z) + 1 {
                            lifted += 1;
                        }
                    }
                }
            }
            println!("level {level}: {trees} trees, {lifted} lifted, {in_a_rivers_cell} in a river's cell");
            assert!(
                trees >= 8 && lifted >= 2,
                "level {level}: {trees} trees, {lifted} of them on a cell top that is not their own column's"
            );
        }
    }

    /// **T332-edge**, the issue's own bar: a tree site exactly at the 160 m
    /// edge is a tree on both sides of a level-0/level-1 swap. Level 0 draws
    /// it as real voxel blocks (`tree_site`, the same rule `block_at` uses);
    /// a level-1 node covering the same chunk column must grow the identical
    /// tree (`node_trees`) -- same column, same height, same standing base
    /// (the ground its cell draws) -- or crossing that ring edge pops a tree
    /// in or out.
    #[test]
    fn a_tree_at_the_160m_edge_is_a_tree_on_both_sides_of_the_swap() {
        use crate::node::NodeKey;
        use cubara_voxel::ChunkCoord;

        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = tree_blocks();
        // `node::DEFAULT_RING_SCHEDULE`'s first ring ends at chunk-radius 10
        // (160 m): level 0 up to there, level 1 picks up past it. Trees are
        // sparse (one in `density` columns), so search outward from the edge
        // chunk for one that actually has a tree.
        let (cx, cz) = (9..16)
            .flat_map(|cx| (-4..4).map(move |cz| (cx, cz)))
            .find(|&(cx, cz)| gen.tree_site(cx, cz, blocks).is_some())
            .expect("some chunk column at/near the 160m edge grows a tree");

        // The level-0 side: exactly what `block_at`'s per-voxel trees place.
        let level0 = gen.tree_site(cx, cz, blocks).expect("checked above");

        // The level-1 side: the coarse node that would replace this chunk
        // once it crosses the edge.
        let node = NodeKey::containing(ChunkCoord::new(cx, 0, cz), 1);
        let node_trees = gen.node_trees(node, blocks);
        let same_tree = node_trees
            .iter()
            .find(|t| t.x == level0.x && t.z == level0.z)
            .unwrap_or_else(|| {
                panic!("level-1 node {node:?} grows no tree at ({}, {}), level 0 does -- a tree would vanish crossing the edge", level0.x, level0.z)
            });

        // It stands on the ground the level-1 node draws under it: the top
        // of its 2-block cell, which is the mean of that cell's four columns
        // or its summit (issue #423) -- so within what the cell's own
        // columns differ of where level 0 stands it, above or below.
        let (cx2, cz2) = (level0.x.div_euclid(2) * 2, level0.z.div_euclid(2) * 2);
        assert_eq!(
            same_tree.base,
            gen.cell_top(cx2, cz2, 2) + 1,
            "a level-1 tree does not stand on its cell's top"
        );
        let columns = (0..2)
            .flat_map(|dx| (0..2).map(move |dz| (dx, dz)))
            .map(|(dx, dz)| gen.column_top(cx2 + dx, cz2 + dz));
        let (lowest, highest) = (columns.clone().min().unwrap(), columns.max().unwrap());
        assert!(
            (lowest + 1..=highest + 1).contains(&same_tree.base)
                && (lowest + 1..=highest + 1).contains(&level0.base),
            "a tree moved from {} to {} crossing the 160m edge, over columns {lowest}..={highest}",
            level0.base,
            same_tree.base
        );
        assert_eq!(
            same_tree.height, level0.height,
            "a tree changed size crossing the edge"
        );
        assert_eq!(same_tree.canopy_radius, level0.canopy_radius);
    }

    // ---- One ground for every level (issue #423) -------------------------

    /// **The worlds the engine's ground tests run on**: the game's own (the
    /// default seed, smooth: no step of two blocks anywhere near the origin,
    /// slopes and pits) and a world with the rock layers on, which has
    /// cliffs (`Maps::with_rock`, off in the game until the owner has chosen
    /// their look, #519). What the engine does with ground must hold on both;
    /// a count that only a cliff can give comes from the second.
    pub(crate) fn worlds() -> Vec<(&'static str, WorldGen)> {
        const ROCK_SEED: u64 = 42;
        vec![
            ("game", WorldGen::new(DEFAULT_TEST_SEED)),
            (
                "rock",
                WorldGen::with_maps(ROCK_SEED, map::maps::Maps::with_rock(maps_seed(ROCK_SEED))),
            ),
        ]
    }

    /// The corners the ground tests walk on `gen`, found by rule: the dry
    /// land nearest the origin, three places of ground that varies by at
    /// least 40, 20 and 10 blocks within 64 (nearest first), a face of rock
    /// where the world has one, three summits and four wide pits. Each search
    /// but those of the mountains stops at its first place, on a coarse lattice.
    pub(crate) fn ground_corners(gen: &WorldGen) -> Vec<(i32, i32)> {
        let mut corners = vec![places::dry_land(gen)];
        for relief in [40, 20, 10] {
            corners.extend(places::steep_place(gen, 128, relief));
        }
        corners.extend(places::face(gen));
        corners.extend(places::peaks(gen, 3));
        corners.extend(places::pits(gen, 4));
        corners.dedup();
        corners
    }

    /// [`worlds`] as `World`s (the game's, and the rock world), each with
    /// its generator: what the tests of the streaming and the morph run on.
    pub(crate) fn world_pairs() -> Vec<(crate::World, WorldGen)> {
        worlds()
            .into_iter()
            .map(|(name, gen)| {
                let world = if name == "game" {
                    crate::World::new()
                } else {
                    crate::World::with_maps(
                        gen.seed(),
                        map::maps::Maps::with_rock(maps_seed(gen.seed())),
                    )
                };
                (world, gen)
            })
            .collect()
    }

    /// A chunk asks the river lines once, however many columns and blocks it
    /// has, on the world's own path (`World::chunk`) as on `generate`: a query
    /// per column made one screenshot take minutes.
    #[test]
    fn a_chunk_asks_the_river_lines_once() {
        let (world, gen) = world_pairs().remove(0);
        let (x, z) = places::dry_land(&gen);
        let before = world.worldgen.river_queries();
        let _ = world.chunk_at(
            cubara_voxel::ChunkCoord::new(x.div_euclid(16), 1, z.div_euclid(16)),
            test_blocks(),
        );
        let used = world.worldgen.river_queries() - before;
        assert!(used <= 1, "{used} river queries for one chunk");
    }

    /// A tile works a column out once, however often it is asked (the voxels ask
    /// a column once per row and once per neighbour).
    #[test]
    fn a_tile_works_each_column_out_once() {
        for (name, gen) in worlds() {
            let (x, z) = places::river(&gen, 60.0).expect("a river by rule");
            let (x0, z0) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
            let tile = gen.tiled([x0 - 1, z0 - 1], [x0 + 16, z0 + 16]);
            let rivers = tile.rivers.as_ref().expect("a river within reach");
            let first: Vec<_> = (-1..=16)
                .flat_map(|dz| (-1..=16).map(move |dx| (dx, dz)))
                .map(|(dx, dz)| tile.ground_at(x0 + dx, z0 + dz))
                .collect();
            for _ in 0..4 {
                for (k, g) in first.iter().enumerate() {
                    let (dx, dz) = (k as i32 % 18 - 1, k as i32 / 18 - 1);
                    assert_eq!(&tile.ground_at(x0 + dx, z0 + dz), g, "{name}");
                }
            }
            assert!(
                rivers.worked() <= 18 * 18,
                "{name}: {} columns worked",
                rivers.worked()
            );
        }
    }

    /// The tile and the single column give the same ground and water, to the bit,
    /// beside a river on both worlds.
    #[test]
    fn a_tile_and_a_single_column_agree_beside_a_river() {
        for (name, gen) in worlds() {
            let (x, z) = places::river(&gen, 60.0).expect("a river by rule");
            let (x0, z0) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
            let tile = gen.tiled([x0 - 1, z0 - 1], [x0 + 16, z0 + 16]);
            let mut wet = 0;
            for dz in -4..=19 {
                for dx in -4..=19 {
                    let (a, b) = (
                        tile.ground_at(x0 + dx, z0 + dz),
                        gen.ground_at(x0 + dx, z0 + dz),
                    );
                    assert_eq!(a, b, "{name} ({dx}, {dz})");
                    wet += a.water.is_some() as u32;
                }
            }
            eprintln!("{name}: {wet} wet columns of 324 at ({x}, {z})");
        }
    }

    /// **A river's column is wet when it is asked alone** (issue #354): every
    /// column the line of a river 2 or more across runs through holds the river's
    /// water over its bed on the single-column path -- a generator with no tile,
    /// what `World::column`, a block query and the spawn read -- as it does on the
    /// tile. The two paths agreeing (the test above) would hold as well if neither
    /// saw the river; this one asks for the water itself.
    #[test]
    fn a_river_column_is_wet_by_the_single_column_path() {
        let blocks = test_blocks();
        let mut checked = 0;
        for (name, gen) in worlds() {
            assert!(gen.tile.is_none(), "{name}: a generator with a tile");
            let Some(line) = places::wide_river(&gen, 1.0, 12) else {
                eprintln!("{name}: no river 2 across within reach: not checked");
                continue;
            };
            // The columns the line runs through, a sample every quarter block.
            let mut columns = std::collections::BTreeSet::new();
            for pair in line.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                let steps = ((dx * dx + dz * dz).sqrt() * 4.0).ceil().max(1.0) as i32;
                for k in 0..=steps {
                    let t = f64::from(k) / f64::from(steps);
                    columns.insert((
                        (a[0] + (b[0] - a[0]) * t).round() as i32,
                        (a[1] + (b[1] - a[1]) * t).round() as i32,
                    ));
                }
            }
            for &(x, z) in &columns {
                let c = gen.column(x, z);
                let water = c.water_top.unwrap_or_else(|| {
                    panic!("{name}: ({x}, {z}) on the river's line is dry, asked alone")
                });
                assert!(
                    water > c.surface && c.flow != 0,
                    "{name}: ({x}, {z}): water {water} over a surface at {}, flow {}",
                    c.surface,
                    c.flow
                );
                assert_eq!(gen.surface_height(x, z), c.surface, "{name}: ({x}, {z})");
                assert_eq!(
                    gen.block_at(x, water, z, blocks),
                    Some(blocks.water),
                    "{name}: ({x}, {water}, {z}): the block at the water's top"
                );
            }
            eprintln!(
                "{name}: {} columns on the line, every one wet",
                columns.len()
            );
            checked += columns.len();
        }
        assert!(checked >= 50, "only {checked} river columns asked");
    }

    /// **A lone column is the one its own lines give** (`lone_rivers`): a column
    /// asked alone is read from the lines of the 64-block square that holds it,
    /// kept for the next one. Beside a river, on the river's line and across the
    /// edges of four squares, that column is to the bit the one the lines asked
    /// for it alone give; and the columns of one square ask the lines once, so
    /// the physics' blocks round a player do not each ask them. (The sinkholes near a
    /// square ask the lines round their own mouths, once a world and not once a square:
    /// `a_node_asks_for_the_land_round_it_once`. They are decided here before the count,
    /// and a square that has to be asked for again does not decide them again.)
    #[test]
    fn a_lone_column_is_the_one_its_own_lines_give() {
        let (mut asked, mut wet) = (0, 0);
        for (name, gen) in worlds() {
            let Some(line) = places::wide_river(&gen, 1.0, 12) else {
                eprintln!("{name}: no river 2 across within reach: not checked");
                continue;
            };
            let [px, pz] = [line[0][0].round() as i32, line[0][1].round() as i32];
            // The line's own columns near its first point, and every third column
            // of the 49 x 49 round the squares' corner nearest it (within 46 blocks).
            let mut columns: Vec<(i32, i32)> = line
                .iter()
                .map(|p| (p[0].round() as i32, p[1].round() as i32))
                .filter(|&(x, z)| (x - px).abs() <= 64 && (z - pz).abs() <= 64)
                .collect();
            let corner = |v: i32| (v + LONE_SQUARE / 2).div_euclid(LONE_SQUARE) * LONE_SQUARE;
            let (cx, cz) = (corner(px), corner(pz));
            for dz in (-24..=24).step_by(3) {
                for dx in (-24..=24).step_by(3) {
                    columns.push((cx + dx, cz + dz));
                }
            }
            for &(x, z) in &columns {
                let plane = gen.maps.ground(x, z);
                let square = (plane >= 0)
                    .then(|| gen.lone_rivers(x, z).column(x, z, plane))
                    .flatten();
                let alone = gen.rivers_of_the_column_alone(x, z);
                assert_eq!(square, alone, "{name}: ({x}, {z}), plane {plane}");
                wet += usize::from(alone.is_some_and(|b| b.water.is_some()));
            }
            asked += columns.len();

            // A generator of its own, with no square kept: 256 columns of the
            // square that holds the line's first point ask the lines once (none
            // if every one is under the sea, which asks no line).
            let fresh = WorldGen::with_maps(gen.seed(), gen.maps().clone());
            let (sx, sz) = (
                px.div_euclid(LONE_SQUARE) * LONE_SQUARE,
                pz.div_euclid(LONE_SQUARE) * LONE_SQUARE,
            );
            fresh.sinkholes([sx, sz], [sx + LONE_SQUARE - 1, sz + LONE_SQUARE - 1]);
            let before = fresh.river_queries();
            let mut on_land = 0;
            for k in 0..256 {
                let (x, z) = (sx + 2 + (k % 16) * 4, sz + 2 + (k / 16) * 4);
                let _ = fresh.surface_height(x, z);
                on_land += u64::from(fresh.maps.ground(x, z) >= 0);
            }
            assert_eq!(
                fresh.river_queries() - before,
                u64::from(on_land > 0),
                "{name}: the columns of one square ask the lines once ({on_land} on land)"
            );
            // And no more than `LONE_SQUARES` are kept: a column in each of four
            // more squares on land, along the row east of that one.
            let mut squares = usize::from(on_land > 0);
            let mut k = 0;
            while squares < LONE_SQUARES + 4 && k < 400 {
                k += 1;
                let (x, z) = (sx + 2 + k * LONE_SQUARE, sz + 2);
                if fresh.maps.ground(x, z) >= 0 {
                    let _ = fresh.surface_height(x, z);
                    squares += 1;
                }
            }
            assert!(
                squares > LONE_SQUARES,
                "{name}: only {squares} squares on land"
            );
            let kept = fresh
                .scratch
                .squares
                .lock()
                .expect("the scratch is never held across a panic")
                .len();
            assert_eq!(
                kept, LONE_SQUARES,
                "{name}: {kept} squares kept of {squares} asked"
            );
            // The first of them is not: its lines are asked again, and only those.
            let before = fresh.river_queries();
            for k in 0..256 {
                let _ = fresh.surface_height(sx + 2 + (k % 16) * 4, sz + 2 + (k / 16) * 4);
            }
            assert_eq!(
                fresh.river_queries() - before,
                u64::from(on_land > 0),
                "{name}: the columns of a square asked for again"
            );
        }
        eprintln!("{asked} columns asked, {wet} of them wet");
        assert!(asked >= 300 && wet >= 20, "{asked} columns, {wet} wet");
    }

    /// **`solid_on` takes a pit's top for its surface** (the morph's purity
    /// check asks a column's blocks with the column's top): the same answer at
    /// and under the top as with the surface, in the game's world, where the
    /// ground is [`WorldGen::ground_at`]'s whatever height a caller gives.
    #[test]
    fn solid_on_takes_a_pits_top_for_its_surface() {
        let gen = WorldGen::new(crate::World::new().seed());
        let (x, z) = places::pits(&gen, 1)[0];
        let c = gen.column(x, z);
        assert!(
            c.top < c.surface,
            "({x}, {z}): no pit, top {} surface {}",
            c.top,
            c.surface
        );
        let mut solid = 0;
        for y in c.top - 8..=c.top {
            let by_top = gen.solid_on(x, y, z, c.top);
            assert_eq!(by_top, gen.solid_on(x, y, z, c.surface), "({x}, {y}, {z})");
            solid += usize::from(by_top);
        }
        assert!(solid > 0, "({x}, {z}): nothing solid under the pit's top");
    }

    /// **The test land has no river**: the pictures on it guard the drawing and
    /// not the land (`test_land.rs`). Along a river of the game's world, the same
    /// seed's test land answers its own frozen height and the sea's water only, a
    /// column and a cell of 2, 4 and 8, alone and on a tile.
    #[cfg(feature = "test-land")]
    #[test]
    fn the_test_land_has_no_river() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let old = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        let line = places::wide_river(&gen, 0.5, 12).expect("a river by rule");
        let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
        let tile = old.tiled([cx - 72, cz - 72], [cx + 72, cz + 72]);
        let (mut asked, mut wet_in_the_game) = (0, 0);
        for p in &line {
            let (x, z) = (p[0].round() as i32, p[1].round() as i32);
            if (x - cx).abs() > 64 || (z - cz).abs() > 64 {
                continue;
            }
            // The control: the game's world has the river here.
            wet_in_the_game += gen.column(x, z).water_top.is_some() as u32;
            let h = test_land::surface_height(DEFAULT_TEST_SEED, x, z);
            for (how, g) in [("alone", &old), ("on a tile", &tile)] {
                let c = g.column(x, z);
                assert_eq!(
                    (c.surface, c.water_top, c.flow),
                    (h, WorldGen::sea_water_top(h), 0),
                    "({x}, {z}) {how}"
                );
                for w in [2, 4, 8] {
                    let (x0, z0) = (x.div_euclid(w) * w, z.div_euclid(w) * w);
                    assert_eq!(g.river_cell(x0, z0, w), None, "({x0}, {z0}) w {w} {how}");
                }
            }
            asked += 1;
        }
        assert!(
            asked >= 5 && wet_in_the_game > 0,
            "{asked} columns of the line asked, {wet_in_the_game} wet in the game's world"
        );
    }

    /// **Every level reads the one carved ground**: the top a level-k node draws
    /// for a cell is the top the morph of the finer node reads as its parent
    /// (`cell_surface_height`), on a tile with a river and its banks, on both worlds
    /// (issue #354: spikes in flat ground when the parent was read from the plain).
    #[test]
    fn every_level_draws_the_cell_tops_the_morph_reads_beside_a_river() {
        for (name, gen) in worlds() {
            let (x, z) = places::river(&gen, 40.0).expect("a river by rule");
            for step in [2, 4, 8] {
                let extent = 16 * step;
                let (x0, z0) = (x.div_euclid(extent) * extent, z.div_euclid(extent) * extent);
                let ground = gen.node_ground(x0, z0, step);
                let mut differ = 0;
                for cz in 0..16 {
                    for cx in 0..16 {
                        let drawn = ground.tops[(cz * 16 + cx) as usize];
                        let read = gen.cell_surface_height(x0 + cx * step, z0 + cz * step, step);
                        differ += (drawn != read) as u32;
                    }
                }
                assert_eq!(
                    differ, 0,
                    "{name}: step {step}: {differ} of 256 cells differ"
                );
            }
        }
    }

    /// **A course is whole or absent, never a row of dashes** (the lead's rule for
    /// the coarse levels): along the line of a river 4 or more across, every cell
    /// of 1, 2, 4 and 8 columns the line passes through is a river's cell with its
    /// water showing over its top, and each cell the line enters from the last
    /// shares a side with it.
    #[test]
    fn a_wide_river_is_wet_in_every_cell_along_its_line_at_every_level() {
        for (name, gen) in worlds() {
            let Some(line) = places::wide_river(&gen, 2.0, 12) else {
                eprintln!("{name}: no river 4 across within reach: not checked");
                continue;
            };
            let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
            let tile = gen.tiled([cx - 400, cz - 400], [cx + 400, cz + 400]);
            for w in [1, 2, 4, 8] {
                let mut last: Option<(i32, i32)> = None;
                let mut dry = Vec::new();
                for pair in line.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                    let steps = (len * 4.0).ceil() as i32;
                    for k in 0..=steps {
                        let t = f64::from(k) / f64::from(steps.max(1));
                        let (x, z) = (
                            (a[0] + (b[0] - a[0]) * t).round() as i32,
                            (a[1] + (b[1] - a[1]) * t).round() as i32,
                        );
                        if !(cx - 380..cx + 380).contains(&x) || !(cz - 380..cz + 380).contains(&z)
                        {
                            continue;
                        }
                        let cell = (x.div_euclid(w) * w, z.div_euclid(w) * w);
                        if last == Some(cell) {
                            continue;
                        }
                        if let Some(l) = last {
                            let (dx, dz) = ((cell.0 - l.0).abs(), (cell.1 - l.1).abs());
                            assert!(
                                dx <= w && dz <= w,
                                "{name}: w {w}: a jump from {l:?} to {cell:?}"
                            );
                            if dx == w && dz == w {
                                // Through a corner: one of the two cells that
                                // touch both by a side must be a river's too.
                                let wet = |c: (i32, i32)| {
                                    let (top, water) =
                                        tile.cell_top_and_water_sampled(c.0, c.1, w, w);
                                    water.is_some_and(|y| y > top)
                                };
                                assert!(
                                    wet((l.0, cell.1)) || wet((cell.0, l.1)),
                                    "{name}: w {w}: cells {l:?} and {cell:?} touch by a corner only"
                                );
                            }
                        }
                        last = Some(cell);
                        let (top, water) = tile.cell_top_and_water_sampled(cell.0, cell.1, w, w);
                        if !water.is_some_and(|y| y > top) {
                            dry.push(cell);
                        }
                    }
                }
                assert!(
                    dry.is_empty(),
                    "{name}: w {w}: {} cells of the line show no water, e.g. {:?}",
                    dry.len(),
                    &dry[..dry.len().min(3)]
                );
            }
        }
    }

    /// **Under a river's water a coarse cell wears the bed** (decision 7's
    /// seabed, and a river's bed at level 0): round a river 4 or more across,
    /// every cell of 2, 4 and 8 columns that is a river's shows soil on top,
    /// or a pit's floor, whichever of its columns the top picks. With the
    /// top's wetness taken from the picked column, a bank column showed its
    /// grass under the water; with the sea's alone, every such cell did.
    #[test]
    fn a_rivers_coarse_cell_wears_its_bed_under_its_water() {
        let blocks = test_blocks();
        for (name, gen) in worlds() {
            let Some(line) = places::wide_river(&gen, 2.0, 12) else {
                eprintln!("{name}: no river 4 across within reach: not checked");
                continue;
            };
            let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
            let tile = gen.tiled([cx - 200, cz - 200], [cx + 200, cz + 200]);
            for step in [2, 4, 8] {
                let (mut cells, mut bank_picked, mut grass) = (0, 0, Vec::new());
                'cells: for k in 0..(320 / step) * (320 / step) {
                    let (x, z) = (
                        (cx - 160).div_euclid(step) * step + k % (320 / step) * step,
                        (cz - 160).div_euclid(step) * step + k / (320 / step) * step,
                    );
                    if tile.river_cell(x, z, step).is_none() {
                        continue;
                    }
                    // A node with the cell at its corner and its top in the
                    // middle row.
                    let top = gen.cell_top(x, z, step);
                    let node = gen.generate([x, top - 8 * step, z], step, blocks);
                    let block = node.get(0, 8, 0);
                    if !blocks.is_solid(block) {
                        continue; // a cave took the top
                    }
                    cells += 1;
                    let dry = (0..step * step)
                        .any(|c| gen.ground_at(x + c % step, z + c / step).water.is_none());
                    bank_picked += dry as u32;
                    if block != blocks.soil && !gen.a_pit_under_shows(x, z, step, block, blocks) {
                        grass.push((x, z));
                    }
                    if cells >= 60 {
                        break 'cells;
                    }
                }
                println!(
                    "{name}: step {step}: {cells} river cells, {bank_picked} with a dry column"
                );
                assert!(cells >= 20, "{name}: step {step}: only {cells} river cells");
                assert!(
                    grass.is_empty(),
                    "{name}: step {step}: {} of {cells} river cells wear no bed on top, e.g. {:?}",
                    grass.len(),
                    &grass[..grass.len().min(3)]
                );
            }
        }
    }

    /// The columns round the line of a river (a wide one where the world has it,
    /// else the nearest): every column within 8 blocks of a point of its line, over
    /// a tile of the generator that covers them.
    fn columns_by_a_river(gen: &WorldGen) -> (WorldGen, Vec<(i32, i32)>) {
        let line = places::wide_river(gen, 1.0, 12)
            .or_else(|| places::wide_river(gen, 0.0, 12))
            .expect("a river by rule");
        let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
        let tile = gen.tiled([cx - 250, cz - 250], [cx + 250, cz + 250]);
        let mut cols = std::collections::BTreeSet::new();
        for p in &line {
            let (px, pz) = (p[0] as i32, p[1] as i32);
            if (px - cx).abs() > 230 || (pz - cz).abs() > 230 {
                continue;
            }
            for dz in -8..=8 {
                for dx in -8..=8 {
                    cols.insert((px + dx, pz + dz));
                }
            }
        }
        (tile, cols.into_iter().collect())
    }

    /// No trunk stands on a column under water or in a river's dry bed
    /// (issue #354): over every tree the hash places in the chunks by a river.
    #[test]
    fn no_trunk_stands_in_a_river_or_its_bed() {
        let blocks = tree_blocks();
        for (name, gen) in worlds() {
            let (tile, cols) = columns_by_a_river(&gen);
            let chunks: std::collections::BTreeSet<_> = cols
                .iter()
                .map(|&(x, z)| (x.div_euclid(16), z.div_euclid(16)))
                .collect();
            let (mut trees, mut wet_columns) = (0, 0);
            for (cx, cz) in chunks {
                for t in tile.trees_near(cx, cz, blocks).iter() {
                    trees += 1;
                    let g = tile.ground_at(t.x, t.z);
                    assert!(
                        !g.in_a_river(),
                        "{name}: a trunk at ({}, {}) in a river",
                        t.x,
                        t.z
                    );
                }
            }
            for &(x, z) in &cols {
                wet_columns += tile.ground_at(x, z).water.is_some() as u32;
            }
            eprintln!("{name}: {trees} trees, {wet_columns} wet columns checked");
            assert!(wet_columns > 0, "{name}: no wet column by the river");
        }
    }

    /// **No cave opens into a river, its bed or the column beside it** (issue
    /// #354 decision 8): from the bed down `RIVER_SEAL` blocks every block of a
    /// river column, and of a column with a river column beside it, is ground.
    #[test]
    fn no_cave_opens_into_a_river_or_beside_it() {
        for (name, gen) in worlds() {
            let (tile, cols) = columns_by_a_river(&gen);
            let mut checked = 0;
            for &(x, z) in &cols {
                let g = tile.ground_at(x, z);
                let near_river = g.flow != 0
                    || GROUND_DIRECTIONS
                        .iter()
                        .any(|d| tile.ground_at(x + d[0], z + d[1]).flow != 0);
                if !near_river {
                    continue;
                }
                for y in g.surface - RIVER_SEAL + 1..=g.surface {
                    checked += 1;
                    assert!(
                        tile.is_solid(x, y, z),
                        "{name}: a cave at ({x}, {y}, {z}) by a river"
                    );
                }
            }
            assert!(checked > 100, "{name}: only {checked} blocks checked");
        }
    }

    /// **No land beside a river is lower than its water** (`PHASE3_ARCHITECTURE.md`
    /// §12.11, issue #354 decision 13): every column within the bank's reach
    /// ([`river_ground::LIFT_REACH`]) of a wet river's edge, off the water, has its
    /// surface block at least at the block of that river's water at the nearest
    /// point. (Beyond the reach the land may fall away as far as it likes: the bank
    /// holds the water. A first run at 28 blocks found two columns 10.1 and 10.3
    /// blocks out, behind a bank that held, and that was the test being too wide,
    /// not the ground.) The prototype found one bank in 10,195 that was not; this runs on the engine's own columns over the real
    /// lines of three seeds (and the rock world), the nearest river of each.
    #[test]
    fn no_land_beside_a_river_is_lower_than_its_water() {
        use super::hydro::{Hydro, Near};
        let mut gens = worlds();
        gens.push(("seed 1000", WorldGen::new(1000)));
        gens.push(("seed 3000", WorldGen::new(3000)));
        let mut total = 0u32;
        for (name, gen) in gens {
            let Some(line) = places::wide_river(&gen, 0.5, 12) else {
                eprintln!("{name}: no river by rule: not checked");
                continue;
            };
            let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
            let (lo, hi) = ([cx - 100, cz - 100], [cx + 100, cz + 100]);
            let tile = gen.tiled(lo, hi);
            let hydro = Hydro::new(gen.maps().clone());
            let mut near = Near::default();
            hydro.near_area(
                [f64::from(lo[0]) - 40.0, f64::from(lo[1]) - 40.0],
                [f64::from(hi[0]) + 40.0, f64::from(hi[1]) + 40.0],
                0,
                &mut near,
            );
            let mut segs = Vec::new();
            for (_, pts) in near.pieces() {
                for w in pts.windows(2) {
                    if w[1].state == 1 {
                        segs.push((w[0], w[1]));
                    }
                }
            }
            let (mut checked, mut bad) = (0u32, Vec::new());
            for z in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let g = tile.ground_at(x, z);
                    if g.water.is_some() {
                        continue;
                    }
                    // The nearest wet segment by the distance beyond its edge.
                    let mut best: Option<(f64, f64)> = None;
                    for (p0, p1) in &segs {
                        let (dx, dz) = (p1.x - p0.x, p1.z - p0.z);
                        let l2 = dx * dx + dz * dz;
                        let t = if l2 > 0.0 {
                            (((f64::from(x) - p0.x) * dx + (f64::from(z) - p0.z) * dz) / l2)
                                .clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let (px, pz) = (p0.x + t * dx - f64::from(x), p0.z + t * dz - f64::from(z));
                        let q = (px * px + pz * pz).sqrt() - f64::from(p1.half_width);
                        let level = (f64::from(p0.bed) + t * f64::from(p1.bed - p0.bed)) / 256.0;
                        if best.is_none_or(|(bq, _)| q < bq) {
                            best = Some((q, level));
                        }
                    }
                    let Some((q, level)) = best else { continue };
                    if q <= 0.0 || q > river_ground::LIFT_REACH {
                        continue;
                    }
                    checked += 1;
                    if g.surface < SEA_LEVEL + level.floor() as i32 {
                        bad.push((x, z, g.surface - SEA_LEVEL, level, q));
                    }
                }
            }
            eprintln!(
                "{name}: {checked} bank columns checked, {} lower than their water",
                bad.len()
            );
            assert!(
                bad.is_empty(),
                "{name}: {} of {checked} banks lower than their water, e.g. {:?}",
                bad.len(),
                &bad[..bad.len().min(4)]
            );
            total += checked;
        }
        assert!(total > 1000, "only {total} bank columns checked");
    }

    /// The far quads up to 16 wide read the one carved ground: a patch of
    /// `lod(q)` gives the column record of the voxels, water included, bit for
    /// bit, by a river (issue #354 decision 16).
    #[test]
    fn a_far_quad_up_to_16_is_the_column_beside_a_river() {
        for (name, gen) in worlds() {
            let (x, z) = places::river(&gen, 40.0).expect("a river by rule");
            let (x0, z0) = (x.div_euclid(32) * 32, z.div_euclid(32) * 32);
            let mut wet = 0;
            for q in [1, 2, 4, 8, 16] {
                let lod = gen.lod(q, [x0, z0], [x0 + 63, z0 + 63]);
                for dz in 0..64 {
                    for dx in 0..64 {
                        let (a, b) = (lod.column(x0 + dx, z0 + dz), gen.column(x0 + dx, z0 + dz));
                        assert_eq!(a, b, "{name}: q {q} ({dx}, {dz})");
                        wet += b.water_top.is_some() as u32;
                    }
                }
            }
            eprintln!("{name}: {wet} wet columns read");
        }
    }

    /// The seal's decision, on its own (a cave cell cannot be asked for by hand):
    /// under a wet column, and under a dry one beside it, the cells from the bed
    /// down `RIVER_SEAL` blocks stay ground; deeper ones, and any beside no river,
    /// are the cave's.
    #[test]
    fn a_cave_cell_by_a_river_is_sealed_to_the_depth_and_no_further() {
        for (name, gen) in worlds() {
            let (tile, _) = columns_by_a_river(&gen);
            let wet = Ground::dry_or_sea(80, Some(80), 3);
            let dry = Ground::dry_or_sea(82, None, 0);
            let none = |_: usize| dry;
            let by = |d: usize| if d == 1 { wet } else { dry };
            for y in 80 - RIVER_SEAL + 1..=80 {
                assert!(
                    tile.sealed_by_a_river(y, wet, &none),
                    "{name}: under the water, y {y}"
                );
            }
            assert!(
                !tile.sealed_by_a_river(80 - RIVER_SEAL, wet, &none),
                "{name}: too deep"
            );
            for y in 82 - RIVER_SEAL + 1..=82 {
                assert!(
                    tile.sealed_by_a_river(y, dry, &by),
                    "{name}: beside a river, y {y}"
                );
                assert!(
                    !tile.sealed_by_a_river(y, dry, &none),
                    "{name}: beside none, y {y}"
                );
            }
        }
    }

    /// No tree grows on a column under river water or in its dry bed, **and the
    /// same column would grow one were it not for the river** (so that the test
    /// can tell): over the columns by a river.
    #[test]
    fn a_tree_is_refused_on_a_river_column_that_would_otherwise_bear_one() {
        let blocks = tree_blocks();
        let oak = blocks.oak.expect("oak");
        for (name, gen) in worlds() {
            let (tile, cols) = columns_by_a_river(&gen);
            let mut would = 0;
            for &(x, z) in &cols {
                let g = tile.ground_at(x, z);
                if !g.in_a_river() {
                    continue;
                }
                assert!(
                    !tile.tree_may_grow(x, z, g.surface, false, blocks),
                    "{name}: ({x}, {z})"
                );
                let top = tile.material_at(x, g.surface, z, g.surface, g.cover, false, blocks);
                would += oak.grows_on.holds(top) as u32;
            }
            assert!(would > 0, "{name}: no river column that could bear a tree");
        }
    }

    /// The columns of a river's area the same from a far patch's wide area (no memo)
    /// as from a tile's (the memo), and the wide area keeps no slots.
    #[test]
    fn a_far_patchs_area_gives_the_tiles_columns_with_no_memo() {
        use super::hydro::Near;
        for (name, gen) in worlds() {
            let Some(line) = places::wide_river(&gen, 0.5, 12) else {
                continue;
            };
            let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
            let mut near = Near::default();
            let small = river_ground::Rivers::over(
                gen.maps(),
                &mut near,
                [cx - 60, cz - 60],
                [cx + 60, cz + 60],
                f64::MAX,
            );
            let wide = river_ground::Rivers::over(
                gen.maps(),
                &mut near,
                [cx - 512, cz - 512],
                [cx + 511, cz + 511],
                f64::MAX,
            );
            assert!(small.memo_len() > 0, "{name}: a tile keeps its columns");
            assert_eq!(wide.memo_len(), 0, "{name}: a 1,024-wide area keeps none");
            let mut wet = 0;
            for z in cz - 60..=cz + 60 {
                for x in cx - 60..=cx + 60 {
                    let plane = gen.maps().ground(x, z);
                    let (a, b) = (small.column(x, z, plane), wide.column(x, z, plane));
                    assert_eq!(a, b, "{name}: ({x}, {z})");
                    wet += a.is_some_and(|c| c.water.is_some()) as u32;
                }
            }
            assert!(wet > 0, "{name}: no water in the area");
        }
    }

    /// The short list of a 32-block cell's segments gives a river's cell as the walk
    /// over the whole reach does, at 2, 4, 8 and 16 wide.
    #[test]
    fn a_rivers_cell_from_the_cells_own_list_is_the_one_from_the_whole_reach() {
        use super::hydro::Near;
        for (name, gen) in worlds() {
            let Some(line) = places::wide_river(&gen, 1.0, 12) else {
                continue;
            };
            let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
            let mut near = Near::default();
            let rivers = river_ground::Rivers::over(
                gen.maps(),
                &mut near,
                [cx - 128, cz - 128],
                [cx + 127, cz + 127],
                f64::MAX,
            );
            for w in [2, 4, 8, 16] {
                let mut wet = 0;
                for z in (cz - 96..cz + 96).step_by(w as usize) {
                    for x in (cx - 96..cx + 96).step_by(w as usize) {
                        let (x, z) = (x.div_euclid(w) * w, z.div_euclid(w) * w);
                        let (a, b) = (
                            rivers.wet_cell(x, z, w),
                            rivers.wet_cell_by_the_whole_reach(x, z, w),
                        );
                        assert_eq!(a, b, "{name}: w {w} at ({x}, {z})");
                        wet += a.is_some() as u32;
                    }
                }
                eprintln!("{name}: w {w}: {wet} river cells compared");
                if w <= 4 {
                    assert!(wet > 0, "{name}: w {w}: no river cell to compare");
                }
            }
        }
    }

    /// The rivers over the square `half` either side of the start of the river a
    /// world's rule finds, and its plane there.
    fn rivers_round_a_river(gen: &WorldGen, half: i32) -> (river_ground::Rivers, [i32; 2]) {
        use super::hydro::Near;
        let line = places::wide_river(gen, 0.5, 12).expect("a river by rule");
        let (cx, cz) = (line[0][0] as i32, line[0][1] as i32);
        let mut near = Near::default();
        let rivers = river_ground::Rivers::over(
            gen.maps(),
            &mut near,
            [cx - half, cz - half],
            [cx + half, cz + half],
            f64::MAX,
        );
        (rivers, [cx, cz])
    }

    /// **A chunk among the lines of a mountain works out few climbs and few folds of the rock**
    /// (#357): of the hundreds of lines in reach of a point only those that can pull it
    /// lowest, and the folds once for each corner of a cell of 16 blocks. Going through every
    /// line and folding the rock for every column, a chunk column cost four times what it did
    /// without the rock. Here 4,078 climbs at most, a column's own up to five among them, and
    /// 20 folds; with a bound that held for the softest layer it was 48,372 climbs.
    #[test]
    fn a_chunk_in_the_mountains_works_out_few_climbs_and_folds() {
        use super::{map::steepness::FOLDS, river_ground::CLIMBS};
        let blocks = test_blocks();
        let gen = WorldGen::new(1000);
        let mut most = (0, 0);
        // The dearest of 160 places tried, and four more of a range near it.
        for (x, z) in [
            (-6944, -2432),
            (-6912, -2432),
            (-6944, -2336),
            (-7040, -2432),
            (-6800, -2400),
        ] {
            let y = gen.surface_height(x + 8, z + 8).div_euclid(16) * 16;
            // The ground's own fits are made with the first, once for all jobs.
            gen.generate([x, y, z], 1, blocks);
            let before = (CLIMBS.get(), FOLDS.get());
            gen.generate([x, y, z], 1, blocks);
            let (climbs, folds) = (CLIMBS.get() - before.0, FOLDS.get() - before.1);
            eprintln!("chunk {x} {y} {z}: {climbs} climbs, {folds} folds");
            most = (climbs.max(most.0), folds.max(most.1));
        }
        assert!(most.0 > 300, "no lines there: {most:?}");
        // (25 folds: the corners of the cells a chunk and its edge stand in.)
        assert!(most.0 <= 6_000 && most.1 <= 25, "{most:?}");
    }

    /// **The winner at a lattice point is the full search's, to the bit**: the pruned
    /// search (start from the last winner, the segments in the order of the least
    /// they can give, a segment out of reach passed) names the segment going through
    /// every one of the cell's list names, and so every column comes out the same
    /// whichever way its corners were found. Both worlds, every third column of a
    /// river's area.
    #[test]
    fn the_winner_at_a_lattice_point_is_the_full_one_to_the_bit() {
        use river_ground::How;
        for (name, gen) in worlds() {
            let (rivers, [cx, cz]) = rivers_round_a_river(&gen, 100);
            let mut wet = 0;
            for z in (cz - 100..=cz + 100).step_by(3) {
                for x in (cx - 100..=cx + 100).step_by(3) {
                    let plane = gen.maps().ground(x, z);
                    let (a, b) = (
                        rivers.column_by(x, z, plane, How::Winners),
                        rivers.column_by(x, z, plane, How::FullWinners),
                    );
                    assert_eq!(a, b, "{name}: ({x}, {z})");
                    wet += a.is_some_and(|c| c.water.is_some()) as u32;
                }
            }
            assert!(wet > 10, "{name}: only {wet} wet columns");
        }
    }

    /// What the lattice changes: the ground of a column pulled by the winners at its
    /// square's corners against the one pulled by every segment in reach, over
    /// columns within 300 blocks of a line, both worlds. Printed, and held to what
    /// the lead allowed: under 1% differ, none by more than 1.5 blocks.
    #[test]
    fn the_lattice_changes_the_ground_by_little() {
        use river_ground::How;
        for (name, gen) in worlds() {
            // (200,000 columns on the game's world; the rock world's climb goes
            // through its layers a segment at a time, so a fifth of that.)
            let half = if name == "game" { 225 } else { 100 };
            let (rivers, [cx, cz]) = rivers_round_a_river(&gen, half);
            let (mut n, mut differ, mut worst, mut sum) = (0u32, 0u32, 0.0f64, 0.0f64);
            let (mut by_block, mut by_tenth) = (0u32, 0u32);
            for z in cz - half..=cz + half {
                for x in cx - half..=cx + half {
                    let plane = gen.maps().ground(x, z);
                    let (a, b) = (
                        rivers.ground_by(x, z, plane, How::Winners),
                        rivers.ground_by(x, z, plane, How::AllSegments),
                    );
                    n += 1;
                    let d = (a - b).abs();
                    by_block += (a.floor() != b.floor()) as u32;
                    by_tenth += (d > 0.1) as u32;
                    if d > 0.0 {
                        differ += 1;
                        sum += d;
                        worst = worst.max(d);
                    }
                }
            }
            eprintln!(
                "{name}: {n} columns, {differ} differ at all ({:.3}%), {by_tenth} by over a tenth of a block ({:.3}%), {by_block} in the surface block ({:.3}%), the largest {worst:.3} blocks, the mean of those {:.4}",
                100.0 * f64::from(differ) / f64::from(n),
                100.0 * f64::from(by_tenth) / f64::from(n),
                100.0 * f64::from(by_block) / f64::from(n),
                sum / f64::from(differ.max(1)),
            );
            assert!(
                f64::from(by_block) < 0.01 * f64::from(n),
                "{name}: {by_block} of {n} differ in the surface block"
            );
            assert!(worst <= 1.5, "{name}: one differs by {worst}");
        }
    }

    #[test]
    fn ground_layer_is_the_depth_rule() {
        assert_eq!(WorldGen::ground_layer(-3), GroundLayer::Surface);
        assert_eq!(WorldGen::ground_layer(0), GroundLayer::Surface);
        for depth in 1..=SOIL_DEPTH {
            assert_eq!(WorldGen::ground_layer(depth), GroundLayer::Soil, "{depth}");
        }
        assert_eq!(WorldGen::ground_layer(SOIL_DEPTH + 1), GroundLayer::Stone);
        assert_eq!(WorldGen::ground_layer(500), GroundLayer::Stone);
    }

    /// A cell's top worked out the long way, from every column of the nine
    /// cells around it: `(top, mean, highest, holds a summit)`. The test's
    /// own arithmetic, sharing nothing with `top_over` but the rounding.
    fn top_by_hand(
        height: &dyn Fn(i32, i32) -> i32,
        x0: i32,
        z0: i32,
        w: i32,
    ) -> (i32, i32, i32, bool) {
        let own: Vec<i32> = (0..w * w).map(|k| height(x0 + k % w, z0 + k / w)).collect();
        let sum: i64 = own.iter().map(|&h| h as i64).sum();
        let mean = div_round_half_even(sum, (w * w) as i64) as i32;
        let highest = *own.iter().max().unwrap();
        // The first highest column of the 3w x 3w square, z then x.
        let mut first = (i32::MIN, 0, 0);
        for z in z0 - w..z0 + 2 * w {
            for x in x0 - w..x0 + 2 * w {
                let h = height(x, z);
                if h > first.0 {
                    first = (h, x, z);
                }
            }
        }
        let summit = (x0..x0 + w).contains(&first.1) && (z0..z0 + w).contains(&first.2);
        // A summit's top: the highest mean of the four half-width cells.
        let half = (w / 2).max(1);
        let best_half = (0..4)
            .filter_map(|q| {
                let (qx, qz) = (x0 + q % 2 * half, z0 + q / 2 * half);
                (qx < x0 + w && qz < z0 + w).then(|| {
                    let sum: i64 = (0..half * half)
                        .map(|k| height(qx + k % half, qz + k / half) as i64)
                        .sum();
                    div_round_half_even(sum, (half * half) as i64) as i32
                })
            })
            .max()
            .unwrap();
        (if summit { best_half } else { mean }, mean, highest, summit)
    }

    #[test]
    fn a_half_rounds_to_the_even_block() {
        for (a, b, want) in [
            (1, 2, 0),
            (3, 2, 2),
            (5, 2, 2),
            (-1, 2, 0),
            (-3, 2, -2),
            (1, 4, 0),
            (3, 4, 1),
            (-3, 4, -1),
            (6, 4, 2),
            (10, 4, 2),
            (7, 1, 7),
            (-7, 1, -7),
        ] {
            assert_eq!(div_round_half_even(a, b), want, "{a} / {b}");
        }
    }

    /// Level 0 is the same function, not a special case; and a cell's top is
    /// the mean of its columns' tops -- or, where it holds a summit, the
    /// highest mean of its four half-width cells -- found here by looking
    /// at every column of the nine cells around it. Both kinds must turn
    /// up, and a summit must stand above its own mean somewhere, or the
    /// test could not tell the rule from either half of it.
    ///
    /// **A column's top is what the sky sees of it** ([`WorldGen::column_top`]:
    /// under a pit, the floor), and cells that a pit sinks must turn up
    /// too: the same rule over the surfaces -- what was built until §9.9 --
    /// is red here on every one of them.
    #[test]
    fn a_cells_top_is_its_columns_mean_and_its_summit() {
        let (mut summits, mut lifted, mut means, mut under, mut sunk) = (0, 0, 0, 0, 0);
        for (_, gen) in worlds() {
            let height = |x: i32, z: i32| gen.column_top(x, z);
            let surface = |x: i32, z: i32| gen.surface_height(x, z);
            for (ox, oz) in ground_corners(&gen) {
                assert_eq!(gen.cell_top(ox, oz, 1), gen.column_top(ox, oz));
                for w in [2, 4, 8, 16] {
                    for cz in -4..4 {
                        for cx in -4..4 {
                            let (x0, z0) = (ox + cx * w, oz + cz * w);
                            let (top, mean, highest, summit) = top_by_hand(&height, x0, z0, w);
                            assert_eq!(gen.cell_top(x0, z0, w), top, "w {w} at ({x0}, {z0})");
                            sunk += (top < top_by_hand(&surface, x0, z0, w).0) as u32;
                            if summit {
                                summits += 1;
                                lifted += (highest > mean) as u32;
                            } else {
                                means += 1;
                                under += (mean < highest) as u32;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            summits >= 20 && lifted >= 10 && means >= 500 && under >= 200 && sunk >= 40,
            "{summits} summits ({lifted} above their mean), {means} means ({under} under their highest column), {sunk} cells a pit sinks"
        );
    }

    /// **A pit sinks a coarse cell by the share of its columns that are pit
    /// times their depth** (`docs/PHASE3_ARCHITECTURE.md` §9.9): a pit four
    /// columns square and twenty deep, in level ground. The cells that are
    /// all pit stand at its floor; a cell a quarter pit stands five blocks
    /// down; one a sixteenth pit, one block (1.25, rounded); and the cells
    /// beside it stay where the ground is. The air drawn over the pit is
    /// level 0's 320 blocks at every width, to the rounding (256 at width
    /// 16, whose block and a quarter is drawn as one). With the mean of the
    /// surfaces every cell stood at 64 and the pit was not there.
    #[test]
    fn a_cell_over_a_pit_sinks_by_its_share_of_the_depth() {
        const GROUND: i32 = 64;
        const DEEP: i32 = 20;
        let pit = |x: i32, z: i32| (32..36).contains(&x) && (48..52).contains(&z);
        let top = |x: i32, z: i32| GROUND - DEEP * pit(x, z) as i32;
        for (w, want, want_air) in [
            (1, 44, 320),
            (2, 44, 320),
            (4, 44, 320),
            (8, 59, 320),
            (16, 63, 256),
        ] {
            assert_eq!(
                WorldGen::top_over(&top, 32, 48, w, w),
                want,
                "the cell {w} wide at the pit's corner"
            );
            // Every cell around, and the air over all of them.
            let mut air = 0;
            for cz in -3..4 {
                for cx in -3..4 {
                    let (x0, z0) = (32 + cx * w, 48 + cz * w);
                    let drawn = WorldGen::top_over(&top, x0, z0, w, w);
                    let holds_pit = (0..w * w).any(|k| pit(x0 + k % w, z0 + k / w));
                    assert_eq!(
                        drawn < GROUND,
                        holds_pit,
                        "w {w}: the cell at ({x0}, {z0}) stands at {drawn}"
                    );
                    air += (GROUND - drawn) * w * w;
                }
            }
            assert_eq!(air, want_air, "w {w}: the air over the pit");
        }
        // A pit that straddles cells: each sinks by its own share.
        let pit = |x: i32, z: i32| (35..39).contains(&x) && (50..54).contains(&z);
        let top = |x: i32, z: i32| GROUND - DEEP * pit(x, z) as i32;
        for w in [2, 4, 8] {
            for cz in -2..3 {
                for cx in -2..3 {
                    let (x0, z0) = (32 + cx * w, 48 + cz * w);
                    let pits = (0..w * w).filter(|k| pit(x0 + k % w, z0 + k / w)).count() as i64;
                    assert_eq!(
                        WorldGen::top_over(&top, x0, z0, w, w) as i64,
                        GROUND as i64 - div_round_half_even(pits * DEEP as i64, (w * w) as i64),
                        "w {w}: the cell at ({x0}, {z0}), {pits} of its columns pit"
                    );
                }
            }
        }
    }

    /// **A lone high column raises no tower.** On level ground one column
    /// stands 32 blocks proud. Level 1 keeps it (its half-width cells are
    /// single columns); every coarser cell that holds it stands at the mean
    /// of its half-width cell, so the column counts for a quarter, a
    /// sixteenth, a sixty-fourth of its height at widths 4, 8 and 16 --
    /// wherever in the cell it stands. Under the highest column (#432's
    /// rule) the cell stood all 32 blocks up at every width: a tower `w`
    /// blocks wide where level 0 has a needle one block wide.
    #[test]
    fn a_lone_high_column_raises_no_tower() {
        const GROUND: i32 = 64;
        const PROUD: i32 = 32;
        for w in [2, 4, 8, 16] {
            let half = (w / 2) as i64;
            let want = div_round_half_even(GROUND as i64 * half * half + PROUD as i64, half * half);
            for (dx, dz) in [(0, 0), (w - 1, w - 1), (w / 2, w / 2 - 1), (0, w - 1)] {
                let (px, pz) = (3 * w + dx, 5 * w + dz);
                let height = |x: i32, z: i32| GROUND + PROUD * ((x, z) == (px, pz)) as i32;
                let (x0, z0) = (3 * w, 5 * w);
                let top = WorldGen::top_over(&height, x0, z0, w, w);
                assert_eq!(
                    top as i64, want,
                    "w {w}: the column {PROUD} proud at ({dx}, {dz}) in the cell"
                );
                for (nx, nz) in [(x0 - w, z0), (x0 + w, z0), (x0, z0 - w), (x0, z0 + w)] {
                    assert_eq!(WorldGen::top_over(&height, nx, nz, w, w), GROUND);
                }
            }
        }
    }

    /// **The game draws by the mean** ([`TOP_RULE`], issue #423): the max is
    /// a measurement build's (`top-rule-max`), and turning it on by default
    /// is the owner's decision, not a manifest's.
    ///
    /// A `top-rule-max` build fails this, as it fails every test that pins
    /// the mean: it is a measurement build, and it says so.
    #[test]
    fn the_game_draws_coarse_tops_by_the_mean() {
        assert_eq!(TOP_RULE, TopRule::Mean);
        let height = |x: i32, z: i32| 64 + 8 * ((x, z) == (1, 1)) as i32;
        // One column of sixteen 8 proud, a summit: the mean of its
        // half-width cell holds 66, the max would hold 72.
        assert_eq!(WorldGen::top_over(&height, 0, 0, 4, 4), 66);
        assert_eq!(WorldGen::top_over_by(TopRule::Max, &height, 0, 0, 4, 4), 72);
    }

    /// **The switch reaches every cell's top**: `cell_top` and
    /// `cell_top_sampled` are the rule this build draws by, over cells of
    /// the owner's mountain where the two rules differ. The default build is
    /// held to the mean here, a `top-rule-max` build to the max -- run it
    /// as `cargo test -p cubara-world --features top-rule-max
    /// the_switch_reaches`.
    #[test]
    fn the_switch_reaches_every_cell_top() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let column = |x: i32, z: i32| gen.column_top(x, z);
        let mut differ = 0;
        // Round the mountain found by rule (`places::mountain`): for each
        // width, the first cell of the lattice outward from it where the two
        // rules differ -- a cell holding columns of different heights.
        let (mx, mz) = places::mountain(&gen);
        for w in [8, 4, 2, 16, 8] {
            let differs = |&(dx, dz): &(i32, i32)| {
                let (x0, z0) = ((mx + dx).div_euclid(w) * w, (mz + dz).div_euclid(w) * w);
                let by = |rule| WorldGen::top_over_by(rule, &column, x0, z0, w, w);
                by(TopRule::Max) != by(TopRule::Mean)
            };
            let (dx, dz) = places::rings(w, 40)
                .find(differs)
                .expect("a cell where the two rules differ");
            let (x0, z0) = ((mx + dx).div_euclid(w) * w, (mz + dz).div_euclid(w) * w);
            let by = |rule, n| WorldGen::top_over_by(rule, &column, x0, z0, w, n);
            assert_eq!(
                gen.cell_top(x0, z0, w),
                by(TOP_RULE, w),
                "({x0}, {z0}), {w}"
            );
            assert_eq!(
                gen.cell_top_sampled(x0, z0, w, 4),
                by(TOP_RULE, 4),
                "({x0}, {z0}), {w}, 4 x 4"
            );
            differ += (by(TopRule::Max, w) != by(TopRule::Mean, w)) as usize;
        }
        assert!(
            differ >= 4,
            "the two rules agree on {} of 5 cells: nothing is held",
            5 - differ
        );
    }

    #[test]
    fn a_cells_envelope_stands_over_every_finer_level_at_every_factor() {
        // **What a node drawn late rises to is never under anything finer**
        // (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): over cells of
        // every coarse width on the default world -- drawn by a printed seed
        // round spawn's hills, #432's steep mountain and the owner's
        // mountain, and the cells that hold the owner's peak, whose summit
        // rule lifts them -- a cell's envelope stands at or above every
        // column's top under it, and so at or above every finer level's top
        // over each column, at every factor of the morph that moves that
        // level toward the next: both are a mean of columns of the cell, or
        // the mean of one of its halves. A tree stands on the top of its
        // trunk's column at every level, so it is held by the same bound.
        // Goes red with the envelope taken by the mean, the rule the coarse
        // levels are drawn by.
        //
        // **And its floor under them** (`cell_floor`, the envelope's
        // mirror): the lowest column of the cell, which nothing finer
        // stands under at any factor -- how far down a late node's tree is
        // swept. Goes red with the floor taken by the mean.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let mut tops: std::collections::HashMap<(i32, i32, i32), i32> = Default::default();
        let mut top = |x: i32, z: i32, w: i32| {
            let (x0, z0) = (x.div_euclid(w) * w, z.div_euclid(w) * w);
            *tops
                .entry((x0, z0, w))
                .or_insert_with(|| gen.cell_top(x0, z0, w))
        };
        let mut seed = 0x0423_e17e_u64;
        let mut next = |n: i32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n as u64) as i32
        };
        let mut cells: Vec<(i32, i32)> = Vec::new();
        for (px, pz) in [(0, 0), (336 * 16, 213 * 16), (-3072, -3232)] {
            for _ in 0..24 {
                cells.push((px + next(512) - 256, pz + next(512) - 256));
            }
        }
        // The owner's peak (§9.15).
        cells.push((-3069, -3236));
        let (mut checked, mut above, mut below) = (0u64, 0u64, 0u64);
        for (cx, cz) in cells {
            for w in [2, 4, 8] {
                let (x0, z0) = (cx.div_euclid(w) * w, cz.div_euclid(w) * w);
                let envelope = gen.cell_envelope(x0, z0, w);
                let floor = gen.cell_floor(x0, z0, w);
                let (mut highest, mut lowest) = (i32::MIN, i32::MAX);
                for z in z0..z0 + w {
                    for x in x0..x0 + w {
                        highest = highest.max(gen.column_top(x, z));
                        lowest = lowest.min(gen.column_top(x, z));
                        let mut finer = 1;
                        while finer < w {
                            let (own, parent) = (top(x, z, finer), top(x, z, 2 * finer));
                            for f in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                                let drawn = own as f32 + f * (parent - own) as f32;
                                assert!(
                                    drawn <= envelope as f32,
                                    "column ({x}, {z}): width {finer} at factor {f} draws {drawn}, \
                                     over the width-{w} cell's envelope {envelope}"
                                );
                                assert!(
                                    drawn >= floor as f32,
                                    "column ({x}, {z}): width {finer} at factor {f} draws {drawn}, \
                                     under the width-{w} cell's floor {floor}"
                                );
                                checked += 1;
                            }
                            above += (own > top(x, z, w)) as u64;
                            below += (own < top(x, z, w)) as u64;
                            finer *= 2;
                        }
                    }
                }
                assert_eq!(
                    envelope, highest,
                    "width {w} at ({x0}, {z0}): its highest column"
                );
                assert_eq!(
                    floor, lowest,
                    "width {w} at ({x0}, {z0}): its lowest column"
                );
            }
        }
        // The case the envelope exists for is common, not a corner: finer
        // tops standing over the coarser cell's.
        assert!(
            above * 10 > checked / 5 && below * 10 > checked / 5,
            "{above} finer tops over their cell and {below} under it, of {}",
            checked / 5
        );
    }

    /// **Under the max rule a cell stands at its highest column**, and so a
    /// coarser cell is never under a finer one it covers: what #423
    /// decision 1 names, and the property a slow machine's late swap needs
    /// to show land rather than sky (a coarse skyline never lower than the
    /// finer one). Over a seeded rough field, at every width up to 16,
    /// against the highest column worked out here; over a sample grid, the
    /// highest sample. Level 0 (`w = 1`) is the column under both rules.
    #[test]
    fn under_the_max_rule_a_cell_stands_at_its_highest_column() {
        let height = |x: i32, z: i32| {
            let h = crate::noise::hash(0x0423_0001, x, 0, z);
            64 + (h % 23) as i32 + ((x + 2 * z).rem_euclid(17))
        };
        for w in [1, 2, 4, 8, 16] {
            for (x0, z0) in [(0, 0), (-3 * w, 5 * w), (40 * w, -7 * w)] {
                let highest = (0..w * w)
                    .map(|k| height(x0 + k % w, z0 + k / w))
                    .max()
                    .expect("a cell covers a column");
                let top = WorldGen::top_over_by(TopRule::Max, &height, x0, z0, w, w);
                assert_eq!(top, highest, "w {w} at ({x0}, {z0})");
                // Never under a finer cell it covers: the whole of a coarse
                // skyline stands at or above the finer one's.
                if w > 1 {
                    let h = w / 2;
                    for (cx, cz) in [(x0, z0), (x0 + h, z0), (x0, z0 + h), (x0 + h, z0 + h)] {
                        let child = WorldGen::top_over_by(TopRule::Max, &height, cx, cz, h, h);
                        assert!(
                            top >= child,
                            "w {w} at ({x0}, {z0}): child at ({cx}, {cz}) is {child}, above {top}"
                        );
                    }
                }
                // Sampled, as a far quad wider than its sample grid is: the
                // highest of the samples the mean would have taken.
                if w >= 8 {
                    let n = 4;
                    let (count, step, lead) = WorldGen::sampling(w, n);
                    let sampled = (0..count * count)
                        .map(|k| {
                            height(
                                x0 + lead + (k % count) * step,
                                z0 + lead + (k / count) * step,
                            )
                        })
                        .max()
                        .expect("samples");
                    assert_eq!(
                        WorldGen::top_over_by(TopRule::Max, &height, x0, z0, w, n),
                        sampled,
                        "w {w}, {n} x {n} samples at ({x0}, {z0})"
                    );
                }
            }
            // Level 0 is the column, under either rule.
            assert_eq!(
                WorldGen::top_over_by(TopRule::Max, &height, 5, 9, 1, 1),
                WorldGen::top_over_by(TopRule::Mean, &height, 5, 9, 1, 1)
            );
        }
    }

    /// The owner's mountain (the default seed's highest peak, at about
    /// (-3072, -3232)), 512 x 512 blocks around it.
    const PEAK_WINDOW: (i32, i32, i32) = (-3328, -3488, 512);

    /// Every cell's top at width `w` over [`PEAK_WINDOW`] and one cell
    /// around it, `z` outer.
    fn peak_window_tops(gen: &WorldGen, w: i32) -> (i32, Vec<i32>) {
        let (x0, z0, side) = PEAK_WINDOW;
        let n = side / w + 2;
        let tops = (0..n * n)
            .map(|k| gen.cell_top(x0 + (k % n - 1) * w, z0 + (k / n - 1) * w, w))
            .collect();
        (n, tops)
    }

    /// **The crests of a coarse mountain grow few towers**: over the owner's
    /// mountain, the cells that stand at least their own width above all
    /// four cells beside them -- a block as tall as it is wide, or taller,
    /// standing alone -- are counted at widths 4 and 8 (levels 2 and 3).
    /// Measured: 6 and 2 (the plain mean: 1 and 0). Under #432's rule, a
    /// summit at its highest column, they were 18 and 12: Gemini's
    /// "pillars and spires along the crests" at level 3.
    ///
    /// **Above the ground beside it, not above a pit beside it**: a cell is
    /// held against what the four beside it draw of the ground with no cave
    /// in it (the rule over the surfaces). A pit sinks the cell it is in
    /// (§9.9), and the cell next to a pit thirty blocks deep stands thirty
    /// blocks over it at level 0 too: that is the pit's wall, not a tower
    /// the level grew. Against the drawn tops the same window counts 6 and
    /// 4, the two more each beside a cell a pit has sunk.
    #[test]
    fn a_coarse_crest_grows_few_towers() {
        /// **Chosen, not derived**: the measured counts with a little room.
        const MOST: [(i32, usize); 2] = [(4, 8), (8, 3)];
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let surface = |x: i32, z: i32| gen.surface_height(x, z);
        let (x0, z0, _) = PEAK_WINDOW;
        for (w, most) in MOST {
            let (n, tops) = peak_window_tops(&gen, w);
            let at = |i: i32, j: i32| tops[(j * n + i) as usize];
            // What the cell `(i, j)` draws of the ground with no cave in it.
            let ground = |i: i32, j: i32| {
                WorldGen::top_over(&surface, x0 + (i - 1) * w, z0 + (j - 1) * w, w, w)
            };
            let towers = (1..n - 1)
                .flat_map(|j| (1..n - 1).map(move |i| (i, j)))
                .filter(|&(i, j)| {
                    let beside = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)];
                    // The drawn tops first: they are at hand.
                    beside.iter().all(|&(a, b)| at(i, j) - at(a, b) >= w)
                        && beside.iter().all(|&(a, b)| at(i, j) - ground(a, b) >= w)
                })
                .count();
            println!("width {w}: {towers} towers");
            assert!(
                towers <= most,
                "width {w}: {towers} cells stand alone at least {w} blocks above all four beside them, allowed {most}"
            );
        }
    }

    /// **The owner's mountain keeps its peak**: the highest top over the
    /// window is level 0's at level 1, at most one block under it at level
    /// 2 and two at level 3 -- and never above it. Measured: 0, -1 and -2;
    /// the plain mean drew -1, -2 and -4, the coarse levels losing the peak
    /// that the summit rule exists to keep.
    #[test]
    fn the_owners_mountain_keeps_its_peak() {
        /// Per width, the most the drawn peak may stand under level 0's.
        /// **Chosen, not derived**: the measured numbers.
        const UNDER: [(i32, i32); 3] = [(2, 0), (4, 1), (8, 2)];
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let (x0, z0, side) = PEAK_WINDOW;
        let level0 = (0..side * side)
            .map(|k| gen.column_top(x0 + k % side, z0 + k / side))
            .max()
            .unwrap();
        for (w, under) in UNDER {
            let (n, tops) = peak_window_tops(&gen, w);
            let drawn = (1..n - 1)
                .flat_map(|j| (1..n - 1).map(move |i| (j * n + i) as usize))
                .map(|k| tops[k])
                .max()
                .unwrap();
            println!("width {w}: peak {drawn}, level 0 {level0}");
            assert!(
                (level0 - under..=level0).contains(&drawn),
                "width {w}: the peak is drawn at {drawn}, level 0's is {level0} (allowed {under} under, none over)"
            );
        }
    }

    /// **A coarse cell stands as much above its columns as below them**:
    /// over the cells that hold no summit, the top minus the columns' mean
    /// comes to nothing, at every width. That is what leaves a swap with no
    /// direction -- the first version of #423 (the highest column) stood
    /// +1.2, +3.5 and +8.0 blocks over a steep slope's mean at widths 2, 4
    /// and 8, and main's mean rounded down stood half a block under.
    #[test]
    fn a_cells_top_leans_neither_up_nor_down() {
        /// **Chosen, not derived**: a twentieth of a block, over some
        /// thousand cells a width (measured: 0.02 at most).
        const LEAN: f64 = 0.05;
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let height = |x: i32, z: i32| gen.column_top(x, z);
        // The default seed's mountains: slopes, where a lean would show.
        let (mx, mz) = (-848, 4832);
        for w in [2, 4, 8] {
            let (mut lean, mut cells) = (0f64, 0u32);
            for cz in 0..256 / w {
                for cx in 0..256 / w {
                    let (x0, z0) = (mx + cx * w, mz + cz * w);
                    let (_, _, _, summit) = top_by_hand(&height, x0, z0, w);
                    if summit {
                        continue;
                    }
                    let sum: i64 = (0..w * w)
                        .map(|k| height(x0 + k % w, z0 + k / w) as i64)
                        .sum();
                    lean += gen.cell_top(x0, z0, w) as f64 - sum as f64 / (w * w) as f64;
                    cells += 1;
                }
            }
            let lean = lean / cells as f64;
            println!("width {w}: {cells} cells, top - mean = {lean:+.4}");
            assert!(cells >= 900, "width {w}: only {cells} cells");
            assert!(
                lean.abs() <= LEAN,
                "width {w}: a cell's top stands {lean:+.3} blocks off its columns' mean"
            );
        }
    }

    /// The sampled top is the exact one once it samples every column; with
    /// fewer it is the rule over its own samples -- `n` to a side, centred in
    /// the cell, the nine cells around sampled alike -- and at one sample it
    /// is the column at the cell's middle.
    #[test]
    fn a_sampled_top_is_exact_at_full_count_and_the_rule_over_its_samples() {
        let mut differs = 0;
        for (_, gen) in worlds() {
            for (ox, oz) in ground_corners(&gen) {
                for w in [4, 8, 16, 32] {
                    let exact = gen.cell_top(ox, oz, w);
                    assert_eq!(gen.cell_top_sampled(ox, oz, w, w), exact);
                    assert_eq!(gen.cell_top_sampled(ox, oz, w, 4 * w), exact);
                    for n in [1, 2, 4] {
                        let sampled = gen.cell_top_sampled(ox, oz, w, n);
                        // The columns it says it visits, and no others: the
                        // sample grid as a height field of its own, `n` wide.
                        let step = w / n.min(w);
                        let lead = (step - 1) / 2;
                        let grid = |a: i32, b: i32| {
                            gen.column_top(ox + lead + a * step, oz + lead + b * step)
                        };
                        let (by_hand, _, _, _) = top_by_hand(&grid, 0, 0, n.min(w));
                        assert_eq!(sampled, by_hand, "w {w} n {n}");
                        if sampled != exact {
                            differs += 1;
                        }
                    }
                }
            }
        }
        assert!(
            differs > 0,
            "no sampled top ever differed from the exact one: nothing was tested"
        );
    }

    /// `ground_faces` against counting level 0's faces block by block, from
    /// `block_at`-free arithmetic on the columns: a column shows its lower
    /// neighbour one face per block its top stands above the neighbour's,
    /// layered by depth below its own surface. **A top is what the sky
    /// sees** (`column`): the walls of a pit are among the faces, stone
    /// under the soil, and its floor's own risers stone from the first row
    /// -- which must turn up here, or the count could be the surfaces'.
    #[test]
    fn ground_faces_are_level_0s_risers() {
        let mut stone = 0.0;
        let (mut pit_walls, mut floor_risers) = (0, 0);
        // On both worlds, a cliff of the rock world's among the corners
        // (`ground_corners`), and on the pictures' land, for the floors of its pits.
        let old = ("old", WorldGen::over_test_land(DEFAULT_TEST_SEED));
        for (_, gen) in worlds().into_iter().chain([old]) {
            for (x0, z0) in ground_corners(&gen) {
                let w = 16;
                let faces = gen.ground_faces(x0, z0, w, w);
                assert_eq!(faces.columns, (w * w) as u32);
                let mut expected = [[0f32; 3]; 4];
                let mut any_step = false;
                for z in z0..z0 + w {
                    for x in x0..x0 + w {
                        let Column {
                            surface,
                            top: h,
                            cover,
                            ..
                        } = gen.column(x, z);
                        for (d, [dx, dz]) in GROUND_DIRECTIONS.into_iter().enumerate() {
                            let beside = gen.column(x + dx, z + dz);
                            for y in (beside.top + 1)..=h {
                                any_step = true;
                                // (The steep side of a sinkhole is bare rock.)
                                let layer = if cover == Cover::Bare {
                                    2
                                } else if y == surface {
                                    0
                                } else if surface - y <= SOIL_DEPTH {
                                    1
                                } else {
                                    2
                                };
                                expected[d][layer] += 1.0;
                                // A face a whole column shows a pit beside it,
                                // under where the neighbour's surface was...
                                pit_walls += (h == surface && y <= beside.surface) as u32;
                                // ...and one a pit's own floor shows.
                                floor_risers += (h < surface) as u32;
                            }
                        }
                    }
                }
                assert_eq!(faces.sides, expected, "at ({x0}, {z0})");
                stone += faces.sides.iter().map(|s| s[2]).sum::<f32>();
                assert!((0.0..=1.0).contains(&faces.top_open));
                for d in 0..4 {
                    assert!((0.0..=1.0).contains(&faces.side_open[d]));
                    let share: f32 = [GroundLayer::Surface, GroundLayer::Soil, GroundLayer::Stone]
                        .iter()
                        .filter_map(|&l| faces.share(d, l))
                        .sum();
                    let area: f32 = faces.sides[d].iter().sum();
                    assert!(area == 0.0 || (share - 1.0).abs() < 1e-5);
                }
                // A step above a top face shades it.
                assert_eq!(any_step, faces.top_open < 1.0, "at ({x0}, {z0})");
                // Sampling every column is the exact count.
                assert_eq!(gen.ground_faces(x0, z0, w, 4 * w), faces);
                // Sampling fewer counts fewer columns, on the sampled grid.
                let sampled = gen.ground_faces(x0, z0, w, 4);
                assert_eq!(sampled.columns, 16);
            }
        }
        assert!(
            stone > 0.0,
            "no cliff in the sample: the stone layer was not tested"
        );
        assert!(
            pit_walls > 50 && floor_risers > 5,
            "{pit_walls} faces of pit walls and {floor_risers} of pit floors: the pits were not tested"
        );
    }

    /// Open ground is fully open, and a riser's foot is not: the openness is
    /// the mesher's corner rule, on a slope whose answer can be worked out
    /// by hand. A column one block under its +x neighbour and level with the
    /// rest has two of its top's four corners shaded one step by the wall and
    /// one more by the wall's continuation along z: `(3 + 3 + 1 + 1) / 12`.
    #[test]
    fn openness_is_the_meshers_corner_rule() {
        // A west-east staircase of the real generator is not to be had on
        // demand, so the rule is checked through `face_ao_of` on one, the
        // way `ground_faces` calls it.
        let stairs = |x: i32, y: i32, _z: i32| y <= x;
        // The top of the column at x = 5 (surface y = 5): air layer y = 6.
        let ao = cubara_voxel::face_ao_of(&stairs, 1, 2, 0, 6, 0, 5);
        let mut sorted = ao;
        sorted.sort_unstable();
        assert_eq!(sorted, [1, 1, 3, 3]);
        // Its riser facing -x, one block tall: the lower column's top is at
        // its foot, so its two bottom corners are shaded.
        let ao = cubara_voxel::face_ao_of(&stairs, 0, 1, 2, 4, 5, 0);
        let mut sorted = ao;
        sorted.sort_unstable();
        assert_eq!(sorted, [1, 1, 3, 3]);
    }

    #[test]
    fn generation_is_isolated_from_neighbours() {
        // §8.1's binding contract: generating a chunk reads nothing but the
        // seed and its own coordinate -- no neighbouring chunk's state, no
        // generation order, no shared scratch. Generate one chunk alone,
        // then generate it again after generating a shuffled handful of its
        // neighbours first: if `generate` ever reached for neighbour state,
        // this is exactly what would catch it.
        let gen = WorldGen::new(1234);
        let blocks = test_blocks();
        let origin = [32, 0, -16];

        let alone = gen.generate(origin, 1, blocks);

        // A fixed, deliberately-not-sorted handful of neighbouring chunk
        // origins (16 blocks apart, matching Chunk::SIZE).
        let neighbours = [
            [origin[0] + 16, origin[1], origin[2]],
            [origin[0], origin[1] + 16, origin[2] - 16],
            [origin[0] - 16, origin[1], origin[2] + 16],
            [origin[0], origin[1] - 16, origin[2]],
            [origin[0] + 16, origin[1], origin[2] + 16],
        ];
        for n in neighbours {
            let _ = gen.generate(n, 1, blocks);
        }

        let after_neighbours = gen.generate(origin, 1, blocks);
        assert!(
            chunks_equal(&alone, &after_neighbours),
            "chunk at {origin:?} changed after generating its neighbours -- \
             generation must not depend on what else was generated, or in \
             what order"
        );
    }

    #[test]
    fn step_one_is_exactly_block_at() {
        // `generate()` samples the same functions a block query does; at step
        // 1 that means exact agreement.
        let gen = WorldGen::new(99);
        let blocks = test_blocks();
        let fine = gen.generate([0, -8, 0], 1, blocks);
        for lz in 0..Chunk::SIZE {
            for ly in 0..Chunk::SIZE {
                for lx in 0..Chunk::SIZE {
                    let (x, y, z) = (lx as i32, ly as i32 - 8, lz as i32);
                    let expected = gen.block_at(x, y, z, blocks).unwrap_or(BlockId::AIR);
                    assert_eq!(fine.get(lx, ly, lz), expected, "step 1 ({lx},{ly},{lz})");
                }
            }
        }
    }

    /// **`generate` at a step of one is level 0: the per-block rule, block
    /// for block** (`terrain_block_at`), and never the coarse one. The two
    /// part where it matters most to a player underground: a coarse cell is
    /// not carved more than `DISTANT_CAVE_DEPTH` under the surface, a block
    /// is carved at any depth. So the chunks compared here reach well below
    /// that, and the test requires caves down there to have been compared.
    #[test]
    fn generate_at_step_one_is_the_per_block_rule() {
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let blocks = test_blocks();
        let mut deep_air = 0;
        // Three places of the land, and either end of a gallery under it.
        let gallery = places::gallery(&gen).expect("a gallery by the origin");
        let gallery = gallery.map(|at| {
            let [x, y, z] = at.map(|v| v.floor() as i32);
            (x & !15, z & !15, vec![y - 16, y, y + 16])
        });
        let places = [(0, 0), (-304, 176), (1200, 896)].map(|(ox, oz)| {
            let surface = gen.surface_height(ox, oz);
            (ox, oz, vec![surface - 96, surface - 64, surface - 16])
        });
        for (ox, oz, rows) in places.into_iter().chain(gallery) {
            for oy in rows {
                let origin = [ox, oy.div_euclid(16) * 16, oz];
                let chunk = gen.generate(origin, 1, blocks);
                for lz in 0..Chunk::SIZE {
                    for ly in 0..Chunk::SIZE {
                        for lx in 0..Chunk::SIZE {
                            let (x, y, z) = (
                                origin[0] + lx as i32,
                                origin[1] + ly as i32,
                                origin[2] + lz as i32,
                            );
                            let want = gen.terrain_block_at(x, y, z, blocks);
                            assert_eq!(
                                chunk.get(lx, ly, lz),
                                want.unwrap_or(BlockId::AIR),
                                "block ({x}, {y}, {z})"
                            );
                            if want.is_none() && y < gen.surface_height(x, z) - DISTANT_CAVE_DEPTH {
                                deep_air += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            deep_air > 100,
            "only {deep_air} blocks of cave deeper than a coarse cell is carved: nothing to tell the rules apart by"
        );
    }

    /// The top of a coarse column is the surface block, as the top of every
    /// real column is. Seen from far away, those tops are most of what the
    /// ground is; when a third of them wore soil (the cell's own top block
    /// sits under the surface), the distant fields came out patched with
    /// brown. **Or the floor of a pit under it** (the colour morph,
    /// [`WorldGen::top_block`]): what level 0 shows from above one of the
    /// cell's columns that a cave has opened, and nothing else.
    ///
    /// (This also held "and only the top: the cell under it is soil or
    /// stone" until issue #423. That was the bug: on a slope the cells under
    /// a coarse top are the tops of the lower columns it covers, and level 0
    /// shows their sides. `a_coarse_riser_is_made_of_level_0s_faces` is what
    /// holds the cells under the top now.)
    #[test]
    fn a_coarse_columns_top_is_the_surface_block() {
        let gen = WorldGen::new(0xCAFE);
        let blocks = test_blocks();
        for step in [2, 4, 8] {
            let (mut tops, mut soil) = (0u32, 0u32);
            // On dry land found by rule (`places::dry_land`, snapped to the
            // widest node): the seabed under the sea is soil, not grass (the
            // owner's rule, decision 7), and these places were the sea's.
            let (bx, bz) = places::dry_land(&gen);
            let (bx, bz) = (bx.div_euclid(128) * 128, bz.div_euclid(128) * 128);
            for (ox, oz) in [(0, 0), (-300, 170), (500, 20), (-700, -640), (1200, 900)] {
                let (ox, oz) = (bx + ox, bz + oz);
                let x0 = ox;
                let z0 = oz;
                // A node whose middle holds the surface here.
                let surface = gen.cell_surface_height(x0, z0, step);
                let oy = surface - 8 * step;
                let node = gen.generate([ox, oy, oz], step, blocks);
                for lz in 0..Chunk::SIZE {
                    for lx in 0..Chunk::SIZE {
                        let (x, z) = (ox + lx as i32 * step, oz + lz as i32 * step);
                        let surface = gen.cell_surface_height(x, z, step);
                        // The cell the height field ends in, if this node
                        // holds it and something is left of it (a cave can
                        // carve it away).
                        let Some(ly) = (0..Chunk::SIZE).rev().find(|&ly| {
                            let y = oy + ly as i32 * step;
                            (y..y + step).contains(&surface)
                        }) else {
                            continue;
                        };
                        let block = node.get(lx, ly, lz);
                        if !blocks.is_solid(block) || surface < SEA_LEVEL {
                            continue;
                        }
                        // A cell with a river's column in it, or a river's own
                        // cell, may wear the bed's soil (as in
                        // `a_coarse_riser_is_made_of_level_0s_faces`): a river
                        // passes these places on the land of world version 9.
                        if gen.touches_a_river(x, z, step) || gen.river_cell(x, z, step).is_some() {
                            continue;
                        }
                        tops += 1;
                        if block != blocks.grass
                            && !gen.a_pit_under_shows(x, z, step, block, blocks)
                        {
                            soil += 1;
                        }
                    }
                }
            }
            assert!(tops > 500, "step {step}: only {tops} tops checked");
            assert_eq!(
                soil, 0,
                "step {step}: {soil} of {tops} coarse tops are not the surface block"
            );
        }
    }

    /// **A coarse riser is made of what level 0's faces show** (issue #423
    /// decision 2). At level 0 a column shows a side face at every row above
    /// a neighbour's top and at or under its own (`column_top`: the wall of
    /// a pit is such a side), made of `ground_layer` at that row's depth
    /// below its own surface. Every solid cell of a coarse node, at levels
    /// 1, 2 and 3:
    ///
    /// - wears a layer that one of the level-0 risers at its rows, within its
    ///   columns, shows -- counted here from the columns alone;
    /// - or, where no covered column shows a riser there but the row is part
    ///   of the cell's own (above the lowest top beside the cell, as that
    ///   stands with no cave in the ground), a layer that one of the cell's
    ///   risers at any row shows;
    /// - or, under that foot, where its columns show the wall of a pit (a
    ///   neighbour's top under the row, its surface at or over it), a layer
    ///   one of those faces shows;
    /// - or, at or under that foot, the layer below the lowest covered
    ///   column that reaches the row;
    /// - or, as the cell that holds the top, the surface block.
    ///
    /// **And the layers show in level 0's shares**: weighing each cell by
    /// the faces it stands for, the share of every layer among the cells is
    /// within `SHARE` of its share among the faces. On this mountain a third
    /// of level 0's faces are soil. Depth below the cell's own top gave
    /// mostly stone here, and the least depth any covered column offers gave
    /// nine tenths surface block; this test is red on both.
    /// **A coarse top shows a pit's floor in the share its columns are pit**
    /// (the colour morph, [`WorldGen::top_block`]): over the default seed's
    /// mountains, at cell widths 4 and 8 (levels 2 and 3, where the zoom
    /// pairs lost the grey patches), the tops that wear something other
    /// than the surface block number what the pit share of their cells'
    /// columns says they should -- within [`PIT_SHARE`] of it. Before the
    /// rule none did, which is red here.
    #[test]
    fn a_coarse_top_shows_pit_floors_in_the_share_level_0_does() {
        /// Chosen, not derived: the pick is a hash per cell, so the count is
        /// a sample of the expectation; a few hundred cells land within a
        /// fifth of it.
        const PIT_SHARE: f64 = 0.25;
        let gen = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        let blocks = test_blocks();
        let (mx, mz): (i32, i32) = (-848, 4832);
        for (step, v) in [(4, 1), (8, 4)] {
            let size = 16 * step;
            let (mut expected, mut shown, mut tops) = (0f64, 0u32, 0u32);
            let mut nodes = std::collections::BTreeMap::new();
            for nz in -2..2 {
                for nx in -2..2 {
                    let (ox, oz) = (
                        mx.div_euclid(size) * size + nx * size,
                        mz.div_euclid(size) * size + nz * size,
                    );
                    for lz in 0..Chunk::SIZE as i32 {
                        for lx in 0..Chunk::SIZE as i32 {
                            let (x0, z0) = (ox + lx * step, oz + lz * step);
                            let top = gen.cell_surface_height(x0, z0, step);
                            let oy = top.div_euclid(size) * size;
                            let node = nodes.entry((ox, oy, oz)).or_insert_with(|| {
                                gen.generate_aniso([ox, oy, oz], step, v, blocks)
                            });
                            let ly = ((top - oy) / v) as usize;
                            let block = node.get(lx as usize, ly, lz as usize);
                            if !blocks.is_solid(block) {
                                continue; // the whole cell is pit
                            }
                            tops += 1;
                            let pit = (0..step * step)
                                .filter(|k| {
                                    let (x, z) = (x0 + k % step, z0 + k / step);
                                    gen.from_above(x, z, gen.column(x, z), blocks).is_some()
                                })
                                .count();
                            expected += pit as f64 / (step * step) as f64;
                            if block != blocks.grass {
                                shown += 1;
                            }
                        }
                    }
                }
            }
            println!(
                "width {step}: {shown} of {tops} tops show a pit's floor, {expected:.1} expected"
            );
            assert!(
                expected > 30.0,
                "width {step}: too few pits to measure ({expected:.1})"
            );
            assert!(
                (shown as f64 - expected).abs() <= PIT_SHARE * expected,
                "width {step}: {shown} tops show a pit's floor, {expected:.1} expected"
            );
        }
    }

    /// **A pit's floor is level 0's**: [`WorldGen::pit_floor`] is the first
    /// solid block under a surface block a cave has carved away -- every
    /// block above it, up to the surface, is air at level 0 -- and there is
    /// none where the surface block stands. And what shows from above there
    /// ([`WorldGen::from_above`], the voxels' form; [`WorldGen::top_layer`]
    /// reads the same floor) is what level 0's block at the floor is.
    ///
    /// In the game such a column stands in a wall, where a cave's mouth is higher
    /// than the ledge over its lip, and its floor is the cave's: a few columns to
    /// a sinkhole, so all those near the origin are asked (a canyon's wall has them
    /// too: `the_ground_is_whole`). Round pits in the open ground are the picture
    /// tests' land's alone. There soil floors and stone floors must both turn up,
    /// or a floor always one block down would pass.
    #[test]
    fn a_pits_floor_is_the_first_ground_under_the_carved_surface() {
        let old = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        let [whole, soil, stone] = pit_floors(&old, (-848, 4832), 128);
        assert!(
            whole > 10_000 && soil > 50 && stone > 500,
            "{whole} whole columns, {soil} soil floors, {stone} stone floors"
        );
        // And in the game, where caves open in the walls of sinkholes.
        let gen = WorldGen::new(DEFAULT_TEST_SEED);
        let (mut whole, mut open) = (0, vec![]);
        for at in places::pits(&gen, 30) {
            let [w, soil, stone] = pit_floors(&gen, at, 16);
            whole += w;
            open.push(soil + stone);
        }
        println!("{whole} whole columns, and open ones in each sinkhole: {open:?}");
        assert!(
            whole > 3_000 && open.iter().sum::<u32>() > 5,
            "{whole} whole columns, open ones in each sinkhole: {open:?}"
        );
    }

    /// That, in the square of so many blocks to either side of a place: how many columns
    /// are whole, and how many show soil at the floor of a pit, and stone.
    fn pit_floors(gen: &WorldGen, (mx, mz): (i32, i32), half: i32) -> [u32; 3] {
        let blocks = test_blocks();
        let (mut whole, mut soil, mut stone) = (0, 0, 0);
        for z in mz - half..mz + half {
            for x in mx - half..mx + half {
                let surface = gen.surface_height(x, z);
                let Some(floor) = gen.pit_floor(x, z, surface) else {
                    assert!(
                        gen.is_solid(x, surface, z),
                        "({x}, {z}): no pit, no surface"
                    );
                    let ground = gen.ground_at(x, z);
                    assert_eq!(
                        gen.column(x, z),
                        Column {
                            water_top: ground.water,
                            fill16: ground.fill16,
                            flow: ground.flow,
                            cover: ground.cover,
                            ..Column::whole(surface)
                        }
                    );
                    assert_eq!(gen.from_above(x, z, gen.column(x, z), blocks), None);
                    whole += 1;
                    continue;
                };
                assert!(floor < surface, "({x}, {z}): the floor at {floor}");
                for y in floor + 1..=surface {
                    assert!(!gen.is_solid(x, y, z), "({x}, {y}, {z}) above the floor");
                }
                assert!(
                    gen.is_solid(x, floor, z) || floor == surface - PIT_FLOOR_SEARCH,
                    "({x}, {floor}, {z}): the floor is air"
                );
                // The ground's own water (the sea's, or a river's where one runs).
                let ground = gen.ground_at(x, z);
                assert_eq!(
                    gen.column(x, z),
                    Column {
                        surface,
                        top: floor,
                        water_top: ground.water,
                        fill16: ground.fill16,
                        flow: ground.flow,
                        cover: ground.cover,
                        bank: ground.bank,
                    }
                );
                let shows = gen
                    .from_above(x, z, gen.column(x, z), blocks)
                    .expect("a pit");
                if gen.is_solid(x, floor, z) {
                    assert_eq!(Some(shows), gen.block_at(x, floor, z, blocks), "({x}, {z})");
                }
                if shows == blocks.soil {
                    soil += 1;
                } else {
                    assert_eq!(shows, blocks.stone, "({x}, {z}): {shows:?}");
                    stone += 1;
                }
            }
        }
        [whole, soil, stone]
    }

    /// The side faces level 0 shows at the rows `y..y + v` of the four cells beside
    /// the one `step` wide at `(x, z)` that stand lower than those rows, by layer.
    fn shown_beside(gen: &WorldGen, [x, y, z]: [i32; 3], step: i32, v: i32) -> [u64; 3] {
        let round = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        let mut shown = [0u64; 3];
        for (dx, dz) in round {
            let (x, z) = (x + dx * step, z + dz * step);
            if gen.cell_top(x, z, step) >= y + v - 1 {
                continue;
            }
            for (x, z) in WorldGen::sample_columns(x, z, step, step) {
                let c = gen.column(x, z);
                for (dx, dz) in round {
                    let below = gen.column(x + dx, z + dz).surface;
                    for row in y.max(below + 1)..=(y + v - 1).min(c.top) {
                        let layer = gen.layer_at(c.surface, c.cover, c.water_top.is_some(), row);
                        shown[layer as usize] += 1;
                    }
                }
            }
        }
        shown
    }

    #[test]
    fn a_coarse_riser_is_made_of_level_0s_faces() {
        /// **Chosen, not derived**: a hash picks one face per cell, so the
        /// shares are a sample. Over the thousands of cells of one-block rows
        /// counted here they land within a point of level 0's; at level 3
        /// some 150 cells stand for the faces and they land within three
        /// (all printed below).
        const SHARE: [f64; 3] = [0.03, 0.03, 0.06];
        let blocks = test_blocks();
        let layer_of = |block: BlockId| match block {
            b if b == blocks.grass => GroundLayer::Surface,
            b if b == blocks.soil => GroundLayer::Soil,
            b if b == blocks.stone => GroundLayer::Stone,
            other => panic!("a coarse cell of {other:?}"),
        };
        // Each world's mountain, found by rule, once: the exact comparison
        // holds on both; the counts that tell the rules apart (steep faces,
        // soil) are of both worlds together, the rock world's cliffs giving
        // what the game's smooth slopes cannot.
        let old = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        let lands: Vec<_> = worlds().into_iter().chain([("old", old)]).collect();
        let mountains: Vec<(i32, i32)> = lands
            .iter()
            .map(|(name, gen)| {
                let (mx, mz) = places::mountain(gen);
                eprintln!(
                    "{name}: the mountain at ({mx}, {mz}), relief {}",
                    places::relief(gen, mx, mz)
                );
                (mx, mz)
            })
            .collect();
        // And the game's first pit (`places::pits`): the mountain the rule finds
        // on the land of world version 9 is a smooth flank with no pit in it,
        // and a pit's wall is one of the cases counted below.
        let pit: Vec<(i32, i32)> = places::pits(&worlds()[0].1, 1);
        assert_eq!(worlds()[0].0, "game", "the pit is the game's");
        for ((step, v), allowed) in [(2, 1), (4, 1), (8, 4)].into_iter().zip(SHARE) {
            let size = 16 * step;
            // Level 0's faces per layer, and the same faces filed under the
            // layer the cell that stands for them wears.
            let (mut level0, mut coarse) = ([0u64; 3], [0u64; 3]);
            let (mut bare, mut reach, mut tops, mut walls) = (0u32, 0u32, 0u32, 0u32);
            let (mut seals, mut edge) = (0u32, 0u32);
            let games = lands.iter().take(1).zip(&pit);
            for ((_, gen), &(mx, mz)) in lands.iter().zip(&mountains).chain(games) {
                let (ox, oz) = (mx.div_euclid(size) * size, mz.div_euclid(size) * size);
                // The node's columns and a cell round them from one tile, worked
                // out once: a column asked alone asks the river lines each time
                // (a speed, never a result: the tile answers what the lone column
                // does, `a_tile_and_a_single_column_agree_beside_a_river`).
                let gen = gen
                    .tiled(
                        [ox - step - 1, oz - step - 1],
                        [ox + size + step, oz + size + step],
                    )
                    .remembering();
                let mut nodes = std::collections::BTreeMap::new();
                for lz in 0..Chunk::SIZE as i32 {
                    for lx in 0..Chunk::SIZE as i32 {
                        let (x0, z0) = (ox + lx * step, oz + lz * step);
                        // Each column (`z` outer), and its four neighbours.
                        let columns: Vec<(Column, [Column; 4])> = (0..step)
                            .flat_map(|dz| (0..step).map(move |dx| (x0 + dx, z0 + dz)))
                            .map(|(x, z)| {
                                let around = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                                    .map(|(dx, dz)| gen.column(x + dx, z + dz));
                                (gen.column(x, z), around)
                            })
                            .collect();
                        let top = gen.cell_surface_height(x0, z0, step);
                        // Every riser of the cell on the height field, at any
                        // row, by layer: by its depth below its own column's
                        // surface.
                        let mut all = [0u64; 3];
                        for (c, around) in &columns {
                            for n in around {
                                for row in n.surface + 1..=c.top {
                                    all[gen.layer_at(c.surface, c.cover, c.water_top.is_some(), row)
                                        as usize] += 1;
                                }
                            }
                        }
                        // From under every face of the cell up to its top.
                        let low = columns
                            .iter()
                            .flat_map(|(c, around)| around.iter().map(|n| n.top).chain([c.top]))
                            .min()
                            .unwrap()
                            - 2 * v;
                        for oy in (low.div_euclid(size)..=top.div_euclid(size)).map(|n| n * size) {
                            let node = nodes.entry(oy).or_insert_with(|| {
                                gen.generate_aniso([ox, oy, oz], step, v, blocks)
                            });
                            for ly in 0..node.dims()[1] {
                                let y = oy + ly as i32 * v;
                                if y + v <= low || y > top {
                                    continue;
                                }
                                let block = node.get(lx as usize, ly, lz as usize);
                                if !blocks.is_solid(block) {
                                    continue; // above the top, or a cave
                                }
                                let wears = layer_of(block);
                                let at = format!("step {step} cell ({x0}, {y}, {z0})");
                                if top < y + v {
                                    // A cell with a river's column in it may wear the bed
                                    // under its water (soil), picked by the hash of the
                                    // cell as any column's top is, whatever its banks show.
                                    let river = gen.touches_a_river(x0, z0, step)
                                        || gen.river_cell(x0, z0, step).is_some();
                                    if !river && !gen.a_pit_under_shows(x0, z0, step, block, blocks)
                                    {
                                        // What level 0 shows from above over the column
                                        // the cell's hash picks (`top_cover`, the rule the
                                        // far terrain reads too): grass, or soil where
                                        // that column is under water (the owner's rule,
                                        // #350: no grass on a seabed).
                                        assert_eq!(
                                            wears,
                                            gen.top_cover(x0, z0, step, step, top, None).0,
                                            "{at}: the top cell"
                                        );
                                    }
                                    tops += 1;
                                    continue;
                                }
                                // The risers of the height field at these rows
                                // (over a neighbour's surface), and the walls
                                // of pits (over its top, under its surface).
                                let (mut here, mut pit) = ([0u64; 3], [0u64; 3]);
                                for row in y..y + v {
                                    for (c, around) in &columns {
                                        if row <= c.top {
                                            let layer = gen.layer_at(
                                                c.surface,
                                                c.cover,
                                                c.water_top.is_some(),
                                                row,
                                            );
                                            for n in around {
                                                here[layer as usize] += (n.surface < row) as u64;
                                                pit[layer as usize] +=
                                                    (n.top < row && row <= n.surface) as u64;
                                            }
                                        }
                                    }
                                }
                                let faces: u64 = here.iter().sum();
                                if faces == 0 {
                                    let row = y + v - 1;
                                    // Where the cell's risers end: the lowest
                                    // top beside it as it stands with no cave
                                    // in the ground, or -- across the node's
                                    // edge -- two cells' widths under the
                                    // lowest surface along that edge.
                                    let foot = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(d, (dx, dz)): (usize, (i32, i32))| {
                                            if (0..16).contains(&(lx + dx))
                                                && (0..16).contains(&(lz + dz))
                                            {
                                                return WorldGen::top_over(
                                                    &|x, z| gen.surface_height(x, z),
                                                    x0 + dx * step,
                                                    z0 + dz * step,
                                                    step,
                                                    step,
                                                );
                                            }
                                            (0..step)
                                                .map(|k| {
                                                    let (ex, ez) = match (dx, dz) {
                                                        (1, _) => (step - 1, k),
                                                        (-1, _) => (0, k),
                                                        (_, 1) => (k, step - 1),
                                                        _ => (k, 0),
                                                    };
                                                    columns[(ez * step + ex) as usize].1[d].surface
                                                })
                                                .min()
                                                .unwrap()
                                                - 2 * step
                                        })
                                        .min()
                                        .unwrap();
                                    if row > foot && all.iter().sum::<u64>() > 0 {
                                        // Part of a riser: one of all the
                                        // cell's faces -- unless level 0
                                        // seals a block of these rows, a cave
                                        // kept shut against the water beside
                                        // it (the seal: under a river's bank,
                                        // #354, a cave deeper than the river's
                                        // own seal floods and the column
                                        // beside it stays ground). That row is
                                        // ground the cave did not carve and
                                        // wears its inside at that depth, as
                                        // level 0's sealed blocks do
                                        // (`coarse_cell`): stone at
                                        // (1656, 20, -448) at step 8.
                                        let sealed =
                                            columns.iter().enumerate().any(|(k, (c, around))| {
                                                let (x, z) =
                                                    (x0 + k as i32 % step, z0 + k as i32 / step);
                                                (y..y + v).any(|row| {
                                                    row <= c.top
                                                        && gen.level0(
                                                            x,
                                                            row,
                                                            z,
                                                            Ground::dry_or_sea(
                                                                c.surface,
                                                                c.water_top,
                                                                c.flow,
                                                            ),
                                                            &|d| {
                                                                Ground::dry_or_sea(
                                                                    around[d].surface,
                                                                    around[d].water_top,
                                                                    around[d].flow,
                                                                )
                                                            },
                                                        ) == Level0::Sealed
                                                })
                                            });
                                        if sealed {
                                            if seals == 0 {
                                                eprintln!("{at}: sealed, the riser rule not asked");
                                            }
                                            seals += 1;
                                            continue;
                                        }
                                        // Deeper than the cell's own steps account
                                        // for, half its width of the tallest: the
                                        // edge of a cliff whose drop is in the cells
                                        // beside. What stands for these rows is what
                                        // level 0 shows there of those that stand
                                        // lower; where it shows nothing, the lowest
                                        // column's own ground at this depth.
                                        let steps = columns.iter().flat_map(|(c, around)| {
                                            around.iter().map(|n| (c.top - n.surface, n.surface))
                                        });
                                        let (tallest, lowest) = steps
                                            .fold((0, i32::MAX), |(tall, low), (drop, n)| {
                                                (tall.max(drop), low.min(n))
                                            });
                                        if row <= lowest - tallest * step / 2 {
                                            let shown = shown_beside(&gen, [x0, y, z0], step, v);
                                            if shown.iter().sum::<u64>() > 0 {
                                                assert!(
                                                    shown[wears as usize] > 0,
                                                    "{at}: wears {wears:?}, which no face of the \
                                                     lower cells beside shows ({shown:?})"
                                                );
                                            } else {
                                                let (_, c) = columns
                                                    .iter()
                                                    .map(|c| c.0)
                                                    .enumerate()
                                                    .min_by_key(|&(k, c)| (c.top, k))
                                                    .unwrap();
                                                let wet = c.water_top.is_some();
                                                assert_eq!(
                                                    wears,
                                                    gen.layer_at(c.surface, c.cover, wet, row),
                                                    "{at}: no face beside, its own ground there"
                                                );
                                            }
                                            edge += 1;
                                            continue;
                                        }
                                        assert!(
                                        all[wears as usize] > 0,
                                        "{at}: wears {wears:?}, which none of the cell's level-0 faces shows ({all:?})"
                                    );
                                        reach += 1;
                                        continue;
                                    }
                                    if pit.iter().sum::<u64>() > 0 {
                                        // Under the cell's own risers, and a
                                        // pit's wall: one of its faces.
                                        assert!(
                                        pit[wears as usize] > 0,
                                        "{at}: wears {wears:?}, which none of the pit walls there shows ({pit:?})"
                                    );
                                        walls += 1;
                                        continue;
                                    }
                                    // The lowest column that reaches the row (the
                                    // first, `z` then `x`, of several as low).
                                    let reaches = columns
                                        .iter()
                                        .map(|c| c.0)
                                        .enumerate()
                                        .filter(|(_, c)| c.top >= row)
                                        .min_by_key(|&(k, c)| (c.top, k))
                                        .map(|(_, c)| (c.surface, c.cover));
                                    // (A cell with a river's column in it may wear the bed's soil.)
                                    if gen.touches_a_river(x0, z0, step)
                                        || gen.river_cell(x0, z0, step).is_some()
                                    {
                                        bare += 1;
                                        continue;
                                    }
                                    let (surface, cover) = reaches.unwrap_or((top, Cover::Land));
                                    assert_eq!(
                                        wears,
                                        gen.layer_at(surface, cover, surface < SEA_LEVEL, row),
                                        "{at}: no level-0 face at these rows"
                                    );
                                    bare += 1;
                                    continue;
                                }
                                assert!(
                                here[wears as usize] > 0,
                                "{at}: wears {wears:?}, which none of the {faces} level-0 faces there shows ({here:?})"
                            );
                                for (sum, n) in level0.iter_mut().zip(here) {
                                    *sum += n;
                                }
                                coarse[wears as usize] += faces;
                            }
                        }
                    }
                }
            }
            let total: u64 = level0.iter().sum();
            let share = |n: u64| n as f64 / total as f64;
            println!(
                "step {step}: {total} faces, level 0 {:.3?}, the cells {:.3?}; {bare} cells with none, {edge} at a cliff's edge, {reach} under their lowest column, {walls} on a pit's wall, {tops} top cells, {seals} sealed",
                level0.map(share),
                coarse.map(share)
            );
            assert!(
                total > 1000,
                "step {step}: only {total} faces on this mountain"
            );
            assert!(
                // **Chosen, not derived**: a count, not the old share of 0.2
                // -- the rock world's cliffs are tall and mostly stone, so a
                // share depends on how tall; the soil faces there are still
                // hundreds, and the share of each layer is held below.
                level0[GroundLayer::Soil as usize] > 100,
                "step {step}: this mountain's faces are not soil enough to tell the rules apart"
            );
            assert!(
                bare > 0 && reach > 0 && tops > 0 && walls > 0,
                "step {step}: {bare}, {reach}, {tops}, {walls}"
            );
            for (layer, (a, b)) in level0.into_iter().zip(coarse).enumerate() {
                assert!(
                    (share(a) - share(b)).abs() <= allowed,
                    "step {step}, layer {layer}: {:.3} of level 0's faces, {:.3} of the cells'",
                    share(a),
                    share(b)
                );
            }
        }
    }

    /// **A coarse cell is cave only where all of its ground is** (issue
    /// #423, second round): every solid-or-carved cell of coarse nodes, at
    /// levels 1, 2 and 3 as the game generates them, against the blocks it
    /// stands for.
    ///
    /// - At or under its top and within `DISTANT_CAVE_DEPTH` of its highest
    ///   column, a cell-row is air exactly when every block of ground in it
    ///   -- at or under its own column's top (what the sky sees of it: the
    ///   air of a pit is the cell's top sunk, not a cave), and at or under
    ///   the cell's top -- is cave at level 0.
    /// - Deeper than that it is rock, whatever its blocks are.
    /// - Above its top it is air.
    ///
    /// - And where all of it is cave, the row stays rock only where a cell
    ///   some level may draw around it would unroof it
    ///   (`docs/PHASE3_ARCHITECTURE.md` §9.12,
    ///   [`cave_opens_only_where_level_0_does`]): stand under the row while
    ///   one of its columns stands at or over it -- a cell beside it (levels
    ///   1 to this one, and one coarser at the node's edge), a finer cell
    ///   inside it, or the cell over it (itself, a finer one, or one coarser
    ///   at the node's top) in the row over its highest. Worked out here from
    ///   the columns' and the cells' tops, not by the rule's own body.
    ///
    /// The rule this replaces was a vote (a cell was cave where the noise at
    /// its corner was, or where most of eight samples in it were): a cell
    /// could open a pit over ground no finer level opened, and close it
    /// again as the player came nearer. This one can only ever show less
    /// cave than the level under it. Both outcomes must turn up here, and
    /// cells that the old vote would have carved, or the test could not
    /// tell the rules apart -- and rows kept whole for what is beside them.
    ///
    /// [`cave_opens_only_where_level_0_does`]: WorldGen::cave_opens_only_where_level_0_does
    #[test]
    fn a_coarse_cell_is_cave_only_where_all_its_ground_is() {
        let worlds = [("old", WorldGen::over_test_land(DEFAULT_TEST_SEED))];
        let blocks = test_blocks();
        let mut kept_for_what_is_beside = 0u32;
        for (step, v) in [(2i32, 1i32), (4, 1), (8, 4)] {
            let size = 16 * step;
            let level = step.trailing_zeros();
            let (mut carved, mut whole_with_cave, mut deep) = (0u32, 0u32, 0u32);
            // (Twelve node columns: a pit is no longer a carved row but a
            // sunk top, §9.9, so carved rows are the caves under a top and
            // there are fewer of them to a node. And one more since a
            // cave under the sea is sealed from a dry one, issue #340: a
            // carved row that level 0 seals a block of stays ground.)
            for (_, gen) in &worlds {
                let (bx, bz) = places::dry_land(gen);
                let columns = [(0, 0), (-384, 256), (512, 128), (-768, -640), (1024, -128)]
                    .map(|(x, z)| (bx + x, bz + z));
                // And nodes of its mountains, which are full of pits.
                let pitted = (0..8).map(|k| (-976 + k % 4 * 128, 4_704 + k / 4 * 128));
                for (ox, oz) in columns.into_iter().chain(pitted) {
                    let (ox, oz): (i32, i32) =
                        (ox.div_euclid(size) * size, oz.div_euclid(size) * size);
                    let ground = gen.surface_height(ox, oz).div_euclid(size) * size;
                    for oy in [ground - size, ground] {
                        // The generator of this case reads a tile over the node
                        // and a margin (as a node job does), and what it is
                        // asked twice it answers from a map for the case.
                        let gen = &gen.tiled(
                            [ox - 4 * step, oz - 4 * step],
                            [ox + size + 4 * step, oz + size + 4 * step],
                        );
                        let tops = std::cell::RefCell::new(std::collections::HashMap::new());
                        let column_top = |x: i32, z: i32| {
                            *tops
                                .borrow_mut()
                                .entry((x, z, 1))
                                .or_insert_with(|| gen.column_top(x, z))
                        };
                        let cell_top = |x: i32, z: i32, w: i32| {
                            *tops
                                .borrow_mut()
                                .entry((x, z, w))
                                .or_insert_with(|| gen.cell_top(x, z, w))
                        };
                        let node = gen.generate_aniso([ox, oy, oz], step, v, blocks);
                        for lz in 0..Chunk::SIZE {
                            for lx in 0..Chunk::SIZE {
                                let (x0, z0) = (ox + lx as i32 * step, oz + lz as i32 * step);
                                let top = cell_top(x0, z0, step);
                                let columns: Vec<(i32, i32, i32)> = (0..step * step)
                                    .map(|k| (x0 + k % step, z0 + k / step))
                                    .map(|(x, z)| (x, z, column_top(x, z)))
                                    .collect();
                                let peak = columns.iter().map(|c| c.2).max().unwrap();
                                for ly in 0..node.dims()[1] {
                                    let y = oy + ly as i32 * v;
                                    let at =
                                        format!("step {step} cell ({x0}, {y}, {z0}), top {top}");
                                    let air = !blocks.is_solid(node.get(lx, ly, lz));
                                    if y > top {
                                        assert!(air, "{at}: solid above its top");
                                        continue;
                                    }
                                    // Its ground, block by block.
                                    let (mut ground, mut cave) = (0u32, 0u32);
                                    for &(x, z, column_top) in &columns {
                                        for row in y..=(y + v - 1).min(top).min(column_top) {
                                            ground += 1;
                                            // Open at level 0: air, or the water that fills a
                                            // cave under the sea. (A sealed cell is not.)
                                            let block = gen.block_at(x, row, z, blocks);
                                            cave +=
                                                !block.is_some_and(|b| blocks.is_solid(b)) as u32;
                                        }
                                    }
                                    assert!(ground > 0, "{at}: no ground at or under its top");
                                    if y <= peak - DISTANT_CAVE_DEPTH {
                                        assert!(!air, "{at}: a distant cave below its depth");
                                        deep += (cave == ground) as u32;
                                        continue;
                                    }
                                    // Whether a cell some level may draw around
                                    // it would unroof it: drawn under the row
                                    // while one of its columns stands at or
                                    // over it -- beside it, inside it, or over it.
                                    let highest = (y + v - 1).min(top);
                                    let unroofs = |cx: i32, cz: i32, cw: i32, r: i32| {
                                        cell_top(cx, cz, cw) < r
                                            && (0..cw * cw)
                                                .any(|k| column_top(cx + k % cw, cz + k / cw) >= r)
                                    };
                                    let holding = |x: i32, z: i32, cw: i32, r: i32| {
                                        unroofs(x.div_euclid(cw) * cw, z.div_euclid(cw) * cw, cw, r)
                                    };
                                    let (i, j) = (
                                        x0.div_euclid(step).rem_euclid(16),
                                        z0.div_euclid(step).rem_euclid(16),
                                    );
                                    let line = |f: &dyn Fn(i32) -> (i32, i32)| -> Vec<(i32, i32)> {
                                        (0..step).map(f).collect()
                                    };
                                    let sides = [
                                        (i == 15, line(&|t| (x0 + step, z0 + t))),
                                        (i == 0, line(&|t| (x0 - 1, z0 + t))),
                                        (j == 15, line(&|t| (x0 + t, z0 + step))),
                                        (j == 0, line(&|t| (x0 + t, z0 - 1))),
                                    ];
                                    let inside: Vec<(i32, i32)> =
                                        columns.iter().map(|c| (c.0, c.1)).collect();
                                    let finer = |r: i32| {
                                        (1..level).any(|k| {
                                            inside.iter().any(|&(x, z)| holding(x, z, 1 << k, r))
                                        })
                                    };
                                    let beside = (y..=highest).any(|r| {
                                        finer(r)
                                            || sides.iter().any(|(edge, across)| {
                                                let last = level + (*edge && level < 3) as u32;
                                                (1..=last).any(|k| {
                                                    across
                                                        .iter()
                                                        .any(|&(x, z)| holding(x, z, 1 << k, r))
                                                })
                                            })
                                    });
                                    let over = highest + 1;
                                    let parent = over.rem_euclid(size) == 0 && level < 3;
                                    let above = finer(over)
                                        || unroofs(x0, z0, step, over)
                                        || (parent && holding(x0, z0, 2 * step, over));
                                    let opens = beside || above;
                                    assert_eq!(
                                    air,
                                    cave == ground && !opens,
                                    "{at}: {cave} of its {ground} blocks of ground are cave; a level would open it through level 0's ground: {opens}"
                                );
                                    kept_for_what_is_beside += (cave == ground && opens) as u32;
                                    carved += air as u32;
                                    // What a vote would have opened: most of it cave.
                                    whole_with_cave += (!air && 2 * cave >= ground) as u32;
                                }
                            }
                        }
                    }
                }
            }
            println!(
                "step {step}: {carved} cells carved, {whole_with_cave} whole though half cave or more, {deep} all cave but too deep"
            );
            assert!(
                carved >= 20 && whole_with_cave >= 20,
                "step {step}: {carved} carved, {whole_with_cave} kept whole: not enough to tell the rules apart"
            );
        }
        println!("{kept_for_what_is_beside} rows all cave, kept whole for what is beside them");
        assert!(
            kept_for_what_is_beside >= 10,
            "only {kept_for_what_is_beside} rows kept whole for what is beside them: not enough to tell the rules apart"
        );
    }

    // ---- Water (block 3.1b, issue #340) ----

    const WATER_SEEDS: [u64; 3] = [1, 99, 0xCAFE];

    /// The game's land of those seeds, and the picture tests': its caves are a noise's,
    /// which flood and are sealed by the hundred beside a sea. (How the game's own meet
    /// water has tests of its own, at places found for it: `caves/tests.rs`.)
    fn watery_worlds() -> impl Iterator<Item = (u64, WorldGen)> {
        let game = WATER_SEEDS.map(|seed| (seed, WorldGen::new(seed)));
        let old = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        game.into_iter().chain([(DEFAULT_TEST_SEED, old)])
    }

    /// Chunk columns `(cx, cz)` in which the sea meets the land: some of
    /// nine sampled columns are below [`SEA_LEVEL`] and some are not. Walked
    /// in a fixed order from the nearest shore ([`WorldGen::shore_chunk`]) outward, so
    /// the same `n` every run.
    fn coast_chunks(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
        let found = all_coast_chunks(gen, 40);
        assert!(
            found.len() >= n,
            "only {} coast chunks within 40 chunks of the shore",
            found.len()
        );
        found.into_iter().take(n).collect()
    }

    /// Every coast chunk within `rings` chunks of the shore, in [`coast_chunks`]'s
    /// order.
    fn all_coast_chunks(gen: &WorldGen, rings: i32) -> Vec<(i32, i32)> {
        let (bx, bz) = gen.shore_chunk();
        let mut found = Vec::new();
        for ring in 0..rings {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let (cx, cz) = (bx + dx, bz + dz);
                    let wet = (0..9)
                        .filter(|k| {
                            let (x, z) = (cx * 16 + k % 3 * 7, cz * 16 + k / 3 * 7);
                            gen.column(x, z).water_top.is_some()
                        })
                        .count();
                    if (1..9).contains(&wet) {
                        found.push((cx, cz));
                    }
                }
            }
        }
        found
    }

    /// **Nothing grows under water** (no grass under water, the owner's rule;
    /// that the bed is soil is #350's placeholder, decision 7): 2,000 sea
    /// columns of each of three seeds, found at the shore, have soil on top and
    /// no tree may grow on them; the dry land beside them still has grass (the
    /// control: the rule is about water, not a world without grass).
    #[test]
    fn nothing_grows_under_water() {
        let blocks = tree_blocks();
        for seed in WATER_SEEDS {
            let gen = WorldGen::new(seed);
            let (bx, bz) = gen.shore_chunk();
            let (mut wet, mut dry_with_grass) = (0, 0);
            for k in 0..400 * 400 {
                let (x, z) = (bx * 16 - 800 + k % 400 * 4, bz * 16 - 800 + k / 400 * 4);
                let column = gen.column(x, z);
                if column.water_top.is_none() {
                    if column.top == column.surface
                        && gen.terrain_block_at(x, column.surface, z, blocks) == Some(blocks.grass)
                    {
                        dry_with_grass += 1;
                    }
                    continue;
                }
                if column.top != column.surface || wet >= 2000 {
                    continue; // a pit: its floor is made of what the depth says
                }
                assert_eq!(
                    gen.terrain_block_at(x, column.surface, z, blocks),
                    Some(blocks.soil),
                    "seed {seed:#x}: the seabed at ({x}, {z}) is not soil"
                );
                assert!(
                    !gen.tree_may_grow(x, z, column.surface, false, blocks),
                    "seed {seed:#x}: a tree may grow under water at ({x}, {z})"
                );
                wet += 1;
            }
            assert_eq!(wet, 2000, "seed {seed:#x}: too little sea near the shore");
            assert!(
                dry_with_grass > 50,
                "seed {seed:#x}: no grass on the land beside"
            );
        }
    }

    /// Issue #340's first done-when: every column whose ground is below sea
    /// level holds water from its surface up to sea level and air above, and
    /// no other column holds water above its surface -- **but a river's**
    /// (#354): a column on a river's water (it has a flow) holds that water
    /// over its bed, above the sea, water to its top and air over it. Where
    /// a river is wet is the river tests' (`a_river_column_is_wet_by_the_single_column_path`
    /// and the others of §12.20); here, that no column without a flow holds
    /// water but the sea's.
    #[test]
    fn water_fills_every_column_below_sea_level() {
        let blocks = test_blocks();
        let (mut wet, mut dry, mut rivers) = (0u32, 0u32, 0u32);
        for seed in WATER_SEEDS {
            let gen = WorldGen::new(seed);
            // Round a coast, found by rule (the sea is a continent's, so the
            // origin may be all sea or all land).
            let (cx, cz) = places::coast(&gen, 96);
            // 58 x 58 columns, 23 blocks apart: 3,364 a seed, 10,092 in all.
            for k in 0..58 * 58 {
                let (x, z) = (cx + (k % 58 - 29) * 23, cz + (k / 58 - 29) * 23);
                let column = gen.column(x, z);
                let surface = gen.surface_height(x, z);
                assert_eq!(column.surface, surface);
                let at = |y: i32| gen.block_at(x, y, z, blocks);
                if column.flow != 0 {
                    let top = column
                        .water_top
                        .expect("a column with a flow holds a river's water");
                    assert!(
                        top > surface && top >= SEA_LEVEL,
                        "seed {seed} ({x}, {z}): a river's water at {top} over its bed at {surface}"
                    );
                    for y in surface + 1..=top {
                        assert_eq!(
                            at(y),
                            Some(blocks.water),
                            "seed {seed} ({x}, {y}, {z}): no water in a river at {top}"
                        );
                    }
                    assert_eq!(at(top + 1), None, "air over a river");
                    rivers += 1;
                    continue;
                }
                assert_eq!(
                    column.water_top,
                    (surface < SEA_LEVEL).then_some(SEA_LEVEL),
                    "seed {seed} ({x}, {z}), surface {surface}"
                );
                if surface < SEA_LEVEL {
                    wet += 1;
                    for y in surface + 1..=SEA_LEVEL {
                        assert_eq!(
                            at(y),
                            Some(blocks.water),
                            "seed {seed} ({x}, {y}, {z}), surface {surface}: no water"
                        );
                        assert!(!gen.is_solid(x, y, z), "water is not solid");
                    }
                    assert_eq!(at(SEA_LEVEL + 1), None, "air over the sea");
                } else {
                    dry += 1;
                    for y in surface + 1..=surface.max(SEA_LEVEL) + 4 {
                        assert_eq!(
                            at(y),
                            None,
                            "seed {seed} ({x}, {y}, {z}), surface {surface}: not air"
                        );
                    }
                }
            }
        }
        println!("{wet} columns under the sea, {dry} dry, {rivers} on a river's water");
        assert!(wet + dry + rivers >= 10_000);
        assert!(
            wet >= 300 && dry >= 300,
            "{wet} columns under water, {dry} dry: both must turn up"
        );
    }

    /// Issue #340's second done-when, **the seal**: in 300 chunks where the
    /// sea meets the land and the caves under both, every water cell's four
    /// horizontal neighbours and the cell below are water or solid -- and
    /// the cell above is too, except over the water's top. A flooded cave
    /// and a sealed one must both have turned up, or nothing was tested.
    ///
    /// **A river's surface lies in steps** (#354 decision 3: a level
    /// stretch, then a block down): where the next column's water top is a
    /// block lower, a river's top cell faces the air over it, the riser of
    /// the step, its own sixteenths high. That and nothing else: a cell
    /// under its column's top, a step of two blocks (a fall, not built yet:
    /// decision 5) or the air over dry ground stays a wall of water.
    #[test]
    fn no_generated_water_faces_air_below_its_top() {
        let blocks = test_blocks();
        let (mut chunks, mut water, mut flooded, mut sealed) = (0u32, 0u64, 0u64, 0u64);
        let (mut steps, mut proud) = (0u64, 0u64);
        for (seed, gen) in watery_worlds() {
            for (cx, cz) in coast_chunks(&gen, 25) {
                // Four chunks down the column: y = -32 to 31.
                for cy in -2..2 {
                    chunks += 1;
                    let origin = [cx * 16, cy * 16, cz * 16];
                    let chunk = gen.generate(origin, 1, blocks);
                    for k in 0..Chunk::SIZE.pow(3) {
                        let (lx, ly, lz) = (k % 16, k / 16 % 16, k / 256);
                        let block = chunk.get(lx, ly, lz);
                        let (x, y, z) = (
                            origin[0] + lx as i32,
                            origin[1] + ly as i32,
                            origin[2] + lz as i32,
                        );
                        let (surface, cover) = gen.surface_cover(x, z);
                        if blocks.is_solid(block) && y <= surface && gen.is_test_cave([x, y, z]) {
                            sealed += 1;
                            assert!(gen.is_solid(x, y, z), "a sealed cell is solid");
                            assert_eq!(
                                block,
                                gen.material_at(
                                    x,
                                    y,
                                    z,
                                    surface,
                                    cover,
                                    gen.ground_at(x, z).water.is_some(),
                                    blocks
                                ),
                                "and made of what its column is at that depth"
                            );
                        }
                        if block != blocks.water {
                            continue;
                        }
                        water += 1;
                        flooded += (y <= surface) as u64;
                        let own = gen.column(x, z);
                        let top = own.water_top.expect("water in a wet column");
                        assert!(y <= top, "({x}, {y}, {z}): water over its column's top");
                        // Through the single-block path, so a neighbour in
                        // the next chunk is asked as readily.
                        let closed =
                            |p: [i32; 3]| gen.terrain_block_at(p[0], p[1], p[2], blocks).is_some();
                        // The riser of a step in a river's surface: this is
                        // a river's top cell and the column beside holds a
                        // river's water a block lower.
                        let a_step = |p: [i32; 3]| {
                            let next = gen.column(p[0], p[2]);
                            y == top
                                && own.flow != 0
                                && next.flow != 0
                                && next.water_top == Some(top - 1)
                        };
                        // **A known defect, counted and not hidden** (#569): a
                        // river's top block of water over a bank that stands at the
                        // sea's level, where the river crosses the flat strip of a
                        // gentle shore just before its mouth. The water stands a
                        // block over that bank with its side open. The land of
                        // world version 9 has such shores; the land before it had
                        // none in these chunks. Only this case is let through: a
                        // river's own top block, one over the sea, beside dry
                        // ground at the sea's level.
                        let a_flat_shore = |p: [i32; 3]| {
                            let next = gen.column(p[0], p[2]);
                            y == top
                                && own.flow != 0
                                && top == SEA_LEVEL + 1
                                && next.water_top.is_none()
                                && next.top == SEA_LEVEL
                        };
                        for (d, p) in [
                            [x + 1, y, z],
                            [x - 1, y, z],
                            [x, y, z + 1],
                            [x, y, z - 1],
                            [x, y - 1, z],
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if !closed(p) && d < 4 && a_step(p) {
                                steps += 1;
                                continue;
                            }
                            if !closed(p) && d < 4 && a_flat_shore(p) {
                                proud += 1;
                                continue;
                            }
                            assert!(
                                closed(p),
                                "seed {seed}: water at ({x}, {y}, {z}) faces air at {p:?} (side {d})"
                            );
                        }
                        assert!(
                            y == top || closed([x, y + 1, z]),
                            "seed {seed}: air over water at ({x}, {y}, {z}) under its top {top}"
                        );
                    }
                }
            }
        }
        println!(
            "{chunks} chunks: {water} water cells, {flooded} in flooded caves, {sealed} cave cells \
             sealed, {steps} faces of a river's top cell over the next column's step, {proud} over a \
             bank at the sea's level (the known defect)"
        );
        // The defect is rare, and stays so: a count that grows fails here.
        assert!(
            proud * 1000 <= water,
            "{proud} open faces of river water over a flat shore"
        );
        assert_eq!(chunks, 400);
        assert!(
            flooded >= 100 && sealed >= 100,
            "{flooded} flooded cave cells and {sealed} sealed ones: too few to tell"
        );
    }

    /// Issue #340's third done-when, at step 1: `generate` and the
    /// single-block paths are one rule on water, on flooded caves and on
    /// the seal -- with a chunk's own apron of columns against four
    /// neighbours asked one block at a time.
    #[test]
    fn generate_agrees_with_block_at_on_water() {
        let blocks = test_blocks();
        let (mut water, mut sealed) = (0u64, 0u64);
        for (seed, gen) in watery_worlds() {
            for (cx, cz) in coast_chunks(&gen, 8) {
                for cy in -1..2 {
                    let origin = [cx * 16, cy * 16, cz * 16];
                    let chunk = gen.generate(origin, 1, blocks);
                    for k in 0..Chunk::SIZE.pow(3) {
                        let (lx, ly, lz) = (k % 16, k / 16 % 16, k / 256);
                        let (x, y, z) = (
                            origin[0] + lx as i32,
                            origin[1] + ly as i32,
                            origin[2] + lz as i32,
                        );
                        let block = chunk.get(lx, ly, lz);
                        assert_eq!(
                            block,
                            gen.block_at(x, y, z, blocks).unwrap_or(BlockId::AIR),
                            "seed {seed} ({x}, {y}, {z})"
                        );
                        assert_eq!(
                            blocks.is_solid(block),
                            gen.is_solid(x, y, z),
                            "seed {seed} ({x}, {y}, {z}): solidity"
                        );
                        water += (block == blocks.water) as u64;
                        sealed += (blocks.is_solid(block)
                            && y <= gen.surface_height(x, z)
                            && gen.is_test_cave([x, y, z]))
                            as u64;
                    }
                }
            }
        }
        assert!(
            water >= 1000 && sealed >= 10,
            "{water} water cells and {sealed} sealed ones compared: too few to tell"
        );
    }

    /// A sealed cell is ground to a column's record as well: `Column::top`
    /// is the highest block of the column that is solid at or under its
    /// surface, the seal's included, in every column of the coast chunks.
    /// Some of those tops must be sealed cells, or nothing was tested.
    #[test]
    fn a_columns_top_is_its_highest_solid_block_the_seals_included() {
        let mut sealed_tops = 0u32;
        for (seed, gen) in watery_worlds() {
            for (cx, cz) in coast_chunks(&gen, 40) {
                for k in 0..256 {
                    let (x, z) = (cx * 16 + k % 16, cz * 16 + k / 16);
                    let column = gen.column(x, z);
                    let highest = (column.surface - 300..=column.surface)
                        .rev()
                        .find(|&y| gen.is_solid(x, y, z));
                    assert_eq!(
                        Some(column.top),
                        highest,
                        "seed {seed} ({x}, {z}), surface {}",
                        column.surface
                    );
                    sealed_tops += gen.is_test_cave([x, column.top, z]) as u32;
                }
            }
        }
        assert!(
            sealed_tops >= 5,
            "only {sealed_tops} columns stand on a sealed cell: too few to tell"
        );
    }

    /// **A level-3 node over the sea, above the water, is empty** (the
    /// review of #507): the sea's top is a column's water top, and a node
    /// that starts above it draws nothing but air there. Keeping that water
    /// top made every such node non-empty, so it was meshed to nothing and
    /// kept where main keeps nothing (`World::node_at` gives `None` for an
    /// empty node).
    #[test]
    fn a_level_3_node_above_the_sea_is_empty() {
        let blocks = test_blocks();
        let gen = WorldGen::new(99);
        let (step, v, size) = (8i32, 4i32, 128i32);
        let mut over_the_sea = 0;
        for (cx, cz) in coast_chunks(&gen, 6) {
            let (ox, oz) = (
                (cx * 16).div_euclid(size) * size,
                (cz * 16).div_euclid(size) * size,
            );
            let highest = (0..Chunk::SIZE * Chunk::SIZE)
                .map(|k| {
                    gen.cell_top(
                        ox + (k % 16) as i32 * step,
                        oz + (k / 16) as i32 * step,
                        step,
                    )
                })
                .max()
                .unwrap();
            let wet = (0..Chunk::SIZE * Chunk::SIZE).any(|k| {
                let (x0, z0) = (ox + (k % 16) as i32 * step, oz + (k / 16) as i32 * step);
                (0..step * step)
                    .any(|i| gen.column(x0 + i % step, z0 + i / step).water_top.is_some())
            });
            for oy in [128, 256] {
                if !wet || highest >= oy {
                    continue; // ground reaches the node, or no sea under it
                }
                let node = gen.generate_aniso([ox, oy, oz], step, v, blocks);
                assert!(
                    node.is_empty(),
                    "the node at ({ox}, {oy}, {oz}) over the sea"
                );
                over_the_sea += 1;
            }
        }
        assert!(
            over_the_sea >= 2,
            "only {over_the_sea} nodes over the sea were tried"
        );
    }

    /// The same at steps 2 to 8, **the coarse rule**, worked out here from
    /// the level-0 columns a cell covers and not by the rule's own body: a
    /// cell holds water from its top up to the highest water top among its
    /// columns. In a lattice of cubes (`generate`) and in one drawn as
    /// stored (levels 1 and 2) a row is water where its middle block is at
    /// or under that; a node cut at exact tops (level 3) holds it to the
    /// block, as it does its ground.
    ///
    /// **And under the top, a flooded cave** (decision 4 at a coarse level;
    /// the review of #507): a stored row at or under its cell's top that is
    /// not ground -- a cave carved it, and level 0 seals none of it -- is
    /// water where its middle block is at or under the cell's water, and air
    /// above that. Reading solidity alone cannot tell the two apart, and a
    /// coarse cave that came out dry under the sea would pass every other
    /// test here.
    #[test]
    fn a_coarse_cell_holds_water_from_its_top_to_its_columns_water() {
        let blocks = test_blocks();
        let mut water = [0u64; 3];
        // Carved rows under a top, in the node and in the cubes: flooded,
        // and dry (a cave above its cell's water).
        let mut flooded = [[0u64; 2]; 3];
        let mut dry_caves = [[0u64; 2]; 3];
        let mut cut_columns = 0u64;
        // The pictures' land, whose caves flood, and the game's, whose caves are dry and
        // drawn at level 0 alone.
        let old = WorldGen::over_test_land(DEFAULT_TEST_SEED);
        let lands = [(true, old), (false, WorldGen::new(99))];
        let steps = [(2i32, 1i32), (4, 1), (8, 4)];
        for ((is_old, gen), (which, (step, v))) in lands
            .iter()
            .flat_map(|land| steps.into_iter().enumerate().map(move |step| (land, step)))
        {
            let size = 16 * step;
            // Thirty coast chunks of either land, and for each the node the sea's surface
            // is in and the one under it: a cave under the sea is flooded
            // at any depth a coarse level draws caves to.
            // (Level 3's flooded and dry cave rows are rare, so there it takes
            // every coast chunk within 120 of the pictures' shore: the nodes
            // are 128 wide and share them.)
            let chunks = if *is_old && step == 8 {
                all_coast_chunks(gen, 120)
            } else {
                coast_chunks(gen, 30)
            };
            let mut seen = std::collections::HashSet::new();
            for ((cx, cz), oy) in chunks.into_iter().flat_map(|at| [(at, 0), (at, -size)]) {
                // Many coast chunks share a coarse node: each node once.
                if !seen.insert(((cx * 16).div_euclid(size), (cz * 16).div_euclid(size), oy)) {
                    continue;
                }
                let (ox, oz) = (
                    (cx * 16).div_euclid(size) * size,
                    (cz * 16).div_euclid(size) * size,
                );
                let node = gen.generate_aniso([ox, oy, oz], step, v, blocks);
                let cubes = gen.generate([ox, oy, oz], step, blocks);
                for lz in 0..Chunk::SIZE {
                    for lx in 0..Chunk::SIZE {
                        let (x0, z0) = (ox + lx as i32 * step, oz + lz as i32 * step);
                        let top = gen.cell_top(x0, z0, step);
                        // The sea's and the lakes' water of its columns, and a river's
                        // only where the cell is a river's ([`WorldGen::river_cell`]:
                        // a river narrower than half the cell is not drawn at it).
                        let over = (0..step * step)
                            .map(|k| gen.column(x0 + k % step, z0 + k / step))
                            .filter(|c| c.flow == 0)
                            .filter_map(|c| c.water_top)
                            .max()
                            .max(gen.river_cell(x0, z0, step));
                        let at =
                            format!("step {step} cell ({x0}, {z0}), top {top}, water {over:?}");
                        // The node as it is drawn, block row by block row.
                        let rows = node.mesh_scale()[1];
                        assert_eq!(rows, 1, "{at}: drawn on block rows");
                        for row in 0..node.mesh_dims()[1] {
                            let y = oy + row as i32;
                            if y <= top {
                                continue; // ground, and the caves in it
                            }
                            let want = over.is_some_and(|w| y <= w);
                            assert_eq!(
                                node.drawn(lx, row, lz) == blocks.water,
                                want,
                                "{at}: block row {y}"
                            );
                            assert!(want || node.drawn(lx, row, lz) == BlockId::AIR, "{at}");
                            water[which] += want as u64;
                        }
                        cut_columns += (oy == 0 && v > 1 && over.is_some_and(|w| w > top)) as u64;
                        // The rows the node stores at or under its top, `v`
                        // blocks tall: ground, or a cave -- flooded where
                        // its middle block is at or under the cell's water.
                        for ly in 0..node.dims()[1] {
                            let y = oy + ly as i32 * v;
                            let block = node.get(lx, ly, lz);
                            if y > top || blocks.is_solid(block) {
                                continue;
                            }
                            let want = over.is_some_and(|w| y + (v - 1) / 2 <= w);
                            assert_eq!(
                                block == blocks.water,
                                want,
                                "{at}: the carved row stored at {y}"
                            );
                            assert!(want || block == BlockId::AIR, "{at}");
                            flooded[which][0] += want as u64;
                            dry_caves[which][0] += !want as u64;
                        }
                        // The lattice of cubes: the middle row decides, over
                        // the top and in a cave under it.
                        for ly in 0..Chunk::SIZE {
                            let y = oy + ly as i32 * step;
                            let block = cubes.get(lx, ly, lz);
                            if y <= top && blocks.is_solid(block) {
                                continue;
                            }
                            let want = over.is_some_and(|w| y + (step - 1) / 2 <= w);
                            assert_eq!(block == blocks.water, want, "{at}: the cube at {y}");
                            if y <= top {
                                assert!(want || block == BlockId::AIR, "{at}");
                                flooded[which][1] += want as u64;
                                dry_caves[which][1] += !want as u64;
                            }
                        }
                        // And no cell holds water where none of its columns does.
                        if over.is_none() {
                            for ly in 0..node.dims()[1] {
                                assert_ne!(node.get(lx, ly, lz), blocks.water, "{at}");
                            }
                        }
                    }
                }
            }
        }
        assert!(
            water.iter().all(|&n| n >= 200) && cut_columns >= 20,
            "{water:?} water rows at steps 2, 4, 8 and {cut_columns} cut columns under water: too few to tell"
        );
        println!(
            "cave rows under a top (node, cubes) at steps 2, 4, 8: flooded {flooded:?}, dry {dry_caves:?}"
        );
        // Floors chosen, not derived: about half of what these sites hold
        // -- flooded [[469, 212], [61, 13], [15, 0]], dry [[2972, 1223],
        // [863, 100], [20, 2]]. No cube of 8 at them is a flooded cave, so
        // that one lattice is counted and not required.
        const FLOODED_FLOOR: [[u64; 2]; 3] = [[200, 100], [30, 6], [8, 0]];
        assert!(
            flooded
                .iter()
                .flatten()
                .zip(FLOODED_FLOOR.iter().flatten())
                .all(|(n, floor)| n >= floor),
            "{flooded:?} flooded cave rows (node, cubes) at steps 2, 4, 8, under {FLOODED_FLOOR:?}: too few to tell"
        );
        assert!(
            dry_caves.iter().all(|n| n[0] >= 10),
            "{dry_caves:?} dry cave rows: too few to tell a cave above its water from one under it"
        );
    }

    /// The fraction of the land that floods, over a 4 km square around the
    /// origin, sampled every eighth column (issue #340 decision 2: "the PR
    /// measures the fraction over a 4 km square and records it"). Run with
    /// `--nocapture` for the number; held only to "some, not most".
    #[test]
    fn the_flooded_fraction_of_a_4_km_square() {
        let gen = WorldGen::new(0);
        // By a coast, found by rule: the sea is a continent's, thousands
        // of blocks across, so a square at the origin may be all land or
        // all sea. Its middle lies 1,000 blocks inland, for a square round a
        // place on the shore is half sea by itself (0.42 to 0.52 of it on five
        // seeds, and 0.20 to 0.34 that far in).
        let (cx, cz) = places::coast(&gen, 96);
        let inland = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .find(|&(dx, dz)| {
                gen.plane_height(cx - 96 * dx, cz - 96 * dz) < SEA_LEVEL - 2
                    && gen.plane_height(cx + 96 * dx, cz + 96 * dz) > SEA_LEVEL + 3
            });
        let (dx, dz) = inland.expect("land behind the shore");
        let (cx, cz) = (cx + 1000 * dx, cz + 1000 * dz);
        let (mut wet, mut all) = (0u32, 0u32);
        for z in (cz - 2000..cz + 2000).step_by(8) {
            for x in (cx - 2000..cx + 2000).step_by(8) {
                all += 1;
                wet += gen.column(x, z).water_top.is_some() as u32;
            }
        }
        let share = wet as f32 / all as f32;
        println!(
            "seed 0: {wet} of {all} columns under the sea, {:.1}%",
            share * 100.0
        );
        assert!((0.01..0.5).contains(&share), "{share}");
    }

    /// §8.5's pin, on water: a chunk on the default seed's coast, with the
    /// sea, a flooded cave and the seal in it. The same reasons as the pin
    /// below, which holds a chunk the sea does not reach.
    #[test]
    fn cross_platform_water_is_bit_identical() {
        let gen = WorldGen::new(0xC0FFEE);
        let blocks = test_blocks();
        let mut hash: u64 = 0xcbf29ce484222325;
        let mut water = 0u32;
        for (cx, cz) in coast_chunks(&gen, 4) {
            for cy in 0..2 {
                let chunk = gen.generate([cx * 16, cy * 16, cz * 16], 1, blocks);
                for k in 0..Chunk::SIZE.pow(3) {
                    let block = chunk.get(k % 16, k / 16 % 16, k / 256);
                    water += (block == blocks.water) as u32;
                    for b in block.0.to_le_bytes() {
                        hash ^= b as u64;
                        hash = hash.wrapping_mul(0x100000001b3);
                    }
                }
            }
        }
        assert!(water > 100, "only {water} water cells in the pinned chunks");
        // 0x5b74_8ea9_009c_a72d before #350: the maps' coast, and the mix's.
        // 0x80be_c620_ad93_3d8e before #569 (`WORLDGEN_VERSION` 9): the land
        // as the owner decided it, so the coast these chunks lie on is another.
        // 0x66e0_cc4c_4671_8bc7 before #535 (`WORLDGEN_VERSION` 16): no cave floods now.
        // 0xb92f_d603_d14c_56c6 before #357 (`WORLDGEN_VERSION` 18): the rock in the climb
        // and the summits move the ground, and the rivers' beds with it.
        assert_eq!(hash, 0xef81_6091_0479_f32a, "the water pin: {hash:#018x}");
    }

    #[test]
    fn cross_platform_block_array_is_bit_identical() {
        // §8.5: noise is floating point, thresholded to a BlockId here. The
        // FNV-1a hash below folds every cell of a fixed chunk at a fixed
        // seed into one constant; both macOS and Windows CI run this test,
        // so a cross-platform float divergence in the noise shows up as a
        // CI failure instead of silently drifting into different worlds for
        // different players. If this ever fails from a genuine platform
        // difference, the recorded fallback is fixed-point noise (§8.5) --
        // if it fails because worldgen intentionally changed, recompute and
        // update the constant only after confirming both platforms agree on
        // the new value.
        let gen = WorldGen::new(0xC0FFEE);
        let blocks = test_blocks();
        let chunk = gen.generate([0, 0, 0], 1, blocks);

        let mut hash: u64 = 0xcbf29ce484222325;
        for z in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for x in 0..Chunk::SIZE {
                    for b in chunk.get(x, y, z).0.to_le_bytes() {
                        hash ^= b as u64;
                        hash = hash.wrapping_mul(0x100000001b3);
                    }
                }
            }
        }
        assert_eq!(hash, 0x680f_9807_8f35_e325);
    }

    /// A world with one ore, tuned like `assets/ores/iron.ron` but with the
    /// synthetic palette the rest of these tests use.
    fn ore_blocks() -> TerrainBlocks {
        let mut ores = OreSet::EMPTY;
        ores.push(OreGen {
            block: BlockId(20),
            replaces: BlockId(3), // stone
            max_y: 40,
            threshold_milli: 800,
            freq_milli: 350,
            seed_mix: ore_seed_mix("cubara:iron_ore"),
        });
        TerrainBlocks {
            ores,
            ..test_blocks()
        }
    }

    const ORE: BlockId = BlockId(20);

    #[test]
    fn ore_generates_at_all() {
        // The tuning is data, but "some ore exists" is the floor below which
        // the whole block is pointless, and a typo in the threshold would sail
        // past every other test here.
        let gen = WorldGen::new(0x5EED);
        let blocks = ore_blocks();
        // On dry land found by rule: the rock under it is where ore is.
        let (x0, z0) = places::dry_land(&gen);
        let found = (x0 - 40..x0 + 40)
            .flat_map(|x| (0..40).map(move |y| (x, y)))
            .any(|(x, y)| gen.block_at(x, y, z0 + 7, blocks) == Some(ORE));
        assert!(found, "no ore anywhere in the probed volume");
    }

    #[test]
    fn ore_only_ever_replaces_stone() {
        // Never grass, never soil, never a tree block, never air. This is the
        // property that keeps ore from surfacing or hollowing out a trunk.
        let gen = WorldGen::new(0x5EED);
        let plain = ore_blocks();
        let bare = test_blocks();
        for x in -30..30 {
            for z in -30..30 {
                for y in 0..40 {
                    let with = gen.block_at(x, y, z, plain);
                    let without = gen.block_at(x, y, z, bare);
                    if with != without {
                        assert_eq!(with, Some(ORE), "at ({x},{y},{z})");
                        assert_eq!(
                            without,
                            Some(bare.stone),
                            "ore replaced something that was not stone at ({x},{y},{z})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_ore_above_its_max_y() {
        let gen = WorldGen::new(0x5EED);
        let blocks = ore_blocks();
        let max_y = blocks.ores.iter().next().unwrap().max_y;
        for x in -30..30 {
            for z in -30..30 {
                for y in (max_y + 1)..(max_y + 60) {
                    assert_ne!(
                        gen.block_at(x, y, z, blocks),
                        Some(ORE),
                        "ore above max_y at ({x},{y},{z})"
                    );
                }
            }
        }
    }

    #[test]
    fn ore_never_changes_whether_a_voxel_is_solid() {
        // The load-bearing property of §6, and the reason ore -- unlike a tree
        // -- is safe in `generate`/LOD: it is a material substitution, so
        // `is_solid` (raycast, player collision) need not know it exists. If
        // this ever fails, ore has become a structure and the three-path
        // problem is back.
        let gen = WorldGen::new(0x5EED);
        let plain = ore_blocks();
        let bare = test_blocks();
        for x in -30..30 {
            for z in -30..30 {
                for y in 0..50 {
                    assert_eq!(
                        gen.block_at(x, y, z, plain).is_some(),
                        gen.block_at(x, y, z, bare).is_some(),
                        "solidity changed at ({x},{y},{z})"
                    );
                }
            }
        }
    }

    #[test]
    fn an_ore_free_world_is_bit_identical_to_one_generated_before_ores_existed() {
        // `with_ores` is opt-in precisely so that every caller that does not
        // ask for ore -- the save fixture, the determinism harness, every
        // terrain-shape test -- generates exactly what it generated before.
        let gen = WorldGen::new(0x5EED);
        let a = gen.generate([0, 0, 0], 1, test_blocks());
        let b = gen.generate(
            [0, 0, 0],
            1,
            TerrainBlocks {
                ores: OreSet::EMPTY,
                ..test_blocks()
            },
        );
        assert!(chunks_equal(&a, &b));
    }

    #[test]
    fn the_same_seed_and_position_always_give_the_same_ore() {
        // Rule 1. The ore's seed mix comes from an FNV hash of its name rather
        // than `DefaultHasher`, which is not stable across Rust releases.
        let gen = WorldGen::new(0x5EED);
        let blocks = ore_blocks();
        let once = gen.generate([0, 0, 0], 1, blocks);
        let twice = gen.generate([0, 0, 0], 1, blocks);
        assert!(chunks_equal(&once, &twice));
        assert_eq!(
            ore_seed_mix("cubara:iron_ore"),
            ore_seed_mix("cubara:iron_ore")
        );
        assert_ne!(
            ore_seed_mix("cubara:iron_ore"),
            ore_seed_mix("cubara:coal_ore")
        );
    }

    /// **A coarse cell is never ore** (`docs/ROCK_LAYERS.md` §3): a speck of it would be a
    /// patch 2, 4 or 8 blocks wide on the wall. The land of levels 1 to 3 is, cell for
    /// cell, that of a world without ore, though its blocks do hold some.
    #[test]
    fn a_coarse_cell_is_never_ore() {
        let gen = WorldGen::new(0x5EED);
        // The node (a multiple of 128) round dry land found by rule.
        let (x0, z0) = places::dry_land(&gen);
        let origin = [x0, 0, z0].map(|v| v.div_euclid(128) * 128);
        let near = gen.generate(origin, 1, ore_blocks());
        let mut blocks = (0..Chunk::VOLUME).map(|i| near.get(i & 15, i >> 4 & 15, i >> 8));
        assert!(blocks.any(|block| block == ORE), "no ore near by");
        for level in 1..=3 {
            let v = crate::node::NodeKey::new(level, [0; 3]).cell_height_blocks();
            let ours = gen.generate_aniso(origin, 1 << level, v, ore_blocks());
            let bare = gen.generate_aniso(origin, 1 << level, v, test_blocks());
            assert!(ours == bare, "ore at level {level}");
        }
    }
}
