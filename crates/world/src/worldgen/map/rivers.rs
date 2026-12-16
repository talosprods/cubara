//! What a region keeps of its rivers: a sparse list of the nodes that carry water
//! (`docs/PHASE3_ARCHITECTURE.md` §12.17, #353).
//!
//! A region's 4,096 nodes are not kept on map level 3 (230 MB over a 30 km view),
//! and on the other levels the nodes are in the region itself. Either way the
//! water is **beside** them: this list holds the nodes that are wet or dried up
//! (a dry bed), with everything that is needed to draw their river lines again
//! ([`river_line`](super::river_line)), on all four map levels. A map level 3
//! region of the world's default has some hundreds of them.
//!
//! **Guests.** The first stretch of a river that starts here runs along the
//! node above it that drains the most area, whether or not that node has water
//! (the line from the middle of its edge to the middle of this node's; the
//! water begins part way along it). Such a node is kept too, with the state
//! [`wet_state::NEVER`], so that the line can be drawn from the list alone.
//!
//! The list is cut from a window, so a node of the edge of a region has its
//! neighbours in the margin; nothing here looks at another region.

use super::node::{flag, wet_state, MapNode, NodeGrid, DX, DZ, KEY_SHIFT};
use super::river_line::{line_box, WARP};
use super::REGION_NODES;

/// One node of the list: the record of the node as a river line needs it, and its
/// water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiverNode {
    /// The node's index from the region's first node (a guest may lie one outside:
    /// -1 or 64).
    pub ix: i16,
    pub iz: i16,
    /// [`wet_state`]: wet, a dry bed, or (a guest) neither.
    pub state: u8,
    pub flags: u8,
    /// The direction it runs down in ([`DX`], [`DZ`]) or `NO_DIR`.
    pub down: u8,
    /// The direction of the node above it that drains the most area, 8 if none
    /// runs into it.
    pub main_dir: u8,
    /// Position from the region's corner in 1/256 block (exact: positions are
    /// rounded to it when the node is made).
    pub x: i32,
    pub z: i32,
    /// The river line's shape at the node ([`MapNode`]'s own).
    pub mx: f32,
    pub mz: f32,
    pub tx: f32,
    pub tz: f32,
    pub amp: f32,
    /// The height of the node and halfway down its edge, 1/256 block (the climb's,
    /// before a basin's deepening).
    pub h: i32,
    pub h_mid: i32,
    /// The water, see [`NodeWater`](super::node::NodeWater).
    pub q: i64,
    /// Cells (32 x 32 blocks) that drain through the node: the width of a dry bed
    /// follows from it.
    pub area: i64,
    /// The rectangle every line through the node lies in, with the warp and the
    /// widest channel, from the region's corner in blocks: `[min x, min z, max x,
    /// max z]`, so a query skips the node without drawing a line. Zero for a
    /// guest (it is never drawn as a node).
    pub bbox: [f32; 4],
}

/// A river's width in blocks from the square kilometres of water that drain
/// through it (the prototype's `river_w`; decision 4 of the issue says the width
/// follows from the water).
pub fn river_width(km2: f64) -> f64 {
    1.0 + 0.55 * km2.sqrt()
}

/// Cells of 32 x 32 blocks to a square kilometre.
pub const KM2: f64 = 976.5625;

/// How wide a wet river is where `q` water runs (the prototype's `q / KM2 * 2`).
pub fn wet_width(q: i64) -> f64 {
    river_width(q as f64 / KM2 * 2.0)
}

/// Half the width of a dry bed that drains `area` cells.
/// PROVISIONAL: the prototype's number, a look decision (#354).
pub fn dry_half_width(area: i64) -> f64 {
    (0.3 * river_width(area as f64 / KM2)).min(14.0)
}

/// The box every line through node `v` of `g` lies in, relative to `(ox, oz)`:
/// the lines of its arms (or of the node itself if nothing runs into it).
fn node_box(g: &NodeGrid, v: usize, level: usize, (ox, oz): (f64, f64)) -> [f32; 4] {
    let n = &g.nodes[v];
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut reach = 0.0f64;
    let q = |i: usize| g.water[i].q;
    let mut any = false;
    for d in 0..8u8 {
        let u = g.step(v, d);
        let m = &g.nodes[u];
        if m.down == (d + 4) & 7 && m.flags & (flag::END | flag::SEA | flag::BAD) == 0 {
            any = true;
            let l = line_box(Some(m), n);
            b = [
                b[0].min(l[0]),
                b[1].min(l[1]),
                b[2].max(l[2]),
                b[3].max(l[3]),
            ];
            reach = reach
                .max(0.5 * wet_width(q(v).max(q(u))))
                .max(dry_half_width(n.area.max(m.area)));
        }
    }
    if !any {
        b = line_box(None, n);
        reach = reach.max(0.5 * wet_width(q(v))).max(dry_half_width(n.area));
    }
    let pad = reach
        + if level < 3 {
            WARP * super::SPACING[level]
        } else {
            0.0
        }
        + 1.0;
    [
        (b[0] - pad - ox) as f32,
        (b[1] - pad - oz) as f32,
        (b[2] + pad - ox) as f32,
        (b[3] + pad - oz) as f32,
    ]
}

impl RiverNode {
    /// The node as a river line reads it, in blocks, for a region whose corner is
    /// at `(ox, oz)` blocks. The key has the height only (the path length is not
    /// kept: it moves no point of a line).
    pub fn map_node(&self, ox: f64, oz: f64) -> MapNode {
        MapNode {
            x: ox + self.x as f64 / 256.0,
            z: oz + self.z as f64 / 256.0,
            key: (self.h as i64) << KEY_SHIFT,
            mid: (self.h_mid as i64) << KEY_SHIFT,
            area: self.area,
            mx: self.mx,
            mz: self.mz,
            tx: self.tx,
            tz: self.tz,
            amp: self.amp,
            basin: 0,
            down: self.down,
            flags: self.flags,
            tilt: 0,
        }
    }
}

/// The river nodes of one region, in order of `(iz, ix)` (so a lookup can
/// bisect); guests included.
#[derive(Clone, Debug, Default)]
pub struct RiverList {
    pub level: usize,
    pub rx: i64,
    pub rz: i64,
    pub nodes: Vec<RiverNode>,
}

impl RiverList {
    /// Bytes the list takes.
    pub fn bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<RiverNode>()
    }

    /// The node at index `(ix, iz)` from the region's first node, if listed.
    pub fn get(&self, ix: i16, iz: i16) -> Option<&RiverNode> {
        self.nodes
            .binary_search_by_key(&(iz, ix), |n| (n.iz, n.ix))
            .ok()
            .map(|i| &self.nodes[i])
    }

    /// How many nodes are wet or dried up (not guests).
    pub fn count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.state != wet_state::NEVER)
            .count()
    }

    /// The list of the region in the middle of window `g` (of `margin` nodes
    /// around it), from the water the window made.
    pub fn from_window(level: usize, rx: i64, rz: i64, margin: usize, g: &NodeGrid) -> Self {
        let mut list = Self {
            level,
            rx,
            rz,
            nodes: Vec::new(),
        };
        if g.water.is_empty() {
            return list;
        }
        let r = REGION_NODES;
        let (ox, oz) = (
            rx as f64 * r as f64 * super::SPACING[level],
            rz as f64 * r as f64 * super::SPACING[level],
        );
        let at = |ix: i64, iz: i64| {
            ((iz + margin as i64) as usize) * g.w + (ix + margin as i64) as usize
        };
        let record = |ix: i64, iz: i64| {
            let v = at(ix, iz);
            let (n, w) = (&g.nodes[v], &g.water[v]);
            RiverNode {
                ix: ix as i16,
                iz: iz as i16,
                state: w.state,
                flags: n.flags,
                down: n.down,
                main_dir: main_dir(g, v),
                x: ((n.x - ox) * 256.0) as i32,
                z: ((n.z - oz) * 256.0) as i32,
                mx: n.mx,
                mz: n.mz,
                tx: n.tx,
                tz: n.tz,
                amp: n.amp,
                h: (n.key >> KEY_SHIFT) as i32,
                h_mid: (n.mid >> KEY_SHIFT) as i32,
                q: if w.state == wet_state::WET { w.q } else { 0 },
                area: n.area,
                bbox: if w.state != wet_state::NEVER {
                    node_box(g, v, level, (ox, oz))
                } else {
                    [0.0; 4]
                },
            }
        };
        let mut guests: Vec<(i64, i64)> = Vec::new();
        for iz in 0..r as i64 {
            for ix in 0..r as i64 {
                let v = at(ix, iz);
                let (n, w) = (&g.nodes[v], &g.water[v]);
                if w.state == wet_state::NEVER || n.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                list.nodes.push(record(ix, iz));
                // The line of a river that starts here runs along the main arm.
                let md = main_dir(g, v);
                if md < 8 && !has_wet_arm(g, v) {
                    let (ux, uz) = (ix + DX[md as usize], iz + DZ[md as usize]);
                    if g.water[at(ux, uz)].state == wet_state::NEVER {
                        guests.push((ux, uz));
                    }
                }
            }
        }
        guests.sort_by_key(|&(ix, iz)| (iz, ix));
        guests.dedup();
        for (ix, iz) in guests {
            list.nodes.push(record(ix, iz));
        }
        list.nodes.sort_by_key(|n| (n.iz, n.ix));
        list
    }
}

/// The direction of the node above `v` that drains the most area (the first of
/// equals, in the order of directions), 8 if none runs into it. As
/// [`NodeGrid::ups`]' `main`.
pub fn main_dir(g: &NodeGrid, v: usize) -> u8 {
    let mut best: Option<(u8, i64)> = None;
    for d in 0..8u8 {
        let u = g.step(v, d);
        let q = &g.nodes[u];
        if q.down == (d + 4) & 7
            && q.flags & (flag::END | flag::SEA | flag::BAD) == 0
            && best.is_none_or(|(_, a)| q.area > a)
        {
            best = Some((d, q.area));
        }
    }
    best.map_or(8, |(d, _)| d)
}

fn has_wet_arm(g: &NodeGrid, v: usize) -> bool {
    (0..8u8).any(|d| {
        let u = g.step(v, d);
        let q = &g.nodes[u];
        q.down == (d + 4) & 7
            && q.flags & (flag::END | flag::SEA | flag::BAD) == 0
            && g.water[u].state == wet_state::WET
    })
}
