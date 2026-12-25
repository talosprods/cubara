//! What a map region keeps for the ground: position and height of each node, in
//! at most 12 bytes a node, and the fit of a plane through the nodes around a
//! point (#350 part 2, decisions 3 and 4).
//!
//! A region is two things. The **ground** (here) is what the height at a point
//! reads: where each node is and how high, after the deepening of the basin it
//! drains to. The **rivers** are the rest of a node (receiver, area, line
//! tangents, flags): what the next map level is climbed from. Map levels 0 to 2
//! keep both, because they are parents. Map level 3 keeps the ground only:
//! nothing reads its rivers before #353 draws water from them, and keeping them
//! would be 230 MB over a 30 km view instead of 34.

use std::sync::Arc;

use super::region::Region;
use super::{REGION_NODES, SPACING};

/// Nodes along a side of a region.
const R: usize = REGION_NODES;

/// Node squares the bounds are kept for: 2, 4, ... 64 nodes on a side.
pub const BOUND_LEVELS: usize = 6;

/// The ground of one region.
#[derive(Clone, Debug)]
pub struct Ground {
    pub level: usize,
    pub rx: i64,
    pub rz: i64,
    /// Per node, row by row from the lowest `z`: the position from the region's
    /// corner and the height above sea level, all in 1/256 block. Positions are
    /// exact (they were rounded to 1/256 block when the node was made).
    pub nodes: Vec<[i32; 3]>,
    /// One bit per node: at sea (its height is 0).
    sea: Vec<u64>,
    /// One bit per node: the climb never reached it. Its place is left out of
    /// every fit.
    bad: Vec<u64>,
    /// Per node, what the finer levels can climb above it, in 1/16 block rounded
    /// up (the steepness's `climb_above`, §12.14); empty on the map levels
    /// whose bound needs none (0 has one constant, 3 has no finer level).
    up: Vec<u16>,
    /// Per node, how far the rock layers are lifted there, 1/256 block (§12.15);
    /// empty without rock, so the plain world costs nothing for it.
    tilt: Vec<i32>,
    /// Per node, how high a mountain's own form carries it, 1/256 block
    /// ([`Steepness::lift`](super::steepness::Steepness::lift)); empty where nothing does.
    lift: Vec<i32>,
    /// Per node, the closed basin it drains to as an index into `basins` plus
    /// one (0: none); empty when no node of the region drains to a basin (§12.26).
    basin: Vec<u16>,
    /// The basins of the region's grid (the records the node indices point to).
    basins: Vec<super::basin::Basin>,
    /// Lowest and highest height of the squares of 2, 4, ... 64 nodes (aligned to
    /// the region), `[level][square]`, row by row. Square `k` of side `2^(k+1)`
    /// holds `(64 >> (k+1))^2` entries. The highest includes the climb above the
    /// node (`up`); the lowest does not.
    lo: [Vec<i32>; BOUND_LEVELS],
    hi: [Vec<i32>; BOUND_LEVELS],
    /// Whether any node of the squares is at sea (the sea floor is the land
    /// field's, not a node's).
    wet: [Vec<bool>; BOUND_LEVELS],
}

/// One node of the ground, with its place in blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundNode {
    pub x: f64,
    pub z: f64,
    /// Blocks above sea level.
    pub h: f64,
    pub sea: bool,
    pub bad: bool,
    /// The tilt of the rock layers at the node, 1/256 block; 0 without rock.
    pub tilt: i32,
    /// How high a mountain's own form carries the node, blocks.
    pub lift: f64,
}

#[inline]
fn bit(v: &[u64], i: usize) -> bool {
    v[i >> 6] >> (i & 63) & 1 != 0
}

impl Ground {
    /// `up` and `lift`: per node, what the finer levels climb above it and how high a mountain
    /// carries it, or empty.
    pub fn from_region(r: &Region, up: Vec<u16>, lift: Vec<i32>) -> Self {
        assert!(up.is_empty() || up.len() == R * R);
        assert!(lift.is_empty() || lift.len() == R * R);
        let sp = SPACING[r.level];
        let (ox, oz) = (r.rx as f64 * R as f64 * sp, r.rz as f64 * R as f64 * sp);
        let mut nodes = Vec::with_capacity(R * R);
        let (mut sea, mut bad) = (vec![0u64; R * R / 64], vec![0u64; R * R / 64]);
        for (i, n) in r.grid.nodes.iter().enumerate() {
            let h = if n.is_sea() {
                0
            } else {
                r.grid.height_256(i) as i32
            };
            nodes.push([((n.x - ox) * 256.0) as i32, ((n.z - oz) * 256.0) as i32, h]);
            if n.is_sea() {
                sea[i >> 6] |= 1 << (i & 63);
            }
            if n.flags & super::node::flag::BAD != 0 {
                bad[i >> 6] |= 1 << (i & 63);
            }
        }
        let mut g = Self {
            level: r.level,
            rx: r.rx,
            rz: r.rz,
            nodes,
            sea,
            bad,
            up,
            lift,
            tilt: if r.grid.nodes.iter().any(|n| n.tilt != 0) {
                r.grid.nodes.iter().map(|n| n.tilt).collect()
            } else {
                Vec::new()
            },
            basin: if r.grid.nodes.iter().any(|n| n.basin > 0 && !n.is_sea()) {
                r.grid
                    .nodes
                    .iter()
                    .map(|n| if n.is_sea() { 0 } else { n.basin })
                    .collect()
            } else {
                Vec::new()
            },
            basins: r.grid.basins.clone(),
            lo: Default::default(),
            hi: Default::default(),
            wet: Default::default(),
        };
        g.build_bounds();
        g
    }

    fn build_bounds(&mut self) {
        for k in 0..BOUND_LEVELS {
            let side = R >> (k + 1);
            let (mut lo, mut hi, mut wet) = (
                vec![i32::MAX; side * side],
                vec![i32::MIN; side * side],
                vec![false; side * side],
            );
            for sz in 0..side {
                for sx in 0..side {
                    let q = sz * side + sx;
                    if k == 0 {
                        for (dz, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                            let i = (2 * sz + dz) * R + 2 * sx + dx;
                            if bit(&self.bad, i) {
                                continue;
                            }
                            let h = self.nodes[i][2];
                            lo[q] = lo[q].min(h);
                            hi[q] = hi[q].max(h + self.climb(i));
                            wet[q] |= bit(&self.sea, i);
                        }
                    } else {
                        let below = R >> k;
                        for (dz, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                            let c = (2 * sz + dz) * below + 2 * sx + dx;
                            lo[q] = lo[q].min(self.lo[k - 1][c]);
                            hi[q] = hi[q].max(self.hi[k - 1][c]);
                            wet[q] |= self.wet[k - 1][c];
                        }
                    }
                }
            }
            self.lo[k] = lo;
            self.hi[k] = hi;
            self.wet[k] = wet;
        }
    }

    /// What can climb above node `i` (row by row), in 1/256 block.
    #[inline]
    fn climb(&self, i: usize) -> i32 {
        self.up.get(i).map_or(0, |&u| u as i32 * 16)
    }

    /// The height of the node at `(i, j)` and the highest the finer levels can
    /// reach above it, 1/256 block.
    #[inline]
    pub fn node_top(&self, i: usize, j: usize) -> (i32, i32) {
        let q = j * R + i;
        (self.nodes[q][2], self.nodes[q][2] + self.climb(q))
    }

    /// The node at local indices `(i, j)`.
    #[inline]
    pub fn node(&self, i: usize, j: usize) -> GroundNode {
        let q = j * R + i;
        let [x, z, h] = self.nodes[q];
        let sp = SPACING[self.level];
        GroundNode {
            x: (self.rx as f64 * R as f64 * sp) + x as f64 / 256.0,
            z: (self.rz as f64 * R as f64 * sp) + z as f64 / 256.0,
            h: h as f64 / 256.0,
            sea: bit(&self.sea, q),
            bad: bit(&self.bad, q),
            tilt: self.tilt.get(q).copied().unwrap_or(0),
            lift: self.lift.get(q).map_or(0.0, |&l| l as f64 / 256.0),
        }
    }

    /// The closed basins the region lists.
    pub fn basins(&self) -> &[super::basin::Basin] {
        &self.basins
    }

    /// The closed basin node `(i, j)` drains to, if it is not at sea.
    #[inline]
    pub fn basin_at(&self, i: usize, j: usize) -> Option<&super::basin::Basin> {
        let b = *self.basin.get(j * R + i)?;
        (b > 0).then(|| &self.basins[b as usize - 1])
    }

    /// Lowest and highest height in 1/256 block of the nodes of the square of
    /// `2^(k+1)` nodes that holds local node `(i, j)`, and whether any is at sea.
    #[inline]
    pub fn square(&self, k: usize, i: usize, j: usize) -> (i32, i32, bool) {
        let side = R >> (k + 1);
        let q = (j >> (k + 1)) * side + (i >> (k + 1));
        (self.lo[k][q], self.hi[k][q], self.wet[k][q])
    }

    /// Lowest and highest node of the whole region, 1/256 block.
    pub fn range(&self) -> (i32, i32, bool) {
        self.square(BOUND_LEVELS - 1, 0, 0)
    }

    /// Bytes this ground takes (the nodes, the bits and the bounds).
    pub fn bytes(&self) -> usize {
        let b: usize = (0..BOUND_LEVELS)
            .map(|k| self.lo[k].len() * 4 * 2 + self.wet[k].len())
            .sum();
        self.nodes.len() * 12
            + self.up.len() * 2
            + self.tilt.len() * 4
            + self.lift.len() * 4
            + self.basin.len() * 2
            + self.basins.len() * std::mem::size_of::<super::basin::Basin>()
            + (self.sea.len() + self.bad.len()) * 8
            + b
    }
}

/// What the cache holds for one region: the ground always, the rivers (the full
/// region) for map levels 0 to 2 only.
#[derive(Debug)]
pub struct Made {
    pub ground: Ground,
    pub rivers: Option<Arc<Region>>,
    /// The nodes that carry water, on every map level (§12.17).
    pub water: Arc<super::rivers::RiverList>,
    /// The lakes the region lists (§12.18), on every map level, by id.
    pub lakes: Arc<Vec<super::lakes::Lake>>,
}

impl Made {
    /// Bytes of the region as kept: the ground, and the rivers if kept.
    pub fn bytes(&self) -> usize {
        self.ground.bytes()
            + self.water.bytes()
            + self.lakes.len() * std::mem::size_of::<super::lakes::Lake>()
            + self.rivers.as_ref().map_or(0, |r| {
                r.grid.nodes.len() * std::mem::size_of::<super::node::MapNode>()
                    + r.grid.basins.len() * std::mem::size_of::<super::basin::Basin>()
            })
    }
}

/// Every node that [`fit_plane`] gives a weight lies within this many spacings.
pub(crate) const FIT_REACH: f64 = 1.65;

/// Fit a plane through the nodes around `(x, z)` on a map level of spacing `sp`
/// and read it at the point: the prototype's `column` before its noise.
///
/// Each node within 1.64 spacings weighs `(1 - d^2 / 2.7)^3` (`d` in spacings), the
/// plane is the weighted least-squares one with `0.04` added on the diagonal of
/// the spread (so it is a plane even when the nodes lie on a line), and the
/// result is its value at the point. Returns the height in blocks and whether a
/// node at sea was among the nodes (the coast).
///
/// `at(i, j)` gives the node of node indices `(i, j)`; the 5 x 5 nodes around the
/// point are asked for, in a fixed order, so the sums are the same bit for bit
/// whoever asks. `seen` is the height a node stands at for this point: it is asked only of
/// those that weigh, some nine of the 25, for in the rock a height is work.
pub fn fit_plane(
    sp: f64,
    x: f64,
    z: f64,
    at: &mut impl FnMut(i64, i64) -> GroundNode,
    seen: impl Fn(&GroundNode) -> f64,
) -> (f64, bool) {
    let (cx, cz) = ((x / sp).floor() as i64, (z / sp).floor() as i64);
    let (mut w, mut sx, mut sz, mut sh) = (1e-12, 0.0, 0.0, 0.0);
    let (mut xx, mut xz, mut zz, mut xh, mut zh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut coast = false;
    for j in cz - 2..=cz + 2 {
        for i in cx - 2..=cx + 2 {
            let n = at(i, j);
            if n.bad {
                continue;
            }
            coast |= n.sea;
            let (dx, dz) = ((n.x - x) / sp, (n.z - z) / sp);
            let d = 1.0 - (dx * dx + dz * dz) / 2.7;
            if d <= 0.0 {
                continue;
            }
            let (k, h) = (d * d * d, seen(&n));
            w += k;
            sx += k * dx;
            sz += k * dz;
            sh += k * h;
            xx += k * dx * dx;
            xz += k * dx * dz;
            zz += k * dz * dz;
            xh += k * dx * h;
            zh += k * dz * h;
        }
    }
    let (mx, mz, mh) = (sx / w, sz / w, sh / w);
    let (a, b, d, e, f) = (
        xx / w - mx * mx + 0.04,
        xz / w - mx * mz,
        zz / w - mz * mz + 0.04,
        xh / w - mx * mh,
        zh / w - mz * mh,
    );
    let det = a * d - b * b;
    (
        mh - (e * d - f * b) / det * mx - (f * a - e * b) / det * mz,
        coast,
    )
}
