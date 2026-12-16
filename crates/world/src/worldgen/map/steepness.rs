//! How steep the land may be: the one function the climb asks.
//!
//! The height of a place is the cheapest climb from the sea, and a step costs its
//! length times this (`docs/PHASE3_ARCHITECTURE.md` §12.1). The climb knows
//! nothing else about the land: ranges, plateau rings and volcanoes are #351's
//! changes to *this* function, and nothing in the climb changes when they land.
//! [`PlainSteepness`] is the plain land the prototype grew without them.

use super::gradient::{clamp01, gradient_noise};

/// What the climb asks of the land. A pure function of the seed it was made
/// for and the place.
pub trait Steepness {
    /// Blocks climbed per block walked, at `(x, z)` blocks, on map level `level`,
    /// where `coast` is the land field there (positive on land).
    ///
    /// A stream that drains one node of that level; the climb multiplies it by
    /// the upstream area itself.
    fn steep(&self, level: usize, x: f64, z: f64, coast: f64) -> f64;

    /// Whether a closed basin may start at `(x, z)`. Basins start on plains: a
    /// range answers `false` where it rises.
    fn allows_basin(&self, x: f64, z: f64) -> bool;
}

/// Steepness of a stream draining one node, per map level, on plain land
/// (blocks climbed per block walked).
pub const PLAIN: [f64; 4] = [0.0022, 0.0068, 0.020, 0.055];
/// The steepness of a young range's stream per map level: the yardstick a node's
/// steepness is measured against to say how much its river winds (a river on
/// gentle land winds more). Plain land has no part in making a range; the value
/// is kept because the winding is the prototype's.
const YOUNG: [f64; 4] = [0.050, 0.165, 0.44, 0.88];
/// The steepness at which a river no longer winds more than the land forces it
/// to, per map level.
pub fn winding_yardstick(level: usize) -> f64 {
    0.30 * YOUNG[level]
}
/// The width of the ramp from the shore, in km, per map level: the land is
/// gentle near the sea, so the descent to it is long.
pub const COAST_RAMP_KM: [f64; 4] = [14.0, 2.0, 0.3, 0.04];

/// Plain land everywhere: the prototype's `PLAIN` table, scaled by a smooth
/// roughness field (0.45 to 1.95) and eased in from the shore.
#[derive(Clone, Copy, Debug)]
pub struct PlainSteepness {
    seed: u64,
}

impl PlainSteepness {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// The plain roughness at a place: gentle in most places, hillier in a few.
    fn hill(&self, x: f64, z: f64) -> f64 {
        let (s, qx, qz) = (self.seed, x / 1000.0, z / 1000.0);
        // The same warp the prototype's `relief` applies before every field.
        let wx = qx + 28.0 * gradient_noise(s + 31, qx / 110.0, qz / 110.0);
        let wz = qz + 28.0 * gradient_noise(s + 32, qx / 110.0, qz / 110.0);
        let (rx, rz) = (0.8 * wx - 0.6 * wz, 0.6 * wx + 0.8 * wz);
        let h = 0.5 + 0.5 * gradient_noise(s + 41, rx / 95.0, rz / 95.0);
        0.45 + 1.5 * h * h
    }
}

impl Steepness for PlainSteepness {
    fn steep(&self, level: usize, x: f64, z: f64, coast: f64) -> f64 {
        let plain = PLAIN[level] * self.hill(x, z);
        // The land field grows by about one per 130 km inland (the prototype's
        // measured scale), so `coast * 130` is the distance from the shore in km:
        // a quarter of the steepness at the shore, all of it from the ramp's end.
        plain * (0.25 + 0.75 * clamp01(coast * 130.0 / COAST_RAMP_KM[level]))
    }

    fn allows_basin(&self, _x: f64, _z: f64) -> bool {
        true
    }
}
