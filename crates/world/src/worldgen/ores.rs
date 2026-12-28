//! Ore: the material substitution that replaces deep stone (block 2.3b).

use super::*;
use crate::noise::fbm3;

/// The ores a world generates, as a fixed-size set.
///
/// **Fixed-size rather than a `Vec` because [`TerrainBlocks`] is `Copy`** and
/// is passed by value through every per-voxel path in this file; a heap
/// allocation there would be a per-voxel cost for a list that never has more
/// than a handful of entries.
///
/// Four slots rather than one deliberately: a single `Option<Iron>` would be
/// smaller, but it would make a second ore a code change instead of a data
/// file, and `REQUIREMENTS.md` #3 asks for the opposite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct OreSet {
    ores: [Option<OreGen>; MAX_ORES],
}

impl OreSet {
    /// The ore-free set: plain stone everywhere.
    pub const EMPTY: Self = Self {
        ores: [None; MAX_ORES],
    };

    /// Append an ore, ignoring it once the set is full.
    ///
    /// Silently ignoring rather than panicking, for the same reason
    /// [`TerrainBlocks::with_oak`] tolerates missing data: a world missing its
    /// fifth ore is a worse world, not a broken one, and a data file should
    /// not be able to crash the game at startup.
    pub(crate) fn push(&mut self, ore: OreGen) {
        if let Some(slot) = self.ores.iter_mut().find(|s| s.is_none()) {
            *slot = Some(ore);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &OreGen> {
        self.ores.iter().flatten()
    }

    pub fn is_empty(&self) -> bool {
        self.ores.iter().all(|s| s.is_none())
    }
}

/// How many distinct ores one world can generate. Raising it costs a few
/// bytes in a `Copy` struct and nothing else.
pub const MAX_ORES: usize = 4;

/// One ore, resolved: ids instead of names, and the tuning numbers from
/// `assets/ores/*.ron` converted from the integers the file stores.
///
/// Ore is a *material* choice, never a density one -- it replaces a solid
/// block with a different solid block. That is what keeps it out of the
/// three-path problem trees have (`PHASE2_ARCHITECTURE.md` §6): solidity is
/// identical with and without ore, so `is_solid` need not know it exists, and
/// `generate` (LOD) can include it safely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OreGen {
    pub block: BlockId,
    /// Only this material becomes ore. Rock only, so ore shows where rock does, in a
    /// cliff or a cave, and never hollows out a trunk.
    pub replaces: BlockId,
    /// The highest `y` this ore appears at: `i32::MAX` where the data names none.
    pub max_y: i32,
    /// Noise above this becomes ore, in **thousandths**, exactly as the data
    /// file stores it.
    ///
    /// Kept as the integer rather than converted at load, for two reasons that
    /// point the same way: it keeps this struct (and so [`TerrainBlocks`])
    /// `Eq`, which an `f32` field would forbid; and it puts the single
    /// IEEE-defined conversion at the one place the comparison happens, so
    /// there is no rounding step between the file and the decision. §8.5 wants
    /// that decision bit-identical across platforms.
    pub(super) threshold_milli: i32,
    /// Noise frequency per 1000 blocks. See
    /// [`threshold_milli`](Self::threshold_milli).
    pub(super) freq_milli: i32,
    /// Keeps two ores from generating in exactly the same places. Derived
    /// from the ore's name, so it is stable across runs and platforms.
    pub(super) seed_mix: u64,
}

// Ore shape. Each ore carries its own frequency and threshold from its data
// file (`assets/ores/*.ron`); what is fixed here is the *kind* of noise, which
// is an algorithm rather than a number to tune. One octave, like caves: ore
// wants compact blobs, and extra octaves only add detail far below the size of
// a single block.
pub(super) const ORE_OCTAVES: u32 = 1;

pub(super) const ORE_LACUNARITY: f32 = 2.0;

pub(super) const ORE_GAIN: f32 = 0.5;

/// Keeps ore noise from being cave noise reused -- without it, ore would line
/// every cave wall, since both would cross their thresholds in the same cells.
pub(super) const ORE_SEED_MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// A per-ore seed offset derived from its name.
///
/// FNV-1a rather than [`std::collections::hash_map::DefaultHasher`]: the
/// standard hasher is explicitly not stable across Rust releases, and a world
/// whose ore positions move when the toolchain updates would violate Rule 1 in
/// a way no test on one machine would ever catch.
pub(super) fn ore_seed_mix(name: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in name.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

impl TerrainBlocks {
    /// Add every ore in `ores`, resolved from `registry` by name.
    ///
    /// A builder rather than a parameter on [`from_registry`](Self::from_registry)
    /// for exactly the reason [`with_oak`](Self::with_oak) is one: the many
    /// callers that pin terrain shape, round-trip a save, or seed the
    /// determinism fixture keep a one-argument constructor and an ore-free
    /// world, so this change cannot move a single existing expectation. Only
    /// the callers that render or play the real world opt in.
    ///
    /// Ores are taken in **name order** ([`OreRegistry::sorted`]) and checked
    /// in that order, first match winning, so which ore wins an overlap is a
    /// property of the data and not of hash iteration order (Rule 1).
    ///
    /// An ore whose blocks are missing from `registry` is skipped, not fatal:
    /// same reasoning as `with_oak`.
    pub fn with_ores(mut self, ores: &OreRegistry, registry: &BlockRegistry) -> Self {
        for def in ores.sorted() {
            let (Some(block), Some(replaces)) =
                (registry.id_of(&def.name), registry.id_of(&def.replaces))
            else {
                continue;
            };
            self.ores.push(OreGen {
                block,
                replaces,
                max_y: def.max_y.unwrap_or(i32::MAX),
                threshold_milli: def.threshold,
                freq_milli: def.freq,
                seed_mix: ore_seed_mix(&def.name),
            });
        }
        self
    }
}

impl WorldGen {
    /// `stone`, or an ore that replaces it at this position
    /// (`PHASE2_ARCHITECTURE.md` §6).
    ///
    /// **This is a material substitution and nothing else.** It is reached
    /// only where the caller has already decided the voxel is solid and deep,
    /// and it returns a solid block in every case -- so adding an ore cannot
    /// change any world's shape, which is what lets `generate` (LOD) call it
    /// safely where the structure pass deliberately is not called at all.
    ///
    /// Returns early on an empty set, which is every test that predates block
    /// 2.3b and every world built without `with_ores`: no noise is sampled, so
    /// an ore-free world costs exactly what it did before.
    pub(super) fn ore_or(&self, x: i32, y: i32, z: i32, stone: BlockId, ores: OreSet) -> BlockId {
        if ores.is_empty() {
            return stone;
        }
        for ore in ores.iter() {
            if ore.replaces != stone || y > ore.max_y {
                continue;
            }
            let freq = ore.freq_milli as f32 * 0.001;
            let n = fbm3(
                self.seed ^ ORE_SEED_MIX ^ ore.seed_mix,
                x as f32 * freq,
                y as f32 * freq,
                z as f32 * freq,
                ORE_OCTAVES,
                ORE_LACUNARITY,
                ORE_GAIN,
            );
            if n > ore.threshold_milli as f32 * 0.001 {
                return ore.block;
            }
        }
        stone
    }
}
