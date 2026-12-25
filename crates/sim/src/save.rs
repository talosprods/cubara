//! Save/load: `level.ron` (the world header) and the save directory as a
//! whole (`docs/PHASE1_ARCHITECTURE.md` §7, issue #60).
//!
//! ```text
//! saves/<world>/
//!   level.ron                      # seed, tick, RNG, player, block id table
//!   region/r.<rx>.<ry>.<rz>.cbr    # 32×32×32 chunks = 512³ blocks
//! ```
//!
//! Lives here, in `cubara-sim`, not in `cubara-world` -- the header carries
//! tick/RNG/player state, and `cubara-world` must never know about the
//! player (§1's crate table). `cubara_world::region` owns the chunk data
//! half; this module owns the header and ties the two together. Same
//! reasoning [`crate::WorldHash`] (block 1.8) already established for why
//! this crate, not that one.

use crate::crafting::Crafting;
use crate::inventory::Inventory;
use std::collections::HashMap;
use std::path::Path;

use cubara_voxel::{
    Angle, BlockId, BlockRegistry, ChunkCoord, ItemId, ItemRegistry, ItemStack, ItemState,
};
use cubara_world::durable;
use cubara_world::fluid::{Stratum, Waiting};
use cubara_world::{region, TerrainBlocks, World, WORLDGEN_VERSION};
use serde::{Deserialize, Serialize};

use crate::player::{Player, PlayerId};
use crate::rng::WorldRng;
use crate::Sim;
use std::collections::BTreeMap;

/// `level.ron`'s own schema version -- independent of
/// [`cubara_world::region::REGION_FORMAT_VERSION`] and of
/// [`cubara_world::WORLDGEN_VERSION`]; each names a different thing that
/// can change on its own schedule.
///
/// **4:** `yaw` and `pitch` are raw binary angles (`i32`) rather than radians
/// (`f32`). A save is world state, and world state is integers
/// (`docs/RESEARCH_MULTIPLAYER.md` §3.5). A version-3 save cannot be read as a
/// version-4 one -- the fields have the same names and different meanings,
/// which is exactly the case a version number exists for.
///
/// **5:** the world holds many players (block 2.10). `player` becomes
/// `players`, a list keyed by `PlayerId`, alongside the counter that hands ids
/// out. Unlike 3 → 4 this one *is* readable backwards: a version-4 save still
/// has its single `player`, and `load_world` restores it as
/// `PlayerId::LOCAL`. Loading a version-4 world is a migration, not an error,
/// because worlds exist on disk and losing one to a format bump is not an
/// acceptable cost of adding multiplayer.
///
/// **7:** the world's list of what will happen (`docs/SEASONS.md` §8.1) is
/// saved, by name. A version-6 save loads with an empty list, and every leaf in
/// it that is an edit was placed by a player (a tree's own leaves are never
/// edits until they are broken), so loading renames those to
/// `cubara:oak_leaves_placed`, which never fall.
///
/// **8** was never written: running water and the chest were built side by
/// side, and the chest landed first.
///
/// **9:** the header holds a list of chests (`docs/ORES_AND_TOOLS.md` §12.2),
/// each with its 27 places in the order of the panel, and the chests in the
/// order of their positions. A version-7 save loads with no chests. The number
/// goes up so that a build from before the chest **refuses** a world that has
/// one (`header.format_version > FORMAT_VERSION`) instead of opening it and
/// losing what is in it.
///
/// **10:** the cells of water that still wait to be asked are saved
/// (`docs/WATER_FLOW.md` §6.6). An older save loads with none: its water stood still.
pub const FORMAT_VERSION: u16 = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedRng {
    state: u64,
    inc: u64,
}

/// One item stack, by **name** rather than by id.
///
/// Item ids are assigned per registry by sorted name (§1.2), exactly like block
/// ids -- so a save storing raw ids would silently mean *different items* the
/// moment an item file is added or removed. The header's id table exists to
/// bridge that, and this is the form every saved stack takes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedStack {
    item: String,
    count: u8,
    /// `None` for a plain stack; `Some(n)` for a tool with `n` uses left.
    durability: Option<u16>,
}

/// A furnace, by position (§7, §8.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedFurnace {
    pos: (i32, i32, i32),
    input: Option<SavedStack>,
    fuel: Option<SavedStack>,
    output: Option<SavedStack>,
    burning: u32,
    progress: u32,
}

/// A chest, by position: its 27 places in order, empty ones `None`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedChest {
    pos: (i32, i32, i32),
    places: Vec<Option<SavedStack>>,
}

/// One entry of the world's list of what will happen (`SEASONS.md` §8.1):
/// where, when, and what, by name.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedDue {
    pos: (i32, i32, i32),
    moment: u64,
    what: String,
}

/// One item lying on the ground (§10.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedEntity {
    key: u64,
    stack: SavedStack,
    pos: (i64, i64, i64),
    vel: (i64, i64, i64),
    age: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedPlayer {
    pos: (i64, i64, i64),
    vel: (i64, i64, i64),
    /// Raw binary angles (`cubara_voxel::Angle`), not radians -- a save is
    /// world state, and world state is integers (§3.5).
    yaw: i32,
    pitch: i32,
    on_ground: bool,
    /// Legacy: written `false`, ignored on load (no format change, 2026-11-09).
    free_fly: bool,
    /// Survival vs. creative. `#[serde(default)]`, like every field added
    /// after the format existed: an old save has no opinion, so it loads
    /// into survival.
    #[serde(default)]
    creative: bool,
    /// 36 entries, `None` for an empty slot. Block 2.8.
    #[serde(default)]
    inventory: Vec<Option<SavedStack>>,
    #[serde(default)]
    selected_slot: u8,
    /// The 3x3 crafting grid, its usable width, and whatever the cursor holds.
    #[serde(default)]
    grid: Vec<Option<SavedStack>>,
    #[serde(default = "default_grid_width")]
    grid_width: usize,
    #[serde(default)]
    held: Option<SavedStack>,
    /// Health in points, and the regeneration counter (§13.5). Block 2.9a.
    #[serde(default = "full_health")]
    health: u8,
    #[serde(default)]
    ticks_since_damage: u32,
    /// Breath in ticks (issue #343). `#[serde(default)]`, like every field
    /// added after the format existed: a save from before breath loads with
    /// a full one.
    #[serde(default = "full_breath")]
    breath: i16,
    /// Where death returns the player to.
    #[serde(default)]
    spawn: (i64, i64, i64),
}

/// A save written before block 2.9a has no health field; a loaded player is
/// alive and well rather than dead on arrival.
fn full_health() -> u8 {
    crate::player::MAX_HEALTH
}

/// A save written before block 3.1e has no breath; a loaded player has a full
/// one rather than none.
fn full_breath() -> i16 {
    crate::player::MAX_BREATH
}

/// A save written before block 2.8 has no grid width; 2 is the inventory's own.
fn default_grid_width() -> usize {
    2
}

/// Read the pre-2.10 `player` field, which is a bare struct rather than
/// `Some(..)`.
///
/// RON writes an `Option` as `Some(..)`/`None`, so a version-4 save -- whose
/// field predates the `Option` -- will not deserialize into one without this.
/// The alternative was to regenerate the committed fixture world as version 5,
/// which would have quietly deleted the only test that proves the migration
/// works. A committed fixture is a golden; it does not get regenerated to make
/// a test pass.
fn de_legacy_player<'de, D>(d: D) -> Result<Option<SavedPlayer>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    SavedPlayer::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedHeader {
    format_version: u16,
    worldgen_version: u32,
    seed: u64,
    tick: u64,
    rng: SavedRng,
    /// The single player, as written by format versions before block 2.10.
    ///
    /// Kept, and kept optional, purely so worlds already on disk load. A save
    /// this version writes leaves it `None` and fills `players` instead; a save
    /// from before it has it and an empty `players`, which `load_world` turns
    /// into one player at `PlayerId::LOCAL`. A migration, not a rejection --
    /// the owner has worlds on disk.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_legacy_player"
    )]
    player: Option<SavedPlayer>,
    /// Everyone in the world, by id (block 2.10). In id order, because that is
    /// the order everything else uses and a save that came back in a different
    /// one would hash differently for no reason.
    #[serde(default)]
    players: Vec<(u64, SavedPlayer)>,
    /// The next id [`Sim::join`] will hand out. Saved so a restart cannot
    /// re-issue an id this world has already used -- the same reason
    /// `EntityKey`s are restored rather than reassigned.
    #[serde(default)]
    next_player: u64,
    /// The id → name table in force when this world was saved (§3.4, §7.2).
    /// Loading resolves each name against the *current* registry, so ids
    /// may be reassigned freely between runs.
    blocks: Vec<(u16, String)>,
    /// The item id → name table, for the same reason `blocks` exists (§8.1).
    #[serde(default)]
    items: Vec<(u16, String)>,
    /// Block entities, in position order (§7). In the world header rather than
    /// the chunk payload because that is where they live in memory: keyed by
    /// world position beside `World::edits`, since chunks are regenerated from
    /// the seed on load (§7.4) and so cannot carry player state.
    #[serde(default)]
    block_entities: Vec<SavedFurnace>,
    /// Chests, in position order (format 9). Furnaces stay in
    /// `block_entities`, in the form they had.
    #[serde(default)]
    chests: Vec<SavedChest>,
    /// What will happen, and when, in the order of the places (`SEASONS.md`
    /// §8.1). An older save has none.
    #[serde(default)]
    due: Vec<SavedDue>,
    /// The cells the water's rule still has to ask, and on which tick: of the water that
    /// moves, and of what stands. An older save has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fluid_ready: Vec<(u64, [i32; 3])>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fluid_standing: Vec<(u64, [i32; 3])>,
    /// Those that wait until somebody is near; whether they are of what stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fluid_parked: Vec<(bool, [i32; 3])>,
    /// Items on the ground, and the counter that names them.
    #[serde(default)]
    entities: Vec<SavedEntity>,
    /// World state (§10.2): without it, keys would restart at 0 after a reload
    /// and two different histories could collide.
    #[serde(default)]
    next_entity_key: u64,
}

/// A save failed. Every variant names the problem.
#[derive(Debug)]
pub enum SaveError {
    Io(std::io::Error),
    Ron(ron::Error),
    Region(region::RegionError),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Io(e) => write!(f, "save I/O error: {e}"),
            SaveError::Ron(e) => write!(f, "failed to write level.ron: {e}"),
            SaveError::Region(e) => write!(f, "failed to write region files: {e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// A load failed. Every variant names the problem -- in particular the two
/// hard errors §7.2 requires: [`LoadError::UnknownBlockName`] (a name the
/// current registry doesn't know -- a removed mod) and
/// [`LoadError::WorldgenVersionMismatch`] (the generator that made this
/// world isn't the one running now, so its unedited chunks would
/// regenerate into a different shape around the player's edits, §7.4).
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    Ron(ron::de::SpannedError),
    Region(region::RegionError),
    /// This build's `level.ron` reader doesn't know this schema version.
    UnsupportedFormatVersion(u16),
    /// A block name the header's id table lists that the current registry
    /// doesn't have.
    UnknownBlockName(String),
    /// The generator that produced this world doesn't match the one
    /// running now.
    WorldgenVersionMismatch {
        expected: u32,
        found: u32,
    },
    /// A region file references a saved id the header's own table never
    /// listed -- a corrupt or hand-edited save, not a normal mismatch (that
    /// case is [`UnknownBlockName`], caught earlier, at the header).
    UnmappedChunkIds {
        chunk: ChunkCoord,
    },
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "load I/O error: {e}"),
            LoadError::Ron(e) => write!(f, "failed to parse level.ron: {e}"),
            LoadError::Region(e) => write!(f, "failed to read region files: {e}"),
            LoadError::UnsupportedFormatVersion(v) => write!(
                f,
                "level.ron format version {v} is not supported (expected {FORMAT_VERSION})"
            ),
            LoadError::UnknownBlockName(name) => write!(
                f,
                "save references block \"{name}\", which the current registry does not define \
                 (a removed mod?)"
            ),
            LoadError::WorldgenVersionMismatch { expected, found } => write!(
                f,
                "save was generated by worldgen version {found}, but this build is version \
                 {expected} -- refusing to load, since unedited chunks would regenerate \
                 differently around the player's edits"
            ),
            LoadError::UnmappedChunkIds { chunk } => write!(
                f,
                "chunk {chunk:?} references a block id not listed in level.ron's own id table \
                 (corrupt or hand-edited save)"
            ),
        }
    }
}

impl std::error::Error for LoadError {}

/// A position in the saved form: **raw sub-units**, not blocks-as-float.
///
/// Saving `f32` would throw away the precision fixed-point exists to keep, and
/// would put a float back into a file two machines must agree on.
fn to_xyz(v: cubara_voxel::FixedVec3) -> (i64, i64, i64) {
    (v.x.raw(), v.y.raw(), v.z.raw())
}

/// The inverse of [`to_xyz`].
fn from_xyz(v: (i64, i64, i64)) -> cubara_voxel::FixedVec3 {
    cubara_voxel::FixedVec3::new(
        cubara_voxel::Fixed::from_raw(v.0),
        cubara_voxel::Fixed::from_raw(v.1),
        cubara_voxel::Fixed::from_raw(v.2),
    )
}

/// A furnace slot's `(id, count)` plus the wear its tool carries, as an
/// [`ItemStack`], so the same [`to_saved`] path serialises it.
fn stack_of(
    slot: Option<(ItemId, u8)>,
    wear: Option<u16>,
    items: &ItemRegistry,
) -> Option<ItemStack> {
    let (id, count) = slot?;
    let state = wear.map_or(ItemState::None, |remaining| ItemState::Durability {
        remaining,
    });
    ItemStack::new(id, count, state, items.max_stack(id)).ok()
}

/// A live stack in its saved form, or `None` for an empty slot.
fn to_saved(stack: Option<ItemStack>, items: &ItemRegistry) -> Option<SavedStack> {
    let stack = stack?;
    Some(SavedStack {
        item: items.name_of(stack.item())?.to_string(),
        count: stack.count(),
        durability: match stack.state() {
            ItemState::Durability { remaining } => Some(remaining),
            ItemState::None => None,
        },
    })
}

/// A saved stack resolved against *this* run's registry.
///
/// **An item whose name no longer exists is dropped, not fatal.** A world should
/// survive an item being renamed or removed; refusing to load the whole save is
/// a worse answer than a missing stack, and the same stance `with_oak` and
/// `with_ores` take for missing data.
///
/// **A stack bigger than this run's `max_stack` is never deleted.** An asset
/// edit that lowers a limit (64 to 16) used to make every saved stack above it
/// fail `ItemStack::new` and vanish without a word. Now the slot gets as many as
/// fit and the rest goes into `excess`, in stacks that each fit, for the caller
/// to put somewhere: a player's free inventory slots, or failing that the floor.
fn from_saved(
    saved: &Option<SavedStack>,
    items: &ItemRegistry,
    excess: &mut Vec<ItemStack>,
) -> Option<ItemStack> {
    let saved = saved.as_ref()?;
    let Some(id) = items.id_of(&saved.item) else {
        log::warn!("save names unknown item {:?}; dropping it", saved.item);
        return None;
    };
    let state = match saved.durability {
        Some(remaining) => ItemState::Durability { remaining },
        None => ItemState::None,
    };
    // A limit of zero would make the item unrepresentable; one is the floor.
    let max = items.max_stack(id).max(1);
    if saved.count == 0 {
        return None;
    }
    // State implies a stack of one, so a (corrupt) counted tool is one tool in
    // the slot and the rest are singles; stateless stacks split by `max`.
    let fits = if state == ItemState::None {
        saved.count.min(max)
    } else {
        1
    };
    if fits < saved.count {
        log::warn!(
            "saved stack of {} x{} exceeds the stack limit {max}; keeping {fits},              moving the other {} elsewhere",
            saved.item,
            saved.count,
            saved.count - fits
        );
        let mut left = saved.count - fits;
        while left > 0 {
            let n = if state == ItemState::None {
                left.min(max)
            } else {
                1
            };
            if let Ok(st) = ItemStack::new(id, n, state, max) {
                excess.push(st);
            }
            left -= n;
        }
    }
    ItemStack::new(id, fits, state, max).ok()
}

/// One player, as the save format holds them.
///
/// Lifted out of the header's construction when version 6 gave players their
/// own files -- the same fields, written to a different place.
fn saved_player(p: &Player, items: &ItemRegistry) -> SavedPlayer {
    SavedPlayer {
        pos: to_xyz(p.pos),
        vel: to_xyz(p.velocity),
        yaw: p.yaw.raw(),
        pitch: p.pitch.raw(),
        on_ground: p.on_ground,
        // The format keeps a `free_fly` field it no longer has a use for; a
        // spectating player's save stores the frozen body, never the camera.
        free_fly: false,
        creative: p.creative,
        inventory: (0..crate::inventory::SLOT_COUNT)
            .map(|i| to_saved(p.inventory.slot(i), items))
            .collect(),
        selected_slot: p.inventory.selected_slot(),
        grid: (0..cubara_voxel::MAX_GRID * cubara_voxel::MAX_GRID)
            .map(|i| to_saved(p.crafting.cell(i), items))
            .collect(),
        grid_width: p.crafting.width(),
        held: to_saved(p.crafting.held(), items),
        health: p.health,
        ticks_since_damage: p.ticks_since_damage,
        breath: p.breath,
        spawn: to_xyz(p.spawn),
    }
}

/// Save `sim`/`world` to `dir` (created if it doesn't exist): `level.ron`
/// plus one region file per dirty region under `dir/region/`. `registry`
/// supplies the block id → name table (§7.2) and `items` the item one (§8.1);
/// `blocks` is what [`cubara_world::World::edited_chunk_at`] resolves
/// grass/soil/stone against, same as everywhere else that materializes a chunk.
pub fn save_world(
    dir: &Path,
    sim: &Sim,
    world: &World,
    registry: &BlockRegistry,
    items: &ItemRegistry,
    blocks: TerrainBlocks,
) -> Result<(), SaveError> {
    plan_save(dir, sim, world, registry, items, blocks)?.commit()
}

/// The header, as it is about to be written.
fn build_header(
    sim: &Sim,
    world: &World,
    registry: &BlockRegistry,
    items: &ItemRegistry,
) -> SavedHeader {
    let blocks_table: Vec<(u16, String)> = registry
        .ids()
        .filter_map(|id| registry.name_of(id).map(|name| (id.0, name.to_string())))
        .collect();
    let (mut fluid_ready, mut fluid_standing, mut fluid_parked) = (vec![], vec![], vec![]);
    for Waiting { stratum, due, at } in world.fluids().waiting() {
        match (due, stratum) {
            (Some(due), Stratum::Moving) => fluid_ready.push((due, at)),
            (Some(due), Stratum::Standing) => fluid_standing.push((due, at)),
            (None, _) => fluid_parked.push((stratum == Stratum::Standing, at)),
        }
    }

    SavedHeader {
        format_version: FORMAT_VERSION,
        worldgen_version: WORLDGEN_VERSION,
        seed: world.seed(),
        tick: sim.tick,
        rng: SavedRng {
            state: sim.rng.state,
            inc: sim.rng.inc,
        },
        // Nothing writes the pre-2.10 single-player field any more; it exists
        // only so an older save still parses.
        player: None,
        // Empty since version 6: players live in `players/<id>.ron` now, one
        // file each, so saving one does not rewrite all of them. The field
        // stays so a version-5 save still parses.
        players: Vec::new(),
        next_player: sim.next_player_id(),
        blocks: blocks_table,
        items: items
            .ids()
            .filter_map(|id| items.name_of(id).map(|n| (id.0, n.to_string())))
            .collect(),
        block_entities: world
            .block_entities()
            .filter_map(|(pos, e)| Some((pos, e.furnace()?)))
            .map(|(pos, f)| SavedFurnace {
                pos: (pos[0], pos[1], pos[2]),
                input: to_saved(stack_of(f.input, f.input_wear, items), items),
                fuel: to_saved(stack_of(f.fuel, f.fuel_wear, items), items),
                output: to_saved(stack_of(f.output, None, items), items),
                burning: f.burning,
                progress: f.progress,
            })
            .collect(),
        chests: world
            .block_entities()
            .filter_map(|(pos, e)| Some((pos, e.chest()?)))
            .map(|(pos, c)| SavedChest {
                pos: (pos[0], pos[1], pos[2]),
                places: c
                    .places
                    .iter()
                    .map(|p| {
                        let p = (*p)?;
                        to_saved(stack_of(Some((p.item, p.count)), p.wear, items), items)
                    })
                    .collect(),
            })
            .collect(),
        due: world
            .due()
            .iter()
            .map(|(pos, moment, what)| SavedDue {
                pos: (pos[0], pos[1], pos[2]),
                moment,
                what: what.name().to_string(),
            })
            .collect(),
        fluid_ready,
        fluid_standing,
        fluid_parked,
        entities: sim
            .entities
            .sorted()
            .into_iter()
            .filter_map(|(key, d)| {
                Some(SavedEntity {
                    key: key.0,
                    stack: to_saved(Some(d.stack), items)?,
                    pos: to_xyz(d.pos),
                    vel: to_xyz(d.velocity),
                    age: d.age,
                })
            })
            .collect(),
        next_entity_key: sim.entities.next_key(),
    }
}

/// Everything a save is about to write, and everything it is about to delete.
///
/// Block 2.15. Produced on whichever thread owns the world -- it borrows the
/// `Sim` and the `World` -- and [`committed`](SavePlan::commit) anywhere,
/// because by then it is only bytes and paths. That split is what lets a server
/// encode inside its tick and write outside it: the disk is the part whose
/// latency is unbounded, and a tick loop that waits on it stalls for however
/// long the filesystem feels like taking.
///
/// **Serialising still happens on the caller's thread.** Only the writing
/// moves. Doing better would need an owned snapshot of the world, and the
/// cheapest honest one is an `Arc` clone whose next edit deep-copies the world
/// -- a bigger change with a real cost, and not this block's.
#[derive(Debug)]
pub struct SavePlan {
    /// The world's folder.
    dir: std::path::PathBuf,
    /// Written in order, each atomically.
    files: Vec<(std::path::PathBuf, Vec<u8>)>,
    /// Removed after the writes: players who left, and debris from an
    /// interrupted save.
    remove: Vec<std::path::PathBuf>,
}

impl SavePlan {
    /// Carry it out. Safe to run on another thread -- it holds no borrow of the
    /// world it came from.
    pub fn commit(self) -> Result<(), SaveError> {
        for (path, bytes) in &self.files {
            durable::write_atomic(path, bytes).map_err(SaveError::Io)?;
        }
        for path in &self.remove {
            // Already gone is the outcome this wanted, not a failure.
            if let Err(e) = std::fs::remove_file(path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(SaveError::Io(e));
                }
            }
        }
        Ok(())
    }

    /// The folder the world is written in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// How many files this will write. For tests and for logging.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }
}

/// Work out what [`save_world`] would write, without writing any of it.
pub fn plan_save(
    dir: &Path,
    sim: &Sim,
    world: &World,
    registry: &BlockRegistry,
    items: &ItemRegistry,
    blocks: TerrainBlocks,
) -> Result<SavePlan, SaveError> {
    std::fs::create_dir_all(dir).map_err(SaveError::Io)?;
    std::fs::create_dir_all(players_dir(dir)).map_err(SaveError::Io)?;
    let header = build_header(sim, world, registry, items);

    // Regions, then players, then the header. The order is not arbitrary:
    // `level.ron` carries the world-level tick and RNG, so writing it last
    // means a crash mid-save leaves a header that is *older* than the chunk
    // data beside it. That world loads and replays a few ticks; the reverse --
    // a header claiming a tick the regions have not reached -- would be a world
    // asserting a state nothing on disk supports.
    //
    // This is a bound, not transactional saving. The save is several files and
    // they are not written as one unit; see the block's issue for what that
    // costs and why a journal is a different block.
    let mut files =
        region::plan_regions(&dir.join("region"), world, blocks).map_err(SaveError::Region)?;
    let (player_files, remove) = plan_players(dir, sim, items)?;
    files.extend(player_files);

    let text = ron::ser::to_string_pretty(&header, ron::ser::PrettyConfig::default())
        .map_err(SaveError::Ron)?;
    files.push((dir.join("level.ron"), text.into_bytes()));
    Ok(SavePlan {
        dir: dir.to_path_buf(),
        files,
        remove,
    })
}

/// The directory holding one file per player (version 6).
fn players_dir(dir: &Path) -> std::path::PathBuf {
    dir.join("players")
}

/// One file per player, and nobody else's.
///
/// Files for players who are no longer in the world are **removed**. Leaving
/// them would resurrect anyone who ever logged in the next time the world
/// loaded, complete with their inventory -- a duplication bug that would look
/// like a gameplay feature.
#[allow(clippy::type_complexity)]
fn plan_players(
    dir: &Path,
    sim: &Sim,
    items: &ItemRegistry,
) -> Result<(Vec<(std::path::PathBuf, Vec<u8>)>, Vec<std::path::PathBuf>), SaveError> {
    let here = players_dir(dir);

    let mut files = Vec::new();
    let mut keep: Vec<String> = Vec::new();
    for (id, p) in sim.players() {
        let saved = saved_player(p, items);
        let text = ron::ser::to_string_pretty(&saved, ron::ser::PrettyConfig::default())
            .map_err(SaveError::Ron)?;
        let name = format!("{}.ron", id.0);
        files.push((here.join(&name), text.into_bytes()));
        keep.push(name);
    }

    let mut remove = Vec::new();
    if here.is_dir() {
        for entry in std::fs::read_dir(&here).map_err(SaveError::Io)? {
            let entry = entry.map_err(SaveError::Io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // Debris from an interrupted write goes too: it is not a player and
            // it is not a file anything should read.
            if durable::is_temp(&name) || (name.ends_with(".ron") && !keep.contains(&name)) {
                remove.push(entry.path());
            }
        }
    }
    Ok((files, remove))
}

/// Read every `players/<id>.ron`, in id order.
///
/// Order matters for the same reason it does everywhere else here: the map is a
/// `BTreeMap` and directory iteration is not sorted, so the ids are parsed and
/// sorted rather than trusted to arrive in a useful sequence (Rule 1).
fn load_players(dir: &Path) -> Result<Vec<(u64, SavedPlayer)>, LoadError> {
    let here = players_dir(dir);
    if !here.is_dir() {
        return Ok(Vec::new());
    }
    let mut found: Vec<(u64, SavedPlayer)> = Vec::new();
    for entry in std::fs::read_dir(&here).map_err(LoadError::Io)? {
        let entry = entry.map_err(LoadError::Io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if durable::is_temp(&name) {
            continue;
        }
        let Some(id) = name
            .strip_suffix(".ron")
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        let text = std::fs::read_to_string(entry.path()).map_err(LoadError::Io)?;
        let saved: SavedPlayer = ron::from_str(&text).map_err(LoadError::Ron)?;
        found.push((id, saved));
    }
    found.sort_by_key(|(id, _)| *id);
    Ok(found)
}

/// Load a world saved by [`save_world`]. Regenerates every chunk
/// [`cubara_world::World::dirty_chunks`] didn't cover (§7.4's whole point);
/// `registry`/`blocks` play the same role as in `save_world`, resolved
/// against *this* run's registry, which need not assign the same ids the
/// save was made with -- that's exactly what the header's id table exists
/// to bridge (§7.2).
/// One saved player, back into a live one.
///
/// Split out of `load_world` in block 2.10: it now runs once per player rather
/// than once per world, and a loop body that long inside an already long
/// function is how the two drift apart.
///
/// Stacks that no longer fit their slot (see [`from_saved`]) go into this
/// player's free inventory slots; whatever does not fit there is appended to
/// `spill` with the player's position, for the caller to drop on the floor.
fn restore_player(
    s: &SavedPlayer,
    items: &ItemRegistry,
    spill: &mut Vec<(cubara_voxel::FixedVec3, ItemStack)>,
) -> Player {
    let mut excess = Vec::new();
    let mut player = Player {
        pos: from_xyz(s.pos),
        velocity: from_xyz(s.vel),
        on_ground: s.on_ground,
        // `s.free_fly` is ignored: it is a flag from before the play modes, and
        // loading always starts in the normal mode, at the body.
        spectating: None,
        creative: s.creative,
        yaw: Angle::from_raw(s.yaw),
        pitch: Angle::from_raw(s.pitch),
        // Block 2.8: restored by name, so a registry that assigns different ids
        // this run still lands the right items in the right slots (§8.1).
        inventory: {
            let mut inv = Inventory::new();
            for (i, saved) in s.inventory.iter().enumerate() {
                inv.set_slot(i, from_saved(saved, items, &mut excess));
            }
            inv.select(s.selected_slot);
            inv
        },
        health: s.health,
        ticks_since_damage: s.ticks_since_damage,
        // Inside the range the tick keeps it in, whatever the file says: a
        // save is a file somebody can edit.
        breath: s
            .breath
            .clamp(1 - crate::player::DROWN_INTERVAL, crate::player::MAX_BREATH),
        // Transient and derived (§13.3): a loaded world starts the player on
        // the ground, and carrying a half-completed fall across a reload would
        // be a fall the player never made.
        fall_distance: cubara_voxel::Fixed::ZERO,
        spawn: from_xyz(s.spawn),
        crafting: {
            let mut c = Crafting::new(s.grid_width);
            for (i, saved) in s.grid.iter().enumerate() {
                c.set_cell(i, from_saved(saved, items, &mut excess));
            }
            c.set_held(from_saved(&s.held, items, &mut excess));
            c
        },
        // Recomputed by the first tick; not part of saved state.
        target: None,
    };
    for stack in excess {
        if let Some(rest) = player.inventory.add(stack, items) {
            spill.push((player.pos, rest));
        }
    }
    player
}

pub fn load_world(
    dir: &Path,
    registry: &BlockRegistry,
    items: &ItemRegistry,
    blocks: TerrainBlocks,
) -> Result<(Sim, World), LoadError> {
    load_world_into(dir, registry, items, blocks, World::with_seed)
}

/// [`load_world`] into the world that `unedited` makes of the save's seed: the edits
/// of a save stand against the blocks its own world was made with.
pub fn load_world_into(
    dir: &Path,
    registry: &BlockRegistry,
    items: &ItemRegistry,
    blocks: TerrainBlocks,
    unedited: impl FnOnce(u64) -> World,
) -> Result<(Sim, World), LoadError> {
    let text = std::fs::read_to_string(dir.join("level.ron")).map_err(LoadError::Io)?;
    let header: SavedHeader = ron::from_str(&text).map_err(LoadError::Ron)?;

    // Version 4 is readable: it is this format with one player instead of a
    // list, and the only difference is where that player is found. Anything
    // older is not -- 3 -> 4 changed what `yaw` *means*, which no amount of
    // defaulting can repair.
    const OLDEST_READABLE: u16 = 4;
    if header.format_version > FORMAT_VERSION || header.format_version < OLDEST_READABLE {
        return Err(LoadError::UnsupportedFormatVersion(header.format_version));
    }
    if header.worldgen_version != WORLDGEN_VERSION {
        return Err(LoadError::WorldgenVersionMismatch {
            expected: WORLDGEN_VERSION,
            found: header.worldgen_version,
        });
    }

    let mut remap: HashMap<u16, BlockId> = HashMap::with_capacity(header.blocks.len());
    for (saved_id, name) in &header.blocks {
        let runtime_id = registry
            .id_of(name)
            .ok_or_else(|| LoadError::UnknownBlockName(name.clone()))?;
        remap.insert(*saved_id, runtime_id);
    }

    let mut world = World::with_seed(header.seed);

    let region_dir = dir.join("region");
    if region_dir.is_dir() {
        for entry in std::fs::read_dir(&region_dir).map_err(LoadError::Io)? {
            let entry = entry.map_err(LoadError::Io)?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(region_coord) = region::parse_region_file_name(&name) else {
                continue;
            };
            let chunks =
                region::read_region_file(&entry.path(), region_coord).map_err(LoadError::Region)?;
            for (coord, chunk) in chunks {
                let remapped = chunk
                    .remap_ids(|id| remap.get(&id.0).copied())
                    .ok_or(LoadError::UnmappedChunkIds { chunk: coord })?;
                world.load_chunk_edits(coord, &remapped, blocks);
            }
        }
    }

    // A leaf that is an edit, in a world from before the list, was placed by a
    // player (`SEASONS.md` §8.4): it never falls.
    if header.format_version < 7 {
        if let (Some(from), Some(to)) = (
            registry.id_of("cubara:oak_leaves"),
            registry.id_of("cubara:oak_leaves_placed"),
        ) {
            world.rename_edits(from, to);
        }
    }
    // What was due, by name; an entry this build cannot read is dropped rather
    // than guessed at.
    for d in &header.due {
        if let Some(what) = cubara_world::due::What::from_name(&d.what) {
            world
                .due_mut()
                .insert([d.pos.0, d.pos.1, d.pos.2], d.moment, what);
        }
    }

    let due = |stratum| move |&(due, at): &(u64, _)| (stratum, Some(due), at);
    let ready = header.fluid_ready.iter().map(due(Stratum::Moving));
    let standing = header.fluid_standing.iter().map(due(Stratum::Standing));
    let parked = header.fluid_parked.iter().map(|&(stands, at)| {
        let stratum = if stands {
            Stratum::Standing
        } else {
            Stratum::Moving
        };
        (stratum, None, at)
    });
    for (stratum, due, at) in ready.chain(standing).chain(parked) {
        world.fluids_mut().wait(Waiting { stratum, due, at });
    }

    // Version 4 wrote one player and no list; version 5 wrote the list in the
    // header; version 6 writes a file each. Read whichever is there, and land
    // all three on the same shape -- this branch already had two cases, and a
    // format that keeps loading its own history is what makes a version bump a
    // safe thing to do rather than an event.
    let from_files = load_players(dir)?;
    let saved_players: Vec<(u64, &SavedPlayer)> = if !from_files.is_empty() {
        // Version 6: one file each.
        from_files.iter().map(|(id, p)| (*id, p)).collect()
    } else if !header.players.is_empty() {
        header.players.iter().map(|(id, p)| (*id, p)).collect()
    } else if let Some(p) = header.player.as_ref() {
        vec![(PlayerId::LOCAL.0, p)]
    } else {
        // A version-5 save with nobody in it. Legitimate -- a dedicated server
        // whose last player left -- and not an error.
        Vec::new()
    };

    // Items that no longer fit a stack limit and had nowhere to go: dropped on
    // the floor after the world is built, never deleted.
    let mut spill: Vec<(cubara_voxel::FixedVec3, ItemStack)> = Vec::new();
    let players: BTreeMap<PlayerId, Player> = saved_players
        .iter()
        .map(|(id, s)| (PlayerId(*id), restore_player(s, items, &mut spill)))
        .collect();

    // Never below what the ids already in use demand: a counter that came back
    // low would re-issue a live id, and `PlayerId` promises it never does.
    let next_player = header
        .next_player
        .max(players.keys().map(|id| id.0 + 1).max().unwrap_or(0));

    let mut sim = Sim {
        tick: header.tick,
        rng: WorldRng {
            state: header.rng.state,
            inc: header.rng.inc,
        },
        players,
        next_player,
        entities: {
            // Block 2.8. Keys are restored as saved, not reassigned: an
            // `EntityKey` that came back would let two different histories hash
            // alike (§10.2).
            let mut e = crate::Entities::default();
            for saved in &header.entities {
                let mut excess = Vec::new();
                let Some(stack) = from_saved(&Some(saved.stack.clone()), items, &mut excess) else {
                    continue;
                };
                for st in excess {
                    spill.push((from_xyz(saved.pos), st));
                }
                e.restore_item(
                    crate::EntityKey(saved.key),
                    crate::DroppedItem {
                        stack,
                        pos: from_xyz(saved.pos),
                        velocity: from_xyz(saved.vel),
                        age: saved.age,
                        // Recomputed on the first tick rather than saved: it is
                        // derived from the terrain under it, which is
                        // regenerated anyway.
                        on_ground: false,
                    },
                );
            }
            e.set_next_key(header.next_entity_key);
            e
        },
    };

    // Block entities, after the edits that placed their blocks (§7, §8.2).
    // Restored by name like everything else, and in the order the file lists
    // them -- which `save_world` wrote in position order, so the `BTreeMap` this
    // fills comes out identical either way.
    for f in &header.block_entities {
        let pos = [f.pos.0, f.pos.1, f.pos.2];
        world.add_furnace(pos);
        if let Some(furnace) = world.furnace_at_mut(pos) {
            let above = cubara_voxel::FixedVec3::from_blocks(pos[0], pos[1] + 1, pos[2]);
            let mut excess = Vec::new();
            let slot = |s: &Option<SavedStack>, excess: &mut Vec<ItemStack>| {
                from_saved(s, items, excess).map(|st| (st.item(), st.count()))
            };
            let wear = |s: &Option<SavedStack>| {
                from_saved(s, items, &mut Vec::new()).and_then(|st| match st.state() {
                    ItemState::Durability { remaining } => Some(remaining),
                    ItemState::None => None,
                })
            };
            furnace.input = slot(&f.input, &mut excess);
            furnace.input_wear = wear(&f.input);
            furnace.fuel = slot(&f.fuel, &mut excess);
            furnace.fuel_wear = wear(&f.fuel);
            furnace.output = slot(&f.output, &mut excess);
            furnace.burning = f.burning;
            furnace.progress = f.progress;
            spill.extend(excess.into_iter().map(|st| (above, st)));
        }
    }

    // Chests, in the order the file lists them (position order). A place whose
    // item this build does not know is dropped like any saved stack; one
    // bigger than its stack limit goes to the floor above, never deleted.
    for ch in &header.chests {
        let pos = [ch.pos.0, ch.pos.1, ch.pos.2];
        world.add_chest(pos);
        let above = cubara_voxel::FixedVec3::from_blocks(pos[0], pos[1] + 1, pos[2]);
        let mut excess = Vec::new();
        if let Some(chest) = world.chest_at_mut(pos) {
            for (i, saved) in ch
                .places
                .iter()
                .take(cubara_world::CHEST_PLACES)
                .enumerate()
            {
                chest.places[i] =
                    from_saved(saved, items, &mut excess).map(|st| cubara_world::ChestStack {
                        item: st.item(),
                        count: st.count(),
                        wear: match st.state() {
                            ItemState::Durability { remaining } => Some(remaining),
                            ItemState::None => None,
                        },
                    });
            }
        }
        spill.extend(excess.into_iter().map(|st| (above, st)));
    }

    for (pos, stack) in spill {
        sim.entities
            .spawn_item(stack, pos, cubara_voxel::FixedVec3::ZERO);
    }

    Ok((sim, world))
}
