//! Cubara — entry point.
//!
//! Owns the window and event loop; all GPU work lives in `cubara_render`. Forwards
//! keyboard + mouse input to [`Game`] (WASD to move, Space to jump and, held in
//! water, to swim up (#343), mouse to look,
//! F4 toggles Spectator (a camera that flies through everything while the body
//! waits, #305; the wheel sets how fast), 1-9 or the wheel pick a hotbar slot,
//! Esc opens the pause menu (or closes whatever screen is open -- inventory,
//! pause, console), a click takes the cursor
//! back, F11 or Alt+Enter toggles fullscreen). Survival and Creative both walk
//! under gravity; Spectator flies (Space/Shift up/down, no collision) inside
//! the same sim (`docs/PHASE1_ARCHITECTURE.md` §10).
//!
//! T or `/` opens the command console, where Ctrl+V pastes (`/tp`, `/give`, `/gamemode`, `/seed` --
//! `ROADMAP.md`'s phase 3 note); `C` in the pause menu switches survival/creative -- creative walks too,
//! takes no damage, and has unlimited blocks (owner's calls, 2026-09-18 and
//! 2026-11-09).

mod arena_capacity;
mod bench;
mod biomes;
mod caps;
mod capture;
mod clipboard;
mod day;
#[cfg(test)]
mod far_census;
#[cfg(test)]
mod far_census_horizon;
mod far_streaming;
mod far_trees;
#[cfg(test)]
mod far_trees_census;
mod flight;
mod fluid_cost;
#[cfg(test)]
mod fog_edge;
mod frame_work;
mod full_speed;
mod game;
/// One lock around every GPU test's device, from creation to teardown: the
/// render crate's, the one copy (issues #265, #412, #475). Cargo runs this
/// binary's tests on several threads, and the Vulkan loader's instance and
/// device bookkeeping is not thread-safe.
#[cfg(test)]
#[path = "../../render/tests/common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[cfg(test)]
mod late_cover;
mod late_nodes;
mod lod_motion;
#[cfg(test)]
mod lod_probe;
#[cfg(test)]
mod mountain_pixels;
mod options;
mod paths;
mod present;
mod reload;
mod ring_schedule;
mod screenshot;
mod settings;
#[cfg(test)]
mod still_ground;
mod streaming;
#[cfg(test)]
mod strip_standin;
mod threads;
mod tick_cost;
#[cfg(test)]
mod transition_study;
mod tries;
mod worldgen_cost;

use std::sync::Arc;

use cubara_render::{grab_cursor, HotbarView, Hud, PanelView, Profiler, Renderer};

use crate::biomes::Biomes;
use crate::capture::CaptureEvent;
use crate::game::{load_item_registry, load_ore_registry, load_recipe_book, Game};
use crate::streaming::NodeStreaming;

use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause,
    WindowEvent,
};

/// Touchpad scroll distance, in pixels, that counts as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 40.0;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

/// What a mouse button does while playing.
///
/// A named mapping rather than two `if`s in the event handler, so the one thing
/// somebody could silently swap back has a test. The owner asked for **right to
/// mine, left to place** -- the opposite of the genre's default -- and an
/// arrangement that unusual is exactly the kind a later refactor "corrects"
/// without noticing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hand {
    /// Held down for as long as the block is being dug (block 2.4b).
    Mine,
    /// A single press.
    Place,
}

/// What `button` does with the world. `None` for buttons that do nothing.
///
/// Only while the cursor is captured -- the inventory screen keeps the usual
/// meaning, where right-click is "take half". That is about a *slot* rather
/// than the world, and swapping it would make the screen disagree with every
/// other game's screen for no reason.
fn hand_for(button: MouseButton) -> Option<Hand> {
    match button {
        MouseButton::Right => Some(Hand::Mine),
        MouseButton::Left => Some(Hand::Place),
        _ => None,
    }
}

#[derive(Default)]
struct App {
    /// World + camera + what input does to them. The renderer draws it; it does
    /// not own it (`ARCHITECTURE.md` Rule 3).
    game: Game,
    renderer: Option<Renderer>,
    /// Which nodes are streamed in around the camera -- shares `renderer`'s
    /// lifecycle (both created together in `resumed`, since streaming exists
    /// to feed the renderer and needs its own `MeshAssets`).
    streaming: Option<NodeStreaming>,
    /// The far terrain beyond the voxels (`docs/PROPOSAL_FAR_VIEW.md`), same
    /// lifecycle as `streaming`.
    far: Option<far_streaming::FarStreaming>,
    /// Where the world and the settings live (`--world`, else the standard).
    paths: paths::SavePaths,
    /// `--biomes`: which land the world hosted here has (`biomes.rs`).
    biomes: Biomes,
    /// This PC's settings (`settings.rs`), read when the window opens.
    settings: settings::Settings,
    /// The options screen is open, over the pause menu.
    options_open: bool,
    /// A benchmark running in a child process (`--bench tune`), choosing the
    /// far-terrain quality that holds `target_fps`.
    tuning: Option<TuneChild>,
    /// The frame rate to hold: the monitor's refresh rate.
    target_fps: u32,
    /// Steps the quality down when frames miss the refresh rate while playing.
    frame_watch: Option<options::FrameWatch>,
    /// A server to join instead of hosting one, from `--connect <addr>`.
    ///
    /// Acted on in `resumed`, not here: joining needs the client's registries,
    /// and those exist only once the renderer has validated its textures. A
    /// failed join is fatal rather than a silent fall back to singleplayer --
    /// somebody who typed an address wants that world, and quietly giving them
    /// a different one is worse than saying no.
    connect_to: Option<String>,
    /// Whether the mouse is captured for first-person look (toggled with Escape).
    cursor_captured: bool,
    /// Whether a screen was open when capture last looked, so only a change
    /// moves the mouse (`capture::follow_screen`).
    screen_was_open: bool,
    /// Whether an Alt key is down, for Alt+Enter.
    alt_held: bool,
    /// Whether the key that goes with C and V is: Cmd on a Mac, Ctrl elsewhere.
    ctrl_held: bool,
    /// The key that opened the console, for as long as it is held: what it repeats
    /// is not typed.
    console_opener: Option<KeyCode>,
    /// Last known cursor position in window pixels. Only meaningful while the
    /// inventory screen is open -- a captured cursor does not move.
    cursor: (f32, f32),
    /// Kept alive for the program's lifetime when built with `--features profile`.
    _profiler: Option<Profiler>,
    /// When the last frame was drawn. The app loop owns the clock and hands `dt`
    /// to the game; the renderer keeps its own timing only for the FPS readout.
    last_frame: Option<std::time::Instant>,
    /// `--bench walk --window`: the recorder and the walk script, inside this
    /// same loop (Rule 5: no second game loop).
    bench: Option<WindowBench>,
    /// The hour the frames are lit by (`--time`, `--day-seconds`); `None`
    /// only for a measuring window without either.
    hour: Option<day::Hour>,
    /// `--no-tune`: never start the start-up `--bench tune` child.
    no_tune: bool,
    /// The far terrain's quads this many times as wide on screen as its
    /// quality names them: `far_streaming::FAR_QUAD_SCALE`, or what
    /// `--far-quad-scale` asked for.
    far_quad_scale: f64,
    /// `--no-morph`: draw every level of detail where it was meshed -- the
    /// swap as it was before the distance morph (issue #380's study), for
    /// looking at the two side by side.
    no_morph: bool,
    /// How a detail swap is shown: it dissolves (issue #492), or with
    /// `--transition morph` morphs and slides, as before.
    transition: cubara_render::Transition,
    /// How long a detail swap slides (issue #380, R6) or dissolves (#492):
    /// the game's `cubara_render::FADE` (`DITHER_FADE` dissolving), or
    /// `--swap-fade-ms N` (0: every swap at once, as before -- to see the
    /// two side by side, and the flights' A/B).
    swap_fade: std::time::Duration,
    /// `--light off`: the world meshed without light, every face as bright
    /// as under the open sky (`docs/LIGHT.md` step 7) -- the same binary
    /// drawn both ways, to look at or measure.
    light: bool,
    /// `--ring-schedule`'s voxel rings (issue #492) -- a diagnostic, for
    /// seeing and measuring where the levels of detail change. `None`: the
    /// quality's (`ring_schedule::Rings::at`).
    rings: Option<ring_schedule::Rings>,
    /// `--far-trees off`: bare far ground, as before issue #433 item 1 --
    /// the same binary drawn both ways, to look at or measure.
    no_far_trees: bool,
    /// How water that runs looks: the game's, or `--water-look`'s.
    water_look: cubara_voxel::WaterLook,
    /// How long this window has drawn, in seconds, frame by frame: what moves
    /// the water that runs (`WaterView::clock`). Time on screen and nobody
    /// else's: no part of the world, never saved or sent.
    water_clock: f64,
    /// `--present fifo|fiforelaxed|mailbox|immediate`: asked for when the
    /// surface offers it.
    present: Option<wgpu::PresentMode>,
    /// `--frame-latency N`: the surface's frame queue, when not wgpu's 2
    /// (#501's lever).
    frame_latency: Option<u32>,
    /// `--pace`: the loop waits for the display's next refresh on the CPU
    /// after each present, where the present mode does not (#501's lever).
    pace: Option<Pace>,
    /// Whether anybody can see the window: while not, its frames are not
    /// judged (`FrameWatch::set_visible`) and come less often.
    seen: present::Seen,
}

/// `--pace`'s clock (issue #501). The schedule is `present::next_deadline`;
/// this holds the last deadline and does the waiting. Impure on purpose.
struct Pace {
    /// What the deadlines are counted from.
    epoch: std::time::Instant,
    /// The last deadline, in seconds after `epoch`.
    deadline: Option<f64>,
}

impl Pace {
    /// How close to the deadline the thread sleeps; the rest is spun. A
    /// sleep wakes late by a scheduler's worth, and a wake past the deadline
    /// is the judder this lever is measured for. Chosen, not derived: 1 ms,
    /// about twice what a high-resolution Windows timer overshoots by.
    const SPIN: std::time::Duration = std::time::Duration::from_millis(1);

    fn new() -> Self {
        Self {
            epoch: std::time::Instant::now(),
            deadline: None,
        }
    }

    /// Waits for the next deadline, `interval` seconds after the last one,
    /// and returns how long that was in seconds (0 for a frame that was
    /// late). Blocks the event loop's thread, as a Fifo acquire does.
    fn wait(&mut self, interval: f64) -> f32 {
        let began = std::time::Instant::now();
        let now = (began - self.epoch).as_secs_f64();
        let deadline = present::next_deadline(self.deadline, now, interval);
        self.deadline = Some(deadline);
        if deadline <= now {
            return 0.0;
        }
        let until = self.epoch + std::time::Duration::from_secs_f64(deadline);
        if let Some(sleep) = until
            .checked_duration_since(began)
            .and_then(|d| d.checked_sub(Self::SPIN))
        {
            std::thread::sleep(sleep);
        }
        while std::time::Instant::now() < until {
            std::hint::spin_loop();
        }
        began.elapsed().as_secs_f32()
    }
}

/// What a windowed walk records while the game runs (`present.rs` turns it
/// into the line). Impure on purpose: it holds clocks and the key script.
struct WindowBench {
    process_start: std::time::Instant,
    seconds: f32,
    fly: bool,
    fullscreen: bool,
    size: Option<(u32, u32)>,
    rebuild_at: Option<f32>,
    trace_path: Option<std::path::PathBuf>,
    script: flight::WalkScript,
    script_start: Option<std::time::Instant>,
    trace: present::Trace,
    focus_lost: u32,
    tune_started: bool,
    tune_done: Option<f64>,
    rebuild_asked: Option<f64>,
    /// Where the walk began and the sim tick it began on.
    start: Option<(glam::DVec3, u64)>,
}

/// Whether *any* screen is up -- the inventory, the pause menu, or the
/// command console. What `capture`'s free-the-mouse rule cares about is "is
/// something other than the game asking for keys and clicks", not which one
/// -- the same reason `capture::apply`/`follow_screen` take a plain `bool`
/// rather than an enum.
///
/// A free function taking `&Game`, not an `App` method: a method borrows all
/// of `self`, and every call site here runs while `self.renderer` is already
/// borrowed mutably (`let Some(renderer) = self.renderer.as_mut() ...` at the
/// top of `window_event`) -- borrowing only the one field this actually
/// reads is what keeps those disjoint.
fn any_screen_open(game: &Game) -> bool {
    game.screen_open()
}

/// Whether a key opens the command console: T, the key beside the right Shift, or
/// whichever one types a `/` on this keyboard.
fn opens_console(code: KeyCode, text: Option<&str>) -> bool {
    matches!(code, KeyCode::KeyT | KeyCode::Slash) || text == Some("/")
}

/// What pressing Escape does, decided from `Game`'s screen state alone -- no
/// window, so it's a plain function of state and testable without one, the
/// same shape as `capture::apply`.
///
/// **Priority order matters and is the whole of this function's contract:**
/// the console can only be open once the pause menu already isn't
/// (`Game::open_console` closes it), so checking pause first is enough to
/// never mistake one screen for another when more than one flag happens to
/// be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeAction {
    /// A screen was open; close it. The inventory's close may be *refused*
    /// (a full grid cannot take the crafting cells back) -- the pause menu
    /// and console never refuse.
    CloseInventory,
    ClosePauseMenu,
    CancelConsole,
    /// Nothing was open: pause the game rather than just letting go of the
    /// mouse -- the ordinary FPS convention this project had no menu to
    /// point Escape at until now.
    OpenPauseMenu,
}

fn escape_action(game: &Game) -> EscapeAction {
    if game.pause_open() {
        EscapeAction::ClosePauseMenu
    } else if game.console().is_some() {
        EscapeAction::CancelConsole
    } else if game.inventory_open() {
        EscapeAction::CloseInventory
    } else {
        EscapeAction::OpenPauseMenu
    }
}

/// The pause menu or command console's text -- or, with neither open, the last
/// command's answer while it lasts -- or `None` -- see [`Hud::menu`].
///
/// Keyboard-driven rather than clickable: `ROADMAP.md`'s phase 3 note lists
/// four rows (options, new world, play mode, commands), and Options is still
/// empty. A hit-tested clickable layout is a lot of `cubara-render` machinery
/// for two keys -- `[C]` and `[N]` are the whole interaction, the same shape
/// as F3/F4/F5's single keys.
fn menu_text(game: &Game) -> Option<String> {
    if let Some(console) = game.console() {
        return Some(format!("{console}_\n[Enter] send   [Esc] cancel"));
    }
    if game.pause_open() {
        let mode = match (game.is_creative(), game.is_spectating()) {
            (true, false) => "Creative",
            (false, false) => "Survival",
            (true, true) => "Creative (spectating)",
            (false, true) => "Survival (spectating)",
        };
        let new_world = if !game.hosting() {
            "New World -- only whoever runs the world can"
        } else if game.new_world_armed() {
            "[N] again to confirm New World -- this world is kept as a backup"
        } else {
            "[N] New World"
        };
        return Some(format!(
            "-- PAUSED --\n\
             [Esc] resume\n\
             [C] play mode: {mode}\n\
             [O] Options\n\
             {new_world}\n\
             Commands: press T or / -- /tp x y z, /give item [count], /gamemode, /seed"
        ));
    }
    game.console_reply().map(str::to_string)
}

/// A seed for a world nobody has played yet.
///
/// Chosen here, in the window, because it is a *choice* rather than
/// simulation: once made it is world state like any other (Rule 1), saved in
/// the header and handed to every client. `RandomState` is std's own
/// randomly keyed hasher -- no new dependency for one number -- and hashing
/// the clock through it means two New Worlds in one run still differ.
fn fresh_seed() -> u64 {
    use std::hash::BuildHasher;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::hash::RandomState::new().hash_one(nanos)
}

/// `YYYY-MM-DD` (UTC) for `secs` since the Unix epoch -- the date in a kept
/// world's folder name, `saves/world-2026-09-26-1`.
///
/// The civil-from-days conversion (Howard Hinnant's), written out rather than
/// pulling in a date crate for one folder name.
fn date_label(secs: u64) -> String {
    let days = (secs / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

impl App {
    /// Let go of the mouse when a screen has opened, take it back when one has
    /// closed -- see [`capture::follow_screen`].
    fn follow_screen(&mut self) {
        let open = any_screen_open(&self.game);
        let want = capture::follow_screen(self.cursor_captured, self.screen_was_open, open);
        self.screen_was_open = open;
        if want != self.cursor_captured {
            self.cursor_captured = want;
            if let Some(renderer) = self.renderer.as_ref() {
                grab_cursor(renderer.window(), want);
            }
        }
    }

    /// Start a benchmark in a child process -- `cubara --bench tune` at the
    /// monitor's refresh rate and this window's size -- unless one is running.
    /// A child rather than this process so the game keeps running while it
    /// measures; its answer lands in the settings file and is picked up by
    /// [`poll_tuning`](Self::poll_tuning). The game drawing at the same time
    /// makes the answer, if anything, cautious.
    fn start_tuning(&mut self) {
        if self.tuning.is_some() {
            return;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let (w, h) = renderer.size();
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                log::warn!("cannot benchmark: no path to this program ({e})");
                return;
            }
        };
        let spawned = std::process::Command::new(exe)
            .args(["--bench", "tune", "--target", &self.target_fps.to_string()])
            .args(["--size", &format!("{w}x{h}")])
            .args(self.paths.child_args())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => {
                log::info!(
                    "benchmarking this PC for {} FPS in the background",
                    self.target_fps
                );
                self.tuning = Some(TuneChild(child));
            }
            Err(e) => log::warn!("could not start the benchmark: {e}"),
        }
    }

    /// Take a finished benchmark's answer: read the settings it wrote and draw
    /// the far terrain at the quality it chose.
    fn poll_tuning(&mut self) {
        let Some(child) = self.tuning.as_mut().map(|c| &mut c.0) else {
            return;
        };
        let Ok(Some(status)) = child.try_wait() else {
            return;
        };
        self.tuning = None;
        if !status.success() {
            log::warn!("the benchmark did not finish ({status})");
            return;
        }
        if let Some(chosen) = settings::load(&self.paths.settings) {
            match settings::accept_tuned(&self.settings, chosen) {
                Some(chosen) => {
                    log::info!("the benchmark chose far terrain {}", chosen.far.name());
                    self.settings = chosen;
                    self.set_far_quality(self.settings.far);
                }
                None => log::info!("the benchmark finished, but the quality is the player's own"),
            }
        }
    }

    /// Kill the benchmark child, if one is running, and reap it.
    fn stop_tuning(&mut self) {
        self.tuning = None; // dropping the `TuneChild` kills it
    }

    /// Draw the far terrain at `quality` from now on, and give the frame watch
    /// time to settle before it judges the new quality.
    fn set_far_quality(&mut self, quality: far_streaming::FarQuality) {
        let rings = ring_schedule::Rings::at(quality, self.rings);
        if let (Some(far), Some(renderer)) = (self.far.as_mut(), self.renderer.as_mut()) {
            far.set_quality(quality, renderer);
            if let Some(streaming) = self.streaming.as_mut() {
                streaming.set_rings(renderer, rings);
                streaming::set_lod_bands(
                    renderer,
                    rings.schedule(),
                    streaming::VERTICAL_LOD_SQUASH,
                    !self.no_morph,
                    self.transition,
                );
            }
        }
        self.follow_monitor();
        if let Some(w) = self.frame_watch.as_mut() {
            w.settle();
        }
    }

    /// The frame rate to hold is that of the monitor the window is on *now*:
    /// read it again whenever it may have changed (the window moved or was
    /// resized, the display's settings changed) and hand it to the frame
    /// watch. Read once at start, a window dragged from a 144 Hz monitor to a
    /// 60 Hz one had every vsynced frame counted as a miss (review of #426).
    fn follow_monitor(&mut self) {
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let fps = options::target_fps(
            renderer
                .window()
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz()),
        );
        if fps != self.target_fps {
            log::info!("the monitor refreshes at {fps} Hz, was {}", self.target_fps);
            self.target_fps = fps;
        }
        if let Some(w) = self.frame_watch.as_mut() {
            w.set_target(fps);
        }
    }

    /// Tell the frame watch whether the window can be seen.
    fn follow_visibility(&mut self) {
        if let Some(w) = self.frame_watch.as_mut() {
            w.set_visible(self.seen.visible());
        }
    }

    /// Frames are missing the refresh rate: one quality down, remembered for
    /// the next start. Only for a quality the benchmark chose -- one the
    /// player picked is theirs -- and not while a benchmark is measuring.
    fn watch_frame(&mut self, dt: f32) {
        if self.settings.by_hand || self.tuning.is_some() {
            return;
        }
        let Some(watch) = self.frame_watch.as_mut() else {
            return;
        };
        if !watch.frame(dt) || self.settings.far == far_streaming::FarQuality::Off {
            return;
        }
        let lower = self.settings.far.lower();
        log::warn!(
            "frames are missing {} FPS: far terrain {} -> {}",
            self.target_fps,
            self.settings.far.name(),
            lower.name()
        );
        self.settings.far = lower;
        if let Err(e) = settings::save(&self.paths.settings, &self.settings) {
            log::warn!("could not save the settings: {e}");
        }
        self.set_far_quality(lower);
    }

    /// One key on the options screen -- which eats every key while open, as
    /// the console does.
    fn options_key(&mut self, code: KeyCode, pressed: bool, event: &KeyEvent) {
        if !pressed {
            return;
        }
        if code == KeyCode::Escape {
            self.options_open = false;
            return;
        }
        let Some(key) = event
            .text
            .as_ref()
            .and_then(|t| t.chars().next())
            .and_then(options::options_key)
        else {
            return;
        };
        options::apply(&mut self.settings, key);
        if let Err(e) = settings::save(&self.paths.settings, &self.settings) {
            log::warn!("could not save the settings: {e}");
        }
        match key {
            options::OptionsKey::Quality(q) => self.set_far_quality(q),
            options::OptionsKey::Auto | options::OptionsKey::Benchmark => self.start_tuning(),
            options::OptionsKey::FrameCap => self.apply_frame_cap(),
            // Every frame reads it.
            options::OptionsKey::Sky => {}
        }
    }

    /// What this window's frames are for: a measurement under
    /// `--bench walk --window`, the game otherwise.
    fn window_use(&self) -> present::WindowUse {
        if self.bench.is_some() {
            present::WindowUse::Measure
        } else {
            present::WindowUse::Play
        }
    }

    /// The frame cap changed: choose the window's present mode again, and
    /// give the frame watch time before it judges frames paced differently.
    fn apply_frame_cap(&mut self) {
        let (cap, window_use, wanted) = (self.settings.frame_cap, self.window_use(), self.present);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.choose_present_mode(|offered| {
                present::present_mode_for(cap, window_use, wanted, offered)
            });
        }
        self.follow_monitor();
        if let Some(w) = self.frame_watch.as_mut() {
            w.settle();
        }
    }

    /// Route one key event to the open command console -- called instead of
    /// every other key handling while [`Game::console`] is `Some`, so a
    /// letter key never also strafes or opens another screen underneath.
    ///
    /// `code` (not `event.logical_key`) picks out Enter/Backspace/Escape,
    /// same as the rest of this file's key handling -- physical position,
    /// not the character it happens to produce this layout. Ordinary text
    /// comes from `event.text` instead, which is what actually accounts for
    /// layout and modifiers (Shift for `/`, an AZERTY `q` where QWERTY has
    /// `a`, ...); `code` alone cannot spell a command.
    fn console_key(&mut self, code: KeyCode, pressed: bool, event: &KeyEvent) {
        if self.console_opener == Some(code) {
            if pressed && event.repeat {
                return;
            }
            self.console_opener = None;
        }
        if !pressed {
            return;
        }
        // AltGr is Ctrl and Alt at once on some layouts, and types.
        let v = matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"));
        if v && self.ctrl_held && !self.alt_held {
            let text = clipboard::text().unwrap_or_default();
            text.chars().for_each(|c| self.game.console_push(c));
            return;
        }
        match code {
            KeyCode::Escape => {
                self.game.console_cancel();
                self.follow_screen();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                self.game.console_submit();
                self.follow_screen();
            }
            KeyCode::Backspace => self.game.console_backspace(),
            _ => {
                if let Some(text) = event.text.as_ref() {
                    for c in text.chars() {
                        self.game.console_push(c);
                    }
                }
            }
        }
    }
}

/// The `--bench tune` child. Killed and reaped when dropped, so however the
/// game ends -- window closed, loop exited, panic -- it does not outlive it.
struct TuneChild(std::process::Child);

impl Drop for TuneChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes().with_title("Cubara");
        if let Some(b) = &self.bench {
            if let Some((w, h)) = b.size {
                attrs = attrs.with_inner_size(winit::dpi::PhysicalSize::new(w, h));
            }
            if b.fullscreen {
                attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
            }
        }
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        // Before the surface is configured: the frame cap decides its present
        // mode (issue #425).
        self.settings = settings::Settings {
            sky_asked: self.settings.sky_asked,
            ..settings::load(&self.paths.settings).unwrap_or_default()
        };
        let (cap, window_use, wanted) = (self.settings.frame_cap, self.window_use(), self.present);
        let rings = ring_schedule::Rings::at(self.settings.far, self.rings);
        let (mut renderer, mesh_assets) = Renderer::new(
            window.clone(),
            self.game.camera_pose(),
            |offered| present::present_mode_for(cap, window_use, wanted, offered),
            // GPU work for F3 is the game's; a measuring window draws
            // exactly what it drew before (issue #425: bench behaviour is
            // out of scope).
            window_use == present::WindowUse::Play,
            arena_capacity::capacity_for(rings.schedule(), streaming::VERTICAL_LOD_SQUASH),
            &self.biomes.palette(),
        );
        if let Some(m) = wanted.filter(|m| Some(*m) != renderer.present_mode()) {
            log::warn!("--present {m:?} is not offered here");
        }
        if let Some(n) = self.frame_latency {
            renderer.set_frame_latency(n);
        }
        if self.pace.is_some() {
            match renderer.present_mode() {
                Some(m) if present::paces(m) => {
                    log::info!("--pace: the loop waits for each refresh, under {m:?}")
                }
                m => log::warn!("--pace does nothing under {m:?}: the display paces it"),
            }
        }
        // Dissolving, every level stands at its own heights: no morph. The
        // late nodes are picked by the schedule's bands either way (#423).
        streaming::set_lod_bands(
            &mut renderer,
            rings.schedule(),
            streaming::VERTICAL_LOD_SQUASH,
            !self.no_morph,
            self.transition,
        );
        log::info!("voxel rings {rings}");
        renderer.set_transition(self.transition);
        renderer.set_swap_fade(self.swap_fade);
        renderer.set_water_look(self.water_look);
        log::info!(
            "frame cap {cap:?}: the window presents {:?}",
            renderer.present_mode()
        );
        let layers = mesh_assets.layers;
        let registry = std::sync::Arc::new(mesh_assets.registry);
        let items = load_item_registry();
        let recipes = load_recipe_book(&items);
        self.game.set_assets(registry.clone(), items, recipes);
        match self.connect_to.clone() {
            Some(addr) => {
                if let Err(e) = self.game.connect(&addr) {
                    eprintln!("could not join {addr}: {e}");
                    std::process::exit(1);
                }
            }
            // After `set_assets`, which stands the player on the ground --
            // loading replaces that with wherever they actually were (#179).
            // Only when hosting: a joined world is the server's to load.
            None => {
                self.game.load();
            }
        }
        let structures = biomes::structures(self.biomes.has_woods());
        let ores = load_ore_registry();
        // Every background pool's size, decided once (issue #454).
        let threads = threads::ThreadBudget::of_this_machine();
        log::info!("{threads}");
        let streaming = NodeStreaming::new(
            registry,
            &structures,
            &ores,
            move |name: &str| layers.layer_of(name),
            threads,
        )
        .with_rings(rings)
        .with_transition(self.transition)
        .with_light(self.light);
        self.game.light_by(streaming.land());
        let mut far = far_streaming::FarStreaming::new(
            self.game.world().worldgen(),
            self.settings.far,
            threads,
        )
        .with_quad_scale(self.far_quad_scale)
        .with_trees(streaming.blocks());
        // The idle mesh workers make far patches too (cold start).
        far.lend_helpers(streaming.help_offers());
        // The far terrain's own trees (issue #433 item 1), unless `--far-trees
        // off` asks for the same commit's bare far ground.
        self.far = Some(if self.no_far_trees {
            far
        } else {
            far.with_far_trees(streaming.blocks())
        });
        self.streaming = Some(streaming);
        let mut renderer = renderer;
        renderer.set_icons(self.game.item_icons());
        renderer.set_floor_looks(&self.game.floor_looks());
        self.renderer = Some(renderer);
        // Capture the mouse for first-person look (Esc releases it). A window
        // concern, so the app owns it rather than the renderer.
        grab_cursor(&window, true);
        self.cursor_captured = true;

        // The frame rate to hold is the monitor's (the owner, 2026-09-26: never
        // below your refresh rate while playing). A PC not yet benchmarked for
        // this monitor and GPU is benchmarked now, in the background.
        self.target_fps = options::target_fps(
            window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz()),
        );
        self.frame_watch = Some(options::FrameWatch::new(self.target_fps));
        let gpu = self
            .renderer
            .as_ref()
            .map(|r| r.adapter_name().to_string())
            .unwrap_or_default();
        if !self.no_tune && self.settings.needs_tuning(self.target_fps, &gpu) {
            self.start_tuning();
        }
        if let Some(b) = self.bench.as_mut() {
            b.tune_started = self.tuning.is_some();
        }
    }

    /// Every way out saves: the red button, and also Cmd+Q, Quit in the menu
    /// bar, logging out and shutting down, which tell no window anything.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if self.bench.is_none() {
            self.game.save();
        }
        // The benchmark child is ours: it must not outlive the window.
        self.stop_tuning();
    }

    /// The wait after a skipped frame is over: ask for the next one.
    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(renderer)) = (cause, &self.renderer) {
            renderer.window().request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let Some(streaming) = self.streaming.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                // #179: the world was never written anywhere. `ROADMAP.md` says
                // phase 1 delivers a world that "is still there after you close
                // it", and until now closing it was exactly when it stopped
                // being there.
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                renderer.resize(size.width, size.height);
                // A confined cursor is clipped to the rectangle the window had
                // when it was grabbed; after maximising or going fullscreen
                // that rectangle is the old one. Grab again for the new size.
                if self.cursor_captured {
                    grab_cursor(renderer.window(), true);
                }
                // Maximising or going fullscreen may land on another monitor,
                // and a minimised window is 0 x 0.
                self.seen.minimised = size.width == 0 || size.height == 0;
                self.follow_visibility();
                self.follow_monitor();
            }
            // The window may be on another monitor now, or its monitor's
            // settings may have changed.
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.follow_monitor();
            }
            WindowEvent::Focused(true) => {
                // Deliberately not a recapture -- see `capture::apply`. Logged
                // because "the mouse does nothing" is otherwise undiagnosable
                // from a report.
                log::info!("window focused (captured: {})", self.cursor_captured);
            }
            WindowEvent::Occluded(occluded) => {
                if let Some(b) = self.bench.as_mut().filter(|_| occluded) {
                    b.focus_lost += 1;
                }
                self.seen.occluded = occluded;
                self.follow_visibility();
            }
            WindowEvent::Focused(false) => {
                if let Some(b) = self.bench.as_mut() {
                    b.focus_lost += 1;
                }
                log::info!("window lost focus: mouse released");
                let out = capture::apply(
                    self.cursor_captured,
                    self.game.inventory_open(),
                    CaptureEvent::FocusLost,
                );
                self.cursor_captured = out.captured;
                grab_cursor(renderer.window(), self.cursor_captured);
                // A mouse button released outside the window never arrives
                // (winit synthesises key releases, not button ones), so a dig
                // in progress would carry on while you are away. Held keys
                // too: a release while unfocused may never reach us.
                self.game.release_held_input();
                self.alt_held = false;
                self.ctrl_held = false;
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.alt_held = mods.state().alt_key();
                self.ctrl_held = if cfg!(target_os = "macos") {
                    mods.state().super_key()
                } else {
                    mods.state().control_key()
                };
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let pressed = event.state == ElementState::Pressed;
                    if pressed
                        && !event.repeat
                        && capture::is_fullscreen_toggle(code, self.alt_held)
                    {
                        // Borderless rather than exclusive: it switches
                        // instantly, alt-tabs cleanly, and keeps the desktop's
                        // resolution. The resize that follows re-grabs.
                        let window = renderer.window();
                        let next = match window.fullscreen() {
                            Some(_) => None,
                            None => Some(Fullscreen::Borderless(None)),
                        };
                        log::info!("fullscreen: {}", next.is_some());
                        window.set_fullscreen(next);
                    } else if self.options_open {
                        self.options_key(code, pressed, &event);
                    } else if self.game.console().is_some() {
                        // The console eats every key while it's open -- typing
                        // "t" or "p" must not also strafe or open the panic
                        // menu underneath it. Not an `else if` chain entry
                        // alongside the rest: it has to come before anything
                        // that reads a letter or digit key as a game control.
                        self.console_key(code, pressed, &event);
                    } else if code == KeyCode::Escape && pressed {
                        // Capture is corrected by `follow_screen` below,
                        // the same path E already uses: opening any screen
                        // releases the mouse, closing (or staying open, on
                        // a refused close) takes it back or leaves it be.
                        match escape_action(&self.game) {
                            EscapeAction::CloseInventory => self.game.toggle_inventory(),
                            EscapeAction::ClosePauseMenu | EscapeAction::OpenPauseMenu => {
                                self.game.toggle_pause()
                            }
                            EscapeAction::CancelConsole => self.game.console_cancel(),
                        }
                        self.follow_screen();
                    } else if code == KeyCode::F3 && pressed {
                        renderer.toggle_debug();
                    } else if code == KeyCode::F5 && pressed {
                        // An explicit save as well as the one on exit: a crash
                        // or a lost window should not have to cost the session.
                        self.game.save();
                    } else if pressed
                        && opens_console(code, event.text.as_deref())
                        && !self.game.inventory_open()
                    {
                        self.game.open_console();
                        self.console_opener = Some(code);
                        self.follow_screen();
                    } else if code == KeyCode::KeyO
                        && pressed
                        && self.game.pause_open()
                        && !self.game.inventory_open()
                    {
                        self.options_open = true;
                    } else if code == KeyCode::KeyC
                        && pressed
                        && self.game.pause_open()
                        && !self.game.inventory_open()
                    {
                        // The pause menu's one real control today: switch
                        // play mode. `ROADMAP.md`'s phase 3 note lists three
                        // more rows (options, new world, a fuller command
                        // set) that are display-only until they have
                        // somewhere to write to.
                        self.game.set_creative(!self.game.is_creative());
                    } else if code == KeyCode::KeyN
                        && pressed
                        && !event.repeat
                        && self.game.pause_open()
                    {
                        // Two presses -- `Game::press_new_world` -- and then
                        // the world goes, so whatever was streamed from it
                        // goes too.
                        if self.game.press_new_world() {
                            let today = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            if self
                                .game
                                .new_world(fresh_seed(), &date_label(today))
                                .is_some()
                            {
                                streaming.reset(renderer);
                                self.game.light_by(streaming.land());
                            }
                            self.follow_screen();
                        }
                    } else if code == KeyCode::KeyE && pressed {
                        // Toggling may be *refused* -- see
                        // `Game::toggle_inventory` -- so the mouse follows what
                        // the game decided, in `follow_screen` below, not what
                        // was asked for.
                        self.game.toggle_inventory();
                        self.follow_screen();
                    } else {
                        self.game.key_input(code, pressed);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // Only while playing: with a screen open the wheel is aimed at
                // neither the hotbar nor the flight speed.
                if self.cursor_captured && !self.game.inventory_open() {
                    let lines = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        // A touchpad reports pixels. About one notch's worth of
                        // finger travel per slot.
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / PIXELS_PER_NOTCH,
                    };
                    self.game.scroll(lines);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // Only meaningful while the screen is open; a captured
                // first-person cursor sits in the middle and never moves.
                self.cursor = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed {
                    let out = capture::apply(
                        self.cursor_captured,
                        any_screen_open(&self.game),
                        CaptureEvent::Click,
                    );
                    if out.consumed {
                        log::info!("click in the window: mouse captured again");
                        self.cursor_captured = out.captured;
                        grab_cursor(renderer.window(), self.cursor_captured);
                        return;
                    }
                }
                if self.game.inventory_open() && state == ElementState::Pressed {
                    let (w, h) = renderer.size();
                    self.game.click_panel(
                        self.cursor.0,
                        self.cursor.1,
                        button == MouseButton::Right,
                        w,
                        h,
                    );
                }
                // **Right mines, left places** -- the owner's preference, and
                // the opposite of the genre's default. Asked for directly, so
                // it is the binding rather than an option: a setting nobody has
                // asked to change is a menu to maintain and a second code path
                // to get wrong.
                //
                // Holding right mines the targeted block over several ticks
                // (block 2.4b); left click places one. Both only while the
                // cursor is captured (i.e. actually playing).
                //
                // The inventory screen keeps the usual meaning above -- there,
                // right-click is "take half", which is about a *slot* rather
                // than about the world, and swapping it would make the screen
                // disagree with every other game's screen for no reason.
                if hand_for(button) == Some(Hand::Mine)
                    && (state == ElementState::Released || self.cursor_captured)
                {
                    // Held state, not an edge: mining advances for as long as
                    // the button is down, and `Game::advance` reads it each
                    // tick. The break itself happens on the tick the block
                    // gives way, not here. A *release* always counts, captured
                    // or not: one that arrives over an open screen must still
                    // end the dig.
                    self.game.set_breaking(state == ElementState::Pressed);
                }
                if self.cursor_captured
                    && state == ElementState::Pressed
                    && hand_for(button) == Some(Hand::Place)
                {
                    // Asked for, not done. What the placement changed arrives
                    // on the next frame's tick like every other effect, and
                    // `advance` below invalidates it there -- one frame later,
                    // which is exactly what a client on the other end of a
                    // socket gets.
                    self.game.place_block();
                }
            }
            WindowEvent::RedrawRequested => {
                let now = std::time::Instant::now();
                let dt = self
                    .last_frame
                    .map(|t| (now - t).as_secs_f32())
                    .unwrap_or(0.0);
                self.last_frame = Some(now);
                if let Some(b) = self.bench.as_mut() {
                    let began = *b.script_start.get_or_insert(now);
                    b.start
                        .get_or_insert((self.game.camera_pose().eye, self.game.sim_tick()));
                    b.script.before(&mut self.game, (now - began).as_secs_f32());
                }
                // The only place `Instant::now()` appears -- `Game::advance` turns
                // this wall-clock `dt` into fixed sim ticks without ever reading
                // the clock itself (`ARCHITECTURE.md` Rule 1, §9).
                let changed = self.game.advance(dt);
                streaming.invalidate(self.game.world(), &changed);
                // A bench or furnace opens as a message from the server, which
                // `advance` just applied -- so this is where the mouse learns.
                self.follow_screen();
                self.poll_tuning();
                if let Some(b) = self.bench.as_mut() {
                    if b.tune_started && b.tune_done.is_none() && self.tuning.is_none() {
                        b.tune_done = Some(b.process_start.elapsed().as_secs_f64());
                    }
                }
                self.watch_frame(dt);
                let Some(renderer) = self.renderer.as_mut() else {
                    return;
                };
                let Some(streaming) = self.streaming.as_mut() else {
                    return;
                };
                let camera = self.game.camera_pose();
                // The frame's step for the detail swaps' slides: the same
                // wall-clock `dt` the game ticks by (#380 decision 4).
                renderer.advance_fades(std::time::Duration::from_secs_f32(dt));
                // Streaming is chunk-granular, so the `f32` eye is enough for
                // it (issue #379 decision 3); only the renderer needs `f64`.
                let eye = camera.eye.as_vec3().to_array();
                streaming.look(camera.look_dir);
                streaming.update(renderer, self.game.world(), eye);
                if let Some(far) = self.far.as_mut() {
                    // Whatever changed the world -- New World, a load, a join --
                    // changed its seed, and the far terrain follows the seed.
                    let world = self.game.world().worldgen();
                    if far.seed() != world.seed() {
                        far.reset(world, renderer);
                        if let Some(w) = self.frame_watch.as_mut() {
                            w.settle();
                        }
                    }
                    // The far terrain drawn this frame: not off, and in
                    // sight (#424). Only then does a node meshed beyond the
                    // voxels' frontier wait behind the veil (#465).
                    let far_draws = far.draws() && streaming.far_in_sight(eye);
                    let voxels =
                        streaming.voxel_box(renderer, eye, far_draws, || far.coarse_quads());
                    far.update(renderer, eye, voxels);
                    // Ground that left the voxels' box goes once the far
                    // terrain draws it (#465).
                    streaming.hand_over(renderer, |n| far.takes_over(n));
                    // Shut in underground, none of it can be seen (#424).
                    renderer.set_far_shown(streaming.far_in_sight(eye));
                } else {
                    // No far terrain: nothing takes over, nothing waits.
                    streaming.hand_over(renderer, |_| true);
                }
                // The fog ends where the drawn land does (#491): the voxels'
                // edge until the far terrain is drawn there, by the same
                // wall-clock `dt` as the slides.
                let fog = streaming.fog_reach(
                    self.far.as_ref().map_or(0.0, |far| far.drawn_to()),
                    std::time::Duration::from_secs_f32(dt.max(0.0)),
                );
                // The hour, from the server's clock: into the frame's uniform,
                // no pipeline built.
                if let Some(hour) = self.hour {
                    let moment = day::Moment {
                        days: hour.days(self.game.clock_ticks()),
                        seed: self.game.world().seed(),
                        sky: self.settings.sky_shown(),
                    };
                    moment.set(renderer, self.settings.far);
                }
                // Whether the eye is under water, and where the water has to
                // be opaque by (issue #341): the world's and the rings' to
                // say. How far the water that runs has run: this window's.
                self.water_clock += f64::from(dt.max(0.0));
                renderer.set_water_view(cubara_render::WaterView {
                    clock: self.water_clock,
                    drops: self.settings.far.shows_drops(),
                    ..streaming.water_view(
                        self.game.world(),
                        self.game.terrain(),
                        camera.eye,
                        self.far.is_some(),
                    )
                });
                // Spectating hides the play HUD (#305): no hotbar, hearts or
                // crosshair. The outline and cracks go too, because the sim
                // gives a spectator no target and the server no swing.
                let playing = !self.game.is_spectating();
                let slots = self.game.hotbar_slots().filter(|_| playing);
                let hotbar = slots.as_ref().map(|s| HotbarView {
                    slots: s,
                    selected: self.game.selected_hotbar_slot(),
                });
                let (w, h) = renderer.size();
                let panel_data = self.game.panel_view(w, h);
                let hovered = self
                    .game
                    .hovered_item_name(self.cursor.0, self.cursor.1, w, h);
                let panel = panel_data.as_ref().map(|(p, contents, held)| PanelView {
                    panel: p,
                    contents,
                    held: *held,
                    cursor: self.cursor,
                    tooltip: hovered.as_deref(),
                    gauges: self.game.furnace_gauges(),
                });
                // `--rebuild-at`: ask the window for a slightly different size,
                // through the game's own `Resized` path.
                if let Some(b) = self.bench.as_mut() {
                    let due = b
                        .rebuild_at
                        .is_some_and(|at| b.process_start.elapsed().as_secs_f32() >= at);
                    if due && b.rebuild_asked.is_none() {
                        let (w, h) = renderer.size();
                        b.rebuild_asked = Some(b.process_start.elapsed().as_secs_f64());
                        let asked = winit::dpi::PhysicalSize::new(w, h.saturating_sub(2));
                        match renderer.window().request_inner_size(asked) {
                            Some(s) if (s.width, s.height) != (w, h) => {
                                renderer.resize(s.width, s.height);
                            }
                            Some(_) => log::warn!("rebuild: the window refused the resize"),
                            None => {}
                        }
                    }
                }
                let others = self.game.other_players();
                let menu = if self.options_open {
                    Some(options::options_text(
                        &self.settings,
                        self.target_fps,
                        self.tuning.is_some(),
                    ))
                } else {
                    menu_text(&self.game)
                };
                renderer.set_props(self.game.plants_in_sight());
                renderer.set_floor(self.game.things_on_the_floor(), self.game.floor_time());
                renderer.set_held(self.game.held());
                let presented = renderer.render(
                    camera,
                    self.game.selected_block(),
                    self.game.cracking(),
                    &others,
                    Hud {
                        hotbar,
                        panel,
                        health: playing.then(|| self.game.health_view()),
                        breath: playing.then(|| self.game.breath_view()).flatten(),
                        // Only while looking through the camera: over a
                        // screen it would mark nothing.
                        crosshair: playing && self.cursor_captured && !self.game.inventory_open(),
                        menu: menu.as_deref(),
                    },
                    // At rest, fog at the far terrain's edge, not the voxels':
                    // until the haze (`PROPOSAL_FAR_VIEW.md` block F5), that is
                    // no fog in anything a player can see.
                    fog,
                );
                // `--pace`: wait out the rest of the refresh interval, where
                // the present mode did not already wait for the display. A
                // skipped frame presented nothing and waits for nothing.
                let pacing =
                    self.pace.is_some() && renderer.present_mode().is_some_and(present::paces);
                let paced = match self.pace.as_mut() {
                    Some(pace) if pacing && presented.is_some() => {
                        pace.wait(1.0 / f64::from(self.target_fps.max(1)))
                    }
                    _ => 0.0,
                };
                if let Some(b) = self.bench.as_mut() {
                    b.script.after(&mut self.game);
                    b.trace.record(presented.map(|p| {
                        (
                            (p.at - b.process_start).as_secs_f64(),
                            p.acquire.as_secs_f32(),
                            p.present.as_secs_f32(),
                            paced,
                        )
                    }));
                    if b.process_start.elapsed().as_secs_f32() >= b.seconds {
                        let (eye0, tick0) = b.start.unwrap_or_default();
                        let report = present::PresentReport {
                            presents: std::mem::take(&mut b.trace.presents),
                            acquires: std::mem::take(&mut b.trace.acquires),
                            presenting: std::mem::take(&mut b.trace.presenting),
                            paced: std::mem::take(&mut b.trace.paced),
                            size: renderer.size(),
                            mode: renderer
                                .present_mode()
                                .map_or_else(String::new, |m| format!("{m:?}")),
                            pacing,
                            refresh_hz: self.target_fps,
                            fullscreen: b.fullscreen,
                            skipped: b.trace.skipped,
                            focus_lost: b.focus_lost,
                            tune: match (self.no_tune, b.tune_started, b.tune_done) {
                                (true, _, _) => present::Tune::Off,
                                (_, false, _) => present::Tune::NotNeeded,
                                (_, true, Some(at)) => present::Tune::Finished(at),
                                (_, true, None) => present::Tune::StillRunning,
                            },
                            far: self.settings.far.name().to_string(),
                            rebuild: b.rebuild_asked,
                            fly: b.fly,
                            moved: (self.game.camera_pose().eye - eye0).length() as f32,
                            ticks: self.game.sim_tick() - tick0,
                        };
                        log::info!("{}", report.line());
                        if let Some(path) = &b.trace_path {
                            let csv = present::trace_csv(
                                &report.presents,
                                &report.acquires,
                                &report.presenting,
                                &report.paced,
                            );
                            if let Err(e) = std::fs::write(path, csv) {
                                log::error!("--trace {}: {e}", path.display());
                            }
                        }
                        // No `game.save()`: a measurement leaves the world alone.
                        self.tuning = None; // dropping the child kills it
                        event_loop.exit();
                        return;
                    }
                }
                // Immediately queue the next frame — we render continuously,
                // unless nobody can see the window.
                self.seen.frame(presented.is_some());
                if let Some(w) = self.frame_watch.as_mut() {
                    w.set_visible(self.seen.visible());
                }
                let pause = self.seen.pause();
                if pause.is_zero() {
                    event_loop.set_control_flow(ControlFlow::Poll);
                    renderer.window().request_redraw();
                } else {
                    event_loop.set_control_flow(ControlFlow::wait_duration(pause));
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        // A mouse nudged during a measured walk must not turn it.
        if self.bench.is_some() {
            return;
        }
        // Raw mouse motion drives first-person look, but only while captured.
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            if self.cursor_captured {
                self.game.mouse_look(dx as f32, dy as f32);
            }
        }
    }
}

fn main() {
    let process_start = std::time::Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // A measurement build says so before anything it measures (issue #423:
    // the coarse levels' top rule is the owner's open decision).
    if cubara_world::TOP_RULE != cubara_world::TopRule::Mean {
        eprintln!(
            "TOP RULE: {:?} -- built with `top-rule-max`, a measurement build: coarse tops are their highest column",
            cubara_world::TOP_RULE
        );
    }
    // Likewise the watertight pass's variant (issue #469).
    if cubara_world::mesh::WATERTIGHT != cubara_world::mesh::Watertight::SplitWeakened {
        eprintln!(
            "WATERTIGHT: {:?} -- a measurement build: coarse T-junctions are split otherwise than the game splits them",
            cubara_world::mesh::WATERTIGHT
        );
    }

    let args: Vec<String> = std::env::args().collect();
    let paths = match paths::SavePaths::from_args(&args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    // `--biomes off|wood|on` (`biomes.rs`).
    let biomes = biomes::asked_for(&args).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let tunes = |pair: &[String]| pair[0] == "--bench" && pair[1] == "tune";
    if biomes != Biomes::Off && args.windows(2).any(tunes) {
        eprintln!("--bench tune judges the game's own land: without --biomes");
        std::process::exit(2);
    }

    // The dedicated server: `cubara server [options]`.
    //
    // A subcommand rather than a separate download, because a machine that has
    // the game can host a world without fetching anything. It is *also* its own
    // binary (`cubara-server`), because this one links wgpu and winit even
    // here, where it will never open a window -- and a headless host should not
    // need a GPU stack installed to run a world.
    //
    // Both call the same `headless::run` and the same parser, so there is one
    // server rather than two that drift (Rule 5).
    if args.get(1).map(String::as_str) == Some("server") {
        match cubara_server::headless::parse_args(&args[2..]) {
            Ok(cfg) => cubara_server::headless::run(&cfg),
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(2);
            }
        }
        return;
    }

    // GPU capability report: `cargo run --release -- --caps`.
    if args.iter().any(|a| a == "--caps") {
        caps::run();
        return;
    }

    // Diagnostic switches that also work on a normal start; absent, they change
    // nothing. `--no-tune` never starts the start-up tuning child; `--present`
    // asks for a present mode when the surface offers it; `--pace` waits for
    // the display's refresh on the CPU where that mode does not (#501).
    // `--bench walk --window` is the one place the arguments can be wrong in a
    // way that must stop the run (`present::check_window_args`).
    let window_walk = present::check_window_args(&args, &paths).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let no_tune = args.iter().any(|a| a == "--no-tune");
    let no_morph = args.iter().any(|a| a == "--no-morph");
    let transition = transition_of(&args);
    let swap_fade = swap_fade_of(&args);
    // `--time T` (0..1, 0 = midnight, or HH:MM): the clock stopped there, in
    // the window, `--screenshot` and `--bench`. Without it screenshots and
    // benchmarks draw `Lighting::default()`. `--day-seconds N`: how long a
    // day takes in the window (120 shows a whole one in two minutes).
    // Refused rather than defaulted, like `--size`.
    let time_flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args.get(i + 1).map(String::as_str).unwrap_or(""))
    };
    // `--sky flat|clear|clouds`: what the sky shows wherever there is an hour,
    // in place of the settings' choice, until `[S]` makes another; without
    // either it goes with the far terrain's quality, and has clouds from Medium
    // up. `--day N`: which day of the world a `--time` is in, 0 the first: each
    // has its own clouds.
    let sky = time_flag("--sky").map(|text| {
        settings::SkyDetail::parse(text).unwrap_or_else(|| {
            eprintln!("--sky needs flat, clear or clouds");
            std::process::exit(2);
        })
    });
    // `--light on|off`: the world in the light of the sky and of lamps, or
    // as it was before there was light -- level 15 on every face, and light
    // no reason to keep two faces apart (`docs/LIGHT.md` step 7). For the
    // window, a benchmark and a screenshot from an eye; a flight draws the
    // game's.
    let light = time_flag("--light").is_none_or(|text| {
        day::parse_on_off(text).unwrap_or_else(|| {
            eprintln!("--light needs on or off");
            std::process::exit(2);
        })
    });
    let day = time_flag("--day").map_or(0, |text| {
        text.parse::<u32>().unwrap_or_else(|_| {
            eprintln!("--day needs a whole number, 0 for the first day");
            std::process::exit(2);
        })
    });
    // Several of them for `--screenshot` (`day::parse_times`).
    let hours: Vec<day::Moment> = time_flag("--time").map_or(Vec::new(), |text| {
        let shares = day::parse_times(text).unwrap_or_else(|| {
            eprintln!(
                "--time needs a share of the day (0 to under 1) or HH:MM, e.g. 19:30; \
                 --screenshot also takes several (06:30,12:00) or a film (17:00..21:30/200)"
            );
            std::process::exit(2);
        });
        shares
            .into_iter()
            .map(|share| day::Moment {
                days: f64::from(day) + f64::from(share),
                seed: cubara_world::World::new().seed(),
                sky,
            })
            .collect()
    });
    if hours.len() > 1 && !args.iter().any(|a| a == "--screenshot") {
        eprintln!("only --screenshot shows several times: give --time one");
        std::process::exit(2);
    }
    let hour = hours.first().copied();
    let day_seconds = time_flag("--day-seconds").map(|text| {
        day::parse_day_seconds(text).unwrap_or_else(|| {
            eprintln!("--day-seconds needs a number of seconds above 0, e.g. 120");
            std::process::exit(2);
        })
    });
    // `--ring-schedule 0:10,1:18,2:32,3:64`: the voxel rings' radii, for the
    // window, a benchmark or a flight (issue #492). The quality's without the
    // flag (`Rings::at`); refused rather than defaulted, like `--size`.
    let rings = ring_schedule::Rings::of_args(&args).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    // `--far-quad-scale F`: the far terrain's quads, error bound and floor F
    // times as wide on screen as its quality names them, in place of the
    // game's `FAR_QUAD_SCALE` -- for the window, a benchmark, a flight or a
    // screenshot, to measure what another size costs and looks like (issue
    // #422). Refused rather than defaulted, like `--size`.
    let far_quad_scale = args.iter().position(|a| a == "--far-quad-scale").map_or(
        far_streaming::FAR_QUAD_SCALE,
        |i| {
            args.get(i + 1)
                .and_then(|t| far_streaming::parse_quad_scale(t))
                .unwrap_or_else(|| {
                    eprintln!("--far-quad-scale needs a number from 0.5 to 8, e.g. 2.5");
                    std::process::exit(2);
                })
        },
    );
    // `--far-trees off|on`: whether the far terrain draws the world's trees
    // (issue #433 item 1). On unless asked otherwise: `off` is the same
    // commit drawing bare far ground, for an A/B of what they cost and look
    // like, as `--fog off` is.
    let far_trees = match args.iter().position(|a| a == "--far-trees") {
        None => true,
        Some(i) => match args.get(i + 1).map(String::as_str) {
            Some("on") => true,
            Some("off") => false,
            _ => {
                eprintln!("--far-trees needs off or on");
                std::process::exit(2);
            }
        },
    };
    // `--water-look FIELD=VALUE[,...]`: how water that runs looks, in place
    // of the game's own (`cubara_voxel::WaterLook`), in the window, a
    // screenshot from an eye or `--bench RADIUS` -- to compare looks, and to
    // measure what one costs. Refused rather than defaulted, like `--size`.
    let water_look = time_flag("--water-look").map_or(cubara_voxel::WaterLook::GAME, |text| {
        cubara_voxel::WaterLook::parse(text).unwrap_or_else(|e| {
            eprintln!("--water-look: {e}, e.g. --water-look foam=0.6,white=0.7");
            std::process::exit(2);
        })
    });
    let present = args.iter().position(|a| a == "--present").map(|i| {
        args.get(i + 1)
            .and_then(|m| present::parse_present(m))
            .unwrap_or_else(|| {
                eprintln!("--present needs fifo, fiforelaxed, mailbox or immediate");
                std::process::exit(2);
            })
    });
    let frame_latency = args.iter().position(|a| a == "--frame-latency").map(|i| {
        args.get(i + 1)
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or_else(|| {
                eprintln!("--frame-latency needs a whole number of frames, 1 or more");
                std::process::exit(2);
            })
    });

    // `--bench walk --window`: the same walk, in the game's own window, with
    // the real presenting surface (issue #388). It is the normal start below
    // with a recorder attached, not another loop.
    let bench = window_walk.then(|| {
        let value = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|j| args.get(j + 1))
        };
        let number = |name: &str| {
            value(name).map(|t| {
                t.parse::<f32>().unwrap_or_else(|_| {
                    eprintln!("{name} needs a number");
                    std::process::exit(2);
                })
            })
        };
        let size = args.iter().any(|a| a == "--size").then(|| {
            value("--size")
                .and_then(|s| bench::parse_size(s))
                .unwrap_or_else(|| {
                    eprintln!("--size needs WIDTHxHEIGHT, e.g. --size 2560x1440");
                    std::process::exit(2);
                })
        });
        let fullscreen = args.iter().any(|a| a == "--fullscreen");
        let rebuild_at = number("--rebuild-at");
        if fullscreen && rebuild_at.is_some() {
            eprintln!("--rebuild-at: a fullscreen window cannot be resized");
            std::process::exit(2);
        }
        let fly = args.iter().any(|a| a == "--fly");
        WindowBench {
            process_start,
            seconds: number("--seconds").unwrap_or(60.0),
            fly,
            fullscreen,
            size,
            rebuild_at,
            trace_path: value("--trace").map(std::path::PathBuf::from),
            script: flight::WalkScript::new(fly),
            script_start: None,
            trace: present::Trace::default(),
            focus_lost: 0,
            tune_started: false,
            tune_done: None,
            rebuild_asked: None,
            start: None,
        }
    });

    // A video is no measurement: its clock goes by its frames, so it may take the
    // slow cores and leave the machine quiet.
    let asked = |a: &str| args.iter().any(|b| b == a);
    if asked("--bench") && !asked("--frames-every") && !full_speed::ask() {
        log::warn!("the system may run this measurement on its slow cores");
    }

    // A watchdog: an occluded window can stop redrawing, and under Fifo
    // `nextDrawable` blocks inside `render`, so nothing in the loop could end
    // the run. Past the run's length plus a slack, say so and stop.
    if let Some(b) = &bench {
        let limit =
            std::time::Duration::from_secs_f64(f64::from(b.seconds) + present::WATCHDOG_SLACK);
        let start = b.process_start;
        std::thread::spawn(move || {
            std::thread::sleep(limit.saturating_sub(start.elapsed()));
            eprintln!(
                "--bench walk --window: no result {:.0} s after start (window occluded or not redrawing?); aborting",
                limit.as_secs_f64()
            );
            std::process::exit(3);
        });
    }

    // Headless benchmark mode:
    // `cargo run --release -- --bench [radius] [--size WIDTHxHEIGHT]`.
    if let Some(i) = args
        .iter()
        .position(|a| a == "--bench")
        .filter(|_| !window_walk)
    {
        let target = bench::parse_target(args.get(i + 1).map(String::as_str));
        let size = match args.iter().position(|a| a == "--size") {
            // Refused rather than defaulted: a typo silently measuring 1080p
            // would be recorded as the size that was asked for.
            Some(j) => match args.get(j + 1).and_then(|s| bench::parse_size(s)) {
                Some(size) => size,
                None => {
                    eprintln!("--size needs WIDTHxHEIGHT, e.g. --size 2560x1440");
                    std::process::exit(2);
                }
            },
            None => bench::DEFAULT_SIZE,
        };
        let flag = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|j| args.get(j + 1))
        };
        let eye = flag("--eye").map(|text| {
            bench::parse_eye(text).unwrap_or_else(|| {
                eprintln!("--eye needs X,Y,Z in blocks, e.g. --eye 8,40,8");
                std::process::exit(2);
            })
        });
        let squash = match flag("--squash") {
            Some(text) => match text.parse::<i32>() {
                Ok(k) if k >= 1 => Some(k),
                _ => {
                    eprintln!("--squash needs a whole number of at least 1");
                    std::process::exit(2);
                }
            },
            // The old band, for comparing against rows measured before it went.
            None if args.iter().any(|a| a == "--band") => None,
            // What the game streams with.
            None => Some(streaming::VERTICAL_LOD_SQUASH),
        };
        let overlay = args.iter().any(|a| a == "--overlay");
        let gpu_timing = match flag("--gpu-timing") {
            Some(text) => bench::parse_gpu_timing_mode(text).unwrap_or_else(|| {
                eprintln!("--gpu-timing needs off, auto, or on");
                std::process::exit(2);
            }),
            None => bench::GpuTimingMode::default(),
        };
        // Default on (this is what every other row in BENCHMARKS.md now
        // measures); `off` is the same-commit, same-run A/B a package that
        // changes shading needs -- see bench.rs's `run` for why.
        let fog = match flag("--fog").map(String::as_str) {
            Some("off") => false,
            Some("on") | None => true,
            Some(_) => {
                eprintln!("--fog needs off or on");
                std::process::exit(2);
            }
        };
        // `--bench gate`: the owner's three eyes at the game's own view
        // distance, and one GATE line -- what `check-phase-gate.sh` runs.
        // Exits 0 either way, like every `--bench`: the GATE line is the
        // answer, and the script reads that rather than trusting a code.
        // `--eyes peak,valley` measures those alone, and `CUBARA_TRY` ways of
        // drawing by `--turns N` turns (`tries.rs`): neither is the gate.
        let radius = match target {
            bench::Target::Radius(radius) => radius,
            bench::Target::Gate => {
                // The landscape eyes (issue #349): found by rules on the
                // gate's fixed seed. `--old-eyes` measures the three fixed
                // points every BENCHMARKS.md row before #349 measured.
                let eyes: Vec<bench::GateEye> = if args.iter().any(|a| a == "--old-eyes") {
                    bench::GATE_EYES.to_vec()
                } else {
                    bench::landscape_eyes().0.to_vec()
                };
                let named = flag("--eyes").map(String::as_str);
                let eyes = or_exit(bench::eyes_named(&eyes, named));
                let turns = flag("--turns").and_then(|t| t.parse().ok()).unwrap_or(3);
                let ways = std::env::var("CUBARA_TRY").ok();
                let ways = or_exit(tries::Tries::of(ways.as_deref(), turns));
                let tries = bench::try_qualities(
                    1000.0,
                    size,
                    overlay,
                    gpu_timing,
                    fog,
                    (far_quad_scale, far_trees, light, biomes),
                    rings,
                    &eyes,
                    hour,
                    far_quality_of(&args),
                    &ways,
                );
                let whole = named.is_none() && ways.each.is_empty();
                let line = if whole {
                    bench::gate_line(&tries, 1000.0).1
                } else {
                    bench::some_eyes_line(&tries, &ways)
                };
                log::info!("{line} | {}", bench::eyes_line(&eyes));
                return;
            }
            // `--bench wood [--turns N]`: what a wood costs the workers and then a frame,
            // the wood off and on by turns, three times each (`docs/BIOMES.md` §11): that of
            // `--biomes wood`, or with `--biomes on` the lands'. With 0 turns the workers
            // alone, and no GPU is asked for.
            bench::Target::Wood => {
                let turns = flag("--turns").and_then(|t| t.parse().ok()).unwrap_or(3);
                let woods = [Biomes::Wood, Biomes::On][usize::from(biomes == Biomes::On)];
                let eye = bench::wood_eye(woods);
                log::info!("{}", worldgen_cost::wood_run(eye.eye, woods).line());
                if turns == 0 {
                    return;
                }
                let quality = far_quality_of(&args).unwrap_or(bench::WOOD_QUALITY);
                let runs = bench::wood_runs(turns, |wood| {
                    let biomes = if wood { woods } else { Biomes::Off };
                    let tries = bench::try_qualities(
                        bench::WOOD_FLOOR,
                        size,
                        overlay,
                        gpu_timing,
                        fog,
                        (far_quad_scale, far_trees, light, biomes),
                        rings,
                        &[eye],
                        hour,
                        Some(quality),
                        &tries::Tries::default(),
                    );
                    tries[0].1[0].1
                });
                log::info!("{} | {}", bench::wood_line(&eye, &runs), quality.name());
                return;
            }
            // `--bench tune [--target FPS]`: the best far-terrain quality that
            // holds this PC's frame-rate target -- by default a 60 Hz monitor's
            // -- written to its settings. What the game runs on its own, with
            // its monitor's refresh rate and its window's size.
            // `--bench flight [--path low|high|down|peak|canyon] [--eye X,Y,Z] [--look DX,DY,DZ] [--seconds S]
            // [--speed B] [--fps F] [--every S] [--frames DIR [--frames-every N]]`: how much of the screen is
            // still loading while flying at the game's speed.
            // `--bench walk [--seconds S] [--fps F] [--fly]`: the whole frame's
            // time while a scripted player walks (or, with `--fly`, spectates
            // flying forward).
            // `--bench walk --window --world DIR [--seconds S] [--fly]
            // [--fullscreen] [--size WxH] [--no-tune] [--present MODE] [--pace]
            // [--rebuild-at S] [--trace FILE]`: the same walk in the game's own
            // window for 60 s from process start, timed present to present.
            // `--bench worldgen`: what generating the world costs -- a column,
            // a chunk, a level-2 node, a far patch at four levels -- around
            // the gate's four eyes; then the maps, the climate (#361), a
            // chunk wholly in rock and what the rock layers would cost (#570). No
            // GPU (issue #349).
            bench::Target::Worldgen => {
                let (eyes, landscape) = bench::landscape_eyes();
                log::info!("{}", bench::eyes_line(&eyes));
                log::info!("EYES: {landscape:?}");
                let registry = cubara_render::load_registry();
                let blocks = cubara_world::TerrainBlocks::from_registry(&registry)
                    .with_oak(&game::load_structure_registry(), &registry)
                    .with_ores(&game::load_ore_registry(), &registry);
                let gen = cubara_world::WorldGen::new(bench::GATE_SEED);
                let points = eyes.map(|e| e.eye);
                log::info!("{}", worldgen_cost::run(&gen, blocks, &points).line());
                log::info!("{}", worldgen_cost::maps_run(&gen).line());
                log::info!("{}", worldgen_cost::climate_run(&gen, &points).line());
                log::info!("{}", worldgen_cost::rock_run(&gen, blocks, &points).line());
                let layers = worldgen_cost::layers_run(bench::GATE_SEED, blocks, &points);
                log::info!("{}", layers.line());
                return;
            }
            // `--bench edits [--ticks N]`: the tick's CPU cost with 0 and
            // 10,000 edits, a mesh job's snapshot held across every tick
            // (issue #387); and what running water costs it (`fluid_cost`). No GPU.
            bench::Target::Edits => {
                let ticks = flag("--ticks")
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(tick_cost::DEFAULT_TICKS);
                log::info!("{}", tick_cost::compare(ticks).line());
                for line in fluid_cost::measure(ticks) {
                    log::info!("{line}");
                }
                return;
            }
            bench::Target::Walk => {
                let seconds = flag("--seconds")
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(30.0);
                let fps = flag("--fps").and_then(|t| t.parse().ok()).unwrap_or(60);
                let fly = args.iter().any(|a| a == "--fly");
                match flight::walk(seconds, size, fps, fly, hour) {
                    Some(report) => {
                        log::info!("{}", report.cold_start.line());
                        log::info!("{}", report.line());
                    }
                    None => log::error!("WALK: no GPU to walk on"),
                }
                return;
            }
            // `--bench reload [--eye X,Y,Z] [--look DX,DY,DZ] [--away BLOCKS]
            // [--fps F] [--frames DIR] [--overlap]`: jump the eye away, let
            // that settle, jump back, and say in what order the picture
            // returns. `--overlap` also probes every frame for the far
            // terrain drawn in front of drawn voxels (#465) and sizes the
            // opening's last step: two more draws a frame, so its times do
            // not compare with a run without it.
            bench::Target::Reload => {
                let number = |name: &str, default: f32| {
                    flag(name).map_or(default, |t| {
                        t.parse().unwrap_or_else(|_| {
                            eprintln!("{name} needs a number");
                            std::process::exit(2);
                        })
                    })
                };
                let look = flag("--look").map_or([1.0, -0.15, 0.3], |text| {
                    bench::parse_eye(text).unwrap_or_else(|| {
                        eprintln!("--look needs DX,DY,DZ, e.g. --look 1,-0.15,0.3");
                        std::process::exit(2);
                    })
                });
                let reload = reload::Reload {
                    flight: flight::Flight {
                        hour,
                        start: eye.unwrap_or_else(|| {
                            flight::gate_flight_named("low").expect("a gate flight").1
                        }),
                        look,
                        speed: flight::FLY_SPEED,
                        seconds: 0.0,
                        fps: number("--fps", 60.0) as u32,
                        every: 0.25,
                        size,
                        quality: far_streaming::FarQuality::High,
                        far_quad_scale,
                        far_trees,
                        morph: !args.iter().any(|a| a == "--no-morph"),
                        transition: transition_of(&args),
                        swap_fade: swap_fade_of(&args),
                        rings: ring_schedule::Rings::at(far_streaming::FarQuality::High, rings),
                    },
                    away: number("--away", 5000.0),
                    overlap: args.iter().any(|a| a == "--overlap"),
                };
                match reload::reload(&reload, flag("--frames").map(std::path::Path::new)) {
                    Some(report) => {
                        for line in report.timeline(number("--every", 0.25)) {
                            log::info!("{line}");
                        }
                        log::info!("{}", report.line());
                        log::info!("{}", report.stall_line());
                        if let Some(line) = report.overlap_line() {
                            log::info!("{line}");
                        }
                    }
                    None => log::error!("RELOAD: no GPU to reload on"),
                }
                return;
            }
            bench::Target::Flight => {
                let number = |name: &str, default: f32| {
                    flag(name).map_or(default, |t| {
                        t.parse().unwrap_or_else(|_| {
                            eprintln!("{name} needs a number");
                            std::process::exit(2);
                        })
                    })
                };
                // `--path NAME`: one of the gate's four, start, direction and
                // length found and not typed (`flight::gate_flights`); the
                // low one unless told. `--toward-peak` is `--path peak`, the
                // owner's flight toward a mountain, the one he sees holes
                // on. `--eye`, `--look` and `--seconds` go before the path's.
                let path = if args.iter().any(|a| a == "--toward-peak") {
                    "peak"
                } else {
                    flag("--path").map_or("low", |s| s.as_str())
                };
                let Some((_, start, toward, seconds)) = flight::gate_flight_named(path) else {
                    eprintln!("--path is low, high, down, peak or canyon, not {path}");
                    std::process::exit(2);
                };
                let look = flag("--look").map_or(toward, |text| {
                    bench::parse_eye(text).unwrap_or_else(|| {
                        eprintln!("--look needs DX,DY,DZ, e.g. --look 1,-0.15,0.3");
                        std::process::exit(2);
                    })
                });
                let flight = flight::Flight {
                    hour,
                    start: eye.unwrap_or(start),
                    look,
                    speed: number("--speed", flight::FLY_SPEED),
                    seconds: number("--seconds", seconds),
                    fps: number("--fps", 60.0) as u32,
                    every: number("--every", 0.25),
                    size,
                    quality: far_streaming::FarQuality::High,
                    far_quad_scale,
                    far_trees,
                    morph: !args.iter().any(|a| a == "--no-morph"),
                    transition: transition_of(&args),
                    swap_fade: swap_fade_of(&args),
                    rings: ring_schedule::Rings::at(far_streaming::FarQuality::High, rings),
                };
                // `--frames-every N`: also write every Nth rendered frame to
                // the `--frames` directory, numbered, for a video.
                let video_every = flag("--frames-every").map(|t| {
                    t.parse::<u32>()
                        .ok()
                        .filter(|&n| n >= 1)
                        .unwrap_or_else(|| {
                            eprintln!("--frames-every needs a whole number of at least 1");
                            std::process::exit(2);
                        })
                });
                if video_every.is_some() && flag("--frames").is_none() {
                    eprintln!("--frames-every needs --frames DIR");
                    std::process::exit(2);
                }
                // `--lod-motion [only|frozen]`: after the flight (or, with a
                // word, instead of it) what the level of detail moved on
                // screen along the same line (issue #492, `lod_motion`).
                let motion = lod_motion::Ask::of_args(&args).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(2);
                });
                if matches!(motion, lod_motion::Ask::No | lod_motion::Ask::Also) {
                    match flight::fly(
                        &flight,
                        flag("--frames").map(std::path::Path::new),
                        video_every,
                    ) {
                        Some(report) => {
                            log::info!("{}", report.line());
                            log::info!("{}", report.worst_frames_line());
                            log::info!("{}", report.transition_line(&flight));
                            log::info!("{}", report.lifts_line());
                            log::info!("{}", threads::ThreadBudget::of_this_machine());
                        }
                        None => log::error!("FLIGHT: no GPU to fly on"),
                    }
                }
                if motion != lod_motion::Ask::No {
                    match lod_motion::measure(
                        &flight,
                        motion == lod_motion::Ask::Frozen,
                        flag("--frames").map(std::path::Path::new),
                    ) {
                        Some(report) => log::info!("{}", report.line()),
                        None => log::error!("LOD MOTION: no GPU to fly on"),
                    }
                }
                return;
            }
            bench::Target::Tune => {
                let target_fps = flag("--target")
                    .and_then(|t| t.parse::<u32>().ok())
                    .unwrap_or(60);
                let tries = bench::try_qualities(
                    target_fps as f64,
                    size,
                    overlay,
                    gpu_timing,
                    fog,
                    (far_quad_scale, far_trees, light, Biomes::Off),
                    // What is written to the settings is for each quality's own
                    // rings, whatever `--ring-schedule` says.
                    None,
                    &bench::GATE_EYES,
                    // What is written to the settings is chosen as ever.
                    None,
                    None,
                    &tries::Tries::default(),
                );
                let far = bench::best_quality(&tries, target_fps as f64)
                    .unwrap_or(far_streaming::FarQuality::Off);
                let chosen = settings::Settings {
                    far,
                    tuned: Some(settings::Tuned {
                        target_fps,
                        gpu: bench::adapter_name().unwrap_or_default(),
                    }),
                    by_hand: false,
                    // The rest is not the benchmark's to decide:
                    // `accept_tuned` keeps what the settings file says.
                    ..settings::Settings::default()
                };
                // The player may have picked a quality by hand while this ran;
                // theirs stands, and the file is left as they wrote it.
                let Some(chosen) = settings::accept_tuned(
                    &settings::load(&paths.settings).unwrap_or_default(),
                    chosen,
                ) else {
                    log::info!("TUNE: the quality was picked by hand; leaving it");
                    return;
                };
                match settings::save(&paths.settings, &chosen) {
                    Ok(()) => log::info!(
                        "TUNE: {} holds {target_fps} FPS on {}",
                        far.name(),
                        chosen.tuned.as_ref().map_or("", |t| t.gpu.as_str())
                    ),
                    Err(e) => log::error!(
                        "TUNE: {} holds {target_fps} FPS, but the settings could not be saved: {e}",
                        far.name()
                    ),
                }
                return;
            }
        };
        bench::run(
            radius,
            size,
            bench::View {
                floor: flag("--floor").and_then(|n| n.parse().ok()).unwrap_or(0),
                eye,
                squash,
                far: far_quality_of(&args).or(args
                    .iter()
                    .any(|a| a == "--far")
                    .then_some(far_streaming::FarQuality::High)),
                far_quad_scale,
                far_trees,
                biomes,
                // Without `--far` too: the near ground the game draws.
                rings: ring_schedule::Rings::at(far_streaming::FarQuality::High, rings),
                hour,
                water_look,
                light,
            },
            overlay,
            gpu_timing,
            fog,
            &tries::Tries::default(),
        );
        return;
    }

    // Headless screenshot mode: `cargo run --release -- --screenshot [path]`.
    if let Some(i) = args.iter().position(|a| a == "--screenshot") {
        let path = args
            .get(i + 1)
            .filter(|p| !p.starts_with("--"))
            .map(String::as_str)
            .unwrap_or("cubara.png");
        let value = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .map(String::as_str)
        };
        // `--stand X,Z`: the eye a player standing on that block column has
        // (`screenshot::standing_eye`), in place of `--eye`'s free one, and
        // the game's own render distance unless `--radius` says otherwise --
        // so the shot shows what the window shows from there. Refused rather
        // than defaulted, like `--size`: a typo must not silently become the
        // orbit shot.
        let stand = args.iter().any(|a| a == "--stand").then(|| {
            value("--stand")
                .and_then(screenshot::parse_column)
                .unwrap_or_else(|| {
                    eprintln!("--stand needs X,Z in whole blocks, e.g. --stand 120,-40");
                    std::process::exit(2);
                })
        });
        if stand.is_some() && args.iter().any(|a| a == "--eye") {
            eprintln!("--stand and --eye both place the eye: give one of them");
            std::process::exit(2);
        }
        // `--canyon-floor drawn|river|green|dry`: one kind of floor in every canyon,
        // for the owner to judge. A shot from an eye only, and refused rather than
        // defaulted, as above.
        let floors = args.iter().any(|a| a == "--canyon-floor").then(|| {
            value("--canyon-floor")
                .and_then(screenshot::parse_floors)
                .unwrap_or_else(|| {
                    eprintln!("--canyon-floor needs drawn, river, green or dry");
                    std::process::exit(2);
                })
        });
        if floors.is_some() && stand.is_none() && !args.iter().any(|a| a == "--eye") {
            eprintln!("--canyon-floor needs an eye: give --eye X,Y,Z or --stand X,Z");
            std::process::exit(2);
        }
        let floors = floors.unwrap_or_default();
        let eye = match stand {
            Some((x, z)) => {
                let world = biomes::world(screenshot::world_with(floors), biomes);
                let eye = screenshot::standing_eye(world.worldgen(), x, z);
                log::info!("--stand {x},{z}: the eye at {eye:?}");
                Some(eye)
            }
            None => value("--eye").and_then(bench::parse_eye),
        };
        let radius = if stand.is_some() {
            streaming::render_radius_chunks()
        } else {
            32
        };
        // `--dirt-color RRGGBB`: a candidate soil colour for the owner to
        // choose from (issue #493). Diagnostic, and a shot from an eye only.
        // Refused rather than defaulted: a typo must not silently be the
        // game's own colour in a comparison.
        let palette = cubara_render::materials::Palette {
            soil: args.iter().any(|a| a == "--dirt-color").then(|| {
                value("--dirt-color")
                    .and_then(cubara_render::materials::Palette::parse_soil)
                    .unwrap_or_else(|| {
                        eprintln!("--dirt-color needs RRGGBB in hex, e.g. --dirt-color 6b5138");
                        std::process::exit(2);
                    })
            }),
            ..biomes.palette()
        };
        if palette.soil.is_some() && eye.is_none() {
            eprintln!("--dirt-color needs an eye: give --eye X,Y,Z or --stand X,Z");
            std::process::exit(2);
        }
        let view = eye.map(|eye| screenshot::View {
            eye,
            look: value("--look")
                .and_then(bench::parse_eye)
                .unwrap_or([1.0, -0.2, 0.0]),
            radius: value("--radius")
                .and_then(|r| r.parse().ok())
                .unwrap_or(radius),
            size: value("--size")
                .and_then(bench::parse_size)
                .unwrap_or((1920, 1080)),
            far_quad_scale,
            far_trees,
            floors,
            palette,
            water_look,
            light,
        });
        // Static overlay text -- the pause menu or console, for a review
        // screenshot of `Hud::menu` with no window (`--screenshot menu.png
        // --menu "line one\nline two"`, `\n` unescaped since a shell arg
        // can't carry a real newline).
        let menu = value("--menu").map(|m| m.replace("\\n", "\n"));
        // `--starts 1,2,3`: the first sight of each of these worlds, instead.
        if let Some(seeds) = value("--starts") {
            let seeds: Vec<u64> = seeds
                .split(',')
                .map(|s| {
                    s.trim().parse().unwrap_or_else(|_| {
                        eprintln!("--starts takes seeds, e.g. --starts 1,2,3");
                        std::process::exit(2);
                    })
                })
                .collect();
            let view = view.unwrap_or(screenshot::View {
                eye: [0.0; 3],
                look: [1.0, -0.2, 0.0],
                radius: streaming::render_radius_chunks(),
                size: value("--size")
                    .and_then(bench::parse_size)
                    .unwrap_or((640, 360)),
                far_quad_scale,
                far_trees,
                floors,
                palette,
                water_look,
                light,
            });
            screenshot::starts(path, &seeds, view, &paths, &hours, biomes);
            return;
        }
        screenshot::run(path, view, menu, &paths, &hours, biomes, None);
        return;
    }

    let event_loop = EventLoop::new().expect("create event loop");
    // Poll continuously rather than waiting for OS events — we want max FPS.
    event_loop.set_control_flow(ControlFlow::Poll);

    // Join somebody else's world: `cargo run --release -- --connect 192.168.0.5:25650`.
    let connect_to = args
        .iter()
        .position(|a| a == "--connect")
        .map(|i| match args.get(i + 1) {
            Some(addr) => addr.clone(),
            None => {
                eprintln!("--connect needs an address, e.g. --connect 192.168.0.5:25650");
                std::process::exit(2);
            }
        });

    // The window keeps what it plays: a land that is only being tried never in the
    // owner's own world, and a world joined is its server's.
    let its_own = connect_to.is_none() && present::refuse_owners_world(&paths).is_ok();
    if biomes != Biomes::Off && !its_own {
        eprintln!("--biomes in a window needs --world <dir>: a test's own world");
        std::process::exit(2);
    }

    let mut app = App {
        _profiler: Profiler::init(),
        connect_to,
        game: Game::over(
            paths.clone(),
            cubara_server::Server::over(biomes::world(cubara_world::World::new(), biomes)),
        ),
        paths,
        biomes,
        bench,
        no_tune,
        far_quad_scale,
        no_morph,
        transition,
        swap_fade,
        rings,
        light,
        no_far_trees: !far_trees,
        water_look,
        present,
        frame_latency,
        pace: args.iter().any(|a| a == "--pace").then(Pace::new),
        settings: settings::Settings {
            sky_asked: sky,
            ..settings::Settings::default()
        },
        hour: day::Hour::of_flags(hour.map(|m| m.days), day_seconds, window_walk),
        ..App::default()
    };
    // A benchmark is not somebody's game: it keeps nothing.
    if app.bench.is_some() {
        app.game.no_autosave();
    }
    event_loop.run_app(&mut app).expect("run app");
}

/// How a detail swap is shown (issue #492): `--transition dither`, the
/// game's and what no flag means, a dithered cross-fade of the two levels,
/// each at its own heights; or `--transition morph`, the distance morph and
/// slide the game had before. Anything else stops the run rather than
/// falling back, like `--size`.
fn transition_of(args: &[String]) -> cubara_render::Transition {
    match parse_transition(args) {
        Ok(transition) => transition,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}

/// `--far-quality off|low|medium|high`: the far terrain's quality, held. For
/// `--bench gate`, which else goes from the best down until one meets the
/// target, and for `--bench N`, which else has no far terrain. A name it does
/// not know stops the run rather than falling back, like `--size`.
fn far_quality_of(args: &[String]) -> Option<far_streaming::FarQuality> {
    let i = args.iter().position(|a| a == "--far-quality")?;
    let named = args
        .get(i + 1)
        .and_then(|name| far_streaming::FarQuality::parse(name));
    if named.is_none() {
        eprintln!("--far-quality needs off, low, medium or high");
        std::process::exit(2);
    }
    named
}

/// What was asked for, or the end of the program with what is wrong with it.
fn or_exit<T>(asked: Result<T, String>) -> T {
    asked.unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    })
}

/// [`transition_of`], without the exit.
fn parse_transition(args: &[String]) -> Result<cubara_render::Transition, String> {
    let Some(i) = args.iter().position(|a| a == "--transition") else {
        return Ok(cubara_render::Transition::default());
    };
    match args.get(i + 1).map(String::as_str) {
        Some("morph") => Ok(cubara_render::Transition::Morph),
        Some("dither") => Ok(cubara_render::Transition::Dither),
        other => Err(format!(
            "--transition wants morph or dither, not {}",
            other.unwrap_or("nothing")
        )),
    }
}

/// How long a detail swap slides (issue #380, R6) or dissolves (#492):
/// `--swap-fade-ms N`, or the transition's own
/// ([`cubara_render::Transition::fade`]). 0 swaps at
/// once, as before R6. A value that is not a whole number of milliseconds
/// stops the run rather than falling back, like `--size`.
fn swap_fade_of(args: &[String]) -> std::time::Duration {
    let Some(i) = args.iter().position(|a| a == "--swap-fade-ms") else {
        return parse_transition(args).unwrap_or_default().fade();
    };
    match args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) {
        Some(ms) => std::time::Duration::from_millis(ms),
        None => {
            eprintln!("--swap-fade-ms wants a whole number of milliseconds (0: no slide)");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--swap-fade-ms N` sets how long a detail swap takes (#380); with
    /// none the game's fade, and 0 is every swap at once.
    #[test]
    fn the_swap_fade_is_the_games_unless_asked_otherwise() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(swap_fade_of(&args(&["cubara"])), cubara_render::DITHER_FADE);
        assert_eq!(
            swap_fade_of(&args(&["cubara", "--swap-fade-ms", "0"])),
            std::time::Duration::ZERO
        );
        assert_eq!(
            swap_fade_of(&args(&[
                "cubara",
                "--bench",
                "flight",
                "--swap-fade-ms",
                "400"
            ])),
            std::time::Duration::from_millis(400)
        );
    }

    /// **The game dissolves its swaps**, over 400 ms (#492), with no flag or
    /// with `--transition dither`; `morph` is the morph and 250 ms slide it
    /// had; `--swap-fade-ms` sets either; anything else is refused.
    #[test]
    fn the_swaps_dissolve_unless_the_morph_is_asked_for() {
        use cubara_render::Transition::{Dither, Morph};
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_transition(&args(&["cubara"])), Ok(Dither));
        assert_eq!(
            parse_transition(&args(&["cubara", "--transition", "morph"])),
            Ok(Morph)
        );
        let dither = args(&["cubara", "--bench", "flight", "--transition", "dither"]);
        assert_eq!(parse_transition(&dither), Ok(Dither));
        assert_eq!(swap_fade_of(&dither), cubara_render::DITHER_FADE);
        assert_eq!(
            cubara_render::DITHER_FADE,
            std::time::Duration::from_millis(400)
        );
        assert_eq!(
            swap_fade_of(&args(&[
                "cubara",
                "--transition",
                "dither",
                "--swap-fade-ms",
                "150"
            ])),
            std::time::Duration::from_millis(150)
        );
        assert_eq!(
            swap_fade_of(&args(&["cubara", "--transition", "morph"])),
            cubara_render::FADE
        );
        assert!(parse_transition(&args(&["cubara", "--transition", "fade"])).is_err());
        assert!(parse_transition(&args(&["cubara", "--transition"])).is_err());
    }

    /// **Right mines, left places.** The owner asked for it the other way round
    /// from the genre, so it is pinned: a later refactor that "corrects" it
    /// back has to do so deliberately.
    #[test]
    fn the_right_button_mines_and_the_left_places() {
        assert_eq!(hand_for(MouseButton::Right), Some(Hand::Mine));
        assert_eq!(hand_for(MouseButton::Left), Some(Hand::Place));
    }

    /// Nothing else reaches the world.
    ///
    /// A middle click that quietly placed a block would be a very confusing
    /// afternoon, and `_ =>` arms are where that kind of thing hides.
    #[test]
    fn other_buttons_do_nothing_to_the_world() {
        assert_eq!(hand_for(MouseButton::Middle), None);
        assert_eq!(hand_for(MouseButton::Back), None);
        assert_eq!(hand_for(MouseButton::Other(9)), None);
    }

    #[test]
    fn escape_opens_the_pause_menu_when_nothing_else_is_open() {
        let game = Game::new();
        assert_eq!(escape_action(&game), EscapeAction::OpenPauseMenu);
    }

    #[test]
    fn escape_closes_whichever_screen_is_actually_open() {
        let mut game = Game::new();
        game.toggle_pause();
        assert_eq!(escape_action(&game), EscapeAction::ClosePauseMenu);

        game.toggle_pause(); // back to nothing open
        game.open_console();
        assert_eq!(escape_action(&game), EscapeAction::CancelConsole);

        game.console_cancel();
        game.toggle_inventory(); // opening needs no assets; see `Game::toggle_inventory`
        assert_eq!(escape_action(&game), EscapeAction::CloseInventory);
    }

    #[test]
    fn menu_text_is_none_with_nothing_open() {
        let game = Game::new();
        assert_eq!(menu_text(&game), None);
    }

    #[test]
    fn menu_text_shows_the_current_play_mode() {
        let mut game = Game::new();
        game.toggle_pause();
        assert!(
            menu_text(&game).is_some_and(|t| t.contains("Survival")),
            "a fresh game starts in survival"
        );

        game.set_creative(true);
        assert!(
            menu_text(&game).is_some_and(|t| t.contains("Creative")),
            "the pause menu must reflect the switch, not just the game's own state"
        );
    }

    #[test]
    fn t_and_every_way_to_type_a_slash_open_the_console() {
        assert!(opens_console(KeyCode::KeyT, Some("t")));
        assert!(opens_console(KeyCode::Slash, Some("-")));
        assert!(opens_console(KeyCode::Digit7, Some("/")));
        assert!(opens_console(KeyCode::NumpadDivide, Some("/")));
        assert!(!opens_console(KeyCode::Digit7, Some("7")));
        assert!(!opens_console(KeyCode::KeyC, None));
    }

    #[test]
    fn menu_text_says_when_you_are_spectating() {
        let mut game = Game::new();
        game.key_input(winit::keyboard::KeyCode::F4, true);
        game.advance(cubara_sim::TICK_DT);
        assert!(game.is_spectating());
        game.toggle_pause();
        let text = menu_text(&game).unwrap();
        assert!(text.contains("play mode: Survival (spectating)"), "{text}");
    }

    #[test]
    fn menu_text_offers_new_world_and_asks_before_doing_it() {
        let mut game = Game::new();
        game.toggle_pause();
        let first = menu_text(&game).unwrap();
        assert!(first.contains("[N] New World"), "{first}");
        game.press_new_world();
        let armed = menu_text(&game).unwrap();
        assert!(
            armed.contains("again to confirm") && armed.contains("kept"),
            "the second press is not asked for: {armed}"
        );
    }

    #[test]
    fn date_label_is_the_utc_calendar_date() {
        assert_eq!(date_label(0), "1970-01-01");
        assert_eq!(date_label(946_598_400), "1999-12-31");
        assert_eq!(date_label(1_709_208_000), "2024-02-29", "a leap day");
        assert_eq!(
            date_label(1_790_467_199),
            "2026-09-26",
            "the last second of a day"
        );
        assert_eq!(
            date_label(1_790_467_200),
            "2026-09-27",
            "and the first of the next"
        );
    }

    #[test]
    fn fresh_seeds_differ() {
        assert_ne!(fresh_seed(), fresh_seed());
    }

    #[test]
    fn menu_text_shows_the_console_over_the_pause_menu() {
        let mut game = Game::new();
        game.toggle_pause();
        game.open_console();
        let text = menu_text(&game).expect("the console is open");
        assert!(
            text.starts_with('/'),
            "the console's own text should be what's shown, not the pause menu underneath it"
        );
    }

    #[test]
    fn menu_text_shows_a_commands_answer_while_nothing_else_is_open() {
        let mut game = Game::new();
        game.open_console();
        for c in "seed".chars() {
            game.console_push(c);
        }
        game.console_submit();
        game.advance(cubara_sim::TICK_DT);
        let shown = menu_text(&game).expect("the answer is on screen");
        assert!(shown.starts_with("seed: "), "{shown:?}");

        game.open_console();
        assert_eq!(
            menu_text(&game).as_deref(),
            Some("/_\n[Enter] send   [Esc] cancel"),
            "while typing the next command, the console is what is shown"
        );
    }
}
