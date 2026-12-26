//! Lakes in the climb (§12.18, #353 part 2): the first stretch of them.
//!
//! A lake is an area on a river's route where climbing costs nothing. The
//! prototype made it as a node with a radius: every edge half that leaves the node
//! costs less by the share of the edge the lake covers (`1 - 2.6 r / length`, never
//! below 0), so the climb crosses the lake level and a river that leaves it takes
//! the lake's height. Where a node is a lake is a hash of the node, the water it
//! drains (found by a first climb), the steepness and the distance to the coast.
//! **Off, the maps do not differ by one bit** ([`LineEnv::lakes`]).
//!
//! The chances and the radius are the prototype's, PROVISIONAL: owner question in
//! #353 (how many lakes the world has, how large).

use super::edges::Costs;
use super::gradient::gradient_noise;
use super::hashing::{hash, hi01, lo01};
use super::lattice::edge;
use super::node::flag;
use super::steepness::YOUNG;
use super::SPACING;

/// The chance that a node of a map level has a lake, before the steepness takes
/// its share (map level 3 has none). PROVISIONAL: the prototype's.
pub const LAKE_CHANCE: [f64; 4] = [0.10, 0.05, 0.03, 0.0];
/// A lake's radius, in node spacings: `.0` is the least and `.1` the greatest, so 0.09 to
/// 0.13 of a spacing (`sp * (.0 + (.1 - .0) * hash)`). The prototype's `0.09 + 0.13 x hash`
/// gives 0.09 to 0.22; the port took the pair as the two ends, and the owner does not need
/// the big lakes: #569 chooses the size (tried at 0.22: 136 of 1,051 lakes had a line over
/// their water within 60 blocks of the outline, two stood behind a dam, one on all 16 rays).
/// PROVISIONAL: #569.
pub const LAKE_RADIUS: (f64, f64) = (0.09, 0.13);
/// A lake needs a catchment of at least this many cells...
pub const LAKE_MIN_CELLS: i64 = 4;
/// ...and lies at least this many spacings from the coast (the land field is the
/// distance to it in 130 km).
pub const LAKE_MIN_COAST: f64 = 1.5;
/// The share of a lake's edge cost that is gone: the prototype's `2.6 r / length`.
const LAKE_EDGE: f64 = 2.6;

/// How far past its radius a lake's outline can reach: its record is listed by
/// every region this near (`2.2 r`).
pub const LAKE_REACH: f64 = 2.2;

/// How far from its middle a lake needs land that is not lifted by a canyon, in radii
/// (chosen, `Hydro::lifted`): what can be drawn of it. The outline reaches 1.52 radii
/// along its long side (and 0.77 across), and the bank is a few blocks more. It is
/// smaller than [`LAKE_REACH`], which is only how far a region must look for the record
/// and is wider than any outline. At 2.2 the rule took about 26% of the lakes of five
/// seeds (24.8% to 32.0%); the share at this value is in the pull request.
pub const LAKE_LIFT_REACH: f64 = 1.6;

/// What a block along a lake and one across it count for in its outline.
const SHRUNK: (f64, f64) = (0.66, 1.3);

/// The map level whose dry lakes may have a spring: ponds of 35 to 170 blocks.
pub const SPRING_LEVEL: u8 = 2;
/// A spring rises only where the air holds less than this, per-mille: an oasis is a thing
/// of dry land.
pub const SPRING_WET: u16 = 250;

/// **An oasis is a dry lake with a spring** (`docs/BIOMES.md` §9.1): one in `springs` of
/// the ponds that lie dry in dry land (`wet`, per-mille). It keeps its place, its id and its
/// level, and holds water.
pub fn has_a_spring(lake: &Lake, wet: u16, springs: u64) -> bool {
    springs > 0 && lake.level == SPRING_LEVEL && wet < SPRING_WET && lake.id.is_multiple_of(springs)
}

/// One lake: where it is, how large, which way its river comes from, the height of
/// its water and who it is (§12.18). Made by the map level that chose it and
/// handed down unchanged to every finer one, so a lake is one lake on all levels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lake {
    pub x: f64,
    pub z: f64,
    pub r: f64,
    /// The direction its river comes from, a unit vector (the lake is longer
    /// along it than across: 1.52 radii from the middle against 0.77, `sdf`).
    pub ux: f64,
    pub uz: f64,
    /// The height of the water, in 1/256 block: that of the lake's outlet.
    pub h: i64,
    /// A hash of where it was chosen, the same on every level.
    pub id: u64,
    /// The map level that chose it.
    pub level: u8,
    /// Whether it holds no water: the river that feeds it is not wet, or less
    /// flows in than the air takes off its surface (the prototype's rule,
    /// PROVISIONAL). A dry lake is a flat of bare ground at `h`: no water top.
    pub dry: bool,
}

impl Lake {
    /// The signed distance to the shore, in blocks, negative inside: an ellipse
    /// with a wobbled outline (the prototype's, PROVISIONAL).
    pub fn sdf(&self, x: f64, z: f64) -> f64 {
        let (dx, dz) = (x - self.x, z - self.z);
        let (a, b) = self.shrunk(dx, dz);
        let d = (a * a + b * b).sqrt();
        if d > 2.0 * self.r {
            return d - self.r;
        }
        d - self.outline(dx, dz)
    }

    /// About how far `(x, z)` lies from the shore, in blocks, negative inside. The
    /// ellipse of [`sdf`](Self::sdf) counts a block along the lake for two thirds of one
    /// and a block across it for one and a third; and its outline keeps its wobble here at
    /// every distance, so nothing steps.
    pub fn off_shore(&self, x: f64, z: f64) -> f64 {
        let (dx, dz) = (x - self.x, z - self.z);
        let (a, b) = self.shrunk(dx, dz);
        let d = (a * a + b * b).sqrt();
        let off = d - self.outline(dx, dz);
        if d <= 0.0 {
            return off;
        }
        let ((along, across), (a, b)) = (SHRUNK, (a / d, b / d));
        off / ((a * along) * (a * along) + (b * across) * (b * across)).sqrt()
    }

    /// `(dx, dz)` from its middle on the ellipse's own axes, along and across.
    fn shrunk(&self, dx: f64, dz: f64) -> (f64, f64) {
        (
            (dx * self.ux + dz * self.uz) * SHRUNK.0,
            (dz * self.ux - dx * self.uz) * SHRUNK.1,
        )
    }

    /// How far out the shore lies on those axes, by the wobble at `(dx, dz)`.
    fn outline(&self, dx: f64, dz: f64) -> f64 {
        let q = 1.0 / self.r;
        self.r
            * (0.85
                + 0.40 * gradient_noise(self.id, dx * q, dz * q)
                + 0.2 * gradient_noise(self.id.wrapping_add(1), dx * q * 2.6, dz * q * 2.6))
    }

    /// Whether the lake can touch the square `[x, x + size) x [z, z + size)`,
    /// widened by `extra` more blocks of reach (own-level lakes of a region count
    /// only by their centre: `extra` 0 and `reach` false).
    pub fn reaches(&self, x: f64, z: f64, size: f64, reach: bool) -> bool {
        let r = if reach { LAKE_REACH * self.r } else { 0.0 };
        self.x >= x - r && self.z >= z - r && self.x < x + size + r && self.z < z + size + r
    }
}

/// The radius of the lake at each node (0: none), from what the first climb
/// found: the way down `first_down`, the area `first_area`, the flags, the
/// steepness with the area's factor, the land field.
pub struct LakeFacts<'a> {
    pub seed: u64,
    pub level: usize,
    pub n: usize,
    pub x0: i64,
    pub z0: i64,
    pub cell_area: i64,
    pub flags: &'a [u8],
    pub first_down: &'a [u8],
    pub first_area: &'a [i64],
    pub steep: &'a [f64],
    pub factor: &'a [f64],
    pub coast: &'a [f64],
}

/// **The chance that a node has a lake: the one place that says how many lakes there
/// are.** `lv` is the map level, `steep` the node's steepness scaled by the area it
/// drains (blocks per block): a lake needs gentle land, so the steeper the node the
/// smaller the chance.
///
/// PROVISIONAL: the prototype's chance, which does not read the climate. The owner
/// decided (21 and 22 December) that inland water follows humidity, from one river
/// through dry land to about a third water in the wettest regions; that is the
/// coming issue #569 (section 12.22) and it changes only this function (and where it is
/// called from, if the climb has to learn the humidity first: the heights never
/// read the climate today, section 12.4). Do not tune the numbers here.
pub fn lake_chance(lv: usize, steep: f64) -> f64 {
    LAKE_CHANCE[lv] * (1.0 - steep / (0.35 * YOUNG[lv])).max(0.0)
}

/// See [`LakeFacts`].
pub fn lake_radii(f: &LakeFacts) -> Vec<f64> {
    let nn = f.n * f.n;
    let lv = f.level;
    let sp = SPACING[lv];
    let mut lr = vec![0f64; nn];
    for (v, r) in lr.iter_mut().enumerate() {
        let h = hash(
            f.seed + 800 + lv as u64,
            f.x0 + (v % f.n) as i64,
            f.z0 + (v / f.n) as i64,
        );
        if f.flags[v] & (flag::SEED | flag::SEA | flag::LAKE | flag::SINK) != 0
            || f.first_down[v] >= 8
            || f.first_area[v] < LAKE_MIN_CELLS * f.cell_area
            || lo01(h) >= lake_chance(lv, f.steep[v] * f.factor[v])
            || f.coast[v] * 130.0 * 1000.0 < LAKE_MIN_COAST * sp
        {
            continue;
        }
        *r = sp * (LAKE_RADIUS.0 + (LAKE_RADIUS.1 - LAKE_RADIUS.0) * hi01(h));
    }
    lr
}

/// The edge costs with the halves next to a lake made cheaper.
pub fn cheaper(costs: &Costs, lr: &[f64], n: usize, diagonal: &[u8]) -> Costs {
    let mut out = costs.clone();
    for (v, &r) in lr.iter().enumerate() {
        if r == 0.0 {
            continue;
        }
        for d in 0..8u8 {
            if let Some((u, kind, q)) = edge(v, d, n, diagonal) {
                // The edge's first half belongs to its first node.
                let v_first = if kind == 2 && diagonal[q] == 1 {
                    v == q + 1
                } else {
                    v == q
                };
                let _ = u;
                let w = &mut out.edges[kind][q];
                let side = usize::from(!v_first);
                w[side] *= (1.0 - LAKE_EDGE * r / w[2] as f64).max(0.0) as f32;
            }
        }
    }
    out
}
