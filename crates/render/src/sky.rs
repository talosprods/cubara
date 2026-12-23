//! The hour (light design step 1): where the sun or the moon stands, and the
//! colours of their light, the shade and the sky, for one share of a day.
//!
//! Picture, not simulation: `f32` and trigonometry are fine here, and
//! `cubara-render` may not know `cubara-sim`, so [`Sky::at`] takes a plain
//! number. What a frame draws with is a [`Lighting`], written into the frame's
//! uniform each frame (`frame.wgsl`): no pipeline is built because time
//! passes.

use glam::{Mat3, Vec3};

use crate::aggregate::face_light;
use crate::Lighting;

/// The share of the day at which the sun rises: the middle of the morning
/// twilight. It sets at `1 - RISE`.
const RISE: f32 = 0.156_25;

/// How far the sun's and the moon's path leans toward `+z`, as the tangent of
/// that angle (16.7 degrees). The top of the path is `90 - 16.7 = 73.3`
/// degrees up.
const LEAN: f32 = 0.3;

/// One row of the day's table: a moment, and what the sky is then. Between two
/// rows every value runs in a straight line.
struct SkyRow {
    t: f32,
    /// The light's colour as the stretch ending here reaches it, and as the
    /// stretch starting here leaves it: they differ only where the moon
    /// hands over to the sun, and there the strength is 0.
    light_in: Vec3,
    light_out: Vec3,
    strength: f32,
    ambient_low: f32,
    ambient_high: f32,
    ambient_color: Vec3,
    /// The haze and the sky, linear.
    haze: Vec3,
    /// The sky straight up, linear: what the gradient goes to.
    zenith: Vec3,
    /// How strongly a low sun's glow shows in the gradient, 0..1.
    glow: f32,
    /// How bright the stars are, 0..1.
    stars: f32,
}

/// Half the sun's and the moon's side, as the tangent of the angle: 8 and 6
/// degrees across. Chosen, not derived, as every colour here.
pub const SUN_HALF: f32 = 0.07;
pub const MOON_HALF: f32 = 0.052;

/// The glow round a low sun, linear.
pub const GLOW: Vec3 = Vec3::new(1.00, 0.42, 0.14);

/// Whether the sky has a colour gradient when nobody says so.
pub const GRADIENT: bool = false;

/// What stands in the sky at an hour (`sky_pass.rs` draws it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heavens {
    /// The unit directions toward the sun and the moon, also while they are
    /// below the horizon.
    pub sun: Vec3,
    pub moon: Vec3,
    pub sun_color: Vec3,
    pub zenith: Vec3,
    pub glow: f32,
    pub stars: f32,
    /// How far the stars have turned about the path's axis, in radians.
    pub turned: f32,
    /// The colour gradient over the whole sky; without it the sky is the
    /// haze's one colour.
    pub gradient: bool,
}

impl Heavens {
    /// The stars' turn: they go round the axis the sun and the moon go round,
    /// which is the last column (it does not move).
    pub fn star_turn(&self) -> Mat3 {
        let (sin, cos) = self.turned.sin_cos();
        let (east, up) = (Vec3::X, on_the_path(std::f32::consts::FRAC_PI_2));
        // From east over the top to west, as the sun.
        Mat3::from_cols(east * cos + up * sin, up * cos - east * sin, east.cross(up))
    }
}

const MOON: Vec3 = Vec3::new(0.21, 0.38, 0.825);
const MOONLIT: Vec3 = Vec3::new(0.275, 0.59, 1.50);
const NIGHT_HAZE: Vec3 = Vec3::new(0.008, 0.024, 0.084);
const NIGHT_ZENITH: Vec3 = Vec3::new(0.003, 0.008, 0.034);
const DUSK: Vec3 = Vec3::new(1.00, 0.55, 0.30);
const LOW_SUN: Vec3 = Vec3::new(1.00, 0.62, 0.36);
const MORNING_SUN: Vec3 = Vec3::new(1.00, 0.85, 0.68);

/// The sun's own face, half of which its light's colour is mixed into: a low
/// sun is warm, and still stands out of the glow round it.
const SUN_DISC: Vec3 = Vec3::new(1.00, 0.95, 0.74);

/// The day from midnight to 06:00; 06:00 to noon is the last row, and the
/// afternoon is the mirror of the morning (`t` and `1 - t` share a row). All
/// values are provisional; the owner judges them by pictures.
const DAY: [SkyRow; 6] = [
    // 00:00
    SkyRow {
        t: 0.0,
        light_in: MOON,
        light_out: MOON,
        strength: 0.12,
        ambient_low: 0.065,
        ambient_high: 0.091,
        ambient_color: MOONLIT,
        haze: NIGHT_HAZE,
        zenith: NIGHT_ZENITH,
        glow: 0.0,
        stars: 1.0,
    },
    // 03:00
    SkyRow {
        t: 0.125,
        light_in: MOON,
        light_out: MOON,
        strength: 0.12,
        ambient_low: 0.065,
        ambient_high: 0.091,
        ambient_color: MOONLIT,
        haze: NIGHT_HAZE,
        zenith: NIGHT_ZENITH,
        glow: 0.0,
        stars: 1.0,
    },
    // 03:45: the moon hands over to the sun, both at strength 0.
    SkyRow {
        t: RISE,
        light_in: MOON,
        light_out: DUSK,
        strength: 0.0,
        ambient_low: 0.115,
        ambient_high: 0.172,
        ambient_color: Vec3::new(0.48, 0.68, 1.25),
        haze: Vec3::new(0.099, 0.156, 0.391),
        zenith: Vec3::new(0.028, 0.045, 0.170),
        glow: 0.75,
        stars: 0.45,
    },
    // 04:30
    SkyRow {
        t: 0.1875,
        light_in: LOW_SUN,
        light_out: LOW_SUN,
        strength: 0.35,
        ambient_low: 0.18,
        ambient_high: 0.27,
        ambient_color: Vec3::new(0.88, 0.88, 1.00),
        haze: Vec3::new(0.620, 0.380, 0.300),
        zenith: Vec3::new(0.130, 0.180, 0.420),
        glow: 1.0,
        stars: 0.0,
    },
    // 05:15
    SkyRow {
        t: 0.21875,
        light_in: MORNING_SUN,
        light_out: MORNING_SUN,
        strength: 0.60,
        ambient_low: 0.25,
        ambient_high: 0.37,
        ambient_color: Vec3::new(0.96, 0.97, 1.00),
        haze: Vec3::new(0.540, 0.560, 0.620),
        zenith: Vec3::new(0.210, 0.360, 0.660),
        glow: 0.35,
        stars: 0.0,
    },
    // 06:00 to 12:00: today's light.
    SkyRow {
        t: 0.25,
        light_in: Vec3::ONE,
        light_out: Vec3::ONE,
        strength: 0.75,
        ambient_low: 0.28,
        ambient_high: 0.42,
        ambient_color: Vec3::ONE,
        haze: Vec3::new(0.45, 0.62, 0.80),
        zenith: Vec3::new(0.19, 0.38, 0.72),
        glow: 0.0,
        stars: 0.0,
    },
];

/// The sky of an hour.
pub struct Sky;

impl Sky {
    /// 10:04 in the morning: where the fixed sun of [`Lighting::default`]
    /// stands on the path.
    pub const REFERENCE: f32 = 0.419_931_6;

    /// The light at `t`, the share of the day, `0..1`, 0 = midnight (a `t`
    /// outside is taken round the day). The fog's range and everything the
    /// hour does not move are [`Lighting::default`]'s.
    pub fn at(t: f32) -> Lighting {
        let t = t.rem_euclid(1.0);
        let mirrored = if t > 0.5 { 1.0 - t } else { t };
        let last = DAY.len() - 1;
        let (a, b, k) = if mirrored >= DAY[last].t {
            (&DAY[last], &DAY[last], 0.0)
        } else {
            let i = DAY.iter().rposition(|row| row.t <= mirrored).unwrap_or(0);
            let (a, b) = (&DAY[i], &DAY[i + 1]);
            (a, b, (mirrored - a.t) / (b.t - a.t))
        };
        let mix = |x: f32, y: f32| x + (y - x) * k;
        Lighting {
            sun_dir: direction(t),
            sun_color: a.light_out.lerp(b.light_in, k),
            diffuse_weight: mix(a.strength, b.strength),
            ambient_low: mix(a.ambient_low, b.ambient_low),
            ambient_high: mix(a.ambient_high, b.ambient_high),
            ambient_color: a.ambient_color.lerp(b.ambient_color, k),
            fog_color: on_screen_lerp(a.haze, b.haze, k),
            heavens: Some(Heavens {
                sun: on_the_path(sun_angle(t)),
                moon: on_the_path(moon_angle(t)),
                sun_color: a.light_out.lerp(b.light_in, k).lerp(SUN_DISC, 0.5),
                zenith: on_screen_lerp(a.zenith, b.zenith, k),
                glow: mix(a.glow, b.glow),
                stars: mix(a.stars, b.stars),
                turned: std::f32::consts::TAU * t,
                gradient: GRADIENT,
            }),
            ..Lighting::default()
        }
    }

    /// What the hour does to a colour that is written down for daylight (the
    /// water's haze): a factor a channel, exactly 1 for
    /// [`Lighting::default`].
    pub fn over_daylight(now: &Lighting) -> Vec3 {
        face_light(Vec3::Y, now) / face_light(Vec3::Y, &Lighting::default())
    }
}

/// The unit direction toward the sun while it is up, and toward the moon the
/// rest of the day: both rise at `+x` and set at `-x` at an even speed.
fn direction(t: f32) -> Vec3 {
    if (RISE..=1.0 - RISE).contains(&t) {
        on_the_path(sun_angle(t))
    } else {
        on_the_path(moon_angle(t))
    }
}

/// How far the sun is along its half circle, in radians: 0 where it rises, pi
/// where it sets, and on under the horizon at the same speed.
fn sun_angle(t: f32) -> f32 {
    std::f32::consts::PI * (t - RISE) / (1.0 - 2.0 * RISE)
}

/// The moon's: from where the sun sets to where it rises, and on under the
/// horizon. It is quicker, so by day it is held under the land.
fn moon_angle(t: f32) -> f32 {
    let from_midnight = if t > 0.5 { t - 1.0 } else { t };
    let a = std::f32::consts::PI * (from_midnight + RISE) / (2.0 * RISE);
    a.clamp(-std::f32::consts::FRAC_PI_2, 1.5 * std::f32::consts::PI)
}

/// The direction at an angle along the path.
fn on_the_path(a: f32) -> Vec3 {
    let cos_lean = 1.0 / (1.0 + LEAN * LEAN).sqrt();
    Vec3::new(a.cos(), a.sin() * cos_lean, a.sin() * LEAN * cos_lean)
}

/// From `a` to `b` by `k` in a straight line on screen brightness (sRGB), in
/// and out in linear light. In linear light the sky jumps at dusk.
fn on_screen_lerp(a: Vec3, b: Vec3, k: f32) -> Vec3 {
    if k <= 0.0 {
        return a;
    }
    let mix = |a: f32, b: f32| decode(encode(a) + (encode(b) - encode(a)) * k);
    Vec3::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.z, b.z))
}

fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

fn decode(screen: f32) -> f32 {
    if screen <= 0.040_45 {
        screen / 12.92
    } else {
        ((screen + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(linear: f32) -> f32 {
        encode(linear.clamp(0.0, 1.0)) * 255.0
    }

    #[test]
    fn reference_is_todays_light() {
        let now = Sky::at(Sky::REFERENCE);
        let today = Lighting::default();
        let close = |a: f32, b: f32, what: &str| {
            assert!((a - b).abs() <= 1e-4, "{what}: {a} against {b}");
        };
        let close3 = |a: Vec3, b: Vec3, what: &str| {
            close(a.x, b.x, what);
            close(a.y, b.y, what);
            close(a.z, b.z, what);
        };
        close3(now.sun_dir, today.sun_dir, "sun_dir");
        close3(now.sun_color, today.sun_color, "sun_color");
        close(now.diffuse_weight, today.diffuse_weight, "diffuse_weight");
        close(now.ambient_low, today.ambient_low, "ambient_low");
        close(now.ambient_high, today.ambient_high, "ambient_high");
        close3(now.ambient_color, today.ambient_color, "ambient_color");
        close(now.ao_floor, today.ao_floor, "ao_floor");
        close3(now.fog_color, today.fog_color, "fog_color");
        assert_eq!(now.fog_start, today.fog_start);
        assert_eq!(now.fog_end, today.fog_end);
        assert_eq!(now.haze, today.haze);
    }

    /// Every second of a 50-minute day: the sky and six mid-grey faces, as
    /// the screen shows them, move by at most 2 of 255 a channel.
    #[test]
    fn the_sky_changes_smoothly() {
        let seen = |second: u32| -> Vec<f32> {
            let light = Sky::at(second as f32 / 3000.0);
            let faces = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
            std::iter::once(light.fog_color)
                .chain(faces.map(|n| 0.5 * face_light(n, &light)))
                .flat_map(|c| c.to_array())
                .map(screen)
                .collect()
        };
        let mut largest = (0.0f32, 0);
        let mut last = seen(0);
        for second in 1..=3000 {
            let now = seen(second % 3000);
            for (a, b) in last.iter().zip(&now) {
                if (a - b).abs() > largest.0 {
                    largest = ((a - b).abs(), second);
                }
            }
            last = now;
        }
        assert!(
            largest.0 <= 2.0,
            "{} of 255 in one second, at second {}",
            largest.0,
            largest.1
        );
    }

    /// A quarter of the day is dark, centred on midnight, and a sixteenth of
    /// twilight stands on each side (the calendar's shares). The sun is below
    /// the horizon in the dark and in the lower half of twilight, and up in
    /// everything else.
    #[test]
    fn the_sun_is_down_exactly_in_the_dark() {
        let lower_twilight_end = 0.125 + 1.0 / 32.0;
        for step in 0..3000 {
            let t = step as f32 / 3000.0;
            let light = Sky::at(t);
            let from_midnight = t.min(1.0 - t);
            let sun_up = from_midnight > lower_twilight_end;
            // The moon is blue; the sun is white or warm.
            let moonlit = light.sun_color.z > light.sun_color.x;
            assert_eq!(!moonlit, from_midnight >= lower_twilight_end, "t = {t}");
            // Whatever lights the land stands above it, or gives no light.
            assert!(
                light.sun_dir.y >= -1e-6 || light.diffuse_weight == 0.0,
                "t = {t}: a light from below"
            );
            // The sun's own path: above the horizon exactly while it is up.
            let a = std::f32::consts::PI * (t - RISE) / (1.0 - 2.0 * RISE);
            assert_eq!(a.sin() > 0.0, sun_up, "t = {t}: the sun's path");
            if sun_up {
                assert!(
                    (light.sun_dir.x - a.cos()).abs() < 1e-5,
                    "t = {t}: the light is not the sun"
                );
            }
        }
        // It rises at +x, sets at -x, and culminates at 73.3 degrees.
        assert!(Sky::at(RISE + 1e-3).sun_dir.x > 0.99);
        assert!(Sky::at(1.0 - RISE - 1e-3).sun_dir.x < -0.99);
        let noon = Sky::at(0.5).sun_dir.y.asin().to_degrees();
        assert!((noon - 73.3).abs() < 0.05, "{noon}");
    }

    /// Never both in the sky, and never neither but while the one goes down and
    /// the other comes up. The moon is quicker than the sun, so left alone it
    /// would be up again at noon.
    #[test]
    fn the_sun_and_the_moon_are_never_up_together() {
        for i in 0..2880 {
            let t = i as f32 / 2880.0;
            let sky = Sky::at(t).heavens.expect("an hour has a sky");
            let (sun, moon) = (sky.sun.y > 1e-3, sky.moon.y > 1e-3);
            assert!(!(sun && moon), "both are up at {t}");
            let handover = (t - RISE).abs().min((t - 1.0 + RISE).abs()) < 0.002;
            assert!(sun || moon || handover, "neither is up at {t}");
        }
    }

    #[test]
    fn the_afternoon_mirrors_the_morning_and_the_day_wraps() {
        for t in [0.0, 0.07, 0.14, 0.17, 0.2, 0.23, 0.4] {
            let (am, pm) = (Sky::at(t), Sky::at(1.0 - t));
            assert!((am.fog_color - pm.fog_color).length() < 1e-5, "{t}");
            assert!((am.ambient_color - pm.ambient_color).length() < 1e-5);
            assert!((am.diffuse_weight - pm.diffuse_weight).abs() < 1e-5);
            assert!((Sky::at(t + 3.0).fog_color - am.fog_color).length() < 1e-4);
        }
    }

    #[test]
    fn over_daylight_is_exactly_one_for_the_default_light() {
        assert_eq!(Sky::over_daylight(&Lighting::default()), Vec3::ONE);
        let night = Sky::over_daylight(&Sky::at(0.0));
        assert!(night.max_element() < 0.25, "{night}");
    }
}
