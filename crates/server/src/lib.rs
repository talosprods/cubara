//! The authoritative half: the world, the simulation, and everything that
//! decides what is true.
//!
//! # Why this is its own crate
//!
//! `docs/RESEARCH_MULTIPLAYER.md` §3.3: multiplayer here is one architecture in
//! two deployments — private play runs the server **in-process**, public runs it
//! **standalone**. A crate is what makes the second one real. While `Server`
//! lived in `crates/app` it was correct by *content* (it imports no `wgpu`) and
//! wrong by *construction*: anything that linked it also linked a windowing
//! library and a graphics API, so a headless host had to install a GPU stack for
//! a process that will never draw a pixel.
//!
//! This is `ARCHITECTURE.md` Rule 4 collecting its debt. "The simulation runs
//! with no GPU" was written so a dedicated server would be possible without a
//! rewrite; the rewrite it saved is this file staying exactly as it was and only
//! its `Cargo.toml` changing.
//!
//! # What is not here yet
//!
//! **Networking.** No sockets, no protocol, no players connecting. `Action` and
//! `Effect` (§8.3) are the messages that will cross a socket, and
//! [`headless::run`] is the loop that will service one — but today the only
//! client is in the same process. `cubara-server` runs a world; it does not yet
//! run a *shared* one. Saying otherwise would be the kind of plausible-sounding
//! invention that looks decided.
//!
//! Also missing: the client-side replica world (§8.2).

pub mod assets;
pub mod clock;
pub mod coordinator;
mod fluid;
mod growth;
pub mod headless;
mod homes;
pub mod join;
pub mod net;
pub mod others;
pub mod predict;
pub mod shard;
pub mod view;
pub mod wire;

pub use fluid::FluidTick;
pub use homes::set_aside_as;

use cubara_sim::{Crafting, InputFrame, Player, PlayerId, PlayerInputs, PlayerState, Sim, SlotRef};
use cubara_voxel::{
    Angle, BlockRegistry, ChunkCoord, ItemRegistry, RecipeBook, SmeltBook, Station,
};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::view::ClientView;

use cubara_sim::REACH;

/// Half the space diagonal of a unit cube: how much further than `REACH` the
/// *centre* of a legitimately reachable block can be. See
/// [`Server::within_reach`].
const HALF_DIAGONAL: f32 = 0.866_025_4;
use cubara_voxel::{BlockId, DropRule, Face, FixedVec3, Interact, ItemId, ItemStack, ItemState};
use cubara_world::{
    placed_edits, BlockEntity, ChestStack, ChunkEdits, ChunkState, Furnace, SmeltCtx,
    TerrainBlocks, TimedProcess, World, SEA_LEVEL,
};

/// Everything the simulation is authoritative about.
///
/// The registries are here because the server decides what a block *means* —
/// what it drops, what tier it needs, how long it takes to break. A client
/// needs the same definitions to draw and to predict, and will be given them;
/// it does not get to disagree about them.
/// A break part-way through (`PHASE2_ARCHITECTURE.md` §4.3).
///
/// Keyed by the block position *and* the tool: change either and the progress
/// is dropped rather than carried over, which is what "abandoned, not banked"
/// means in practice.
///
/// **On the server since block 2.14.** It lived on `Game` until then, which
/// meant the ~30 ticks stone takes were counted only by the client — and
/// `Action::Break` broke a block the instant it arrived. A client that sent the
/// action itself skipped mining entirely. Time spent is authority like any
/// other rule about what the world does, so it is counted where the world is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mining {
    block: [i32; 3],
    /// The item id held when this break started, so switching tools restarts.
    /// `None` for a bare hand.
    tool: Option<cubara_voxel::ItemId>,
    /// Work done so far, in the same units as the block's `hardness`. One tick
    /// adds the tool's `speed`, so reaching `hardness` takes exactly
    /// `ceil(hardness / speed)` ticks — §4.3's formula, without a division.
    progress: u32,
}

/// How long the button is held in Creative before the next block goes, in
/// ticks: a quarter of a second, as in the classic voxel game. PROVISIONAL.
const CREATIVE_REPEAT_TICKS: u32 = 14;

/// How far from the origin column, in blocks, spawn looks for open ground.
const SPAWN_SEARCH_RADIUS: i32 = 64;

/// Spacing of the square rings spawn walks out from the origin to find land,
/// and how far out it goes, in blocks (#350 decision 8). **Chosen, not
/// derived**: the coast lies within 12 km (median), 33 km (90%) and 84 km at
/// most of the origin over 6,000 seeds, so 64 km reaches land from every seed
/// the lead measured.
const SPAWN_LAND_STEP: i32 = 256;
const SPAWN_LAND_REACH: i32 = 65_536;

/// How spawn picks the gentlest of the nearby land (#350 decision 9): of the
/// first `SPAWN_CANDIDATES` land points of the rings (no pit opening within
/// `SPAWN_NO_PIT_REACH` of them), the one with the lowest relief, the first in
/// ring order on a tie, and the walk stops early at `SPAWN_GENTLE_ENOUGH`. The
/// relief is that of **the nodes of map level 3** within `SPAWN_GENTLE_REACH`
/// each way: the highest less the lowest of the 64. (Until #357 it was read off the
/// ground of 81 columns, which is far dearer: each is a plane fitted through 25 of
/// those nodes, and turned through the layers of the rock.) **Chosen, not derived**:
/// the world has no flat land (the relief over 500 random dry places within
/// 16 km is 41 at the 5th percentile and 71 at the median on the default
/// seed; 23 / 47 on another map), so this takes the gentlest there is in
/// reach instead of asking for a fixed bar a seed may miss. 24 is the 5th
/// percentile of two of the four maps measured. The candidates are
/// `SPAWN_LAND_STEP` apart: 1,024 apart (8 km instead of 2) came out no lower
/// over 20 mixes (503 summed best relief against 447).
const SPAWN_CANDIDATES: u32 = 64;
const SPAWN_GENTLE_ENOUGH: i32 = 24;
const SPAWN_GENTLE_REACH: i32 = 128;
const SPAWN_NO_PIT_REACH: i32 = 32;

/// **By a coast where that is gentle** (#350 decision 9: the start is gentle, by a coast,
/// with mountains in reach): of the candidates, those of `SPAWN_GENTLE` relief or less
/// with the sea within `SPAWN_COAST_REACH` along both axes come before all others. Until
/// #357 the relief alone decided, and the flat land was the coast's. With the rock in the
/// climb a mountain has benches: on the default world the flattest candidates (relief 34
/// to 49) lie 300 to 570 high and 5,500 to 7,500 blocks from the sea, beside 50 on the
/// coast. While none of the first `SPAWN_CANDIDATES` is one, the walk goes on to
/// `SPAWN_COAST_CANDIDATES`. **Chosen, not derived**: the corner of the largest ring is
/// 4,950 off. The sea is looked for at places `SPAWN_COAST_STEP` apart.
const SPAWN_GENTLE: i32 = 60;
const SPAWN_COAST_CANDIDATES: u32 = 512;
const SPAWN_COAST_REACH: i32 = 3_500;
const SPAWN_COAST_STEP: usize = 500;

/// How far above the sea a column must stand for spawn to count it land.
const SPAWN_LAND_ABOVE_SEA: i32 = 2;

/// **The search goes over the coarse ground first** (#350): asking a column's
/// ground makes its level-3 region (2,048 blocks), and with the origin at sea
/// the rings go out to the coast -- 140 regions at the median distance, 1,040
/// at 33 km, 3,900 at 84 km. A column whose ground on map level 1 (a quad of
/// `SPAWN_COARSE_QUAD` blocks, one region of it 131 km) is more than
/// `SPAWN_COARSE_MARGIN` blocks under the land bar is not asked about on the
/// fine ground. **Measured, not derived**: over 12 seeds and 25,921 columns of
/// 256 apart each (311,000 in all, out to 20 km), no column with fine ground at the bar or
/// above had coarse ground under the bar at all (the largest shortfall was 0);
/// 16 blocks is room to spare on that.
const SPAWN_COARSE_QUAD: i32 = 2048;
const SPAWN_COARSE_MARGIN: i32 = 16;

/// **The climate is asked before the fine ground too** (#361 decision 5): a
/// land point is a candidate only where it is temperate at the ground it
/// stands on, and the walk across a desert or an ice field to the nearest
/// temperate land must not make a level-3 region for every land point on the
/// way. So a point is asked about on the fine ground only if it could be
/// temperate at a height within `SPAWN_TEMPERATE_MARGIN` blocks of its coarse
/// ground (`Climate::is_temperate_between`, exact for that range); the fine
/// ground then decides. **Measured, not derived**: over 17 seeds and 206,000
/// land points 256 apart out to 16 km, the fine ground stood between 200
/// blocks under and 305 over the coarse one (p99.9: 205 over); 512 is room to
/// spare. A margin too small would only pass over a temperate point the fine
/// ground would have taken, never let a cold or hot one in: the fine ground
/// is asked before anything is chosen.
const SPAWN_TEMPERATE_MARGIN: i32 = 512;

/// How far out the search for temperate land walks its rings, in blocks: twice
/// as far as land alone (`SPAWN_LAND_REACH`), because a cold or dry zone can be
/// wider than that. **Measured, not derived**: over 1,000 seeds the nearest
/// temperate land lay within 64 km of the origin for 999, and 75 km off for
/// seed 639 (a desert); 128 km is room to spare. A point costs a few noise
/// samples until its noise allows a temperate climate
/// (`climate::may_be_temperate_above_sea`), so the walk is cheap where it is
/// long.
const SPAWN_TEMPERATE_REACH: i32 = 131_072;

// The candidates of the rings are points of the climate's lattice, whose
// climate is the point's own and not a mix of four: the first question asked
// of them relies on it.
const _: () = assert!(SPAWN_LAND_STEP % cubara_world::climate::LATTICE == 0);

/// Blocks above the surface that must be free of solids for spawn to count it
/// open: the tallest tree and then some.
const SPAWN_CLEARANCE: i32 = 32;

pub struct Server {
    /// The world being simulated. Behind an [`Arc`] so meshing jobs can carry
    /// the exact snapshot they were queued against; an edit publishes a new one.
    pub world: Arc<World>,
    pub sim: Sim,
    /// Which player this server's *local* client drives, if it has one.
    ///
    /// **`None` on a dedicated server**, and that is the whole point of the
    /// `Option`. Block 2.10 wrote "a dedicated server has many players and no
    /// local one" in this comment and then made the field a bare `PlayerId`, so
    /// the sentence was a promise rather than a fact: a listening server kept a
    /// motionless `PlayerId(0)` standing on spawn, and told every client about
    /// it every tick. Found over a real LAN, where it showed up as a ghost.
    ///
    /// The methods that say "the local client" — [`apply`](Self::apply),
    /// [`snapshot`](Self::snapshot), [`break_at`](Self::break_at),
    /// [`drain_effects`](Self::drain_effects) — now require one, loudly. A
    /// dedicated server has no business calling them and should use the
    /// `_as`/`_for` variants that name a player.
    pub local: Option<PlayerId>,
    /// Where the last [`load_from`](Self::load_from) put a world it could not
    /// open, until somebody has been told.
    pub set_aside: Option<std::path::PathBuf>,
    /// The players a client is connected for.
    pub(crate) driven: std::collections::BTreeSet<PlayerId>,
    /// Ticks until somebody in Creative who holds the button breaks the next.
    creative_wait: std::collections::BTreeMap<PlayerId, u32>,
    /// The furnaces' blocks, each with the block it is while it burns
    /// (`docs/LIGHT.md` step 9): [`tick_furnaces`](Self::tick_furnaces) keeps
    /// a furnace's block to its fire. Empty until the blocks are known.
    lit_twins: Vec<(BlockId, BlockId)>,
    /// How far from a log the leaves of each kind of tree hold. Empty until the blocks are
    /// known.
    pub(crate) leaf_reach: growth::LeafReach,
    pub blocks_registry: Option<Arc<BlockRegistry>>,
    pub terrain: Option<TerrainBlocks>,
    pub items: Option<ItemRegistry>,
    pub recipes: Option<RecipeBook>,
    pub smelting: Option<SmeltBook>,
    /// The chunk the simulation radius was last updated around (§11). Which
    /// chunks tick is an authority question, so it lives here.
    pub sim_centre: Option<ChunkCoord>,
    /// What each client can perceive, and what it is owed (block 2.11).
    ///
    /// This replaced a single `journal: Vec<Effect>`. One queue was right while
    /// there was one client; with many it is the O(players²) shape
    /// `docs/RESEARCH_MULTIPLAYER.md` §3.2 names as the thing that decides
    /// whether the player-count target is reachable at all.
    ///
    /// Private, and drained rather than read: a client that could *look*
    /// without taking could apply the same change twice, or miss one. Over a
    /// socket each of these is a send queue.
    views: BTreeMap<PlayerId, ClientView>,
    /// The pose each player was last told about, so an unchanged one is not
    /// sent again.
    ///
    /// Keyed by player rather than by (viewer, player): a pose that has not
    /// changed has not changed for anybody, and a per-pair table would be
    /// O(players squared) memory to save O(players squared) bytes. Viewers who
    /// arrive late are handled by `refresh_view`'s backfill instead, which is
    /// where "new to *you*" belongs.
    last_pose: BTreeMap<PlayerId, (FixedVec3, Angle, Angle)>,
    /// Whom each client was told of: who goes out of its sight is gone.
    told: BTreeMap<PlayerId, std::collections::BTreeSet<PlayerId>>,
    /// What each client was told lies on the floor, by entity key.
    told_floor: BTreeMap<PlayerId, BTreeMap<u64, (ItemId, u8, FixedVec3)>>,
    /// The items each client was last told about, so an unchanged inventory is
    /// not re-sent. Same reasoning as `last_pose`, and the same trap avoided by
    /// `open_view` sending a fresh copy to anyone who joins.
    last_items: BTreeMap<PlayerId, ClientItems>,
    /// Each player's break in progress (block 2.14).
    ///
    /// Not in the save format and not in the world hash, for the reason §4.3
    /// gives: progress is transient, belongs to one player, and is abandoned
    /// rather than banked. A world reloaded mid-swing starts the swing again.
    mining: BTreeMap<PlayerId, Mining>,
    /// Chunks this server simulates because it was given them, rather than
    /// because a player is near them (block 2.16).
    assigned: std::collections::BTreeSet<ChunkCoord>,
    /// What colour each player asked to be drawn in.
    shirts: BTreeMap<PlayerId, crate::wire::Shirt>,
    /// Whether [`assign`](Self::assign) has changed the set since the active
    /// chunks were last recomputed. The memo that skips the recompute keys off
    /// the player's chunk, which does not move when an assignment does.
    assigned_changed: bool,
    /// What the water is run with (`docs/WATER_FLOW.md` §6.4). Of the world's state
    /// nothing is here.
    fluids: fluid::Fluids,
    /// Which folders this server's world may be saved in.
    homes: homes::Homes,
}

/// What a client asks the world to do (`docs/RESEARCH_MULTIPLAYER.md` §8.3).
///
/// **Deliberately not an input.** An [`InputFrame`](cubara_sim::InputFrame) is
/// *what the player did with the controls*; an `Action` is *what they are asking
/// the world to do*. The difference is the whole anti-cheat argument: the client
/// says "break", and the **server** raycasts to decide what was hit. A client
/// that could name the block would be a client that could mine across the map.
///
/// §3.4's rule -- a client "may never be believed" -- made structural rather
/// than checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Place the held block against whatever the player is looking at.
    Place,
    /// Use whatever the player is looking at.
    Interact,
    /// Click a slot on the inventory or crafting screen.
    ///
    /// Planned as `ClickSlot` in `RESEARCH_MULTIPLAYER.md` §8.3, and it lands
    /// now for the reason that section gives: moving items between an inventory
    /// and a grid is a change to *world state*, and a client that did it locally
    /// would be a client that could conjure items. It reached into
    /// `sim.player_mut` from the UI until block 2.12b — which worked exactly as
    /// long as the UI and the world were in one process.
    ///
    /// The slot is named, unlike `Break`, and for the same reason
    /// `ClickFurnace`'s position is: the player is not *looking* at a slot, they
    /// are looking at a screen. What stops it being a claim the server believes
    /// is that a slot index is bounded and its contents are the server's own.
    ClickSlot { slot: SlotRef, right: bool },
    /// Choose which hotbar slot is held.
    ///
    /// World state, not a UI preference: the server reads the held stack to
    /// decide what a break yields and what a place puts down (§4's tiers). A
    /// client that picked its own slot locally could hold a diamond pick for
    /// the tier check and a dirt block for the placement.
    SelectHotbar(u8),
    /// Close the open screen, returning the grid and the cursor to the
    /// inventory.
    ///
    /// A separate action rather than something the client does on its way out:
    /// what happens to a half-finished craft is a rule about items, and rules
    /// about items are the server's. A client that closed its own screen could
    /// keep the cursor.
    CloseScreen,
    /// Click a slot on the open furnace's screen.
    ///
    /// The one action that names its target, and for a reason the raycast rule
    /// does not cover: the player is not *looking* at the slot, they are looking
    /// at a screen. The position is still checked against the world — a furnace
    /// that is not there cannot be clicked — so this is a lookup the server
    /// validates, not a claim it believes.
    ClickFurnace { pos: [i32; 3], slot: FurnaceSlot },
    /// Click a place on the open chest's screen (`docs/ORES_AND_TOOLS.md` §13,
    /// step 3).
    ///
    /// Named like [`ClickFurnace`](Action::ClickFurnace), and checked like it:
    /// the chest must be there, and within reach. The click rules are those of
    /// the bag's (`Crafting::exchange`); `right` is the half-stack click. A
    /// `slot` past the 27 places is ignored, not clamped.
    ClickChest {
        pos: [i32; 3],
        slot: u8,
        right: bool,
    },
    /// Select a hotbar slot.
    ///
    /// An action rather than something the client does to its own copy, because
    /// which slot is selected decides what [`Place`](Action::Place) spends and
    /// what a break is mined with — it is authority, not a screen setting. A
    /// client that could choose it locally could hold a diamond pick for the
    /// server's purposes while showing itself an empty hand.
    ///
    /// Out-of-range indices are ignored server-side rather than clamped:
    /// clamping invents an intention, and there is no ninth slot to mean.
    SelectSlot(u8),
    /// Switch survival/creative (owner's call, 2026-09-18 -- `ROADMAP.md`'s
    /// phase 3 note).
    ///
    /// An `Action`, not an `InputFrame` field like [`spectating`
    /// toggling](cubara_sim::InputFrame::toggle_spectate): this is a discrete,
    /// deliberate switch a menu click sends once, not a per-tick control, and
    /// it needs the block/item registries (to grant the creative loadout)
    /// that only this layer -- not `cubara-sim`'s tick -- has (Rule 3).
    SetCreative(bool),
    /// Run a typed command, text after the leading `/` (`"tp 10 64 10"`, not
    /// `"/tp 10 64 10"`). Parsed and validated **here**, never on the client:
    /// the same §3.4 reasoning as every other action -- a client that could
    /// name the effect directly (rather than the text asking for it) is a
    /// client that could grant itself anything a command can do.
    ///
    /// One variant for every command rather than one `Action` each, because
    /// the set is expected to grow and a survival/creative allow-list
    /// (`ROADMAP.md`'s phase 3 note: "the option to turn off certain commands
    /// for survival mode later") is one match in [`Game::apply_command`]
    /// rather than one per `Action` variant.
    Command(String),
}

/// How far from the origin, per axis, `/tp` will send a player: 262 144
/// blocks, the radius of the far view (`FAR_VIEW_RADIUS` in the app), so a
/// teleport can land anywhere the far terrain is drawn but not where the
/// fixed-point range and the `i32` block coordinates stop being safe. The
/// world has no height limit, so the same bound applies vertically.
pub const TP_LIMIT_BLOCKS: f32 = 262_144.0;

/// Which slot of a furnace a click landed on.
///
/// The server's own vocabulary, deliberately not `cubara_render`'s
/// `PanelSlotKind`: where a slot is *drawn* is presentation, and a server that
/// spoke in panel layouts would be a server that knew what a screen looks like
/// (Rule 3). The client translates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FurnaceSlot {
    /// What is waiting to be smelted.
    Input,
    /// What is waiting to be burned.
    Fuel,
    /// What has been smelted. Take-only.
    Output,
}

/// A screen the server says should open. The *screen* is client state (§8.1);
/// what is behind it is not.
#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    Bench,
    Furnace([i32; 3]),
    Chest([i32; 3]),
}

/// What changed, for the client to apply to its replica (§8.3).
///
/// This is what will cross a socket. It is a *result*, never a request: the
/// client cannot ask for an effect, only be told about one.
///
/// **Note what is not here: a chunk id.** The old `Dirty(chunk)` told the client
/// which chunk to re-mesh, which only works when both sides share one `World` —
/// the client had nothing of its own to make dirty. Now the server reports the
/// *edit*, the client applies it to its own world, and the dirty chunk is what
/// its own `set_block` hands back. A remote client would derive it the same way,
/// because there is no other way for it to derive it.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// A block changed. The client applies it to its replica.
    Edit { pos: [i32; 3], block: BlockId },
    /// Blocks of one chunk that changed or that the client has not heard of yet:
    /// a chunk that comes into its view, or that it joins beside
    /// (`docs/WATER_FLOW.md` D21). Each block by its number in the chunk
    /// ([`ChunkCoord::local_index`]), 4 bytes where an [`Edit`](Self::Edit) is 15.
    Edits {
        chunk: ChunkCoord,
        cells: ChunkEdits,
    },
    /// A block entity appeared, changed, or (`None`) was removed.
    ///
    /// The whole value, not a delta. A furnace is three item slots and two
    /// counters; sending what it *is* costs less than describing what happened
    /// to it, and cannot desynchronise the way a missed delta can.
    BlockEntity {
        pos: [i32; 3],
        entity: Option<BlockEntity>,
    },
    /// Open this screen.
    Open(Screen),
    /// Whatever screen is open should close -- the block behind it is gone.
    CloseIfAt([i32; 3]),
    /// Where another player is now (block 2.11).
    ///
    /// **Never the receiving client's own player.** Section 3.4 splits those:
    /// a client predicts itself and is corrected, and interpolates everyone
    /// else, because it does not know their inputs. Sending someone their own
    /// position back every tick would be both useless and, once there is
    /// latency, actively wrong -- it would fight the prediction.
    ///
    /// Fixed-point and binary angles, like everything else that crosses this
    /// seam: nothing here is a float (section 3.5).
    PlayerMoved {
        who: PlayerId,
        pos: FixedVec3,
        yaw: Angle,
        pitch: Angle,
    },
    /// A player left the world, or walked out of sight. The client stops
    /// drawing them.
    PlayerGone(PlayerId),
    /// What colour to draw a player in.
    ///
    /// Sent once per viewer per player rather than with every pose: it does not
    /// change, and putting it in `PlayerMoved` would pay for it on every tick
    /// somebody walks. Resent when they come back into view, because a client
    /// that forgot them forgot this too.
    ///
    /// The server relays it and never interprets it -- which machine wears
    /// which colour is the client's business, hard-coded there, and a server
    /// that knew would be a server that knew what an operating system is.
    PlayerShirt {
        who: PlayerId,
        shirt: crate::wire::Shirt,
    },
    /// **The server's correction to the client this is addressed to** (block
    /// 2.12b).
    ///
    /// Deliberately not `PlayerMoved` with the owner's own id. Those are
    /// different messages because they exist for different reasons: another
    /// player's pose is *interpolated*, because their input is unknown; your own
    /// is *reconciled*, because your input is known and has already been acted
    /// on locally. Collapsing them would delete the distinction reconciliation
    /// is built on.
    ///
    /// `seq` is **which of this client's inputs the server had applied** when it
    /// produced `state` -- not a tick number. The client's clock and the
    /// server's are different clocks, and mixing them is how a reconnect rewinds
    /// the world.
    ///
    /// Block 2.12b sends `seq` and never reads it: a client that does not
    /// predict has nothing to reconcile. It is here anyway because changing a
    /// *wire format* is the expensive part, not carrying a field -- landing
    /// without it would make block 2.13's first commit a breaking change to a
    /// message a day old. Do not remove it as dead code.
    SelfState { seq: u64, state: PlayerState },
    /// **What this client is carrying** (block 2.12b).
    ///
    /// Separate from [`SelfState`](Effect::SelfState), and the separation is
    /// load-bearing rather than tidy: `SelfState` is what a replay rewinds to,
    /// and rewinding an inventory would un-pick-up an item that was genuinely
    /// picked up between a correction being sent and it arriving. Physics is
    /// replayed; possessions are not.
    ///
    /// Sent when it changes rather than every tick, for the same reason a
    /// motionless player is not re-sent: an inventory is large and changes
    /// rarely.
    SelfItems(Box<ClientItems>),
    /// **What a typed command answered**, for the client that typed it: a
    /// seed, what was given, or why nothing happened.
    ///
    /// Text rather than a variant per answer. The client only shows it, and a
    /// client that had to know every command's result would have to change
    /// with every new command -- the reason [`Action::Command`] is one
    /// variant too.
    CommandReply(String),
    /// **Something lies on the floor**, or lies somewhere else now: what it
    /// is, how many and where. Sent when it comes into sight and when it
    /// changes, so a floor at rest costs nothing.
    FloorItem {
        key: u64,
        item: ItemId,
        count: u8,
        pos: FixedVec3,
    },
    /// What `key` named is no longer there to be seen: picked up, aged out, or
    /// out of sight.
    FloorGone { key: u64 },
}

fn floor_item(key: u64, (item, count, pos): (ItemId, u8, FixedVec3)) -> Effect {
    Effect::FloorItem {
        key,
        item,
        count,
        pos,
    }
}

/// The item half of a client's own state.
///
/// Boxed inside [`Effect`] because it dwarfs every other variant, and an enum is
/// as large as its largest arm -- every `Edit` in a batch would otherwise carry
/// the footprint of a whole inventory.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientItems {
    pub inventory: Vec<Option<ItemStack>>,
    pub selected: u8,
    pub grid: Vec<Option<ItemStack>>,
    pub grid_width: usize,
    pub held: Option<ItemStack>,
}

impl ClientItems {
    /// Read a player's items out, as they stand.
    pub fn of(p: &cubara_sim::Player) -> Self {
        Self {
            inventory: (0..cubara_sim::SLOT_COUNT)
                .map(|i| p.inventory.slot(i))
                .collect(),
            selected: p.inventory.selected_slot(),
            grid: (0..cubara_voxel::MAX_GRID * cubara_voxel::MAX_GRID)
                .map(|i| p.crafting.cell(i))
                .collect(),
            grid_width: p.crafting.width(),
            held: p.crafting.held(),
        }
    }

    /// Write them onto a player -- what a client does to its own copy.
    pub fn apply_to(&self, p: &mut cubara_sim::Player) {
        for (i, slot) in self.inventory.iter().enumerate() {
            p.inventory.set_slot(i, *slot);
        }
        p.inventory.select(self.selected);
        p.crafting.set_width(self.grid_width);
        for (i, cell) in self.grid.iter().enumerate() {
            p.crafting.set_cell(i, *cell);
        }
        p.crafting.set_held(self.held);
    }
}

impl Server {
    /// The game's world ([`assets::world`]) with nobody in it and no definitions loaded:
    /// what `Game::new()` builds before a window exists, and what a test wants.
    ///
    /// The player starts at y = 48 because terrain does not exist yet at this
    /// point; [`set_assets`](Self::set_assets) is what stands them on the
    /// ground once it does.
    pub fn new() -> Self {
        Self::over(assets::world(cubara_world::DEFAULT_SEED))
    }

    /// [`new`](Self::new) over an unedited world made elsewhere. The worlds that come
    /// after it, a loaded one and a new one, have the biomes and the woods it has.
    pub fn over(world: World) -> Self {
        let mut server = Self {
            world: Arc::new(world),
            sim: Sim::new(
                0,
                Player::new(
                    FixedVec3::from_blocks(0, 48, 0),
                    Angle::from_radians(0.6),
                    Angle::from_radians(-0.3),
                ),
            ),
            blocks_registry: None,
            terrain: None,
            items: None,
            recipes: None,
            smelting: None,
            sim_centre: None,
            fluids: fluid::Fluids::default(),
            homes: homes::Homes::default(),
            views: BTreeMap::new(),
            mining: BTreeMap::new(),
            assigned: std::collections::BTreeSet::new(),
            shirts: BTreeMap::new(),
            assigned_changed: false,
            last_pose: BTreeMap::new(),
            told: BTreeMap::new(),
            told_floor: BTreeMap::new(),
            last_items: BTreeMap::new(),
            local: Some(PlayerId::LOCAL),
            set_aside: None,
            driven: std::collections::BTreeSet::new(),
            creative_wait: std::collections::BTreeMap::new(),
            lit_twins: Vec::new(),
            leaf_reach: growth::LeafReach::default(),
        };
        // The local client is watching from the start. A `Server` with no view
        // would queue every effect into nothing, which is not a smaller server
        // -- it is one whose edits never reach the screen.
        server.open_view(PlayerId::LOCAL);
        server
    }

    /// A server with every definition loaded and the save at `dir` restored, if
    /// there is one.
    ///
    /// This is the whole of "start a world" — what the dedicated server does at
    /// boot and what the window does once its registry exists. Returns whether
    /// a save was loaded; `false` is the normal first run, not an error.
    pub fn open(&mut self, dir: &std::path::Path) -> bool {
        let items = assets::load_item_registry();
        let recipes = assets::load_recipe_book(&items);
        self.set_assets(Arc::new(assets::load_block_registry()), items, recipes);
        let loaded = self.load_from(dir);
        // The local client is watching from the moment the world opens. Loading
        // replaces the `Sim` -- and with it every player -- so this comes after,
        // or the view would be centred on a player who no longer exists.
        for who in self.sim.player_ids() {
            self.open_view(who);
        }
        loaded
    }

    /// Give the server the assets it needs to turn blocks into items and back,
    /// and stand the player on the ground.
    pub fn set_assets(
        &mut self,
        registry: Arc<BlockRegistry>,
        items: ItemRegistry,
        recipes: RecipeBook,
    ) {
        // (A land without woods, as it was before the ten lands, has its own oak.)
        let structures = match self.world.worldgen().wood() {
            Some(_) => assets::load_structure_registry(),
            None => assets::load_structure_files(),
        };
        self.terrain = Some(
            TerrainBlocks::from_registry(&registry)
                .with_oak(&structures, &registry)
                .with_ores(&assets::load_ore_registry(), &registry),
        );
        self.leaf_reach = growth::LeafReach::new(&structures, &registry);
        self.lit_twins = ["cubara:furnace", "cubara:blast_furnace"]
            .into_iter()
            .filter_map(|plain| {
                Some((
                    registry.id_of(plain)?,
                    registry.id_of(&format!("{plain}_lit"))?,
                ))
            })
            .collect();
        self.blocks_registry = Some(registry);
        self.smelting = Some(assets::load_smelt_book(&items));
        // Terrain is known for the first time here, so this is where the player
        // can be put somewhere that exists.
        self.place_player_on_ground();
        self.items = Some(items);
        self.recipes = Some(recipes);
    }

    /// Stand the player on the terrain under their column, and make that their
    /// spawn point.
    ///
    /// **Without this the game is unplayable.** [`Server::new`] places the
    /// player at y = 48 because terrain does not exist yet at that point -- but
    /// the surface under that column is at y = 15, a 32-block drop. Once block
    /// 2.9a made falling hurt, that is 29 damage against 20 health: the player
    /// dies on the first landing, respawns at the same point in mid-air, and
    /// dies again, forever.
    ///
    /// Every test missed it because they all reposition the player just above
    /// the ground before doing anything. `the_game_does_not_start_by_killing_the_player`
    /// is the one that starts the way the app does.
    ///
    /// Two blocks above the surface, not exactly on it: the eye is 1.62 above
    /// the feet, so this leaves a fraction of a block to settle -- well inside
    /// the 3-block safe fall, and it avoids having to reach for the private
    /// eye-height constant from another crate.
    pub fn place_player_on_ground(&mut self) {
        let Some(who) = self.local else { return };
        self.place_on_ground_as(who);
    }

    /// The same, for a named player -- what a host does for a client that joined
    /// before the world had ground under it.
    pub fn place_on_ground_as(&mut self, who: PlayerId) {
        let (true, Some(standing)) = (self.sim.get(who).is_some(), self.world_spawn()) else {
            return;
        };
        let p = self.sim.player_mut(who);
        p.pos = standing;
        p.velocity = FixedVec3::ZERO;
        p.fall_distance = cubara_voxel::Fixed::ZERO;
        // Death returns here, not to wherever `Server::new` happened to start.
        p.spawn = standing;
    }

    /// Where somebody entering this world stands.
    ///
    /// **A property of the world, not of a player.** It used to be read off the
    /// local player's `spawn` field, which meant a dedicated server needed a
    /// player nobody was driving in order to know where to put the people who
    /// actually joined — the tail wagging the dog, and the reason the ghost
    /// existed at all.
    ///
    /// Derived rather than stored: the nearest column to the origin that is real
    /// surface under open sky (a cave mouth or a tree does not count: the
    /// player would start in a pit with no tools), and
    /// worldgen is a pure function of the seed, so this is the same answer on
    /// every machine and after every restart. No new state, no save format
    /// change, and nothing that can drift out of agreement with itself.
    ///
    /// Two blocks above the surface, not exactly on it: the eye is 1.62 above
    /// the feet, so this leaves a fraction of a block to settle — well inside
    /// the 3-block safe fall, and it avoids reaching for a private eye-height
    /// constant in another crate.
    ///
    /// **Before assets are set there is no ground**, because "solid" is a
    /// question about block ids and there are none yet. That is not a reason to
    /// refuse: a world with no blocks still has somewhere to stand, and this
    /// returns the same y = 48 `Server::new` has always used. Refusing instead
    /// would mean a client cannot join its own world until the renderer has
    /// finished validating textures, which is a coupling between a window and a
    /// simulation that Rule 4 exists to prevent.
    ///
    /// A world where players choose their own spawn (a bed) would make this
    /// per-player state that has to be saved. That is a gameplay decision nobody
    /// has made, and this is the smallest thing that is true until they do.
    pub fn world_spawn(&self) -> Option<FixedVec3> {
        let Some(terrain) = self.terrain else {
            return Some(FixedVec3::from_blocks(0, 48, 0));
        };
        // The gentlest of the nearest temperate land (see `SPAWN_CANDIDATES`
        // and `SPAWN_TEMPERATE_MARGIN`), then the search for open surface
        // around it, where the column found must be temperate too; failing
        // that, the nearest land of all, in order (#350's rule, the fallback).
        if let Some((cx, cz)) = self.gentlest_land() {
            if let Some(at) = self.open_surface_near(cx, cz, terrain, true) {
                return Some(at);
            }
        }
        // Not expected: none of 1,000 seeds comes here (the farthest temperate
        // start is 82 km out, seed 639's). Say so, because the start is then
        // not temperate.
        log::warn!(
            "no temperate land with open ground within {SPAWN_TEMPERATE_REACH} blocks of the origin: \
             the world starts on the nearest land"
        );
        // The fallback: the nearest land to the origin, walked in square rings
        // of `SPAWN_LAND_STEP` blocks (a fixed order: z, then x, inside a
        // ring): the first column at least `SPAWN_LAND_ABOVE_SEA` above the
        // sea, then the search for open surface around it (#350 decision 8).
        for land_ring in 0..=SPAWN_LAND_REACH / SPAWN_LAND_STEP {
            for lz in -land_ring..=land_ring {
                for lx in -land_ring..=land_ring {
                    if lx.abs().max(lz.abs()) != land_ring {
                        continue;
                    }
                    let (cx, cz) = (lx * SPAWN_LAND_STEP, lz * SPAWN_LAND_STEP);
                    if !self.is_land(cx, cz) {
                        continue;
                    }
                    if let Some(at) = self.open_surface_near(cx, cz, terrain, false) {
                        return Some(at);
                    }
                }
            }
        }
        // Nowhere in range is open ground (an ocean of rock, or edits
        // everywhere): spawning must never fail, so take the first solid block
        // under the old start height, as this always did.
        let hit = self
            .world
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, terrain)?;
        Some(FixedVec3::new(
            cubara_voxel::Fixed::from_f32(0.5),
            cubara_voxel::Fixed::from_blocks(hit.block[1] + 2),
            cubara_voxel::Fixed::from_f32(0.5),
        ))
    }

    /// The coarse ground at `(cx, cz)`, in blocks (`SPAWN_COARSE_QUAD`): what
    /// the search reads before the fine ground, which makes a level-3 region.
    fn coarse_ground(&self, cx: i32, cz: i32) -> i32 {
        SEA_LEVEL
            + self
                .world
                .maps()
                .ground_lod(cx, cz, SPAWN_COARSE_QUAD)
                .div_euclid(256)
    }

    /// Whether the column `(cx, cz)` stands at least `SPAWN_LAND_ABOVE_SEA`
    /// above the sea: the coarse ground first (`SPAWN_COARSE_QUAD`), the fine
    /// only where the coarse one is not clearly under it.
    fn is_land(&self, cx: i32, cz: i32) -> bool {
        self.coarse_ground(cx, cz) >= SEA_LEVEL + SPAWN_LAND_ABOVE_SEA - SPAWN_COARSE_MARGIN
            && self.world.surface_height(cx, cz) >= SEA_LEVEL + SPAWN_LAND_ABOVE_SEA
    }

    /// **The candidate test** (#350 decision 8, #361 decision 5, #356 decision
    /// 4): the column `(cx, cz)` is land, as [`is_land`](Self::is_land) says,
    /// and temperate at the ground it stands on
    /// ([`Climate::is_temperate`](cubara_world::climate::Climate::is_temperate)).
    ///
    /// The same answer as asking both on the fine ground, in the order that
    /// costs least: the climate's noise alone (no region), the coarse ground,
    /// then the climate (map level 0 and the land field, made once for the
    /// whole search) at any height within `SPAWN_TEMPERATE_MARGIN` of the
    /// coarse ground, and the fine ground only for what is left.
    fn is_temperate_land(&self, cx: i32, cz: i32) -> bool {
        let Some(climate) = self.may_be_temperate_land(cx, cz) else {
            return false;
        };
        let surface = self.world.surface_height(cx, cz);
        surface >= SEA_LEVEL + SPAWN_LAND_ABOVE_SEA && climate.is_temperate(surface)
    }

    /// The part of [`is_temperate_land`](Self::is_temperate_land) that asks no fine ground:
    /// the climate of a column that may be temperate land.
    fn may_be_temperate_land(&self, cx: i32, cz: i32) -> Option<cubara_world::climate::Climate> {
        let maps = self.world.maps();
        if !cubara_world::climate::may_be_temperate_above_sea(
            maps.climate_rules(),
            maps.seed(),
            cx,
            cz,
        ) {
            return None;
        }
        let coarse = self.coarse_ground(cx, cz);
        if coarse < SEA_LEVEL + SPAWN_LAND_ABOVE_SEA - SPAWN_COARSE_MARGIN {
            return None;
        }
        let climate = cubara_world::climate::climate(maps, cx, cz);
        let (low, high) = (
            coarse - SPAWN_TEMPERATE_MARGIN,
            coarse + SPAWN_TEMPERATE_MARGIN,
        );
        climate.is_temperate_between(low, high).then_some(climate)
    }

    /// The pits test: whether a pit opens within `SPAWN_NO_PIT_REACH`.
    fn pit_near(&self, cx: i32, cz: i32) -> bool {
        !(-SPAWN_NO_PIT_REACH..=SPAWN_NO_PIT_REACH)
            .step_by(8)
            .all(|dz| {
                (-SPAWN_NO_PIT_REACH..=SPAWN_NO_PIT_REACH)
                    .step_by(8)
                    .all(|dx| {
                        let c = self.world.column(cx + dx, cz + dz);
                        c.top == c.surface
                    })
            })
    }

    /// Whether the sea comes within `SPAWN_COAST_REACH` of `(cx, cz)`: the land field alone,
    /// which makes no region.
    fn sea_near(&self, cx: i32, cz: i32) -> bool {
        let land = self.world.maps().land();
        let round = |c: i32| {
            (c - SPAWN_COAST_REACH..=c + SPAWN_COAST_REACH)
                .step_by(SPAWN_COAST_STEP)
                .map(f64::from)
        };
        round(cz).any(|z| round(cx).any(|x| land.sample(x, z).0 < 0.0))
    }

    /// The best candidate of the rings (`SPAWN_LAND_STEP`, out to
    /// `SPAWN_TEMPERATE_REACH`): the one with the lowest relief of the gentle ones by a
    /// coast (`SPAWN_GENTLE`) among the first `SPAWN_CANDIDATES`, else the first such one
    /// of `SPAWN_COAST_CANDIDATES`, else the one with the lowest relief of those; the
    /// first in ring order on a tie; early at `SPAWN_GENTLE_ENOUGH` by a coast.
    ///
    /// A candidate is temperate land by the node of map level 3 it stands by. The ground
    /// itself is asked only of one that would be the best so far: it has to be temperate
    /// land there too ([`is_temperate_land`](Self::is_temperate_land)), with no pit within
    /// `SPAWN_NO_PIT_REACH`.
    fn gentlest_land(&self) -> Option<(i32, i32)> {
        // Whether it is another than a gentle place by a coast, and its relief: the
        // least is the best.
        let mut best: Option<((bool, i32), (i32, i32))> = None;
        let mut seen = 0;
        for land_ring in 0..=SPAWN_TEMPERATE_REACH / SPAWN_LAND_STEP {
            for lz in -land_ring..=land_ring {
                for lx in -land_ring..=land_ring {
                    if lx.abs().max(lz.abs()) != land_ring {
                        continue;
                    }
                    let (cx, cz) = (lx * SPAWN_LAND_STEP, lz * SPAWN_LAND_STEP);
                    let Some(climate) = self.may_be_temperate_land(cx, cz) else {
                        continue;
                    };
                    let maps = self.world.maps();
                    let (own, low, high) = maps.nodes_round(cx, cz, SPAWN_GENTLE_REACH);
                    let ground = SEA_LEVEL + own.div_euclid(256);
                    if ground < SEA_LEVEL + SPAWN_LAND_ABOVE_SEA || !climate.is_temperate(ground) {
                        continue;
                    }
                    let relief = (high - low).div_euclid(256);
                    let beats = |rank: (bool, i32)| best.is_none_or(|(b, _)| rank < b);
                    let by_a_coast =
                        relief <= SPAWN_GENTLE && beats((false, relief)) && self.sea_near(cx, cz);
                    let rank = (!by_a_coast, relief);
                    // Past the first `SPAWN_CANDIDATES` only a gentle place by a coast wins.
                    if (by_a_coast || seen < SPAWN_CANDIDATES)
                        && beats(rank)
                        && self.is_temperate_land(cx, cz)
                        && !self.pit_near(cx, cz)
                    {
                        best = Some((rank, (cx, cz)));
                    }
                    seen += 1;
                    let found = best.is_some_and(|((inland, relief), _)| {
                        !inland && (relief <= SPAWN_GENTLE_ENOUGH || seen >= SPAWN_CANDIDATES)
                    });
                    if found || seen >= SPAWN_COAST_CANDIDATES {
                        return best.map(|(_, at)| at);
                    }
                }
            }
        }
        best.map(|(_, at)| at)
    }

    /// The nearest column to `(cx, cz)` that is real surface under open sky,
    /// searched in square rings outward and, inside a ring, in a fixed
    /// z-then-x order: the same answer on every machine (Rule 1).
    ///
    /// With `temperate`, the column must also be temperate at its own surface
    /// (#361 decision 5): the candidate it starts from is, but a column up to
    /// `SPAWN_SEARCH_RADIUS` away stands on other ground, so the spawn itself is
    /// held to the rule and not only the point it was searched from.
    fn open_surface_near(
        &self,
        cx: i32,
        cz: i32,
        terrain: TerrainBlocks,
        temperate: bool,
    ) -> Option<FixedVec3> {
        let r = SPAWN_SEARCH_RADIUS;
        let climate = temperate.then(|| {
            cubara_world::climate::ClimateView::over(
                self.world.maps(),
                [cx - r, cz - r],
                [cx + r, cz + r],
            )
        });
        for ring in 0..=SPAWN_SEARCH_RADIUS {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let (x, z) = (cx + dx, cz + dz);
                    let Some(surface) = self.open_surface_at(x, z, terrain) else {
                        continue;
                    };
                    if climate
                        .as_ref()
                        .is_none_or(|c| c.at(x, z).is_temperate(surface))
                    {
                        return Some(FixedVec3::new(
                            cubara_voxel::Fixed::from_f32(x as f32 + 0.5),
                            cubara_voxel::Fixed::from_blocks(surface + 2),
                            cubara_voxel::Fixed::from_f32(z as f32 + 0.5),
                        ));
                    }
                }
            }
        }
        None
    }

    /// The y of the generated surface at column `(x, z)` if it is somewhere to
    /// stand: the surface block itself is solid (not a cave mouth, whose
    /// highest solid block is lower down) and nothing solid -- a tree, a hill
    /// overhang -- is within `SPAWN_CLEARANCE` blocks above it. **And the
    /// column holds no water** (issue #340 decision 7): water is not solid,
    /// so a seabed passes every other test here, and nobody spawns on one.
    fn open_surface_at(&self, x: i32, z: i32, terrain: TerrainBlocks) -> Option<i32> {
        let column = self.world.column(x, z);
        let surface = column.surface;
        let solid = |y| self.world.is_solid_at(x, y, z, terrain);
        (column.water_top.is_none()
            && solid(surface)
            && (surface + 1..=surface + SPAWN_CLEARANCE).all(|y| !solid(y)))
        .then_some(surface)
    }

    /// The local client's player, or a panic explaining why there isn't one.
    ///
    /// Deliberately loud rather than a silent no-op: a dedicated server calling
    /// a "local client" method is a bug in the caller, and a method that quietly
    /// did nothing would hide it until someone wondered why their edits never
    /// arrived.
    /// Give up the local client: this world is served, not played, here.
    ///
    /// Removes the player nobody is driving, along with their view. Without this
    /// a dedicated server keeps a motionless figure standing on spawn and tells
    /// every client about it — which is what a LAN test found, and what
    /// `Server::local`'s own comment had been promising was not the case since
    /// block 2.10.
    ///
    /// Called once, when a world starts listening. Idempotent, and a no-op on a
    /// server that never had a local client.
    pub fn go_headless(&mut self) {
        let Some(who) = self.local.take() else {
            return;
        };
        self.close_view(who);
        self.sim.leave(who);
        // Nobody has been told about them yet on a server that has just started,
        // but this is also the honest thing to do if it is ever called later.
        self.announce_departure(who);
    }

    /// The player the simulated region is centred on.
    ///
    /// The local client if there is one, otherwise the lowest-numbered player —
    /// and on an empty world, nobody.
    ///
    /// **This is a placeholder and it is worth saying so.** "Which chunks tick"
    /// is not one player's question once there are several: the honest answer is
    /// a region per player, or the union of them, and choosing between those is
    /// what block 2.16 (sharding) is for. Centring on one player keeps today's
    /// single-player behaviour exactly as it was — the pinned hashes do not move
    /// — while removing the *panic* that an `Option` would otherwise introduce
    /// here. It is not the right answer to a question this block is not asking.
    fn centre_player(&self) -> Option<PlayerId> {
        self.local
            // Somebody who is here goes before a body that was saved and has
            // no client.
            .or_else(|| {
                self.driven
                    .iter()
                    .copied()
                    .find(|&w| self.sim.get(w).is_some())
            })
            .or_else(|| self.sim.players().next().map(|(id, _)| id))
    }

    fn local_or_panic(&self) -> PlayerId {
        self.local.expect(
            "this server has no local client — a dedicated server should use the \
             _as/_for methods that name a player",
        )
    }

    /// Advance the player's simulation by one tick.
    ///
    /// Split from [`tick_world`](Self::tick_world) so the client can keep doing
    /// its per-tick mining between the two, which is where it has always
    /// happened. Merging them would reorder the tick, and tick order is Rule 1
    /// — the pinned world hashes would move, and a moved hash with no reason is
    /// indistinguishable from a determinism bug.
    pub fn tick_sim(&mut self, input: &InputFrame) {
        // No local client means nobody is pressing anything, not that the
        // world stops: a dedicated server ticks its players with no input.
        let inputs = match self.local {
            Some(who) => PlayerInputs::one(who, *input),
            None => PlayerInputs::default(),
        };
        self.tick_sim_all(&inputs);
    }

    /// The same tick, with an input per player -- what a server with more than
    /// one client will call. [`tick_sim`](Self::tick_sim) is the one-client case
    /// expressed in terms of it, rather than a second path (Rule 5).
    pub fn tick_sim_all(&mut self, inputs: &PlayerInputs) {
        let terrain = self.terrain();
        let before: Vec<(PlayerId, FixedVec3)> =
            self.sim.players().map(|(id, p)| (id, p.pos)).collect();
        self.sim
            .tick(Arc::make_mut(&mut self.world), inputs, terrain);
        // Whoever is at the start all at once died. The start may have been
        // dug away or built over since, so they wake where there is room, and
        // that is their start from now on.
        for (who, was) in before {
            let back = |p: &&Player| p.pos == p.spawn && was != p.spawn;
            let Some(spawn) = self.sim.get(who).filter(back).map(|p| p.spawn) else {
                continue;
            };
            let [x, _, z] = spawn.floor_block();
            if let Some(at) = self.open_surface_near(x, z, terrain, false) {
                let p = self.sim.player_mut(who);
                (p.pos, p.spawn) = (at, at);
            }
        }
    }

    /// One tick of every player's break-in-progress (block 2.14).
    ///
    /// Runs **between** [`tick_sim_all`](Self::tick_sim_all) and
    /// [`tick_world`](Self::tick_world), which is where it has always run: it
    /// raycasts from the pose this tick produced, and moving it would reorder
    /// the tick, which is Rule 1.
    ///
    /// Driven by [`InputFrame::breaking`] rather than by an action, and that is
    /// the whole point of the block. Holding the button is a *duration*, and a
    /// server can only know a duration it measured. The field already crossed
    /// the wire every tick for exactly this reason — its own documentation says
    /// it is in the input value so a replay can reproduce a mining session.
    pub fn tick_mining_all(&mut self, inputs: &PlayerInputs) {
        // A player who left takes their half-finished swing with them.
        let present: Vec<PlayerId> = self.sim.player_ids();
        self.mining.retain(|who, _| present.contains(who));

        for who in present {
            // Not stepped this tick, so the swing neither advances nor resets.
            if inputs.is_paused(who) {
                continue;
            }
            self.tick_mining_for(who, inputs.get(who).breaking);
        }
    }

    /// The one-player case, expressed in terms of the many-player one rather
    /// than as a second path (Rule 5).
    pub fn tick_mining(&mut self, input: &InputFrame) {
        let inputs = match self.local {
            Some(who) => PlayerInputs::one(who, *input),
            None => PlayerInputs::default(),
        };
        self.tick_mining_all(&inputs);
    }

    /// Which block `who` is breaking and how far along, `0.0..1.0`, for the
    /// crack overlay to draw.
    ///
    /// A fraction rather than the raw counters, so drawing it needs no access to
    /// the registries — the renderer does not own gameplay (Rule 3).
    pub fn mining_target(&self, who: PlayerId) -> Option<([i32; 3], f32)> {
        let block = self.mining.get(&who)?.block;
        self.mining_progress(who).map(|p| (block, p))
    }

    /// The fraction alone; see [`mining_target`](Self::mining_target).
    pub fn mining_progress(&self, who: PlayerId) -> Option<f32> {
        let m = self.mining.get(&who)?;
        let registry = self.blocks_registry.as_deref()?;
        let terrain = self.terrain?;
        let target = self
            .world
            .block_at(m.block[0], m.block[1], m.block[2], terrain);
        let hardness = registry.hardness(target)?;
        if hardness == 0 {
            return Some(1.0);
        }
        Some((m.progress as f32 / hardness as f32).clamp(0.0, 1.0))
    }

    /// One player's break.
    ///
    /// **Progress is abandoned, not banked** (§4.3): it is dropped when the
    /// button is released, when the player looks at a different block, or when
    /// the held tool changes. Each of those makes the stored `Mining` stop
    /// matching, and a non-match restarts from zero rather than resuming.
    fn tick_mining_for(&mut self, who: PlayerId, breaking: bool) {
        if self.is_spectating(who) {
            // A camera breaks nothing, and a swing in progress when F4 was
            // pressed is abandoned like any other.
            self.mining.remove(&who);
            return;
        }
        if !breaking {
            self.mining.remove(&who);
            self.creative_wait.remove(&who);
            return;
        }
        let Some(p) = self.sim.get(who) else {
            self.mining.remove(&who);
            return;
        };
        let creative = p.is_creative();
        // One click is one block: held down, the next goes a while later.
        if let Some(wait) = self.creative_wait.get_mut(&who).filter(|w| **w > 0) {
            if creative {
                *wait -= 1;
                return;
            }
        }
        let (origin, dir) = (p.pos.to_f32(), p.look_dir_f32().to_array());
        let held = p.inventory.selected_stack().map(|s| s.item());

        let Some(hit) = self.world.raycast(origin, dir, REACH, self.terrain()) else {
            // Looking at nothing in reach: whatever was in progress is gone.
            self.mining.remove(&who);
            return;
        };
        let (Some(registry), Some(terrain)) = (self.blocks_registry.as_deref(), self.terrain)
        else {
            return;
        };
        let target = self
            .world
            .block_at(hit.block[0], hit.block[1], hit.block[2], terrain);

        // Absent hardness means unbreakable -- no progress accrues, and no
        // amount of holding the button changes that.
        let Some(hardness) = registry.hardness(target) else {
            return;
        };
        // Creative breaks in exactly one tick, any tool, any hardness that
        // isn't already unbreakable (the `hardness` check above still
        // applies -- creative doesn't grant bedrock-breaking, only skips the
        // wait). `hardness` itself as the speed is the smallest change that
        // guarantees `progress >= hardness` below without a second branch
        // duplicating what "finished" already means.
        let speed = if p.is_creative() {
            hardness
        } else {
            match self.items.as_ref() {
                // Speed counts only on a block that is for this kind of tool
                // (`ORES_AND_TOOLS.md` §4.2); elsewhere a tool is a hand.
                Some(items) => items.work(held, registry.tool(target)).0,
                // Assets not yet wired: speed 1, §4.3's floor.
                None => 1,
            }
        };

        let fresh = Mining {
            block: hit.block,
            tool: held,
            progress: 0,
        };
        let m = match self.mining.get(&who) {
            Some(&m) if m.block == fresh.block && m.tool == fresh.tool => m,
            _ => fresh,
        };
        let progress = m.progress + speed;
        if progress < hardness {
            self.mining.insert(who, Mining { progress, ..m });
            return;
        }
        self.mining.remove(&who);
        if creative {
            self.creative_wait.insert(who, CREATIVE_REPEAT_TICKS);
        }
        // The server raycast to decide what was hit, and counted the ticks that
        // earned it. Nothing the client said is taken on trust here beyond
        // "the button is down", which is the only thing it can know.
        self.break_at_as(who, hit.block);
        self.publish_at(hit.block, Effect::CloseIfAt(hit.block));
    }

    /// Advance everything that ticks whether or not a player is doing anything:
    /// furnaces, and dropped items falling and ageing out.
    ///
    /// This is the half a dedicated server runs with no one connected. That it
    /// *is* a half — that the world does not stop when the player does — is the
    /// thing a headless server tests for free.
    pub fn tick_world(&mut self) {
        // Before the furnaces, so a client that walked into a chunk this tick is
        // owed that chunk's contents *and then* whatever changed in it -- rather
        // than a change to a block it has not been told exists.
        self.refresh_views();
        self.publish_player_states();
        self.tick_furnaces();
        self.tick_fluids();
        // Leaves that lost their trunk go, when their moment comes (SEASONS.md
        // §8.1): one look at the first entry when nothing is due.
        self.tick_due();
        // Dropped items fall, age out, and get picked up -- on the same fixed
        // clock as everything else (§10.4, Rule 1).
        if let Some(items) = self.items.as_ref() {
            let terrain = self.terrain();
            self.sim.tick_entities(&self.world, terrain, items);
        }
        // After they moved and were picked up, so a client hears the same tick.
        self.publish_floor();
    }

    /// The world's state reduced to one number (`cubara_sim::WorldHash`).
    ///
    /// **Over the simulation radius, not the whole world.** An infinite world
    /// has no "whole" to hash, and the simulation radius is exactly the part
    /// two machines running the same world have to agree about
    /// (`RESEARCH_MULTIPLAYER.md` §3.2) — a chunk nobody is simulating cannot
    /// have diverged, because nothing has happened in it.
    ///
    /// The region is derived from the player's position rather than read off
    /// the chunk lifecycle: `chunk_states().active()` is empty on a world that
    /// has been loaded but not yet ticked, so hashing that would make a
    /// freshly-restored world hash differently from the one that was saved —
    /// which is the one comparison this most needs to get right.
    pub fn hash(&self) -> cubara_sim::WorldHash {
        self.hash_with_workers(1)
    }

    /// [`hash`](Self::hash), computed across `workers` threads.
    ///
    /// The result must not depend on `workers` — that is Rule 1, and it is what
    /// the phase 2 gate's survival replay checks by running the same finished
    /// world through this at one thread and at several. `hash` fixes the count
    /// at 1 because a server hashing itself wants the answer, not the
    /// parallelism; a test that wants to prove the two agree needs to be able
    /// to ask for both.
    pub fn hash_with_workers(&self, workers: usize) -> cubara_sim::WorldHash {
        cubara_sim::WorldHash::compute(
            &self.sim,
            &self.world,
            &self.hash_region(),
            self.terrain(),
            workers,
        )
    }

    /// The chunks [`hash`](Self::hash) covers, in ascending order.
    ///
    /// Separate so a test can check it against what the world actually
    /// simulates -- see `the_hash_covers_every_chunk_that_is_simulating`.
    pub fn hash_region(&self) -> Vec<ChunkCoord> {
        let Some(who) = self.centre_player() else {
            // No players at all: nothing is simulating, so there is nothing to
            // hash. An empty region rather than a region around the origin,
            // which would be a claim about a place nobody is.
            return Vec::new();
        };
        let centre = ChunkCoord::from_world_pos(self.sim.player(who).pos.to_f32());
        let mut region = Vec::new();
        for x in (centre.x - SIM_RADIUS_CHUNKS)..=(centre.x + SIM_RADIUS_CHUNKS) {
            for y in (centre.y - SIM_HASH_VERTICAL_CHUNKS)..=(centre.y + SIM_HASH_VERTICAL_CHUNKS) {
                for z in (centre.z - SIM_RADIUS_CHUNKS)..=(centre.z + SIM_RADIUS_CHUNKS) {
                    region.push(ChunkCoord::new(x, y, z));
                }
            }
        }
        // Ascending coordinate order, which is what `compute` folds in.
        region.sort();
        region
    }

    /// Work out everything a save would write, without writing it (block 2.15).
    ///
    /// `None` when there are no assets yet, which is the same condition
    /// [`save_to`](Self::save_to) declines on: a world whose registries have not
    /// been loaded has no id table to write, and a save without one cannot be
    /// read back.
    ///
    /// The point of the split is that the returned plan borrows nothing, so the
    /// caller can hand it to another thread and let the tick carry on. The disk
    /// is the part of a save whose latency is unbounded.
    ///
    /// **The plan never writes over a world this session neither loaded nor
    /// wrote** ([`homes`]). One found in `dir` is moved aside; if that fails, the
    /// plan is for a new folder beside it ([`SavePlan::dir`]).
    ///
    /// [`SavePlan::dir`]: cubara_sim::SavePlan::dir
    pub fn plan_save(&mut self, dir: &std::path::Path) -> Option<cubara_sim::SavePlan> {
        let (registry, items, blocks) = (
            self.blocks_registry.as_deref()?,
            self.items.as_ref()?,
            self.terrain?,
        );
        let dir = self.homes.of(dir);
        match cubara_sim::plan_save(&dir, &self.sim, &self.world, registry, items, blocks) {
            Ok(plan) => Some(plan),
            Err(e) => {
                log::error!("could not prepare the world for saving: {e}");
                None
            }
        }
    }

    /// Write the world to disk (#179), in `dir` unless
    /// [`plan_save`](Self::plan_save) has to choose another folder.
    ///
    /// Best-effort and non-fatal: a failed save is logged, not a crash. Losing
    /// a session is bad; losing it *and* taking the process down with it is
    /// worse, and it may be shutting down precisely because something is
    /// already wrong.
    ///
    /// Returns where the world was written, for the one caller that must not
    /// carry on if it was not (the client's New World, keeping the old one).
    pub fn save_to(&mut self, dir: &std::path::Path) -> Option<std::path::PathBuf> {
        let plan = self.plan_save(dir)?;
        let written = plan.dir().to_path_buf();
        match plan.commit() {
            Ok(()) => {
                log::info!("world saved to {}", written.display());
                Some(written)
            }
            Err(e) => {
                log::error!("could not save the world: {e}");
                None
            }
        }
    }

    /// Replace this server's world with the one on disk, if there is one (#179).
    ///
    /// Returns whether anything was loaded. A missing save is the normal first
    /// run, not an error. A save that exists but *fails* to load is logged and
    /// ignored rather than fatal -- most often it is a version mismatch after
    /// the generator changed, and refusing to start over it would be worse than
    /// starting a fresh world.
    ///
    /// **Called after `set_assets`**, which stands the player on the ground:
    /// this overwrites that position with the saved one, so a player who quit
    /// in a mineshaft comes back to the mineshaft.
    pub fn load_from(&mut self, dir: &std::path::Path) -> bool {
        let (Some(registry), Some(items), Some(blocks)) = (
            self.blocks_registry.as_deref(),
            self.items.as_ref(),
            self.terrain,
        ) else {
            return false;
        };
        if !dir.join("level.ron").exists() {
            return false;
        }
        let unedited = |seed| self.unedited(seed);
        match cubara_sim::load_world_into(dir, registry, items, blocks, unedited) {
            Ok((mut sim, world)) => {
                // **Whoever is watching keeps a body.** A load replaces every
                // player with the save's, and a client already seated here --
                // the window's own, which attaches before it loads -- would
                // otherwise drive an id the new `Sim` has never heard of, and
                // its first click panics. Players the save *does* have win:
                // that is "you come back where you quit" (#179).
                //
                // Which saved player a newly-connected client *is* is a
                // separate question, and not answered here: a saved player
                // with no client simply stays in the world, as on a dedicated
                // server that restarts.
                for &who in self.views.keys() {
                    if let Some(p) = self.sim.get(who) {
                        sim.keep(who, *p);
                    }
                }
                self.sim = sim;
                self.world = Arc::new(world);
                self.fluids = fluid::Fluids::default();
                // The simulation radius is recomputed from scratch: the saved
                // world has no chunk lifecycle (§11), by design.
                self.sim_centre = None;
                self.homes.loaded(dir);
                log::info!("world loaded from {}", dir.display());
                true
            }
            Err(e) => {
                // Moved out of the way before anything can write over it: the
                // fresh world is saved to `dir` when the game closes, and a
                // world someone played must never be lost to a generator
                // change -- it can be loaded again by a build that reads it.
                match set_aside_as(dir, "unloaded") {
                    Ok(kept) => {
                        log::error!(
                            "could not load {}: {e} -- kept it as {} and starting a fresh world",
                            dir.display(),
                            kept.display()
                        );
                        self.set_aside = Some(kept);
                    }
                    Err(io) => log::error!(
                        "could not load {}: {e}, nor move it aside ({io}) -- starting a fresh \
                         world, which will not be saved over it",
                        dir.display()
                    ),
                }
                false
            }
        }
    }

    /// An unedited world of `seed` with the biomes and the woods this server's world has.
    fn unedited(&self, seed: u64) -> World {
        let (mut world, land) = (World::with_seed(seed), self.world.worldgen());
        if let Some(surfaces) = land.surfaces() {
            world = world.with_biomes(surfaces.clone());
        }
        if let Some(wood) = land.wood() {
            world = world.with_wood(wood.clone());
        }
        world
    }

    /// Replace this world with a fresh one on `seed` -- the pause menu's New
    /// World (`ROADMAP.md`, the owner's starting shape for the menu).
    ///
    /// What [`load_from`](Self::load_from) does with a save, done with nothing:
    /// a new `World` and a new `Sim`, and everybody watching keeps an id and
    /// gets a fresh body on the new world's ground. Nothing of the old world
    /// comes along -- not the inventory, not the dropped items, not a dig in
    /// progress -- because all of it belongs to the world it was found in,
    /// and that world is kept on disk, not destroyed (the caller's half).
    ///
    /// **Play mode does come along.** It is a setting chosen from the same
    /// menu, not something found in the world, so a player in creative lands
    /// in creative -- with the loadout [`Action::SetCreative`] grants, since
    /// the one they had stayed behind with the old inventory.
    ///
    /// Writes nothing to disk. The old world is the caller's to keep, because
    /// where it goes is a question about the player's saves directory rather
    /// than about this world.
    pub fn new_world(&mut self, seed: u64) {
        let watching: Vec<(PlayerId, bool)> = self
            .views
            .keys()
            .filter_map(|&who| self.sim.get(who).map(|p| (who, p.is_creative())))
            .collect();
        let fresh = || {
            Player::new(
                FixedVec3::from_blocks(0, 48, 0),
                Angle::from_radians(0.6),
                Angle::from_radians(-0.3),
            )
        };
        // The same `Sim` `Server::new` starts from: player 0 is seated by
        // `Sim::new` itself, so it is the one id not re-seated below.
        let mut sim = Sim::new(0, fresh());
        for &(who, _) in &watching {
            sim.keep(who, fresh());
        }
        // `Sim::new` seats player 0; nobody may be driving that one here.
        if !self.views.contains_key(&PlayerId::LOCAL) {
            sim.leave(PlayerId::LOCAL);
        }
        self.sim = sim;
        self.world = Arc::new(self.unedited(seed));
        self.fluids = fluid::Fluids::default();
        self.sim_centre = None;
        self.mining.clear();
        for &(who, creative) in &watching {
            self.place_on_ground_as(who);
            if creative {
                self.apply_as(who, Action::SetCreative(true));
            }
        }
    }
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    /// Take everything the local client has not been told yet.
    ///
    /// Drained, not borrowed: an effect applied twice is a desynchronised
    /// replica, and taking the queue is what makes that impossible rather than
    /// merely discouraged.
    pub fn drain_effects(&mut self) -> Vec<Effect> {
        self.drain_effects_for(self.local_or_panic())
    }

    /// The same, for a named client (block 2.11).
    pub fn drain_effects_for(&mut self, who: PlayerId) -> Vec<Effect> {
        self.views
            .get_mut(&who)
            .map(ClientView::drain)
            .unwrap_or_default()
    }

    /// A client's view, if it has one.
    pub fn view(&self, who: PlayerId) -> Option<&ClientView> {
        self.views.get(&who)
    }

    /// Give `who` a view, and owe them everything already in sight.
    ///
    /// Separate from `Sim::join` because a *player* existing and a *client*
    /// watching are different things: a dedicated server may hold a player
    /// whose connection dropped, and it should keep simulating them without
    /// queueing effects nobody will ever collect.
    pub fn open_view(&mut self, who: PlayerId) {
        self.views.entry(who).or_default();
        // A new pair of eyes has been told nothing.
        self.told_floor.remove(&who);
        self.refresh_view(who);
    }

    /// Drop a client's view. Their player may well still exist.
    pub fn close_view(&mut self, who: PlayerId) {
        self.views.remove(&who);
        self.told_floor.remove(&who);
    }

    /// Record the colour a client asked for, and tell everyone who can see
    /// them (block 2.12b).
    ///
    /// Told to *everyone* now, not only the people currently in view: a viewer
    /// who has not met them yet gets it from the backfill when they do.
    pub fn note_shirt(&mut self, who: PlayerId, shirt: crate::wire::Shirt) {
        self.shirts.insert(who, shirt);
        let watchers: Vec<PlayerId> = self.views.keys().copied().collect();
        for watcher in watchers {
            if watcher != who {
                self.publish_to(watcher, Effect::PlayerShirt { who, shirt });
            }
        }
    }

    /// The colour `who` asked to be drawn in, if they said.
    pub fn shirt_of(&self, who: PlayerId) -> Option<crate::wire::Shirt> {
        self.shirts.get(&who).copied()
    }

    /// Send `who` their own items, if they have changed since last time.
    ///
    /// Compared against what was last sent rather than tracked by a dirty flag:
    /// there are a dozen places that can change an inventory, and a flag that
    /// one of them forgets to set is a client whose hotbar is quietly wrong.
    /// Comparing is O(slots) once per client per tick, which is nothing beside
    /// the meshing.
    pub fn publish_self_items(&mut self, who: PlayerId) {
        let Some(now) = self.sim.get(who).map(ClientItems::of) else {
            return;
        };
        if self.last_items.get(&who) == Some(&now) {
            return;
        }
        self.last_items.insert(who, now.clone());
        self.publish_to(who, Effect::SelfItems(Box::new(now)));
    }

    /// Send `who` the server's view of their own player (block 2.12b).
    ///
    /// `seq` is the last input from that client the server had applied when this
    /// state was produced. The caller owns the counting, because it owns the
    /// connection the inputs arrived on -- a `Server` has no idea how many
    /// messages a link has carried, and should not.
    pub fn publish_self_state(&mut self, who: PlayerId, seq: u64) {
        let Some(state) = self.sim.get(who).map(|p| p.state()) else {
            return;
        };
        self.publish_to(who, Effect::SelfState { seq, state });
    }

    /// Tell everyone still watching that `who` has gone.
    ///
    /// Unfiltered by interest, deliberately, and it is the one place that is
    /// right: a client that was drawing someone needs to stop, and by the time
    /// this is called the departed player's position is no longer available to
    /// decide who could see them. Sending a departure to someone who was not
    /// watching costs nine bytes and no confusion; *not* sending it to someone
    /// who was leaves a person standing in their world forever.
    pub fn announce_departure(&mut self, who: PlayerId) {
        // Ids are never reused, so a stale entry could not be mistaken for
        // somebody else -- but a table that only grows is still a leak on a
        // server that stays up.
        self.last_pose.remove(&who);
        self.told.remove(&who);
        self.told_floor.remove(&who);
        for told in self.told.values_mut() {
            told.remove(&who);
        }
        self.last_items.remove(&who);
        for view in self.views.values_mut() {
            view.push(Effect::PlayerGone(who));
        }
    }

    /// Bring one client's interest set up to date with where its player is, and
    /// backfill any chunk that has just come into view.
    ///
    /// A no-op when the player has not changed chunk, which is most ticks.
    fn refresh_view(&mut self, who: PlayerId) {
        let Some(player) = self.sim.get(who) else {
            return;
        };
        // The camera while spectating, so you can look around far from your
        // body; the body again the moment you leave (owner, 2026-11-09).
        let centre = ChunkCoord::from_world_pos(player.view_pos().to_f32());
        let Some(view) = self.views.get_mut(&who) else {
            return;
        };
        let Some(previous) = view.recentre(centre) else {
            return;
        };
        let view = view.clone();

        // **Look the edits up, do not walk them.** The world held a handful of
        // edits once; one flood is a hundred thousand of them, and a player crosses
        // into another chunk several times a second. They are filed by place, so
        // what has come into sight is fetched from where it lies and the rest is
        // not touched (`docs/WATER_FLOW.md` §6.5).
        //
        // Edits before block entities, so a client applies the block before
        // whatever state hangs off it -- the same order `snapshot` uses.
        let mut owed = self.edits_in(&view.newly_visible_boxes(previous));
        for (pos, f) in self.world.block_entities() {
            if view.newly_visible(previous, *pos) {
                owed.push(Effect::BlockEntity {
                    pos: *pos,
                    entity: Some(*f),
                });
            }
        }

        // **And the people.** Sending only what changed (see
        // `publish_player_states`) has a trap in it: somebody who has been
        // standing still since before this viewer arrived never "changed", so
        // without this they are invisible. Walking towards a motionless person
        // would mean walking towards empty world -- a worse bug than the
        // bandwidth one, and the obvious fix for that bug is what introduces it.
        let arrivals: Vec<(PlayerId, FixedVec3, Angle, Angle)> = self
            .sim
            .players()
            .filter(|(id, _)| *id != who)
            .filter(|(_, p)| {
                self.views
                    .get(&who)
                    .is_some_and(|v| v.newly_visible(previous, block_of(p.pos)))
            })
            .map(|(id, p)| (id, p.pos, p.yaw(), p.pitch()))
            .collect();

        // Their colours, read before the view is borrowed mutably below.
        let arriving_shirts: Vec<Option<crate::wire::Shirt>> = arrivals
            .iter()
            .map(|(id, ..)| self.shirts.get(id).copied())
            .collect();

        if let Some(view) = self.views.get_mut(&who) {
            for e in owed {
                view.push(e);
            }
            for ((id, pos, yaw, pitch), shirt) in arrivals.into_iter().zip(arriving_shirts) {
                // The colour goes with the pose that introduces them, here as
                // well as in `publish_player_states`. Both are needed and for
                // different people: that one catches somebody who *moves* into
                // your view, this one catches everybody already standing there
                // when you arrive.
                //
                // Missing here, a joining client saw the whole world in grey
                // until each person happened to move -- and since block 2.15
                // a player standing still sends nothing at all, so somebody
                // idle stayed grey indefinitely. Found by three machines in one
                // world, not by a test.
                if let Some(shirt) = shirt {
                    view.push(Effect::PlayerShirt { who: id, shirt });
                }
                self.told.entry(who).or_default().insert(id);
                view.push(Effect::PlayerMoved {
                    who: id,
                    pos,
                    yaw,
                    pitch,
                });
            }
        }
    }

    /// Bring every client's interest set up to date. Once per tick.
    pub fn refresh_views(&mut self) {
        let watchers: Vec<PlayerId> = self.views.keys().copied().collect();
        for who in watchers {
            self.refresh_view(who);
        }
    }

    /// Every edited chunk in these boxes of chunks, each as one batch.
    fn edits_in(&self, boxes: &[(ChunkCoord, ChunkCoord)]) -> Vec<Effect> {
        let chunks = boxes
            .iter()
            .flat_map(|&(lo, hi)| self.world.edited_chunks_in(lo, hi));
        chunks.map(batch).collect()
    }

    /// Queue an effect for every client that can perceive `pos`.
    ///
    /// This is the whole of interest management on the outbound side: an effect
    /// nobody is near is **dropped**, not stored. That is what stops bytes
    /// growing with the number of players -- the alternative, keeping it in case
    /// someone walks past later, is how a per-client queue becomes a second copy
    /// of the world.
    fn publish_at(&mut self, pos: [i32; 3], effect: Effect) {
        for view in self.views.values_mut() {
            if view.perceives(pos) {
                view.push(effect.clone());
            }
        }
    }

    /// Queue an effect for one named client -- for effects that are about a
    /// *client* rather than about a place: opening a screen, and a command's
    /// answer.
    fn publish_to(&mut self, who: PlayerId, effect: Effect) {
        if let Some(view) = self.views.get_mut(&who) {
            view.push(effect);
        }
    }

    /// Tell each client where the *other* players near them are (block 2.11).
    ///
    /// This is the traffic interest management exists to bound, and the reason
    /// the scaling criterion is not vacuous: without it there is nothing in the
    /// per-client queue that could grow with the player count, and a test
    /// claiming the shape is flat would be measuring an empty room.
    ///
    /// Cost is O(watchers x players) when everyone is standing on the same
    /// spot, and that is correct -- a thousand people in one square genuinely do
    /// all have to see each other. The claim interest management makes is about
    /// the *spread-out* case, which is the one a world of five thousand is in.
    ///
    /// Iterated in `PlayerId` order on both sides, so what a client is told, and
    /// in what order, does not depend on a hash seed (Rule 1).
    fn publish_player_states(&mut self) {
        // **Only what changed.** This used to send every player's pose to every
        // viewer every tick, which a LAN test caught as 299 byte-identical
        // messages in 299 ticks for somebody standing still. The bandwidth
        // criterion did not notice, because it measures bytes against *player
        // count* and that stayed perfectly flat -- flat in player count and
        // wasteful per player are different properties, and only one of them was
        // being checked. `a_player_who_does_not_move_costs_nothing_to_watch` is
        // the other one.
        //
        // For a world meant to hold five thousand people, most of whom are
        // standing still at any instant, this is most of the bandwidth.
        let moved: Vec<(PlayerId, FixedVec3, Angle, Angle)> = self
            .sim
            .players()
            .filter(|(id, p)| self.last_pose.get(id) != Some(&(p.pos, p.yaw(), p.pitch())))
            .map(|(id, p)| (id, p.pos, p.yaw(), p.pitch()))
            .collect();

        for &(who, pos, yaw, pitch) in &moved {
            self.last_pose.insert(who, (pos, yaw, pitch));
        }

        let shirts = &self.shirts;
        for (&watcher, view) in self.views.iter_mut() {
            for &(who, pos, yaw, pitch) in &moved {
                if who == watcher {
                    continue; // you are not news to yourself
                }
                if view.perceives(block_of(pos)) {
                    // The appearance rides along with the pose that brings them
                    // into view: a client told where somebody is and not what
                    // they look like would draw them in a stranger's colour.
                    if let Some(&shirt) = shirts.get(&who) {
                        view.push(Effect::PlayerShirt { who, shirt });
                    }
                    self.told.entry(watcher).or_default().insert(who);
                    view.push(Effect::PlayerMoved {
                        who,
                        pos,
                        yaw,
                        pitch,
                    });
                }
            }
        }
        // Out of sight is gone, also for who only stopped moving there: they
        // would be left standing where they were last seen.
        for (watcher, view) in self.views.iter_mut() {
            let Some(told) = self.told.get_mut(watcher) else {
                continue;
            };
            let sim = &self.sim;
            told.retain(|&who| {
                let there = sim
                    .get(who)
                    .is_some_and(|p| view.perceives(block_of(p.pos)));
                if !there {
                    view.push(Effect::PlayerGone(who));
                }
                there
            });
        }
    }

    /// Tell each client what has changed on the floor in its sight.
    ///
    /// Compared against what it was last told, like the inventory: items are
    /// spawned, moved and removed in several places, and one that forgot to say
    /// so would leave a thing lying in a client's world for ever.
    fn publish_floor(&mut self) {
        if self.sim.entities.is_empty() && self.told_floor.values().all(BTreeMap::is_empty) {
            return;
        }
        let lying = self.sim.entities.sorted();
        for (&who, view) in self.views.iter_mut() {
            let told = self.told_floor.entry(who).or_default();
            let mut now = BTreeMap::new();
            for (key, d) in &lying {
                if !view.perceives(block_of(d.pos)) {
                    continue;
                }
                let what = (d.stack.item(), d.stack.count(), d.pos);
                if told.get(&key.0) != Some(&what) {
                    view.push(floor_item(key.0, what));
                }
                now.insert(key.0, what);
            }
            for &key in told.keys().filter(|key| !now.contains_key(key)) {
                view.push(Effect::FloorGone { key });
            }
            *told = now;
        }
    }

    /// Apply one action (§8.3). What changed comes back through
    /// [`drain_effects`](Self::drain_effects), not from here — the same way it
    /// will when the action arrived over a socket and the reply is a separate
    /// message rather than a return value.
    ///
    /// **The server raycasts here, not the client.** That is the point of the
    /// action being `Break` rather than `Break(block)`.
    pub fn apply(&mut self, action: Action) {
        self.apply_as(self.local_or_panic(), action);
    }

    /// The same, on behalf of a named client (block 2.11).
    ///
    /// Which client acted matters now, and not only for bookkeeping: `Open` is
    /// addressed to the person who clicked, where an edit is addressed to a
    /// *place* and reaches everyone standing near it. Over a socket this
    /// argument is "which connection sent this" -- the server's idea of who they
    /// are, never theirs, which is what makes section 3.4's rule structural.
    pub fn apply_as(&mut self, who: PlayerId, action: Action) {
        match action {
            Action::Interact => {
                if let Some(screen) = self.interact_as(who) {
                    self.publish_to(who, Effect::Open(screen));
                }
            }
            Action::Place => {
                // An interactive block under the crosshair takes precedence
                // over placing -- otherwise a bench is unusable the moment you
                // are holding anything, which is most of the time.
                if let Some(screen) = self.interact_as(who) {
                    self.publish_to(who, Effect::Open(screen));
                    return;
                }
                self.place_held_as(who);
            }
            Action::ClickSlot { slot, right } => self.click_slot_as(who, slot, right),
            Action::SelectHotbar(slot) => {
                if self.sim.get(who).is_some() {
                    self.sim.player_mut(who).inventory.select(slot);
                }
            }
            Action::CloseScreen => {
                self.close_screen_as(who);
            }
            Action::ClickFurnace { pos, slot } => self.click_furnace_as(who, pos, slot),
            Action::ClickChest { pos, slot, right } => self.click_chest_as(who, pos, slot, right),
            Action::SelectSlot(index) => {
                if (index as usize) < cubara_sim::HOTBAR_WIDTH {
                    self.sim.player_mut(who).inventory.select(index);
                    self.publish_self_items(who);
                }
            }
            Action::SetCreative(creative) => self.set_creative_as(who, creative),
            Action::Command(text) => self.apply_command(who, &text),
        }
    }

    /// Whether `who` is a spectator: a camera that takes no part in the world.
    /// Every action that touches the world asks this first.
    fn is_spectating(&self, who: PlayerId) -> bool {
        self.sim.get(who).is_some_and(Player::is_spectating)
    }

    /// Switch `who`'s *normal* play mode: the pause menu's `[C]`, and
    /// `/gamemode survival|creative`. It does not leave Spectator by itself
    /// (`[C]` works while spectating and changes what F4 returns you to);
    /// `/gamemode` leaves it explicitly.
    fn set_creative_as(&mut self, who: PlayerId, creative: bool) {
        if self.sim.get(who).is_none() {
            return;
        }
        self.sim.player_mut(who).set_creative(creative);
        if creative {
            if let (Some(blocks), Some(items)) =
                (self.blocks_registry.as_deref(), self.items.as_ref())
            {
                grant_creative_loadout(self.sim.player_mut(who), blocks, items);
            }
        }
        self.publish_self_items(who);
    }

    /// Run one typed command on `who`'s behalf, text already stripped of its
    /// leading `/` (§ the `Action::Command` doc comment).
    ///
    /// The set is the owner's (`ROADMAP.md`'s phase 3 note, 2026-09-26):
    /// `/tp`, `/give`, `/gamemode` and `/seed`, in both play modes. Whatever
    /// a command has to say goes back to whoever typed it as an
    /// [`Effect::CommandReply`] -- including why nothing happened, since a
    /// command that is silently ignored looks the same as one that worked.
    fn apply_command(&mut self, who: PlayerId, text: &str) {
        if self.sim.get(who).is_none() {
            return;
        }
        let mut words = text.split_whitespace();
        let reply = match words.next() {
            Some("tp") => {
                // As a log or a message writes them too: `[1, 2, 3]`.
                let rest = text.trim_start().trim_start_matches("tp");
                let numbers = rest.split(|c: char| c.is_whitespace() || "[](),".contains(c));
                let numbers = numbers.filter(|n| !n.is_empty()).map(str::parse::<f32>);
                let coords: Result<Vec<f32>, _> = numbers.collect();
                let Ok(&[x, y, z]) = coords.as_deref() else {
                    self.reply(who, "usage: /tp x y z".to_string());
                    return;
                };
                // Finite and inside the bound: `from_f32` saturates a huge
                // value to the edge of the fixed-point range, where physics
                // overflows (debug: panic; release: a hang).
                if ![x, y, z]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= TP_LIMIT_BLOCKS)
                {
                    self.reply(
                        who,
                        format!("/tp: coordinates must be within {TP_LIMIT_BLOCKS} blocks of the origin"),
                    );
                    return;
                }
                let player = self.sim.player_mut(who);
                let to = FixedVec3::from_f32([x, y, z]);
                // A spectator's view goes there, and the body keeps waiting where
                // F4 was pressed.
                if player.move_spectator(to) {
                    return;
                }
                player.pos = to;
                player.velocity = FixedVec3::ZERO;
                player.fall_distance = cubara_voxel::Fixed::ZERO;
                player.on_ground = false;
                return;
            }
            Some("seed") => format!("seed: {}", self.world.seed()),
            Some("gamemode") => match words.next() {
                // `/gamemode survival|creative` sets the normal mode and leaves
                // Spectator; `/gamemode spectator` is F4 pressed to enter
                // (owner, 2026-11-09).
                Some("creative") => {
                    self.sim.player_mut(who).leave_spectator();
                    self.set_creative_as(who, true);
                    "play mode: creative".to_string()
                }
                Some("survival") => {
                    self.sim.player_mut(who).leave_spectator();
                    self.set_creative_as(who, false);
                    "play mode: survival".to_string()
                }
                Some("spectator") => {
                    self.sim.player_mut(who).enter_spectator();
                    "play mode: spectator".to_string()
                }
                _ => "usage: /gamemode survival|creative|spectator".to_string(),
            },
            Some("give") => self.give_as(who, words.next(), words.next()),
            // Asked for with the rest, and not built: there is no time of day
            // to set. `Lighting::time_of_day` is plumbing for a day/night cycle
            // nobody has designed, and a cycle is a gameplay system -- the
            // owner's to shape, not a side effect of a command.
            Some("time") => "/time: the world has no time of day yet".to_string(),
            Some(other) => {
                format!("unknown command /{other} -- try /tp, /give, /gamemode or /seed")
            }
            None => return,
        };
        self.reply(who, reply);
    }

    /// `/give <item> [count]`: `count` of `item` (default one) into `who`'s
    /// inventory, by [`Inventory::add`](cubara_sim::Inventory::add)'s own rules.
    /// What does not fit is not given, and the reply says so. `item` may leave
    /// off the `cubara:` every shipped item starts with.
    fn give_as(&mut self, who: PlayerId, item: Option<&str>, count: Option<&str>) -> String {
        const USAGE: &str = "usage: /give <item> [count]";
        let Some(name) = item else {
            return USAGE.to_string();
        };
        let count: u32 = match count.map(str::parse) {
            None => 1,
            Some(Ok(n)) if n > 0 => n,
            Some(_) => return USAGE.to_string(),
        };
        let Some(items) = self.items.as_ref() else {
            return "no items are loaded".to_string();
        };
        let full_name = if name.contains(':') {
            name.to_string()
        } else {
            format!("cubara:{name}")
        };
        let Some(id) = items.id_of(&full_name) else {
            return format!("no item called {name}");
        };
        let max = items.max_stack(id) as u32;
        let inventory = &mut self.sim.player_mut(who).inventory;
        let mut given = 0;
        while given < count {
            let batch = (count - given).min(max) as u8;
            let Ok(stack) = items.new_stack(id, batch) else {
                break;
            };
            let left = inventory.add(stack, items).map_or(0, |s| s.count()) as u32;
            given += batch as u32 - left;
            if left > 0 {
                break;
            }
        }
        self.publish_self_items(who);
        if given == count {
            format!("gave {given} {full_name}")
        } else {
            format!("gave {given} of {count} {full_name} -- the inventory is full")
        }
    }

    /// Queue a command's answer for the one client that asked.
    fn reply(&mut self, who: PlayerId, text: String) {
        self.publish_to(who, Effect::CommandReply(text));
    }

    /// Everything a client needs to bring an empty replica up to date: every
    /// edit and every block entity, as ordinary [`Effect`]s.
    ///
    /// **The join handshake** (§8.3). A client that has just connected — or one
    /// whose world was replaced by a load — cannot be patched with a delta,
    /// because there is no delta from "a world it has never seen". The terrain
    /// is not in here and never will be: it is a pure function of the seed
    /// (§3.4), so the client generates it.
    ///
    /// The edits come out in position order and so are applied in position
    /// order, which is what makes a replica built from a snapshot identical to
    /// one built from the stream of edits that produced it (Rule 1).
    pub fn snapshot(&self) -> Vec<Effect> {
        self.snapshot_for(self.local_or_panic())
    }

    /// The join handshake for one named client (block 2.11).
    ///
    /// **Filtered to what that client can perceive**, which is the difference
    /// between a handshake whose size depends on how long the world has been
    /// played and one whose size depends on how much has been built *near the
    /// joiner*. On a server that has been up for a month those are not the same
    /// number.
    ///
    /// A client with no view yet gets everything -- that is the singleplayer and
    /// early-test path, where "everything" is what it can perceive anyway, and
    /// silently sending nothing would be the worse failure.
    ///
    /// **No terrain, ever** (design §3). Terrain is a pure function of the seed,
    /// proven bit-identical on both CI platforms, so the client generates it.
    /// That is what makes the byte count scale with how much players have
    /// *changed* the world rather than with how much of it they can see, and
    /// `the_join_handshake_carries_no_terrain` is what keeps it true.
    pub fn snapshot_for(&self, who: PlayerId) -> Vec<Effect> {
        let view = self.views.get(&who);
        let visible = |pos: [i32; 3]| match view {
            Some(v) => v.perceives(pos),
            None => true,
        };
        let edits = match view {
            Some(v) => self.edits_in(&v.newly_visible_boxes(None)),
            None => self.world.edited_chunks().map(batch).collect(),
        };
        let entities = self
            .world
            .block_entities()
            .filter(|(pos, _)| visible(**pos))
            .map(|(pos, f)| Effect::BlockEntity {
                pos: *pos,
                entity: Some(*f),
            });
        let lying = self.sim.entities.sorted();
        let floor = lying
            .into_iter()
            .filter(|(_, d)| visible(block_of(d.pos)))
            .map(|(key, d)| floor_item(key.0, (d.stack.item(), d.stack.count(), d.pos)));
        edits.into_iter().chain(entities).chain(floor).collect()
    }

    /// Tell the client to close whatever screen is showing the block at `pos`.
    ///
    /// `Action::Break` does this for itself; this exists for
    /// [`break_at`](Self::break_at), which is the entry point that bypasses the
    /// raycast and so bypasses the action.
    pub fn close_if_at(&mut self, pos: [i32; 3]) {
        self.publish_at(pos, Effect::CloseIfAt(pos));
    }

    /// Edit a block and record it for the client's replica.
    ///
    /// **Every authoritative block change goes through here.** One that did not
    /// would leave the client's world quietly wrong -- and quietly wrong in a
    /// replica is the failure mode with no symptom until someone walks into a
    /// wall that is not there.
    ///
    /// Public because that rule applies to tests too: a test that reaches past
    /// this into `server.world` is setting up a world the client will never be
    /// told about, and will then fail for a reason that has nothing to do with
    /// what it was testing.
    pub fn set_block(&mut self, pos: [i32; 3], block: BlockId) -> ChunkCoord {
        let (cc, old) = self.change_block(pos, block);
        if let Some(old) = old {
            self.ask_the_leaves(pos, old, block);
        }
        cc
    }

    /// [`set_block`](Self::set_block), and what stood there, but no leaf is asked whether it
    /// still holds: for a leaf whose moment has come, on which none hangs that does
    /// (`docs/SEASONS.md` §8.4).
    pub(crate) fn change_block(
        &mut self,
        pos: [i32; 3],
        block: BlockId,
    ) -> (ChunkCoord, Option<BlockId>) {
        let old = self
            .terrain
            .map(|t| self.world.block_at(pos[0], pos[1], pos[2], t));
        let world = Arc::make_mut(&mut self.world);
        let cc = match self.terrain {
            Some(blocks) => {
                let chunk = world.edit(pos, block, self.sim.tick, blocks);
                self.fluids_were_edited(pos, block, &blocks);
                chunk
            }
            // Before there are blocks there is no water among them.
            None => world.set_block(pos[0], pos[1], pos[2], block),
        };
        self.publish_at(pos, Effect::Edit { pos, block });
        if let Some(old) = old {
            self.after_edit(pos, old, block);
        }
        (cc, old)
    }

    /// Give the block at `pos` a furnace, and tell the client.
    pub fn add_furnace(&mut self, pos: [i32; 3]) {
        Arc::make_mut(&mut self.world).add_furnace(pos);
        self.note_block_entity(pos);
    }

    /// Give the block at `pos` an empty chest, and tell the client.
    pub fn add_chest(&mut self, pos: [i32; 3]) {
        Arc::make_mut(&mut self.world).add_chest(pos);
        self.note_block_entity(pos);
    }

    /// Set the furnace at `pos` to exactly `furnace`, and tell the client.
    ///
    /// The wholesale setter, for putting a world into a known state. Ordinary
    /// play does not use it -- smelting goes through [`tick_furnaces`](Self::tick_furnaces)
    /// and clicks through [`Action::ClickFurnace`], both of which journal for
    /// themselves.
    pub fn set_furnace(&mut self, pos: [i32; 3], furnace: Furnace) {
        Arc::make_mut(&mut self.world).put_furnace(pos, furnace);
        self.note_block_entity(pos);
    }

    /// Record the block entity at `pos` as it now stands, for the same reason.
    fn note_block_entity(&mut self, pos: [i32; 3]) {
        let entity = self.world.block_entity_at(pos).copied();
        self.publish_at(pos, Effect::BlockEntity { pos, entity });
    }

    /// Move an item between this player's inventory and their crafting grid.
    ///
    /// Every rule about what a click does already lives in `Crafting::click`;
    /// this only decides *whose* inventory it happens to, which is the part a
    /// client may not be trusted with (§3.4).
    pub fn click_slot_as(&mut self, who: PlayerId, slot: SlotRef, right: bool) {
        if self.is_spectating(who) {
            return;
        }
        let (Some(items), Some(book)) = (self.items.as_ref(), self.recipes.as_ref()) else {
            return;
        };
        if self.sim.get(who).is_none() {
            return;
        }
        // Validated before anything is touched: `Crafting::click` on an
        // inventory slot that does not exist would exchange the held stack
        // into it and then lose it, so an out-of-range index from the wire
        // must not reach it. Grid indices are already bounded there.
        if let SlotRef::Inventory(i) = slot {
            if i >= cubara_sim::SLOT_COUNT {
                log::debug!("{who:?} clicked inventory slot {i}, which does not exist");
                return;
            }
        }
        let player = self.sim.player_mut(who);
        let (crafting, inventory) = (&mut player.crafting, &mut player.inventory);
        crafting.click(slot, right, inventory, items, book);
    }

    /// Close this player's screen, putting the grid and the cursor back.
    ///
    /// Returns whether everything fitted. `false` means the screen should stay
    /// open, which is `Crafting::close`'s own rule: refusing to close is more
    /// honest than eating the items.
    pub fn close_screen_as(&mut self, who: PlayerId) -> bool {
        let Some(items) = self.items.as_ref() else {
            return false;
        };
        if self.sim.get(who).is_none() {
            return false;
        }
        let player = self.sim.player_mut(who);
        let closed = player.crafting.close(&mut player.inventory, items);
        if closed {
            // Back to the inventory's own grid. `close` emptied all nine cells
            // regardless of width, so narrowing strands nothing.
            player.crafting.set_width(2);
        }
        closed
    }

    /// Which ids the terrain is made of, or a treeless default before assets
    /// are set.
    ///
    /// Trees are solid, so physics and raycasting need this -- `is_solid_at`
    /// cannot answer from the density field alone any more. The fallback is a
    /// world with no trees rather than a panic: `Game::new()` runs before a
    /// window exists, and a headless test that never sets assets should still
    /// be able to walk around.
    pub fn terrain(&self) -> TerrainBlocks {
        self.terrain.unwrap_or(TerrainBlocks {
            oak: None,
            ores: cubara_world::OreSet::EMPTY,
            grass: cubara_voxel::BlockId::AIR,
            soil: cubara_voxel::BlockId::AIR,
            stone: cubara_voxel::BlockId::AIR,
            rock: TerrainBlocks::plain_rock(cubara_voxel::BlockId::AIR),
            ore: TerrainBlocks::plain_rock(cubara_voxel::BlockId::AIR),
            loose: TerrainBlocks::no_loose(cubara_voxel::BlockId::AIR),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: cubara_voxel::BlockId::AIR,
            moving_water: TerrainBlocks::STILL_WATER,
        })
    }
    /// Break the block at `block`, applying §4's drop and durability rules.
    /// The shared tail of [`break_block`](Self::break_block) (instant, for
    /// tests and for anything that bypasses mining) and
    /// [`tick_mining`](Self::tick_mining) (timed, what the game actually does),
    /// so the two cannot drift apart on what a break *yields*.
    pub fn break_at(&mut self, block: [i32; 3]) -> ChunkCoord {
        self.break_at_as(self.local_or_panic(), block)
    }

    /// The same, on behalf of a named player: **their** tool decides what the
    /// block yields, and **their** inventory receives it.
    ///
    /// Split out from [`break_at`](Self::break_at) because it was not split
    /// before, and the whole of this block is what that cost: every action ran
    /// as `self.local` whoever had sent it, so a second player mining put ore
    /// into the first player's pockets.
    pub fn break_at_as(&mut self, who: PlayerId, block: [i32; 3]) -> ChunkCoord {
        let [x, y, z] = block;
        // Whatever state the block owned goes with it (§7) -- but its contents
        // now spill onto the floor rather than being destroyed (block 2.5,
        // §10.4). This is one of the five sites that used to lose items.
        if let Some(entity) = Arc::make_mut(&mut self.world).remove_block_entity(block) {
            self.publish_at(
                block,
                Effect::BlockEntity {
                    pos: block,
                    entity: None,
                },
            );
            // Once: the entity left the world in the line above, so a second
            // break of the same position finds nothing to spill.
            let contents: Vec<_> = match entity {
                BlockEntity::Furnace(f) => [
                    (f.input, f.input_wear),
                    (f.fuel, f.fuel_wear),
                    (f.output, None),
                ]
                .into_iter()
                .filter_map(|(slot, wear)| slot.map(|(id, count)| (id, count, wear)))
                .collect(),
                BlockEntity::Chest(c) => {
                    c.stacks().map(|(_, s)| (s.item, s.count, s.wear)).collect()
                }
            };
            if let Some(items) = self.items.as_ref() {
                let spawned: Vec<_> = contents
                    .into_iter()
                    .filter_map(|(id, count, wear)| slot_stack(items, id, count, wear))
                    .collect();
                for stack in spawned {
                    self.sim
                        .entities
                        .spawn_item(stack, drop_centre(block), FixedVec3::ZERO);
                }
            }
        }

        // The drop is the optional part; the break is not. Assets are always
        // set in the real app, but making the whole action depend on them
        // would mean a missing registry shows up as clicks that silently do
        // nothing -- the least debuggable failure there is.
        //
        // Read the three as separate fields rather than through a helper: the
        // borrow checker tracks disjoint field borrows, so `items` can stay
        // borrowed while `self.sim.player_mut(who).inventory` is mutated. A helper
        // returning them all borrows the whole of `self`.
        if let (Some(registry), Some(terrain), Some(items)) = (
            self.blocks_registry.as_deref(),
            self.terrain,
            self.items.as_ref(),
        ) {
            let broken = self.world.block_at(x, y, z, terrain);
            let held = self.sim.player_mut(who).inventory.selected_stack();
            let held_tier = items.work(held.map(|s| s.item()), registry.tool(broken)).1;

            let drop = if self.sim.get(who).is_some_and(Player::is_creative) {
                // Creative already has unlimited access (the loadout granted
                // on entry, `grant_creative_loadout`) -- a drop on top of that
                // would just clutter the inventory, and there is no tool to
                // wear (the `Some(stack)` arm below is the only caller of
                // `wear_held_tool`, so skipping the drop skips that too).
                None
            } else if held_tier < registry.requires_tier(broken) {
                log::debug!(
                    "{} needs tier {}, holding tier {held_tier}: breaks, yields nothing",
                    registry.name_of(broken).unwrap_or("?"),
                    registry.requires_tier(broken),
                );
                None
            } else {
                match registry.drops(broken) {
                    DropRule::Nothing => None,
                    DropRule::SameName => registry
                        .name_of(broken)
                        .and_then(|name| items.id_of(name))
                        .map(|item| (item, 1u8)),
                    DropRule::Item(d) => items.id_of(&d.item).map(|item| (item, d.count)),
                    // The world's own dice, rolled only when something could
                    // come of it (SEASONS.md §8.2).
                    DropRule::Chance { item, one_in } => {
                        if self.sim.roll() * (one_in.max(1) as f32) < 1.0 {
                            items.id_of(&item.item).map(|id| (id, item.count))
                        } else {
                            None
                        }
                    }
                }
            };

            match drop.and_then(|(item, count)| items.new_stack(item, count).ok()) {
                Some(stack) => {
                    // Block 2.5: what does not fit falls on the floor rather
                    // than being destroyed (§10.4).
                    if let Some(rest) = self.sim.player_mut(who).inventory.add(stack, items) {
                        self.sim
                            .entities
                            .spawn_item(rest, drop_centre(block), FixedVec3::ZERO);
                    }
                    // Only a break that yielded something wears the tool.
                    self.wear_held_tool(who);
                }
                None => log::debug!(
                    "{} yielded nothing",
                    registry.name_of(broken).unwrap_or("?")
                ),
            }
        }

        self.set_block(block, BlockId::AIR)
    }

    /// Spend one point of the held tool's durability, removing the stack when
    /// it reaches zero (`PHASE2_ARCHITECTURE.md` §4, decision C).
    ///
    /// A no-op for anything that is not a tool: only an item declaring
    /// `durability` carries [`ItemState::Durability`], so an empty hand or a
    /// stack of planks falls through untouched.
    ///
    /// The worn stack is rebuilt rather than mutated because `ItemStack`
    /// enforces its own invariant (a stack with state is a stack of one), and
    /// going through `ItemStack::new` is what keeps that enforcement in one
    /// place.
    fn wear_held_tool(&mut self, who: PlayerId) {
        let Some(items) = self.items.as_ref() else {
            return;
        };
        let inv = &mut self.sim.player_mut(who).inventory;
        let slot = inv.selected_slot() as usize;
        let Some(stack) = inv.slot(slot) else {
            return;
        };
        let ItemState::Durability { remaining } = stack.state() else {
            return;
        };
        let left = remaining.saturating_sub(1);
        if left == 0 {
            inv.set_slot(slot, None);
            return;
        }
        let worn = ItemStack::new(
            stack.item(),
            stack.count(),
            ItemState::Durability { remaining: left },
            items.max_stack(stack.item()),
        )
        .ok();
        inv.set_slot(slot, worn);
    }

    /// If the targeted block is interactive, act on it and report `true`.
    ///
    /// Reads [`Interact`] off the block registry rather than comparing names.
    /// The name comparison this replaces carried a note saying block 2.4 was
    /// the point to generalise it, "with two real cases to design against" --
    /// the furnace is that second case.
    fn interact_as(&mut self, who: PlayerId) -> Option<Screen> {
        if self.is_spectating(who) {
            return None;
        }
        let (Some(registry), Some(terrain)) = (self.blocks_registry.as_deref(), self.terrain)
        else {
            return None;
        };
        let origin = self.sim.player_mut(who).pos.to_f32();
        let dir = self.sim.player_mut(who).look_dir_f32().to_array();
        let hit = self.world.raycast(origin, dir, REACH, self.terrain())?;
        let [x, y, z] = hit.block;
        match registry.interact(self.world.block_at(x, y, z, terrain)) {
            Interact::None => None,
            Interact::Bench => {
                // Width lives on `Crafting` (world state), not on the screen: a
                // 3x3 grid holding items in its outer cells is a different world
                // from a 2x2 one, and the hash already covers it.
                self.sim.player_mut(who).crafting.set_width(3);
                Some(Screen::Bench)
            }
            Interact::Furnace | Interact::BlastFurnace => {
                // A furnace placed before this block existed (or loaded from an
                // older save) has no entity yet; give it one on first use rather
                // than refusing to open.
                Arc::make_mut(&mut self.world).add_furnace([x, y, z]);
                self.note_block_entity([x, y, z]);
                Some(Screen::Furnace([x, y, z]))
            }
            Interact::Chest => {
                // As the furnace: a chest from before its entity existed (or a
                // stale position) gets an empty one on first use.
                Arc::make_mut(&mut self.world).add_chest([x, y, z]);
                self.note_block_entity([x, y, z]);
                Some(Screen::Chest([x, y, z]))
            }
        }
    }

    /// A click on the open furnace's screen.
    ///
    /// Swap-on-click, matching the crafting cursor's feel: clicking a furnace
    /// slot with something held puts it in, clicking with an empty hand takes
    /// what is there. The output slot is take-only -- putting an ingot back
    /// into the output would be a way to duplicate work when the next smelt
    /// completes and stacks onto it.
    ///
    /// Uses the crafting cursor (`player.crafting.held()`) rather than a second
    /// one, so a player never has two things in hand at once and closing either
    /// screen has one rule for what happens to it.
    ///
    /// **Authority, despite looking like UI.** It moves items between a player's
    /// hand and a block entity, which is world state -- so it happens here and
    /// comes back as a `BlockEntity` effect, rather than the client editing a
    /// furnace it does not own.
    fn click_furnace_as(&mut self, who: PlayerId, pos: [i32; 3], slot: FurnaceSlot) {
        if self.is_spectating(who) {
            return;
        }
        let Some(items) = self.items.as_ref() else {
            return;
        };
        // Block 2.14. Every other action is reach-limited for free, because the
        // server raycasts from the player and a raycast stops at `REACH`. This
        // one names its target, so nothing stops it reaching across the world
        // unless something here does.
        //
        // Without it a client could empty every furnace on the map without
        // moving -- and it would look like ordinary play in the log, because
        // each click is individually well-formed. The furnace-exists check
        // above cannot catch it: the furnace does exist, just not near them.
        if !self.within_reach(who, pos) {
            log::debug!("{who:?} clicked a furnace at {pos:?}, out of reach");
            return;
        }
        let held = self.sim.player_mut(who).crafting.held();
        let world = Arc::make_mut(&mut self.world);
        let Some(f) = world.furnace_at_mut(pos) else {
            // A furnace that is not there cannot be clicked. This is the
            // validation that makes `ClickFurnace`'s named position a lookup
            // rather than something the server took on trust.
            return;
        };
        let smelting = f.input.map(|(id, _)| id);
        let (slot, wear) = match slot {
            FurnaceSlot::Input => (&mut f.input, &mut f.input_wear),
            FurnaceSlot::Fuel => (&mut f.fuel, &mut f.fuel_wear),
            FurnaceSlot::Output => {
                // Take-only.
                if held.is_none() {
                    if let Some((id, count)) = f.output.take() {
                        if let Ok(stack) = items.new_stack(id, count) {
                            self.sim.player_mut(who).crafting.set_held(Some(stack));
                        }
                    }
                }
                self.note_block_entity(pos);
                return;
            }
        };
        // What leaves the slot keeps the wear it went in with; what enters
        // brings its own. No path rebuilds a tool from `(id, count)` alone.
        let previous = slot.take().map(|(id, c)| (id, c, wear.take()));
        if let Some(stack) = held {
            *slot = Some((stack.item(), stack.count()));
            *wear = match stack.state() {
                ItemState::Durability { remaining } => Some(remaining),
                ItemState::None => None,
            };
        }
        // Something else to smelt starts from nothing.
        if f.input.map(|(id, _)| id) != smelting {
            f.progress = 0;
        }
        let given = previous.and_then(|(id, c, w)| slot_stack(items, id, c, w));
        self.sim.player_mut(who).crafting.set_held(given);
        self.note_block_entity(pos);
    }

    /// A click on a place of the open chest's screen
    /// (`docs/ORES_AND_TOOLS.md` §13, step 3).
    ///
    /// The rules of a click are the bag's: [`Crafting::exchange`] decides what
    /// stays and what is held, on stacks the server rebuilt from what lay in the
    /// place, never from what the client says lay there. The reach check is
    /// [`click_furnace_as`](Self::click_furnace_as)'s, for the same reason: the
    /// position is named, so nothing else limits how far away it is.
    fn click_chest_as(&mut self, who: PlayerId, pos: [i32; 3], slot: u8, right: bool) {
        if self.is_spectating(who) {
            return;
        }
        let Some(items) = self.items.as_ref() else {
            return;
        };
        if !self.within_reach(who, pos) {
            log::debug!("{who:?} clicked a chest at {pos:?}, out of reach");
            return;
        }
        let slot = slot as usize;
        if slot >= cubara_world::CHEST_PLACES {
            return;
        }
        let held = self.sim.player_mut(who).crafting.held();
        let world = Arc::make_mut(&mut self.world);
        let Some(chest) = world.chest_at_mut(pos) else {
            return;
        };
        let current = chest.places[slot].and_then(|p| slot_stack(items, p.item, p.count, p.wear));
        let (new_slot, new_held) = Crafting::exchange(current, held, right, items);
        chest.places[slot] = new_slot.map(|st| ChestStack {
            item: st.item(),
            count: st.count(),
            wear: match st.state() {
                ItemState::Durability { remaining } => Some(remaining),
                ItemState::None => None,
            },
        });
        self.sim.player_mut(who).crafting.set_held(new_held);
        self.note_block_entity(pos);
    }

    /// One tick of every furnace in the world (`PHASE2_ARCHITECTURE.md` §7).
    ///
    /// Iterates positions in `BTreeMap` order, so which furnace ticks first is
    /// the positions' own order rather than a hash seed's -- Rule 1, and the
    /// same reason the hash iterates them that way.
    ///
    /// In this scope every furnace ticks every tick, because every loaded chunk
    /// is active. Block 2.6's dormant chunks and 2.7's catch-up are what change
    /// that, and [`Furnace::advance`] already takes an elapsed count so they can.
    pub fn tick_furnaces(&mut self) {
        let (Some(items), Some(smelting)) = (self.items.as_ref(), self.smelting.as_ref()) else {
            return;
        };

        // Bring the simulation radius up to date (§11): chunks the player has
        // left go dormant, chunks they have reached wake up.
        //
        // Only when the player has actually changed chunk. Standing still can
        // change no chunk's state, and this walks a (2r+1)²x3 box -- 243
        // lookups at radius 4 -- which is pure waste every tick the player is
        // not moving, which is most of them.
        // Which chunks tick is the union of two answers, and until block 2.16
        // there was only one of them. A player keeps a box around themselves
        // active; a **shard** keeps the chunks it was assigned active whether or
        // not anybody is there. A server holding a shard for a region nobody is
        // standing in used to simulate nothing at all -- it returned here, on
        // the missing player, before reaching a single furnace.
        let centre = self
            .centre_player()
            .map(|who| ChunkCoord::from_world_pos(self.sim.player(who).pos.to_f32()));
        if centre.is_none() && self.assigned.is_empty() {
            // Nobody here and nothing assigned: this server genuinely has
            // nothing to simulate, which is the honest answer rather than an
            // early return hiding a shard.
            return;
        }
        let now = self.sim.tick;

        let mut want = match centre {
            Some(c) => cubara_world::simulation_box(c, SIM_RADIUS_CHUNKS),
            None => std::collections::BTreeSet::new(),
        };
        want.extend(self.assigned.iter().copied());

        // Recomputing the set every tick would walk a 243-chunk box for a player
        // who has not moved, which is most ticks. The centre changing is still
        // the trigger; an assignment change goes through `assign`, which clears
        // the memo.
        let woken = if self.sim_centre == centre && !self.assigned_changed {
            Vec::new()
        } else {
            self.sim_centre = centre;
            self.assigned_changed = false;
            Arc::make_mut(&mut self.world).keep_simulating(&want, now)
        };
        let caught_up: std::collections::BTreeMap<ChunkCoord, u64> =
            woken.into_iter().map(|w| (w.coord, w.elapsed)).collect();

        let blocks = self.blocks_registry.as_deref();
        let terrain = self.terrain();
        let world = Arc::make_mut(&mut self.world);
        let positions = world.furnace_positions();
        if positions.is_empty() {
            return;
        }

        // **One pass over the block entities**, not one pass per chunk. The
        // obvious shape -- for each active chunk, find the entities in it --
        // is O(chunks x entities) and allocates a vector of every block entity
        // in the world for each of the 243 chunks in range. This is O(entities).
        // Which ones actually changed, so the client is told about those and
        // not about the hundred furnaces sitting idle with no fuel. Collected
        // rather than journalled in the loop because `world` is borrowed from
        // `self` for the whole of it.
        let mut changed = Vec::new();
        // And the furnaces whose block is not the one their fire asks for,
        // with the one it does.
        let mut relit = Vec::new();
        let twins = &self.lit_twins;
        for pos in positions {
            let coord = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
            if world.chunk_states().get(coord) != ChunkState::Active {
                continue;
            }
            // A chunk that woke this tick owes the ticks it slept through *plus*
            // this one -- the same total the two-pass version produced, which is
            // what keeps the dormancy gate test passing.
            let ticks = caught_up.get(&coord).copied().unwrap_or(0) + 1;
            // Which furnace this is is asked of the block that stands there, on
            // every tick: a burning twin answers the same (`interact`), and the
            // entity, the save and the hash keep one form for both
            // (`ORES_AND_TOOLS.md` §12.1). A position with no furnace block
            // keeps the old answer, the plain furnace.
            let block = world.block_at(pos[0], pos[1], pos[2], terrain);
            let at = blocks
                .and_then(|r| Station::of(r.interact(block)))
                .unwrap_or_default();
            let fire = |world: &World| world.furnace_at(pos).map_or(0, |f| f.burning);
            let before = fire(world);
            if advance_furnace(world, pos, ticks, at, items, smelting) {
                changed.push(pos);
            }
            // **The block follows the fire, not the lighting of it**
            // (`docs/LIGHT.md` step 9): asked of every furnace that ticks, so
            // one that was burning in a save from before there was a lit block
            // glows from its first tick, and one a save left lit and cold goes
            // dark. The block was read for `at` already.
            if let Some(block) = following_the_fire(twins, block, before, fire(world)) {
                relit.push((pos, block));
            }
        }
        for pos in changed {
            self.note_block_entity(pos);
        }
        // An edit like any other: the clients are told, and what is in the
        // furnace stays, since that is kept by its position.
        for (pos, block) in relit {
            self.set_block(pos, block);
        }
    }

    /// Whether `who` could actually touch the block at `pos` (block 2.14).
    ///
    /// Measured from the eye to the **centre** of the block, and compared
    /// against `REACH` plus the half-diagonal of a unit cube. That slack is not
    /// generosity: a raycast — which is what every other action is limited by —
    /// stops when it *enters* a block, so it can legitimately hit a block whose
    /// centre is further away than `REACH`. Comparing centre-to-eye against a
    /// bare `REACH` would reject clicks the player can plainly make, and a
    /// check that rejects legitimate play is a check that gets loosened until
    /// it does nothing.
    ///
    /// Float arithmetic, deliberately: this is a *rejection test* rather than
    /// world state. It never decides where anything ends up, so it is not
    /// authority in §3.5's sense, and a last-bit disagreement between two
    /// machines cannot desynchronise anything -- the server that owns the world
    /// is the only one that runs it.
    fn within_reach(&self, who: PlayerId, pos: [i32; 3]) -> bool {
        let Some(p) = self.sim.get(who) else {
            return false;
        };
        let eye = p.pos.to_f32();
        let centre = [
            pos[0] as f32 + 0.5,
            pos[1] as f32 + 0.5,
            pos[2] as f32 + 0.5,
        ];
        let d = [centre[0] - eye[0], centre[1] - eye[1], centre[2] - eye[2]];
        let limit = REACH + HALF_DIAGONAL;
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= limit * limit
    }

    /// Break whatever `who` is looking at, right now, and report which block
    /// it was.
    ///
    /// **Not reachable from a client.** There is no `Action` for it since block
    /// 2.14: an instant break is exactly the thing mining time exists to
    /// prevent, and a message that asks for one cannot be validated, because the
    /// server has no way to check a duration it did not measure. Play reaches
    /// breaking through [`tick_mining_all`](Self::tick_mining_all), which counts
    /// the ticks itself.
    ///
    /// What remains is a server-side entry point: tests that want a block gone
    /// without holding a button for thirty ticks, and anything the server
    /// decides to break for its own reasons.
    pub fn break_looked_at_as(&mut self, who: PlayerId) -> Option<[i32; 3]> {
        let block = self.break_looked_at_inner(who)?;
        self.publish_at(block, Effect::CloseIfAt(block));
        Some(block)
    }

    fn break_looked_at_inner(&mut self, who: PlayerId) -> Option<[i32; 3]> {
        if self.is_spectating(who) {
            return None;
        }
        let origin = self.sim.player_mut(who).pos.to_f32();
        let dir = self.sim.player_mut(who).look_dir_f32().to_array();
        let hit = self.world.raycast(origin, dir, REACH, self.terrain())?;
        self.break_at_as(who, hit.block);
        Some(hit.block)
    }
    /// Place the held hotbar item's block against the targeted face, consuming
    /// one of it.
    ///
    /// The same name mapping as [`break_block`](Self::break_block), backwards.
    /// An item with no matching block -- a stick, an ingot -- places nothing
    /// **and consumes nothing**: a click that does nothing must not quietly
    /// spend an item.
    fn place_held_as(&mut self, who: PlayerId) -> Option<ChunkCoord> {
        if self.is_spectating(who) {
            return None;
        }
        // An interactive block under the crosshair takes precedence over
        // placing. Otherwise a bench would be unusable the moment you are
        // holding anything -- which is most of the time.
        let registry = self.blocks_registry.as_deref()?;
        let items = self.items.as_ref()?;
        let held = self.sim.player_mut(who).inventory.selected_stack()?;
        // The block an item puts down is the one of its name, unless its file
        // names another (the leaf a player places never falls).
        let block = registry.id_of(
            items
                .places(held.item())
                .or_else(|| items.name_of(held.item()))?,
        )?;

        let origin = self.sim.player_mut(who).pos.to_f32();
        let dir = self.sim.player_mut(who).look_dir_f32().to_array();
        let hit = self.world.raycast(origin, dir, REACH, self.terrain())?;
        let target = [
            hit.block[0] + hit.normal[0],
            hit.block[1] + hit.normal[1],
            hit.block[2] + hit.normal[2],
        ];
        // One looks past a torch at what is behind it, so the way to that can be
        // through the torch's own block: nothing is put where one stands.
        if self.world.torch_at(target, self.terrain()).is_some() {
            return None;
        }

        // A sapling goes on the ground its species grows on, from above, into
        // air; anywhere else the click does nothing and spends nothing
        // (SEASONS.md §8.2).
        if registry.sapling_of(block).is_some() {
            let terrain = self.terrain?;
            let ground = self
                .world
                .block_at(hit.block[0], hit.block[1], hit.block[2], terrain);
            let grows_on = terrain.oak.map(|o| o.grows_on)?;
            let free = self
                .world
                .block_at(target[0], target[1], target[2], terrain)
                == BlockId::AIR;
            if hit.normal != [0, 1, 0] || !grows_on.holds(ground) || !free {
                return None;
            }
        }

        // A torch goes on the face one looks at, the top of a block or a side of
        // it, where a solid block holds it and there is air for it. Under a
        // ceiling, against another torch or in water the click does nothing and
        // spends nothing.
        let block = if registry.torch_face(block).is_some() {
            let terrain = self.terrain?;
            let at = |[x, y, z]: [i32; 3]| self.world.block_at(x, y, z, terrain);
            let axis = hit.normal.iter().position(|&n| n != 0)?;
            let on = Face::from_axis_sign(axis, hit.normal[axis] as i8);
            if !terrain.is_solid(at(hit.block)) || at(target) != BlockId::AIR {
                return None;
            }
            registry.torch_on(block, on)?
        } else {
            block
        };

        // Not into anybody: it would stand round their head or their legs.
        if registry.is_solid(block)
            && self
                .sim
                .players()
                .any(|(_, p)| !p.is_spectating() && stands_in(p, target))
        {
            return None;
        }

        // Only now that the placement is certain to happen. Creative doesn't
        // spend it -- `held` above already proved the slot isn't empty, which
        // is all creative needs; what's left keeps its full count.
        if !self.sim.player_mut(who).is_creative() {
            let slot = self.sim.player_mut(who).inventory.selected_slot() as usize;
            self.sim.player_mut(who).inventory.take_one(slot, items)?;
        }

        // A block that owns state gets it the moment it is placed, rather than
        // on first use -- so a furnace someone never opens still ticks, and the
        // world hash covers it either way.
        let interactive = self
            .blocks_registry
            .as_deref()
            .map(|r| {
                matches!(
                    r.interact(block),
                    Interact::Furnace | Interact::BlastFurnace
                )
            })
            .unwrap_or(false);
        let is_chest = self
            .blocks_registry
            .as_deref()
            .is_some_and(|r| r.interact(block) == Interact::Chest);
        let cc = self.set_block(target, block);
        if interactive {
            Arc::make_mut(&mut self.world).add_furnace(target);
            self.note_block_entity(target);
        }
        if is_chest {
            Arc::make_mut(&mut self.world).add_chest(target);
            self.note_block_entity(target);
        }
        Some(cc)
    }
}

/// Whether any of `p`'s body is in `cell`.
fn stands_in(p: &Player, cell: [i32; 3]) -> bool {
    use cubara_sim::physics::{EYE_HEIGHT, HALF_WIDTH, HEIGHT};
    use cubara_voxel::Fixed;
    let feet = p.pos.y - EYE_HEIGHT;
    let lo = [p.pos.x - HALF_WIDTH, feet, p.pos.z - HALF_WIDTH];
    let hi = [p.pos.x + HALF_WIDTH, feet + HEIGHT, p.pos.z + HALF_WIDTH];
    (0..3).all(|i| lo[i] < Fixed::from_blocks(cell[i] + 1) && hi[i] > Fixed::from_blocks(cell[i]))
}

/// The block a furnace should be and is not: its lit twin while it burns, the
/// plain one once it is out. `twins` are the plain blocks, each with its lit
/// one; `before` and `after` are the fire left before this tick and after it.
/// A block that is neither, or the right one already, is left alone.
///
/// **Out is: no fire before the tick and none after.** A fire that ends is 0
/// at the end of its tick and takes the next log at the start of the next, so
/// a furnace with more to burn is at 0 between two logs. Going dark there
/// would be two edits a log, and the room's light gone for a blink.
fn following_the_fire(
    twins: &[(BlockId, BlockId)],
    block: BlockId,
    before: u32,
    after: u32,
) -> Option<BlockId> {
    twins.iter().find_map(|&(plain, lit)| {
        if after > 0 && block == plain {
            Some(lit)
        } else if before == 0 && after == 0 && block == lit {
            Some(plain)
        } else {
            None
        }
    })
}

/// A furnace slot's contents back as a stack, with its tool's remaining wear.
fn slot_stack(items: &ItemRegistry, id: ItemId, count: u8, wear: Option<u16>) -> Option<ItemStack> {
    match wear {
        Some(remaining) => ItemStack::new(
            id,
            count,
            ItemState::Durability { remaining },
            items.max_stack(id),
        )
        .ok(),
        None => items.new_stack(id, count).ok(),
    }
}

/// Advance one furnace by `ticks`, whether that is one ordinary tick or a
/// dormant chunk's whole backlog. Reports whether anything about it changed, so
/// the caller can tell a client about the ones that did (§8.3) and stay quiet
/// about the ones idling with no fuel.
fn advance_furnace(
    world: &mut World,
    pos: [i32; 3],
    ticks: u64,
    at: Station,
    items: &ItemRegistry,
    smelting: &SmeltBook,
) -> bool {
    let Some(f) = world.furnace_at_mut(pos) else {
        return false;
    };
    // Resolved to plain numbers once, here: a furnace only ever asks about the
    // one item in its fuel slot and the one its recipe outputs, so nothing in
    // the catch-up needs a registry (§12.3).
    let recipe = f.input.and_then(|(id, _)| smelting.for_input(at, id));
    let ctx = SmeltCtx {
        recipe,
        fuel_burn: f.fuel.and_then(|(id, _)| items.burn_ticks(id)),
        output_max: recipe.map(|r| items.max_stack(r.output)).unwrap_or(64),
    };
    // Bounded catch-up (§12.1): one ordinary tick and a million-tick backlog go
    // through the same call, and cost the same.
    f.advance(ticks, &ctx).changed
}
/// How far from the player, in chunks, the simulation keeps running
/// (`PHASE2_ARCHITECTURE.md` §11.4).
///
/// **Deliberately unrelated to render distance.** Coupling them would let the
/// settings menu quietly change what the world simulates. Small, because
/// simulation is the expensive part and dormancy is what makes a big world
/// affordable; expected to grow once block 2.7 makes a dormant chunk nearly
/// free.
pub(crate) const SIM_RADIUS_CHUNKS: i32 = 4;

impl Effect {
    /// The blocks this changes, one or a batch of them: what a replica writes.
    /// None for an effect that is not about blocks.
    pub fn edits(&self) -> impl Iterator<Item = ([i32; 3], BlockId)> + '_ {
        let one = match self {
            Effect::Edit { pos, block } => Some((*pos, *block)),
            _ => None,
        };
        let many = match self {
            Effect::Edits { chunk, cells } => Some(placed_edits(*chunk, cells)),
            _ => None,
        };
        one.into_iter().chain(many.into_iter().flatten())
    }
}

/// The edits of one chunk, whole.
fn batch((chunk, edits): (ChunkCoord, &Arc<ChunkEdits>)) -> Effect {
    Effect::Edits {
        chunk,
        cells: edits.to_vec(),
    }
}

/// The vertical half-height of [`Server::hash`]'s region, in chunks.
///
/// Matches the world's own simulated band. Its constant is private to
/// `cubara-world` and this is a hash region rather than a lifecycle decision,
/// so it is stated here rather than reached for.
/// `the_hash_covers_every_chunk_that_is_simulating` is what stops the two
/// drifting: if the world's band grows past this, that test fails.
pub(crate) const SIM_HASH_VERTICAL_CHUNKS: i32 = 2;
/// Which block a position stands in.
fn block_of(pos: FixedVec3) -> [i32; 3] {
    [
        pos.x.floor_block(),
        pos.y.floor_block(),
        pos.z.floor_block(),
    ]
}

/// The middle of block `b`, where an item dropped by breaking it appears.
fn drop_centre(b: [i32; 3]) -> FixedVec3 {
    let half = cubara_voxel::Fixed::from_raw(cubara_voxel::fixed::ONE / 2);
    FixedVec3::from_blocks(b[0], b[1], b[2]) + FixedVec3::new(half, half, half)
}

/// Fill `player`'s *empty* inventory slots with a full stack of every block
/// the registry knows how to place, one stack each, in registry id order.
///
/// **Only empty slots.** Entering creative does not touch whatever survival
/// already earned -- clobbering it would be destructive for no reason a menu
/// click should carry, and the classic voxel game's own creative switch is non-destructive
/// the same way. A player who already has a full inventory simply gets
/// nothing new from this; what they already hold stops depleting instead
/// (`place_held_as`'s creative branch).
///
/// Stops when either every placeable block has one, or the inventory runs
/// out of empty slots -- there is no picker screen to fall back on
/// (`ROADMAP.md`'s phase 3 note), so a registry with more placeable blocks
/// than [`cubara_sim::SLOT_COUNT`] simply doesn't fit everything at once,
/// same as a survival inventory that's too full to pick something up.
fn grant_creative_loadout(player: &mut Player, blocks: &BlockRegistry, items: &ItemRegistry) {
    let mut slot = 0usize;
    for id in blocks.ids() {
        if id == BlockId::AIR {
            continue;
        }
        let Some(item) = blocks
            .name_of(id)
            .and_then(|name| items.id_of(name))
            .and_then(|item| items.new_stack(item, items.max_stack(item)).ok())
        else {
            continue;
        };
        // `< SLOT_COUNT` here is redundant with the `>= SLOT_COUNT` break
        // below, not load-bearing on its own -- `Inventory::slot` is
        // bounds-checked (`self.slots.get(index)`), so `slot ==
        // SLOT_COUNT` would just read `None` and the `&&` would stop the
        // loop anyway. Left in because it says the same thing the break
        // does, not because removing it would misbehave -- a mutation to
        // `<=` here is inert and check-tests-can-fail.sh's survivor is
        // this loop confirming exactly that, not a gap.
        while slot < cubara_sim::SLOT_COUNT && player.inventory.slot(slot).is_some() {
            slot += 1;
        }
        if slot >= cubara_sim::SLOT_COUNT {
            break;
        }
        player.inventory.set_slot(slot, Some(item));
        slot += 1;
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    /// [`Server::hash`] states its own vertical band because `cubara-world`'s
    /// is private. That is a duplicated constant, so it needs a check: every
    /// chunk the world is actually simulating must be inside the region the
    /// hash covers.
    ///
    /// If the world's simulated band ever grows past the hash's, this fails —
    /// which is what stops two servers agreeing on a hash that quietly stopped
    /// covering the part of the world where they could disagree.
    #[test]
    fn the_hash_covers_every_chunk_that_is_simulating() {
        let mut server = Server::new();
        server.open(std::path::Path::new("/nonexistent-so-a-fresh-world"));
        // One tick is enough to establish the simulation radius.
        server.tick_sim(&InputFrame::default());
        server.tick_world();

        let region: std::collections::BTreeSet<_> = server.hash_region().into_iter().collect();
        let active: Vec<_> = server.world.chunk_states().active().collect();
        assert!(!active.is_empty(), "the radius was established");
        for coord in active {
            assert!(
                region.contains(&coord),
                "{coord:?} is simulating but is outside the hashed region"
            );
        }
    }

    /// **The spawn search never lands in a lake** (#353 with the lakes switched on): the
    /// search for open surface started in the middle of each of the biggest wet lakes
    /// of seed 1000 ends on a dry column outside the lake's outline, not in its water.
    /// `spawn_is_never_under_water` (the integration test) holds the rule for the
    /// spawns themselves; this one makes the search start where the water is.
    #[test]
    fn the_spawn_search_started_in_a_lake_ends_on_the_shore() {
        use cubara_world::map::cache::RegionKey;
        let mut server = Server::new();
        server.open(std::path::Path::new("/nonexistent-so-a-fresh-world"));
        server.new_world(1000);
        let terrain = server.terrain.expect("assets are loaded");
        let maps = server.world.maps().clone();
        let mut lakes: Vec<_> = (-1..=1)
            .flat_map(|rz| (-1..=1).map(move |rx| (rx, rz)))
            .flat_map(|(rx, rz)| maps.made(RegionKey::new(0, rx, rz)).lakes.to_vec())
            .filter(|l| !l.dry)
            .collect();
        lakes.sort_by(|a, b| b.r.total_cmp(&a.r).then(a.id.cmp(&b.id)));
        lakes.dedup_by_key(|l| l.id);
        // A lake under a canyon's lift is dropped by the guard and holds no water: take the
        // biggest ones whose middle is water in the game. (Asked of no more lakes than it
        // takes to find three: they lie hundreds of kilometres apart, and each is land
        // to make.)
        let middle_is_water = |x: i32, z: i32| {
            maps.ground(x, z) >= 256 && server.world.column(x, z).water_top.is_some()
        };
        let wet = lakes
            .iter()
            .filter(|l| middle_is_water(l.x as i32, l.z as i32));
        let lakes: Vec<_> = wet.take(3).collect();
        assert_eq!(lakes.len(), 3, "too few wet lakes");
        for l in lakes {
            let (cx, cz) = (l.x as i32, l.z as i32);
            // The search reaches `SPAWN_SEARCH_RADIUS`, a big lake is wider: start
            // 20 blocks inside its edge, going east from the middle.
            let mut x = cx;
            while server.world.column(x + 1, cz).water_top.is_some() {
                x += 1;
            }
            let start = x - 20;
            assert!(server.world.column(start, cz).water_top.is_some());
            let at = server
                .open_surface_near(start, cz, terrain, false)
                .expect("a surface within the search radius");
            let (sx, sz) = (at.x.to_f32().floor() as i32, at.z.to_f32().floor() as i32);
            assert_eq!(server.world.column(sx, sz).water_top, None, "({sx}, {sz})");
        }
    }

    /// **The spawn's candidate test gives the answer of the fine ground**
    /// (#361 decision 5): `is_temperate_land` asks the climate's noise alone,
    /// then the climate with the coarse ground and `SPAWN_TEMPERATE_MARGIN`,
    /// before it asks the fine ground, and must say what asking the fine ground
    /// alone says -- land, and temperate at the surface -- at every point of the
    /// rings it walks. Three worlds round the edge of the band and past it (the
    /// default seed's old start was too dry, seed 0's too cold, and seed 677 is
    /// the first whose origin is polar), every point 256 apart within 6 km. Not
    /// vacuous: points of both answers, and land points each of the two early
    /// questions turned down before the fine ground was asked. Seen red with the
    /// margin at 0 (a temperate point is passed over) and with the last answer
    /// read at the coarse ground instead of the fine one.
    #[test]
    fn the_candidate_test_gives_the_answer_of_the_fine_ground() {
        let mut counts = [0u32; 4];
        for seed in [cubara_world::DEFAULT_SEED, 0, 677] {
            let mut server = Server::new();
            server.new_world(seed);
            let maps = server.world.maps().clone();
            for lz in -24..=24 {
                for lx in -24..=24 {
                    let (x, z) = (lx * SPAWN_LAND_STEP, lz * SPAWN_LAND_STEP);
                    let surface = server.world.surface_height(x, z);
                    let c = cubara_world::climate::climate(&maps, x, z);
                    let fine =
                        surface >= SEA_LEVEL + SPAWN_LAND_ABOVE_SEA && c.is_temperate(surface);
                    assert_eq!(
                        server.is_temperate_land(x, z),
                        fine,
                        "seed {seed} ({x}, {z}): surface {surface}, {c:?}"
                    );
                    counts[usize::from(fine)] += 1;
                    if surface >= SEA_LEVEL + SPAWN_LAND_ABOVE_SEA {
                        let coarse = server.coarse_ground(x, z);
                        if !cubara_world::climate::may_be_temperate_above_sea(
                            maps.climate_rules(),
                            maps.seed(),
                            x,
                            z,
                        ) {
                            counts[2] += 1;
                        } else if !c.is_temperate_between(
                            coarse - SPAWN_TEMPERATE_MARGIN,
                            coarse + SPAWN_TEMPERATE_MARGIN,
                        ) {
                            counts[3] += 1;
                        }
                    }
                }
            }
        }
        assert!(
            counts.iter().all(|&n| n > 50),
            "not temperate / temperate / land turned down by the noise / by the coarse ground: {counts:?}"
        );
    }

    /// A fresh server has no assets, and must still be usable — `Game::new()`
    /// builds one before a window exists, and a headless test that never loads
    /// anything should still be able to walk around.
    #[test]
    fn a_server_with_no_assets_still_ticks() {
        let mut server = Server::new();
        server.tick_sim(&InputFrame::default());
        server.tick_world();
        assert_eq!(server.sim.tick, 1);
    }
}
