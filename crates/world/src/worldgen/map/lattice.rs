//! The jittered grid and its edges: which node sits where, and which pairs of
//! nodes are neighbours.
//!
//! Every square of the grid has one diagonal, chosen so that two rivers can never
//! cross (§12.3, item 1): a river runs along edges, and two edges cross only in
//! the middle of a square where both diagonals would be.

use std::sync::OnceLock;

use super::hashing::{hash, hi01, lo01};
use super::maps::fold_mix;
use super::node::{DX, DZ};

/// How far a node may sit from the middle of its square, as a fraction of the
/// spacing.
pub const JITTER: f64 = 0.36;

/// The position of the node with index `(gx, gz)` on a map level of spacing
/// `spacing`, in blocks: the middle of its square moved by two hashed jitters.
///
/// Rounded down to 1/256 block (see [`round_256`]).
pub fn node_position(seed: u64, level: usize, gx: i64, gz: i64, spacing: f64) -> (f64, f64) {
    let h = hash(seed + 500 + level as u64, gx, gz);
    (
        round_256((gx as f64 + 0.5 + JITTER * (2.0 * lo01(h) - 1.0)) * spacing),
        round_256((gz as f64 + 0.5 + JITTER * (2.0 * hi01(h) - 1.0)) * spacing),
    )
}

/// A position rounded down to a multiple of 1/256 block, made once where a node
/// gets its position. Every later use of the position (the climb's edge lengths,
/// the fitted plane of the ground) then sees a value that a 32-bit count of
/// 1/256 blocks holds exactly, which is how a map level 3 region keeps its nodes
/// (#350 part 2, decision 3).
#[inline]
pub fn round_256(v: f64) -> f64 {
    (v * 256.0).floor() / 256.0
}

/// The square, and which of its two diagonals, that the edge from `v` in the
/// diagonal direction `d` (1, 3, 5 or 7) belongs to.
#[inline]
pub fn quad(v: usize, d: u8, n: usize) -> (usize, u8) {
    match d {
        1 => (v, 0),
        5 => (v.wrapping_sub(n + 1), 0),
        3 => (v.wrapping_sub(1), 1),
        _ => (v.wrapping_sub(n), 1),
    }
}

/// An edge: the node at its far end, its kind (0 east, 1 south, 2 diagonal) and
/// the index of the node that owns it.
pub type Edge = (usize, usize, usize);

/// The edge from `v` in direction `d` on an `n` x `n` window whose squares have
/// the diagonals `diagonal`, if there is one.
#[inline]
pub fn edge(v: usize, d: u8, n: usize, diagonal: &[u8]) -> Option<Edge> {
    let (x, z) = (v % n, v / n);
    let (r, l, t, b) = (x + 1 < n, x > 0, z + 1 < n, z > 0);
    match d {
        0 if r => Some((v + 1, 0, v)),
        4 if l => Some((v - 1, 0, v - 1)),
        2 if t => Some((v + n, 1, v)),
        6 if b => Some((v - n, 1, v - n)),
        1 if r && t && diagonal[v] == 0 => Some((v + n + 1, 2, v)),
        5 if l && b && diagonal[v - n - 1] == 0 => Some((v - n - 1, 2, v - n - 1)),
        3 if l && t && diagonal[v - 1] == 1 => Some((v + n - 1, 2, v - 1)),
        7 if r && b && diagonal[v - n] == 1 => Some((v - n + 1, 2, v - n)),
        _ => None,
    }
}

/// The most corners an area keeps: some 4 km square at 16 blocks. In a wider one a corner is
/// worked out again for every column that asks it.
const KEPT: usize = 1 << 16;

/// **What a slow function of the place is over an area**: worked out at the corners of the
/// square cells of a lattice of the world, each when it is first asked, and mixed between them.
pub(crate) struct Corners {
    step: i32,
    /// The first corner, in cells, and how many each way.
    first: [i32; 2],
    side: [usize; 2],
    values: Vec<OnceLock<f64>>,
}

impl Corners {
    /// For the columns of `[min, max]` (blocks, inclusive), at every `step`th block. Any other
    /// column is answered as well, only not as fast.
    pub fn over(step: i32, min: [i32; 2], max: [i32; 2]) -> Self {
        let first = min.map(|v| v.div_euclid(step));
        let last = max.map(|v| v.div_euclid(step) + 1);
        let side = [0, 1].map(|k| (last[k] - first[k] + 1) as usize);
        let kept = Some(side[0] * side[1]).filter(|&n| n <= KEPT);
        Self {
            step,
            first,
            side,
            values: (0..kept.unwrap_or(0)).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The value at a column. `of` is the function, the same one every time.
    pub fn at(&self, x: i32, z: i32, of: impl Fn(f64, f64) -> f64) -> f64 {
        let step = self.step;
        let [i, j] = [x, z].map(|v| v.div_euclid(step));
        let [u, v] = [x, z].map(|v| f64::from(v.rem_euclid(step)) / f64::from(step));
        let corner = |i: i32, j: i32| {
            let make = || of(f64::from(i * step), f64::from(j * step));
            let [di, dj] = [i - self.first[0], j - self.first[1]].map(|d| d as u32 as usize);
            // (A negative one is past the end as well, unsigned.)
            if di >= self.side[0] || dj >= self.side[1] {
                return make();
            }
            let kept = self.values.get(dj * self.side[0] + di);
            kept.map_or_else(make, |slot| *slot.get_or_init(make))
        };
        if u == 0.0 && v == 0.0 {
            return corner(i, j);
        }
        let corners = [
            corner(i, j),
            corner(i + 1, j),
            corner(i, j + 1),
            corner(i + 1, j + 1),
        ];
        fold_mix(corners, u, v)
    }
}

/// The direction index whose offset is `(ex, ez)`, if it is one of the eight.
pub fn direction_of(ex: i64, ez: i64) -> Option<u8> {
    (0..8u8).find(|&d| DX[d as usize] == ex && DZ[d as usize] == ez)
}
