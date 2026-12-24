//! What it costs to climb along each edge of the grid.
//!
//! An edge is two halves (one from each node to its middle), because a river
//! that ends in the middle of an edge needs the cost of the half. The cost of a
//! half is its length, jittered by hash so that equal land does not give
//! straight, equal rivers, times how steep the land may be there.
//!
//! **Lakes** would make the cost of an edge inside one zero. That is the one
//! place a lake touches the climb, and it is not built here (#353): the cost of a
//! half is computed below and a lake would scale it.

use super::hashing::{hash, lo01};
use super::node::flag;
use super::river_line::LineEnv;
use super::steepness::Steepness;
use super::{Window, RANDOM_COST};

/// The edges, as `[cost of the half at the first node, cost of the half at the
/// second, length]` in blocks. Three kinds: east, south, diagonal. Infinite where
/// there is no edge (both ends at sea, or past the window).
pub type EdgeCosts = [Vec<[f32; 3]>; 3];

/// Everything the climb needs about the edges.
#[derive(Clone)]
pub struct Costs {
    pub edges: EdgeCosts,
    /// For a land node next to the sea: the cost of the direct way to the shore,
    /// the fraction of the edge it is, and the direction.
    pub shore_cost: Vec<f64>,
    pub shore_frac: Vec<f32>,
    pub shore_dir: Vec<u8>,
}

/// The per-node facts the edge costs read.
pub struct NodeFacts<'a> {
    pub x: &'a [f64],
    pub z: &'a [f64],
    pub flags: &'a [u8],
    /// The land field at each node.
    pub coast: &'a [f64],
    /// The steepness at each node.
    pub steep: &'a [f64],
    /// The lake each node lies in or near (index + 1 into the window's inherited
    /// lakes, 0 none) and its signed distance to that lake's shore, negative
    /// inside (§12.18). Empty slices: no lakes.
    pub lake: &'a [u16],
    pub lake_sdf: &'a [f32],
}

#[allow(clippy::needless_range_loop)] // parallel arrays, one entry per node
pub fn edge_costs<S: Steepness>(
    env: &LineEnv<S>,
    w: &Window,
    f: &NodeFacts,
    diagonal: &[u8],
) -> Costs {
    let n = w.n;
    let nn = n * n;
    let lv = w.level;
    let mut e: EdgeCosts = [
        vec![[f32::INFINITY; 3]; nn],
        vec![[f32::INFINITY; 3]; nn],
        vec![[f32::INFINITY; 3]; nn],
    ];
    let (mut sc, mut sf, mut sdir) = (
        vec![f64::INFINITY; nn],
        vec![0f32; nn],
        vec![super::node::NO_DIR; nn],
    );
    for v in 0..nn {
        for kind in 0..3 {
            let (i, j) = (v % n, v / n);
            if (kind != 1 && i + 1 >= n) || (kind != 0 && j + 1 >= n) {
                continue;
            }
            let (a, b, dir, hk) = match kind {
                0 => (v, v + 1, 0u8, 0),
                1 => (v, v + n, 2, 1),
                _ => {
                    if diagonal[v] == 0 {
                        (v, v + n + 1, 1, 2)
                    } else {
                        (v + 1, v + n, 3, 3)
                    }
                }
            };
            let (wa, wb) = (f.flags[a] & flag::SEA != 0, f.flags[b] & flag::SEA != 0);
            if wa && wb {
                continue;
            }
            let (ex, ez) = (f.x[b] - f.x[a], f.z[b] - f.z[a]);
            let len = (ex * ex + ez * ez).sqrt();
            let r = (1.0 - RANDOM_COST[lv]
                + 2.0
                    * RANDOM_COST[lv]
                    * lo01(hash(
                        env.seed + 300 + (lv * 8 + hk) as u64,
                        w.x0 + i as i64,
                        w.z0 + j as i64,
                    )))
                * len;
            let mut shore = |v: usize, cost: f64, frac: f64, d: u8| {
                if cost < sc[v] {
                    sc[v] = cost;
                    sf[v] = frac as f32;
                    sdir[v] = d;
                }
            };
            let (ha, hb);
            if lv <= 1 {
                // The two coarse levels sample the land along the edge: a coast
                // can lie between two nodes that are both on land.
                let m = if lv == 0 {
                    16
                } else if f.coast[a].min(f.coast[b]) < 0.10 {
                    8
                } else {
                    2
                };
                let mut q = [(0.0, true); 16];
                let mut dry = !wa && !wb;
                for (k, slot) in q[..m].iter_mut().enumerate() {
                    let t = (k as f64 + 0.5) / m as f64;
                    let (x, z) = (f.x[a] + t * ex, f.z[a] + t * ez);
                    let cc = if m > 2 { env.land.sample(x, z).0 } else { 1.0 };
                    *slot = (
                        if cc > 0.0 {
                            env.steep.steep(env.near, lv, x, z, cc)
                        } else {
                            0.0
                        },
                        cc > 0.0,
                    );
                    dry &= cc > 0.0;
                }
                if !dry {
                    // Walk from one end to where the land ends.
                    let walk = |rev: bool| {
                        let (mut k, mut sum) = (0, 0.0);
                        while k < m {
                            let z = q[if rev { m - 1 - k } else { k }];
                            if !z.1 {
                                break;
                            }
                            sum += z.0;
                            k += 1;
                        }
                        (
                            (sum + 0.0002) * r / m as f64,
                            ((k as f64 + 0.25) / m as f64).min(1.0),
                        )
                    };
                    if !wa {
                        let (k, fr) = walk(false);
                        shore(a, k, fr, dir);
                    }
                    if !wb {
                        let (k, fr) = walk(true);
                        shore(b, k, fr, dir + 4);
                    }
                    continue;
                }
                ha = q[..m / 2].iter().map(|z| z.0).sum::<f64>() * r / m as f64;
                hb = q[m / 2..m].iter().map(|z| z.0).sum::<f64>() * r / m as f64;
            } else {
                if wa != wb {
                    // Land node next to a sea node: the shore lies where the land
                    // field crosses zero between them.
                    let (l, wt, d) = if wa { (b, a, dir + 4) } else { (a, b, dir) };
                    let t = env
                        .land
                        .shore_along(
                            (f.x[l], f.z[l]),
                            (f.x[wt], f.z[wt]),
                            f.coast[l],
                            f.coast[wt],
                        )
                        .max(0.02);
                    shore(l, f.steep[l] * t * r, t, d);
                    continue;
                }
                ha = 0.25 * (f.steep[a] + f.steep[b]) * r;
                hb = ha;
            }
            // A stretch inside a lake costs nothing: both halves if both ends are
            // inside, else the half next to the inside end shrinks with the share
            // of the edge that is wet.
            let (mut ha, mut hb) = (ha, hb);
            if !f.lake.is_empty()
                && f.lake[a] != 0
                && f.lake[a] == f.lake[b]
                && (f.lake_sdf[a] < 0.0 || f.lake_sdf[b] < 0.0)
            {
                let (sa, sb) = (f.lake_sdf[a] as f64, f.lake_sdf[b] as f64);
                if sa < 0.0 && sb < 0.0 {
                    ha = 0.0;
                    hb = 0.0;
                } else {
                    let wet = if sa < 0.0 {
                        sa / (sa - sb)
                    } else {
                        sb / (sb - sa)
                    };
                    let (near, far) = if sa < 0.0 {
                        (&mut ha, &mut hb)
                    } else {
                        (&mut hb, &mut ha)
                    };
                    *near *= (1.0 - 2.0 * wet).max(0.0);
                    *far *= (2.0 - 2.0 * wet).min(1.0);
                }
            }
            e[kind][v] = [ha as f32, hb as f32, len as f32];
        }
    }
    Costs {
        edges: e,
        shore_cost: sc,
        shore_frac: sf,
        shore_dir: sdir,
    }
}
