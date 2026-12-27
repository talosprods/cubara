//! The game: world state, the simulation, and what input does to them.
//!
//! Deliberately separate from the renderer (`ARCHITECTURE.md` Rule 3). The renderer
//! draws what it is given; it does not decide where the player is looking or which
//! block a click breaks. When those lived on `Renderer` it could place blocks, which
//! is the boundary error the rule names — and the pattern that makes the reference
//! anti-pattern codebase impossible to change one system at a time.
//!
//! Nothing here touches the GPU, so all of it is testable without an adapter. It does
//! own the fixed-timestep accumulator (block 1.6, issue #57): [`Game::advance`] takes
//! a wall-clock `dt` and turns it into zero or more fixed [`cubara_sim::TICK_DT`]
//! steps, but never calls `Instant::now()` itself -- that stays in `main.rs`, per
//! `docs/PHASE1_ARCHITECTURE.md` §9, so this is testable with arbitrary, scripted
//! frame times instead of real wall-clock timing.

use std::sync::Arc;

use cubara_render::CameraPose;
use cubara_render::{
    swatch_color, FloorItem, FloorLook, FloorLooks, HotbarSlot, InventoryPanel, PanelSlotKind,
};
use cubara_sim::{
    fly_speed, InputFrame, Player, PlayerId, MAX_FLY_NOTCH, SENSITIVITY_PER_PIXEL, TICK_DT,
};
use cubara_sim::{SlotRef, HOTBAR_WIDTH};
use cubara_voxel::{Angle, BlockRegistry, ChunkCoord, FixedVec3, ItemRegistry, RecipeBook};
use cubara_world::{light, Furnace, TerrainBlocks, World};

use cubara_server::headless::{Config, Session};
use cubara_server::net::Link;
use cubara_server::others::OtherPlayers;
use cubara_server::predict::Prediction;
use cubara_server::wire::{ClientMessage, ServerMessage};
use cubara_server::{Action, Effect, FurnaceSlot, Screen, Server};

use winit::keyboard::KeyCode;

/// Caps how many fixed steps a single [`Game::advance`] call runs -- a stalled or
/// backgrounded window can hand back a huge `dt` (seconds, not milliseconds), and
/// without a cap the sim would try to fully "catch up" by ticking hundreds of times
/// in one frame, which take longer than real time to run, which produces a bigger
/// backlog next frame: a spiral of death. Past the cap the leftover backlog is
/// dropped, not accumulated -- the sim falls behind wall-clock time rather than
/// locking up trying to chase it.
pub(crate) const MAX_TICKS_PER_FRAME: u32 = 5;

/// Further than this in one tick, in blocks, nobody walks or falls: the eye
/// is put there, not glided there. Chosen, not derived.
const GLIDE_LIMIT: f64 = 8.0;

/// How long it says that an old world was kept aside: half a minute.
const KEPT_TICKS: u32 = (30.0 / TICK_DT) as u32;

/// How long a command's answer stays on screen: five seconds of ticks.
const REPLY_TICKS: u32 = (5.0 / TICK_DT) as u32;

/// Everything the player *is* and *does*: the world they're in and the simulation
/// running against it.
/// The asset loaders and the world directory, re-exported from the crate that
/// now owns them.
///
/// They moved to `cubara-server` because the *server* decides what a block
/// means (`RESEARCH_MULTIPLAYER.md` §3.4) and because a dedicated server has to
/// be able to load them with no window. The client still needs the names — it
/// draws items and builds the same registries — so it says where they went
/// rather than keeping a second copy.
pub use cubara_server::assets::{
    load_item_registry, load_ore_registry, load_recipe_book, load_structure_registry,
};

pub struct Game {
    /// Where [`Game::save`] and [`Game::load`] keep the world: `--world`, or
    /// the player's own `saves/world` (`paths.rs`) -- and under `cargo test` a
    /// directory of its own, so no test can reach the owner's save.
    paths: crate::paths::SavePaths,
    /// The authoritative half (`docs/RESEARCH_MULTIPLAYER.md` §8): the world,
    /// the simulation and the registries.
    ///
    /// `Game` is now the **client**, plus the wiring that runs a server
    /// in-process for singleplayer (§3.3). Everything left on `Game` itself is
    /// input, screen state or presentation — the §8.1 table is the sorting.
    ///
    /// **`None` when connected to somebody else's world**, which is the point of
    /// the `Option`: a client that can only exist next to a server is a client
    /// that cannot connect to one. Singleplayer is not a special case here — it
    /// is a client that happens to run the server in its own process, reached
    /// over the same [`Link`] a socket carries (design §5.1).
    ///
    /// A `Session` rather than a bare `Server` because hosting is more than
    /// ticking: accepting clients, collecting their input, flushing what they
    /// are owed, autosaving. All of that exists there already, and a second copy
    /// inside `Game` is how the two would drift apart.
    host: Option<Session>,
    /// How this client talks to whichever server it is on.
    ///
    /// `None` before there is one: `Game::new()` runs before a window exists and
    /// a world cannot open until assets are loaded, so there is a moment where a
    /// client has no server at all.
    link: Option<Link<ClientMessage, ServerMessage>>,
    /// What a host needs to run a world. Meaningless when connected to a remote
    /// one, because then there is no world here to run.
    cfg: Config,
    /// Which player this client drives, **as the server named it** in `Welcome`.
    ///
    /// Not assumed to be `PlayerId::LOCAL`: over a socket the id depends on who
    /// joined first, and a client that guessed would be a client acting as
    /// somebody else.
    me_id: PlayerId,
    /// **The client's own definitions** (block 2.12b).
    ///
    /// What a block drops, what an item stacks to, what a recipe makes. The
    /// client needs all of it to draw a hotbar and preview a craft, and it used
    /// to read every one out of `self.server` — another field access standing in
    /// for something a connected client has no way to reach.
    ///
    /// Loaded from `assets/` on this machine rather than sent over the wire.
    /// That is the same decision terrain rests on: definitions are data both
    /// sides already have, and shipping them would be shipping a copy of the
    /// game. What crosses the wire instead is a *fingerprint* of them, and
    /// `join::accept` refuses a server whose registries are not ours — so
    /// "both sides already have it" is checked rather than hoped for.
    assets: Option<ClientAssets>,
    /// **The client's own player** (block 2.12b part B).
    ///
    /// Everything this client believes about itself: its pose, predicted with
    /// block 2.13's machinery, and its inventory and crafting grid, replicated
    /// through `Effect::SelfItems`. Nothing here is authority — it is corrected
    /// by `Effect::SelfState` every tick.
    ///
    /// It exists because `Game` used to read `server.sim.player(server.local)`,
    /// which is a field access standing in for a round trip. Over a socket there
    /// is no such field: a connected client has no `Server` at all, and this is
    /// what it draws itself from instead.
    me: Prediction,
    /// Everyone else this client can see (block 2.12b).
    ///
    /// Fed by `Effect::PlayerMoved` and `PlayerGone`, which were no-ops here
    /// until there was something to draw. The *local* player is never in it:
    /// you are the camera.
    others: OtherPlayers,
    /// What lies on the floor in sight, by entity key, as the server told it.
    floor: std::collections::BTreeMap<u64, FloorItem>,
    /// The light of each chunk a thing on the floor lies in
    /// ([`Game::light_on_the_floor`]): solved once for all that lie there, and again
    /// when an edit's light reaches the chunk.
    floor_light: std::collections::BTreeMap<ChunkCoord, cubara_voxel::ChunkLight>,
    /// The client's own world (`RESEARCH_MULTIPLAYER.md` §8.2).
    ///
    /// **A replica, not a cache, and not the server's.** The instinct is to
    /// share one `World` in singleplayer; that defeats the exercise, because the
    /// seam only tells you something if the client cannot reach into the
    /// server's state, and an in-process shortcut is exactly what will not exist
    /// over a socket.
    ///
    /// Affordable only because terrain is a pure function of the seed (§3.4), so
    /// this copy is **generated, never received**. What crosses is the edit
    /// overlay and the block entities, which is already how a `World` is built
    /// and already what the save format persists.
    ///
    /// It may be wrong, briefly, and nothing may treat it as authority.
    world: Arc<World>,
    /// What the land is to light, the meshing's own ([`Game::light_by`]): an
    /// edit asks it which chunks its light reaches. `None` where nothing is
    /// drawn in the light of the world -- a headless game, `--light off` --
    /// and an edit then names the chunks whose blocks it touches, as before.
    light: Option<Arc<light::FactsCache>>,
    /// The player's pose as of the *previous* completed tick -- together with
    /// `sim.player` (the current tick), what [`Game::camera_pose`] interpolates
    /// between for smooth rendering of a 60 Hz sim at any frame rate (§9).
    prev_player: Player,
    /// The block registry, shared with `NodeStreaming` rather than loaded
    /// twice -- ids are per-registry (`PHASE2_ARCHITECTURE.md` §1.2), so two
    /// loads would be two id spaces and the same number would mean different
    /// materials on each side. `None` until `resumed` builds it.
    /// Which ids the terrain's grass/soil/stone are, in that registry.
    /// What items exist. Loaded by the app, not by `cubara-render`: items are
    /// not a render concern (Rule 3).
    /// Every recipe, loaded alongside the items they name.
    /// Whether the inventory screen is open. Screen state, not world state --
    /// what the *grid* holds is world state and lives on the player.
    inventory_open: bool,
    /// The chunk the simulation radius was last updated around. `None` until
    /// the first tick, so it always runs once.
    /// The furnace whose screen is open, by world position. `None` when the
    /// open screen is the plain inventory or a bench.
    open_furnace: Option<[i32; 3]>,
    /// The chest whose screen is open, if one is: the same shape as
    /// `open_furnace`, and never both.
    open_chest: Option<[i32; 3]>,
    /// The pause menu (owner's call, 2026-09-18 -- `ROADMAP.md`'s phase 3
    /// note), open on `Escape` when nothing else is. Screen state, same as
    /// [`Self::inventory_open`] -- what it switches (play mode) lives on the
    /// player and reaches the server as an [`Action`].
    pause_open: bool,
    /// The command console's typed text, `Some` while it's open. Starts at
    /// `"/"` the moment it opens (`/`'s own keypress isn't consumed as text,
    /// it's the open trigger), so what's on screen always matches what
    /// `console_submit` will strip and send.
    console: Option<String>,
    /// The last command's answer ([`Effect::CommandReply`]), and how many
    /// more ticks it stays on screen.
    console_reply: Option<(String, u32)>,
    /// The pause menu's New World was pressed once and is waiting for the
    /// second press that confirms it. Cleared by anything else the menu does,
    /// and by the menu closing.
    new_world_armed: bool,
    /// Every smelting recipe, loaded alongside the items they name.
    /// Whether the break button is currently held. Read once per `advance`
    /// into [`InputFrame::breaking`].
    breaking: bool,
    /// Whether a screen was open at the last `advance`: the edge on which held
    /// input is let go of (`release_held_input`).
    screen_was_open: bool,
    /// Wall-clock seconds not yet consumed by a fixed tick. `f64`, not `f32`
    /// like everything else here -- this is the one value that keeps being
    /// added to across a whole play session (thousands of frames), and
    /// `f32`'s ~7 significant digits let rounding error accumulate enough to
    /// tip a close call across a tick boundary a step early or late (this
    /// is exactly what `frame_rate_independent_movement_reaches_the_same_state`
    /// caught: two runs summing to the same total elapsed time, chopped into
    /// frames differently, landed one tick apart with an `f32` accumulator).
    accumulator: f64,
    /// Chunks heard of between two frames, at a click: still to be drawn again.
    stale: Vec<ChunkCoord>,
    /// The server's last [`ServerMessage::Tick`], and the frame time since
    /// it arrived, in seconds: [`clock_ticks`](Self::clock_ticks).
    server_tick: u64,
    since_tick: f64,
    // Held movement keys, translated into `InputFrame::move_axes` once per
    // `advance` call.
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    /// Whether the Spectator toggle key (F4) is currently held -- tracked so
    /// `key_input` can tell a fresh press from OS key-repeat and only raise
    /// `spectate_toggle_pending` on the rising edge.
    spectate_toggle_held: bool,
    /// Jump / fly-toggle: `true` from the tick they were pressed until the
    /// next `advance` call hands them to `Sim::tick` as an `InputFrame`
    /// button edge, then cleared -- see `advance`'s doc comment for why
    /// they're consumed by only the first tick of a catch-up burst.
    jump_pending: bool,
    spectate_toggle_pending: bool,
    /// Mouse motion (pixels) accumulated since the last `advance` call.
    /// Mouse motion accumulated since the last tick, already converted to
    /// [`Angle`]s.
    ///
    /// **Converted here, not in the simulation.** `InputFrame::look_delta` is
    /// what will cross a socket, and §3.5 requires that nothing crossing the
    /// wire is a float. Sensitivity is a setting on the machine holding the
    /// mouse, so this is also where it belongs.
    look_delta: (Angle, Angle),
    /// Wheel notches not yet turned into a step (see `scroll`).
    scroll_pending: f32,
    /// How many notches faster than its slowest the Spectator camera flies. Kept
    /// when F4 is pressed again, for as long as the game is open.
    fly_notch: u8,
}

/// The definitions a client needs, held by the client.
///
/// Bundled rather than four fields on `Game` because they arrive together, are
/// replaced together, and are meaningless apart: `terrain` is derived from
/// `blocks`, and a recipe book resolved against one item registry cannot be read
/// against another.
pub struct ClientAssets {
    /// Kept for the join handshake: `join::accept` fingerprints it against the
    /// server's. It was left out when this struct was written, correctly --
    /// nothing read it then, and a field held "for later" is dead code with a
    /// promise attached. `connect` is the reader that earns it.
    pub blocks: Arc<BlockRegistry>,
    pub items: ItemRegistry,
    pub recipes: RecipeBook,
    /// Smelting recipes -- read for how long the item in a furnace takes, so
    /// the screen can show how far along it is.
    pub smelting: cubara_voxel::SmeltBook,
    /// Each item's icon tile, indexed by `ItemId`, `None` where there is no
    /// art -- see [`item_icon`]. Handed to the renderer once, and read to
    /// decide whether a slot shows an icon or its swatch.
    pub icons: Vec<Option<Vec<u8>>>,
    /// Which ids the terrain is made of. Derived from `blocks` once, here,
    /// rather than recomputed at each of the places that raycast.
    pub terrain: TerrainBlocks,
}

/// **The colour this build wears**, chosen by which machine it was built for.
///
/// The owner's arrangement for three machines in one world: Linux red, Windows
/// yellow, macOS green. Hard-coded per client, which is the whole design —
/// a client announces its own colour when it joins and the server relays it
/// without ever interpreting it. A server that mapped platforms to colours
/// would be a server that knew what an operating system is, which is not its
/// business (Rule 3, in the direction nobody usually checks).
///
/// Anything else is grey, and deliberately drab: an unnamed platform should
/// look unnamed rather than quietly borrow one of the three.
pub const MY_SHIRT: cubara_server::wire::Shirt = if cfg!(target_os = "linux") {
    [204, 41, 41]
} else if cfg!(target_os = "windows") {
    [235, 209, 41]
} else if cfg!(target_os = "macos") {
    [51, 179, 61]
} else {
    [140, 140, 140]
};

/// What somebody is drawn in before they have said what they wear.
///
/// Only ever seen for the tick or two between a pose arriving and the colour
/// that goes with it -- normally they are in the same batch. Grey rather than a
/// guess: briefly drab is better than briefly wrong, because wrong is
/// indistinguishable from somebody else.
const UNKNOWN_SHIRT: [f32; 3] = [0.55, 0.55, 0.55];

/// Every item's icon, indexed by `ItemId` (so index 0, "no item", is `None`).
fn item_icons(items: &ItemRegistry, blocks: &BlockRegistry) -> Vec<Option<Vec<u8>>> {
    let len = items.ids().map(|id| id.0 as usize + 1).max().unwrap_or(0);
    let mut icons = vec![None; len];
    for id in items.ids() {
        if let Some(name) = items.name_of(id) {
            icons[id.0 as usize] = item_icon(name, blocks);
        }
    }
    icons
}

/// The art for the item called `name`.
///
/// **Its own drawing first** -- `item_<name>`, for things that are not blocks,
/// like a pick. **Then the block it places**, by its side face: grass shows its
/// grassy edge, a log its bark. `None` if neither exists,
/// and the slot keeps its colour swatch.
///
/// Decided by name here rather than declared per item, because the rule is the
/// same for every item and a field repeating it in sixteen files is sixteen
/// chances to get it wrong.
fn item_icon(name: &str, blocks: &BlockRegistry) -> Option<Vec<u8>> {
    let bare = name.rsplit(':').next().unwrap_or(name);
    cubara_render::load_icon(&format!("item_{bare}")).or_else(|| {
        let block = blocks.id_of(name)?;
        let face = blocks.texture_for_face(block, cubara_voxel::Face::PosZ)?;
        cubara_render::load_icon(face)
    })
}

/// How every item looks lying on the floor, indexed by `ItemId`.
///
/// **A solid block is a small cube** with its own six faces. **Everything else
/// is its picture**, flat: what has an `item_<name>` drawing, and a plant, by
/// its block's tile -- but for a torch, which is the model that stands in the
/// land. An item with no art at all is a cube of its swatch colour, so nothing
/// that lies there is invisible.
pub fn floor_looks(items: &ItemRegistry, blocks: &BlockRegistry) -> FloorLooks {
    use cubara_voxel::Face;
    let mut out = FloorLooks::default();
    let mut names: Vec<String> = Vec::new();
    let mut ids: Vec<_> = items.ids().collect();
    ids.sort();
    for id in ids {
        let Some(name) = items.name_of(id) else {
            continue;
        };
        let bare = name.rsplit(':').next().unwrap_or(name);
        let at = id.0 as usize;
        if out.looks.len() <= at {
            out.looks.resize(at + 1, None);
        }
        // Each picture is one layer, however many items or faces wear it.
        let mut layer = |picture: &str, fallback: [f32; 3]| -> u16 {
            if let Some(i) = names.iter().position(|n| n == picture) {
                return i as u16;
            }
            names.push(picture.to_string());
            out.tiles.push(
                cubara_render::load_icon(picture)
                    .unwrap_or_else(|| cubara_render::materials::swatch_tile(fallback)),
            );
            (names.len() - 1) as u16
        };
        let block = blocks.id_of(name);
        let solid = block.filter(|&b| blocks.is_solid(b));
        let torch = block.filter(|&b| blocks.torch_face(b).is_some());
        let drawing = format!("item_{bare}");
        let look = if let Some(b) = torch {
            // Its flame, its stick and the cloth between them (`torch.ron`).
            FloorLook::Torch([Face::PosY, Face::PosZ, Face::NegY].map(|face| {
                let tile = blocks.texture_for_face(b, face).unwrap_or(bare);
                layer(tile, swatch_color(name))
            }))
        } else if let Some(b) = solid {
            // The renderer's order of faces.
            FloorLook::Cube(
                [
                    Face::PosX,
                    Face::NegX,
                    Face::PosY,
                    Face::NegY,
                    Face::PosZ,
                    Face::NegZ,
                ]
                .map(|face| {
                    let tile = blocks.texture_for_face(b, face).unwrap_or(bare);
                    layer(tile, swatch_color(name))
                }),
            )
        } else if cubara_render::load_icon(&drawing).is_some() {
            FloorLook::Flat(layer(&drawing, swatch_color(name)))
        } else if let Some(tile) = block.and_then(|b| blocks.texture_for_face(b, Face::PosZ)) {
            FloorLook::Flat(layer(tile, swatch_color(name)))
        } else {
            FloorLook::Cube([layer(bare, swatch_color(name)); 6])
        };
        out.looks[at] = Some(look);
    }
    out
}

/// What one slot of an open screen holds: an item and how many, or nothing.
type SlotStack = Option<(cubara_voxel::ItemId, u8)>;

/// What fire makes of `id` and where, for the line under its name in the bag
/// (`ORES_AND_TOOLS.md` §6): *furnace: Iron Ingot*, *blast furnace: Steel Ingot*.
/// Read from the same smelting files the furnaces run on, so it cannot disagree
/// with them. The plain furnace first; one line, no list to learn.
fn what_fire_makes(assets: &ClientAssets, id: cubara_voxel::ItemId) -> Option<String> {
    use cubara_voxel::Station;
    [
        (Station::Furnace, "furnace"),
        (Station::BlastFurnace, "blast furnace"),
    ]
    .into_iter()
    .find_map(|(at, place)| {
        let r = assets.smelting.for_input(at, id)?;
        Some(format!(
            "{place}: {}",
            display_name(assets.items.name_of(r.output)?)
        ))
    })
}

/// What a player reads for an item id: `cubara:wooden_pick` is "Wooden Pick".
///
/// Derived rather than declared, because no item file carries a display name
/// and inventing one per item would be content nobody asked for. The namespace
/// is dropped, underscores become spaces, and each word is capitalised.
pub fn display_name(id: &str) -> String {
    let bare = id.rsplit(':').next().unwrap_or(id);
    bare.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The most the console holds, bytes: a clipboard may hold a book.
const MAX_CONSOLE: usize = 256;

/// The hotbar slot `steps` to the right of `current` (negative is left),
/// wrapping around the ends.
fn scrolled_slot(current: u8, steps: i32) -> u8 {
    (current as i32 + steps).rem_euclid(HOTBAR_WIDTH as i32) as u8
}

impl Game {
    /// Start above the terrain near the origin, looking out over it and slightly
    /// down (yaw ~35°, gentle downward pitch). Walking mode by default (not
    /// free-fly, per issue #53's Context: the point of this block is a world
    /// you land in and walk, not one you start already flying over) -- gravity
    /// carries the player down onto the terrain below.
    pub fn new() -> Self {
        Self::with_paths(crate::paths::SavePaths::default())
    }

    /// A game that saves to, and loads from, `paths`.
    pub fn with_paths(paths: crate::paths::SavePaths) -> Self {
        Self::over(paths, Server::new())
    }

    /// [`with_paths`](Self::with_paths), around a server made elsewhere.
    pub fn over(paths: crate::paths::SavePaths, server: Server) -> Self {
        // **No server yet, and no world.** A client is constructed before the
        // window exists, and a world cannot open until assets are loaded --
        // which happens once the renderer has validated its textures. Until
        // then this is a client with nothing to look at, which is exactly what
        // a client waiting to connect also is.
        //
        // The placeholder seed and player are replaced the moment a server is
        // joined, by `Welcome` and the first `SelfState`. In-process that is
        // milliseconds later, in `set_assets`.
        let player = Player::new(
            FixedVec3::from_blocks(0, 48, 0),
            Angle::from_radians(0.6),
            Angle::from_radians(-0.3),
        );
        // Hosting from the first tick, over a link, exactly as a connected
        // client would be. The world it hosts is empty until `set_assets`, which
        // is the same moment the old code stood the player on the ground.
        let cfg = Config {
            world: paths.world.clone(),
            ..Config::default()
        };
        // **Hosted, but not yet joined.** A server with no assets has no
        // spawn point -- "which block is solid" is a question about ids, and
        // there are none until `set_assets`. So the world exists and this
        // client is not in it yet, which is exactly the state a client waiting
        // to connect is in.
        let mut host = Session::around(server, &cfg);
        // Joined immediately, over a link, exactly as a connected client is.
        // A world with no assets still has somewhere to stand, so there is no
        // reason to make this client wait for the renderer.
        let mut link = host.attach();
        let me_id = welcome_id(&mut link).unwrap_or(PlayerId::LOCAL);

        // One set of maps for the world: the client's replica reads the
        // server's, it does not make its own.
        let world = Arc::new(host.server.world.untouched());
        Self {
            paths,
            world,
            light: None,
            me: Prediction::new(World::new().seed(), player),
            others: OtherPlayers::new(),
            floor: Default::default(),
            floor_light: Default::default(),
            host: Some(host),
            link: Some(link),
            cfg,
            me_id,
            prev_player: player,
            assets: None,
            inventory_open: false,
            open_furnace: None,
            open_chest: None,
            pause_open: false,
            console: None,
            console_reply: None,
            new_world_armed: false,
            breaking: false,
            screen_was_open: false,
            accumulator: 0.0,
            stale: Vec::new(),
            server_tick: 0,
            since_tick: 0.0,
            forward: false,
            back: false,
            left: false,
            right: false,
            up: false,
            down: false,
            spectate_toggle_held: false,
            jump_pending: false,
            spectate_toggle_pending: false,
            look_delta: (Angle::ZERO, Angle::ZERO),
            scroll_pending: 0.0,
            fly_notch: 0,
        }
    }

    /// Draw the world in the light `land` knows (`NodeStreaming::land`), or in
    /// none: from here on an edit names every chunk its light reaches as well
    /// as those whose blocks it touches, so that each is meshed again.
    pub fn light_by(&mut self, land: Option<Arc<light::FactsCache>>) {
        self.light = land;
        // What lies on the floor already was lit by the light there was.
        self.relight_floor(|_| true);
    }

    /// The daylight in the block `pos` lies in and the light of lamps there, for
    /// a thing on the floor (`docs/LIGHT.md` §9.5): the light its chunk's faces
    /// are meshed in, so a thing is as dark as the ground under it, and as warm
    /// by a torch. Full daylight where nothing is drawn in the light of the
    /// world.
    ///
    /// One solve for a chunk, kept for everything that lies in it: a thing
    /// that falls or is pulled along asks every tick, and most ticks it has
    /// only moved inside its chunk.
    fn light_on_the_floor(&mut self, pos: [f64; 3]) -> (u8, u8) {
        let Some(land) = self.light.as_deref() else {
            return (cubara_voxel::MAX_LIGHT, 0);
        };
        let cell = pos.map(|c| c.floor() as i32);
        let coord = ChunkCoord::from_block(cell[0], cell[1], cell[2]);
        let world = &self.world;
        let light = self.floor_light.entry(coord).or_insert_with(|| {
            light::drawn_light(world, land, coord, &mut light::LightRoom::default())
        });
        let cell = cell.map(|c| c.rem_euclid(cubara_voxel::Chunk::SIZE as i32));
        (light.sky.at(cell), light.block.at(cell))
    }

    /// Light the things on the floor anew that lie in a chunk `changed` says
    /// yes to, and forget the light of every chunk that holds none.
    fn relight_floor(&mut self, changed: impl Fn(ChunkCoord) -> bool) {
        let chunk_of = |pos: [f64; 3]| {
            let [x, y, z] = pos.map(|c| c.floor() as i32);
            ChunkCoord::from_block(x, y, z)
        };
        self.floor_light.retain(|coord, _| !changed(*coord));
        let lying: Vec<(u64, [f64; 3])> = self.floor.values().map(|i| (i.key, i.pos)).collect();
        for &(key, pos) in &lying {
            if changed(chunk_of(pos)) {
                let light = self.light_on_the_floor(pos);
                if let Some(item) = self.floor.get_mut(&key) {
                    (item.sky, item.lamp) = light;
                }
            }
        }
        self.floor_light
            .retain(|coord, _| lying.iter().any(|&(_, pos)| chunk_of(pos) == *coord));
    }

    /// Which ids the terrain is made of, from the client's own definitions.
    ///
    /// A treeless default before assets are set, matching `Server::terrain` --
    /// `Game::new()` runs before a window exists, and a headless test that never
    /// loads anything should still be able to walk around.
    pub fn terrain(&self) -> TerrainBlocks {
        self.assets
            .as_ref()
            .map(|a| a.terrain)
            .unwrap_or(TerrainBlocks {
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

    /// This client's player *as the host has it*, for tests that need to look
    /// past the client's own copy at what the world actually says.
    #[cfg(test)]
    fn host_player(&self) -> &Player {
        let who = self.me_id;
        self.server().sim.player(who)
    }

    #[cfg(test)]
    fn host_player_mut(&mut self) -> &mut Player {
        let who = self.me_id;
        self.server_mut().sim.player_mut(who)
    }

    /// Run the host one tick and take in what it produced, without advancing
    /// the client's own clock.
    ///
    /// What a test needs after reaching past the client to set something up on
    /// the host: the client learns about the world through messages now, so
    /// state poked directly into the server has not reached it yet. Naming the
    /// step is better than hiding it — the delay is real, and over a socket it
    /// is longer.
    /// [`settle`](Self::settle), returning which chunks it made stale.
    #[cfg(test)]
    fn settle_dirty(&mut self) -> Vec<ChunkCoord> {
        if let Some(host) = self.host.as_mut() {
            host.advance(1, &self.cfg);
        }
        self.sync()
    }

    #[cfg(test)]
    fn settle(&mut self) {
        let _ = self.settle_dirty();
    }

    /// Leave this client's own world and join somebody else's.
    ///
    /// The host is dropped, which stops the world it was running: a machine that
    /// has connected somewhere is not also simulating a world nobody is in.
    /// After this every field that answers a question about the world answers it
    /// from messages, because there is nothing else left to ask.
    ///
    /// The registries stay: they were loaded from `assets/` on this machine and
    /// the handshake has just proved they match the server's. That check is the
    /// reason this can refuse rather than desynchronise -- ids cross the wire
    /// raw, and two machines whose assets differ disagree about every id from
    /// the first differing name onward.
    pub fn connect(&mut self, addr: &str) -> Result<(), String> {
        // The assets check lives in `join_over`, which is where the handshake
        // needs them -- opening a socket first and failing after would leave a
        // connection nobody closes.
        if self.assets.is_none() {
            return Err("connect before assets are loaded".to_string());
        }
        let link = cubara_server::net::connect(addr)
            .map_err(|e| format!("could not reach {addr}: {e}"))?;
        self.join_over(link)
            .map_err(|e| format!("could not join {addr}: {e}"))
    }

    /// The join itself, over a link that is already open.
    ///
    /// Split from [`connect`](Self::connect) because nothing about a handshake
    /// is a property of a socket: the same exchange happens over a channel, and
    /// a test that had to open a port to check it would be testing the operating
    /// system. `crates/server/tests/two_processes.rs` covers the socket.
    fn join_over(&mut self, mut link: Link<ClientMessage, ServerMessage>) -> Result<(), String> {
        let Some(assets) = self.assets.as_ref() else {
            return Err("joined before assets are loaded".to_string());
        };
        link.send(ClientMessage::Hello(MY_SHIRT));

        // Wait for the welcome, and only for that. A client that blocked on the
        // whole handshake would freeze its window on a slow connection; a client
        // that did not block at all would not know its own id, and every action
        // it sent before the answer arrived would be sent as nobody.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let (welcome, with_it) = loop {
            let mut got = link.poll().into_iter();
            if let Some(m) = got.find(|m| matches!(m, ServerMessage::Welcome { .. })) {
                // The server sends what has changed in the world right behind
                // the welcome, and does not send it twice.
                break (m, got.collect());
            }
            if link.is_closed() {
                return Err("the server closed the connection".to_string());
            }
            if std::time::Instant::now() > deadline {
                return Err("the server did not answer".to_string());
            }
            // Deliberately untested, and said rather than left ambiguous: a
            // test would need a socket that accepts and then stays silent for
            // the whole ten seconds, on every run on three platforms. The
            // failure this guards against is also the loudest kind -- a broken
            // deadline makes *every* join fail instantly with "the server did
            // not answer", which the first person to try `--connect` sees. The
            // opposite direction, that a prompt server is not timed out, is
            // covered by `a_joined_client_drives_the_player_the_server_named`.
            std::thread::sleep(std::time::Duration::from_millis(20));
        };

        let rules = cubara_server::join::rules_fingerprint(&assets.recipes, &assets.smelting);
        let joined = cubara_server::join::accept(&welcome, &assets.blocks, &assets.items, rules)
            .map_err(|e| e.to_string())?;

        // Terrain is generated here from the seed, never received (§3). Nothing
        // of the old world survives: a different seed is a different world.
        self.world = Arc::new(cubara_server::assets::world(joined.seed));
        self.me = Prediction::new(joined.seed, *self.me.player());
        self.others = OtherPlayers::new();
        self.me_id = joined.you;
        self.link = Some(link);
        self.host = None;
        self.hear_tick(joined.tick);
        self.receive(with_it);
        log::info!("joined as {:?} (seed {})", joined.you, joined.seed);
        Ok(())
    }

    /// Let the host run once so the client hears about the world it just got.
    ///
    /// Separate from the test-only `settle` because this one runs in the real
    /// app: `set_assets` moves the player onto ground the client has never been
    /// told about, and without a tick the first frame would render them at
    /// y = 48 and then snap.
    fn settle_after_assets(&mut self) {
        if let Some(host) = self.host.as_mut() {
            host.advance(1, &self.cfg);
        }
        // Nothing is drawn yet that could be out of date.
        let _ = self.sync();
        self.prev_player = *self.me.player();
    }

    /// Ask the server to do something.
    ///
    /// The one place an action leaves this client. In-process it is a channel
    /// push the host picks up on its next tick; over a socket it is a packet.
    /// Neither the caller nor this method can tell which, which is the point of
    /// there being one type of link (design §5.1).
    fn act(&mut self, action: Action) {
        if let Some(link) = self.link.as_mut() {
            link.send(ClientMessage::Act(action));
        }
    }

    /// The server this client is hosting.
    ///
    /// Panics when there is none, deliberately: everything that reaches for it
    /// is host-only work — saving, loading, standing a player on the ground —
    /// and a connected client asking to save somebody else's world is a bug in
    /// the caller rather than a condition to handle.
    fn server(&self) -> &Server {
        &self
            .host
            .as_ref()
            .expect("this client is not hosting a world")
            .server
    }

    fn server_mut(&mut self) -> &mut Server {
        &mut self
            .host
            .as_mut()
            .expect("this client is not hosting a world")
            .server
    }

    /// The client's replica (§8.2) -- what the renderer meshes and what the
    /// crosshair raycasts against. Never the server's world.
    pub fn world(&self) -> &Arc<World> {
        &self.world
    }

    /// The camera pose to render from: the sim's player pose -- the Spectator
    /// camera's while spectating (#305) -- interpolated
    /// between its previous and current tick by the accumulator's leftover
    /// fraction. Render-side only (§9) -- never read back into the sim.
    pub fn camera_pose(&self) -> CameraPose {
        let alpha = (self.accumulator / TICK_DT as f64).clamp(0.0, 1.0) as f32;
        // A death or `/tp` is a jump: gliding there would draw from inside the
        // ground on the way.
        let (from, to) = (self.prev_player, self.me.player());
        let [a, b] = [from, *to].map(|p| p.view_pos().to_f64());
        let jumped = (0..3).any(|i| (a[i] - b[i]).abs() > GLIDE_LIMIT);
        let player = if jumped { *to } else { from.lerp(to, alpha) };
        CameraPose {
            // The renderer works in floats, and that is the correct side of the
            // seam for it: a wrong last bit in a camera matrix is a sub-pixel
            // difference (§3.5, presentation may be float). `f64`, exact from
            // the fixed-point position (issue #379 decision 3): the renderer
            // subtracts its anchor before anything becomes `f32`.
            eye: glam::DVec3::from_array(player.view_pos().to_f64()),
            look_dir: player.view_dir_f32(),
        }
    }

    /// The saplings within 48 blocks of the eye, for the props pass
    /// (`docs/SEASONS.md` §8.2). Read off the replica's edits: the land makes no
    /// plants, only a player (or a fall of leaves) does.
    pub fn plants_in_sight(&self) -> Vec<([i32; 3], &'static str)> {
        let eye = self.me.player().view_pos().to_f64();
        let centre = [
            eye[0].floor() as i32,
            eye[1].floor() as i32,
            eye[2].floor() as i32,
        ];
        self.world.plants_near(centre, 48, self.terrain())
    }

    /// What lies on the floor, as last heard from the server, in the order of
    /// the entity keys.
    pub fn things_on_the_floor(&self) -> Vec<FloorItem> {
        self.floor.values().copied().collect()
    }

    /// The time of the frame in seconds, for what turns and bobs: the server's
    /// ticks and the part of one since the last.
    pub fn floor_time(&self) -> f64 {
        self.server_tick as f64 * TICK_DT as f64 + self.since_tick
    }

    /// What the player holds, as a kind of [`Game::floor_looks`], for the hand:
    /// nothing in an empty one, nor in that of a spectator, who has none.
    pub fn held(&self) -> Option<u16> {
        if self.is_spectating() {
            return None;
        }
        let stack = self.me.player().inventory.selected_stack()?;
        Some(stack.item().0)
    }

    /// How every item looks on the floor, for the renderer.
    pub fn floor_looks(&self) -> FloorLooks {
        match self.assets.as_ref() {
            Some(a) => floor_looks(&a.items, &a.blocks),
            None => FloorLooks::default(),
        }
    }

    /// The other players in sight, ready to draw (block 2.12b).
    ///
    /// Interpolated at the same `alpha` the camera uses, so everyone on screen
    /// is showing the same instant.
    ///
    /// **Shirt colours.** The owner asked for a red and a green shirt, and the
    /// two are handed out by `PlayerId` order — lowest is red, next is green.
    /// By id rather than by "whoever I am not", because the id comes from the
    /// server: both machines then agree about who is red, and two people
    /// describing what they see to each other are describing the same thing.
    /// If they were assigned per-screen, you would each be red on your own.
    ///
    /// A third player onwards gets a colour hashed from their id through
    /// `swatch_color`, the same function that colours a block with no texture.
    /// Two shirts were what was asked for; running out of them silently is not
    /// something to leave for a stranger to discover.
    pub fn other_players(&self) -> Vec<cubara_render::PlayerView> {
        let alpha = (self.accumulator / TICK_DT as f64).clamp(0.0, 1.0) as f32;
        self.others
            .drawn(alpha)
            .into_iter()
            .map(|(_, pose)| cubara_render::PlayerView {
                eye: pose.pos,
                yaw: pose.yaw,
                shirt: match pose.shirt {
                    Some([r, g, b]) => [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0],
                    None => UNKNOWN_SHIRT,
                },
            })
            .collect()
    }

    /// The block the player is currently looking at, within [`REACH`], for
    /// the renderer to outline -- computed by the sim's own raycast each
    /// tick (`cubara_sim::Sim::tick`), not here. The renderer draws it; it
    /// does not decide it (`ARCHITECTURE.md` Rule 3, issue #52).
    ///
    /// `None` while spectating: the sim clears a spectator's target, because a
    /// camera that takes no part in the world aims at nothing (#305).
    pub fn selected_block(&self) -> Option<[i32; 3]> {
        self.me.player().target
    }

    /// Record a movement key going down/up. Unmapped keys are ignored (returns
    /// whether the key was one the game cares about).
    ///
    /// Space and F4 double as both a *held* signal (Spectator's vertical axis,
    /// respectively nothing) and a *rising-edge* signal (jump; the Spectator
    /// toggle) -- `cubara-sim` decides which one applies, based on which mode
    /// the player is currently in, so this method just reports both truthfully
    /// rather than guessing the mode here (Rule 3: no gameplay decisions on
    /// this side of the seam beyond packaging raw input).
    pub fn key_input(&mut self, key: KeyCode, pressed: bool) -> bool {
        match key {
            KeyCode::KeyW | KeyCode::ArrowUp => self.forward = pressed,
            KeyCode::KeyS | KeyCode::ArrowDown => self.back = pressed,
            KeyCode::KeyA | KeyCode::ArrowLeft => self.left = pressed,
            KeyCode::KeyD | KeyCode::ArrowRight => self.right = pressed,
            KeyCode::Space => {
                if pressed && !self.up {
                    self.jump_pending = true;
                }
                self.up = pressed;
            }
            KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::ControlLeft => self.down = pressed,
            KeyCode::F4 => {
                if pressed && !self.spectate_toggle_held {
                    self.spectate_toggle_pending = true;
                }
                self.spectate_toggle_held = pressed;
            }
            // Hotbar selection. Applied on press only -- releasing a number
            // key must not reselect, and holding it must not repeat.
            KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5
            | KeyCode::Digit6
            | KeyCode::Digit7
            | KeyCode::Digit8
            | KeyCode::Digit9 => {
                if pressed {
                    let slot = match key {
                        KeyCode::Digit1 => 0,
                        KeyCode::Digit2 => 1,
                        KeyCode::Digit3 => 2,
                        KeyCode::Digit4 => 3,
                        KeyCode::Digit5 => 4,
                        KeyCode::Digit6 => 5,
                        KeyCode::Digit7 => 6,
                        KeyCode::Digit8 => 7,
                        _ => 8,
                    };
                    self.select_hotbar(slot);
                }
            }
            _ => return false,
        }
        true
    }

    /// Feed a raw mouse-motion delta (pixels) toward the next tick's look input.
    pub fn mouse_look(&mut self, dx: f32, dy: f32) {
        let scale = |px: f32| Angle::from_raw((px * SENSITIVITY_PER_PIXEL as f32) as i32);
        self.look_delta.0 = self.look_delta.0.wrapping_add(scale(dx));
        self.look_delta.1 = self.look_delta.1.wrapping_add(scale(dy));
    }

    /// Advance the simulation by `dt` wall-clock seconds: zero or more fixed
    /// [`TICK_DT`] steps, capped at [`MAX_TICKS_PER_FRAME`]. Input is sampled
    /// once (currently-held keys + mouse motion since the last call) and that
    /// same [`InputFrame`] drives every step this call runs -- ticks never read
    /// live input themselves, so a scripted/replayed input sequence (block 1.8)
    /// reproduces exactly.
    ///
    /// The one-shot accumulated inputs -- `look_delta` (however far the mouse
    /// moved since the last tick) and the `jump`/`toggle_spectate` key edges -- are
    /// held until a tick actually consumes them, and cleared after the *first*
    /// tick of any catch-up burst. Two failure modes both come from getting
    /// that wrong, and only `move_axes` (a genuinely *held* continuous state,
    /// correctly re-applied once per backlog tick) is exempt:
    ///
    /// - **Draining them on a sub-tick frame drops them.** The renderer runs
    ///   uncapped, so on a fast machine most frames are shorter than one 60 Hz
    ///   tick and run zero ticks. Sampling+clearing the accumulators every
    ///   frame (as this did) threw away ~59 of every 60 frames' mouse motion --
    ///   you could barely look around at high FPS. So: bail out before touching
    ///   them when there isn't a tick's worth of time yet.
    /// - **Re-applying them on every tick of a burst multiplies them.** A
    ///   frame-pacing hiccup forces 2+ ticks into one call; reusing the
    ///   unmodified total each time (correct for held `move_axes`) would turn
    ///   one frame's mouse motion, or one key press, into N. So: clear them
    ///   after the first tick.
    pub fn advance(&mut self, dt: f32) -> Vec<ChunkCoord> {
        // A screen has just opened: what was held stays held no longer.
        let open = self.screen_open();
        if open && !self.screen_was_open {
            self.release_held_input();
        }
        self.screen_was_open = open;

        self.accumulator += dt as f64;
        // The clock runs on by the frame's time until the server's next tick.
        self.since_tick += dt as f64;

        // Not a tick's worth of time yet: leave the accumulated one-shot inputs
        // alone so a later frame's tick can consume them, rather than sampling
        // and clearing them here where no tick would apply them. `move_axes` is
        // re-read from live held state on the frame that does tick, so nothing
        // is lost by returning early.
        if self.accumulator < TICK_DT as f64 {
            return Vec::new();
        }

        let mut input = InputFrame {
            move_axes: [
                (self.right as i32 - self.left as i32) as f32,
                (self.up as i32 - self.down as i32) as f32,
                (self.forward as i32 - self.back as i32) as f32,
            ],
            look_delta: [self.look_delta.0, self.look_delta.1],
            jump: self.jump_pending,
            toggle_spectate: self.spectate_toggle_pending,
            breaking: self.breaking,
            fly_notch: self.fly_notch,
        };
        // A tick below will consume these, so it's safe to clear them now.
        self.look_delta = (Angle::ZERO, Angle::ZERO);
        self.jump_pending = false;
        self.spectate_toggle_pending = false;

        let mut ticks = 0;
        while self.accumulator >= TICK_DT as f64 {
            self.prev_player = *self.me.player();

            // The client acts on its own input first, and is corrected below.
            // In-process the correction arrives on the same tick, so the
            // reconciliation is a no-op -- which is the point: singleplayer is
            // not a special case of multiplayer, it is multiplayer with a very
            // short wire (design §5.1).
            let blocks = self.terrain();
            let seq = self
                .me
                .predict(input, Arc::make_mut(&mut self.world), blocks);

            // **Sent, not called.** The input leaves this client the same way
            // it would over a socket; what happens next is the server's, and
            // in-process that server happens to be a field away.
            // Only when the prediction handed out a number. `None` means it
            // has stalled -- two seconds without an acknowledgement -- and its
            // contract is that there is then nothing to send, because sending
            // would lengthen a queue nobody is draining
            // (`crates/server/tests/prediction.rs` asserts exactly that).
            //
            // This used to fall back to a second counter on `Game`, which made
            // two numbers for one thing: the one the prediction reconciles
            // against, and one incremented every tick and read *only* when the
            // first said not to send. They agree until a stall and drift after
            // it, which is the worst possible moment for a sequence number to
            // become a guess.
            if let (Some(seq), Some(link)) = (seq, self.link.as_mut()) {
                link.send(ClientMessage::Input { seq, frame: input });
            }
            // The host runs one tick: accepting, collecting what clients sent,
            // simulating, flushing what they are owed. All of `Session::advance`
            // rather than a hand-rolled copy of it, so hosting here and hosting
            // headlessly cannot drift.
            if let Some(host) = self.host.as_mut() {
                host.advance(1, &self.cfg);
            }
            // Mining advances *per tick*, not per frame -- §4.3, and the same
            // reason the tick loop exists. A catch-up burst of N ticks is N
            // ticks of progress, which is correct: that time really did pass.
            //
            // Between the server's two halves, which is where it has always
            // run: moving it would reorder the tick, and tick order is Rule 1.
            //
            // On the **server** since block 2.14. It used to be counted here,
            // which meant the client decided when a block had been mined long
            // enough -- and a client that skipped the counting broke blocks
            // instantly. `InputFrame::breaking` already carries the only thing
            // a client can honestly know, which is that the button is down.

            // What the server thinks of this client, every tick: its pose, and
            // its items when they have changed. These are the only two ways the
            // client learns about itself now -- exactly the two a remote one
            // would have.

            input.jump = false;
            input.toggle_spectate = false;
            input.look_delta = [Angle::ZERO, Angle::ZERO];
            self.accumulator -= TICK_DT as f64;
            ticks += 1;
            if let Some((_, left)) = &mut self.console_reply {
                *left -= 1;
                if *left == 0 {
                    self.console_reply = None;
                }
            }
            if ticks >= MAX_TICKS_PER_FRAME {
                // Spiral-of-death guard: fall behind wall-clock time rather than
                // trying to fully catch up, which would only make the next
                // frame's backlog worse.
                self.accumulator = 0.0;
                break;
            }
        }
        // Once, after the whole burst: the replica catches up with everything
        // the server did, and reports what needs re-meshing. A catch-up of five
        // ticks that broke the same chunk five times is one re-mesh.
        let mut dirty = std::mem::take(&mut self.stale);
        dirty.extend(self.sync());
        dirty
    }

    /// Keep this game off the disk while it runs.
    pub fn no_autosave(&mut self) {
        self.cfg.autosave_ticks = 0;
    }

    /// Write the world to disk (#179). The server owns the world, so it owns
    /// the save; this is the client's shutdown reaching for it.
    ///
    /// A no-op when this client has joined somebody else's world: that world is
    /// the server's to save, and the window closing or F5 must not be able to
    /// panic through `server()`. Guarded here rather than at each call site so
    /// no future caller has to remember it.
    pub fn save(&mut self) {
        if !self.hosting() {
            log::info!("not saving: this client has joined somebody else's world");
            return;
        }
        let dir = self.paths.world.clone();
        self.server_mut().save_to(&dir);
    }

    /// Replace this game's world with the one on disk, if there is one (#179).
    pub fn load(&mut self) -> bool {
        let dir = self.paths.world.clone();
        self.load_from(&dir)
    }

    /// [`load`](Self::load) from a specific directory.
    pub fn load_from(&mut self, dir: &std::path::Path) -> bool {
        let loaded = self.server_mut().load_from(dir);
        if let Some(kept) = self.server_mut().set_aside.take() {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            let said =
                format!("Your old world does not open in this version. It is kept as {name}.");
            self.console_reply = Some((said, KEPT_TICKS));
        }
        if loaded {
            // A load replaces the server's world wholesale, so the replica is
            // rebuilt rather than patched: there is no edit stream that turns
            // one world into another. Over a socket this is a fresh join.
            self.world = Arc::new(self.server().world.untouched());
            self.resync();
            // A load replaces the player wholesale, so the previous pose the
            // client interpolates from is now a pose from a different world.
            // From the client's own copy, not the server's. A load replaces the
            // player wholesale, and the client learns about it the way a remote
            // one would: through `SelfState`, which the resync above delivered.
            self.prev_player = *self.me.player();
        }
        loaded
    }

    /// The player's health, reduced to what the renderer draws
    /// (`PHASE2_ARCHITECTURE.md` §13.1).
    ///
    /// Both numbers, so `cubara-render` never learns what full health is --
    /// it is told the points and the maximum and works out the hearts (Rule 3).
    pub fn health_view(&self) -> cubara_render::HealthView {
        cubara_render::HealthView {
            points: self.me.player().health,
            max_points: cubara_sim::MAX_HEALTH,
        }
    }

    /// The player's breath, reduced to what the renderer draws -- and `None`
    /// while it is full: the bubbles are on screen only while breath is below
    /// full (issue #343). `cubara_sim::Player::breath_shown` decides that;
    /// this only names the numbers for the renderer.
    pub fn breath_view(&self) -> Option<cubara_render::BreathView> {
        self.me
            .player()
            .breath_shown()
            .map(|(left, full)| cubara_render::BreathView { left, full })
    }

    /// Whether the break button is held. Held state rather than an edge, since
    /// mining advances for as long as it is down (§4.3).
    ///
    /// Releasing abandons any break in progress on the next tick -- that is
    /// [`tick_mining`](Self::tick_mining)'s doing, not this setter's, so the
    /// abandon rule lives in one place.
    pub fn set_breaking(&mut self, held: bool) {
        self.breaking = held;
    }

    /// Whether any screen -- inventory, pause menu or console -- is open. The
    /// one answer; the window's capture logic asks this too.
    pub fn screen_open(&self) -> bool {
        self.inventory_open || self.pause_open || self.console.is_some()
    }

    /// Let go of everything held: movement keys, the fly-toggle key and the
    /// break button. A screen swallows the key and button *releases* that
    /// follow, so whatever was held when it opened would otherwise stay held
    /// after it closed. Called when a screen opens (from `advance`, which sees
    /// every screen the same way) and when the window loses focus.
    pub fn release_held_input(&mut self) {
        self.forward = false;
        self.back = false;
        self.left = false;
        self.right = false;
        self.up = false;
        self.down = false;
        self.spectate_toggle_held = false;
        self.breaking = false;
    }

    /// Break (`place = false`) or place (`true`) the block the player is looking
    /// at, within [`REACH`]. Returns the [`ChunkCoord`] whose geometry is now
    /// stale so the caller can re-mesh it, or `None` if nothing was in reach.
    ///
    /// Placing puts the block against the hit face. Uses the sim's current
    /// (non-interpolated) pose -- editing is a gameplay decision, and
    /// interpolation is a render-only concern (§9) that must never feed back
    /// into it. Raycasts fresh rather than reusing [`Sim::target`](cubara_sim::Sim)
    /// -- that field only updates on the next tick, so it can go stale
    /// against `self.server().world` after an edit lands (e.g. two edits between
    /// ticks); issue #52 scoped out any change to raycasting itself anyway.
    /// Give the game the assets it needs to turn blocks into items and back.
    /// Called once, when the window and its registry exist.
    pub fn set_assets(
        &mut self,
        registry: Arc<BlockRegistry>,
        items: ItemRegistry,
        recipes: RecipeBook,
    ) {
        // The client keeps its own copy. Cloned rather than shared: over a
        // socket there is nothing to share, and a client holding an `Arc` into
        // the server's registry would be an in-process shortcut that stops
        // existing the moment somebody connects.
        let in_a_wood = self.world.worldgen().wood().is_some();
        self.assets = Some(ClientAssets {
            // With the trees and ores, as the server has it: the outline aims
            // through this, and a joined client walks into it.
            terrain: TerrainBlocks::from_registry(&registry)
                .with_oak(&crate::lands::structures(in_a_wood), &registry)
                .with_ores(&load_ore_registry(), &registry),
            blocks: Arc::clone(&registry),
            smelting: cubara_server::assets::load_smelt_book(&items),
            icons: item_icons(&items, &registry),
            items: items.clone(),
            recipes: recipes.clone(),
        });
        self.server_mut().set_assets(registry, items, recipes);
        // Now that the world has ids it has a spawn point, so this client can
        // join it -- through `attach`, which is the same `welcome` a socket
        // takes. Before this there was nowhere to stand.
        // The world now has ids, so the player can be stood on real ground.
        let who = self.me_id;
        self.server_mut().place_on_ground_as(who);
        // And the client learns where that is the way it learns everything now.
        self.settle_after_assets();
        // The server just moved the player onto the ground; the client's
        // interpolation would otherwise smear them there from y = 48.
        self.prev_player = *self.me.player();
    }

    /// Break the targeted block and put its drop in the inventory.
    ///
    /// **The break always happens; the drop is conditional.** Three things
    /// decide what you get (`PHASE2_ARCHITECTURE.md` §4, block 2.4a):
    ///
    /// 1. The block's [`DropRule`] -- its own name, a specific item, or
    ///    nothing.
    /// 2. Its `requires_tier` against the held tool's tier. **Too low a tier
    ///    still breaks the block, but yields nothing.** §4 chose that over
    ///    refusing to break: a block that will not break with no explanation
    ///    reads as a bug, where one that breaks and drops nothing teaches the
    ///    rule in one go.
    /// 3. Whether an item of that name exists at all.
    ///
    /// **Durability is spent only on a break that yielded something.** A
    /// failed-tier break costs nothing -- §4: you are not punished twice for
    /// the same mistake. Breaking bare-handed costs nothing either, since only
    /// a tool carries durability.
    ///
    /// **A drop that does not fit is lost.** There are no dropped-item entities
    /// yet (they need ECS, 2.5), so the remainder `Inventory::add` hands back is
    /// logged and discarded. Refusing to break the block instead would be a
    /// gameplay decision, and those are the owner's.
    ///
    /// **No longer on the game's own path**, since 2.4b: playing mines over
    /// several ticks via [`tick_mining`](Self::tick_mining), and both go
    /// through the same [`break_at`](Self::break_at). Kept as the instant-break
    /// entry point, which is what the drop and tier tests drive directly rather
    /// than holding a button for eight ticks to assert one drop.
    #[allow(dead_code)]
    /// Break the block the player is looking at, returning the chunk whose
    /// geometry is now stale.
    ///
    /// Reached only through [`apply`](Self::apply) -- the raycast is the
    /// server's, which is what stops a client naming its own target (§8.3).
    /// **Waits for the host**, which only a test can do. Play breaks blocks by
    /// holding the button: `InputFrame::breaking` crosses the wire every tick
    /// and the server counts the ticks (block 2.14), so nothing in the game
    /// reaches here. `place_block`, which *is* on the game's path, deliberately
    /// does not wait -- ticking the world on a mouse click would move the
    /// simulation off its own clock.
    #[cfg(test)]
    pub fn break_block(&mut self) -> Option<ChunkCoord> {
        let who = self.me_id;
        self.server_mut().break_looked_at_as(who);
        // The break happened on the host; its effects reach this client's queue
        // when the host next flushes, which is a tick.
        if let Some(host) = self.host.as_mut() {
            host.advance(1, &self.cfg);
        }
        self.sync().into_iter().next()
    }

    /// The block being dug and how far along, for the renderer's cracks.
    ///
    /// **`None` when joined to someone else's world**, not a panic: progress is
    /// counted on the server and not sent, so a remote client has nothing to
    /// draw from -- and a missing crack is a far smaller failure than a crash
    /// on the first frame of digging. Predicting it the way block 2.13 predicts
    /// a pose is the way to give remote clients cracks.
    pub fn cracking(&self) -> Option<([i32; 3], f32)> {
        self.host.as_ref()?.server.mining_target(self.me_id)
    }

    /// How far along the current break is, `0.0..1.0`, for the renderer to draw
    /// a crack overlay with. `None` when nothing is being mined.
    ///
    /// Read from the server, which has counted the ticks since block 2.14.
    /// In-process that is a field access; over a socket a client will have to
    /// predict it the way block 2.13 predicts a pose, because progress is not
    /// something the server sends. Nothing draws this yet -- the crack overlay
    /// is 2.4d -- so the prediction is not built: it would be machinery with no
    /// caller, and the shape it should take depends on what the overlay needs.
    #[allow(dead_code)]
    pub fn mining_progress(&self) -> Option<f32> {
        self.server().mining_progress(self.me_id)
    }

    /// Place the held block, or use an interactive block under the crosshair.
    /// **Asked for, not answered.** What the placement changed arrives on the
    /// next tick like every other effect, and `advance` invalidates it there --
    /// one frame later, which is exactly what a client on a socket gets. It used
    /// to return the dirty chunk, which only worked because the server was a
    /// field away.
    pub fn place_block(&mut self) {
        self.act(Action::Place);
        let heard = self.sync();
        self.stale.extend(heard);
    }

    /// Use whatever the player is looking at, reporting whether a screen
    /// opened. The server decides *what* was used (§8.3).
    ///
    /// Nothing on the game's own path calls this: right-click goes through
    /// [`Action::Place`], which tries interacting first so a bench stays usable
    /// while holding a block. This is the direct entry point the interaction
    /// tests drive, and the shape a second input binding would use.
    #[allow(dead_code)]
    /// Ask the server to use whatever is under the crosshair, and report
    /// whether a screen opened.
    ///
    /// **Waits for the host**, which only a test can do: in play the answer
    /// arrives on the next frame's tick like every other effect, and nothing
    /// asks this question synchronously. Reached only from tests since actions
    /// became messages -- a client cannot know what a click did until it is
    /// told, and pretending otherwise here would be the in-process shortcut §2
    /// forbids.
    #[cfg(test)]
    fn interact(&mut self) -> bool {
        self.act(Action::Interact);
        self.settle();
        self.open_furnace.is_some() || self.open_chest.is_some() || self.inventory_open
    }

    /// Break a specific block, bypassing the raycast.
    ///
    /// The direct entry point the drop and tier tests drive, rather than
    /// holding a button for eight ticks to assert one drop. Play goes through
    /// [`Action::Break`], where the server chooses the target -- including
    /// [`tick_mining`](Self::tick_mining), which since §8.3 asks for a break
    /// rather than naming one, so nothing on the game's own path reaches here.
    #[allow(dead_code)]
    fn break_at(&mut self, block: [i32; 3]) -> ChunkCoord {
        let who = self.me_id;
        let cc = self.server_mut().break_at_as(who, block);
        // The server does not journal a screen-close for a targeted break --
        // `CloseIfAt` is `Action::Break`'s doing, and this bypasses it.
        self.server_mut().close_if_at(block);
        // The host has to run for the effects to reach this client's queue.
        if let Some(host) = self.host.as_mut() {
            host.advance(1, &self.cfg);
        }
        let _ = self.sync();
        cc
    }

    /// Take everything the server has done and apply it to this client:
    /// world edits onto the replica, block entities onto the replica, screens
    /// onto the screen state. Returns the chunks whose geometry is now stale.
    ///
    /// **The dirty chunks are derived, not received.** Each edit is applied to
    /// the client's own `World`, and the [`ChunkCoord`] its own `set_block`
    /// hands back is what needs re-meshing. A remote client would have to work
    /// it out exactly this way, because the server has no idea how its chunks
    /// are laid out on screen.
    #[must_use = "a chunk that changed is drawn as it was until it is meshed again: keep it in `stale`"]
    fn sync(&mut self) -> Vec<ChunkCoord> {
        // Everything the server has said since last time. In-process the host
        // put it there a moment ago; over a socket it arrived on a thread. This
        // side cannot tell, and that is the point.
        let said = self.link.as_mut().map(Link::poll).unwrap_or_default();
        self.receive(said)
    }

    fn receive(&mut self, said: Vec<ServerMessage>) -> Vec<ChunkCoord> {
        let mut effects = Vec::new();
        for msg in said {
            match msg {
                ServerMessage::Effects(v) => effects.extend(v),
                // The id is read once, at the join. A second welcome would
                // mean a reconnection, which nothing does yet.
                ServerMessage::Welcome { .. } => {}
                ServerMessage::Tick(tick) => self.hear_tick(tick),
            }
        }
        self.apply_effects(effects)
    }

    /// The server's clock stands at `tick`.
    fn hear_tick(&mut self, tick: u64) {
        self.server_tick = tick;
        self.since_tick = 0.0;
    }

    /// Rebuild the replica from the server's full state (§8.3's join
    /// handshake), rather than from a delta there is no way to compute.
    fn resync(&mut self) {
        // The join handshake, for this client specifically. `snapshot()` would
        // ask for the *local* client's, and a host that has gone headless has
        // none -- the whole point of the id coming from `Welcome`.
        let who = self.me_id;
        let snapshot = self.server().snapshot_for(who);
        // The snapshot says what lies there; nothing older may stay.
        self.floor.clear();
        // The hour too: a frame may be drawn before the next tick.
        self.hear_tick(self.server().sim.tick);
        self.apply_effects(snapshot);
    }

    /// The one place effects are applied, whether they arrived as a stream or
    /// as a snapshot.
    fn apply_effects(&mut self, effects: Vec<Effect>) -> Vec<ChunkCoord> {
        let mut dirty = Vec::new();
        let mut named = std::collections::BTreeSet::new();
        let mut changed = Vec::new();
        // What the edits change of light, asked once for all of them and not
        // for each block, nor for each chunk's: a server sends a chunk a layer
        // at a time, most of what it sends is what the replica has, and running
        // water changes several chunks in one tick.
        let mut relit = light::EditLight::default();
        // Whether a thing on the floor came, moved or went.
        let mut floor_moved = false;
        for e in effects {
            match e {
                Effect::Edit { .. } | Effect::Edits { .. } => {
                    let world = Arc::make_mut(&mut self.world);
                    let land = self.light.as_deref();
                    for (pos, block) in e.edits() {
                        if let Some(land) = land {
                            relit.note(world, land, pos, block);
                        }
                        world.set_block(pos[0], pos[1], pos[2], block);
                        changed.push(pos);
                        // Its neighbours too: a chunk hides border faces its
                        // neighbour covers, so a change on the border changes
                        // both. Each chunk once, however many of its blocks did.
                        for cc in cubara_world::mesh::chunks_affected_by_edit(pos) {
                            if named.insert(cc) {
                                dirty.push(cc);
                            }
                        }
                    }
                }
                Effect::BlockEntity { pos, entity } => {
                    let world = Arc::make_mut(&mut self.world);
                    match entity {
                        Some(e) => world.put_block_entity(pos, e),
                        None => {
                            world.remove_block_entity(pos);
                        }
                    }
                }
                Effect::Open(Screen::Bench) => {
                    self.open_furnace = None;
                    self.open_chest = None;
                    self.inventory_open = true;
                }
                Effect::Open(Screen::Furnace(pos)) => {
                    self.open_furnace = Some(pos);
                    self.open_chest = None;
                    self.inventory_open = true;
                }
                Effect::Open(Screen::Chest(pos)) => {
                    self.open_chest = Some(pos);
                    self.open_furnace = None;
                    self.inventory_open = true;
                }
                Effect::CloseIfAt(pos) => {
                    if self.open_furnace == Some(pos) {
                        self.open_furnace = None;
                        self.inventory_open = false;
                    }
                    if self.open_chest == Some(pos) {
                        self.open_chest = None;
                        self.inventory_open = false;
                    }
                }
                // Block 2.11 replicates where other players are; this client has
                // nowhere to put them yet. **Deliberately a no-op, and
                // deliberately written out** rather than caught by a wildcard:
                // a `_ =>` arm here would mean the next effect anyone adds is
                // silently dropped by the replica, which is the kind of bug that
                // shows up as a desync weeks later.
                //
                // Drawing another player needs a model and an interpolator, and
                // interpolating a remote pose is exactly what design §8.4 says
                // not to build before there is real latency to build it against.
                Effect::PlayerMoved {
                    who,
                    pos,
                    yaw,
                    pitch,
                } => self.others.moved(who, pos, yaw, pitch),
                Effect::PlayerGone(who) => self.others.gone(who),
                // What somebody asked to be drawn in. Written out rather than
                // wildcarded, like every other arm here: an effect the replica
                // silently drops is a bug that surfaces weeks later.
                Effect::PlayerShirt { who, shirt } => self.others.wears(who, shirt),
                // This client's own items. Ignored here for the same reason
                // `SelfState` is: `Game` still owns the `Server` in this
                // process and reads the authoritative player straight out of
                // it, so a copy of what it already has is nothing to apply.
                //
                // It becomes the *only* way a client knows what it is carrying
                // the moment `Game` talks over a `Link` — which is the next
                // change on this branch, and the reason the message exists now.
                // The two ways this client learns about **itself**, and since
                // block 2.12b part B they are the only two. `Game` used to read
                // its player straight out of the `Server` it owns, which is a
                // field access standing in for a round trip; a connected client
                // has no such field.
                //
                // `SelfItems` before `SelfState` in this arm order is not
                // significant -- they are different fields of the same player --
                // but they are written out rather than wildcarded, because an
                // effect silently dropped by the replica is the kind of bug that
                // shows up as a desync weeks later.
                Effect::SelfItems(items) => items.apply_to(self.me.player_mut()),
                Effect::CommandReply(text) => self.console_reply = Some((text, REPLY_TICKS)),
                Effect::FloorItem {
                    key,
                    item,
                    count,
                    pos,
                } => {
                    let pos = pos.to_f64();
                    let kind = item.0;
                    let (sky, lamp) = self.light_on_the_floor(pos);
                    self.floor.insert(
                        key,
                        FloorItem {
                            key,
                            kind,
                            count,
                            pos,
                            sky,
                            lamp,
                        },
                    );
                    floor_moved = true;
                }
                Effect::FloorGone { key } => {
                    self.floor.remove(&key);
                    floor_moved = true;
                }
                Effect::SelfState { seq, state } => {
                    let blocks = self.terrain();
                    self.me
                        .reconcile(seq, state, Arc::make_mut(&mut self.world), blocks);
                }
            }
        }
        // And every chunk the edits' light reaches: a wall fifteen blocks from
        // a hole in the roof is a chunk further on, and it is lit by that hole
        // (`docs/LIGHT.md` §5.5).
        if let Some(land) = self.light.as_deref() {
            for cc in relit.chunks(&self.world, land) {
                if named.insert(cc) {
                    dirty.push(cc);
                }
            }
        }
        // An edit changes the light of every chunk it named, and a thing
        // that lies in one did not move to hear of it: a roof built over it,
        // or dug away.
        if floor_moved || !named.is_empty() {
            self.relight_floor(|coord| named.contains(&coord));
        }
        // A sheet of running water reads further past its chunk's border than
        // a block's faces do.
        if let Some(assets) = &self.assets {
            let reads = cubara_world::mesh::chunks_whose_water_reads;
            let sheets = reads(&self.world, &assets.blocks, changed);
            dirty.extend(sheets.into_iter().filter(|cc| !named.contains(cc)));
        }
        dirty
    }

    /// The hotbar reduced to what drawing needs: a swatch colour and a count
    /// per slot, plus which is held.
    ///
    /// The reduction lives here, not in `cubara-render`: that crate does not
    /// know what an item is, nor that slots 0..9 of a 36-slot array are the
    /// hotbar (Rule 3). Returns `None` before assets are set, so the HUD simply
    /// does not draw rather than drawing nine empty boxes.
    ///
    /// Colours come from `swatch_color`, the same deterministic name hash a
    /// block with no texture file already uses -- so a stone block in the world
    /// and a stone item in the hand read as the same material. Real item icons
    /// are art that does not exist yet.
    pub fn hotbar_slots(&self) -> Option<[Option<HotbarSlot>; HOTBAR_WIDTH]> {
        let items = self.assets.as_ref().map(|a| &a.items)?;
        let inv = &self.me.player().inventory;
        let mut out = [None; HOTBAR_WIDTH];
        for (i, out_slot) in out.iter_mut().enumerate() {
            let Some(stack) = inv.slot(i) else { continue };
            let Some(name) = items.name_of(stack.item()) else {
                continue;
            };
            *out_slot = Some(HotbarSlot {
                color: swatch_color(name),
                count: stack.count(),
                icon: self.icon_of(stack.item()),
            });
        }
        Some(out)
    }

    /// The furnace screen currently open, if any -- read from the **replica**.
    ///
    /// Which is the interesting part: a furnace smelting away updates the screen
    /// because the server journals a `BlockEntity` effect every tick it changes
    /// and the client applies it, not because the client is looking at the
    /// server's furnace. That is the same path a remote client would use.
    pub fn open_furnace(&self) -> Option<Furnace> {
        let pos = self.open_furnace?;
        self.world.furnace_at(pos).copied()
    }

    /// The chest whose screen is open, as the replica has it.
    pub fn open_chest(&self) -> Option<cubara_world::Chest> {
        let pos = self.open_chest?;
        self.world.chest_at(pos).copied()
    }

    /// Which ids the terrain is made of — delegated to the server, which owns
    /// the registries (§8.1).
    ///
    /// Whether the inventory screen is open.
    pub fn inventory_open(&self) -> bool {
        self.inventory_open
    }

    /// Open or close the screen. Closing is **refused** while the crafting grid
    /// cannot empty into the inventory (2.2b's `close`), so items in the grid
    /// are never eaten by walking away from them.
    pub fn toggle_inventory(&mut self) {
        if !self.inventory_open {
            self.inventory_open = true;
            return;
        }
        // A furnace screen has no crafting grid to empty -- its slots belong to
        // the block and stay in it. Only the cursor needs somewhere to go.
        if self.open_furnace.take().is_some() || self.open_chest.take().is_some() {
            self.inventory_open = false;
            // The cursor's contents go back to the inventory, and that is a rule
            // about items rather than about a window -- so the server applies
            // it. A furnace screen has no grid of its own, so `CloseScreen` has
            // nothing else to return.
            self.act(Action::CloseScreen);
            return;
        }
        let Some(items) = self.assets.as_ref().map(|a| &a.items) else {
            self.inventory_open = false;
            return;
        };
        // What happens to a half-finished craft is a rule about items, so the
        // server applies it and answers whether everything fitted. `false` keeps
        // the screen open, which is `Crafting::close`'s own rule: refusing to
        // close is more honest than eating what does not fit.
        let items = items.clone();
        let player = self.me.player_mut();
        let closed = player.crafting.close(&mut player.inventory, &items);
        if closed {
            player.crafting.set_width(2);
            self.act(Action::CloseScreen);
            self.inventory_open = false;
        } else {
            log::debug!("inventory full: the crafting grid still holds items, staying open");
        }
    }

    /// Route a click on the open screen. `(x, y)` is in window pixels.
    ///
    /// The layout that decides *which* slot lives in `cubara-render` and is the
    /// same one the screen is drawn from, so a click cannot land on a slot other
    /// than the one under the cursor.
    pub fn click_panel(&mut self, x: f32, y: f32, right: bool, width: u32, height: u32) {
        let (Some(items), Some(book)) = (
            self.assets.as_ref().map(|a| &a.items),
            self.assets.as_ref().map(|a| &a.recipes),
        ) else {
            return;
        };
        let panel = match (self.open_furnace, self.open_chest) {
            (Some(_), _) => InventoryPanel::layout_furnace(width, height),
            (None, Some(_)) => InventoryPanel::layout_chest(width, height),
            (None, None) => {
                InventoryPanel::layout(width, height, self.me.player().crafting.width())
            }
        };
        let Some((kind, index)) = panel.hit(x, y) else {
            return;
        };
        if let Some(pos) = self.open_chest {
            self.click_chest(pos, kind, index, right);
            return;
        }
        if let Some(pos) = self.open_furnace {
            self.click_furnace(pos, kind, index);
            return;
        }
        let slot = match kind {
            PanelSlotKind::Inventory => SlotRef::Inventory(index),
            PanelSlotKind::Grid => SlotRef::Grid(index),
            PanelSlotKind::Result => SlotRef::Result,
            // A furnace slot cannot appear in the crafting layout; ignoring it
            // is the safe branch rather than mapping it to a grid cell.
            PanelSlotKind::Fuel | PanelSlotKind::Chest => return,
        };
        // **Asked for, not done.** Moving an item between an inventory and a
        // grid changes world state, and a client that did it locally would be a
        // client that could conjure items (§3.4). The rules still live in
        // `Crafting::click`; what changed is who runs them.
        // **Predicted, then sent.** Run with the client's own definitions, which
        // the fingerprint check has already proved match the server's, so the
        // screen responds on the frame it was clicked. `SelfItems` replaces the
        // result a tick later; if the server disagreed, the disagreement is what
        // shows rather than a silent divergence.
        let (items, book) = (items.clone(), book.clone());
        let player = self.me.player_mut();
        let (crafting, inventory) = (&mut player.crafting, &mut player.inventory);
        crafting.click(slot, right, inventory, &items, &book);
        self.act(Action::ClickSlot { slot, right });
    }

    /// Route a click on the open furnace's screen.
    ///
    /// The inventory half is the player's own and stays here; the three furnace
    /// slots are world state, so they go to the server as an
    /// [`Action::ClickFurnace`] and come back as a `BlockEntity` effect. That
    /// translation -- `PanelSlotKind` (where it is drawn) to [`FurnaceSlot`]
    /// (what it is) -- is the client's job, because a server that spoke in panel
    /// layouts would be a server that knew what a screen looks like.
    fn click_furnace(&mut self, pos: [i32; 3], kind: PanelSlotKind, index: usize) {
        let Some(items) = self.assets.as_ref().map(|a| &a.items) else {
            return;
        };
        if kind == PanelSlotKind::Inventory {
            // `click_inventory_only` is `click`'s inventory case reached without
            // a grid, and a furnace screen has no grid -- so the same action
            // carries it. Left-click only, which is what that method already
            // restricted itself to.
            let _ = items;
            self.act(Action::ClickSlot {
                slot: SlotRef::Inventory(index),
                right: false,
            });
            return;
        }
        let slot = match kind {
            PanelSlotKind::Grid => FurnaceSlot::Input,
            PanelSlotKind::Fuel => FurnaceSlot::Fuel,
            PanelSlotKind::Result => FurnaceSlot::Output,
            PanelSlotKind::Inventory | PanelSlotKind::Chest => return,
        };
        self.act(Action::ClickFurnace { pos, slot });
        // The furnace's new contents come back as a `BlockEntity` effect, and
        // the screen is drawn from the replica -- so without this the click
        // would appear to do nothing until the next tick.
        let heard = self.sync();
        self.stale.extend(heard);
    }

    /// Route a click on the open chest's screen: the bag's slots go as they do
    /// on the furnace's, a place of the chest goes to the server as an
    /// [`Action::ClickChest`], and what it did comes back as a `BlockEntity`
    /// effect.
    fn click_chest(&mut self, pos: [i32; 3], kind: PanelSlotKind, index: usize, right: bool) {
        match kind {
            PanelSlotKind::Inventory => self.act(Action::ClickSlot {
                slot: SlotRef::Inventory(index),
                right,
            }),
            PanelSlotKind::Chest => {
                self.act(Action::ClickChest {
                    pos,
                    slot: index as u8,
                    right,
                });
                let heard = self.sync();
                self.stale.extend(heard);
            }
            _ => {}
        }
    }

    /// The screen's layout and contents, or `None` when it is closed.
    ///
    /// Walks the same layout the renderer draws from, filling one entry per
    /// slot -- which is what keeps `contents` and `slots()` in step without
    /// either side knowing the other's ordering.
    pub fn panel_view(
        &self,
        width: u32,
        height: u32,
    ) -> Option<(InventoryPanel, Vec<Option<HotbarSlot>>, Option<HotbarSlot>)> {
        let (panel, stacks) = self.panel_stacks(width, height)?;
        let items = self.assets.as_ref().map(|a| &a.items)?;
        let swatch = |(id, count): (cubara_voxel::ItemId, u8)| {
            items.name_of(id).map(|name| HotbarSlot {
                color: swatch_color(name),
                count,
                icon: self.icon_of(id),
            })
        };
        let contents = stacks.into_iter().map(|s| s.and_then(swatch)).collect();
        let held = self
            .me
            .player()
            .crafting
            .held()
            .and_then(|s| swatch((s.item(), s.count())));
        Some((panel, contents, held))
    }

    /// The icon index for `id`, if it has art. The index *is* the id, which is
    /// what [`item_icons`] lays the tiles out by.
    fn icon_of(&self, id: cubara_voxel::ItemId) -> Option<u32> {
        let icons = &self.assets.as_ref()?.icons;
        icons
            .get(id.0 as usize)
            .and_then(|t| t.as_ref())
            .map(|_| id.0 as u32)
    }

    /// Every item's icon tile, for the renderer. Empty before assets are set.
    pub fn item_icons(&self) -> &[Option<Vec<u8>>] {
        self.assets
            .as_ref()
            .map(|a| a.icons.as_slice())
            .unwrap_or(&[])
    }

    /// The open furnace's flame and progress, as fractions, or `None` when no
    /// furnace screen is open.
    ///
    /// **The flame is measured against the fuel in the slot**, because the
    /// furnace does not remember how long the item already alight burned for --
    /// adding that would change world state and the save format for a meter.
    /// With the slot empty the item alight is the last of it, and the flame
    /// shows full until it goes out: a meter that is briefly generous rather
    /// than one that needs a new field in every save.
    pub fn furnace_gauges(&self) -> Option<cubara_render::FurnaceGauges> {
        let f = self.open_furnace()?;
        let assets = self.assets.as_ref()?;
        let burn = match f.burning {
            0 => 0.0,
            left => {
                let full = f
                    .fuel
                    .and_then(|(id, _)| assets.items.burn_ticks(id))
                    .unwrap_or(left)
                    .max(left);
                left as f32 / full as f32
            }
        };
        // The arrow runs at the speed of the furnace that is there: the block
        // under the screen says which one (`ORES_AND_TOOLS.md` §6).
        let pos = self.open_furnace?;
        let at = cubara_voxel::Station::of(assets.blocks.interact(self.world.block_at(
            pos[0],
            pos[1],
            pos[2],
            self.terrain(),
        )))
        .unwrap_or_default();
        let progress = f
            .input
            .and_then(|(id, _)| assets.smelting.for_input(at, id))
            .map(|r| f.progress as f32 / r.ticks.max(1) as f32)
            .unwrap_or(0.0);
        Some(cubara_render::FurnaceGauges { burn, progress })
    }

    /// The name to show for whatever is under the cursor on the open screen,
    /// or `None` over an empty slot, open space, or while carrying something
    /// (the carried stack sits exactly where the label would).
    pub fn hovered_item_name(&self, x: f32, y: f32, width: u32, height: u32) -> Option<String> {
        if self.me.player().crafting.held().is_some() {
            return None;
        }
        let (panel, stacks) = self.panel_stacks(width, height)?;
        let (kind, index) = panel.hit(x, y)?;
        let at = panel
            .slots()
            .iter()
            .position(|s| s.kind == kind && s.index == index)?;
        let (id, _) = stacks[at]?;
        let assets = self.assets.as_ref()?;
        let name = assets.items.name_of(id).map(display_name)?;
        Some(match what_fire_makes(assets, id) {
            Some(line) => format!("{name} - {line}"),
            None => name,
        })
    }

    /// The open screen's layout, and what each of its slots holds, in
    /// `panel.slots()` order.
    ///
    /// **The one answer to "what is in that slot"**, which drawing the screen
    /// and naming what is under the cursor both read. Two copies of this match
    /// would be two chances to label a slot with something other than what is
    /// drawn in it.
    fn panel_stacks(&self, width: u32, height: u32) -> Option<(InventoryPanel, Vec<SlotStack>)> {
        if !self.inventory_open {
            return None;
        }
        let items = self.assets.as_ref().map(|a| &a.items)?;
        let crafting = &self.me.player().crafting;
        let book = self.assets.as_ref().map(|a| &a.recipes);
        let furnace = self.open_furnace();
        let chest = self.open_chest();
        let panel = match (self.open_furnace, self.open_chest) {
            (Some(_), _) => InventoryPanel::layout_furnace(width, height),
            (None, Some(_)) => InventoryPanel::layout_chest(width, height),
            (None, None) => InventoryPanel::layout(width, height, crafting.width()),
        };
        let of = |stack: cubara_voxel::ItemStack| (stack.item(), stack.count());

        // A furnace slot holds `(id, count)` rather than an `ItemStack`, since
        // nothing in a furnace has durability.
        let stacks = panel
            .slots()
            .iter()
            .map(|s| match (s.kind, furnace) {
                (PanelSlotKind::Inventory, _) => self.me.player().inventory.slot(s.index).map(of),
                (PanelSlotKind::Grid, Some(f)) => f.input,
                (PanelSlotKind::Fuel, Some(f)) => f.fuel,
                (PanelSlotKind::Result, Some(f)) => f.output,
                (PanelSlotKind::Grid, None) => crafting.cell(s.index).map(of),
                (PanelSlotKind::Result, None) => {
                    book.and_then(|b| crafting.result(b, items)).map(of)
                }
                // Only a furnace layout produces a fuel slot.
                (PanelSlotKind::Fuel, None) => None,
                (PanelSlotKind::Chest, _) => chest
                    .and_then(|c| c.places.get(s.index).copied().flatten())
                    .map(|p| (p.item, p.count)),
            })
            .collect();
        Some((panel, stacks))
    }

    /// Which hotbar slot is held, for the renderer.
    pub fn selected_hotbar_slot(&self) -> u8 {
        self.me.player().inventory.selected_slot()
    }

    /// Turn the mouse wheel by `lines` notches: positive is away from you
    /// (winit's "up"). It moves the hotbar's selection **left**, and toward you
    /// moves it right, wrapping at both ends. While spectating there is no hotbar,
    /// and away from you flies faster (owner, 2026-12-24).
    ///
    /// Fractions are kept rather than rounded: a touchpad reports a flick as
    /// many small deltas, and rounding each one would either never move or
    /// move once per event.
    pub fn scroll(&mut self, lines: f32) {
        self.scroll_pending += lines;
        let steps = self.scroll_pending.trunc();
        if steps == 0.0 {
            return;
        }
        self.scroll_pending -= steps;
        if self.is_spectating() {
            let notch = i32::from(self.fly_notch).saturating_add(steps as i32);
            self.fly_notch = notch.clamp(0, i32::from(MAX_FLY_NOTCH)) as u8;
            let speed = fly_speed(self.fly_notch);
            self.console_reply = Some((format!("fly speed: {speed:.0} blocks/s"), REPLY_TICKS));
            return;
        }
        let next = scrolled_slot(self.selected_hotbar_slot(), -(steps as i32));
        self.select_hotbar(next);
    }

    /// Select a hotbar slot (number keys 1-9, passed as 0-8).
    pub fn select_hotbar(&mut self, index: u8) {
        // Predicted, then sent -- a hotbar that only lit up after a round trip
        // would feel broken in singleplayer and worse over a wire. The same
        // predict-and-be-corrected shape movement already uses.
        self.me.player_mut().inventory.select(index);
        self.act(Action::SelectHotbar(index));
    }

    /// Whether the pause menu is open.
    pub fn pause_open(&self) -> bool {
        self.pause_open
    }

    /// Open or close the pause menu. Refuses to open over the inventory or
    /// the console -- there is one screen at a time, the same rule
    /// [`Self::toggle_inventory`] already holds to.
    pub fn toggle_pause(&mut self) {
        if self.inventory_open || self.console.is_some() {
            return;
        }
        self.pause_open = !self.pause_open;
        self.new_world_armed = false;
    }

    /// Whether the command console is open, and its current text if so
    /// (always starting with `/`).
    pub fn console(&self) -> Option<&str> {
        self.console.as_deref()
    }

    /// Open the console, pre-filled with `/` -- closes the pause menu first
    /// if that's what was open (the key that opens the console is only read
    /// while a screen -- including the pause menu -- is not already
    /// consuming keystrokes some other way).
    pub fn open_console(&mut self) {
        if self.inventory_open {
            return;
        }
        self.pause_open = false;
        self.new_world_armed = false;
        self.console = Some("/".to_string());
    }

    /// Append one character while the console is open. Control characters
    /// (`Enter`, `Backspace`, ...) arrive as their own key events, not as
    /// text, so this only ever sees what belongs on screen. A `/` typed or pasted
    /// in front is the one that stands there already.
    pub fn console_push(&mut self, c: char) {
        if let Some(text) = self.console.as_mut() {
            let again = c == '/' && text == "/";
            if !c.is_control() && !again && text.len() < MAX_CONSOLE {
                text.push(c);
            }
        }
    }

    /// Remove the last character, down to (but not past) the leading `/` --
    /// deleting the console's own prompt would leave typing with nothing to
    /// anchor to.
    pub fn console_backspace(&mut self) {
        if let Some(text) = self.console.as_mut() {
            if text.len() > 1 {
                text.pop();
            }
        }
    }

    /// What the last command answered, while it is still on screen.
    pub fn console_reply(&self) -> Option<&str> {
        self.console_reply.as_ref().map(|(text, _)| text.as_str())
    }

    /// Close the console without sending anything.
    pub fn console_cancel(&mut self) {
        self.console = None;
    }

    /// Send whatever the console holds and close it. Empty (just `/`, or
    /// `/` followed by only whitespace) sends nothing -- an accidental Enter
    /// should not roundtrip to the server for the command parser to reject.
    pub fn console_submit(&mut self) {
        let Some(text) = self.console.take() else {
            return;
        };
        let command = text.trim_start_matches('/').trim();
        if !command.is_empty() {
            self.act(Action::Command(command.to_string()));
        }
    }

    /// The server's tick as this client knows it, run on by the time since it
    /// arrived, in ticks: what the hour is read from. The server is the one
    /// whose clock counts, hosted here or joined.
    pub fn clock_ticks(&self) -> f64 {
        self.server_tick as f64 + self.since_tick / TICK_DT as f64
    }

    /// The hosted world's tick, for measurement (`--bench walk`).
    pub fn sim_tick(&self) -> u64 {
        self.server().sim.tick
    }

    /// Whether the local player is in creative mode.
    pub fn is_creative(&self) -> bool {
        self.me.player().is_creative()
    }

    /// Whether this client's player is spectating (F4, #305): the camera flies
    /// free and the play HUD -- hotbar, hearts, crosshair, outline -- is gone.
    pub fn is_spectating(&self) -> bool {
        self.me.player().is_spectating()
    }

    /// Switch play mode (the pause menu's "survival/creative", `ROADMAP.md`'s
    /// phase 3 note).
    ///
    /// Predicted locally like [`Self::select_hotbar`], then sent: waiting on
    /// a round trip to see your own flight mode change would feel exactly as
    /// broken here as it would for the hotbar.
    pub fn set_creative(&mut self, creative: bool) {
        self.new_world_armed = false;
        self.me.player_mut().set_creative(creative);
        self.act(Action::SetCreative(creative));
    }

    /// Whether this client runs the world it is in, rather than having joined
    /// one elsewhere. Only the host can replace the world.
    pub fn hosting(&self) -> bool {
        self.host.is_some()
    }

    /// Whether New World has been pressed once and waits for a second press.
    pub fn new_world_armed(&self) -> bool {
        self.new_world_armed
    }

    /// The pause menu's New World key: the first press asks, the second
    /// answers. Returns `true` on the press that confirms, and the caller
    /// then does it -- [`Self::new_world`] needs a seed and a date, which are
    /// the window's to supply, not the game's.
    ///
    /// Two presses because one key replacing the world is one key too easy to
    /// hit by accident, even with the old world kept. Refused outright on a
    /// joined client: the world is somebody else's.
    pub fn press_new_world(&mut self) -> bool {
        if !self.pause_open || !self.hosting() {
            self.new_world_armed = false;
            return false;
        }
        if self.new_world_armed {
            self.new_world_armed = false;
            return true;
        }
        self.new_world_armed = true;
        false
    }

    /// Replace the world with a fresh one on `seed`, keeping the old one as
    /// `saves/world-<label>-<n>` -- see [`Self::new_world_in`].
    pub fn new_world(&mut self, seed: u64, label: &str) -> Option<std::path::PathBuf> {
        let dir = self.paths.world.clone();
        self.new_world_in(&dir, seed, label)
    }

    /// [`new_world`](Self::new_world), with the save at `dir`.
    ///
    /// **The old world is kept, or nothing happens.** It is saved first, so
    /// what is kept is what was being played rather than the last `F5`, then
    /// moved aside to the first free `<dir>-<label>-<n>`. If either step fails
    /// the world stays exactly as it was: a New World that loses the old one
    /// is the thing the owner chose against.
    ///
    /// The new world is saved straight away, so its seed survives a crash
    /// before the next save -- without that, the next start would find no
    /// save and quietly open the default seed instead.
    ///
    /// Returns where the old world went, or `None` when nothing changed.
    pub fn new_world_in(
        &mut self,
        dir: &std::path::Path,
        seed: u64,
        label: &str,
    ) -> Option<std::path::PathBuf> {
        self.new_world_armed = false;
        if !self.hosting() {
            return None;
        }
        // Where it was really written: beside `dir` when another world is in the
        // way there, and that other one is not the world to move aside.
        let Some(written) = self.server_mut().save_to(dir) else {
            log::error!("new world refused: the current one could not be saved");
            return None;
        };
        let kept = match cubara_server::set_aside_as(&written, label) {
            Ok(kept) => kept,
            Err(e) => {
                log::error!("new world refused: could not keep the current one ({e})");
                return None;
            }
        };
        log::info!("kept the old world as {}", kept.display());
        self.server_mut().new_world(seed);
        self.server_mut().save_to(dir);
        // The replica is rebuilt, the same way a load rebuilds it: terrain
        // from the seed, and nothing else, since a fresh world has no edits.
        self.world = Arc::new(self.server().world.untouched());
        self.others = OtherPlayers::new();
        self.resync();
        // One host tick, so the client hears where it now stands through
        // `SelfState` -- the way it learns everything -- rather than drawing a
        // frame at the old world's position first.
        self.settle_after_assets();
        self.pause_open = false;
        self.inventory_open = false;
        self.open_furnace = None;
        self.open_chest = None;
        self.breaking = false;
        log::info!("new world, seed {seed}");
        Some(kept)
    }
}

impl Default for Game {
    fn default() -> Self {
        Self::new()
    }
}

/// The `PlayerId` a server named in its `Welcome`, if it has sent one.
///
/// Peeks at what is already queued rather than blocking: in-process the welcome
/// is there before `attach` returns, and over a socket a client that blocked
/// here would freeze its own window waiting for a packet.
fn welcome_id(link: &mut Link<ClientMessage, ServerMessage>) -> Option<PlayerId> {
    link.poll().into_iter().find_map(|m| match m {
        ServerMessage::Welcome { you, .. } => Some(you),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    /// A player is drawn in the colour **they** announced, not one this client
    /// picked for them.
    ///
    /// The whole arrangement: each machine hard-codes its own shirt, says so
    /// when it joins, and the server relays it without interpreting it. So two
    /// people looking at the same third person see the same colour, and nobody
    /// has to agree about an ordering.
    #[test]
    fn a_player_is_drawn_in_the_colour_they_announced() {
        let mut game = Game::new();
        let pos = cubara_voxel::FixedVec3::from_blocks(3, 40, 0);

        game.others
            .moved(PlayerId(7), pos, Angle::ZERO, Angle::ZERO);
        assert_eq!(
            game.other_players()[0].shirt,
            UNKNOWN_SHIRT,
            "somebody who has not said what they wear should be drawn drab, \
             not in a guess that could be somebody else's colour"
        );

        game.others.wears(PlayerId(7), [204, 41, 41]);
        let drawn = game.other_players();
        assert_eq!(drawn.len(), 1);
        let [r, g, b] = drawn[0].shirt;
        assert!(
            (r - 0.8).abs() < 0.01 && g < 0.2 && b < 0.2,
            "announced red came out as {:?}",
            drawn[0].shirt
        );
    }

    /// A shirt that arrives **before** the pose is not lost.
    ///
    /// They normally come in one batch, but nothing in the protocol promises an
    /// order, and a colour dropped because it was early would show as somebody
    /// permanently grey.
    #[test]
    fn a_shirt_that_arrives_before_the_pose_still_lands() {
        let mut game = Game::new();
        game.others.wears(PlayerId(4), [51, 179, 61]);
        game.others.moved(
            PlayerId(4),
            cubara_voxel::FixedVec3::from_blocks(3, 40, 0),
            Angle::ZERO,
            Angle::ZERO,
        );

        let [r, g, b] = game.other_players()[0].shirt;
        assert!(
            g > 0.6 && r < 0.3 && b < 0.3,
            "a shirt announced before the first pose was lost: got {:?}",
            [r, g, b]
        );
    }

    /// This build wears the colour its platform was given, and the three are
    /// tellable apart on a screen.
    ///
    /// Only one of the three exists in any one build, so the separation is
    /// checked against the literals. Two shirts that are nearly the same are
    /// worse than one colour, because the difference looks deliberate and is
    /// not readable.
    #[test]
    fn the_three_machines_wear_three_tellable_colours() {
        let linux = [204u8, 41, 41];
        let windows = [235u8, 209, 41];
        let mac = [51u8, 179, 61];

        let expected = if cfg!(target_os = "linux") {
            linux
        } else if cfg!(target_os = "windows") {
            windows
        } else if cfg!(target_os = "macos") {
            mac
        } else {
            [140, 140, 140]
        };
        assert_eq!(MY_SHIRT, expected, "this build wears the wrong colour");

        let apart = |a: [u8; 3], b: [u8; 3]| {
            let d = |i: usize| (a[i] as f32 - b[i] as f32).powi(2);
            (d(0) + d(1) + d(2)).sqrt()
        };
        for (a, b, what) in [
            (linux, windows, "Linux and Windows"),
            (linux, mac, "Linux and macOS"),
            (windows, mac, "Windows and macOS"),
        ] {
            assert!(
                apart(a, b) > 80.0,
                "{what} are too close to tell apart on a screen"
            );
        }
    }

    /// The figure the renderer draws is the size of the body the simulation
    /// collides with.
    ///
    /// `cubara-render` cannot import these — it depends on neither the sim nor
    /// the world crate, and taking a dependency so a placeholder can read three
    /// numbers would be the wrong trade. So they are written out in both places
    /// and tied together *here*, in the one crate that sees both.
    ///
    /// Without this, changing the player's height in `physics.rs` leaves every
    /// other player in the world drawn at the old size, and the only thing that
    /// would notice is somebody looking at a screenshot.
    #[test]
    fn the_drawn_figure_matches_the_simulated_body() {
        use cubara_sim::physics::{EYE_HEIGHT, HALF_WIDTH, HEIGHT};

        // Within one fixed-point step. The simulation stores these as `Fixed`,
        // so 1.8 comes back as 1.7999878 -- a float constant can only agree
        // with it to the nearest representable value, and demanding exactness
        // would fail on a difference nothing can see.
        let step = 2.0 / 65536.0;
        let agree = |drawn: f32, simulated: f32, what: &str| {
            assert!(
                (drawn - simulated).abs() < step,
                "{what}: drawn {drawn}, simulated {simulated}"
            );
        };

        agree(
            cubara_render::figure::PLAYER_HEIGHT,
            HEIGHT.to_f32(),
            "the figure is drawn at a different height than the body collides at",
        );
        agree(
            cubara_render::figure::PLAYER_WIDTH,
            HALF_WIDTH.to_f32() * 2.0,
            "the figure is drawn at a different width than the body collides at",
        );
        agree(
            cubara_render::figure::EYE_HEIGHT,
            EYE_HEIGHT.to_f32(),
            "the figure's eye is not where the simulation puts it",
        );
    }

    /// The client's own player keeps up with the server's, and does so through
    /// **messages only**.
    ///
    /// `Game` used to read `server.sim.player(server.local)` — a field access
    /// standing in for a round trip, and the one shortcut a connected client
    /// cannot take. Since block 2.12b part B the client keeps its own player,
    /// corrected by `Effect::SelfState` and `Effect::SelfItems` every tick.
    ///
    /// If either of those stops being published, or stops being applied, this
    /// is what notices — every other test here reads the *server's* player and
    /// would go on passing with the client frozen at spawn.
    #[test]
    fn the_clients_own_player_tracks_the_server_through_messages_alone() {
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );

        let start = *game.me.player();
        game.forward = true;
        for _ in 0..90 {
            game.advance(TICK_DT);
        }

        let mine = game.me.player();
        let theirs = game.host_player();

        assert_ne!(
            mine.pos, start.pos,
            "the client's own player never moved, so it is not being corrected at all"
        );
        assert_eq!(
            mine.pos, theirs.pos,
            "the client and the server disagree about where the client is"
        );
        assert_eq!(
            mine.health, theirs.health,
            "health did not reach the client"
        );
    }

    /// Selecting a hotbar slot reaches the client's copy the same way.
    ///
    /// Inventory is *replicated*, not predicted — `PlayerState` deliberately
    /// leaves it out, because it changes through deliberate acts rather than
    /// through physics. So this travels by `SelfItems` and nothing else.
    #[test]
    fn a_hotbar_selection_reaches_the_clients_own_copy() {
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        game.advance(TICK_DT);

        assert_eq!(game.host_player().inventory.selected_slot(), 0);
        game.select_hotbar(3);
        game.settle();
        game.advance(TICK_DT);

        assert_eq!(
            game.host_player().inventory.selected_slot(),
            3,
            "the hotbar selection never reached the client's own copy"
        );
    }

    use super::*;
    use cubara_voxel::FixedVec3;
    use cubara_voxel::{BlockId, ItemStack, ItemState};

    #[test]
    fn breaking_clears_the_targeted_block() {
        // No GPU involved — this is why gameplay does not belong on the renderer.
        let mut game = Game::new();
        let hit = game
            .world()
            .raycast([0.5, 200.0, 0.5], [0.0, -1.0, 0.0], 400.0, game.terrain())
            .expect("ground below");
        // Look straight down from above the terrain.
        *game.host_player_mut() = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, hit.block[1] as f32 + 60.0, 0.5]),
            Angle::ZERO,
            Angle::from_radians(-1.5),
        );

        // Out of reach from 60 blocks up: nothing changes.
        assert_eq!(game.break_block(), None);
        assert!(game
            .world()
            .is_solid_at(hit.block[0], hit.block[1], hit.block[2], game.terrain()));
    }

    #[test]
    fn editing_within_reach_marks_a_chunk_dirty() {
        let mut game = Game::new();
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        // Stand just above the surface, looking down — now it is within reach.
        let eye = cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 3.5, 0.5]);
        *game.host_player_mut() = Player::new(eye, Angle::ZERO, Angle::from_radians(-1.5));

        let dirty = game.break_block();
        game.settle();
        assert!(
            !game.world().is_solid_at(
                ground.block[0],
                ground.block[1],
                ground.block[2],
                game.terrain()
            ),
            "the targeted block is now air"
        );
        let b = ground.block;
        assert_eq!(
            dirty,
            Some(ChunkCoord::from_world_pos([
                b[0] as f32,
                b[1] as f32,
                b[2] as f32
            ])),
            "the dirty chunk is the one containing the broken block"
        );
    }

    /// A block higher than the fixture's hover: there the feet are in the cell
    /// on the ground, and nobody places a block where they stand.
    fn hover_clear_of_the_ground(game: &mut Game) {
        game.host_player_mut().pos.y += cubara_voxel::Fixed::from_blocks(1);
    }

    /// A game with the real registries wired in, standing just above the
    /// ground and looking down -- the fixture every break/place test needs.
    /// Uses the shipped `assets/`, not a synthetic registry: a block whose
    /// name has no matching item file is exactly the failure these tests
    /// should catch, and a fixture would hide it.
    fn game_looking_at_ground() -> (Game, [i32; 3]) {
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        let eye = cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 3.5, 0.5]);
        *game.host_player_mut() = Player::new(eye, Angle::ZERO, Angle::from_radians(-1.5));
        // The server's view of this client follows the player on a tick; move
        // it now, with the player. Otherwise it stays round where the world
        // starts, and what reaches the client depends on how far that is from
        // here: since #361 the default world starts 2.5 km from the origin,
        // out of the view's reach (`VIEW_RADIUS`) of this column.
        game.server_mut().refresh_views();
        (game, ground.block)
    }

    #[test]
    fn breaking_a_block_puts_its_item_in_the_inventory() {
        // Soil rather than whatever the surface is: grass drops soil, and this
        // test is about the same-name rule, not about grass.
        let (mut game, _) = game_looking_at_ground();
        let block = stand_over(&mut game, "cubara:soil");
        let terrain = game.server().terrain.expect("assets are set");
        let broken = game.world().block_at(block[0], block[1], block[2], terrain);
        let name = game
            .server_mut()
            .blocks_registry
            .as_ref()
            .unwrap()
            .name_of(broken)
            .expect("the block has a name")
            .to_string();
        assert_eq!(name, "cubara:soil");

        game.break_block();

        game.settle();
        let items = game.server().items.as_ref().unwrap().clone();
        let stack = game
            .host_player_mut()
            .inventory
            .slot(0)
            .expect("slot 0 holds the drop");
        assert_eq!(
            items.name_of(stack.item()),
            Some(name.as_str()),
            "breaking {name} must yield the item of the same name"
        );
        assert_eq!(stack.count(), 1);
    }

    #[test]
    fn scrolling_toward_you_moves_right_and_wraps() {
        assert_eq!(scrolled_slot(0, 1), 1);
        assert_eq!(
            scrolled_slot(0, -1),
            HOTBAR_WIDTH as u8 - 1,
            "left of the first wraps"
        );
        assert_eq!(
            scrolled_slot(HOTBAR_WIDTH as u8 - 1, 1),
            0,
            "right of the last wraps"
        );
        assert_eq!(scrolled_slot(3, -2), 1);
    }

    #[test]
    fn the_wheel_selects_the_hotbar_one_notch_per_slot() {
        let mut game = game_with_assets();
        assert_eq!(game.selected_hotbar_slot(), 0);
        // One notch toward you (winit reports it as negative).
        game.scroll(-1.0);
        assert_eq!(game.selected_hotbar_slot(), 1);
        game.scroll(1.0);
        game.scroll(1.0);
        assert_eq!(game.selected_hotbar_slot(), HOTBAR_WIDTH as u8 - 1);
        // The server hears about it, not only the client's own copy.
        game.settle();
        assert_eq!(
            game.host_player().inventory.selected_slot(),
            HOTBAR_WIDTH as u8 - 1
        );
    }

    #[test]
    fn a_touchpad_scroll_steps_only_once_it_adds_up_to_a_notch() {
        // Quarters, so the arithmetic is exact and the test is about the rule.
        let mut game = game_with_assets();
        game.scroll(-0.75);
        assert_eq!(game.selected_hotbar_slot(), 0, "3/4 of a notch moved it");
        game.scroll(-0.75);
        assert_eq!(game.selected_hotbar_slot(), 1, "1.5 notches did not");
        // The half left over counts toward the next one.
        game.scroll(-0.5);
        assert_eq!(
            game.selected_hotbar_slot(),
            2,
            "the remainder was thrown away"
        );
    }

    /// The owner asked for it (2026-12-24): in F4 the wheel sets how fast you fly,
    /// from the speed it always had upward.
    #[test]
    fn the_wheel_sets_the_flight_speed_while_spectating() {
        let mut game = game_with_assets();
        let flown = |game: &mut Game| {
            let from = game.camera_pose().eye;
            for _ in 0..60 {
                game.advance(TICK_DT);
            }
            (game.camera_pose().eye - from).length()
        };
        game.key_input(KeyCode::F4, true);
        game.advance(TICK_DT);
        game.key_input(KeyCode::Space, true);
        game.advance(TICK_DT);
        let slowest = flown(&mut game);
        // Toward you at the slowest: no slower.
        game.scroll(-3.0);
        assert!((flown(&mut game) - slowest).abs() < 0.1, "slower than ever");
        game.scroll(10.0);
        assert_eq!(game.console_reply(), Some("fly speed: 224 blocks/s"));
        game.advance(TICK_DT);
        let fast = flown(&mut game);
        assert!((fast / slowest - 9.31).abs() < 0.05, "{slowest}, {fast}");
        assert_eq!(game.selected_hotbar_slot(), 0, "the hotbar moved too");
        // The server flew the same way, not only this client's copy.
        game.key_input(KeyCode::Space, false);
        game.settle();
        let (here, there) = (game.me.player().view_pos(), game.host_player().view_pos());
        assert_eq!(here, there, "the server's camera is elsewhere");
        // Back on foot the wheel is the hotbar's again.
        game.key_input(KeyCode::F4, false);
        game.key_input(KeyCode::F4, true);
        game.advance(TICK_DT);
        game.scroll(-1.0);
        assert_eq!(game.selected_hotbar_slot(), 1);
    }

    /// The owner asked for it: digging grass gives soil, not grass.
    #[test]
    fn breaking_grass_yields_soil() {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:grass");
        game.break_block();
        game.settle();
        assert_eq!(count_of(&game, "cubara:soil"), 1, "grass did not drop soil");
        assert_eq!(count_of(&game, "cubara:grass"), 0, "grass dropped itself");
    }

    #[test]
    fn placing_consumes_exactly_one_of_the_held_stack() {
        let (mut game, _) = game_looking_at_ground();
        // The terrain's own stone, resolved by name in both registries, so
        // this test does not depend on which materials happen to ship -- only
        // on the block and its item sharing a name, which is the drop policy.
        let stone = game.server().terrain.unwrap().stone;
        let stone_name = game
            .server()
            .blocks_registry
            .as_ref()
            .unwrap()
            .name_of(stone)
            .expect("terrain stone has a name")
            .to_string();
        let items = game.server().items.as_ref().unwrap().clone();
        let held = items
            .id_of(&stone_name)
            .expect("every shipped block needs an item of the same name to be placeable");
        let stack = items.new_stack(held, 5).unwrap();
        game.host_player_mut().inventory.add(stack, &items);
        game.select_hotbar(0);
        game.settle();
        hover_clear_of_the_ground(&mut game);
        game.place_block();
        game.settle();

        game.settle();
        assert_eq!(
            game.host_player_mut().inventory.slot(0).map(|s| s.count()),
            Some(4),
            "placing spends exactly one"
        );
    }

    #[test]
    fn placing_with_an_empty_hand_changes_nothing() {
        let (mut game, _) = game_looking_at_ground();
        let before = game.world().edit_count();
        game.place_block();
        game.settle();
        assert_eq!(game.world().edit_count(), before);
    }

    #[test]
    fn placing_an_item_with_no_block_consumes_nothing() {
        // A stick is not a block. The click must do nothing *and* not quietly
        // spend the stick -- an action that fails silently should not also
        // cost you something.
        let (mut game, _) = game_looking_at_ground();
        let items = game.server().items.as_ref().unwrap().clone();
        let stick = items
            .id_of("cubara:stick")
            .expect("assets/items has a stick");
        game.host_player_mut()
            .inventory
            .add(items.new_stack(stick, 3).unwrap(), &items);
        game.select_hotbar(0);
        game.settle();
        let before = game.world().edit_count();
        game.place_block();
        game.settle();
        assert_eq!(game.world().edit_count(), before, "nothing was placed");
        assert_eq!(
            game.host_player_mut().inventory.slot(0).map(|s| s.count()),
            Some(3),
            "and nothing was consumed"
        );
    }

    #[test]
    fn breaking_with_a_full_inventory_still_breaks_the_block() {
        // The drop is lost -- there are no dropped-item entities until ECS
        // (2.5). Recorded behaviour, not a silent bug: what must not happen is
        // the block refusing to break, which would read as the game being stuck.
        let (mut game, block) = game_looking_at_ground();
        let items = game.server().items.as_ref().unwrap().clone();
        let filler = items.id_of("cubara:stick").unwrap();
        for _ in 0..cubara_sim::SLOT_COUNT {
            game.host_player_mut()
                .inventory
                .add(items.new_stack(filler, 64).unwrap(), &items);
        }

        game.break_block();

        game.settle();
        assert!(
            !game
                .world()
                .is_solid_at(block[0], block[1], block[2], game.terrain()),
            "the block breaks even when the drop has nowhere to go"
        );
    }

    #[test]
    fn number_keys_select_hotbar_slots_on_press_only() {
        let mut game = Game::new();
        assert!(game.key_input(KeyCode::Digit4, true));
        game.settle();
        assert_eq!(game.host_player_mut().inventory.selected_slot(), 3);

        // Releasing must not reselect -- otherwise every key-up would snap the
        // selection back to whichever number was let go of last.
        game.key_input(KeyCode::Digit1, true);
        game.key_input(KeyCode::Digit4, false);
        game.settle();
        assert_eq!(game.host_player_mut().inventory.selected_slot(), 0);
    }

    /// Place a bench right where the player is looking, and aim at it.
    fn game_facing_a_bench() -> (Game, [i32; 3]) {
        let (mut game, ground) = game_looking_at_ground();
        let bench = game
            .server_mut()
            .blocks_registry
            .as_ref()
            .unwrap()
            .id_of("cubara:crafting_bench")
            .expect("assets/blocks defines the bench");
        game.server_mut().set_block(ground, bench);
        game.settle();
        (game, ground)
    }

    #[test]
    fn right_clicking_a_bench_opens_the_three_by_three_grid() {
        let (mut game, _) = game_facing_a_bench();
        let items = game.server().items.as_ref().unwrap().clone();
        // Holding something placeable, to prove interaction wins over placing.
        game.host_player_mut().inventory.add(
            items
                .new_stack(items.id_of("cubara:stone").unwrap(), 5)
                .unwrap(),
            &items,
        );
        game.select_hotbar(0);
        game.settle();
        let before = game.world().edit_count();

        game.place_block();
        game.settle();
        assert_eq!(game.world().edit_count(), before, "the world is unchanged");
        assert!(game.inventory_open(), "the screen opened");
        assert_eq!(game.host_player_mut().crafting.width(), 3, "at bench size");
    }

    #[test]
    fn right_clicking_anything_else_still_places() {
        let (mut game, _) = game_looking_at_ground();
        let items = game.server().items.as_ref().unwrap().clone();
        game.host_player_mut().inventory.add(
            items
                .new_stack(items.id_of("cubara:stone").unwrap(), 5)
                .unwrap(),
            &items,
        );
        game.select_hotbar(0);
        game.settle();
        game.place_block();
        game.settle();
        assert!(!game.inventory_open(), "and no screen opened");
    }

    /// Put one `item` into grid `cell`, the way a player would: pick it up
    /// from a scratch inventory, then put it down. Going through `click`
    /// rather than reaching into the cells keeps these tests honest about the
    /// path the real game takes.
    fn load_cell(game: &mut Game, cell: usize, item: cubara_voxel::ItemId, count: u8) {
        let items = game.server().items.as_ref().unwrap().clone();
        let book = game.server().recipes.as_ref().unwrap().clone();
        let mut scratch = cubara_sim::Inventory::new();
        scratch.add(items.new_stack(item, count).unwrap(), &items);
        let mut c = game.host_player_mut().crafting;
        c.click(
            cubara_sim::SlotRef::Inventory(0),
            false,
            &mut scratch,
            &items,
            &book,
        );
        c.click(
            cubara_sim::SlotRef::Grid(cell),
            false,
            &mut scratch,
            &items,
            &book,
        );
        game.host_player_mut().crafting = c;
    }

    #[test]
    fn closing_a_bench_returns_its_outer_cells_and_narrows() {
        // Cell 8 is the bottom-right of a 3x3 -- unreachable at width 2.
        // Narrowing must not strand it. `Crafting::close` empties all nine
        // cells regardless of width deliberately, and this is the test that
        // says why that mattered.
        let (mut game, _) = game_facing_a_bench();
        game.place_block();
        game.settle();
        assert_eq!(game.host_player_mut().crafting.width(), 3);

        let stone = game
            .server_mut()
            .items
            .as_ref()
            .unwrap()
            .id_of("cubara:stone")
            .unwrap();
        load_cell(&mut game, 8, stone, 4);
        assert!(
            game.host_player_mut().crafting.cell(8).is_some(),
            "cell 8 is loaded"
        );

        game.toggle_inventory();

        game.settle();
        assert!(!game.inventory_open(), "it closed");
        assert_eq!(game.host_player_mut().crafting.width(), 2, "and narrowed");
        assert!(
            game.host_player_mut().crafting.cell(8).is_none(),
            "the outer cell was emptied, not stranded"
        );
        assert!(
            game.host_player_mut()
                .inventory
                .slots()
                .flatten()
                .any(|s| s.item() == stone),
            "and its contents came back to the inventory"
        );
    }

    #[test]
    fn a_wooden_pick_can_be_crafted_at_a_bench() {
        // The 3x3 recipe that is unreachable without this issue -- and the
        // first rung of the ladder that needs a bench at all.
        let (mut game, _) = game_facing_a_bench();
        game.place_block();
        game.settle();
        let (plank, stick) = {
            let items = game.server().items.as_ref().unwrap().clone();
            (
                items.id_of("cubara:plank").unwrap(),
                items.id_of("cubara:stick").unwrap(),
            )
        };
        // PPP / .S. / .S.
        for (cell, item) in [(0, plank), (1, plank), (2, plank), (4, stick), (7, stick)] {
            load_cell(&mut game, cell, item, 1);
        }

        let items = game.server().items.as_ref().unwrap().clone();
        let book = game.server().recipes.as_ref().unwrap().clone();
        let made = game
            .host_player()
            .crafting
            .result(&book, &items)
            .expect("the grid makes something");
        assert_eq!(
            items.name_of(made.item()),
            Some("cubara:wooden_pick"),
            "a bench makes the wooden pick"
        );
    }

    #[test]
    fn every_shipped_block_drops_an_item_that_exists() {
        // A block file that says nothing drops the item of its own name
        // (PHASE2_ARCHITECTURE.md 4.1), and one with a `drops:` the item it
        // names. A name without an item file silently drops nothing: not a
        // crash, not a warning, and not visible until someone mines it and
        // wonders why their inventory is empty -- which is exactly how this was
        // found: three of the three blocks the world is made of had no items.
        // `Nothing`, written out, is meant (leaves, water).
        use cubara_voxel::DropRule;
        let registry = cubara_render::load_registry();
        let items = load_item_registry();

        let missing: Vec<(&str, String)> = registry
            .ids()
            .filter(|&id| id != BlockId::AIR)
            .filter_map(|id| {
                let name = registry.name_of(id)?;
                let item = match registry.drops(id) {
                    DropRule::Nothing => return None,
                    DropRule::SameName => name.to_string(),
                    DropRule::Item(d) => d.item,
                    DropRule::Chance { item, .. } => item.item,
                };
                items.id_of(&item).is_none().then_some((name, item))
            })
            .collect();

        assert!(
            missing.is_empty(),
            "these blocks name an item that does not exist, so they would drop \
             nothing when broken -- add assets/items/<name>.ron, or a `drops:` \
             to the block: {missing:?}"
        );
    }

    #[test]
    fn key_input_reports_whether_the_key_was_mapped() {
        let mut game = Game::new();
        assert!(game.key_input(KeyCode::KeyW, true));
        assert!(
            game.key_input(KeyCode::F4, true),
            "the Spectator toggle key"
        );
        assert!(!game.key_input(KeyCode::KeyP, true), "unmapped key");
    }

    #[test]
    fn f4_enters_spectator_on_a_single_press() {
        let mut game = Game::new();
        assert!(
            !game.host_player_mut().is_spectating(),
            "walking is the default mode"
        );
        game.key_input(KeyCode::F4, true);
        game.advance(TICK_DT);
        assert!(game.host_player_mut().is_spectating());
    }

    #[test]
    fn f4_edge_is_consumed_once_not_once_per_catchup_tick() {
        // A single key press must flip the mode exactly once, even when it
        // lands in a frame whose accumulator backlog forces several ticks to
        // run in one `advance` call -- reusing the same `InputFrame` across a
        // catch-up burst is correct for held movement, but a button edge
        // reapplied on every one of those ticks would flip the mode back and
        // forth instead of once. Two ticks makes a naive double-application
        // observable: it would leave the mode back at `false`.
        let mut game = Game::new();
        game.key_input(KeyCode::F4, true);
        game.advance(2.0 * TICK_DT);
        assert_eq!(game.server().sim.tick, 2);
        assert!(
            game.host_player_mut().is_spectating(),
            "one press should flip the mode once (false -> true), not twice (-> false)"
        );
    }

    #[test]
    fn advance_by_exactly_one_tick_worth_of_time_runs_one_tick() {
        let mut game = Game::new();
        assert_eq!(game.server().sim.tick, 0);
        game.advance(TICK_DT);
        assert_eq!(game.server().sim.tick, 1);
    }

    #[test]
    fn sub_tick_dt_does_not_run_a_tick_yet() {
        let mut game = Game::new();
        game.advance(TICK_DT * 0.5);
        assert_eq!(
            game.server().sim.tick,
            0,
            "half a tick's worth of time isn't a tick"
        );
        game.advance(TICK_DT * 0.5);
        assert_eq!(game.server().sim.tick, 1, "the other half completes it");
    }

    #[test]
    fn mouse_look_across_sub_tick_frames_is_not_dropped() {
        // The reported "can't look around on a fast machine" bug. The renderer
        // runs uncapped, so at high FPS most frames are shorter than one 60 Hz
        // tick and run zero ticks. Mouse motion arriving on those frames must
        // accumulate until a tick consumes it -- not be sampled and discarded
        // frame by frame, which dropped nearly all of it on a fast GPU.
        let mut spread = Game::new();
        for _ in 0..5 {
            spread.mouse_look(100.0, 0.0);
            spread.advance(TICK_DT * 0.1); // sub-tick: no tick runs yet
        }
        assert_eq!(
            spread.server().sim.tick,
            0,
            "5 * 0.1 tick < one tick: nothing simulated"
        );
        spread.advance(TICK_DT); // now cross the threshold -> exactly one tick
        assert_eq!(spread.server().sim.tick, 1);

        // The same 500 px of motion delivered in a single tick-sized frame.
        let mut once = Game::new();
        once.mouse_look(500.0, 0.0);
        once.advance(TICK_DT);
        assert_eq!(once.server().sim.tick, 1);

        assert_eq!(
            spread.host_player().look_dir(),
            once.host_player().look_dir(),
            "mouse motion spread over sub-tick frames must turn the player by \
             the same total as the same motion in one frame -- none dropped"
        );
    }

    #[test]
    fn a_multi_tick_catch_up_burst_applies_mouse_look_only_once() {
        // The opposite failure: `look_delta` is a one-shot accumulated total,
        // not a held state like `move_axes`. Reusing the unmodified frame across
        // every tick of a catch-up burst would multiply one frame's mouse motion
        // by however many ticks ran -- sporadic, inconsistent-feeling turns.
        let mut single = Game::new();
        single.mouse_look(1000.0, 0.0);
        single.advance(TICK_DT); // exactly one tick

        let mut burst = Game::new();
        burst.mouse_look(1000.0, 0.0);
        burst.advance(3.0 * TICK_DT); // three ticks in one catch-up burst

        assert_eq!(single.server().sim.tick, 1);
        assert_eq!(burst.server().sim.tick, 3);
        assert_eq!(
            single.host_player().look_dir(),
            burst.host_player().look_dir(),
            "the same single mouse-look delta must turn the player by the same \
             amount regardless of how many ticks ran in the same `advance` call"
        );
    }

    #[test]
    fn a_huge_dt_is_capped_not_caught_up_in_one_frame() {
        let mut game = Game::new();
        game.advance(1000.0 * TICK_DT); // a 1000-tick backlog in one call
        assert_eq!(
            game.server().sim.tick,
            MAX_TICKS_PER_FRAME as u64,
            "capped at MAX_TICKS_PER_FRAME, not fully caught up"
        );
        assert_eq!(
            game.accumulator, 0.0,
            "the leftover backlog is dropped, not carried into the next frame"
        );
    }

    #[test]
    fn frame_rate_independent_movement_reaches_the_same_state() {
        // The property Rule 1 exists for: the same input, driven by wildly
        // different frame timings that sum to the same elapsed time, must land
        // on identical sim state -- not "close", identical. 1000 ticks, per the
        // issue's own "Done when" (#57).
        let mut steady = Game::new();
        let mut jittery = Game::new();
        steady.key_input(KeyCode::KeyW, true);
        jittery.key_input(KeyCode::KeyW, true);

        let total_ticks = 1000u64;
        let total_time = total_ticks as f64 * TICK_DT as f64;

        // 1000 frames of exactly one tick's worth of time each.
        for _ in 0..total_ticks {
            steady.advance(TICK_DT);
        }

        // The same total time, spread over wildly uneven frame deltas -- some
        // under a tick, some several ticks at once (forcing the catch-up loop),
        // in `f64` so the *test's own* bookkeeping isn't what introduces drift
        // (`Game::advance`'s internal accumulator is `f64` for the same reason).
        let mut elapsed = 0.0f64;
        let deltas: [f64; 5] = [0.1, 3.7, 0.02, 1.0, 0.5].map(|m| m * TICK_DT as f64);
        let mut i = 0;
        while elapsed < total_time {
            let remaining = total_time - elapsed;
            let dt = deltas[i % deltas.len()].min(remaining);
            jittery.advance(dt as f32);
            elapsed += dt;
            i += 1;
        }

        assert_eq!(steady.server().sim.tick, jittery.server().sim.tick);
        assert_eq!(steady.host_player(), jittery.host_player());
    }

    /// Put `block` directly in front of the player and aim at it, so a test can
    /// choose which material it breaks rather than taking whatever terrain is
    /// underfoot. Returns the position it was placed at.
    fn stand_over(game: &mut Game, block_name: &str) -> [i32; 3] {
        let id = game
            .server_mut()
            .blocks_registry
            .as_ref()
            .unwrap()
            .id_of(block_name)
            .unwrap_or_else(|| panic!("no block {block_name}"));
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        let b = ground.block;
        game.server_mut().set_block(b, id);
        // Drain it, so the setup's own edit is not mistaken for the first thing
        // the test does. A client only ever learns about a world through these.
        game.settle();
        b
    }

    /// Put the furnace at `pos` into a known state **through the server**, so
    /// the client's replica is told about it.
    ///
    /// Reaching into `game.server().world` directly is the shortcut a real client
    /// does not have (§8.2), so a test does not get it either -- a test that
    /// took it would be setting up a world the client never sees, and would
    /// then fail for a reason unrelated to what it asserts.
    fn edit_furnace(game: &mut Game, pos: [i32; 3], f: impl FnOnce(&mut cubara_world::Furnace)) {
        let mut furnace = game
            .server_mut()
            .world
            .furnace_at(pos)
            .copied()
            .unwrap_or_default();
        f(&mut furnace);
        game.server_mut().set_furnace(pos, furnace);
        game.settle();
    }

    /// Give the player `item` in the selected hotbar slot.
    fn hold(game: &mut Game, item: &str) {
        let items = game.server().items.as_ref().unwrap().clone();
        let id = items
            .id_of(item)
            .unwrap_or_else(|| panic!("no item {item}"));
        let stack = items.new_stack(id, 1).expect("a stack of one");
        let slot = game.host_player_mut().inventory.selected_slot() as usize;
        game.host_player_mut().inventory.set_slot(slot, Some(stack));
        // Let the client hear about it. Poking the host's inventory directly is
        // a test shortcut past the wire; without this the change would arrive on
        // the first measured tick and be mistaken for whatever that tick did.
        game.settle();
    }

    fn count_of(game: &Game, item: &str) -> u8 {
        let items = game.server().items.as_ref().unwrap().clone();
        let Some(id) = items.id_of(item) else {
            return 0;
        };
        (0..cubara_sim::SLOT_COUNT)
            .filter_map(|i| game.host_player().inventory.slot(i))
            .filter(|s| s.item() == id)
            .map(|s| s.count())
            .sum()
    }

    #[test]
    fn a_tool_below_the_required_tier_breaks_the_block_but_yields_nothing() {
        // §4's rule, and the reason it was chosen over refusing to break: the
        // block goes, the drop does not. Iron ore needs tier 2; a wooden pick
        // is tier 1.
        let (mut game, _) = game_looking_at_ground();
        let b = stand_over(&mut game, "cubara:iron_ore");
        hold(&mut game, "cubara:wooden_pick");

        game.break_block();

        game.settle();
        assert!(
            !game.world().is_solid_at(b[0], b[1], b[2], game.terrain()),
            "the block still breaks"
        );
        assert_eq!(count_of(&game, "cubara:raw_iron"), 0, "but yields nothing");
    }

    #[test]
    fn the_required_tier_yields_the_declared_drop_not_the_block() {
        // The other half: a stone pick is tier 2, so iron ore yields
        // `cubara:raw_iron` -- the declared drop, and *not* an item named after
        // the block, which is what the pre-2.4a policy would have given.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:iron_ore");
        hold(&mut game, "cubara:stone_pick");

        game.break_block();

        game.settle();
        assert_eq!(count_of(&game, "cubara:raw_iron"), 1);
        assert_eq!(count_of(&game, "cubara:iron_ore"), 0);
    }

    #[test]
    fn stone_yields_cobble() {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:wooden_pick");

        game.break_block();

        game.settle();
        assert_eq!(count_of(&game, "cubara:cobble"), 1);
        assert_eq!(count_of(&game, "cubara:stone"), 0);
    }

    #[test]
    fn stone_by_hand_yields_nothing() {
        // requires_tier 1, and the empty hand is tier 0.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");

        game.break_block();

        game.settle();
        assert_eq!(count_of(&game, "cubara:cobble"), 0);
    }

    #[test]
    fn leaves_yield_nothing_whatever_is_held() {
        // `drops: Nothing` ignores the tool entirely -- an iron pick is tier 3
        // and still gets no leaves.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:oak_leaves");
        hold(&mut game, "cubara:iron_pick");

        game.break_block();

        game.settle();
        assert_eq!(count_of(&game, "cubara:oak_leaves"), 0);
    }

    #[test]
    fn a_successful_break_costs_one_durability() {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        let before = match game
            .host_player_mut()
            .inventory
            .selected_stack()
            .unwrap()
            .state()
        {
            ItemState::Durability { remaining } => remaining,
            other => panic!("a pick should carry durability, got {other:?}"),
        };

        game.break_block();

        game.settle();
        let after = match game
            .host_player_mut()
            .inventory
            .selected_stack()
            .unwrap()
            .state()
        {
            ItemState::Durability { remaining } => remaining,
            other => panic!("still a pick, got {other:?}"),
        };
        assert_eq!(after, before - 1);
    }

    #[test]
    fn a_failed_tier_break_costs_no_durability() {
        // §4: you are not punished twice for the same mistake.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:iron_ore");
        hold(&mut game, "cubara:wooden_pick");
        let before = match game
            .host_player_mut()
            .inventory
            .selected_stack()
            .unwrap()
            .state()
        {
            ItemState::Durability { remaining } => remaining,
            other => panic!("a pick should carry durability, got {other:?}"),
        };

        game.break_block();

        game.settle();
        let after = match game
            .host_player_mut()
            .inventory
            .selected_stack()
            .unwrap()
            .state()
        {
            ItemState::Durability { remaining } => remaining,
            other => panic!("still a pick, got {other:?}"),
        };
        assert_eq!(after, before, "the wasted swing cost nothing");
    }

    #[test]
    fn a_tool_at_zero_durability_leaves_the_slot() {
        let (mut game, _) = game_looking_at_ground();
        let items = game.server().items.as_ref().unwrap().clone();
        let pick = items.id_of("cubara:stone_pick").unwrap();
        let nearly_dead = ItemStack::new(
            pick,
            1,
            ItemState::Durability { remaining: 1 },
            items.max_stack(pick),
        )
        .expect("a worn pick");
        let slot = game.host_player_mut().inventory.selected_slot() as usize;
        game.host_player_mut()
            .inventory
            .set_slot(slot, Some(nearly_dead));
        stand_over(&mut game, "cubara:stone");

        game.break_block();

        game.settle();
        assert!(
            game.host_player_mut().inventory.slot(slot).is_none(),
            "the spent tool is gone"
        );
        assert_eq!(
            count_of(&game, "cubara:cobble"),
            1,
            "the last break counted"
        );
    }

    #[test]
    fn breaking_bare_handed_is_not_an_error() {
        // Nothing to wear, and the hand is tier 0 -- soil requires nothing, so
        // this still yields.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:soil");

        game.break_block();

        game.settle();
        assert_eq!(count_of(&game, "cubara:soil"), 1);
    }

    /// Aim at `block_name` placed underfoot and hold the break button, then run
    /// `ticks` sim ticks. Returns how many ticks it took to break, or `None` if
    /// it had not broken by then.
    fn mine_for(game: &mut Game, ticks: u32) -> Option<u32> {
        game.set_breaking(true);
        for t in 1..=ticks {
            let dirty = game.advance(TICK_DT);
            if !dirty.is_empty() {
                return Some(t);
            }
        }
        None
    }

    #[test]
    fn mining_takes_ceil_hardness_over_speed_ticks() {
        // §4.3's formula, on the real assets — with the numbers **read** rather
        // than written down. The formula is what this test is about; stone's
        // hardness is tuning, and a test that hard-codes it fails every time
        // somebody adjusts how long digging feels, which teaches people to
        // edit tests when they change balance. That is a habit worth not
        // starting.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");

        let hardness = registry_hardness(&game, "cubara:stone");
        let speed = item_speed(&game, "cubara:stone_pick");
        let expected = hardness.div_ceil(speed);

        assert!(expected > 1, "a one-tick block would not test the formula");
        assert_eq!(mine_for(&mut game, expected * 3), Some(expected));
    }

    /// A block's hardness, from the loaded registry.
    fn registry_hardness(game: &Game, name: &str) -> u32 {
        let blocks = game.assets.as_ref().expect("assets").blocks.clone();
        let id = blocks.id_of(name).expect("a known block");
        blocks.hardness(id).expect("a breakable block")
    }

    /// An item's mining speed, from the loaded registry.
    fn item_speed(game: &Game, name: &str) -> u32 {
        let items = &game.assets.as_ref().expect("assets").items;
        items.speed(items.id_of(name).expect("a known item"))
    }

    #[test]
    fn a_faster_tool_breaks_the_same_block_in_fewer_ticks() {
        // The whole point of the block: the tool changes the time, not just
        // whether you get a drop. Expected times are derived from the registry
        // for the same reason as above.
        let tools = [
            None,
            Some("cubara:wooden_pick"),
            Some("cubara:stone_pick"),
            Some("cubara:iron_pick"),
        ];

        let mut previous: Option<u32> = None;
        for tool in tools {
            let (mut game, _) = game_looking_at_ground();
            stand_over(&mut game, "cubara:stone");
            let speed = match tool {
                Some(name) => {
                    hold(&mut game, name);
                    item_speed(&game, name)
                }
                None => 1,
            };
            let hardness = registry_hardness(&game, "cubara:stone");
            let expected = hardness.div_ceil(speed);

            assert_eq!(
                mine_for(&mut game, expected * 3),
                Some(expected),
                "{tool:?} should take ceil({hardness}/{speed}) ticks"
            );
            if let Some(slower) = previous {
                assert!(
                    expected <= slower,
                    "{tool:?} is not faster than the tool before it"
                );
            }
            previous = Some(expected);
        }
        assert!(
            previous.expect("at least one tool")
                < registry_hardness(&game_looking_at_ground().0, "cubara:stone"),
            "the best tool is no faster than a bare hand, so nothing is being tested"
        );
    }

    #[test]
    fn releasing_the_button_abandons_progress() {
        // §4.3: abandoned, not banked. Most of a break, then let go -- starting
        // again must cost the whole thing, not the remainder.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        let full = break_ticks(&game, "cubara:stone", "cubara:stone_pick");

        game.set_breaking(true);
        for _ in 0..(full - 2) {
            assert!(game.advance(TICK_DT).is_empty());
        }
        game.set_breaking(false);
        game.advance(TICK_DT);

        assert_eq!(
            mine_for(&mut game, full * 3),
            Some(full),
            "restarted from zero"
        );
    }

    /// How many ticks `block` takes with `tool`, from the registries.
    ///
    /// Derived rather than written down: these numbers are *tuning*, and a test
    /// that hard-codes them fails whenever somebody adjusts how long digging
    /// feels -- which teaches people to edit tests when they change balance.
    fn break_ticks(game: &Game, block: &str, tool: &str) -> u32 {
        registry_hardness(game, block).div_ceil(item_speed(game, tool))
    }

    #[test]
    fn switching_tools_abandons_progress() {
        // The stored break is keyed by tool as well as position.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:wooden_pick");

        game.set_breaking(true);
        for _ in 0..10 {
            assert!(game.advance(TICK_DT).is_empty(), "wooden pick needs 15");
        }
        hold(&mut game, "cubara:stone_pick");

        // A fresh start at the new tool's own cost, not the remainder that
        // would be left if the wooden pick's progress had carried over.
        let fresh = break_ticks(&game, "cubara:stone", "cubara:stone_pick");
        assert_eq!(mine_for(&mut game, fresh * 3), Some(fresh));
    }

    #[test]
    fn a_timed_break_applies_the_same_drop_rules_as_an_instant_one() {
        // `break_at` is shared, so 2.4a's tier gate still holds: iron ore
        // needs tier 2, and a wooden pick mines it (slowly) for nothing.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:iron_ore");
        hold(&mut game, "cubara:wooden_pick");

        let slow = break_ticks(&game, "cubara:iron_ore", "cubara:wooden_pick");
        assert_eq!(mine_for(&mut game, slow * 3), Some(slow));
        assert_eq!(count_of(&game, "cubara:raw_iron"), 0, "tier too low");

        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:iron_ore");
        hold(&mut game, "cubara:stone_pick");
        let quick = break_ticks(&game, "cubara:iron_ore", "cubara:stone_pick");
        assert!(quick < slow, "the better tool should be faster");
        assert_eq!(mine_for(&mut game, quick * 3), Some(quick));
        assert_eq!(count_of(&game, "cubara:raw_iron"), 1);
    }

    #[test]
    fn cracks_are_on_the_block_being_dug_and_grow_until_it_breaks() {
        let (mut game, _) = game_looking_at_ground();
        let dug = stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        assert_eq!(game.cracking(), None, "not digging");

        let total = break_ticks(&game, "cubara:stone", "cubara:stone_pick");
        game.set_breaking(true);
        game.advance(TICK_DT);
        let (block, first) = game.cracking().expect("digging");
        assert_eq!(block, dug, "cracks on a different block from the one dug");
        for _ in 1..(total - 1) {
            game.advance(TICK_DT);
        }
        let (_, later) = game.cracking().expect("still digging");
        assert!(later > first, "{later} did not grow past {first}");
        game.advance(TICK_DT);
        assert_eq!(game.cracking(), None, "broken, so nothing left to crack");
    }

    #[test]
    fn mining_progress_reports_a_fraction_that_climbs_to_the_break() {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        assert_eq!(game.mining_progress(), None, "nothing started yet");

        // Every tick but the last, so the count comes from the registry rather
        // than from how long digging happened to take when this was written.
        let total = break_ticks(&game, "cubara:stone", "cubara:stone_pick");
        game.set_breaking(true);
        let mut last = 0.0;
        for _ in 0..(total - 1) {
            game.advance(TICK_DT);
            let p = game.mining_progress().expect("a break is in progress");
            assert!(p > last, "progress must climb: {p} after {last}");
            assert!(p < 1.0, "not finished yet: {p}");
            last = p;
        }
        game.advance(TICK_DT);
        assert_eq!(game.mining_progress(), None, "finished, so nothing pending");
    }

    #[test]
    fn mining_is_tick_identical_across_two_runs() {
        // Rule 1: same inputs, same tick, same result. Two independent games
        // driven identically must break on the same tick.
        let run = || {
            let (mut game, _) = game_looking_at_ground();
            stand_over(&mut game, "cubara:iron_ore");
            hold(&mut game, "cubara:stone_pick");
            mine_for(&mut game, 40)
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn one_frame_of_several_ticks_advances_mining_by_all_of_them() {
        // A catch-up burst is N ticks of progress, unlike `jump`, which is a
        // one-shot. That difference is deliberate (see `InputFrame::breaking`).
        //
        // Asserted as **progress made**, not as a block finishing. The first
        // version needed a block breakable inside one five-tick frame, which
        // tied it to how long digging happens to take -- and it duly broke the
        // day those times were tuned. What the burst does is add five ticks of
        // work; whether that finishes anything is a different question, asked
        // by `a_frame_longer_than_the_catch_up_cap_still_only_mines_the_cap`.
        // Two identical games: one given a frame worth a single tick, the
        // other a frame worth five.
        let mut one_tick = mining_stone_with_an_iron_pick();
        let mut five_ticks = mining_stone_with_an_iron_pick();

        one_tick.advance(TICK_DT);
        let after_one = one_tick.mining_progress().expect("a break in progress");
        // 5.5 rather than exactly 5.0: `TICK_DT * 5.0` in `f32` can land a
        // hair under five ticks' worth once widened to the `f64` accumulator.
        // The surplus stays in the accumulator; the cap still limits it to five.
        five_ticks.advance(TICK_DT * 5.5);
        let after_five = five_ticks.mining_progress().expect("a break in progress");

        assert!(
            after_five > after_one * 3.0,
            "five ticks in one frame advanced mining by {after_five}, barely \
             more than one tick's {after_one} -- the burst is not being applied"
        );
    }

    /// A game standing on stone, holding an iron pick, button already down.
    fn mining_stone_with_an_iron_pick() -> Game {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:iron_pick");
        game.set_breaking(true);
        game
    }

    #[test]
    fn a_frame_longer_than_the_catch_up_cap_still_only_mines_the_cap() {
        // The spiral-of-death guard applies to mining too: a frame worth 20
        // ticks runs five, so a break needing eight is not finished by it.
        // Mining must not be a way to smuggle progress past the cap.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        game.set_breaking(true);

        assert!(
            game.advance(TICK_DT * 20.0).is_empty(),
            "capped at five ticks, and stone at speed 4 needs eight"
        );
    }

    /// Place a furnace at the block the player is looking at and open it.
    fn open_a_furnace(game: &mut Game) -> [i32; 3] {
        let pos = stand_over(game, "cubara:furnace");
        game.server_mut().add_furnace(pos);
        game.settle();
        game.open_furnace = Some(pos);
        game.inventory_open = true;
        pos
    }

    fn item(game: &Game, name: &str) -> cubara_voxel::ItemId {
        game.server()
            .items
            .as_ref()
            .unwrap()
            .id_of(name)
            .expect(name)
    }

    #[test]
    fn right_clicking_a_furnace_opens_its_screen() {
        // And it reads `Interact` off the registry rather than comparing names,
        // which is what block 2.4c generalised.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:furnace");

        assert!(game.interact(), "the furnace is interactive");
        assert!(game.inventory_open());
        assert!(
            game.open_furnace().is_some(),
            "a furnace screen, not a bench"
        );
    }

    #[test]
    fn a_bench_still_opens_the_three_by_three_grid() {
        // The same registry lookup must keep the bench working -- Rule 5's
        // "one implementation" cuts both ways.
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:crafting_bench");

        assert!(game.interact());
        assert!(game.inventory_open());
        assert!(game.open_furnace().is_none(), "a bench, not a furnace");
        assert_eq!(game.host_player_mut().crafting.width(), 3);
    }

    #[test]
    fn a_furnace_smelts_raw_iron_into_an_ingot_over_ticks() {
        // The last rung of REQUIREMENTS #5: ore you mined becomes metal you can
        // craft with, checked end to end rather than trusting the unit tests.
        // (A log burns 800 ticks now, so one would do; four is not the point.)
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let log = item(&game, "cubara:oak_log");
        edit_furnace(&mut game, pos, |f| {
            f.input = Some((raw, 1));
            f.fuel = Some((log, 4));
        });

        for _ in 0..210 {
            game.advance(TICK_DT);
        }

        let f = game.open_furnace().expect("still open");
        assert_eq!(
            f.output,
            Some((item(&game, "cubara:iron_ingot"), 1)),
            "one ingot"
        );
        assert_eq!(f.input, None, "the raw iron was consumed");
    }

    #[test]
    fn furnace_gauges_report_burn_left_and_progress_made() {
        let (mut game, _) = game_looking_at_ground();
        assert_eq!(game.furnace_gauges(), None, "no furnace open");
        let pos = open_a_furnace(&mut game);
        let idle = game.furnace_gauges().expect("a furnace is open");
        assert_eq!((idle.burn, idle.progress), (0.0, 0.0), "empty, so not lit");
        let raw = item(&game, "cubara:raw_iron");
        let plank = item(&game, "cubara:plank");
        edit_furnace(&mut game, pos, |f| {
            f.input = Some((raw, 2));
            f.fuel = Some((plank, 3));
        });

        // A quarter of a plank's burn and of the recipe: 50 of 200 ticks.
        // `edit_furnace` settles, which is the first of them.
        for _ in 0..49 {
            game.advance(TICK_DT);
        }
        let g = game.furnace_gauges().unwrap();
        assert!((g.progress - 0.25).abs() < 0.011, "progress {}", g.progress);
        assert!((g.burn - 0.75).abs() < 0.011, "burn {}", g.burn);
    }

    /// The owner's tuning: one plank smelts one ingot. It was ten, and a player
    /// who put a few planks in saw nothing come out.
    #[test]
    fn one_plank_smelts_one_ingot() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let plank = item(&game, "cubara:plank");
        edit_furnace(&mut game, pos, |f| {
            f.input = Some((raw, 2));
            f.fuel = Some((plank, 1));
        });
        for _ in 0..450 {
            game.advance(TICK_DT);
        }
        let f = game.open_furnace().unwrap();
        assert_eq!(f.output.map(|o| o.1), Some(1), "one plank, one ingot");
        assert_eq!(f.input, Some((raw, 1)), "and not a second one");
    }

    /// Mined stone comes up as cobble, and cobble goes back down as a block.
    #[test]
    fn cobble_can_be_placed() {
        let (mut game, ground) = game_looking_at_ground();
        hold(&mut game, "cubara:cobble");
        hover_clear_of_the_ground(&mut game);
        game.place_block();
        game.settle();
        let registry = game.server().blocks_registry.clone().unwrap();
        let terrain = game.terrain();
        let above = [ground[0], ground[1] + 1, ground[2]];
        let placed = game.world().block_at(above[0], above[1], above[2], terrain);
        assert_eq!(registry.name_of(placed), Some("cubara:cobble"));
        assert_eq!(count_of(&game, "cubara:cobble"), 0, "the held one was used");
    }

    /// The owner asked for items to have pictures. Every shipped item does --
    /// a new item without art fails here rather than quietly showing a swatch.
    #[test]
    fn every_shipped_item_has_an_icon() {
        let game = game_with_assets();
        let items = &game.assets.as_ref().unwrap().items;
        let missing: Vec<&str> = items
            .ids()
            // Id 0 is "no item", which is never in a slot to be drawn.
            .filter(|&id| id.0 != 0)
            .filter(|&id| game.icon_of(id).is_none())
            .filter_map(|id| items.name_of(id))
            .collect();
        assert!(missing.is_empty(), "items with no icon: {missing:?}");
    }

    #[test]
    fn an_item_shows_its_own_art_before_its_blocks_and_a_block_item_its_side() {
        let game = game_with_assets();
        let assets = game.assets.as_ref().unwrap();
        let tile = |name: &str| {
            let id = assets.items.id_of(name).unwrap();
            let index = game.icon_of(id).expect("an icon") as usize;
            assets.icons[index].clone().unwrap()
        };
        assert_eq!(
            tile("cubara:stick"),
            cubara_render::load_icon("item_stick").unwrap()
        );
        assert_eq!(
            tile("cubara:grass"),
            cubara_render::load_icon("grass_side").unwrap(),
            "grass by its side, not its top or bottom"
        );
        // Two different items get two different tiles: an index off by one
        // would hand the stick the pick's picture.
        assert_ne!(tile("cubara:stick"), tile("cubara:wooden_pick"));
    }

    #[test]
    fn a_hotbar_slot_carries_the_icon_of_what_is_in_it() {
        let mut game = game_with_assets();
        hold(&mut game, "cubara:iron_ingot");
        let slots = game.hotbar_slots().unwrap();
        let held = game.selected_hotbar_slot() as usize;
        let id = item(&game, "cubara:iron_ingot");
        assert_eq!(slots[held].unwrap().icon, Some(id.0 as u32));
    }

    #[test]
    fn an_item_id_reads_as_capitalised_words() {
        assert_eq!(display_name("cubara:wooden_pick"), "Wooden Pick");
        assert_eq!(display_name("cubara:stick"), "Stick");
        assert_eq!(display_name("iron_ingot"), "Iron Ingot", "no namespace");
    }

    /// Where on a 1280x720 screen the centre of `kind`/`index` is.
    fn slot_centre(panel: &InventoryPanel, kind: PanelSlotKind, index: usize) -> (f32, f32) {
        let s = panel
            .slots()
            .iter()
            .find(|s| s.kind == kind && s.index == index)
            .unwrap_or_else(|| panic!("no {kind:?} {index}"));
        (s.x + s.size / 2.0, s.y + s.size / 2.0)
    }

    #[test]
    fn hovering_a_slot_names_what_is_in_it_and_nothing_else() {
        let mut game = game_with_assets();
        let items = game.server().items.as_ref().unwrap().clone();
        let stick = items.new_stack(item(&game, "cubara:stick"), 3).unwrap();
        let plank = items.new_stack(item(&game, "cubara:plank"), 2).unwrap();
        game.host_player_mut().inventory.set_slot(4, Some(stick));
        game.host_player_mut().inventory.set_slot(5, Some(plank));
        game.settle();
        game.toggle_inventory();

        let (w, h) = (1280, 720);
        let panel = InventoryPanel::layout(w, h, 2);
        let at = |kind, index| slot_centre(&panel, kind, index);
        let name = |g: &Game, (x, y): (f32, f32)| g.hovered_item_name(x, y, w, h);

        // Two different items side by side, so naming the neighbour is visible.
        assert_eq!(
            name(&game, at(PanelSlotKind::Inventory, 4)).as_deref(),
            Some("Stick")
        );
        assert_eq!(
            name(&game, at(PanelSlotKind::Inventory, 5)).as_deref(),
            Some("Plank")
        );
        assert_eq!(
            name(&game, at(PanelSlotKind::Inventory, 6)),
            None,
            "an empty slot"
        );
        assert_eq!(name(&game, (1.0, 1.0)), None, "open space");

        // Carrying something: the carried stack is where the label would be.
        game.click_panel(
            at(PanelSlotKind::Inventory, 4).0,
            at(PanelSlotKind::Inventory, 4).1,
            false,
            w,
            h,
        );
        assert_eq!(
            name(&game, at(PanelSlotKind::Inventory, 5)),
            None,
            "shown while carrying"
        );

        game.toggle_inventory();
        assert_eq!(
            name(&game, at(PanelSlotKind::Inventory, 5)),
            None,
            "shown with no screen"
        );
    }

    #[test]
    fn a_furnace_with_no_fuel_smelts_nothing() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        edit_furnace(&mut game, pos, |f| f.input = Some((raw, 1)));

        for _ in 0..400 {
            game.advance(TICK_DT);
        }

        let f = game.open_furnace().unwrap();
        assert_eq!(f.output, None);
        assert_eq!(f.input, Some((raw, 1)), "nothing consumed either");
    }

    /// **A click in a chest keeps what else it heard.** The click asks the
    /// server and listens at once, and on a socket other things have come in
    /// by then: another player's block, water that ran. Those chunks were
    /// dropped, and stayed drawn as they were until something changed there
    /// again.
    #[test]
    fn a_click_in_a_chest_keeps_the_chunks_it_heard_of() {
        let (mut game, block) = game_looking_at_ground();
        let who = game.me_id;
        let changed = game.server_mut().break_at_as(who, block);
        if let Some(host) = game.host.as_mut() {
            host.advance(1, &game.cfg);
        }
        assert!(game.stale.is_empty(), "nobody listened yet");
        game.click_chest([0, 0, 0], PanelSlotKind::Chest, 0, false);
        assert!(game.stale.contains(&changed), "{:?}", game.stale);
    }

    #[test]
    fn clicking_the_furnace_slots_puts_items_in_and_takes_them_out() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let stack = game
            .server_mut()
            .items
            .as_ref()
            .unwrap()
            .new_stack(raw, 3)
            .unwrap();
        game.host_player_mut().crafting.set_held(Some(stack));

        // Into the input slot.
        game.click_furnace(pos, PanelSlotKind::Grid, 0);
        game.settle();
        assert_eq!(
            game.open_furnace().unwrap().input,
            Some((raw, 3)),
            "the held stack went in"
        );
        assert!(
            game.host_player_mut().crafting.held().is_none(),
            "hand is empty"
        );

        // And back out.
        game.click_furnace(pos, PanelSlotKind::Grid, 0);
        game.settle();
        assert_eq!(game.open_furnace().unwrap().input, None);
        assert_eq!(
            game.host_player_mut().crafting.held().map(|s| s.count()),
            Some(3)
        );
    }

    #[test]
    fn the_output_slot_is_take_only() {
        // Putting something back into the output would let the next completed
        // smelt stack onto it, which is work out of nothing.
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let stack = game
            .server_mut()
            .items
            .as_ref()
            .unwrap()
            .new_stack(raw, 1)
            .unwrap();
        game.host_player_mut().crafting.set_held(Some(stack));

        game.click_furnace(pos, PanelSlotKind::Result, 0);

        game.settle();
        assert_eq!(game.open_furnace().unwrap().output, None, "nothing went in");
        assert!(
            game.host_player_mut().crafting.held().is_some(),
            "still held"
        );
    }

    #[test]
    fn breaking_a_furnace_takes_its_state_with_it() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        edit_furnace(&mut game, pos, |f| f.input = Some((raw, 5)));

        game.break_at(pos);

        assert!(game.world().furnace_at(pos).is_none(), "the entity is gone");
        assert!(!game.inventory_open(), "and its screen closed");
    }

    #[test]
    fn placing_a_furnace_gives_it_state_immediately() {
        // Not on first use: a furnace nobody opens must still tick, and the
        // world hash must cover it either way.
        let (mut game, _) = game_looking_at_ground();
        let furnace = game
            .server_mut()
            .blocks_registry
            .as_ref()
            .unwrap()
            .id_of("cubara:furnace")
            .unwrap();
        let items = game.server().items.as_ref().unwrap().clone();
        let id = items.id_of("cubara:furnace").unwrap();
        let stack = items.new_stack(id, 1).unwrap();
        let slot = game.host_player_mut().inventory.selected_slot() as usize;
        game.host_player_mut().inventory.set_slot(slot, Some(stack));

        hover_clear_of_the_ground(&mut game);
        game.place_block();
        game.settle();
        let _ = furnace;
        assert_eq!(
            game.world().block_entities().count(),
            1,
            "the placed furnace owns state"
        );
    }

    #[test]
    fn closing_a_furnace_screen_keeps_its_contents_in_the_block() {
        // Unlike a crafting grid, whose cells are emptied into the inventory on
        // close: a furnace's slots belong to the block, not to the screen.
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        edit_furnace(&mut game, pos, |f| f.input = Some((raw, 2)));

        game.toggle_inventory();

        game.settle();
        assert!(!game.inventory_open(), "closed");
        assert_eq!(
            game.world().furnace_at(pos).unwrap().input,
            Some((raw, 2)),
            "contents stayed in the furnace"
        );
    }

    #[test]
    fn a_drop_that_does_not_fit_falls_on_the_floor_instead_of_vanishing() {
        // Block 2.5's whole reason for existing. Before this, the item was
        // logged and destroyed.
        let (mut game, _) = game_looking_at_ground();
        let b = stand_over(&mut game, "cubara:soil");
        // Fill every slot with something that will not stack with soil.
        let raw = item(&game, "cubara:raw_iron");
        for i in 0..cubara_sim::SLOT_COUNT {
            let full = game
                .server_mut()
                .items
                .as_ref()
                .unwrap()
                .new_stack(raw, 64)
                .unwrap();
            game.host_player_mut().inventory.set_slot(i, Some(full));
        }

        game.break_at(b);

        assert_eq!(
            game.server().sim.entities.len(),
            1,
            "the drop is on the floor"
        );
        let (_, d) = game.server().sim.entities.sorted()[0];
        assert_eq!(
            game.server()
                .items
                .as_ref()
                .unwrap()
                .name_of(d.stack.item()),
            Some("cubara:soil")
        );
    }

    #[test]
    fn a_broken_furnace_spills_its_contents() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let log = item(&game, "cubara:oak_log");
        edit_furnace(&mut game, pos, |f| {
            f.input = Some((raw, 4));
            f.fuel = Some((log, 2));
        });

        game.break_at(pos);

        // Three would-be-lost stacks: input, fuel, and the furnace's own drop
        // goes to the inventory, so two entities plus whatever did not fit.
        assert!(
            game.server().sim.entities.len() >= 2,
            "input and fuel are on the floor, got {}",
            game.server().sim.entities.len()
        );
    }

    #[test]
    fn every_item_has_a_look_on_the_floor() {
        let (game, _) = game_looking_at_ground();
        let looks = game.floor_looks();
        let server = game.server();
        let items = server.items.as_ref().unwrap();
        let look = |name: &str| looks.looks[items.id_of(name).expect(name).0 as usize];
        assert!(items.ids().all(|id| looks.looks[id.0 as usize].is_some()));
        assert!(matches!(
            look("cubara:cobble"),
            Some(FloorLook::Cube(f)) if f == [f[0]; 6]
        ));
        let Some(FloorLook::Cube(grass)) = look("cubara:grass") else {
            panic!("a block is a cube");
        };
        assert_ne!(grass[0], grass[2], "its top is not its side");
        for flat in ["cubara:wooden_pick", "cubara:coal", "cubara:oak_sapling"] {
            assert!(matches!(look(flat), Some(FloorLook::Flat(_))), "{flat}");
        }
        let Some(FloorLook::Torch([flame, stick, wrap])) = look("cubara:torch") else {
            panic!("a torch is its own model");
        };
        assert!(flame != stick && stick != wrap && wrap != flame);
    }

    /// The whole road of a thing on the floor: the server says it is there,
    /// says where it fell to, and says it is gone once picked up.
    #[test]
    fn a_thing_on_the_floor_is_seen_until_it_is_picked_up() {
        let (mut game, _) = game_looking_at_ground();
        assert!(game.things_on_the_floor().is_empty());
        let (id, stack) = {
            let items = game.server().items.as_ref().unwrap();
            let id = items.id_of("cubara:cobble").unwrap();
            (id, items.new_stack(id, 2).unwrap())
        };
        // Out of the player's reach, in the air.
        let player = game.host_player_mut().pos;
        let mut at = player;
        at.x += cubara_voxel::Fixed::from_blocks(6);
        at.y += cubara_voxel::Fixed::from_blocks(4);
        game.server_mut()
            .sim
            .entities
            .spawn_item(stack, at, FixedVec3::ZERO);
        game.advance(TICK_DT);
        let seen = game.things_on_the_floor();
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].kind, seen[0].count), (id.0, 2));
        for _ in 0..30 {
            game.advance(TICK_DT);
        }
        let fallen = game.things_on_the_floor()[0];
        assert!(fallen.pos[1] < seen[0].pos[1], "seen to fall");
        // A replica built anew from the server's state has it too.
        game.resync();
        assert_eq!(game.things_on_the_floor(), [fallen]);

        // Put the player where it lies.
        let mut lies = game.server().sim.entities.sorted()[0].1.pos;
        lies.y += cubara_voxel::Fixed::from_blocks(1);
        game.host_player_mut().pos = lies;
        game.advance(TICK_DT);
        assert_eq!(game.server().sim.entities.len(), 0, "picked up");
        assert!(game.things_on_the_floor().is_empty(), "and gone from sight");
    }

    /// A thing on the floor has the daylight of the block it lies in
    /// (`docs/LIGHT.md` §9.5), and hears of a roof built over it though it
    /// does not move: on a floor of stone in the open air, under a roof whose
    /// edge is four steps away on every side, and with the roof gone again.
    #[test]
    fn a_thing_on_the_floor_has_the_light_of_where_it_lies() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let registry = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        let land = Arc::new(light::FactsCache::new(terrain, &registry));
        game.light_by(Some(Arc::clone(&land)));
        // Over everything the land has here, and out of the player's reach.
        let y = ground[1] + 20;
        let slab = |game: &mut Game, y: i32, half: i32, block: BlockId| {
            for z in -half..=half {
                for x in -half..=half {
                    game.server_mut().set_block([6 + x, y, z], block);
                }
            }
            game.settle();
        };
        let drop_at = |game: &mut Game, x: f32| {
            let stack = {
                let items = game.server().items.as_ref().unwrap();
                items
                    .new_stack(items.id_of("cubara:cobble").unwrap(), 1)
                    .unwrap()
            };
            let at = FixedVec3::from_f32([x, y as f32 + 1.4, 0.5]);
            game.server_mut()
                .sim
                .entities
                .spawn_item(stack, at, FixedVec3::ZERO);
            for _ in 0..30 {
                game.advance(TICK_DT);
            }
        };
        let skies = |game: &Game| -> Vec<u8> {
            let lying = game.things_on_the_floor();
            assert!(
                lying.iter().all(|i| i.pos[1].floor() as i32 == y + 1),
                "they lie on the floor of stone: {lying:?}"
            );
            lying.iter().map(|i| i.sky).collect()
        };

        slab(&mut game, y, 4, terrain.stone);
        drop_at(&mut game, 6.5);
        assert_eq!(skies(&game), [15], "under the open sky");

        // A roof one block over it, seven across: the nearest place the sky
        // lights is four steps off.
        slab(&mut game, y + 2, 3, terrain.stone);
        assert_eq!(skies(&game), [11], "four steps in under a roof");
        // One more, a step from the roof's edge: it asks the light its chunk
        // has already, and reads its own block of it.
        drop_at(&mut game, 9.5);
        assert_eq!(skies(&game), [11, 14], "and one step in");

        // A torch on the floor between them: each has its light, by the steps it
        // is off, and neither has any once it is dug.
        let torch = registry.id_of("cubara:torch").expect("a torch");
        for (block, lit) in [(torch, [12, 13]), (BlockId::AIR, [0, 0])] {
            game.server_mut().set_block([8, y + 1, 0], block);
            game.settle();
            let lying = game.things_on_the_floor();
            let lamps: Vec<u8> = lying.iter().map(|i| i.lamp).collect();
            assert_eq!(lamps, lit, "two steps from it and one");
        }

        // Drawn without the light of the world, nothing is darker; with it
        // again, what lies there is lit anew.
        game.light_by(None);
        assert_eq!(skies(&game), [15, 15], "with the light off");
        game.light_by(Some(land));
        assert_eq!(skies(&game), [11, 14], "with the light on again");

        slab(&mut game, y + 2, 3, BlockId::AIR);
        assert_eq!(skies(&game), [15, 15], "the roof is gone");
    }

    #[test]
    fn walking_over_a_dropped_item_picks_it_up() {
        let (mut game, _) = game_looking_at_ground();
        let stack = {
            let items = game.server().items.as_ref().unwrap().clone();
            let id = items.id_of("cubara:cobble").unwrap();
            items.new_stack(id, 7).unwrap()
        };
        // Right where the player is standing.
        let at = game.host_player_mut().pos;
        game.server_mut()
            .sim
            .entities
            .spawn_item(stack, at, FixedVec3::ZERO);

        game.advance(TICK_DT);

        assert_eq!(game.server().sim.entities.len(), 0, "collected");
        assert_eq!(count_of(&game, "cubara:cobble"), 7);
    }

    #[test]
    fn a_dormant_chunk_ends_where_a_continuously_ticked_one_would() {
        // **The phase 2 exit gate's dormant test** (§11.3), and the reason
        // block 2.4c insisted `Furnace::advance` take an elapsed count.
        //
        // Run the same furnace two ways for the same number of ticks: once with
        // the player standing next to it the whole time, and once with the
        // player far away so the chunk sleeps and is caught up on return.
        // 1500 is long enough for the first log to burn out, so the catch-up has
        // to relight from the fuel stack mid-sleep.
        for total in [50u64, 199, 200, 201, 450, 1500] {
            let continuous = {
                let (mut game, _) = game_looking_at_ground();
                let pos = open_a_furnace(&mut game);
                load_furnace(&mut game, pos);
                for _ in 0..total {
                    game.advance(TICK_DT);
                }
                game.world().furnace_at(pos).copied().expect("still there")
            };

            let slept = {
                let (mut game, _) = game_looking_at_ground();
                let pos = open_a_furnace(&mut game);
                load_furnace(&mut game, pos);
                // Exactly `total` ticks here too, or the comparison is against
                // a different amount of elapsed time rather than against
                // dormancy: one nearby, the middle away, one back home.
                let home = game.host_player_mut().pos;
                game.advance(TICK_DT);
                game.host_player_mut().pos = home + FixedVec3::from_f32([4000.0, 0.0, 0.0]);
                game.advance(TICK_DT);
                // Without this the two runs are equal by construction whenever
                // the teleport fails to put the chunk to sleep.
                let coord = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
                assert!(
                    matches!(
                        game.server().world.chunk_states().get(coord),
                        cubara_world::ChunkState::Dormant { .. }
                    ),
                    "the chunk never went dormant, so nothing was caught up (total {total})"
                );
                for _ in 0..total - 3 {
                    game.advance(TICK_DT);
                }
                // Come back: the chunk wakes and catches up.
                game.host_player_mut().pos = home;
                game.advance(TICK_DT);
                game.world().furnace_at(pos).copied().expect("still there")
            };

            // The whole furnace, not only what the player can see: a catch-up
            // that loses fuel, drops the burn in flight or resets progress
            // leaves input and output right and everything else wrong.
            assert_eq!(
                continuous, slept,
                "the furnace diverged after {total} ticks"
            );
            // Non-triviality: the short run is a furnace part-way through a
            // smelt, the long ones have produced something. Neither is the
            // empty furnace both sides would trivially agree about.
            if total == 50 {
                assert!(
                    continuous.burning > 0 && continuous.progress > 0,
                    "expected a furnace part-way through a smelt at {total} ticks: {continuous:?}"
                );
            } else if total >= 201 {
                assert!(
                    continuous.output.is_some(),
                    "nothing was smelted in {total} ticks, so the comparison is empty"
                );
            }
        }
    }

    /// A furnace with enough raw iron and fuel to run for a long while.
    fn load_furnace(game: &mut Game, pos: [i32; 3]) {
        let raw = item(game, "cubara:raw_iron");
        let log = item(game, "cubara:oak_log");
        edit_furnace(game, pos, |f| {
            f.input = Some((raw, 8));
            f.fuel = Some((log, 32));
        });
    }

    #[test]
    fn a_chunk_the_player_leaves_goes_dormant() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        load_furnace(&mut game, pos);
        game.advance(TICK_DT);

        let coord = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
        // Read from the *server*: which chunks simulate is authority (§8.1),
        // and the client's replica has no lifecycle at all -- it is told about
        // edits, not about what is ticking.
        assert_eq!(
            game.server().world.chunk_states().get(coord),
            cubara_world::ChunkState::Active,
            "active while the player is here"
        );

        game.host_player_mut().pos += FixedVec3::from_f32([4000.0, 0.0, 0.0]);
        game.advance(TICK_DT);

        assert!(
            matches!(
                game.server().world.chunk_states().get(coord),
                cubara_world::ChunkState::Dormant { .. }
            ),
            "dormant once they leave"
        );
    }

    /// A blast furnace holding eight blocks of iron and all the fuel they need,
    /// opened in front of the player.
    fn open_a_loaded_blast_furnace(game: &mut Game) -> [i32; 3] {
        let pos = stand_over(game, "cubara:blast_furnace");
        game.server_mut().add_furnace(pos);
        game.settle();
        game.open_furnace = Some(pos);
        game.inventory_open = true;
        let block = item(game, "cubara:iron_block");
        let log = item(game, "cubara:oak_log");
        edit_furnace(game, pos, |f| {
            f.input = Some((block, 8));
            f.fuel = Some((log, 64));
        });
        pos
    }

    #[test]
    fn a_blast_furnace_catches_up_as_it_ticks() {
        // `advance(n)` against n times `advance(1)`, through a sleep: the
        // station is asked of the block at the position when the chunk wakes,
        // not once and kept, and not of the wrong place. Were it asked of
        // nothing the catch-up would smelt in the plain furnace's book and
        // make no steel at all -- which the non-triviality check below sees.
        for total in [50u64, 1599, 1601, 3300, 9000] {
            let continuous = {
                let (mut game, _) = game_looking_at_ground();
                let pos = open_a_loaded_blast_furnace(&mut game);
                for _ in 0..total {
                    game.advance(TICK_DT);
                }
                game.world().furnace_at(pos).copied().expect("still there")
            };
            let slept = {
                let (mut game, _) = game_looking_at_ground();
                let pos = open_a_loaded_blast_furnace(&mut game);
                let home = game.host_player_mut().pos;
                game.advance(TICK_DT);
                game.host_player_mut().pos = home + FixedVec3::from_f32([4000.0, 0.0, 0.0]);
                game.advance(TICK_DT);
                let coord = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
                assert!(
                    matches!(
                        game.server().world.chunk_states().get(coord),
                        cubara_world::ChunkState::Dormant { .. }
                    ),
                    "the chunk never went dormant (total {total})"
                );
                for _ in 0..total - 3 {
                    game.advance(TICK_DT);
                }
                game.host_player_mut().pos = home;
                game.advance(TICK_DT);
                game.world().furnace_at(pos).copied().expect("still there")
            };
            assert_eq!(continuous, slept, "the blast furnace diverged at {total}");
            let steel = item(&game_looking_at_ground().0, "cubara:steel_ingot");
            if total >= 1601 {
                assert_eq!(
                    continuous.output.map(|(id, _)| id),
                    Some(steel),
                    "no steel after {total} ticks: the comparison is empty"
                );
            } else if total == 50 {
                assert!(continuous.progress > 0, "{continuous:?}");
            }
        }
    }

    #[test]
    fn the_bag_says_what_fire_makes_of_a_thing() {
        // Read from the smelting files, so it cannot disagree with the furnaces.
        let (game, _) = game_looking_at_ground();
        let assets = game.assets.as_ref().expect("assets");
        let says = |name: &str| what_fire_makes(assets, item(&game, name));
        assert_eq!(
            says("cubara:iron_block").as_deref(),
            Some("blast furnace: Steel Ingot")
        );
        assert_eq!(
            says("cubara:raw_iron").as_deref(),
            Some("furnace: Iron Ingot")
        );
        assert_eq!(says("cubara:cobble").as_deref(), Some("furnace: Stone"));
        assert_eq!(
            says("cubara:plank"),
            None,
            "wood is fuel, not something fire melts"
        );
    }

    #[test]
    fn a_furnace_in_a_dormant_chunk_does_not_tick() {
        // Not "does nothing" -- deferred. The catch-up test above is the other
        // half, and together they are what makes dormancy invisible.
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        load_furnace(&mut game, pos);
        game.advance(TICK_DT);
        let after_one = game.world().furnace_at(pos).copied().unwrap();

        // Far away, and standing on the ground there: the terrain is not the
        // same height 4,000 blocks off, and a player left falling is a
        // different test.
        let far = game
            .world()
            .raycast(
                [4000.5, 400.0, 0.5],
                [0.0, -1.0, 0.0],
                800.0,
                game.terrain(),
            )
            .expect("ground far away")
            .block;
        game.host_player_mut().pos = FixedVec3::from_f32([4000.5, far[1] as f32 + 1.0, 0.5]);
        for _ in 0..500 {
            game.advance(TICK_DT);
        }

        let now = game.world().furnace_at(pos).copied().unwrap();
        assert_eq!(
            now.progress, after_one.progress,
            "a dormant furnace did not advance"
        );
    }

    #[test]
    fn falling_onto_the_ground_actually_hurts() {
        // Through the real physics and the real tick loop, not the damage
        // formula in isolation: the formula is unit-tested in `cubara-sim`, and
        // what this asserts is that a fall *reaches* it.
        let (mut game, _) = game_looking_at_ground();
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        // Ten blocks: past the 3-block safe distance, but **survivable**.
        // A longer drop would deal more than full health, and death restores
        // it -- so a lethal fall reads as "no damage" here. That is what the
        // first version of this test measured, and it is why the lethal case
        // has its own test below, asserting the respawn instead.
        *game.host_player_mut() = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 11.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        );
        let full = game.host_player_mut().health;

        for _ in 0..600 {
            game.advance(TICK_DT);
            if game.host_player_mut().on_ground {
                break;
            }
        }

        assert!(game.host_player_mut().on_ground, "it landed");
        assert!(
            game.host_player_mut().health < full,
            "landing from ten blocks left {} of {full} health",
            game.host_player_mut().health
        );
    }

    #[test]
    fn a_lethal_fall_returns_you_to_spawn_with_your_things() {
        // The owner's decision (§13.4): death costs position, not progress.
        let (mut game, _) = game_looking_at_ground();
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        let spawn = cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 3.0, 0.5]);
        *game.host_player_mut() = Player::new(spawn, Angle::ZERO, Angle::ZERO);
        // Give them something to lose, then drop them from lethal height.
        hold(&mut game, "cubara:iron_pick");
        let carried = game.host_player_mut().inventory;
        game.host_player_mut().pos =
            cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 60.0, 0.5]);

        for _ in 0..600 {
            game.advance(TICK_DT);
            if game.host_player_mut().pos.y <= spawn.y && game.host_player_mut().on_ground {
                break;
            }
        }

        assert_eq!(
            game.host_player_mut().health,
            cubara_sim::MAX_HEALTH,
            "respawned at full health"
        );
        assert_eq!(
            game.host_player_mut().inventory,
            carried,
            "and kept the pick"
        );
        // **Position too.** Without this the test passed while respawn did not
        // actually move anyone: `physics::step` wrote `player.pos` from its own
        // local box *after* the damage was applied, silently undoing the
        // respawn. Health and inventory alone could not see that.
        assert!(
            game.host_player_mut().pos.distance_squared(spawn)
                < (5 * cubara_voxel::fixed::ONE as i128 / 2).pow(2),
            "respawned at {:?} rather than near spawn {spawn:?}",
            game.host_player_mut().pos
        );
    }

    #[test]
    fn walking_off_a_low_step_does_not_hurt() {
        let (mut game, _) = game_looking_at_ground();
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        *game.host_player_mut() = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 2.5, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        );
        let full = game.host_player_mut().health;

        for _ in 0..300 {
            game.advance(TICK_DT);
        }

        assert_eq!(game.host_player_mut().health, full, "a short drop is free");
    }

    #[test]
    fn a_spectator_outlines_nothing_it_was_aiming_at() {
        // Standing over the ground and aiming at it, then F4: the outline the
        // renderer draws (`selected_block`) goes, because a camera aims at
        // nothing -- even before it has moved.
        let (mut game, ground) = game_looking_at_ground();
        for _ in 0..20 {
            game.advance(TICK_DT);
        }
        assert_eq!(
            game.selected_block(),
            Some(ground),
            "aiming at the ground first"
        );
        game.key_input(KeyCode::F4, true);
        game.advance(TICK_DT);
        assert!(game.is_spectating());
        assert_eq!(game.selected_block(), None, "a spectator outlined a block");
    }

    #[test]
    fn spectating_flies_the_camera_and_leaves_the_body_where_it_was() {
        // The owner's Spectator (#305): the camera flies through everything,
        // the body waits where F4 was pressed, and nothing hurts. Here the
        // camera descends 600 ticks from 80 blocks up -- through the ground --
        // while the body stays in the air, unharmed.
        let (mut game, _) = game_looking_at_ground();
        let ground = game
            .world()
            .raycast([0.5, 600.0, 0.5], [0.0, -1.0, 0.0], 800.0, game.terrain())
            .expect("ground below");
        *game.host_player_mut() = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, ground.block[1] as f32 + 80.0, 0.5]),
            Angle::ZERO,
            Angle::from_radians(-1.5),
        );
        let body = game.host_player_mut().pos;
        game.spectate_toggle_pending = true;
        game.down = true;
        for _ in 0..600 {
            game.advance(TICK_DT);
        }
        assert!(game.is_spectating());
        assert_eq!(
            game.host_player_mut().health,
            cubara_sim::MAX_HEALTH,
            "spectating cost health"
        );
        assert_eq!(game.host_player_mut().pos, body, "the body moved");
        let eye = game.camera_pose().eye;
        assert!(
            eye.y < ground.block[1] as f64,
            "the camera should have flown down through the ground, it is at {eye}"
        );
        assert_eq!(game.selected_block(), None, "a spectator aims at nothing");
        assert_eq!(game.cracking(), None, "a spectator digs nothing");
    }

    /// The player stands on their column's surface block with open sky above.
    ///
    /// `on_ground` and full health are both true of a player standing in a cave
    /// pocket or on a tree canopy, so a spawn that regressed to the bottom of a
    /// shaft (the bug `crates/server/tests/spawn.rs` was written for) passed the
    /// survival tests below. The full sweep over many seeds lives in that file;
    /// this pins the same property through the real start-up path of the game.
    fn assert_stands_on_the_surface(game: &Game) {
        let server = game.server();
        let terrain = server.terrain.expect("assets are set");
        let pos = game.host_player().pos;
        let (x, z) = (pos.x.floor_block(), pos.z.floor_block());
        let feet = ((pos.y - cubara_sim::physics::EYE_HEIGHT).to_f32() + 0.01).floor() as i32;
        let surface = server.world.surface_height(x, z);
        assert_eq!(
            feet,
            surface + 1,
            "not standing on the surface at ({x}, {z})"
        );
        assert!(
            server.world.is_solid_at(x, surface, z, terrain),
            "no solid surface block under the feet"
        );
        for y in feet..=feet + 32 {
            assert!(
                !server.world.is_solid_at(x, y, z, terrain),
                "something solid at y = {y} above the player: a cave roof or a canopy"
            );
        }
    }

    #[test]
    fn the_game_does_not_start_by_killing_the_player() {
        // **The test that was missing.** Every other test in this file
        // repositions the player just above the ground before doing anything,
        // so none of them started the game the way the app does -- and the app
        // started it 32 blocks above the terrain, which block 2.9a turned into
        // 29 damage against 20 health. The player died on the first landing,
        // respawned at the same mid-air point, and died again, forever.
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );

        for _ in 0..600 {
            game.advance(TICK_DT);
        }

        assert!(
            game.host_player_mut().on_ground,
            "the player never settled on the ground"
        );
        let health = game.host_player().health;
        assert_eq!(
            health,
            cubara_sim::MAX_HEALTH,
            "starting the game cost {} health",
            cubara_sim::MAX_HEALTH - health
        );
        assert_stands_on_the_surface(&game);
    }

    #[test]
    fn the_spawn_point_is_somewhere_survivable() {
        // The other half: respawning must not drop the player into a lethal
        // fall, or death becomes a loop rather than a setback.
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );

        // Kill them outright, then let the world run.
        game.host_player_mut().take_damage(cubara_sim::MAX_HEALTH);
        for _ in 0..600 {
            game.advance(TICK_DT);
        }

        assert_eq!(
            game.host_player_mut().health,
            cubara_sim::MAX_HEALTH,
            "respawning cost health, so death loops"
        );
        assert!(game.host_player_mut().on_ground, "and it landed");
        assert_stands_on_the_surface(&game);
    }

    #[test]
    fn there_is_solid_stone_however_far_down_you_go() {
        // The world has no floor. Generation never had `y` bounds -- what was
        // missing was streaming and simulating anywhere but chunk layers 0..=2.
        let (game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let registry = game.server().blocks_registry.as_ref().unwrap();
        for y in [-1, -100, -5_000, -100_000] {
            let block = game.world().block_at(0, y, 0, terrain);
            assert_eq!(
                registry.name_of(block),
                Some("cubara:stone"),
                "expected stone at y = {y}"
            );
            assert!(game.world().is_solid_at(0, y, 0, terrain), "solid at {y}");
        }
    }

    #[test]
    fn there_is_open_sky_however_far_up_you_go() {
        let (game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        // From just above the tallest thing the generator can make.
        let top = cubara_world::WorldGen::highest_generated_y(terrain) + 1;
        for y in [top, 5_000, 100_000] {
            assert!(
                !game.world().is_solid_at(0, y, 0, terrain),
                "expected air at y = {y}"
            );
        }
    }

    #[test]
    fn a_block_can_be_placed_and_broken_far_below_the_old_world_floor() {
        // y = 0 used to be the bottom of the world. Editing below it has to
        // persist like any other edit -- the overlay is keyed by world
        // position and never had a floor either.
        let (mut game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let deep = [3, -2_000, 7];

        let cc = game.server_mut().set_block(deep, BlockId::AIR);
        game.settle();
        assert_eq!(cc, ChunkCoord::from_block(deep[0], deep[1], deep[2]));

        // Asserted against the **server's** world, not the replica. It used to
        // be the replica, and block 2.11 is why it moved: this test is about the
        // edit overlay having no floor -- its own comment says so -- and the
        // overlay is the server's. Two thousand blocks down is far outside any
        // client's replication radius, so the replica *correctly* never hears
        // about it now; `a_deep_edit_is_not_replicated_to_a_client_who_cannot_see_it`
        // pins that as the deliberate behaviour it is.
        assert!(
            !game
                .server_mut()
                .world
                .is_solid_at(deep[0], deep[1], deep[2], terrain),
            "the deep block was mined out"
        );

        // And its neighbours are still stone, so the edit is local.
        assert!(game
            .server_mut()
            .world
            .is_solid_at(deep[0] + 1, deep[1], deep[2], terrain));
    }

    /// Interest management, stated as the behaviour it is (block 2.11).
    ///
    /// An edit nobody can perceive is not queued for them. This is the property
    /// that stops a client's byte count depending on how much of the world other
    /// people are digging up, and it is worth a test of its own precisely
    /// because it looks like a bug when you meet it in the test above.
    #[test]
    fn a_deep_edit_is_not_replicated_to_a_client_who_cannot_see_it() {
        let (mut game, _) = game_looking_at_ground();
        let deep = [3, -2_000, 7];

        game.server_mut().set_block(deep, BlockId::AIR);
        let effects = {
            let who = game.me_id;
            game.server_mut().drain_effects_for(who)
        };
        assert!(
            !effects
                .iter()
                .flat_map(|e| e.edits())
                .any(|(pos, _)| pos == deep),
            "an edit two thousand blocks below the player was sent to them anyway"
        );

        // The same edit, made where the player is standing, *is* sent -- so the
        // assertion above is about distance and not about `set_block` being mute.
        let near = {
            let p = game.host_player().pos.to_f32();
            [p[0] as i32, p[1] as i32 - 3, p[2] as i32]
        };
        game.server_mut().set_block(near, BlockId::AIR);
        let effects = {
            let who = game.me_id;
            game.server_mut().drain_effects_for(who)
        };
        assert!(
            effects
                .iter()
                .flat_map(|e| e.edits())
                .any(|(pos, _)| pos == near),
            "an edit at the player's feet did not reach them"
        );
    }

    #[test]
    fn a_chunk_far_below_the_old_floor_generates_and_meshes() {
        // Generating at depth must produce a real chunk, not an empty or
        // panicking one -- `ChunkCoord` is i32 and `region_of` uses div_euclid,
        // both of which were already correct for negative coordinates.
        let (game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let deep = ChunkCoord::new(0, -64, 0);
        let chunk = game
            .world()
            .chunk_at(deep, terrain)
            .expect("a chunk that deep still generates");
        let registry = game.server().blocks_registry.as_ref().unwrap();
        assert_eq!(
            registry.name_of(chunk.get(0, 0, 0)),
            Some("cubara:stone"),
            "a chunk a thousand blocks down is solid rock"
        );
    }

    #[test]
    fn the_simulation_follows_the_player_downward() {
        // A furnace a long way below the old world floor must tick when the
        // player is next to it -- the simulated band moves with them now.
        let (mut game, _) = game_looking_at_ground();
        let deep = [0, -1_000, 0];
        game.server_mut().add_furnace(deep);
        let raw = item(&game, "cubara:raw_iron");
        let log = item(&game, "cubara:oak_log");
        edit_furnace(&mut game, deep, |f| {
            f.input = Some((raw, 2));
            f.fuel = Some((log, 4));
        });
        // Stand next to it.
        game.host_player_mut().pos = cubara_voxel::FixedVec3::from_f32([0.5, -1_000.0, 0.5]);
        game.host_player_mut().spawn = game.host_player_mut().pos;

        for _ in 0..250 {
            game.advance(TICK_DT);
        }

        let f = game.world().furnace_at(deep).expect("still there");
        assert!(
            f.progress > 0 || f.output.is_some(),
            "a furnace at y = -1000 never ticked"
        );
    }

    /// A `Game` with assets wired, saving into a scratch directory rather than
    /// the real world folder.
    fn game_with_assets() -> Game {
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        game
    }

    /// Runs `frames` of `script` at 60 Hz the way a loop would: `before`,
    /// `advance`, `after`.
    fn run_script(game: &mut Game, script: &mut crate::flight::WalkScript, frames: u32) {
        for i in 0..frames {
            script.before(game, i as f32 / 60.0);
            game.advance(1.0 / 60.0);
            script.after(game);
        }
    }

    #[test]
    fn the_walk_script_walks_and_jumps() {
        let mut game = game_with_assets();
        let (start, tick) = (game.camera_pose().eye, game.sim_tick());
        let mut script = crate::flight::WalkScript::new(false);
        // Space is pressed once a second, and not before.
        script.before(&mut game, 0.0);
        assert!(!game.jump_pending, "jumped at t = 0");
        script.before(&mut game, 1.0);
        assert!(game.jump_pending, "no jump at t = 1 s");
        script.after(&mut game);
        let mut highest = start.y;
        for i in 0..180 {
            script.before(&mut game, i as f32 / 60.0);
            game.advance(1.0 / 60.0);
            script.after(&mut game);
            highest = highest.max(game.camera_pose().eye.y);
        }
        assert!(
            highest > start.y + 0.2,
            "Space never lifted the player: highest {highest}, start {}",
            start.y
        );
        assert!(game.sim_tick() > tick, "the sim did not tick");
        assert!(!game.is_spectating(), "the walk script must not fly");
        let moved = (game.camera_pose().eye - start).length();
        assert!(
            moved > 1.0,
            "the walk script moved the player {moved} blocks"
        );
    }

    #[test]
    fn the_fly_script_spectates_after_its_first_frame() {
        let mut game = game_with_assets();
        let mut script = crate::flight::WalkScript::new(true);
        run_script(&mut game, &mut script, 5);
        assert!(game.is_spectating(), "F4 was not pressed");
        let before = game.camera_pose().eye;
        run_script(&mut game, &mut script, 60);
        let moved = (game.camera_pose().eye - before).length();
        assert!(moved > 1.0, "the fly script moved the eye {moved} blocks");
    }

    #[test]
    fn a_world_survives_being_closed_and_reopened() {
        // **#179's test, and the one that was missing.** The save *format* was
        // tested from the start; nothing tested that a player action reaches
        // it. `save_world`/`load_world` were never called from this crate at
        // all, so the world was not still there after you closed it -- which is
        // the one sentence ROADMAP.md uses to describe phase 1's result.
        let dir = std::env::temp_dir().join(format!(
            "cubara-app-roundtrip-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let mined;
        let carried;
        {
            let mut game = game_with_assets();
            // Do something a player would: take a block, and move. Where the
            // player stands, so the client's view holds it wherever the world
            // starts (since #361 the default world starts 2.5 km from the
            // origin, out of the view's reach of the origin's column).
            let [px, py, pz] = game.host_player().pos.floor_block();
            let (x, z) = (px as f32 + 0.5, pz as f32 + 0.5);
            let ground = game
                .world()
                .raycast(
                    [x, py as f32 + 2.0, z],
                    [0.0, -1.0, 0.0],
                    400.0,
                    game.terrain(),
                )
                .expect("ground");
            mined = ground.block;
            game.host_player_mut().pos =
                cubara_voxel::FixedVec3::from_f32([x, mined[1] as f32 + 3.5, z]);
            game.break_at(mined);
            carried = game.host_player_mut().inventory;

            game.server_mut().save_to(&dir);
        }

        let mut reopened = game_with_assets();
        assert!(reopened.load_from(&dir), "the save did not load");

        assert!(
            !reopened
                .world()
                .is_solid_at(mined[0], mined[1], mined[2], reopened.terrain()),
            "the mined block came back"
        );
        assert_eq!(
            reopened.host_player().inventory,
            carried,
            "the inventory did not survive"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loading_a_save_without_this_client_in_it_does_not_unseat_it() {
        // **The crash `run.bat` hit on the first click.** The window hosts its
        // own world and attaches to it, so this client is not
        // `PlayerId::LOCAL` -- and then it loads `saves/world`, which replaced
        // every player with the save's. A save written before the client was
        // attached holds only player 0, so afterwards this client drove a
        // player that did not exist, and the first action on it panicked.
        let dir = std::env::temp_dir().join(format!(
            "cubara-app-unseated-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        {
            // A world played by its local player only: the save has player 0.
            let mut old = cubara_server::Server::new();
            let items = load_item_registry();
            let recipes = load_recipe_book(&items);
            old.set_assets(
                std::sync::Arc::new(cubara_render::load_registry()),
                items,
                recipes,
            );
            old.save_to(&dir);
        }

        let mut game = game_with_assets();
        assert_ne!(
            game.me_id,
            PlayerId::LOCAL,
            "this client is player 0, so the save would contain it by coincidence \
             and the test would not be testing anything"
        );
        assert!(game.load_from(&dir), "the save did not load");

        assert!(
            game.server().sim.get(game.me_id).is_some(),
            "loading removed the player this client is driving"
        );
        // And the things that crashed: a click, and holding the button.
        game.place_block();
        game.set_breaking(true);
        for _ in 0..30 {
            game.advance(TICK_DT);
        }
        // A player joining after the load must not be handed this client's id.
        let body = *game.me.player();
        let next = game.server_mut().sim.join(body);
        assert_ne!(next, game.me_id, "an id was handed out twice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_cannot_be_loaded_is_kept_not_overwritten() {
        // Changing the world generator makes every older save refuse to load,
        // and the game then starts a fresh world -- which it saves to the same
        // place on the way out. Without this, a world someone had played
        // was quietly replaced the first time they closed the new build.
        let dir = std::env::temp_dir().join("cubara-unloadable-world");
        let root = dir.parent().unwrap().to_path_buf();
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("cubara-unloadable-world")
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let mut old = game_with_assets();
        old.server_mut().save_to(&dir);
        let level = dir.join("level.ron");
        let text = std::fs::read_to_string(&level).unwrap();
        let version = format!("worldgen_version: {}", cubara_world::WORLDGEN_VERSION);
        assert!(
            text.contains(&version),
            "level.ron:
{text}"
        );
        std::fs::write(
            &level,
            text.replacen(&version, "worldgen_version: 999999", 1),
        )
        .unwrap();
        let saved = std::fs::read_to_string(&level).unwrap();

        let mut game = game_with_assets();
        assert!(!game.load_from(&dir), "a mismatched save loaded");
        let kept = root.join("cubara-unloadable-world-unloaded-1");
        assert_eq!(
            std::fs::read_to_string(kept.join("level.ron"))
                .ok()
                .as_deref(),
            Some(saved.as_str()),
            "the save was not kept aside intact"
        );
        // The fresh world's save goes where the old one was, and touches the
        // kept one not at all.
        game.server_mut().save_to(&dir);
        assert!(dir.join("level.ron").exists());
        assert_eq!(
            std::fs::read_to_string(kept.join("level.ron")).unwrap(),
            saved
        );

        // A second failure does not overwrite the first one kept.
        std::fs::write(dir.join("level.ron"), saved.clone()).unwrap();
        assert!(!game.load_from(&dir));
        assert!(root
            .join("cubara-unloadable-world-unloaded-2")
            .join("level.ron")
            .exists());
        assert_eq!(
            std::fs::read_to_string(kept.join("level.ron")).unwrap(),
            saved
        );

        for n in ["", "-unloaded-1", "-unloaded-2"] {
            let _ = std::fs::remove_dir_all(root.join(format!("cubara-unloadable-world{n}")));
        }
    }

    /// Every file under `dir`, by its path in there.
    fn files_in(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        let (mut files, mut folders) = (std::collections::BTreeMap::new(), vec![dir.to_path_buf()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("a folder that can be read") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(dir).expect("inside").to_path_buf();
                    files.insert(name, std::fs::read(&path).expect("a file that can be read"));
                }
            }
        }
        files
    }

    /// **A world of an older version is set aside untouched, and a new one starts, on the
    /// ten lands**: version 4 (#350, before the maps) and version 18, the last one before
    /// the lands (#365). The header says the number literally. The game loads nothing of it,
    /// every file is where `-unloaded-1` keeps it, and there it stays when the new world is
    /// saved in its place and read again.
    #[test]
    fn a_save_of_an_older_worldgen_version_is_set_aside_untouched() {
        for version in [4, 18] {
            let dir = scratch_dir(&format!("version-{version}-world"));
            let kept = std::path::PathBuf::from(format!("{}-unloaded-1", dir.display()));
            game_with_assets().server_mut().save_to(&dir);
            let level = dir.join("level.ron");
            let text = std::fs::read_to_string(&level).unwrap();
            let now = format!("worldgen_version: {}", cubara_world::WORLDGEN_VERSION);
            let old = text.replacen(&now, &format!("worldgen_version: {version}"), 1);
            assert_ne!(text, old, "the replace must have found something");
            std::fs::write(&level, &old).unwrap();
            let before = files_in(&dir);

            let mut game = game_with_assets();
            assert!(!game.load_from(&dir), "a version {version} save loaded");
            assert_eq!(
                files_in(&kept),
                before,
                "version {version} was not kept intact"
            );
            let lands = |game: &Game, when: &str| {
                let gen = game.world().worldgen();
                assert!(gen.surfaces().is_some() && gen.wood().is_some(), "{when}");
            };
            lands(&game, "the world that starts instead");
            game.server_mut().save_to(&dir);
            let mut again = game_with_assets();
            assert!(again.load_from(&dir), "the new world is not read again");
            lands(&again, "that world, read again");
            assert_eq!(files_in(&kept), before, "the new world touched the old one");
            for dir in [dir, kept] {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    #[test]
    fn a_missing_save_is_a_normal_first_run() {
        let mut game = game_with_assets();
        let empty = std::env::temp_dir().join("cubara-no-such-world-12345");
        let _ = std::fs::remove_dir_all(&empty);
        assert!(
            !game.load_from(&empty),
            "reported a load that did not happen"
        );
    }

    /// A directory nobody else's test uses, and nothing is in yet.
    fn scratch_dir(what: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cubara-{what}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Open the save at `dir` the way a fresh start would, to see what is in it.
    fn read_save(dir: &std::path::Path) -> Option<cubara_server::Server> {
        let mut server = cubara_server::Server::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        server.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        server.load_from(dir).then_some(server)
    }

    /// **New World: a fresh world on the new seed, and the old one kept.** The
    /// owner chose "set it aside" over "throw it away", so the half that
    /// matters most is the second: the kept world is read back and must be
    /// the one that was being played, edit and all.
    #[test]
    fn new_world_starts_fresh_and_keeps_the_old_one() {
        let dir = scratch_dir("new-world");
        let mut game = game_with_assets();
        let old_seed = game.world().seed();
        let new_seed = old_seed ^ 0x9E37_79B9_7F4A_7C15;
        // Two things of the old world's that must not come along. The edit is
        // dug beside the player, so the client hears of it wherever the world
        // starts (since #361 the default world starts 2.5 km from the origin).
        let [px, py, pz] = game.host_player().pos.floor_block();
        let dug = [px + 3, py - 30, pz + 3];
        game.server_mut().set_block(dug, cubara_voxel::BlockId::AIR);
        hold(&mut game, "cubara:stick");
        assert!(
            game.world().edits().any(|(p, _)| p == dug),
            "the replica never had the edit, so losing it proves nothing"
        );

        game.toggle_pause();
        let kept = game
            .new_world_in(&dir, new_seed, "test")
            .expect("the world was not replaced");

        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(kept, dir.with_file_name(format!("{name}-test-1")));
        assert_eq!(game.server().world.seed(), new_seed);
        assert_eq!(game.world().seed(), new_seed, "the replica is the old seed");
        assert_eq!(game.server().world.edits().count(), 0);
        assert_eq!(
            game.world().edits().count(),
            0,
            "the replica kept an edit from the old world"
        );
        let empty = |p: &Player| (0..cubara_sim::SLOT_COUNT).all(|i| p.inventory.slot(i).is_none());
        assert!(empty(game.host_player()), "the inventory came along");
        assert!(
            empty(game.me.player()),
            "the client still shows the old inventory"
        );
        assert!(
            !game.host_player().is_creative(),
            "survival became creative"
        );
        let spawn = game.server().world_spawn().unwrap();
        assert_eq!(
            game.host_player().spawn,
            spawn,
            "not stood on the new ground"
        );
        assert_eq!(
            game.me.player().pos,
            game.host_player().pos,
            "the client is still where the old world had it"
        );
        assert!(
            !game.pause_open(),
            "the menu stayed open over the new world"
        );

        let old = read_save(&kept).expect("the kept world does not load");
        assert_eq!(old.world.seed(), old_seed);
        assert!(
            old.world.edits().any(|(p, _)| p == dug),
            "what was kept is not what was being played"
        );
        let new = read_save(&dir).expect("the new world was not saved");
        assert_eq!(
            new.world.seed(),
            new_seed,
            "a restart would open another world"
        );

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kept);
    }

    /// Play mode is a setting from the same menu, not something found in the
    /// world -- so it comes along, and so does the loadout creative grants,
    /// since the old one stayed behind with the old inventory.
    #[test]
    fn new_world_keeps_creative_and_grants_its_loadout_again() {
        let dir = scratch_dir("new-world-creative");
        let mut game = game_with_assets();
        game.set_creative(true);
        game.settle();
        let seed = game.world().seed().wrapping_add(1);
        let kept = game.new_world_in(&dir, seed, "test").expect("replaced");

        assert!(game.host_player().is_creative(), "creative became survival");
        assert!(game.is_creative(), "the client shows survival");
        assert!(
            (0..cubara_sim::SLOT_COUNT).any(|i| game.me.player().inventory.slot(i).is_some()),
            "creative in the new world with nothing to place"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kept);
    }

    /// **New World uses the game's own paths**, and keeps the old world beside
    /// the given one -- with `--world <dir>` that is `<dir>`'s sibling, never
    /// `saves/`.
    #[test]
    fn new_world_keeps_the_old_one_beside_the_given_world_dir() {
        let root = scratch_dir("new-world-paths");
        let world = root.join("world");
        let mut game = Game::with_paths(crate::paths::SavePaths::for_world(world.clone()));
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        game.settle();
        let seed = game.world().seed().wrapping_add(1);
        let kept = game.new_world(seed, "test").expect("replaced");

        assert_eq!(kept.parent(), world.parent(), "kept beside the given world");
        assert!(kept.starts_with(&root));
        assert!(
            world.exists(),
            "the new world was not saved in the given dir"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// **Nothing happens unless the old world is safe.** A save that cannot be
    /// written is the case to test: a directory that is really a file.
    #[test]
    fn new_world_is_refused_when_the_old_one_cannot_be_kept() {
        let dir = scratch_dir("new-world-unwritable");
        std::fs::write(&dir, b"not a directory").unwrap();
        let mut game = game_with_assets();
        let seed = game.world().seed();
        assert_eq!(game.new_world_in(&dir, seed ^ 1, "test"), None);
        assert_eq!(
            game.server().world.seed(),
            seed,
            "replaced with nothing kept"
        );
        assert_eq!(game.world().seed(), seed);
        assert_eq!(std::fs::read(&dir).unwrap(), b"not a directory");
        let _ = std::fs::remove_file(&dir);
    }

    /// Two presses, the second confirming; anything else the menu does in
    /// between forgets the first.
    /// **New World keeps both** when an old world is in the way and will not
    /// move: that one, and the world played beside it.
    #[test]
    fn new_world_beside_an_old_one_loses_neither() {
        let root = scratch_dir("new-world-beside");
        // `<name>-new-1-o-1` is a name, `<name>-unloaded-1` is too long for one.
        let dir = root.join("w".repeat(245));
        game_with_assets().server_mut().save_to(&dir);
        let level = |dir: &std::path::Path| std::fs::read_to_string(dir.join("level.ron")).unwrap();
        let version = format!("worldgen_version: {}", cubara_world::WORLDGEN_VERSION);
        let old = level(&dir).replacen(&version, "worldgen_version: 4", 1);
        std::fs::write(dir.join("level.ron"), &old).unwrap();

        let mut game = game_with_assets();
        assert!(!game.load_from(&dir));
        let seed = game.server().world.seed();
        let kept = game.new_world_in(&dir, 4242, "o").expect("a new world");
        assert_eq!(level(&dir), old, "the old world was touched");
        assert!(level(&kept).contains(&format!("seed: {seed}")));
        let new = game.server_mut().save_to(&dir).expect("saved");
        assert!(new != dir && new != kept);
        assert!(level(&new).contains("seed: 4242"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn new_world_takes_two_presses_in_the_pause_menu() {
        let mut game = game_with_assets();
        assert!(!game.press_new_world(), "outside the pause menu");
        assert!(!game.new_world_armed());

        game.toggle_pause();
        assert!(!game.press_new_world(), "one press replaced the world");
        assert!(game.new_world_armed());
        assert!(game.press_new_world(), "the second press did not confirm");
        assert!(!game.new_world_armed());

        game.press_new_world();
        game.set_creative(true);
        assert!(
            !game.press_new_world(),
            "switching play mode did not cancel"
        );

        game.toggle_pause();
        game.toggle_pause();
        assert!(!game.press_new_world(), "closing the menu did not cancel");
    }

    // ── The client's replica world (RESEARCH_MULTIPLAYER §8.2) ──────────────

    /// The claim the whole section rests on: **terrain is generated, never
    /// sent.** Two worlds built from one seed agree everywhere, and nothing
    /// crossed the seam to make that true.
    ///
    /// If this ever stops holding, the replica stops being affordable and the
    /// design changes -- so it is worth a test of its own rather than being
    /// implied by the ones below.
    #[test]
    fn the_replica_generates_the_same_terrain_as_the_server_with_nothing_sent() {
        let (game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        assert_eq!(
            game.world().seed(),
            game.server().world.seed(),
            "same seed, which is all the client is given"
        );
        for y in -40..80 {
            assert_eq!(
                game.world().is_solid_at(3, y, 7, terrain),
                game.server().world.is_solid_at(3, y, 7, terrain),
                "the two worlds disagree about (3, {y}, 7)"
            );
        }
    }

    /// They are genuinely two worlds, not one behind an accessor.
    ///
    /// An edit written straight into the server's world -- bypassing the
    /// journal, which is the one thing production code may never do -- must
    /// **not** appear on the client. That is what proves there is no in-process
    /// shortcut left: if this test fails, `Game::world()` is the server's world
    /// again and the seam is decorative.
    #[test]
    fn an_edit_that_skips_the_journal_never_reaches_the_client() {
        let (mut game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        // In the air above the ground, wherever the ground is.
        let at = [11, game.world().surface_height(11, 11) + 5, 11];
        let stone = game
            .server_mut()
            .blocks_registry
            .as_ref()
            .unwrap()
            .id_of("cubara:stone")
            .unwrap();

        Arc::make_mut(&mut game.server_mut().world).set_block(at[0], at[1], at[2], stone);
        game.settle();

        assert!(
            game.server()
                .world
                .is_solid_at(at[0], at[1], at[2], terrain),
            "the server has it"
        );
        assert!(
            !game.world().is_solid_at(at[0], at[1], at[2], terrain),
            "and the client was never told, because nothing told it"
        );
    }

    /// The ordinary path: an edit made through the server reaches the replica,
    /// and the chunk the client must re-mesh is the one it worked out itself.
    #[test]
    fn an_edit_reaches_the_replica_and_names_its_own_dirty_chunk() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");

        game.server_mut().set_block(ground, BlockId::AIR);
        let dirty = game.settle_dirty();

        assert!(
            !game
                .world()
                .is_solid_at(ground[0], ground[1], ground[2], terrain),
            "the replica applied the edit"
        );
        // Its own chunk, and -- this block sits on a chunk border -- the
        // neighbours whose covered border faces now look into the hole.
        assert_eq!(
            dirty,
            cubara_world::mesh::chunks_affected_by_edit(ground),
            "and derived the stale chunks from its own world, not from the server"
        );
        assert_eq!(
            dirty[0],
            ChunkCoord::from_block(ground[0], ground[1], ground[2]),
            "its own chunk first"
        );
    }

    /// A catch-up burst that edits one chunk repeatedly is one re-mesh, not
    /// five. `sync` runs once after the whole burst, which is where that
    /// falls out.
    #[test]
    fn a_burst_of_edits_in_one_chunk_is_one_dirty_chunk() {
        let (mut game, ground) = game_looking_at_ground();
        for dy in 0..4 {
            game.server_mut()
                .set_block([ground[0], ground[1] - dy, ground[2]], BlockId::AIR);
        }
        // However many edits, each chunk they touch is re-meshed once.
        let mut expected: Vec<ChunkCoord> = Vec::new();
        for dy in 0..4 {
            for cc in
                cubara_world::mesh::chunks_affected_by_edit([ground[0], ground[1] - dy, ground[2]])
            {
                if !expected.contains(&cc) {
                    expected.push(cc);
                }
            }
        }
        let dirty = game.settle_dirty();
        assert_eq!(
            dirty.len(),
            expected.len(),
            "four edits, each chunk once: {dirty:?}"
        );
    }

    /// In the light of the world an edit names more than the chunks whose
    /// blocks it touches: every chunk its light reaches too, each once and
    /// after those (`docs/LIGHT.md` §5.5). A stone put in the air, well
    /// inside its chunk, touches that chunk alone; it shades what is under
    /// it and beside it, in the chunks round it too.
    #[test]
    fn an_edit_names_the_chunks_its_light_reaches() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let registry = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        let land = Arc::new(light::FactsCache::new(terrain, &registry));
        game.light_by(Some(Arc::clone(&land)));
        // The ground looked at lies on a corner of its chunk.
        let stone = [ground[0] + 3, ground[1] + 8, ground[2] + 3];
        let before = light::edit_facts(game.world(), &land, stone);

        game.server_mut().set_block(stone, terrain.stone);
        let dirty = game.settle_dirty();

        let after = light::edit_facts(game.world(), &land, stone);
        assert_ne!(before, after, "the stone stops light and is a top");
        let touched = cubara_world::mesh::chunks_affected_by_edit(stone).to_vec();
        assert_eq!(touched.len(), 1, "inside its chunk: {touched:?}");
        let lit = light::chunks_lit_by_edit(before.0, after.0, stone, (before.1, after.1));
        assert!(
            lit.iter().any(|cc| !touched.contains(cc)),
            "its light reaches a chunk its blocks do not touch: {lit:?}"
        );
        let mut expected = touched;
        for cc in lit {
            if !expected.contains(&cc) {
                expected.push(cc);
            }
        }
        assert_eq!(dirty, expected, "touched first, then lit, each once");
    }

    /// A change two blocks past a border makes the running water on this side
    /// of it anew, which reads that far, and nothing where no water runs.
    #[test]
    fn a_change_past_a_border_makes_the_water_that_reads_it_anew() {
        let (mut game, _) = game_looking_at_ground();
        let blocks = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        let named = |name: &str| blocks.id_of(name).expect(name);
        let (stone, brook) = (named("cubara:stone"), named("cubara:water_flowing_1"));
        // High over the land, in the middle of a layer of chunks.
        let mut edit = |x: i32, block| {
            let pos = [x, 408, 8];
            game.apply_effects(vec![Effect::Edit { pos, block }])
        };
        let [west, east] = [0, 1].map(|x| ChunkCoord::new(x, 25, 0));
        assert_eq!(edit(17, stone), [east], "no water runs there");
        edit(14, brook);
        assert_eq!(edit(17, BlockId::AIR), [east, west]);
        assert_eq!(edit(19, stone), [east], "further than it reads");
    }

    /// **What an edit lights and whose running water reads it, each chunk
    /// once.** A stone put two blocks past the border of a brook's chunk takes
    /// daylight from that chunk and is read by its sheet: named for the one, it
    /// is not named again for the other. Soil in its place is as dark, so then
    /// it is named for its water alone.
    #[test]
    fn an_edit_by_a_brook_names_each_chunk_once() {
        let (mut game, _) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let blocks = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        let named = |name: &str| blocks.id_of(name).expect(name);
        let land = Arc::new(light::FactsCache::new(terrain, &blocks));
        game.light_by(Some(Arc::clone(&land)));
        // High over the land, in the middle of a layer of chunks.
        let edit = |game: &mut Game, x: i32, block| {
            let pos = [x, 408, 8];
            game.apply_effects(vec![Effect::Edit { pos, block }])
        };
        let [west, east] = [0, 1].map(|x| ChunkCoord::new(x, 25, 0));
        edit(&mut game, 14, named("cubara:water_flowing_1"));

        let at = [17, 408, 8];
        let before = light::edit_facts(game.world(), &land, at);
        let dirty = edit(&mut game, at[0], terrain.stone);
        let after = light::edit_facts(game.world(), &land, at);
        let lit = light::chunks_lit_by_edit(before.0, after.0, at, (before.1, after.1));
        assert!(lit.contains(&west), "the brook's chunk is lit: {lit:?}");
        let mut expected = vec![east];
        expected.extend(lit.into_iter().filter(|cc| *cc != east));
        assert_eq!(dirty, expected, "for its light, and once");

        let dirty = edit(&mut game, at[0], named("cubara:soil"));
        assert_eq!(dirty, [east, west], "for its water alone");
    }

    /// A batch of one chunk's blocks (`docs/WATER_FLOW.md` D21) lands whole in the
    /// replica, and names every chunk whose mesh it can change once: its own, and
    /// those across the borders its blocks lie on.
    #[test]
    fn a_batch_of_edits_reaches_the_replica_and_names_each_chunk_once() {
        let (mut game, ground) = game_looking_at_ground();
        let chunk = ChunkCoord::from_block(ground[0], ground[1] - 40, ground[2]);
        let [x, y, z] = chunk.world_block();
        // The whole layer at the bottom of the chunk, and one block in its middle.
        let layer = (0..256).map(|n| [x + n % 16, y, z + n / 16]);
        let blocks: Vec<[i32; 3]> = layer.chain([[x + 7, y + 7, z + 7]]).collect();
        let cell = |&pos: &[i32; 3]| (ChunkCoord::local_index(pos), BlockId::STONE);
        let batch = Effect::Edits {
            chunk,
            cells: blocks.iter().map(cell).collect(),
        };
        let dirty = game.apply_effects(vec![batch]);

        let terrain = game.server().terrain.expect("assets are set");
        for [x, y, z] in blocks {
            let block = game.world().block_at(x, y, z, terrain);
            assert_eq!(block, BlockId::STONE, "{x} {y} {z}");
        }
        // Beside it and below it: nine in its own layer of chunks, nine under it.
        let named: std::collections::BTreeSet<ChunkCoord> = dirty.iter().copied().collect();
        assert_eq!((dirty.len(), named.len()), (18, 18), "{dirty:?}");
        assert!(named.contains(&chunk));
        let above = ChunkCoord::new(chunk.x, chunk.y + 1, chunk.z);
        assert!(!named.contains(&above), "nothing touches the chunk above");
    }

    /// **A batch that changes nothing asks where no daylight falls**
    /// (`docs/LIGHT.md` §5.5; `light::EditLight`). A server sends a chunk's
    /// blocks again when a player comes back to it, a layer at a time, and
    /// the replica has them already: that names the chunks its blocks touch
    /// and none for its light, and works out no column's tops. A layer that
    /// does change is asked about once before and once after, not twice a
    /// block.
    #[test]
    fn a_batch_that_changes_nothing_asks_for_no_tops() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let registry = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        let land = Arc::new(light::FactsCache::new(terrain, &registry));
        game.light_by(Some(Arc::clone(&land)));
        // A whole layer of a chunk in the air over the ground.
        let chunk = ChunkCoord::from_block(ground[0], ground[1] + 40, ground[2]);
        let [x, y, z] = chunk.world_block();
        let layer = || Effect::Edits {
            chunk,
            cells: (0..256)
                .map(|n| [x + n % 16, y + 5, z + n / 16])
                .map(|pos| (ChunkCoord::local_index(pos), terrain.stone))
                .collect(),
        };

        let first = game.apply_effects(vec![layer()]);
        assert_eq!(
            land.edit_walks(),
            2,
            "a layer into the air: its chunk column's tops before, and after"
        );
        let again = game.apply_effects(vec![layer()]);
        assert_eq!(land.edit_walks(), 2, "the same layer again asked for tops");
        // Its own chunk and the eight beside it, whose borders it lies on.
        assert_eq!(again.len(), 9, "{again:?}");
        assert!(
            first.len() > again.len(),
            "the layer shades more chunks than it touches: {first:?}"
        );

        // Two chunks' layers that come together are one batch too: one over
        // the other, their chunk column is asked about once, not once each.
        let column = ChunkCoord::new(chunk.x + 3, chunk.y, chunk.z);
        let over = [column, ChunkCoord::new(column.x, column.y + 1, column.z)];
        game.apply_effects(
            over.map(|chunk| {
                let [x, y, z] = chunk.world_block();
                Effect::Edits {
                    chunk,
                    cells: (0..256)
                        .map(|n| [x + n % 16, y + 5, z + n / 16])
                        .map(|pos| (ChunkCoord::local_index(pos), terrain.stone))
                        .collect(),
                }
            })
            .to_vec(),
        );
        assert_eq!(
            land.edit_walks(),
            4,
            "two layers of one column in one batch"
        );
    }

    /// **Running water relights what it covers and what it uncovers**
    /// (`docs/LIGHT.md` §5.5, `docs/WATER_FLOW.md` §6.3). Water takes a level a
    /// block, so what runs over the ground and what drains from it both change
    /// the light round them, further than the chunks whose faces they change.
    #[test]
    fn running_water_relights_what_it_covers_and_uncovers() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let registry = Arc::clone(&game.assets.as_ref().expect("assets are set").blocks);
        game.light_by(Some(Arc::new(light::FactsCache::new(terrain, &registry))));
        let pour = [ground[0], ground[1] + 3, ground[2]];
        let water = |world: &World| -> std::collections::BTreeSet<[i32; 3]> {
            let edits = world.edits().filter(|&(_, block)| terrain.is_water(block));
            edits.map(|(pos, _)| pos).collect()
        };
        for (source, what) in [(terrain.water, "covers"), (BlockId::AIR, "uncovers")] {
            game.server_mut().set_block(pour, source);
            // The source itself is an edit like any other; what follows it is
            // the water's own.
            for _ in 0..60 {
                if !game.advance(TICK_DT).is_empty() {
                    break;
                }
            }
            let mut before = water(game.world());
            let (mut named, mut touched) = (
                std::collections::BTreeSet::new(),
                std::collections::BTreeSet::new(),
            );
            for _ in 0..240 {
                named.extend(game.advance(TICK_DT));
                let after = water(game.world());
                for &pos in before.symmetric_difference(&after) {
                    touched.extend(cubara_world::mesh::chunks_affected_by_edit(pos));
                }
                before = after;
            }
            assert!(!touched.is_empty(), "no water ran as it {what}");
            assert!(
                named.difference(&touched).next().is_some(),
                "water that {what} relit nothing: {named:?}"
            );
        }
    }

    /// `docs/WATER_FLOW.md` §6.3 (T41): the water runs on the server alone. The
    /// replica is told of every block and has nothing of its own waiting to run.
    #[test]
    fn the_replica_shows_running_water_and_runs_none() {
        let (mut game, ground) = game_looking_at_ground();
        let blocks = game.server().terrain.expect("assets are set");
        let pour = [ground[0], ground[1] + 3, ground[2]];
        game.server_mut().set_block(pour, blocks.water);
        assert!(
            !game.server().world.fluids().is_empty(),
            "nothing is to run"
        );
        let mut told = 0;
        for _ in 0..240 {
            told += usize::from(!game.advance(1.0 / 60.0).is_empty());
            assert!(game.world().fluids().is_empty(), "the replica runs water");
        }
        let water = |world: &World| {
            let edits = world.edits().filter(|&(_, block)| blocks.is_water(block));
            edits.collect::<Vec<_>>()
        };
        let shown = water(game.world());
        assert_eq!(shown, water(&game.server().world));
        assert!(shown.len() > 20 && told > 5, "{} blocks", shown.len());
    }

    /// The furnace screen is drawn from the **replica**, so a furnace smelting
    /// away has to be replicated every tick it changes -- otherwise the panel
    /// would freeze the moment it opened.
    ///
    /// This is the block-entity half of §8.3 doing real work rather than being
    /// a message type nobody sends.
    #[test]
    fn a_smelting_furnace_updates_the_clients_screen_through_block_entity_effects() {
        let (mut game, _) = game_looking_at_ground();
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        let log = item(&game, "cubara:oak_log");
        edit_furnace(&mut game, pos, |f| {
            f.input = Some((raw, 1));
            f.fuel = Some((log, 4));
        });

        let before = game.open_furnace().expect("open");
        for _ in 0..210 {
            game.advance(TICK_DT);
        }
        let after = game.open_furnace().expect("still open");

        assert_ne!(
            before, after,
            "the client's copy of the furnace moved with the server's"
        );
        assert_eq!(
            after,
            game.server().world.furnace_at(pos).copied().unwrap(),
            "and matches it exactly"
        );
    }

    /// The join handshake (§8.3): a replica with nothing in it is brought up to
    /// date from a snapshot, not from a delta -- because there is no delta from
    /// a world it has never seen.
    ///
    /// Driven the way a load does it, since that is the one thing today that
    /// replaces a world wholesale.
    #[test]
    fn a_snapshot_rebuilds_a_replica_that_has_seen_nothing() {
        let (mut game, ground) = game_looking_at_ground();
        let terrain = game.server().terrain.expect("assets are set");
        let pos = open_a_furnace(&mut game);
        let raw = item(&game, "cubara:raw_iron");
        edit_furnace(&mut game, pos, |f| f.input = Some((raw, 2)));
        game.server_mut().set_block(ground, BlockId::AIR);
        game.settle();

        // Throw the replica away, exactly as a load does, and rejoin.
        let seed = game.server().world.seed();
        game.world = Arc::new(cubara_server::assets::world(seed));
        assert!(
            game.world()
                .is_solid_at(ground[0], ground[1], ground[2], terrain),
            "the fresh replica has the untouched terrain"
        );
        game.resync();

        assert!(
            !game
                .world()
                .is_solid_at(ground[0], ground[1], ground[2], terrain),
            "the snapshot carried the edit"
        );
        assert_eq!(
            game.world().furnace_at(pos).copied(),
            game.server().world.furnace_at(pos).copied(),
            "and the block entity"
        );
    }

    /// Playing must keep the two worlds in step. Mine a block by holding the
    /// button, the way the game does, and the replica ends up agreeing with the
    /// server about every edit in the chunk.
    #[test]
    fn mining_through_the_action_path_keeps_the_two_worlds_in_step() {
        let (mut game, _) = game_looking_at_ground();
        stand_over(&mut game, "cubara:stone");
        hold(&mut game, "cubara:stone_pick");
        let ticks = break_ticks(&game, "cubara:stone", "cubara:stone_pick");
        mine_for(&mut game, ticks * 3).expect("it broke");

        let server_edits: Vec<_> = game.server().world.edits().collect();
        let client_edits: Vec<_> = game.world().edits().collect();
        assert_eq!(
            server_edits, client_edits,
            "the replica saw every edit the server made, and no others"
        );
    }

    /// What the window's HUD is told of the breath (issue #343): nothing
    /// while it is full, and what is left of it while it is not -- as the
    /// client has it, which it learns from the host. Half a breath set on
    /// the host is five bubbles on this client's screen; a few seconds of
    /// ticks in the air and they are gone again.
    #[test]
    fn the_hud_is_told_the_breath_only_while_it_is_below_full() {
        let mut game = Game::new();
        game.settle();
        assert_eq!(game.breath_view(), None, "a full breath shows nothing");

        game.host_player_mut().breath = 450;
        game.settle();
        let view = game.breath_view().expect("half a breath is on screen");
        assert_eq!(view.full, cubara_sim::MAX_BREATH as u16);
        // 450, and a tick's refill more if the host ticked the player
        // before it told the client.
        assert!((450..=454).contains(&view.left), "{view:?}");
        assert_eq!(view.bubbles(10), if view.left == 450 { 5 } else { 6 });

        // The refill is 113 ticks from 450; 200 frames of a tick each.
        for _ in 0..200 {
            game.advance(TICK_DT);
        }
        assert_eq!(game.host_player().breath, cubara_sim::MAX_BREATH);
        assert_eq!(game.breath_view(), None, "and they go when it is back");
    }

    /// Hold W, open the console, release W (the console swallows the release),
    /// close it: the player must not still be walking.
    #[test]
    fn a_key_held_when_a_screen_opens_is_not_stuck_after_it_closes() {
        let mut game = Game::new();
        game.key_input(KeyCode::KeyW, true);
        game.key_input(KeyCode::Space, true);
        game.open_console();
        game.advance(TICK_DT);
        // The console eats the release: it never reaches `key_input`.
        game.console_cancel();
        game.advance(TICK_DT);
        assert!(!game.forward && !game.up, "a held key survived the screen");
        // A key pressed after the screen opened is held normally.
        game.key_input(KeyCode::KeyW, true);
        game.advance(TICK_DT);
        assert!(game.forward);
    }

    /// Hold the break button, open a screen, release it there: nothing is dug.
    #[test]
    fn mining_stops_when_a_screen_opens() {
        let mut game = Game::new();
        game.set_breaking(true);
        game.toggle_pause();
        game.advance(TICK_DT);
        assert!(
            !game.breaking,
            "the break button stayed held under a screen"
        );
    }

    /// Losing focus lets go of everything held.
    #[test]
    fn release_held_input_lets_go_of_keys_and_the_break_button() {
        let mut game = Game::new();
        game.key_input(KeyCode::KeyA, true);
        game.key_input(KeyCode::ShiftLeft, true);
        game.set_breaking(true);
        game.release_held_input();
        assert!(!game.left && !game.down && !game.breaking);
    }

    #[test]
    fn toggle_pause_refuses_while_the_inventory_or_console_is_open() {
        let mut game = Game::new();
        game.inventory_open = true;
        game.toggle_pause();
        assert!(!game.pause_open(), "the inventory was open");

        game.inventory_open = false;
        game.console = Some("/".to_string());
        game.toggle_pause();
        assert!(!game.pause_open(), "the console was open");

        game.console = None;
        game.toggle_pause();
        assert!(game.pause_open(), "nothing else was open");
        game.toggle_pause();
        assert!(!game.pause_open(), "a second press closes it again");
    }

    #[test]
    fn open_console_starts_at_the_prompt_and_closes_the_pause_menu() {
        let mut game = Game::new();
        game.pause_open = true;

        game.open_console();

        assert_eq!(game.console(), Some("/"));
        assert!(
            !game.pause_open(),
            "the console replaces the pause menu, not stacks on top of it"
        );
    }

    #[test]
    fn open_console_refuses_while_the_inventory_is_open() {
        let mut game = Game::new();
        game.inventory_open = true;
        game.open_console();
        assert_eq!(
            game.console(),
            None,
            "typing a command over the inventory would fight its own keys"
        );
    }

    #[test]
    fn a_command_pasted_with_its_slash_has_one() {
        let mut game = Game::new();
        game.open_console();
        "/tp 1 2 3\r\n".chars().for_each(|c| game.console_push(c));
        assert_eq!(game.console(), Some("/tp 1 2 3"));
        "/x".chars().for_each(|c| game.console_push(c));
        assert_eq!(game.console(), Some("/tp 1 2 3/x"), "a later slash is text");
        "é".repeat(9_999).chars().for_each(|c| game.console_push(c));
        assert!(game
            .console()
            .is_some_and(|text| text.len() <= MAX_CONSOLE + 1));
    }

    #[test]
    fn console_backspace_never_deletes_the_prompt() {
        let mut game = Game::new();
        game.open_console();
        game.console_push('t');
        assert_eq!(game.console(), Some("/t"));
        game.console_backspace();
        assert_eq!(game.console(), Some("/"));
        // One more: the prompt itself must survive.
        game.console_backspace();
        assert_eq!(game.console(), Some("/"));
    }

    #[test]
    fn console_push_ignores_control_characters() {
        let mut game = Game::new();
        game.open_console();
        game.console_push('\r'); // Enter's own text representation
        game.console_push('t');
        game.console_push('\u{8}'); // Backspace's control character
        game.console_push('p');
        assert_eq!(
            game.console(),
            Some("/tp"),
            "only the printable characters a real key press adds should land"
        );
    }

    #[test]
    fn submitting_an_empty_console_sends_nothing() {
        let mut game = Game::new();
        game.open_console();
        // Just the prompt, or the prompt plus whitespace: neither is a command.
        game.console_submit();
        assert_eq!(game.console(), None, "submit always closes the console");

        game.open_console();
        game.console_push(' ');
        game.console_push(' ');
        game.console_submit();
        assert_eq!(game.console(), None);
        // Nothing to assert about what was sent -- `link` is `None` in this
        // fixture, so `act` is already a no-op; what this pins is that
        // `console_submit` doesn't panic or leave stale text behind on an
        // empty send.
    }

    #[test]
    fn set_creative_predicts_locally() {
        let mut game = Game::new();
        assert!(!game.is_creative());
        game.set_creative(true);
        assert!(
            game.is_creative(),
            "creative should be visible immediately, not only after a round trip"
        );
        game.set_creative(false);
        assert!(!game.is_creative());
    }

    /// `/seed` typed into the console comes back as a line on screen, and the
    /// line goes away again on its own.
    #[test]
    fn a_commands_answer_reaches_the_screen_and_then_leaves_it() {
        let mut game = game_with_assets();
        for c in "seed".chars() {
            // The console opens on `/` itself, so only what follows is typed.
            if game.console().is_none() {
                game.open_console();
            }
            game.console_push(c);
        }
        game.console_submit();
        assert_eq!(game.console_reply(), None, "nothing before the round trip");

        game.advance(TICK_DT);
        let seed = game.server().world.seed();
        assert_eq!(game.console_reply(), Some(format!("seed: {seed}").as_str()));

        for _ in 0..REPLY_TICKS - 2 {
            game.advance(TICK_DT);
        }
        assert!(game.console_reply().is_some(), "gone before five seconds");
        game.advance(TICK_DT);
        game.advance(TICK_DT);
        assert_eq!(game.console_reply(), None, "still there after five seconds");
    }

    #[test]
    fn a_tree_is_outlined_when_it_is_aimed_at() {
        let mut game = game_with_assets();
        game.advance(TICK_DT);
        let terrain = game.server().terrain();
        let log = game
            .server()
            .blocks_registry
            .as_ref()
            .unwrap()
            .id_of("cubara:oak_log")
            .unwrap();
        let from = game.host_player().pos;
        let [px, py, pz] = from.floor_block();
        let at = |x: i32, y: i32, z: i32| game.server().world.block_at(x, y, z, terrain);
        // The nearest generated trunk with two free cells beside it.
        let mut found = None;
        'out: for r in 0i32..160 {
            for dx in -r..=r {
                for dz in -r..=r {
                    if dx.abs().max(dz.abs()) != r {
                        continue;
                    }
                    let (x, z) = (px + dx, pz + dz);
                    for y in py - 24..py + 32 {
                        if at(x, y, z) == log
                            && (1..=3).all(|i| at(x, y, z + i) == cubara_voxel::BlockId::AIR)
                            && (1..=3).all(|i| at(x, y - 1, z + i) == cubara_voxel::BlockId::AIR)
                        {
                            found = Some([x, y, z]);
                            break 'out;
                        }
                    }
                }
            }
        }
        let trunk = found.expect("a tree within 160 blocks of the start");
        let half = cubara_voxel::Fixed::from_raw(cubara_voxel::fixed::ONE / 2);
        let eye = cubara_voxel::FixedVec3::new(
            cubara_voxel::Fixed::from_blocks(trunk[0]) + half,
            cubara_voxel::Fixed::from_blocks(trunk[1])
                + cubara_voxel::Fixed::from_raw(cubara_voxel::fixed::ONE * 3 / 4),
            cubara_voxel::Fixed::from_blocks(trunk[2] + 2) + half,
        );
        *game.host_player_mut() = Player::new(eye, Angle::ZERO, Angle::ZERO);
        game.server_mut().refresh_views();
        for _ in 0..3 {
            game.advance(TICK_DT);
        }
        assert_eq!(
            game.host_player().target,
            Some(trunk),
            "the server mines the trunk"
        );
        assert_eq!(
            game.selected_block(),
            Some(trunk),
            "no outline on the trunk aimed at"
        );
    }

    #[test]
    fn a_furnace_burns_after_new_world() {
        let dir = scratch_dir("new-world-furnace");
        let mut game = game_with_assets();
        let burns = |game: &mut Game| {
            for _ in 0..5 {
                game.advance(TICK_DT);
            }
            let [x, y, z] = game.host_player().pos.floor_block();
            let pos = [x + 2, y + 1, z];
            let furnace = game
                .server()
                .blocks_registry
                .as_ref()
                .unwrap()
                .id_of("cubara:furnace")
                .unwrap();
            game.server_mut().set_block(pos, furnace);
            game.server_mut().add_furnace(pos);
            let (raw, log) = (item(game, "cubara:raw_iron"), item(game, "cubara:oak_log"));
            edit_furnace(game, pos, |f| {
                f.input = Some((raw, 2));
                f.fuel = Some((log, 4));
            });
            for _ in 0..260 {
                game.advance(TICK_DT);
            }
            let f = *game.server().world.furnace_at(pos).unwrap();
            f.output.is_some()
        };
        assert!(burns(&mut game), "not even in the first world");
        let kept = game.new_world_in(&dir, 4242, "test").expect("replaced");
        let after = burns(&mut game);
        game.server_mut().save_to(&dir);
        let mut again = game_with_assets();
        assert!(again.load_from(&dir));
        let reopened = burns(&mut again);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kept);
        assert!(after, "no furnace burns after New World");
        assert!(reopened, "nor after closing and opening it");
    }

    /// O: after a jump (`/tp`, a death) every frame is drawn from where you
    /// were or from where you are, none from in between.
    #[test]
    fn no_frame_is_drawn_from_halfway_a_jump() {
        let mut game = game_with_assets();
        for _ in 0..60 {
            game.advance(TICK_DT);
        }
        let from = game.camera_pose().eye;
        command(&mut game, "tp 2792 400 1792");
        let to = glam::DVec3::new(2792.0, 400.0, 1792.0);
        let mut halfway = Vec::new();
        for _ in 0..12 {
            // Four frames a tick: a display of 240 Hz.
            game.advance(TICK_DT / 4.0);
            let eye = game.camera_pose().eye;
            let far = |p: glam::DVec3| (eye.x - p.x).abs() > 8.0;
            if far(from) && far(to) {
                halfway.push(eye.to_array().map(|v| v.round()));
            }
        }
        assert!(halfway.is_empty(), "{} frames in between", halfway.len());
    }

    /// a change somebody else made, heard of at the moment of a click, is
    /// among what is drawn again.
    #[test]
    fn a_change_heard_of_at_a_click_is_drawn_again() {
        let cfg = Config {
            world: std::path::PathBuf::from("cubara-nonexistent-together"),
            autosave_ticks: 0,
            ..Config::default()
        };
        let mut s = Session::open(&cfg);
        let mut game = game_with_assets();
        game.join_over(s.attach()).expect("joined");
        for _ in 0..10 {
            game.advance(TICK_DT);
            s.advance(1, &cfg);
        }
        let [x, y, z] = game.me.player().pos.floor_block();
        let stone = s.server.terrain().stone;
        let mut lost = Vec::new();
        for (n, click) in [(0, "none"), (1, "place"), (2, "furnace")] {
            let at = [x + 3 + n, y + 3, z];
            s.server.set_block(at, stone);
            s.advance(1, &cfg);
            // The window's events come first, then the frame.
            match click {
                "place" => game.place_block(),
                "furnace" => game.click_furnace([x, y, z], PanelSlotKind::Fuel, 0),
                _ => {}
            }
            let dirty = game.advance(TICK_DT);
            let heard = game.world().block_at(at[0], at[1], at[2], game.terrain()) == stone;
            let drawn = dirty.contains(&ChunkCoord::from_block(at[0], at[1], at[2]));
            if heard && !drawn {
                lost.push(click);
            }
        }
        assert!(lost.is_empty(), "never drawn after a click: {lost:?}");
    }

    /// who dies far away and comes back at the start is not left standing
    /// where they died.
    #[test]
    fn who_goes_out_of_sight_is_not_left_standing() {
        let cfg = Config {
            world: std::path::PathBuf::from("cubara-nonexistent-together"),
            autosave_ticks: 0,
            ..Config::default()
        };
        let mut s = Session::open(&cfg);
        let (mut a, mut b) = (game_with_assets(), game_with_assets());
        a.join_over(s.attach()).expect("a joins");
        b.join_over(s.attach()).expect("b joins");
        // (The ground there stands at 301 on the land of world version 9; from
        // 330, as it was, the fall is one nobody walks away from.)
        for g in [&mut a, &mut b] {
            command(g, "tp 4000 304 1792");
        }
        let go = |a: &mut Game, b: &mut Game, s: &mut Session, ticks: u32| {
            for _ in 0..ticks {
                a.advance(TICK_DT);
                b.advance(TICK_DT);
                s.advance(1, &cfg);
            }
        };
        go(&mut a, &mut b, &mut s, 300);
        let sees = |g: &Game| {
            g.others
                .drawn(1.0)
                .into_iter()
                .map(|(id, p)| (id, p.pos))
                .collect::<Vec<_>>()
        };
        assert_eq!(sees(&a).len(), 1, "they stand side by side");
        s.server.sim.player_mut(b.me_id).take_damage(255);
        go(&mut a, &mut b, &mut s, 300);
        assert!(sees(&a).is_empty(), "the dead is still standing there");
        // And seen again when they are back.
        command(&mut b, "tp 4000 304 1792");
        go(&mut a, &mut b, &mut s, 300);
        assert_eq!(sees(&a).len(), 1, "back again and not seen");
    }

    fn command(game: &mut Game, text: &str) {
        if game.inventory_open() {
            game.toggle_inventory();
        }
        game.open_console();
        for c in text.chars() {
            game.console_push(c);
        }
        game.console_submit();
    }

    /// The window's own game saves itself as often as a server does, so a crash
    /// or an empty battery costs minutes and not the evening.
    #[test]
    fn the_windows_own_game_saves_itself_every_five_minutes() {
        let game = Game::new();
        assert_eq!(game.cfg.autosave_ticks, 60 * 60 * 5);
    }

    #[test]
    fn a_world_kept_aside_is_said_on_the_screen() {
        let dir = scratch_dir("said-on-screen");
        let mut old = game_with_assets();
        old.server_mut().save_to(&dir);
        let level = dir.join("level.ron");
        let version = format!("worldgen_version: {}", cubara_world::WORLDGEN_VERSION);
        let text = std::fs::read_to_string(&level).unwrap();
        std::fs::write(
            &level,
            text.replacen(&version, "worldgen_version: 999999", 1),
        )
        .unwrap();

        let mut game = game_with_assets();
        assert!(!game.load_from(&dir));
        let said = game.console_reply().unwrap_or_default().to_owned();
        let kept = dir.with_file_name(format!(
            "{}-unloaded-1",
            dir.file_name().unwrap().to_string_lossy()
        ));
        let name = kept.file_name().unwrap().to_string_lossy().into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kept);
        assert!(said.contains(&name), "the screen says {said:?}");
    }
}

#[cfg(test)]
mod connect_tests {
    use super::*;

    /// A client leaves its own world and joins one running elsewhere.
    ///
    /// Driven against a `Session` in this process rather than a spawned binary:
    /// what is being checked is that `Game` can live with no host at all, and a
    /// local link proves that as well as a socket does while keeping the test
    /// deterministic. `crates/server/tests/two_processes.rs` is where a real
    /// socket is exercised.
    fn hosted_elsewhere() -> (Session, Config) {
        let cfg = Config {
            world: std::path::PathBuf::from("cubara-nonexistent-connect-fixture"),
            autosave_ticks: 0,
            ..Config::default()
        };
        (Session::open(&cfg), cfg)
    }

    /// A joined client is in somebody else's world. It cannot replace it, and
    /// it writes nothing to its own saves trying.
    #[test]
    fn a_joined_client_cannot_start_a_new_world() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();
        game.join_over(remote.attach()).expect("joined");
        game.toggle_pause();
        assert!(!game.press_new_world());
        assert!(
            !game.press_new_world(),
            "a joined client confirmed a new world"
        );
        let dir = std::env::temp_dir().join("cubara-new-world-joined-client");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(game.new_world_in(&dir, 7, "test"), None);
        assert!(!dir.exists(), "a joined client wrote a save");
        assert_eq!(game.world().seed(), remote.server.world.seed());
    }

    fn a_client() -> Game {
        let mut game = Game::new();
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        game.set_assets(
            std::sync::Arc::new(cubara_render::load_registry()),
            items,
            recipes,
        );
        game
    }

    /// Closing the inventory is **refused** while the crafting grid cannot
    /// empty, and refusing it is what stops items being eaten.
    ///
    /// `Crafting::close` reports whether everything fitted. Ignoring that answer
    /// and closing anyway narrows the grid back to 2x2, which drops whatever is
    /// in the outer cells — silently, with no message and nothing on the floor.
    ///
    /// Found by `scripts/check-tests-can-fail.sh`: the guard was there and
    /// nothing could see it removed.
    #[test]
    fn the_inventory_refuses_to_close_on_a_grid_that_cannot_empty() {
        let mut game = a_client();
        let items = load_item_registry();
        let plank = items.id_of("cubara:plank").expect("plank is an item");
        // **Full** stacks. A first version filled every slot with a stack of
        // one, and the grid emptied fine -- a plank stacks to 64, so there was
        // room for it in any of them. "The inventory is full" means no slot can
        // take another of this item, not that every slot is occupied.
        let full = items
            .new_stack(plank, items.max_stack(plank))
            .expect("a full stack");
        let stack = items.new_stack(plank, 1).expect("a stack");
        {
            let inv = &mut game.me.player_mut().inventory;
            for i in 0..cubara_sim::SLOT_COUNT {
                inv.set_slot(i, Some(full));
            }
        }
        // A bench-sized grid with something in a cell only 3x3 has.
        {
            let crafting = &mut game.me.player_mut().crafting;
            crafting.set_width(3);
            crafting.set_cell(8, Some(stack));
        }
        game.inventory_open = true;

        game.toggle_inventory();

        assert!(
            game.inventory_open(),
            "the screen closed over a grid that could not empty"
        );
        assert_eq!(
            game.me.player().crafting.cell(8),
            Some(stack),
            "the item in the grid was eaten by closing the screen"
        );
    }

    /// Joining replaces the world, and **drops the host**: a machine that has
    /// connected somewhere is not also simulating a world nobody is in.
    #[test]
    fn joining_a_server_gives_up_the_one_this_client_was_hosting() {
        let (mut remote, cfg) = hosted_elsewhere();
        let mut game = a_client();
        assert!(game.host.is_some(), "a fresh client hosts its own world");

        let link = remote.attach();
        game.join_over(link).expect("the handshake is accepted");

        assert!(
            game.host.is_none(),
            "a connected client kept hosting a second world"
        );
        assert_eq!(
            game.world().seed(),
            remote.server.world.seed(),
            "the client generates the server's world, from the seed it was sent"
        );
        let _ = cfg;
    }

    /// Closing the window or pressing F5 on a joined client saves nothing and
    /// does not panic (`server()` is host-only).
    #[test]
    fn a_joined_client_can_save_without_panicking() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();
        game.join_over(remote.attach()).expect("joined");
        assert!(!game.hosting());
        game.save();
    }

    /// Cracks are drawn from the host's count, which a joined client does not
    /// have. It must draw nothing -- `server()` would panic.
    #[test]
    fn a_joined_client_has_no_cracks_rather_than_a_crash() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();
        let link = remote.attach();
        game.join_over(link).expect("joined");
        game.set_breaking(true);
        assert_eq!(game.cracking(), None);
    }

    /// The id comes from the server, not from an assumption.
    #[test]
    fn a_joined_client_drives_the_player_the_server_named() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();

        let link = remote.attach();
        game.join_over(link).expect("joined");

        assert_ne!(
            game.me_id,
            PlayerId::LOCAL,
            "the joining client was handed the host's own player"
        );
        assert!(
            remote.server.sim.get(game.me_id).is_some(),
            "the id the client believes is its own is not a player on the server"
        );
    }

    /// **Who joins walks on the server's land**: its climate, its grounds and its trees, all
    /// of which the client makes itself from the seed it is told. A land of the seed alone
    /// has grass where the server has sand, and no wood where the others stand in one.
    #[test]
    fn a_joined_client_has_the_servers_land() {
        let (mut remote, _cfg) = hosted_elsewhere();
        remote.server.new_world(4711);
        let mut game = a_client();
        game.join_over(remote.attach()).expect("joined");
        let (theirs, ours) = (remote.server.world.worldgen(), game.world().worldgen());
        assert_eq!((theirs.seed(), ours.seed()), (4711, 4711));
        assert!(
            theirs.surfaces().is_some() && theirs.wood().is_some(),
            "a dedicated server without the ten lands"
        );
        assert!(ours == theirs, "another land");
        // And block for block, in columns across some 60 km: several lands, many woods.
        let [at_theirs, at_ours] = [remote.server.terrain(), game.terrain()];
        let (mut kinds, mut trees) = (std::collections::BTreeSet::new(), 0);
        for i in 0..400 {
            let (x, z) = (i * 131 - 26_000, 15_000 - i * 71);
            let ground = theirs.surface_height(x, z);
            for y in ground - 1..ground + 12 {
                let theirs = theirs.block_at(x, y, z, at_theirs);
                assert_eq!(ours.block_at(x, y, z, at_ours), theirs, "({x}, {y}, {z})");
                kinds.extend(theirs.filter(|_| y == ground).map(|block| block.0));
                trees += u32::from(y > ground && theirs.is_some());
            }
        }
        println!("grounds {kinds:?}, {trees} blocks of trees");
        assert!(kinds.len() > 3 && trees > 100, "{kinds:?}, {trees} blocks");
    }

    /// The hour is the server's: a client that joins a world a while old
    /// reads its tick, and runs on by the frame's time while nothing arrives.
    #[test]
    fn the_client_follows_the_servers_clock() {
        let (mut remote, cfg) = hosted_elsewhere();
        remote.server.sim.tick = 100_000;
        let mut game = a_client();
        game.join_over(remote.attach()).expect("joined");
        // Before anything else has come: the first frame has the right hour.
        assert_eq!(game.clock_ticks(), 100_000.0, "the welcome's hour");

        remote.advance(1, &cfg);
        game.advance(TICK_DT);
        let joined_at = game.clock_ticks();
        assert_eq!(joined_at, 100_001.0, "the server's tick was not kept");

        // A second in frames, with the server silent.
        for _ in 0..60 {
            game.advance(TICK_DT);
        }
        let ran = game.clock_ticks() - joined_at;
        assert!((ran - 60.0).abs() < 1e-3, "the clock ran {ran} ticks");

        // The server's word wins over the client's own count.
        remote.advance(1, &cfg);
        game.advance(TICK_DT);
        assert_eq!(game.clock_ticks(), 100_002.0);
    }

    /// A loaded world's first frame is of its own hour, not of a new world's:
    /// no tick has run yet when it is drawn.
    #[test]
    fn a_loaded_world_starts_at_the_hour_it_was_saved_at() {
        let dir = std::env::temp_dir().join(format!("cubara-hour-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut game = a_client();
        game.server_mut().sim.tick = 70_000;
        game.server_mut().save_to(&dir).expect("saved");
        let mut fresh = a_client();
        assert!(fresh.load_from(&dir));
        assert_eq!(fresh.clock_ticks(), 70_000.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What was dug and built before a client came reaches it, though the
    /// server sends that right behind its welcome and only once.
    #[test]
    fn a_joining_client_keeps_what_came_with_the_welcome() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();
        let terrain = game.server().terrain.expect("assets are set");
        // Over the spawn, which is the same place in both worlds.
        let [x, y, z] = game.me.player().pos.to_f32().map(|v| v.floor() as i32);
        let at = [x, y + 6, z];
        Arc::make_mut(&mut remote.server.world).set_block(at[0], at[1], at[2], terrain.stone);
        game.join_over(remote.attach()).expect("joined");
        let seen = game.world().block_at(at[0], at[1], at[2], terrain);
        assert_eq!(seen, terrain.stone);
    }

    /// **Whoever joins later stands in the light of the torches that are there**,
    /// cell for cell the light in the server's own world, and in the dark once
    /// the torch is dug. No light is sent and none is saved: each works it out
    /// from the blocks it has, so a torch that is not told is a room that is dark
    /// for him alone.
    #[test]
    fn a_client_that_joins_later_stands_in_the_same_light() {
        use cubara_voxel::{BlockId, Face};
        let (mut remote, cfg) = hosted_elsewhere();
        let mut game = a_client();
        let assets = game.assets.as_ref().expect("assets are set");
        let (terrain, registry) = (assets.terrain, Arc::clone(&assets.blocks));
        let land = light::FactsCache::new(terrain, &registry);
        // A closed room of stone over the spawn, which is the same place in both
        // worlds, with a torch against its west wall.
        const SIDE: i32 = 7;
        let [x, y, z] = game.me.player().pos.to_f32().map(|v| v.floor() as i32);
        let cells = (0..SIDE.pow(3)).map(|i| [i % SIDE, i / SIDE % SIDE, i / SIDE / SIDE]);
        let at = |d: [i32; 3]| [x - 3 + d[0], y + 6 + d[1], z - 3 + d[2]];
        let (inside, shell): (Vec<_>, Vec<_>) =
            cells.partition(|d| d.iter().all(|v| (1..SIDE - 1).contains(v)));
        for (cells, block) in [(&shell, terrain.stone), (&inside, BlockId::AIR)] {
            for &d in cells {
                remote.server.set_block(at(d), block);
            }
        }
        let torch = registry.id_of("cubara:torch").expect("a torch");
        let torch = registry.torch_on(torch, Face::PosX).expect("on a wall");
        remote.server.set_block(at([1, 3, 3]), torch);
        let light_in = |world: &World| -> Vec<u8> {
            let mut room = light::LightRoom::default();
            let light = inside
                .iter()
                .map(|&d| light::light_at(world, &land, at(d), &mut room));
            light.map(|light| light.block).collect()
        };

        game.join_over(remote.attach()).expect("joined");
        let theirs = light_in(&remote.server.world);
        assert!(theirs.contains(&14) && !theirs.contains(&0), "{theirs:?}");
        assert_eq!(light_in(game.world()), theirs, "what the server has");

        remote.server.set_block(at([1, 3, 3]), BlockId::AIR);
        remote.advance(1, &cfg);
        game.advance(TICK_DT);
        let dark = vec![0; inside.len()];
        assert_eq!(light_in(game.world()), dark, "once it is dug");
    }

    /// A server whose assets are not ours is refused, and the refusal says which.
    ///
    /// Ids cross the wire raw, so a mismatch is not a cosmetic difference: every
    /// id from the first differing name onward means something else, and stone
    /// arrives as iron. Refusing is the only honest answer, and naming the
    /// registry is the difference between a minute and an evening.
    #[test]
    fn a_server_with_different_assets_is_refused_by_name() {
        let (mut remote, _cfg) = hosted_elsewhere();
        let mut game = a_client();

        // Pretend this client's item table is not the server's.
        let wrong = cubara_voxel::ItemRegistry::from_defs(vec![(
            std::path::PathBuf::from("x.ron"),
            cubara_voxel::ItemDef {
                name: "cubara:not_a_real_item".to_string(),
                max_stack: 64,
                durability: None,
                tier: 0,
                speed: None,
                tool: None,
                burn_ticks: None,
                rarity: cubara_voxel::Rarity::Common,
                places: None,
                group: None,
            },
        )])
        .expect("valid");
        game.assets.as_mut().unwrap().items = wrong;

        let link = remote.attach();
        let err = game
            .join_over(link)
            .expect_err("a mismatch must be refused");
        assert!(
            err.contains("items"),
            "the refusal must say which registry differs; got {err:?}"
        );
        assert!(
            game.host.is_some(),
            "a refused join must leave this client hosting the world it had"
        );
    }
}
