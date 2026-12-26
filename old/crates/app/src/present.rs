//! `--bench walk --window`: what a present-to-present trace says, without a
//! window (issue #388).
//!
//! The window loop in `main.rs` records when each `present()` returned; this
//! module turns those instants into gaps, splits start-up from play, lists the
//! worst gaps and prints the line. Pure, so it is tested with no display
//! (decision 5). The statistics themselves are [`WorkTail`] -- one percentile
//! implementation (Rule 5).
//!
//! What a gap shows depends on the present mode. Under Fifo the loop cannot get
//! a drawable until the display released one, so gaps sit at the refresh
//! interval and a gap over `MISSED_REFRESH` is a refresh that showed the
//! previous frame: the closest this gets to the glass. Under Immediate (the
//! only other mode Metal offers) the gap is the loop's own cadence: it shows the
//! app thread did not hitch, not which frames reached a refresh. wgpu 30 has no
//! presented-time API, so on-glass time is out of reach here.

use crate::flight::WorkTail;
use crate::paths::{same_path, SavePaths};
use crate::settings::FrameCap;

/// The part of the run that counts as play, in seconds from process start.
/// Chosen, not derived: equal to `options::SETTLE_SECONDS`, the game's own
/// "loading is over" allowance.
pub const STEADY_AFTER: f64 = 10.0;
/// A gap longer than this means a refresh went by with no new frame, in
/// seconds. Chosen, not derived: 1.5 x 1/60, the factor of `FrameWatch`'s
/// `MISSED`.
pub const MISSED_REFRESH: f32 = 0.025;
/// How many of the worst gaps the line lists. Chosen, not derived.
pub const WORST_KEPT: usize = 5;
/// How long after a rebuild is requested its frame is looked for, in seconds.
/// Chosen, not derived.
pub const REBUILD_WINDOW: f64 = 1.0;

/// `--present fifo|fiforelaxed|mailbox|immediate` (case-insensitive); `None`
/// for anything else. `fiforelaxed` is one of #501's levers: Fifo that
/// presents a late frame at once instead of holding it for the next refresh.
pub fn parse_present(text: &str) -> Option<wgpu::PresentMode> {
    match text.to_ascii_lowercase().as_str() {
        "fifo" => Some(wgpu::PresentMode::Fifo),
        "fiforelaxed" => Some(wgpu::PresentMode::FifoRelaxed),
        "mailbox" => Some(wgpu::PresentMode::Mailbox),
        "immediate" => Some(wgpu::PresentMode::Immediate),
        _ => None,
    }
}

/// What a window's frames are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowUse {
    /// The game, played: the frame cap applies.
    Play,
    /// `--bench walk --window`: a measurement, uncapped whatever the setting.
    Measure,
}

/// The present mode for a window: the one place this is decided (issue #425
/// decision 1, Rule 5).
///
/// - `wanted` (`--present`) when the surface offers it: asked for by hand.
/// - Else `Fifo` for the game under [`FrameCap::Vsync`]: one frame per
///   refresh, which every surface supports.
/// - Else the fastest offered: `Mailbox` (no tearing, no waiting), then
///   `Immediate` (no waiting), then `Fifo`.
///
/// A concrete mode, never `AutoVsync`/`AutoNoVsync`: those are requests the
/// backend resolves without saying to what, and the log should name what the
/// window got. Never a mode the surface did not list.
///
/// `--bench` and `--screenshot` do not come here at all: they draw offscreen
/// and never present.
pub fn present_mode_for(
    cap: FrameCap,
    window: WindowUse,
    wanted: Option<wgpu::PresentMode>,
    offered: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    if let Some(m) = wanted.filter(|m| offered.contains(m)) {
        return m;
    }
    if window == WindowUse::Play && cap == FrameCap::Vsync {
        return wgpu::PresentMode::Fifo;
    }
    for fast in [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate] {
        if offered.contains(&fast) {
            return fast;
        }
    }
    wgpu::PresentMode::Fifo
}

/// Whether `--pace` paces a window presenting `mode` (issue #501): only where
/// the present itself does not already wait for the display. Under Fifo and
/// FifoRelaxed the display paces the loop, and a second clock would fight it.
pub fn paces(mode: wgpu::PresentMode) -> bool {
    !matches!(
        mode,
        wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed
    )
}

/// `--pace`'s schedule (issue #501): the deadline the loop waits for after a
/// frame was presented at `now`, given the deadline before it (`None` for the
/// first frame) and the display's refresh `interval`. All in seconds on one
/// clock. A deadline at or before `now` means no wait.
///
/// - Deadlines are one interval apart, counted from the last deadline and not
///   from `now`, so a wait that overshoots does not add up to drift.
/// - A frame up to one interval late keeps the schedule: it does not wait,
///   and the next frame is due at its usual time.
/// - A frame more than one interval late starts the schedule again from
///   `now`: catching up would be a burst of frames no refresh could show.
pub fn next_deadline(last: Option<f64>, now: f64, interval: f64) -> f64 {
    let Some(last) = last else {
        return now;
    };
    let next = last + interval;
    if now - next > interval {
        now
    } else {
        next
    }
}

/// One gap: when the later present returned (seconds since process start) and
/// how long after the one before it (seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub at: f64,
    pub took: f32,
}

/// Present-to-present gaps of `presents` (seconds since process start, in
/// order).
pub fn gaps(presents: &[f64]) -> Vec<Gap> {
    presents
        .windows(2)
        .map(|w| Gap {
            at: w[1],
            took: (w[1] - w[0]) as f32,
        })
        .collect()
}

/// How many gaps took longer than `seconds`.
pub fn over(gaps: &[Gap], seconds: f32) -> usize {
    gaps.iter().filter(|g| g.took > seconds).count()
}

/// The `n` longest gaps, longest first (ties: earliest first).
pub fn worst(gaps: &[Gap], n: usize) -> Vec<Gap> {
    let mut sorted = gaps.to_vec();
    sorted.sort_by(|a, b| b.took.total_cmp(&a.took).then(a.at.total_cmp(&b.at)));
    sorted.truncate(n);
    sorted
}

/// The longest gap that ended in `[from, from + REBUILD_WINDOW]`, if any.
pub fn longest_after(gaps: &[Gap], from: f64) -> Option<Gap> {
    let inside: Vec<Gap> = gaps
        .iter()
        .filter(|g| g.at >= from && g.at <= from + REBUILD_WINDOW)
        .copied()
        .collect();
    worst(&inside, 1).first().copied()
}

/// What the app itself spent inside each gap, in seconds: the gap without the
/// acquire wait and the `present()` call that ended it (issue #501), and
/// without `--pace`'s wait that began it. Gap `i` runs from present `i` to
/// present `i + 1`, so it is charged the waits of frame `i + 1` and the pacing
/// wait after present `i`; `acquires`, `presenting` and `paced` are one per
/// present. Everything else between two presents is the app's: the tick,
/// streaming, the uploads, the encode and the submit. Never negative: the
/// clocks are read apart.
pub fn own_work(gaps: &[Gap], acquires: &[f32], presenting: &[f32], paced: &[f32]) -> Vec<f32> {
    gaps.iter()
        .zip(acquires.iter().zip(presenting).skip(1))
        .zip(paced)
        .map(|((g, (a, p)), w)| (g.took - a - p - w).max(0.0))
        .collect()
}

/// The gaps over [`MISSED_REFRESH`], by where the time was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MissedSplit {
    /// The gap's own work was longer than one refresh interval: the frame
    /// could not have made the next refresh whatever the presentation path did.
    pub work: usize,
    /// It was not: the time was in the acquire or in `present()`.
    pub waited: usize,
}

/// Splits the gaps over [`MISSED_REFRESH`] by whether their own work (`work`,
/// one per gap, from [`own_work`]) was strictly longer than `interval`
/// seconds, one refresh.
pub fn split_missed(gaps: &[Gap], work: &[f32], interval: f32) -> MissedSplit {
    let mut split = MissedSplit::default();
    for (g, w) in gaps.iter().zip(work) {
        if g.took > MISSED_REFRESH {
            if *w > interval {
                split.work += 1;
            } else {
                split.waited += 1;
            }
        }
    }
    split
}

/// `Err` with a message when `paths` are the owner's own.
pub fn refuse_owners_world(paths: &SavePaths) -> Result<(), String> {
    let standard = SavePaths::standard();
    if same_path(&paths.world, &standard.world) || same_path(&paths.settings, &standard.settings) {
        Err(
            "--bench walk --window needs --world <dir>: it will not run in the owner's saves"
                .to_string(),
        )
    } else {
        Ok(())
    }
}

/// Whether the arguments ask for the windowed walk: `Ok(true)`, a plain start
/// or another bench `Ok(false)`, and `Err` (the message `main` prints before
/// exiting with 2) for `--window` without `--bench walk`, or in the owner's
/// own world.
pub fn check_window_args(args: &[String], paths: &SavePaths) -> Result<bool, String> {
    let window = args.iter().any(|a| a == "--window");
    let walk = args
        .iter()
        .position(|a| a == "--bench")
        .and_then(|i| args.get(i + 1))
        .is_some_and(|w| w == "walk");
    match (window, walk) {
        (false, _) => Ok(false),
        (true, false) => Err("--window goes with --bench walk".to_string()),
        (true, true) => refuse_owners_world(paths).map(|()| true),
    }
}

/// **Whether anybody can see the window**, from all that says so: the window
/// system (covered, minimised) and the surface, which has no texture to give
/// for a window nobody sees. The surface is asked as well because the window
/// system need not say: a display that had gone to sleep told the window
/// nothing (macOS, 2026-12-16), and the frames waited out behind it were taken
/// for a machine too slow for its far terrain, which was turned off.
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    pub occluded: bool,
    pub minimised: bool,
    /// Frames in a row that had no texture to draw into.
    skipped: u32,
}

impl Seen {
    /// A frame was `presented`, or had no texture to draw into.
    pub fn frame(&mut self, presented: bool) {
        self.skipped = match presented {
            true => 0,
            false => self.skipped.saturating_add(1),
        };
    }

    pub fn visible(self) -> bool {
        !(self.occluded || self.minimised || self.skipped > 0)
    }

    /// How long the loop waits before its next frame ([`pause_after`]).
    pub fn pause(self) -> std::time::Duration {
        pause_after(self.skipped)
    }
}

/// How long the loop waits before it tries again after `skipped` frames in a
/// row found no texture to draw into. One or two are a resize: at once. A window
/// that stays covered waits longer and longer, up to 50 ms: nothing blocks such a
/// frame, so without a wait the loop turns thousands of times a second for nobody
/// (2026-12-16). 50 ms is three ticks, under the five a frame may catch up on
/// (`MAX_TICKS_PER_FRAME`), so the world behind the window keeps its time.
fn pause_after(skipped: u32) -> std::time::Duration {
    let ms = match skipped {
        0..=2 => 0,
        n => (1u64 << (n - 2).min(6)).min(50),
    };
    std::time::Duration::from_millis(ms)
}

/// How long past `seconds` a windowed run may last before the watchdog gives
/// up: an occluded window can stop redrawing, and under Fifo `nextDrawable`
/// blocks inside `render`, so no loop hook could end the run.
pub const WATCHDOG_SLACK: f64 = 30.0;

/// Presents and skipped frames as the window loop saw them.
#[derive(Default)]
pub struct Trace {
    pub presents: Vec<f64>,
    pub acquires: Vec<f32>,
    /// Seconds inside `present()`, one per present.
    pub presenting: Vec<f32>,
    /// Seconds `--pace` waited after each present, one per present (zeros
    /// without it).
    pub paced: Vec<f32>,
    pub skipped: u32,
}

impl Trace {
    /// One frame's outcome: `Some((present time in seconds from process
    /// start, acquire wait in seconds, seconds inside `present()`, seconds
    /// `--pace` waited after it))` when it was presented, `None` when the
    /// surface had no texture and the frame was skipped.
    pub fn record(&mut self, presented: Option<(f64, f32, f32, f32)>) {
        match presented {
            Some((at, acquire, present, paced)) => {
                self.presents.push(at);
                self.acquires.push(acquire);
                self.presenting.push(present);
                self.paced.push(paced);
            }
            None => self.skipped += 1,
        }
    }
}

/// What became of the start-up `--bench tune` child.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tune {
    /// `--no-tune`.
    Off,
    /// Finished this many seconds after process start.
    Finished(f64),
    StillRunning,
    /// The settings already matched this display, so no child was started.
    NotNeeded,
}

/// Everything the windowed walk recorded.
pub struct PresentReport {
    pub presents: Vec<f64>,
    /// Seconds inside `get_current_texture`, one per present.
    pub acquires: Vec<f32>,
    /// Seconds inside `present()`, one per present.
    pub presenting: Vec<f32>,
    /// Seconds `--pace` waited after each present, one per present.
    pub paced: Vec<f32>,
    pub size: (u32, u32),
    pub mode: String,
    /// `--pace` was on and the present mode is one it paces ([`paces`]): the
    /// loop waited for a deadline every `1 / refresh_hz` seconds.
    pub pacing: bool,
    pub refresh_hz: u32,
    pub fullscreen: bool,
    /// Frames `render` returned `None` for.
    pub skipped: u32,
    /// `Focused(false)` plus `Occluded(true)` events.
    pub focus_lost: u32,
    pub tune: Tune,
    pub far: String,
    /// When the resize was requested, seconds from process start.
    pub rebuild: Option<f64>,
    pub fly: bool,
    pub moved: f32,
    pub ticks: u64,
}

fn ms(seconds: f32) -> f32 {
    seconds * 1000.0
}

impl PresentReport {
    pub fn line(&self) -> String {
        let all = gaps(&self.presents);
        let play: Vec<Gap> = all
            .iter()
            .filter(|g| g.at >= STEADY_AFTER)
            .copied()
            .collect();
        let took = |g: &[Gap]| g.iter().map(|g| g.took).collect::<Vec<f32>>();
        let t = WorkTail::of(&took(&all));
        let p = WorkTail::of(&took(&play));
        let a = WorkTail::of(&self.acquires);
        // One refresh; a display that reported no rate splits nothing off.
        let interval = 1.0 / self.refresh_hz.max(1) as f32;
        let missed = split_missed(
            &all,
            &own_work(&all, &self.acquires, &self.presenting, &self.paced),
            interval,
        );
        let first = match self.presents.first() {
            Some(f) => format!("{f:.2} s"),
            None => "n/a".to_string(),
        };
        let worst_gaps = worst(&all, WORST_KEPT)
            .iter()
            .map(|g| format!("{:.1} ms @ {:.1} s", ms(g.took), g.at))
            .collect::<Vec<_>>()
            .join(", ");
        let tune = match self.tune {
            Tune::Off => "off".to_string(),
            Tune::NotNeeded => "not needed".to_string(),
            Tune::Finished(at) => format!("done at {at:.1} s"),
            Tune::StillRunning => "still running".to_string(),
        };
        let rebuild = match self.rebuild {
            None => "none".to_string(),
            Some(at) => match longest_after(&all, at) {
                Some(g) => format!("at {at:.1} s: {:.1} ms @ {:.1} s", ms(g.took), g.at),
                None => format!("at {at:.1} s: no present followed"),
            },
        };
        format!(
            "PRESENT: p99 {:.1} / p99.9 {:.1} / max {:.1} ms, over 16.7 ms {} over 33.3 ms {} \
             ({} frames) | {}x{} {} {} {}{} Hz | over 25.0 ms {} | after {:.0} s: p99.9 {:.1} \
             max {:.1} ms, over 25.0 ms {} over 33.3 ms {} ({} frames) | acquire wait p99.9 \
             {:.1} max {:.1} ms | of over 25.0 ms: own work over {:.1} ms {}, acquire or \
             present {} | first present {first} | worst {worst_gaps} | tune {tune} | \
             far {} | rebuild {rebuild} | skipped {} focus lost {} | {} {:.0} blocks, {} ticks",
            ms(t.p99),
            ms(t.p999),
            ms(t.max),
            t.over_one,
            t.over_two,
            all.len(),
            self.size.0,
            self.size.1,
            if self.fullscreen {
                "fullscreen"
            } else {
                "windowed"
            },
            self.mode,
            if self.pacing { "paced " } else { "" },
            self.refresh_hz,
            over(&all, MISSED_REFRESH),
            STEADY_AFTER,
            ms(p.p999),
            ms(p.max),
            over(&play, MISSED_REFRESH),
            p.over_two,
            play.len(),
            ms(a.p999),
            ms(a.max),
            ms(interval),
            missed.work,
            missed.waited,
            self.far,
            self.skipped,
            self.focus_lost,
            if self.fly { "fly" } else { "walk" },
            self.moved,
            self.ticks,
        )
    }
}

/// `--trace`: every gap, for a plot, with where its time went: the app's own
/// work ([`own_work`]), the acquire wait and the `present()` call of the
/// frame that ended it, and `--pace`'s wait after the frame that began it.
/// `acquires`, `presenting` and `paced` are one per present.
pub fn trace_csv(presents: &[f64], acquires: &[f32], presenting: &[f32], paced: &[f32]) -> String {
    let gaps = gaps(presents);
    let work = own_work(&gaps, acquires, presenting, paced);
    let mut out = String::from("t_s,gap_ms,work_ms,acquire_ms,present_ms,pace_ms\n");
    let waits = acquires.iter().zip(presenting).skip(1);
    for (((g, w), (a, p)), s) in gaps.iter().zip(&work).zip(waits).zip(paced) {
        out.push_str(&format!(
            "{:.4},{:.3},{:.3},{:.3},{:.3},{:.3}\n",
            g.at,
            ms(g.took),
            ms(*w),
            ms(*a),
            ms(*p),
            ms(*s)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames waited out behind a window nobody sees are not a slow
    /// machine's, also when the window system has not said that it is hidden:
    /// they turned the far terrain off, and saved that (2026-12-16).
    #[test]
    fn frames_with_no_texture_do_not_turn_the_far_terrain_down() {
        let mut seen = Seen::default();
        let mut watch = crate::options::FrameWatch::new(60);
        // One turn of the loop: the last frame judged, then this one drawn.
        let mut turn = |presented: bool, dt: f32| {
            let down = watch.frame(dt);
            seen.frame(presented);
            watch.set_visible(seen.visible());
            (down, seen.pause().as_secs_f32())
        };
        let refresh = 1.0 / 60.0;
        assert!(!(0..60 * 12).any(|_| turn(true, refresh).0), "settled");
        let mut wait = refresh;
        for _ in 0..60 * 20 {
            let (down, pause) = turn(false, wait);
            assert!(!down, "a window nobody sees stepped down");
            wait = pause.max(0.001);
        }
        assert!(wait > refresh, "{wait} s: the wait is no missed refresh");
        assert!(!(0..60 * 30).any(|_| turn(true, refresh).0), "seen again");
        // And seen again, it still judges.
        assert!((0..300).any(|_| turn(true, 2.0 * refresh).0));
    }

    /// A covered window must not keep the loop turning, a resize must not be
    /// felt, and the world behind the window must keep its time.
    #[test]
    fn a_covered_window_is_asked_for_less_and_less_often() {
        assert!((0..=2).all(|n| pause_after(n).is_zero()), "a resize waits");
        let waits: Vec<_> = (2..40).map(pause_after).collect();
        assert!(waits.windows(2).all(|w| w[0] <= w[1]), "{waits:?}");
        let longest = pause_after(u32::MAX);
        assert_eq!(longest, waits[waits.len() - 1]);
        assert!(longest.as_millis() >= 50, "{longest:?}: still a busy loop");
        let caught_up = crate::game::MAX_TICKS_PER_FRAME as f32 * cubara_sim::TICK_DT;
        assert!(
            longest.as_secs_f32() < caught_up,
            "{longest:?}: ticks are lost"
        );
    }

    fn report(presents: Vec<f64>) -> PresentReport {
        let n = presents.len();
        PresentReport {
            presents,
            acquires: vec![0.0001; n],
            presenting: vec![0.0001; n],
            paced: vec![0.0; n],
            size: (1280, 720),
            mode: "Immediate".to_string(),
            pacing: false,
            refresh_hz: 60,
            fullscreen: false,
            skipped: 0,
            focus_lost: 0,
            tune: Tune::NotNeeded,
            far: "High".to_string(),
            rebuild: None,
            fly: false,
            moved: 0.0,
            ticks: 0,
        }
    }

    /// `n` presents 1 ms apart, starting at `from`.
    fn steady(from: f64, n: usize) -> Vec<f64> {
        (0..n).map(|i| from + i as f64 * 0.001).collect()
    }

    #[test]
    fn one_50_ms_gap_is_the_max_and_the_only_frame_over_two_intervals() {
        let mut p = steady(0.5, 19_500); // 0.5 s .. 20.0 s
        let last = *p.last().unwrap();
        p.extend((0..500).map(|i| last + 0.05 + i as f64 * 0.001));
        let r = report(p);
        let line = r.line();
        // The first clause is the whole run: p99 and p99.9 stay at the 1 ms
        // cadence, only the max sees the 50 ms gap.
        assert!(
            line.starts_with("PRESENT: p99 1.0 / p99.9 1.0 / max 50.0 ms, "),
            "{line}"
        );
        assert!(line.contains("over 33.3 ms 1 "), "{line}");
        assert_eq!(over(&gaps(&r.presents), 0.0333), 1);
    }

    #[test]
    fn a_gap_while_loading_is_not_counted_as_play() {
        // 50 ms gaps ending at 5 s and at 20 s, 1 ms apart otherwise.
        let mut p = steady(0.0, 4_950); // last at 4.949
        let mut t = 4.949 + 0.05;
        while t < 20.0 {
            p.push(t);
            t += 0.001;
        }
        p.push(t + 0.05 - 0.001);
        let line = report(p).line();
        assert!(line.contains("over 33.3 ms 2 "), "{line}");
        let after = line.split("after 10 s:").nth(1).unwrap();
        assert!(after.contains("over 33.3 ms 1 "), "{line}");
    }

    #[test]
    fn a_gap_ending_exactly_at_ten_seconds_is_play() {
        let line = report(vec![0.0, 9.9, 10.0, 10.5]).line();
        // Gaps end at 9.9, 10.0 and 10.5: two are play.
        let after = line.split("after 10 s:").nth(1).unwrap();
        assert!(after.contains("(2 frames)"), "{line}");
    }

    #[test]
    fn the_worst_gaps_are_longest_first_with_their_times() {
        let mut g: Vec<Gap> = (0..20)
            .map(|i| Gap {
                at: i as f64,
                took: 0.001,
            })
            .collect();
        for (k, at) in [3usize, 5, 7, 9, 11, 13, 15].iter().enumerate() {
            g[*at].took = 0.040 + 0.005 * k as f32;
        }
        let w = worst(&g, WORST_KEPT);
        assert_eq!(w.len(), 5);
        let ats: Vec<f64> = w.iter().map(|g| g.at).collect();
        assert_eq!(ats, vec![15.0, 13.0, 11.0, 9.0, 7.0]);
    }

    #[test]
    fn a_missed_refresh_is_over_25_ms_not_over_16_7() {
        let line = report(vec![0.0, 0.017, 0.043, 0.077]).line();
        assert!(line.contains("over 16.7 ms 3 over 33.3 ms 1 "), "{line}");
        assert!(line.contains("| over 25.0 ms 2 |"), "{line}");
    }

    #[test]
    fn the_rebuilds_frame_is_the_longest_in_the_second_after_it() {
        let g = [
            Gap {
                at: 29.9,
                took: 0.060,
            },
            Gap {
                at: 30.2,
                took: 0.045,
            },
            Gap {
                at: 31.5,
                took: 0.080,
            },
        ];
        assert_eq!(longest_after(&g, 30.0), Some(g[1]));
        assert_eq!(longest_after(&g, 40.0), None);
    }

    /// Issue #425: the game is capped by default, on every set of modes a
    /// surface may offer.
    #[test]
    fn the_game_window_is_fifo_under_vsync() {
        use wgpu::PresentMode::*;
        for offered in [&[Fifo, Immediate, Mailbox][..], &[Fifo, Immediate], &[Fifo]] {
            assert_eq!(
                present_mode_for(FrameCap::Vsync, WindowUse::Play, None, offered),
                Fifo
            );
        }
        assert_eq!(
            present_mode_for(FrameCap::default(), WindowUse::Play, None, &[Fifo, Mailbox]),
            Fifo,
            "the default setting"
        );
    }

    #[test]
    fn unlimited_picks_mailbox_then_immediate_then_fifo() {
        use wgpu::PresentMode::*;
        let pick = |offered: &[wgpu::PresentMode]| {
            present_mode_for(FrameCap::Unlimited, WindowUse::Play, None, offered)
        };
        assert_eq!(pick(&[Fifo, Immediate, Mailbox]), Mailbox);
        assert_eq!(pick(&[Fifo, Immediate]), Immediate);
        assert_eq!(pick(&[Fifo]), Fifo);
    }

    /// The windowed walk measures: the cap in the settings does not reach it.
    #[test]
    fn a_measuring_window_is_uncapped_whatever_the_setting() {
        use wgpu::PresentMode::*;
        for cap in [FrameCap::Vsync, FrameCap::Unlimited] {
            let pick = |offered: &[wgpu::PresentMode]| {
                present_mode_for(cap, WindowUse::Measure, None, offered)
            };
            assert_eq!(pick(&[Fifo, Immediate, Mailbox]), Mailbox, "{cap:?}");
            assert_eq!(pick(&[Fifo, Immediate]), Immediate, "{cap:?}");
        }
    }

    /// `--present` is asked for by hand and wins where offered; where it is
    /// not (the M3: Metal offers no Mailbox) the setting decides.
    #[test]
    fn a_wanted_present_mode_wins_when_offered_and_only_then() {
        use wgpu::PresentMode::*;
        let offered = [Fifo, Immediate];
        for window in [WindowUse::Play, WindowUse::Measure] {
            for cap in [FrameCap::Vsync, FrameCap::Unlimited] {
                assert_eq!(
                    present_mode_for(cap, window, Some(Immediate), &offered),
                    Immediate
                );
                assert_eq!(present_mode_for(cap, window, Some(Fifo), &offered), Fifo);
            }
        }
        assert_eq!(
            present_mode_for(FrameCap::Vsync, WindowUse::Play, Some(Mailbox), &offered),
            Fifo
        );
        assert_eq!(
            present_mode_for(
                FrameCap::Unlimited,
                WindowUse::Play,
                Some(Mailbox),
                &offered
            ),
            Immediate
        );
        assert_eq!(
            present_mode_for(FrameCap::Vsync, WindowUse::Measure, Some(Mailbox), &offered),
            Immediate
        );
    }

    #[test]
    fn present_modes_parse_and_anything_else_does_not() {
        assert_eq!(parse_present("fifo"), Some(wgpu::PresentMode::Fifo));
        assert_eq!(
            parse_present("FifoRelaxed"),
            Some(wgpu::PresentMode::FifoRelaxed)
        );
        assert_eq!(parse_present("Mailbox"), Some(wgpu::PresentMode::Mailbox));
        assert_eq!(
            parse_present("IMMEDIATE"),
            Some(wgpu::PresentMode::Immediate)
        );
        assert_eq!(parse_present("vsync"), None);
        assert_eq!(parse_present(""), None);
    }

    #[test]
    fn the_owners_world_is_refused_and_a_test_world_is_not() {
        assert!(refuse_owners_world(&SavePaths::standard()).is_err());
        let test = SavePaths::for_world(std::env::temp_dir().join("x/world"));
        assert!(refuse_owners_world(&test).is_ok());
    }

    #[test]
    fn the_line_names_size_mode_and_tune() {
        let mut r = report(steady(0.0, 10));
        r.size = (2560, 1664);
        r.tune = Tune::Finished(12.3);
        let line = r.line();
        assert!(line.contains("2560x1664"), "{line}");
        assert!(line.contains("Immediate"), "{line}");
        assert!(line.contains("tune done at 12.3 s"), "{line}");
    }

    #[test]
    fn the_acquire_wait_is_reported_apart_from_the_gap() {
        let mut r = report(steady(0.0, 1000));
        r.acquires[500] = 0.030;
        let line = r.line();
        let wait = line.split("acquire wait").nth(1).unwrap();
        assert!(wait.contains("max 30.0 ms"), "{line}");
        assert!(line.contains("max 1.0 ms"), "{line}");
    }

    /// A gap exactly at the threshold is not over it.
    #[test]
    fn over_means_strictly_longer() {
        let g = [Gap {
            at: 1.0,
            took: 0.05,
        }];
        assert_eq!(over(&g, 0.05), 0);
        assert_eq!(over(&g, 0.049), 1);
    }

    #[test]
    fn the_line_says_whether_the_window_was_fullscreen() {
        let mut r = report(steady(0.0, 10));
        assert!(r.line().contains("windowed"), "{}", r.line());
        r.fullscreen = true;
        let line = r.line();
        assert!(
            line.contains("fullscreen") && !line.contains("windowed"),
            "{line}"
        );
    }

    #[test]
    fn a_presented_frame_counts_and_a_skipped_one_does_not() {
        let mut t = Trace::default();
        t.record(Some((1.0, 0.001, 0.003, 0.005)));
        t.record(None);
        t.record(Some((1.5, 0.002, 0.004, 0.006)));
        assert_eq!(t.presents, vec![1.0, 1.5]);
        assert_eq!(t.acquires, vec![0.001, 0.002]);
        assert_eq!(t.presenting, vec![0.003, 0.004]);
        assert_eq!(t.paced, vec![0.005, 0.006]);
        assert_eq!(t.skipped, 1);
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn window_without_bench_walk_or_in_the_owners_world_is_refused() {
        let test = SavePaths::for_world(std::env::temp_dir().join("x/world"));
        let own = SavePaths::standard();
        assert_eq!(check_window_args(&argv(&["c"]), &own), Ok(false));
        assert_eq!(
            check_window_args(&argv(&["c", "--bench", "walk"]), &own),
            Ok(false)
        );
        assert!(check_window_args(&argv(&["c", "--window"]), &test).is_err());
        assert!(check_window_args(&argv(&["c", "--bench", "gate", "--window"]), &test).is_err());
        assert!(check_window_args(&argv(&["c", "--bench", "walk", "--window"]), &own).is_err());
        assert_eq!(
            check_window_args(&argv(&["c", "--bench", "walk", "--window"]), &test),
            Ok(true)
        );
    }

    #[test]
    fn the_trace_has_a_header_and_one_row_per_gap_with_where_its_time_went() {
        // The first present's waits belong to no gap; each gap is charged
        // the waits of the present that ended it.
        // The pacing wait is the one after the present that began the gap;
        // the last present's (0.4) belongs to no gap.
        let csv = trace_csv(
            &[0.0, 0.5, 1.0],
            &[0.25, 0.1, 0.2],
            &[0.25, 0.05, 0.0],
            &[0.05, 0.0, 0.4],
        );
        assert_eq!(
            csv,
            "t_s,gap_ms,work_ms,acquire_ms,present_ms,pace_ms\n\
             0.5000,500.000,300.000,100.000,50.000,50.000\n\
             1.0000,500.000,300.000,200.000,0.000,0.000\n"
        );
    }

    /// Gaps of `took` seconds each, back to back.
    fn gaps_of(took: &[f32]) -> Vec<Gap> {
        let mut at = 0.0;
        took.iter()
            .map(|t| {
                at += f64::from(*t);
                Gap { at, took: *t }
            })
            .collect()
    }

    #[test]
    fn own_work_is_the_gap_without_the_waits_of_the_frame_that_ended_it() {
        let g = gaps_of(&[0.016, 0.033]);
        // Three presents: the first one's waits (0.5 s each) are before any gap.
        let none = [0.0; 3];
        let work = own_work(&g, &[0.5, 0.004, 0.020], &[0.5, 0.002, 0.004], &none);
        assert_eq!(work.len(), 2);
        assert!((work[0] - 0.010).abs() < 1e-6, "{work:?}");
        assert!((work[1] - 0.009).abs() < 1e-6, "{work:?}");
        // Waits read longer than the gap: no work, not negative work.
        assert_eq!(
            own_work(&g[..1], &[0.0, 0.020], &[0.0, 0.0], &none),
            vec![0.0]
        );
    }

    /// `--pace`'s wait is not the frame's work: gap `i` loses the wait after
    /// present `i`, and the last present's wait (0.9 s) is in no gap.
    #[test]
    fn own_work_leaves_out_the_pacing_wait_that_began_the_gap() {
        let g = gaps_of(&[0.016, 0.033]);
        let work = own_work(
            &g,
            &[0.5, 0.004, 0.020],
            &[0.5, 0.002, 0.004],
            &[0.006, 0.002, 0.9],
        );
        assert!((work[0] - 0.004).abs() < 1e-6, "{work:?}");
        assert!((work[1] - 0.007).abs() < 1e-6, "{work:?}");
    }

    const HZ120: f64 = 1.0 / 120.0;

    #[test]
    fn the_first_frame_starts_the_schedule_where_it_is() {
        assert_eq!(next_deadline(None, 3.25, HZ120), 3.25);
    }

    /// A frame that ended early waits for the deadline one interval after the
    /// last one, wherever inside the interval it ended.
    #[test]
    fn deadlines_are_one_interval_after_the_last_deadline_not_after_now() {
        for now in [1.0, 1.0 + 0.3 * HZ120, 1.0 + 0.99 * HZ120] {
            assert_eq!(next_deadline(Some(1.0), now, HZ120), 1.0 + HZ120, "{now}");
        }
    }

    /// Ten thousand frames that each wake 0.3 ms after their deadline: the
    /// schedule is still on the display's grid, with no drift.
    #[test]
    fn a_wait_that_overshoots_does_not_drift_the_schedule() {
        let mut deadline = next_deadline(None, 0.0, HZ120);
        for _ in 0..10_000 {
            deadline = next_deadline(Some(deadline), deadline + 0.0003, HZ120);
        }
        assert!((deadline - 10_000.0 * HZ120).abs() < 1e-9, "{deadline}");
    }

    /// Late by less than one interval (and by exactly one): the deadline is
    /// already past, so there is no wait, and the frame after it is due on
    /// the old schedule.
    #[test]
    fn a_frame_up_to_one_interval_late_keeps_the_schedule() {
        let due = 1.0 + HZ120;
        for late in [0.001, 0.5 * HZ120, 0.999 * HZ120] {
            let now = due + late;
            let d = next_deadline(Some(1.0), now, HZ120);
            assert_eq!(d, due, "{late}");
            assert!(d <= now, "no wait");
        }
        // Exactly one interval late, in numbers a float holds exactly.
        assert_eq!(next_deadline(Some(1.0), 1.5, 0.25), 1.25);
        assert_eq!(next_deadline(Some(due), due + 0.004, HZ120), due + HZ120);
    }

    /// A 50 ms hitch at 120 Hz: the schedule starts again from now. Catching
    /// up would run the next six frames with no wait at all.
    #[test]
    fn a_frame_over_one_interval_late_resyncs_from_now() {
        let now = 1.0 + HZ120 + 0.050;
        assert_eq!(next_deadline(Some(1.0), now, HZ120), now);
        // Just over one interval late is enough.
        let just = 1.0 + 2.0 * HZ120 + 0.0001;
        assert_eq!(next_deadline(Some(1.0), just, HZ120), just);
        // And the frame after a resync is due one interval after it.
        assert_eq!(next_deadline(Some(now), now + 0.002, HZ120), now + HZ120);
    }

    #[test]
    fn pacing_is_for_the_modes_that_do_not_wait_for_the_display() {
        use wgpu::PresentMode::*;
        assert!(paces(Mailbox));
        assert!(paces(Immediate));
        assert!(!paces(Fifo));
        assert!(!paces(FifoRelaxed));
    }

    #[test]
    fn the_line_says_when_the_loop_was_paced() {
        let mut r = report(steady(0.0, 10));
        r.mode = "Mailbox".to_string();
        r.refresh_hz = 120;
        let plain = r.line();
        assert!(plain.contains("windowed Mailbox 120 Hz |"), "{plain}");
        r.pacing = true;
        let line = r.line();
        assert!(line.contains("windowed Mailbox paced 120 Hz |"), "{line}");
    }

    /// #501 at 120 Hz: a missed refresh is the frame's own doing only when
    /// its work was longer than one interval.
    #[test]
    fn missed_refreshes_split_by_whether_the_work_was_over_one_interval() {
        let hz120 = 1.0 / 120.0;
        // On time; slow work; waited; slow work; waited, its work exactly
        // one interval.
        let g = gaps_of(&[0.0083, 0.0333, 0.0333, 0.0500, 0.0417]);
        let work = [0.0200, 0.0090, 0.0030, 0.0400, hz120];
        assert_eq!(
            split_missed(&g, &work, hz120),
            MissedSplit { work: 2, waited: 2 }
        );
        // A gap that missed nothing is in neither count, however long its
        // work: the first gap's 20 ms is not counted.
        assert_eq!(
            split_missed(&g[..1], &work[..1], hz120),
            MissedSplit::default()
        );
        // The same gaps at 60 Hz: only the 40 ms of work is over one interval.
        assert_eq!(
            split_missed(&g, &work, 1.0 / 60.0),
            MissedSplit { work: 1, waited: 3 }
        );
    }

    #[test]
    fn the_line_splits_the_missed_refreshes_by_cause() {
        // 120 Hz; gaps of 8.3, 33.3, 33.3 and 41.7 ms. The first long gap
        // waited 30 ms in the acquire, the second 30 ms in present(), and the
        // third worked for all of it.
        let mut r = report(vec![0.0, 0.0083, 0.0416, 0.0749, 0.1166]);
        r.refresh_hz = 120;
        r.acquires[2] = 0.030;
        r.presenting[3] = 0.030;
        let line = r.line();
        assert!(
            line.contains("| of over 25.0 ms: own work over 8.3 ms 1, acquire or present 2 |"),
            "{line}"
        );
    }
}
