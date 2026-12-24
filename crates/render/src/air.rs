//! The air's colours, by the hour and by the direction (light design §7.3):
//! what the sky shows behind everything, and what far land fades to. One
//! function for both, `sky_colour.wgsl`; [`Air::colour`] is its form for the
//! CPU, line for line.

use glam::{Vec2, Vec3};

use crate::sky::{decode, encode, on_screen_lerp};

/// The colours the sky is mixed from at one hour, linear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// Straight up.
    pub zenith: Vec3,
    /// Some way up, on the sun's side and on the other.
    pub middle: [Vec3; 2],
    /// At the horizon, on the sun's side and on the other.
    pub low: [Vec3; 2],
    /// The glow round the sun, and its share of the colour there, 0..1.
    pub glow: Vec3,
    pub glow_share: f32,
}

/// How fast the horizon's colour goes over into the middle's, and the
/// middle's into the zenith's: at a height `up` (the sine of the angle)
/// `exp(-up * LOW)` of the one is left, and `exp(-up * MIDDLE)` of the other.
/// Neither ends anywhere, so no line shows where one does.
const LOW: f32 = 8.5;
const MIDDLE: f32 = 2.8;

/// The way over the ground to the sun: east and south, one long.
pub(crate) fn level(sun: Vec3) -> Vec2 {
    let level = Vec2::new(sun.x, sun.z);
    level / level.length().max(1e-4)
}

impl Air {
    /// The air at a share of the day, `0..=0.5`: how long before or after
    /// midnight. The evening is the morning's mirror, as the light is.
    pub(crate) fn at(from_midnight: f32) -> Self {
        let (a, b, k) = between(&AIR, from_midnight);
        let mix = |a, b| on_screen_lerp(a, b, k);
        Self {
            zenith: mix(a.zenith, b.zenith),
            middle: [mix(a.middle[0], b.middle[0]), mix(a.middle[1], b.middle[1])],
            low: [mix(a.low[0], b.low[0]), mix(a.low[1], b.low[1])],
            glow: mix(a.glow, b.glow),
            // On screen brightness too, or it jumps out of the dark.
            glow_share: {
                let (a, b) = (encode(a.glow_share), encode(b.glow_share));
                decode(a + (b - a) * k)
            },
        }
    }

    /// The sky's colour in the unit direction `dir` with the sun toward
    /// `sun`: `sky_colour.wgsl`'s `sky_colour`.
    pub fn colour(&self, dir: Vec3, sun: Vec3) -> Vec3 {
        let up = dir.y.max(0.0);
        let way = 0.5 + 0.5 * Vec2::new(dir.x, dir.z).dot(level(sun));
        let side = way * way * (3.0 - 2.0 * way);
        let low = self.low[1].lerp(self.low[0], side);
        let middle = self.middle[1].lerp(self.middle[0], side);
        let base = self.zenith
            + (middle - self.zenith) * (-up * MIDDLE).exp()
            + (low - middle) * (-up * LOW).exp();
        let near = dir.dot(sun).max(0.0);
        base.lerp(self.glow, self.glow_share * near.powi(8))
    }
}

/// The rows a moment lies between, and how far it is from the one to the
/// other. A table runs from midnight to noon.
pub(crate) fn between<T>(rows: &[(f32, T)], from_midnight: f32) -> (&T, &T, f32) {
    let i = rows
        .iter()
        .rposition(|(t, _)| *t <= from_midnight)
        .unwrap_or(0)
        .min(rows.len() - 2);
    let ((from, a), (to, b)) = (&rows[i], &rows[i + 1]);
    let k = ((from_midnight - from) / (to - from)).clamp(0.0, 1.0);
    (a, b, k)
}

/// A moment, as its share of the day.
pub(crate) const fn clock(hour: u32, minute: u32) -> f32 {
    (hour * 60 + minute) as f32 / 1440.0
}

const NIGHT: Air = Air {
    zenith: Vec3::new(0.0028, 0.008, 0.036),
    middle: [Vec3::new(0.0055, 0.0155, 0.058); 2],
    low: [Vec3::new(0.009, 0.026, 0.088); 2],
    glow: Vec3::new(0.03, 0.03, 0.06),
    glow_share: 0.0,
};

/// From midnight to noon; the evening goes the same way back. Between two rows
/// every colour runs straight in screen brightness. All values are
/// provisional; the owner judges them by pictures. What they were chosen by:
/// the colours that one scattering in air with haze and ozone gives with the
/// sun at these heights, made stronger toward a low sun.
const AIR: [(f32, Air); 8] = [
    (clock(0, 0), NIGHT),
    // 02:15 and 21:45: the last of the light in the west is gone.
    (
        clock(2, 15),
        Air {
            zenith: Vec3::new(0.0035, 0.010, 0.045),
            middle: [
                Vec3::new(0.009, 0.021, 0.073),
                Vec3::new(0.007, 0.018, 0.066),
            ],
            low: [
                Vec3::new(0.022, 0.034, 0.095),
                Vec3::new(0.010, 0.026, 0.085),
            ],
            ..NIGHT
        },
    ),
    // 03:15 and 20:45: the blue hour, with the last band of red.
    (
        clock(3, 15),
        Air {
            zenith: Vec3::new(0.010, 0.028, 0.125),
            middle: [Vec3::new(0.10, 0.070, 0.19), Vec3::new(0.026, 0.034, 0.125)],
            low: [Vec3::new(0.46, 0.13, 0.07), Vec3::new(0.03, 0.05, 0.15)],
            glow: Vec3::new(0.50, 0.12, 0.06),
            glow_share: 0.35,
        },
    ),
    // 03:45 and 20:15: the sun's middle on the horizon. Across from it the
    // land's own shadow stands blue under a band of rose.
    (
        clock(3, 45),
        Air {
            zenith: Vec3::new(0.030, 0.062, 0.235),
            middle: [Vec3::new(0.40, 0.19, 0.29), Vec3::new(0.17, 0.125, 0.30)],
            low: [Vec3::new(1.00, 0.31, 0.06), Vec3::new(0.19, 0.17, 0.33)],
            glow: Vec3::new(1.00, 0.36, 0.10),
            glow_share: 0.50,
        },
    ),
    // 04:30 and 19:30
    (
        clock(4, 30),
        Air {
            zenith: Vec3::new(0.045, 0.115, 0.43),
            middle: [Vec3::new(0.52, 0.32, 0.44), Vec3::new(0.23, 0.23, 0.53)],
            low: [Vec3::new(1.00, 0.46, 0.12), Vec3::new(0.62, 0.38, 0.48)],
            glow: Vec3::new(1.00, 0.66, 0.20),
            glow_share: 0.50,
        },
    ),
    // 05:15 and 18:45
    (
        clock(5, 15),
        Air {
            zenith: Vec3::new(0.060, 0.165, 0.50),
            middle: [Vec3::new(0.30, 0.44, 0.70), Vec3::new(0.17, 0.32, 0.66)],
            low: [Vec3::new(1.00, 0.78, 0.44), Vec3::new(0.54, 0.57, 0.72)],
            glow: Vec3::new(1.00, 0.82, 0.44),
            glow_share: 0.45,
        },
    ),
    // 06:30 and 17:30
    (
        clock(6, 30),
        Air {
            zenith: Vec3::new(0.070, 0.19, 0.52),
            middle: [Vec3::new(0.25, 0.43, 0.72), Vec3::new(0.17, 0.37, 0.72)],
            low: [Vec3::new(0.66, 0.73, 0.80), Vec3::new(0.47, 0.63, 0.82)],
            glow: Vec3::new(1.00, 0.88, 0.66),
            glow_share: 0.30,
        },
    ),
    // Noon.
    (
        clock(12, 0),
        Air {
            zenith: Vec3::new(0.075, 0.21, 0.56),
            middle: [Vec3::new(0.20, 0.42, 0.78); 2],
            low: [Vec3::new(0.52, 0.69, 0.86); 2],
            glow: Vec3::new(1.00, 0.95, 0.85),
            glow_share: 0.20,
        },
    ),
];
