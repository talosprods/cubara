//! FROZEN: this file never changes again. It is the land of the picture tests
//! -- the height formula the world had before the maps (#350), kept behind the
//! `test-land` feature so that the golden pictures guard the *drawing* and not
//! the land: the land moves (rivers, cracks), the pictures stay byte for byte.
//! Never built into the game (`scripts/check-architecture.sh`).
//!
//! What it holds: `value2`, `fbm2`, `ridged2` as they were in `noise.rs`, the
//! `TERRAIN_*` and `MOUNTAIN_*` constants, and `surface_height` as it was.

use crate::noise::hash;

const TERRAIN_FREQ: f32 = 0.02;
const TERRAIN_OCTAVES: u32 = 4;
const TERRAIN_LACUNARITY: f32 = 2.0;
const TERRAIN_GAIN: f32 = 0.5;
const TERRAIN_AMPLITUDE: f32 = 14.0;
const TERRAIN_BASE_HEIGHT: i32 = 24;

const MOUNTAIN_REGION_FREQ: f32 = 0.0012;
const MOUNTAIN_REGION_OCTAVES: u32 = 3;
const MOUNTAIN_EDGE: (f32, f32) = (0.05, 0.35);
const MOUNTAIN_RIDGE_FREQ: f32 = 0.005;
const MOUNTAIN_RIDGE_OCTAVES: u32 = 5;
const MOUNTAIN_UPLIFT: f32 = 30.0;
const MOUNTAIN_PEAK: f32 = 190.0;
const MOUNTAIN_SEED_MIX: u64 = 0x74D8_B1DA_9810_93EC;
const RIDGE_SEED_MIX: u64 = 0x5851_F42D_4C95_7F2D;

fn lattice(seed: u64, x: i32, y: i32, z: i32) -> f32 {
    let bits = (hash(seed, x, y, z) >> 40) as u32;
    (bits as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn value2(seed: u64, x: f32, z: f32) -> f32 {
    let x0 = x.floor();
    let z0 = z.floor();
    let (ix0, iz0) = (x0 as i32, z0 as i32);
    let tx = smooth(x - x0);
    let tz = smooth(z - z0);
    let c00 = lattice(seed, ix0, 0, iz0);
    let c10 = lattice(seed, ix0 + 1, 0, iz0);
    let c01 = lattice(seed, ix0, 0, iz0 + 1);
    let c11 = lattice(seed, ix0 + 1, 0, iz0 + 1);
    lerp(lerp(c00, c10, tx), lerp(c01, c11, tx), tz)
}

fn fbm2(seed: u64, x: f32, z: f32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut freq = 1.0;
    let mut amp = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for o in 0..octaves {
        let octave_seed = seed.wrapping_add((o as u64).wrapping_mul(0x9E3779B97F4A7C15));
        sum += value2(octave_seed, x * freq, z * freq) * amp;
        norm += amp;
        freq *= lacunarity;
        amp *= gain;
    }
    sum / norm
}

fn ridged2(seed: u64, x: f32, z: f32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut freq = 1.0;
    let mut amp = 1.0;
    let mut weight = 1.0f32;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for o in 0..octaves {
        let octave_seed = seed.wrapping_add((o as u64).wrapping_mul(0x9E3779B97F4A7C15));
        let ridge = 1.0 - value2(octave_seed, x * freq, z * freq).abs();
        let ridge = ridge * ridge * weight;
        weight = (ridge * 2.0).clamp(0.0, 1.0);
        sum += ridge * amp;
        norm += amp;
        freq *= lacunarity;
        amp *= gain;
    }
    sum / norm
}

fn mountains(seed: u64, x: i32, z: i32) -> f32 {
    let region = fbm2(
        seed ^ MOUNTAIN_SEED_MIX,
        x as f32 * MOUNTAIN_REGION_FREQ,
        z as f32 * MOUNTAIN_REGION_FREQ,
        MOUNTAIN_REGION_OCTAVES,
        2.0,
        0.5,
    );
    let (low, high) = MOUNTAIN_EDGE;
    let t = ((region - low) / (high - low)).clamp(0.0, 1.0);
    if t == 0.0 {
        return 0.0;
    }
    let rise = t * t * (3.0 - 2.0 * t);
    let ridges = ridged2(
        seed ^ RIDGE_SEED_MIX,
        x as f32 * MOUNTAIN_RIDGE_FREQ,
        z as f32 * MOUNTAIN_RIDGE_FREQ,
        MOUNTAIN_RIDGE_OCTAVES,
        2.0,
        0.5,
    );
    rise * (MOUNTAIN_UPLIFT + ridges * MOUNTAIN_PEAK)
}

/// The old land's height at `(x, z)` for `seed`, in blocks.
pub(crate) fn surface_height(seed: u64, x: i32, z: i32) -> i32 {
    let n = fbm2(
        seed,
        x as f32 * TERRAIN_FREQ,
        z as f32 * TERRAIN_FREQ,
        TERRAIN_OCTAVES,
        TERRAIN_LACUNARITY,
        TERRAIN_GAIN,
    );
    (TERRAIN_BASE_HEIGHT as f32 + n * TERRAIN_AMPLITUDE + mountains(seed, x, z)).round() as i32
}

/// The lowest and highest height the old land has anywhere, in blocks.
pub(crate) fn surface_range() -> (i32, i32) {
    let amplitude = TERRAIN_AMPLITUDE.ceil() as i32;
    (
        TERRAIN_BASE_HEIGHT - amplitude,
        TERRAIN_BASE_HEIGHT + amplitude + (MOUNTAIN_UPLIFT + MOUNTAIN_PEAK).ceil() as i32,
    )
}
