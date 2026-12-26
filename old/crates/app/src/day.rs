//! What time of day it is, from the server's tick. The calendar of step 2
//! (issue #367) replaces the arithmetic here with a saved date; the flags
//! (`--time`, `--day-seconds`) stay.

use cubara_render::Clouds;

use crate::far_streaming::FarQuality;
use crate::settings::SkyDetail;

/// The length of a day in ticks: 50 minutes, the calendar's default.
pub const DAY_TICKS: u64 = 180_000;

/// Tick 0 is the end of the first morning's twilight, 04:30, not midnight.
pub const START_TICKS: u64 = 33_750;

/// How long a day takes, in seconds, unless `--day-seconds` says otherwise.
pub const DAY_SECONDS: f64 = DAY_TICKS as f64 / TICKS_PER_SECOND;

/// A whole number: the tick's length, an `f32`, is a little off a sixtieth.
const TICKS_PER_SECOND: f64 = (1.0 / cubara_sim::TICK_DT).round() as f64;

/// The world's clock at `tick` in days, all of them (2.5 is noon of the third
/// day), a day taking `seconds`.
pub fn days_at(tick: f64, seconds: f64) -> f64 {
    let start = START_TICKS as f64 / DAY_TICKS as f64;
    start + tick / TICKS_PER_SECOND / seconds
}

/// The share of its day that `days` is at (0..1, 0 = midnight).
fn share_of(days: f64) -> f32 {
    let share = days.rem_euclid(1.0) as f32;
    // Rounding to `f32` may land on 1, which is the next day's 0.
    if share < 1.0 {
        share
    } else {
        0.0
    }
}

/// `--time`: a share of the day (`0` to under `1`) or a clock time (`HH:MM`).
pub fn parse_time(text: &str) -> Option<f32> {
    if let Some((h, m)) = text.split_once(':') {
        let h: u32 = h.parse().ok()?;
        let m: u32 = m.parse().ok()?;
        return (h < 24 && m < 60).then(|| (h * 60 + m) as f32 / (24 * 60) as f32);
    }
    let t: f32 = text.parse().ok()?;
    (0.0..1.0).contains(&t).then_some(t)
}

/// `--time` for `--screenshot`, which can show several moments of one place:
/// one, a list (`06:30,12:00`), or a film of so many pictures from one moment
/// on to another (`17:00..21:30/200`), past midnight if that comes first.
pub fn parse_times(text: &str) -> Option<Vec<f32>> {
    let Some((span, pictures)) = text.split_once('/') else {
        return text.split(',').map(parse_time).collect();
    };
    let (from, to) = span.split_once("..")?;
    let (from, to) = (parse_time(from)?, parse_time(to)?);
    let long = (to - from).rem_euclid(1.0);
    let pictures: u16 = pictures.parse().ok().filter(|n| *n >= 2)?;
    Some(
        (0..pictures)
            .map(|i| (from + long * f32::from(i) / f32::from(pictures - 1)).rem_euclid(1.0))
            .collect(),
    )
}

/// `--day-seconds`: how long a day takes, a number above 0.
pub fn parse_day_seconds(text: &str) -> Option<f64> {
    let s: f64 = text.parse().ok()?;
    (s.is_finite() && s > 0.0).then_some(s)
}

/// `--light on|off`.
pub fn parse_on_off(text: &str) -> Option<bool> {
    match text {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// A moment of a world, as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The world's clock in days (`--day` and `--time`).
    pub days: f64,
    /// The world's seed: whose clouds these are.
    pub seed: u64,
    /// The sky somebody asked for (`--sky`, the options); `None`: the one that
    /// goes with the far terrain's quality ([`SkyDetail::of`]).
    pub sky: Option<SkyDetail>,
}

impl Moment {
    /// Whether its sky has the air's colours beside a far terrain at `far`, and
    /// the clouds in it.
    fn sky(self, far: FarQuality) -> (bool, Option<Clouds>) {
        let sky = self.sky.unwrap_or(SkyDetail::of(far));
        let clouds = Clouds {
            seed: self.seed,
            days: self.days,
        };
        (
            sky != SkyDetail::Flat,
            (sky == SkyDetail::Clouds).then_some(clouds),
        )
    }

    pub fn light(self, far: FarQuality) -> cubara_render::Lighting {
        let (gradient, clouds) = self.sky(far);
        cubara_render::Sky::at(share_of(self.days))
            .with_sky_gradient(gradient)
            .with_clouds(clouds)
    }

    pub fn set(self, renderer: &mut cubara_render::Renderer, far: FarQuality) {
        let (gradient, clouds) = self.sky(far);
        renderer.set_sky_gradient(gradient);
        renderer.set_clouds(clouds);
        renderer.set_hour(share_of(self.days));
    }
}

/// What the window draws the hour from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hour {
    /// Stopped where `--time` put it, in days.
    Still(f64),
    /// Running with the server's tick, a day taking this many seconds.
    Running(f64),
}

impl Hour {
    /// The window's hour from the flags: `--time` stops the clock;
    /// otherwise it runs. A measuring window (`bench`) has no hour unless a
    /// flag asked for one, so that it draws `Lighting::default()` like every
    /// other benchmark.
    pub fn of_flags(time: Option<f64>, day_seconds: Option<f64>, bench: bool) -> Option<Self> {
        match (time, day_seconds) {
            (Some(t), _) => Some(Self::Still(t)),
            (None, Some(s)) => Some(Self::Running(s)),
            (None, None) => (!bench).then_some(Self::Running(DAY_SECONDS)),
        }
    }

    /// The world's clock in days, to draw at the server's `tick`.
    pub fn days(self, tick: f64) -> f64 {
        match self {
            Self::Still(days) => days,
            Self::Running(seconds) => days_at(tick, seconds),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share_of_day(tick: f64, seconds: f64) -> f32 {
        share_of(days_at(tick, seconds))
    }

    #[test]
    fn a_new_world_starts_at_half_past_four() {
        assert_eq!(share_of_day(0.0, DAY_SECONDS), 4.5 / 24.0);
        // A day later it is half past four again, whatever a day takes.
        assert_eq!(share_of_day(DAY_TICKS as f64, 3000.0), 4.5 / 24.0);
        assert_eq!(share_of_day(120.0 * 60.0, 120.0), 4.5 / 24.0);
        assert!((share_of_day(60.0 * 60.0, 120.0) - 16.5 / 24.0).abs() < 1e-6);
        assert_eq!(DAY_SECONDS, 3000.0);
    }

    #[test]
    fn the_share_stays_under_one() {
        let almost = (DAY_TICKS - START_TICKS) as f64 - 1e-9;
        assert!(share_of_day(almost, DAY_SECONDS) < 1.0);
    }

    /// The three skies: one colour, the air's colours, and those with this
    /// world's clouds of this very moment -- the second day's are not the
    /// first's. **Nobody asked: clouds from Medium up**, and what somebody asked
    /// for he gets at every quality.
    #[test]
    fn a_moment_shows_the_sky_that_was_asked_for() {
        let sky = |sky, far| {
            let moment = Moment {
                days: 1.25,
                seed: 7,
                sky,
            };
            let heavens = moment.light(far).heavens.expect("an hour has a sky");
            assert_eq!(heavens.hour, 0.25);
            (heavens.gradient, heavens.clouds)
        };
        let clouds = Some(Clouds {
            seed: 7,
            days: 1.25,
        });
        for (far, unasked) in [
            (FarQuality::Off, None),
            (FarQuality::Low, None),
            (FarQuality::Medium, clouds),
            (FarQuality::High, clouds),
        ] {
            assert_eq!(sky(None, far), (true, unasked), "{far:?}");
            assert_eq!(sky(Some(SkyDetail::Flat), far), (false, None), "{far:?}");
            assert_eq!(sky(Some(SkyDetail::Clear), far), (true, None), "{far:?}");
            assert_eq!(sky(Some(SkyDetail::Clouds), far), (true, clouds), "{far:?}");
        }
        assert_eq!(SkyDetail::parse("clear"), Some(SkyDetail::Clear));
        assert_eq!(["", "on", "Clouds"].map(SkyDetail::parse), [None; 3]);
    }

    #[test]
    fn the_flags_are_read_strictly() {
        assert_eq!(["on", "off"].map(parse_on_off), [Some(true), Some(false)]);
        assert_eq!(["", "On", "1", "true"].map(parse_on_off), [None; 4]);
        assert_eq!(parse_time("0.5"), Some(0.5));
        assert_eq!(parse_time("19:30"), Some(0.8125));
        assert_eq!(parse_time("00:00"), Some(0.0));
        for bad in ["1", "-0.1", "24:00", "12:60", "noon", "", "NaN"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(parse_day_seconds("120"), Some(120.0));
        for bad in ["0", "-1", "inf", "x"] {
            assert_eq!(parse_day_seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn several_times_are_a_list_or_a_film() {
        assert_eq!(parse_times("19:30"), Some(vec![0.8125]));
        assert_eq!(parse_times("06:00,0.5"), Some(vec![0.25, 0.5]));
        assert_eq!(
            parse_times("06:00..18:00/3"),
            Some(vec![0.25, 0.5, 0.75]),
            "both ends are in the film"
        );
        assert_eq!(parse_times("18:00..06:00/3"), Some(vec![0.75, 0.0, 0.25]));
        for bad in ["", "06:00,", "06:00..18:00/1", "06:00/3", "06:00..18:00"] {
            assert_eq!(parse_times(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_stopped_clock_ignores_the_tick_and_a_measurement_has_no_hour() {
        let still = Hour::of_flags(Some(0.25), Some(60.0), false).unwrap();
        assert_eq!(still.days(0.0), 0.25);
        assert_eq!(still.days(1.0e6), 0.25);
        assert_eq!(Hour::of_flags(None, None, true), None);
        assert_eq!(
            Hour::of_flags(None, Some(60.0), true),
            Some(Hour::Running(60.0))
        );
        assert_eq!(
            Hour::of_flags(None, None, false),
            Some(Hour::Running(DAY_SECONDS))
        );
    }
}
