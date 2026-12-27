//! The hour (light design step 1): where the sun or the moon stands, and the
//! colours of their light, the shade and the sky, for one share of a day.
//!
//! Picture, not simulation: `f32` and trigonometry are fine here, and
//! `cubara-render` may not know `cubara-sim`, so [`Sky::at`] takes a plain
//! number. What a frame draws with is a [`Lighting`], written into the frame's
//! uniform each frame (`frame.wgsl`): no pipeline is built because time
//! passes.

use glam::{Mat3, Vec3};

use crate::aggregate::{face_light, water_light};
use crate::air::{clock, Air};
use crate::clouds::Clouds;
use crate::{Lighting, Shade};

/// The share of the day at which the sun rises: the middle of the morning
/// twilight. It sets at `1 - RISE`.
const RISE: f32 = clock(3, 45);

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
    shade: Shade,
    /// The haze and the sky where the sky is one colour, linear.
    haze: Vec3,
    /// How bright the stars are, 0..1.
    stars: f32,
}

/// Half the sun's and the moon's side, as the tangent of the angle: 8 and 6
/// degrees across. Chosen, not derived, as every colour here.
pub const SUN_HALF: f32 = 0.07;
pub const MOON_HALF: f32 = 0.052;

/// Whether the sky has the air's colours (`air.rs`) when nobody says so.
pub const GRADIENT: bool = true;

/// What stands in the sky at an hour (`sky_pass.rs` draws it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heavens {
    /// The unit directions toward the sun and the moon, also while they are
    /// below the horizon.
    pub sun: Vec3,
    pub moon: Vec3,
    pub sun_color: Vec3,
    pub air: Air,
    pub stars: f32,
    /// How far the stars have turned about the path's axis, in radians.
    pub turned: f32,
    /// The colour gradient over the whole sky; without it the sky is the
    /// haze's one colour.
    pub gradient: bool,
    /// The share of the day all this is at.
    pub hour: f32,
    /// The clouds before it; they are drawn only over the gradient.
    pub clouds: Option<Clouds>,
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

const MOON: Vec3 = Vec3::new(0.36, 0.52, 1.00);
const NIGHT_HAZE: Vec3 = Vec3::new(0.008, 0.024, 0.084);
const DUSK: Vec3 = Vec3::new(1.00, 0.40, 0.14);

/// The sun's own face, half of which its light's colour is mixed into: a low
/// sun is warm, and still stands out of the glow round it.
const SUN_DISC: Vec3 = Vec3::new(1.00, 0.95, 0.74);

const fn shade(up: [f32; 3], down: [f32; 3], to_the_sun: [f32; 3], away: [f32; 3]) -> Shade {
    Shade {
        up: Vec3::from_array(up),
        down: Vec3::from_array(down),
        walls: [Vec3::from_array(to_the_sun), Vec3::from_array(away)],
        water: Vec3::new(
            (to_the_sun[0] + away[0]) * WATER_OF_WALLS,
            (to_the_sun[1] + away[1]) * WATER_OF_WALLS,
            (to_the_sun[2] + away[2]) * WATER_OF_WALLS,
        ),
    }
}

/// What the top of water takes of the two walls' sum: half of it, and the 1.2
/// that a day's top (0.42) had over a day's wall (0.35) when water was set.
const WATER_OF_WALLS: f32 = 0.5 * 1.2;

/// `shade` with the sides of blocks lit `by` times as much, and the water as it
/// was: what takes the hatching off a slope is no business of a lake's.
const fn lifted(shade: Shade, by: f32) -> Shade {
    let [to, away] = shade.walls;
    Shade {
        walls: [
            Vec3::new(to.x * by, to.y * by, to.z * by),
            Vec3::new(away.x * by, away.y * by, away.z * by),
        ],
        ..shade
    }
}

const NIGHT: Shade = shade(
    [0.010, 0.014, 0.040],
    [0.004, 0.0055, 0.014],
    [0.007, 0.0105, 0.028],
    [0.007, 0.0105, 0.028],
);

/// The day from midnight to 08:00; 08:00 to noon is the last row, and the
/// afternoon is the mirror of the morning (`t` and `1 - t` share a row). All
/// values are provisional; the owner judges them by pictures.
///
/// **The land answers the sky.** What the shade's four colours were chosen by:
/// the mean of the air's colours (`air.rs`) over what a face sees of them,
/// against the same at noon, made stronger toward a low sun as the air's are.
/// The top of the land gets more of a low sun than its angle gives a flat
/// board: grass and soil are rough, and stand up into it.
const DAY: [SkyRow; 8] = [
    SkyRow {
        t: 0.0,
        light_in: MOON,
        light_out: MOON,
        strength: 0.105,
        shade: NIGHT,
        haze: NIGHT_HAZE,
        stars: 1.0,
    },
    // 02:15 and 21:45: the last of the light in the west is gone.
    SkyRow {
        t: clock(2, 15),
        light_in: MOON,
        light_out: MOON,
        strength: 0.105,
        shade: NIGHT,
        haze: NIGHT_HAZE,
        stars: 1.0,
    },
    // 03:15 and 20:45: the blue hour.
    SkyRow {
        t: clock(3, 15),
        light_in: MOON,
        light_out: MOON,
        strength: 0.03,
        shade: shade(
            [0.090, 0.064, 0.090],
            [0.030, 0.020, 0.030],
            [0.170, 0.070, 0.080],
            [0.026, 0.032, 0.080],
        ),
        haze: Vec3::new(0.028, 0.055, 0.158),
        stars: 0.8,
    },
    // 03:45 and 20:15: the moon hands over to the sun, both at strength 0.
    SkyRow {
        t: RISE,
        light_in: MOON,
        light_out: DUSK,
        strength: 0.0,
        shade: shade(
            [0.340, 0.220, 0.150],
            [0.140, 0.070, 0.060],
            [0.620, 0.220, 0.120],
            [0.085, 0.080, 0.190],
        ),
        haze: Vec3::new(0.099, 0.156, 0.391),
        stars: 0.45,
    },
    // 04:30 and 19:30
    SkyRow {
        t: clock(4, 30),
        light_in: Vec3::new(1.00, 0.56, 0.24),
        light_out: Vec3::new(1.00, 0.56, 0.24),
        strength: 0.90,
        shade: shade(
            [0.950, 0.520, 0.280],
            [0.220, 0.150, 0.140],
            [0.600, 0.330, 0.200],
            [0.170, 0.165, 0.300],
        ),
        haze: Vec3::new(0.620, 0.380, 0.300),
        stars: 0.0,
    },
    // 05:15 and 18:45
    SkyRow {
        t: clock(5, 15),
        light_in: Vec3::new(1.00, 0.78, 0.50),
        light_out: Vec3::new(1.00, 0.78, 0.50),
        strength: 0.95,
        shade: shade(
            [0.800, 0.500, 0.300],
            [0.270, 0.230, 0.210],
            [0.460, 0.360, 0.280],
            [0.230, 0.250, 0.360],
        ),
        haze: Vec3::new(0.540, 0.560, 0.620),
        stars: 0.0,
    },
    // 06:30 and 17:30
    SkyRow {
        t: clock(6, 30),
        light_in: Vec3::new(1.00, 0.93, 0.80),
        light_out: Vec3::new(1.00, 0.93, 0.80),
        strength: 0.80,
        shade: lifted(
            shade(
                [0.560, 0.420, 0.340],
                [0.280, 0.270, 0.270],
                [0.370, 0.360, 0.340],
                [0.310, 0.330, 0.390],
            ),
            Shade::WALL_LIFT,
        ),
        haze: Vec3::new(0.45, 0.62, 0.80),
        stars: 0.0,
    },
    // 08:00 to 16:00: the light of `Lighting::default`.
    SkyRow {
        t: clock(8, 0),
        light_in: Vec3::ONE,
        light_out: Vec3::ONE,
        strength: 0.75,
        shade: Shade::DAY,
        haze: Vec3::new(0.45, 0.62, 0.80),
        stars: 0.0,
    },
];

impl Shade {
    /// From `a` to `b` by `k`, straight in screen brightness.
    fn between(a: &Self, b: &Self, k: f32) -> Self {
        let mix = |a, b| on_screen_lerp(a, b, k);
        Self {
            up: mix(a.up, b.up),
            down: mix(a.down, b.down),
            walls: [mix(a.walls[0], b.walls[0]), mix(a.walls[1], b.walls[1])],
            water: mix(a.water, b.water),
        }
    }
}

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
            shade: Shade::between(&a.shade, &b.shade, k),
            fog_color: on_screen_lerp(a.haze, b.haze, k),
            heavens: Some(Heavens {
                sun: on_the_path(sun_angle(t)),
                moon: on_the_path(moon_angle(t)),
                // The sun's own light, also while the moon has taken over the
                // land's: its upper half is still up then.
                sun_color: if mirrored < RISE {
                    DUSK
                } else {
                    a.light_out.lerp(b.light_in, k)
                }
                .lerp(SUN_DISC, 0.5),
                air: Air::at(mirrored),
                stars: mix(a.stars, b.stars),
                turned: std::f32::consts::TAU * t,
                gradient: GRADIENT,
                hour: t,
                clouds: None,
            }),
            ..Lighting::default()
        }
    }

    /// What the hour does to a colour of the water that is written down for
    /// daylight (its haze, the tint of an eye in it): a factor a channel,
    /// exactly 1 for [`Lighting::default`].
    pub fn over_daylight(now: &Lighting) -> Vec3 {
        water_light(Vec3::Y, now) / water_light(Vec3::Y, &Lighting::default())
    }
}

impl Lighting {
    /// The sky's colour in the unit direction `dir`, linear, and so the
    /// haze's over what stands there: `sky_colour.wgsl`'s `sky_colour`, for
    /// the CPU.
    pub fn sky_in(&self, dir: Vec3) -> Vec3 {
        match self.heavens.filter(|sky| sky.gradient) {
            Some(sky) => sky.air.colour(dir, sky.sun),
            None => self.fog_color,
        }
    }
}

/// How bright a linear colour is to the eye.
fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// The share of its light that water of the mean colour `water` keeps: all of
/// it, but in the dark no more than leaves it as bright as the sky straight
/// up. What a lake shows is mostly the sky; lit as the land is, it stood out
/// at night as if lit from below.
pub fn water_share(now: &Lighting, water: Vec3) -> f32 {
    let lit = luminance(water * water_light(Vec3::Y, now));
    match now.heavens {
        Some(_) if lit > 0.0 => (luminance(now.sky_in(Vec3::Y)) / lit).min(1.0),
        _ => 1.0,
    }
}

/// The brightest of the dark's three colours, at every hour. A cave with no way
/// to the sky is nearly black: one tells that there is a wall and no more, and
/// takes a torch to see by. `docs/LIGHT.md` §6.3 has the numbers.
const CAVE_FLOOR: f32 = 0.005;

/// The brightest colour of a night's shade: the shade the dark is made of has no
/// colour over it, so that from sunrise to sunset it has none at all.
const NIGHT_SHADE: f32 = 0.028;

/// **The dark** (`docs/LIGHT.md` §6.3): what is seen of a face that no daylight
/// reaches, whichever way it looks. `light.wgsl` shows no face darker.
///
/// It is a share of the shade on the side away from the sun and the moon, with
/// each colour of that no brighter than a night's. So there is nothing of a low
/// sun in it: from sunrise to sunset it is one grey, while the land outside goes
/// from gold to red. By night it has that shade's own blue: seen from outside, a
/// cave and a room without a lamp are darker than the far side of a hill, and do
/// not glow.
pub fn dark(now: &Lighting) -> Vec3 {
    now.shade.walls[1].min(Vec3::splat(NIGHT_SHADE)) * (CAVE_FLOOR / NIGHT_SHADE)
}

/// The colour of the line round the aimed-at block: black by day, and paler
/// than the ground once that is too dark for black to show on it.
pub fn outline_colour(now: &Lighting) -> Vec3 {
    let light = luminance(face_light(Vec3::Y, now));
    if contrast(SOIL * light, 0.0) >= OUTLINE_CONTRAST {
        Vec3::ZERO
    } else {
        // Three times the grass's, a half more than asked: a texture has
        // darker and paler spots than its mean.
        Vec3::splat(3.0 * (GRASS * light + 0.05) - 0.05)
    }
}

/// The least contrast the outline has on the top of grass and of soil.
const OUTLINE_CONTRAST: f32 = 2.0;
/// The luminance of the two textures, a little under the soil's mean and over
/// the grass's (0.073 and 0.227).
const SOIL: f32 = 0.07;
const GRASS: f32 = 0.23;

/// The contrast of two luminances, 1 to 21 (WCAG 2's formula).
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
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
pub(crate) fn on_screen_lerp(a: Vec3, b: Vec3, k: f32) -> Vec3 {
    if k <= 0.0 {
        return a;
    }
    let mix = |a: f32, b: f32| decode(encode(a) + (encode(b) - encode(a)) * k);
    Vec3::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.z, b.z))
}

pub(crate) fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

pub(crate) fn decode(screen: f32) -> f32 {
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
        assert_eq!(now.shade, today.shade);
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
            let sky = light.heavens.expect("an hour has a sky");
            // Some of the sun's face is over the horizon.
            let disc = (sky.sun.y > -SUN_HALF).then_some(sky.sun_color);
            assert!(disc.is_none_or(|c| c.x > c.z), "a blue sun: {disc:?}");
            let water = Vec3::new(0.029, 0.142, 0.409);
            std::iter::once(light.fog_color)
                .chain([disc.unwrap_or(Vec3::ZERO)])
                .chain(faces.map(|n| light.sky_in(n)))
                .chain([light.sky_in(Vec3::new(-0.96, 0.28, 0.0))])
                .chain([water * water_light(Vec3::Y, &light) * water_share(&light, water)])
                .chain([0.5 * dark(&light)])
                .chain(faces.map(|n| 0.5 * face_light(n, &light)))
                .flat_map(|c| c.to_array())
                .map(screen)
                .collect()
        };
        let mut largest = (0.0f32, 0, 0);
        let mut last = seen(0);
        for second in 1..=3000 {
            let now = seen(second % 3000);
            for (i, (a, b)) in last.iter().zip(&now).enumerate() {
                // The sun's face itself comes up at once, behind the horizon.
                if (3..6).contains(&i) && (*a == 0.0 || *b == 0.0) {
                    continue;
                }
                if (a - b).abs() > largest.0 {
                    largest = ((a - b).abs(), second, i);
                }
            }
            last = now;
        }
        eprintln!("the largest step: {largest:?} (of 255, second, value)");
        assert!(
            largest.0 <= 2.0,
            "{} of 255 in one second, at second {}, value {}",
            largest.0,
            largest.1,
            largest.2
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

    /// Water, as the outline of a block, is judged against the textures' own
    /// means, at every minute of the day.
    #[test]
    fn no_water_outshines_the_sky_and_the_outline_shows_at_every_hour() {
        let mean = |name| Vec3::from(crate::materials::mean_color(name).expect("a texture"));
        let (water, grass, soil) = (mean("water"), mean("grass_top"), mean("soil"));
        let mut kept: Vec<f32> = Vec::new();
        for minute in 0..1440 {
            let now = Sky::at(minute as f32 / 1440.0);
            let light = face_light(Vec3::Y, &now);
            let share = water_share(&now, water);
            kept.push(share);
            let sky = [0.0, 0.3, 0.7, 1.0]
                .map(|up: f32| luminance(now.sky_in(Vec3::new(0.0, up, (1.0 - up * up).sqrt()))));
            for s in sky {
                let lake = luminance(water * water_light(Vec3::Y, &now)) * share;
                assert!(lake <= s * 1.0001, "minute {minute}: water {lake}, sky {s}");
            }
            let line = luminance(outline_colour(&now));
            for (name, ground) in [("grass", grass), ("soil", soil)] {
                let seen = contrast(line, luminance(ground * light));
                assert!(seen >= 2.0, "minute {minute}: {seen} on {name}");
            }
        }
        assert!(kept[0] < 0.9, "the night's water keeps {}", kept[0]);
        // By day it is as it always was, and so is the line.
        assert!(kept[4 * 60..20 * 60].iter().all(|&s| s == 1.0));
        assert_eq!(outline_colour(&Sky::at(0.5)), Vec3::ZERO);
        assert_eq!(outline_colour(&Lighting::default()), Vec3::ZERO);
        assert_eq!(water_share(&Lighting::default(), water), 1.0);
    }

    /// **No hour shines into a cave, and no cave shines into the night**: at
    /// every minute the brightest colour of the dark is one, from sunrise to
    /// sunset it is one grey whatever the land outside is, it is never warmer
    /// than that, and it is never lighter than a wall that looks away from the
    /// sun or the moon.
    #[test]
    fn the_dark_has_nothing_of_a_low_sun_in_it() {
        for minute in 0..1440 {
            let now = Sky::at(minute as f32 / 1440.0);
            let dark = dark(&now);
            assert!(
                (dark.max_element() - CAVE_FLOOR).abs() < 1e-5,
                "minute {minute}: {dark}"
            );
            assert!(
                dark.x <= dark.y && dark.y <= dark.z,
                "minute {minute}: a warm dark, {dark}"
            );
            if (225..=1215).contains(&minute) {
                assert_eq!(dark, Vec3::splat(CAVE_FLOOR), "minute {minute}");
            }
            for wall in [Vec3::X, Vec3::NEG_X] {
                let open = face_light(wall, &now);
                assert!(
                    dark.cmple(open + 1e-6).all(),
                    "minute {minute}: a cave of {dark} beside a wall of {open}"
                );
            }
        }
        assert_eq!(dark(&Lighting::default()), Vec3::splat(CAVE_FLOOR));
        // And a night's cave is a cave in the night, not in the day.
        let night = luminance(dark(&Sky::at(0.0))) / CAVE_FLOOR;
        assert!(
            (0.3..0.5).contains(&night),
            "the night's dark is {night} of the day's to the eye"
        );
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
            assert!((am.shade.up - pm.shade.up).length() < 1e-5);
            assert!((am.shade.walls[0] - pm.shade.walls[0]).length() < 1e-5);
            assert!((am.diffuse_weight - pm.diffuse_weight).abs() < 1e-5);
            assert!((Sky::at(t + 3.0).fog_color - am.fog_color).length() < 1e-4);
        }
    }

    /// What a face of normal `n` gets of the whole sky: the air's colours over
    /// all it sees, each by how squarely it comes in.
    fn sky_on(light: &Lighting, n: Vec3) -> Vec3 {
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
        // A spiral over the upper half of the sphere, even in area.
        for i in 0..400 {
            let up = (i as f32 + 0.5) / 400.0;
            let (sin, cos) = (i as f32 * 2.399_963).sin_cos();
            let dir = Vec3::new(cos, 0.0, sin) * (1.0 - up * up).sqrt() + Vec3::Y * up;
            let square = dir.dot(n).max(0.0);
            sum += light.sky_in(dir) * square;
            weight += square;
        }
        sum / weight
    }

    /// **The land answers the sky.** Where the sky is warmer than it is by day,
    /// so is the light of the shade on what looks there, and the wall on the
    /// side of the low sun is warmer than the one across from it. By day the
    /// shade has no colour and no side.
    #[test]
    fn the_shade_has_the_colour_of_the_sky_it_looks_at() {
        // Red over blue: how warm a colour is, 0 for a grey one.
        let warm = |c: Vec3| (c.x / c.z).ln();
        let noon = Sky::at(0.5);
        let mut apart: f32 = 0.0;
        for minute in 0..720 {
            let now = Sky::at(minute as f32 / 1440.0);
            let side = now.sun_side();
            let toward = Vec3::new(side.x, 0.0, side.y);
            let [up, to, away] =
                [Vec3::Y, toward, -toward].map(|n| warm(sky_on(&now, n)) - warm(sky_on(&noon, n)));
            let shade = &now.shade;
            let [lit_up, lit_to, lit_away] = [shade.up, shade.walls[0], shade.walls[1]].map(warm);
            for (sky, lit, what) in [
                (up, lit_up, "up"),
                (to, lit_to, "to"),
                (away, lit_away, "away"),
            ] {
                // The moon's night is a cold one whatever the sky's own colour.
                if sky.abs() > 0.6 && minute > 180 {
                    assert!(
                        sky * lit > 0.0,
                        "minute {minute}, {what}: sky {sky}, shade {lit}"
                    );
                }
            }
            if to - away > 0.6 {
                assert!(
                    lit_to - lit_away > 0.3,
                    "minute {minute}: {lit_to}, {lit_away}"
                );
            }
            apart = apart.max(lit_to - lit_away);
        }
        assert!(apart > 1.5, "the walls differ by {apart} at most");
        assert_eq!(noon.shade, Shade::DAY);
    }

    /// An hour before sunset, in numbers: gold on what the sun reaches, the top
    /// of the grass with it, and blue on what it does not. At night all of it
    /// is cold, and a wall without the moon next to black.
    #[test]
    fn a_low_sun_gilds_the_land_and_the_night_is_cold() {
        let evening = Sky::at(clock(19, 15));
        let side = evening.sun_side();
        let toward = Vec3::new(side.x, 0.0, side.y);
        let lit = |n: Vec3| face_light(n, &evening);
        let (sunny, shady, top) = (lit(toward), lit(-toward), lit(Vec3::Y));
        assert!(
            sunny.x > 1.4 * sunny.y && sunny.y > 1.4 * sunny.z,
            "{sunny}"
        );
        assert!(shady.z > 1.4 * shady.x, "{shady}");
        assert!(top.x > 1.3 * top.y && top.x > 1.4 * top.z, "{top}");
        // As light as by day on the one side and much darker on the other.
        let by_day = face_light(Vec3::Y, &Lighting::default());
        assert!(luminance(sunny) > 0.7 * by_day.y && luminance(shady) < 0.25 * by_day.y);

        let night = Sky::at(0.0);
        for n in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
            let c = face_light(n, &night);
            assert!(c.z > 1.8 * c.x && c.z > 1.3 * c.y, "{n}: {c}");
        }
        assert!(luminance(face_light(Vec3::X, &night)) < 0.02);
    }

    /// A colour in OKLab: lightness, and two axes whose angle is the hue and
    /// whose length is the chroma.
    fn oklab(c: Vec3) -> (f32, f32, f32) {
        let l = c
            .dot(Vec3::new(0.412_221_46, 0.536_332_55, 0.051_445_995))
            .cbrt();
        let m = c
            .dot(Vec3::new(0.211_903_5, 0.680_699_5, 0.107_396_96))
            .cbrt();
        let s = c
            .dot(Vec3::new(0.088_302_46, 0.281_718_85, 0.629_978_7))
            .cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        (
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a.hypot(b),
            b.atan2(a).to_degrees(),
        )
    }

    /// The tops of the grounds a land can have.
    const GROUNDS: [&str; 11] = [
        "grass_top",
        "alpine_grass_top",
        "jungle_grass_top",
        "forest_moss_top",
        "podzol_top",
        "savanna_grass_top",
        "dry_grass_top",
        "tundra_heath_top",
        "tundra_lichen_top",
        "sand",
        "red_sand",
    ];

    /// **A low sun leaves each land its colour.** At every minute of the day the
    /// top of lit grass keeps its hue within 20 degrees (OKLab) of noon's, and
    /// no ground grows more than 1.6 times as strong in colour as it is at noon:
    /// the evening is golden, not mustard and not orange. From five in the
    /// afternoon to nine flat ground only gets darker, and at a quarter past
    /// seven it is no more than 0.82 as bright on the screen as at noon. All
    /// four numbers are chosen, not derived.
    #[test]
    fn a_low_sun_leaves_each_land_its_colour() {
        let lit = |albedo: Vec3, minute: u32| {
            albedo * face_light(Vec3::Y, &Sky::at(minute as f32 / 1440.0))
        };
        for name in GROUNDS {
            let albedo = Vec3::from(crate::materials::mean_color(name).expect("a texture"));
            let (_, noon_chroma, noon_hue) = oklab(lit(albedo, 720));
            for minute in 0..1440 {
                let (_, chroma, hue) = oklab(lit(albedo, minute));
                assert!(
                    chroma <= 1.6 * noon_chroma,
                    "{name} at minute {minute}: chroma {chroma} against {noon_chroma}"
                );
                let turned = (hue - noon_hue + 540.0).rem_euclid(360.0) - 180.0;
                assert!(
                    name != "grass_top" || turned.abs() <= 20.0,
                    "grass at minute {minute}: {turned} degrees from noon's"
                );
            }
        }
        let grass = Vec3::from(crate::materials::mean_color("grass_top").expect("a texture"));
        let bright = |minute: u32| luminance(lit(grass, minute));
        for minute in 17 * 60..21 * 60 {
            assert!(
                bright(minute + 1) <= bright(minute) + 1e-6,
                "flat ground brightens at minute {minute}"
            );
        }
        let share = screen(bright(19 * 60 + 15)) / screen(bright(12 * 60));
        assert!(
            (0.67..=0.82).contains(&share),
            "flat ground at 19:15 shows {share} of noon"
        );
    }

    /// **A step does not hatch the slope it is in** (noon): the top of a block
    /// gets at most 2.6 times the light of its side in shade, and at least twice,
    /// so that a block still has depth and a canyon's wall stays in shade.
    /// Chosen, not derived; before, it was 3.3 (four to one on the screen's
    /// pictures, with the corners' occlusion).
    #[test]
    fn the_side_of_a_step_is_in_shade_and_not_in_the_dark() {
        let noon = Sky::at(0.5);
        let top = luminance(face_light(Vec3::Y, &noon));
        let shaded = [Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z]
            .map(|n| luminance(face_light(n, &noon)))
            .into_iter()
            .fold(f32::MAX, f32::min);
        let ratio = top / shaded;
        assert!((2.0..=2.5).contains(&ratio), "top to side: {ratio}");
        // A lake is not a step: it has the light it had before the walls rose.
        assert_eq!(noon.shade.water, Vec3::splat(0.42));
        assert!(Sky::at(clock(6, 30))
            .shade
            .water
            .abs_diff_eq(Vec3::new(0.408, 0.414, 0.438), 1e-5));
        assert!(Sky::at(0.0)
            .shade
            .water
            .abs_diff_eq(Vec3::new(0.0084, 0.0126, 0.0336), 1e-6));
    }

    #[test]
    fn over_daylight_is_exactly_one_for_the_default_light() {
        assert_eq!(Sky::over_daylight(&Lighting::default()), Vec3::ONE);
        let night = Sky::over_daylight(&Sky::at(0.0));
        assert!(night.max_element() < 0.25, "{night}");
    }
}
