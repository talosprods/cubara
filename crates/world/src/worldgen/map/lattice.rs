//! The jittered grid and its edges: which node sits where, and which pairs of
//! nodes are neighbours.
//!
//! Every square of the grid has one diagonal, chosen so that two rivers can never
//! cross (§12.3, item 1): a river runs along edges, and two edges cross only in
//! the middle of a square where both diagonals would be.

use super::hashing::{hash, hi01, lo01};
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

/// The direction index whose offset is `(ex, ez)`, if it is one of the eight.
pub fn direction_of(ex: i64, ez: i64) -> Option<u8> {
    (0..8u8).find(|&d| DX[d as usize] == ex && DZ[d as usize] == ez)
}
