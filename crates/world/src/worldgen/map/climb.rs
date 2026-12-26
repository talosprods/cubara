//! The climb: one shortest-path search from every coast at once.
//!
//! Each node's height is the cheapest way up to it from the sea, from the lines
//! of the map above and from the floors of closed basins (§12.1). Three things
//! come out of it: the height, the neighbour the climb came from (where the water
//! runs to), and, summed back down, the area that drains through the node.
//!
//! **The key is an integer**: the height in 1/256 block, then the path length,
//! then a hash for ties. So no two platforms can order two nodes differently, and
//! no node can be reached "equally well" two ways without the hash saying which.
//! The costs are floats made only of `+ - * /` and `sqrt`, rounded once into the
//! key.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::edges::{Costs, EdgeCosts};
use super::hashing::hash;
use super::lattice::edge;
use super::node::{flag, DX, DZ, KEY_MASK, KEY_SHIFT, NO_DIR, NO_KEY};

/// How a climb of a given cost raises the height: the one seam where rock
/// (§12.15) plugs into the search. Both implementations rise with `h` and with
/// the cost, so two climbs entering an edge at different heights never cross and
/// the search stays exact.
pub trait Rise {
    /// The height (1/256 block) reached at node `to` by the edge from node `from`
    /// entered at height `h`: `w` the plain costs of the two halves (blocks), `fac`
    /// the steepness factor of the area. One rounding for the edge.
    fn up(&self, from: usize, to: usize, h: i64, w: [f32; 2], fac: f64) -> i64;

    /// The height of a land node next to the sea after the direct climb of `cost`
    /// (1/256 block of the plain world) from sea level.
    fn start_at_sea(&self, _node: usize, cost: i64) -> i64 {
        cost
    }
}

/// The plain world: a climb adds its cost.
pub struct PlainRise;

impl Rise for PlainRise {
    #[inline]
    fn up(&self, _from: usize, _to: usize, h: i64, w: [f32; 2], fac: f64) -> i64 {
        h + ((w[0] + w[1]) as f64 * fac * 256.0) as i64
    }
}

/// The rock: each edge half rises through the layers at the tilt in the middle
/// of that half, `(3a + b) / 4` from the near node (§12.15). The edge's cost is
/// rounded once, as in the plain world, and split in two whole parts, so with
/// every hardness 1 the heights are the plain ones to the last bit.
pub struct RockRise<'a> {
    pub stack: &'a super::rock::Stack,
    /// The tilt of every node, 1/256 block.
    pub tilt: &'a [i32],
}

impl Rise for RockRise<'_> {
    fn up(&self, from: usize, to: usize, h: i64, w: [f32; 2], fac: f64) -> i64 {
        let scale = fac * 256.0;
        let total = ((w[0] + w[1]) as f64 * scale) as i64;
        let a = ((w[0] as f64 * scale) as i64).clamp(0, total.max(0));
        let (tf, tt) = (self.tilt[from] as i64, self.tilt[to] as i64);
        let h1 = self.stack.up((3 * tf + tt).div_euclid(4), h, a);
        self.stack.up((tf + 3 * tt).div_euclid(4), h1, total - a)
    }

    fn start_at_sea(&self, node: usize, cost: i64) -> i64 {
        self.stack.up(self.tilt[node] as i64, 0, cost)
    }
}

/// What a climb reads, fixed for both of the two climbs of a level.
pub struct ClimbGraph<'a> {
    pub seed: u64,
    pub n: usize,
    /// Node spacing of the level, blocks.
    pub spacing: f64,
    /// Area of one node of the level, in 32 x 32 cells.
    pub cell_area: i64,
    pub x0: i64,
    pub z0: i64,
    pub diagonal: &'a [u8],
    pub costs: &'a Costs,
    /// How high a mountain's own form carries each node, 1/256 block
    /// ([`Steepness::lift`](super::steepness::Steepness::lift)); empty where nothing does.
    pub lift: &'a [i32],
    /// What the parent's lines gave (see `Seeds`).
    pub seed_dir: &'a [u8],
    pub seed_area: &'a [i64],
}

/// The result of one climb.
pub struct Climb {
    pub key: Vec<i64>,
    /// The direction each node runs down in; bit 7 marks a node next to the sea
    /// whose way down is the shore; `NO_DIR` where unreached.
    pub down: Vec<u8>,
    /// Area drained through each node.
    pub area: Vec<i64>,
    /// Nodes in the order they were settled: low to high.
    pub order: Vec<u32>,
}

/// Climb. `factor` is the steepness factor of each node's upstream area
/// (`area^-0.406`, with a floor), 1 on the first climb, when the area is not yet
/// known. `flags` and `seed_key` are as the nodes stand when the climb starts.
pub fn climb<R: Rise>(
    g: &ClimbGraph,
    rise: &R,
    factor: &[f64],
    flags: &[u8],
    seed_key: &[i64],
) -> Climb {
    let n = g.n;
    let nn = n * n;
    let sc = &g.costs.shore_cost;
    // What a mountain's own form adds to a step: all it rises, whatever the rock, and
    // nothing back on the way down, so that a river runs down it.
    let lift = |v: usize| g.lift.get(v).map_or(0, |&l| i64::from(l));
    let rises = |from: usize, to: usize| (lift(to) - lift(from)).max(0);
    let (mut key, mut dn, mut done, mut ord) = (
        vec![NO_KEY; nn],
        vec![NO_DIR; nn],
        vec![false; nn],
        Vec::with_capacity(nn),
    );
    let mut heap = BinaryHeap::with_capacity(nn);
    for v in 0..nn {
        if flags[v] & flag::SEA != 0 {
            key[v] = 0;
            done[v] = true;
            continue;
        }
        if flags[v] & (flag::SEED | flag::SINK) != 0 {
            key[v] = seed_key[v];
            if flags[v] & flag::SINK == 0 && sc[v].is_finite() {
                key[v] = key[v].min(
                    (rise.start_at_sea(v, (sc[v] * 256.0) as i64) << KEY_SHIFT)
                        | (seed_key[v] & KEY_MASK),
                );
            }
        } else if sc[v].is_finite() {
            key[v] = ((rise.start_at_sea(v, (sc[v] * factor[v] * 256.0) as i64) + lift(v))
                << KEY_SHIFT)
                + 1
                + (g.costs.shore_frac[v] as f64 * g.spacing / 8.0) as i64;
            dn[v] = g.costs.shore_dir[v] | 128;
        } else {
            continue;
        }
        heap.push(Reverse((key[v], v as u32)));
    }
    let tie = |z: usize| hash(g.seed + 900, g.x0 + (z % n) as i64, g.z0 + (z / n) as i64);
    let step = |v: usize, d: u8| (v as i64 + DZ[d as usize] * n as i64 + DX[d as usize]) as usize;
    let e: &EdgeCosts = &g.costs.edges;
    while let Some(Reverse((k, v))) = heap.pop() {
        let v = v as usize;
        if done[v] || k != key[v] {
            continue;
        }
        done[v] = true;
        ord.push(v as u32);
        let seed = flags[v] & flag::SEED != 0;
        if !seed && dn[v] == NO_DIR && flags[v] & flag::SINK == 0 {
            // Lowered by a seed's course that runs into this cell, and no node has
            // reached it yet (a repair of the seeds gave it up, §12.12): its way
            // down is the lowest settled neighbour that does not itself run into it.
            let mut best: Option<(i64, usize, u8)> = None;
            for d in 0..8u8 {
                let Some((u, kind, q)) = edge(v, d, n, g.diagonal) else {
                    continue;
                };
                let runs_in =
                    flags[u] & flag::SEED != 0 && g.seed_dir[u] < 8 && step(u, g.seed_dir[u]) == v;
                if done[u] && !runs_in && e[kind][q][0].is_finite() {
                    let c = (key[u], u, d);
                    if best.is_none_or(|b| (c.0, c.1) < (b.0, b.1)) {
                        best = Some(c);
                    }
                }
            }
            if let Some((_, _, d)) = best {
                dn[v] = d;
            }
        }
        if seed && g.seed_dir[v] < 8 {
            // A river that was cut down takes the rest of its course down with it.
            let t = step(v, g.seed_dir[v]);
            if !done[t] && flags[t] & flag::SINK == 0 && key[t] >> KEY_SHIFT > k >> KEY_SHIFT {
                key[t] = ((k >> KEY_SHIFT) << KEY_SHIFT) | (seed_key[t] & KEY_MASK);
                heap.push(Reverse((key[t], t as u32)));
            }
        }
        for d in 0..8u8 {
            let (u, kind, q) = match edge(v, d, n, g.diagonal) {
                Some(t) => t,
                None => continue,
            };
            if done[u] || flags[u] & flag::SINK != 0 {
                continue;
            }
            let w = e[kind][q];
            if !w[0].is_finite() {
                continue;
            }
            // The edge's first half belongs to its first node (`q`, or its other end
            // on the anti-diagonal), so the half next to `v` comes first.
            let v_first = if kind == 2 && g.diagonal[q] == 1 {
                v == q + 1
            } else {
                v == q
            };
            let halves = if v_first { [w[0], w[1]] } else { [w[1], w[0]] };
            let by_form = rises(v, u);
            let up = rise.up(v, u, k >> KEY_SHIFT, halves, factor[v].max(factor[u])) + by_form;
            if flags[u] & flag::SEED != 0 {
                // A river is never above the land beside it, but for what a mountain's form
                // rises between the two.
                let z = if seed { up } else { (k >> KEY_SHIFT) + by_form };
                if key[u] >> KEY_SHIFT > z {
                    key[u] = (z << KEY_SHIFT) | (seed_key[u] & KEY_MASK);
                    heap.push(Reverse((key[u], u as u32)));
                }
                continue;
            }
            let k2 = (up << KEY_SHIFT) + (k & KEY_MASK) + 1 + (w[2] as i64 >> 3);
            if k2 < key[u] || (k2 == key[u] && dn[u] < 8 && tie(v) < tie(step(u, dn[u]))) {
                key[u] = k2;
                dn[u] = (d + 4) & 7;
                heap.push(Reverse((k2, u as u32)));
            }
        }
    }
    // The area drained through each node: summed back down the tree, from the
    // highest settled node to the lowest.
    let mut ar: Vec<i64> = (0..nn)
        .map(|v| {
            if flags[v] & flag::SEED != 0 {
                g.seed_area[v]
            } else {
                g.cell_area
            }
        })
        .collect();
    for &v in ord.iter().rev() {
        let v = v as usize;
        if flags[v] & flag::SEED != 0 || dn[v] >= 8 {
            continue;
        }
        let u = step(v, dn[v]);
        // Inside a lake the way down from one node to the next is a tie on a flat
        // plane, which can depend on what the window holds far away: no area is
        // passed on inside it (the lake's inflow comes by the parent's line, a
        // seed). §12.18.
        let in_lake = flags[v] & flag::LAKE != 0 && flags[u] & flag::LAKE != 0;
        if flags[u] & (flag::SEED | flag::SEA) == 0 && !in_lake {
            ar[u] += ar[v];
        }
    }
    Climb {
        key,
        down: dn,
        area: ar,
        order: ord,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 6 x 6 grid by hand: a seed `S` (node 7) whose course runs east into a
    /// cell `T` (node 8) that is no seed, and `A` (node 9) beyond it, a node next
    /// to the shore that nothing has reached when `S` is settled. `S` is the
    /// lowest node, so `T` is lowered to its height before any neighbour
    /// reaches it; only `S` and `A` are settled when `T` is.
    fn a_course_into_a_cell_that_is_no_seed() -> Climb {
        let n = 6;
        let nn = n * n;
        let costs = Costs {
            edges: [
                vec![[0.5, 0.5, 1.0]; nn],
                vec![[0.5, 0.5, 1.0]; nn],
                vec![[0.5, 0.5, 1.0]; nn],
            ],
            shore_cost: (0..nn)
                .map(|v| if v == 9 { 1.0 } else { f64::INFINITY })
                .collect(),
            shore_frac: vec![0.0; nn],
            shore_dir: vec![0; nn],
        };
        let diagonal = vec![0u8; nn];
        let mut seed_dir = vec![NO_DIR; nn];
        seed_dir[7] = 0;
        let seed_area = vec![0i64; nn];
        let g = ClimbGraph {
            seed: 1,
            n,
            spacing: 1.0,
            cell_area: 1,
            x0: 0,
            z0: 0,
            diagonal: &diagonal,
            costs: &costs,
            lift: &[],
            seed_dir: &seed_dir,
            seed_area: &seed_area,
        };
        let mut flags = vec![0u8; nn];
        flags[7] = flag::SEED;
        let mut seed_key = vec![NO_KEY; nn];
        seed_key[7] = 256 << KEY_SHIFT;
        climb(&g, &PlainRise, &vec![1.0; nn], &flags, &seed_key)
    }

    #[test]
    fn a_cell_a_seeds_course_runs_into_has_a_way_down() {
        let c = a_course_into_a_cell_that_is_no_seed();
        // T runs down to A, the only settled node that does not run into it.
        assert_eq!(
            c.down[8], 0,
            "T has no way down, or one that goes back to S"
        );
        assert!(c.order.iter().position(|&v| v == 7) < c.order.iter().position(|&v| v == 8));
    }

    /// The two halves of an edge rise at the tilt in the middle of each half,
    /// `(3a + b) / 4` from the near node, and the edge is rounded once.
    #[test]
    fn a_rock_edge_rises_through_each_half_at_its_own_tilt() {
        let stack = super::super::rock::Stack::new(1000, false);
        let tilt = [-300_000i32, 700_000, 0];
        let rock = RockRise {
            stack: &stack,
            tilt: &tilt,
        };
        let mut differs_from_far_tilt = 0;
        for k in 0..2000i64 {
            let h = (hash(9, k, 0) % 1_500_000) as i64 - 300_000;
            let w = [
                (hash(9, k, 1) % 4000) as f32 / 1000.0,
                (hash(9, k, 2) % 4000) as f32 / 1000.0,
            ];
            let fac = 0.5 + (hash(9, k, 3) % 1000) as f64 / 1000.0;
            let scale = fac * 256.0;
            let total = ((w[0] + w[1]) as f64 * scale) as i64;
            let a = (w[0] as f64 * scale) as i64;
            let h1 = stack.up((3 * -300_000i64 + 700_000).div_euclid(4), h, a);
            let want = stack.up((-300_000i64 + 3 * 700_000).div_euclid(4), h1, total - a);
            assert_eq!(rock.up(0, 1, h, w, fac), want);
            // From the other end the halves swap tilts.
            let h1 = stack.up((3 * 700_000i64 + -300_000).div_euclid(4), h, a);
            let back = stack.up((700_000i64 + 3 * -300_000).div_euclid(4), h1, total - a);
            assert_eq!(rock.up(1, 0, h, w, fac), back);
            let far = stack.up(700_000, stack.up(700_000, h, a), total - a);
            differs_from_far_tilt += (far != want) as i32;
        }
        assert!(
            differs_from_far_tilt > 100,
            "the tilt of the middle must matter"
        );
    }
}
