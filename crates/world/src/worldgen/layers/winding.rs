//! How the rock winds, at one place (`docs/ROCK_LAYERS.md` §1.2): how far a
//! block's height in the stack is from its height in the world, and how the
//! boundaries of the beds have moved there. Near a canyon less of it, down to none
//! ([`Wind`]).
//!
//! Only `+ - *` and `floor` on floats, and an integer comes out: the same bits on
//! every system.

use crate::worldgen::canyon::calm::{Wind, WHOLE};
use crate::worldgen::map::gradient::fade;
use crate::worldgen::map::hashing::hash3;
use crate::worldgen::salts;

/// The three steps that carry a place to where its rock once lay: the length of
/// the waves in blocks, how far a step moves, and its salt. Each step starts
/// from where the one before it ended, which is what folds layers over.
const FOLDS: [(f64, f64, u64); 3] = [
    (800.0, 520.0, salts::FOLD_1),
    (800.0, 520.0, salts::FOLD_2),
    (300.0, 110.0, salts::FOLD_3),
];
/// The slow rise and fall of whole regions: so no rock has a height of its own.
const ROLL_MOVE: f64 = 4200.0;
const ROLL_WAVE: [f64; 3] = [12_000.0, 24_000.0, 12_000.0];
/// The three noises that move the boundaries against each other: so beds thin
/// out and end.
const SHIFT_WAVE: [f64; 3] = [420.0, 1680.0, 420.0];
const SHIFT_SCALE: f64 = 1.6;

/// The twelve directions to the edges of a cube, four of them twice, so that
/// four bits pick one.
const DIRECTIONS: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, -1.0, -1.0],
];

/// Three gradient noises at one place, roughly in `[-1, 1]`, one lattice cell
/// per unit, for one hash a lattice corner: each reads four bits of its own.
fn noise3x3(salt: u64, at: [f64; 3]) -> [f64; 3] {
    let low = at.map(f64::floor);
    let cell = low.map(|v| v as i64);
    let from: [f64; 3] = std::array::from_fn(|a| at[a] - low[a]);
    let faded = from.map(fade);
    let mut out = [0.0; 3];
    for corner in 0..8usize {
        let step = [corner & 1, corner >> 1 & 1, corner >> 2];
        let [x, y, z] = std::array::from_fn(|a| cell[a] + step[a] as i64);
        let h = hash3(salt, x, y, z);
        let d: [f64; 3] = std::array::from_fn(|a| from[a] - step[a] as f64);
        let near: [f64; 3] = std::array::from_fn(|a| match step[a] {
            0 => 1.0 - faded[a],
            _ => faded[a],
        });
        let weight = near[0] * near[1] * near[2];
        for (n, sum) in out.iter_mut().enumerate() {
            let g = &DIRECTIONS[(h >> (17 + 9 * n)) as usize & 15];
            *sum += weight * (g[0] * d[0] + g[1] * d[1] + g[2] * d[2]);
        }
    }
    out
}

/// To the nearest integer, a half up.
#[inline]
fn round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// `v` times a share of [`WHOLE`], rounded down.
#[inline]
fn part(v: i32, share: i32) -> i32 {
    ((i64::from(v) * i64::from(share)) >> WHOLE.trailing_zeros()) as i32
}

/// The winding at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Corner {
    /// How much lower the place lies in the stack than in the world, 1/256
    /// block.
    pub(super) drop: i32,
    /// The three noises the boundaries are moved by, -1024 to 1024
    /// ([`Boundary::edge`](super::beds::Boundary::edge)).
    pub(super) shifts: [i32; 3],
    /// How far the lenses are open, of [`WHOLE`].
    pub(super) open: i32,
    /// Whether nothing winds here: a cell with eight such corners is laid out by
    /// the canyon's tilt at each of its columns.
    pub(super) calm: bool,
}

impl Corner {
    /// At a place in blocks, where there is as much winding as `wind` says.
    pub(super) fn at(seed: u64, place: [i64; 3], wind: Wind) -> Self {
        if wind.is_calm() {
            return Self {
                drop: wind.tilt as i32,
                shifts: [0; 3],
                open: 0,
                calm: true,
            };
        }
        let place = place.map(|v| v as f64);
        let mut lay = place;
        for (wave, distance, salt) in FOLDS {
            let n = noise3x3(seed.wrapping_add(salt), lay.map(|v| v / wave));
            for (v, n) in lay.iter_mut().zip(n) {
                *v += distance * n;
            }
        }
        let over = |waves: [f64; 3]| std::array::from_fn(|a| lay[a] / waves[a]);
        let fold = round((place[1] - lay[1]) * 256.0);
        let [roll, ..] = noise3x3(seed.wrapping_add(salts::ROLL), over(ROLL_WAVE));
        let shifts = noise3x3(seed.wrapping_add(salts::SHIFT), over(SHIFT_WAVE));
        let shifts = shifts.map(|n| round(n * SHIFT_SCALE * 1024.0).clamp(-1024, 1024));
        Self {
            drop: part(fold, wind.folds)
                + part(round(ROLL_MOVE * roll * 256.0), wind.roll)
                + part(wind.tilt as i32, WHOLE - wind.folds),
            shifts: shifts.map(|shift| part(shift, wind.folds)),
            open: wind.folds,
            calm: false,
        }
    }
}
