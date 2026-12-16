//! The starting points a map inherits from the one above it.
//!
//! Each river of the parent map is drawn as a line ([`river_line`]). A cell of
//! this map that a line crosses starts the climb at the point where the lowest
//! line leaves it, at that line's height: so a finer map can never find a way
//! that undercuts its parent's river (§12.3, items 2 and 3).

use super::lattice::{direction_of, node_position};
use super::node::{flag, NodeGrid, DX, DZ, KEY_SHIFT, NO_DIR, NO_KEY};
use super::river_line::{river_line, LineEnv, LinePoint};
use super::steepness::Steepness;
use super::{Window, SPACING};

/// Points per river line.
const LINE_STEPS: usize = 48;

/// What the parent's lines gave this window, node by node.
pub struct Seeds {
    /// Position of each node: its own jittered one, or the point of its line.
    pub x: Vec<f64>,
    pub z: Vec<f64>,
    /// The key of the line's point (`NO_KEY` where no line passes).
    pub key: Vec<i64>,
    /// The direction the line leaves the cell in.
    pub dir: Vec<u8>,
    /// The largest area of a line through the cell.
    pub area: Vec<i64>,
    /// 1 if the line ends at the sea here, 2 if it ends in a basin.
    pub ended: Vec<u8>,
    /// The closed basin the line drains to.
    pub basin: Vec<u16>,
}

impl Seeds {
    /// Every node at its own position and nothing seeded: the coarsest map.
    pub fn none(seed: u64, w: &Window) -> Self {
        let nn = w.n * w.n;
        let mut s = Self {
            x: vec![0.0; nn],
            z: vec![0.0; nn],
            key: vec![NO_KEY; nn],
            dir: vec![NO_DIR; nn],
            area: vec![0; nn],
            ended: vec![0; nn],
            basin: vec![0; nn],
        };
        for v in 0..nn {
            s.reset_position(seed, w, v);
        }
        s
    }

    fn reset_position(&mut self, seed: u64, w: &Window, v: usize) {
        let (gx, gz) = (w.x0 + (v % w.n) as i64, w.z0 + (v / w.n) as i64);
        let (x, z) = node_position(seed, w.level, gx, gz, SPACING[w.level]);
        self.x[v] = x;
        self.z[v] = z;
    }

    /// Draw every river of `parent` and seed the cells they cross.
    pub fn from_parent<S: Steepness>(
        env: &LineEnv<S>,
        w: &Window,
        parent: &NodeGrid,
    ) -> Self {
        let n = w.n;
        let nn = n * n;
        let sp = SPACING[w.level];
        let mut s = Self::none(env.seed, w);
        let (mut own, mut owner_area) = (vec![0u32; nn], vec![0i64; nn]);
        // `came_in`: the line entered this cell from another one.
        let mut came_in = vec![false; nn];
        let mut pts: Vec<LinePoint> = Vec::new();
        let mut id = 0u32;
        for j in 1..parent.h - 1 {
            for i in 1..parent.w - 1 {
                let v = j * parent.w + i;
                let nd = &parent.nodes[v];
                if nd.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                let up = parent.ups(v);
                for z in 0..up.count.max(1) {
                    let from = if up.count == 0 {
                        None
                    } else {
                        Some(&parent.nodes[up.nodes[z]])
                    };
                    river_line(env, w.level - 1, from, nd, z == up.main, LINE_STEPS, &mut pts);
                    id += 1;
                    let mut prev = usize::MAX;
                    for (iq, q) in pts.iter().enumerate() {
                        let (cx, cz) = (
                            (q.x / sp).floor() as i64 - w.x0,
                            (q.z / sp).floor() as i64 - w.z0,
                        );
                        let c = if cx >= 0 && cz >= 0 && cx < n as i64 && cz < n as i64 {
                            cz as usize * n + cx as usize
                        } else {
                            usize::MAX
                        };
                        if c != prev && prev != usize::MAX && own[prev] == id && c != usize::MAX {
                            let (ex, ez) = (
                                (c % n) as i64 - (prev % n) as i64,
                                (c / n) as i64 - (prev / n) as i64,
                            );
                            s.dir[prev] = direction_of(ex, ez).unwrap_or(NO_DIR);
                        }
                        if c != usize::MAX {
                            let k = (q.h << KEY_SHIFT) | q.s;
                            // Where one line ends the next begins with the same
                            // height: the one that goes on keeps the cell.
                            if k < s.key[c]
                                || (k == s.key[c]
                                    && q.a >= owner_area[c]
                                    && (iq < LINE_STEPS || nd.flags & flag::END != 0))
                            {
                                s.key[c] = k;
                                owner_area[c] = q.a;
                                s.x[c] = q.x;
                                s.z[c] = q.z;
                                own[c] = id;
                                s.dir[c] = NO_DIR;
                                s.ended[c] = 0;
                                s.basin[c] = nd.basin;
                                if c != prev {
                                    came_in[c] = prev != usize::MAX;
                                }
                            }
                            s.area[c] = s.area[c].max(q.a);
                        }
                        prev = c;
                    }
                    if nd.flags & flag::END != 0 && prev != usize::MAX && own[prev] == id {
                        s.ended[prev] = if nd.flags & flag::SINK != 0 { 2 } else { 1 };
                    }
                }
            }
        }
        s.drop_orphaned_courses(env.seed, w, &came_in);
        s
    }

    /// Where a line doubles back or is taken over by a lower one, the rest of it
    /// has lost its upper course: drop it down to the next confluence.
    fn drop_orphaned_courses(&mut self, seed: u64, w: &Window, came_in: &[bool]) {
        let n = w.n;
        let nn = n * n;
        let to = |v: usize, d: u8| {
            let (i, j) = ((v % n) as i64 + DX[d as usize], (v / n) as i64 + DZ[d as usize]);
            if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 {
                None
            } else {
                Some(j as usize * n + i as usize)
            }
        };
        let mut inflow = vec![0u8; nn];
        for v in 0..nn {
            if self.key[v] != NO_KEY && self.dir[v] < 8 {
                if let Some(t) = to(v, self.dir[v]) {
                    inflow[t] += 1;
                }
            }
        }
        for v in 0..nn {
            let mut v = v;
            while self.key[v] != NO_KEY
                && came_in[v]
                && inflow[v] == 0
                && self.ended[v] == 0
                && self.dir[v] < 8
            {
                let t = to(v, self.dir[v]);
                self.reset_position(seed, w, v);
                self.key[v] = NO_KEY;
                self.dir[v] = NO_DIR;
                self.area[v] = 0;
                self.basin[v] = 0;
                if let Some(t) = t {
                    inflow[t] -= 1;
                    v = t;
                } else {
                    break;
                }
            }
        }
    }
}
