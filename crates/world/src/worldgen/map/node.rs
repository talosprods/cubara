//! One node of a map and the grid of them.

use super::basin::Basin;

/// Bits of [`MapNode::flags`].
pub mod flag {
    /// The node is at sea: the climb starts here, at height zero.
    pub const SEA: u8 = 1;
    /// The node lies on a river line of the map above, and keeps the height that
    /// line gave it.
    pub const SEED: u8 = 2;
    /// The node lies inside a lake: climbing costs nothing there (§12.18).
    pub const LAKE: u8 = 4;
    /// The river leaves the map here, into the sea or into a basin, rather than
    /// into the next node.
    pub const END: u8 = 8;
    /// A sea node whose sea is an inland one.
    pub const INLAND: u8 = 16;
    /// The climb did not reach this node: it has no way down. Only at the edge
    /// of a window, where the margin has not enough land around it.
    pub const BAD: u8 = 32;
    /// The floor of a closed basin: the climb starts here at a height of its own.
    pub const SINK: u8 = 64;
}

/// Bits of a [`MapNode::key`] that hold the path length (the low ones); the bits
/// above hold the height in 1/256 block.
pub const KEY_SHIFT: u32 = 20;
/// Mask of the path-length bits.
pub const KEY_MASK: i64 = (1 << KEY_SHIFT) - 1;
/// The key of a node the climb never reached.
pub const NO_KEY: i64 = i64::MAX;
/// [`MapNode::down`] of a node that has no neighbour it runs to.
pub const NO_DIR: u8 = 8;

/// The eight neighbours, counter-clockwise from east: `x` offsets.
pub const DX: [i64; 8] = [1, 1, 0, -1, -1, -1, 0, 1];
/// The eight neighbours: `z` offsets.
pub const DZ: [i64; 8] = [0, 1, 1, 1, 0, -1, -1, -1];

/// A node of a map: one place of the jittered grid, with what the climb found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapNode {
    /// Where the node is, in blocks.
    pub x: f64,
    pub z: f64,
    /// The climb's key: the height in 1/256 block above sea level in the bits
    /// above [`KEY_SHIFT`], the path length (in 8 blocks) below. Integer, so
    /// every platform orders nodes the same way. [`NO_KEY`] if never reached.
    pub key: i64,
    /// The key halfway down the edge to the neighbour it runs to.
    pub mid: i64,
    /// How many 32 x 32 cells drain through this node, itself included.
    pub area: i64,
    /// The river line's start offset and tangent, relative to the node, in blocks:
    /// the curve the line to the next node follows (Hermite ends).
    pub mx: f32,
    pub mz: f32,
    pub tx: f32,
    pub tz: f32,
    /// How much the river winds here (more in flat land).
    pub amp: f32,
    /// The closed basin this node drains to, as an index into the basins of the
    /// grid it is in, plus one; 0 for none.
    pub basin: u16,
    /// The neighbour it runs down to: an index into [`DX`], [`DZ`], or [`NO_DIR`]
    /// (the climb's own array marks a way down that is the shore with bit 7; the
    /// record keeps a plain direction).
    pub down: u8,
    /// See [`flag`].
    pub flags: u8,
    /// How far the rock layers are lifted here, 1/256 block (§12.15): 0 without
    /// rock and on map levels 0 and 1.
    pub tilt: i32,
}

impl MapNode {
    /// The height in 1/256 block above [`SEA_LEVEL`](crate::SEA_LEVEL), before a
    /// basin's deepening. Meaningless if the climb never reached the node.
    #[inline]
    pub fn height_256(&self) -> i64 {
        self.key >> KEY_SHIFT
    }

    /// Whether the node is at sea.
    #[inline]
    pub fn is_sea(&self) -> bool {
        self.flags & flag::SEA != 0
    }
}

/// What a node carries of the water (#353): how much, and whether it is a river.
/// Not part of [`MapNode`] and not in a region's bytes: the heights do not move
/// for it, and every existing pin of a region stays what it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeWater {
    /// Water that flows through the node: the area times the runoff, summed down
    /// the tree, less what dry land took (32 x 32 cells x runoff, see
    /// `water::CELL_RUNOFF`). Only meaningful for a wet node.
    pub q: i64,
    /// One of [`wet_state`].
    pub state: u8,
    /// What open water at the node would lose to the air, per 32 x 32 cell, in
    /// thousandths (0 where the node was not worked out): a lake's `dry` reads it.
    pub evap: u16,
    /// The humidity of the air at the node, per-mille (0 where the node was not worked
    /// out): a dry lake's spring asks for it.
    pub wet: u16,
}

/// The states of [`NodeWater::state`].
pub mod wet_state {
    /// The water never reached the start of a river here.
    pub const NEVER: u8 = 0;
    /// A river runs here.
    pub const WET: u8 = 1;
    /// A river ran here and has dried up: the valley goes on as a dry bed.
    pub const DRY: u8 = 2;
}

/// A rectangle of nodes of one map level: a window of one computation, a patch
/// cut from several regions, or one region.
#[derive(Clone, Debug)]
pub struct NodeGrid {
    /// The node index of the first column and row (in nodes of this level).
    pub x0: i64,
    pub z0: i64,
    pub w: usize,
    pub h: usize,
    pub nodes: Vec<MapNode>,
    pub basins: Vec<Basin>,
    /// The water of every node, same order as `nodes`; empty when the grid was
    /// made without water.
    pub water: Vec<NodeWater>,
    /// The lakes this grid knows, each once by id: those of its own level whose
    /// centre lies inside, and those of coarser levels that reach it (§12.18);
    /// empty without lakes.
    pub lakes: Vec<super::lakes::Lake>,
}

/// The nodes that run into one node, from [`NodeGrid::ups`].
pub struct Upstream {
    pub nodes: [usize; 8],
    pub count: usize,
    /// Which of them drains the largest area.
    pub main: usize,
    /// Which of them carries the most water among the wet ones; 8 if none is wet
    /// or the grid has no water.
    pub main_wet: usize,
}

impl NodeGrid {
    /// The index one step from `v` in direction `d`.
    #[inline]
    pub fn step(&self, v: usize, d: u8) -> usize {
        (v as i64 + DZ[d as usize] * self.w as i64 + DX[d as usize]) as usize
    }

    /// The nodes whose river runs into `v`. Only for nodes with all eight
    /// neighbours inside the grid.
    pub fn ups(&self, v: usize) -> Upstream {
        let mut r = Upstream {
            nodes: [0; 8],
            count: 0,
            main: 0,
            main_wet: 8,
        };
        for d in 0..8u8 {
            let u = self.step(v, d);
            let q = &self.nodes[u];
            if q.down == (d + 4) & 7 && q.flags & (flag::END | flag::SEA | flag::BAD) == 0 {
                if r.count == 0 || q.area > self.nodes[r.nodes[r.main]].area {
                    r.main = r.count;
                }
                if let Some(w) = self.water.get(u) {
                    if w.state == wet_state::WET
                        && (r.main_wet == 8 || w.q > self.water[r.nodes[r.main_wet]].q)
                    {
                        r.main_wet = r.count;
                    }
                }
                r.nodes[r.count] = u;
                r.count += 1;
            }
        }
        r
    }

    /// The height of node `v` in 1/256 block above sea level, **after** the
    /// deepening of the basin it drains to: the height the land has.
    pub fn height_256(&self, v: usize) -> i64 {
        let n = &self.nodes[v];
        let basin = (n.basin > 0).then(|| &self.basins[n.basin as usize - 1]);
        super::basin::deepened_key_height(basin, n.key)
    }

    /// The node at node indices `(x, z)` of this level, if inside the grid.
    pub fn get(&self, x: i64, z: i64) -> Option<&MapNode> {
        let (i, j) = (x - self.x0, z - self.z0);
        if i < 0 || j < 0 || i >= self.w as i64 || j >= self.h as i64 {
            None
        } else {
            Some(&self.nodes[j as usize * self.w + i as usize])
        }
    }
}
