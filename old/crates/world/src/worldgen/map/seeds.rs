//! The starting points a map inherits from the one above it.
//!
//! Each river of the parent map is drawn as a line ([`river_line`]). A cell of
//! this map that a line crosses starts the climb at the point where the lowest
//! line leaves it, at that line's height: so a finer map can never find a way
//! that undercuts its parent's river (§12.3, items 2 and 3).

use super::lattice::{direction_of, node_position, round_256};
use super::node::{flag, wet_state, NodeGrid, DX, DZ, KEY_SHIFT, NO_DIR, NO_KEY};
use super::river_line::{line_mode, river_line, LineEnv, LinePoint, LineWater};
use super::steepness::Steepness;
use super::{Window, SPACING};

/// Steps per river line: a point at each end and between every two, and more only where a line
/// goes round a mountain ([`river_line`]).
pub const LINE_STEPS: usize = 48;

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
    /// The most water of a line through the cell (0 where the parent has none).
    pub q: Vec<i64>,
    /// Whether a line through the cell is wet (1), else dried up (2), else
    /// neither (0): the first wet point wins, a dried one only over nothing.
    pub wet: Vec<u8>,
    /// The cell where a river of the parent begins.
    pub head: Vec<bool>,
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
            q: vec![0; nn],
            wet: vec![0; nn],
            head: vec![false; nn],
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
    pub fn from_parent<S: Steepness>(env: &LineEnv<S>, w: &Window, parent: &NodeGrid) -> Self {
        // The parent's lines fall only outside the parent's lakes.
        let env = &LineEnv {
            seed: env.seed,
            land: env.land,
            steep: env.steep,
            near: env.near,
            water: env.water,
            lakes: env.lakes,
            lake_list: if env.lakes { &parent.lakes } else { &[] },
        };
        let n = w.n;
        let nn = n * n;
        let sp = SPACING[w.level];
        let mut s = Self::none(env.seed, w);
        let (mut own, mut owner_area) = (vec![0u32; nn], vec![0i64; nn]);
        // `came_in`: the line entered this cell from another one.
        let mut came_in = vec![false; nn];
        let mut pts: Vec<LinePoint> = Vec::new();
        let mut id = 0u32;
        let has_water = !parent.water.is_empty();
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
                    let line_water = has_water.then(|| LineWater {
                        from: from.map(|_| parent.water[up.nodes[z]]),
                        node: parent.water[v],
                        mode: line_mode(
                            up.count == 0,
                            z == up.main,
                            up.main_wet != 8,
                            up.main_wet == z,
                        ),
                    });
                    river_line(
                        env,
                        w.level - 1,
                        from,
                        nd,
                        z == up.main,
                        LINE_STEPS,
                        line_water,
                        &mut pts,
                    );
                    id += 1;
                    let cell_of = |q: &LinePoint| {
                        let (cx, cz) = (
                            (q.x / sp).floor() as i64 - w.x0,
                            (q.z / sp).floor() as i64 - w.z0,
                        );
                        if cx >= 0 && cz >= 0 && cx < n as i64 && cz < n as i64 {
                            cz as usize * n + cx as usize
                        } else {
                            usize::MAX
                        }
                    };
                    // The cell the line ends in: the next line begins there.
                    let last_cell = cell_of(&pts[pts.len() - 1]);
                    let mut prev = usize::MAX;
                    for (iq, q) in pts.iter().enumerate() {
                        let c = cell_of(q);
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
                            // height: the one that goes on keeps the cell. That
                            // holds for every point of the ending line in its last
                            // cell, not only its last point: the prototype let the
                            // second-to-last point win a tie there, and the cell
                            // was left without a way down whenever the line that
                            // goes on had been drawn first.
                            if k < s.key[c]
                                || (k == s.key[c]
                                    && q.a >= owner_area[c]
                                    && (c != last_cell || nd.flags & flag::END != 0))
                            {
                                s.key[c] = k;
                                owner_area[c] = q.a;
                                s.x[c] = round_256(q.x);
                                s.z[c] = round_256(q.z);
                                own[c] = id;
                                s.dir[c] = NO_DIR;
                                s.ended[c] = 0;
                                s.basin[c] = nd.basin;
                                if c != prev {
                                    came_in[c] = prev != usize::MAX;
                                    s.head[c] = up.count == 0 && iq == 0;
                                }
                            }
                            s.area[c] = s.area[c].max(q.a);
                            s.q[c] = s.q[c].max(q.q);
                            if q.w == wet_state::WET || (q.w == wet_state::DRY && s.wet[c] == 0) {
                                s.wet[c] = q.w;
                            }
                        }
                        prev = c;
                    }
                    if nd.flags & flag::END != 0 && prev != usize::MAX && own[prev] == id {
                        s.ended[prev] = if nd.flags & flag::SINK != 0 { 2 } else { 1 };
                    }
                }
            }
        }
        s.break_cycles(env.seed, w);
        s.repair_dead_ends(env.seed, w);
        s.drop_orphaned_courses(env.seed, w, &came_in);
        s
    }

    /// Where two lines of equal height run along the same cells in opposite
    /// directions (a flat course lying on the border of two cells, which happens
    /// beside a basin's floor, where a whole course has been cut down to one
    /// height), the cells would point at each other: a river that runs in a ring.
    /// The cells of every such ring give up being seeds and are climbed like any
    /// other node, which finds them a way down.
    fn break_cycles(&mut self, seed: u64, w: &Window) {
        let n = w.n;
        let nn = n * n;
        let to = |v: usize, d: u8| {
            let (i, j) = (
                (v % n) as i64 + DX[d as usize],
                (v / n) as i64 + DZ[d as usize],
            );
            if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 {
                None
            } else {
                Some(j as usize * n + i as usize)
            }
        };
        // 0 not seen, 1 on the path being walked, 2 walked.
        let mut state = vec![0u8; nn];
        let mut path: Vec<usize> = Vec::new();
        for start in 0..nn {
            if self.key[start] == NO_KEY || state[start] != 0 {
                continue;
            }
            path.clear();
            let mut v = start;
            loop {
                if state[v] == 1 {
                    let first = path.iter().position(|&c| c == v).unwrap_or(0);
                    for &c in &path[first..] {
                        self.reset_position(seed, w, c);
                        self.key[c] = NO_KEY;
                        self.dir[c] = NO_DIR;
                        self.area[c] = 0;
                        self.basin[c] = 0;
                        self.q[c] = 0;
                        self.wet[c] = 0;
                    }
                    break;
                }
                if state[v] == 2 || self.key[v] == NO_KEY || self.dir[v] >= 8 {
                    break;
                }
                state[v] = 1;
                path.push(v);
                match to(v, self.dir[v]) {
                    Some(t) => v = t,
                    None => break,
                }
            }
            for &c in &path {
                state[c] = 2;
            }
        }
    }

    /// A seeded cell that the river neither leaves nor ends in has no way down: its
    /// line ran into a cell another line owns, on a flat course where every cell
    /// is as low as the next. It runs on into the lowest seeded neighbour that
    /// does not lead back to it (the course is flat, so any is as good as the
    /// line's own); with none, it gives up being a seed and is climbed like any
    /// other node.
    fn repair_dead_ends(&mut self, seed: u64, w: &Window) {
        let n = w.n;
        let nn = n * n;
        let to = |v: usize, d: u8| {
            let (i, j) = (
                (v % n) as i64 + DX[d as usize],
                (v / n) as i64 + DZ[d as usize],
            );
            if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 {
                None
            } else {
                Some(j as usize * n + i as usize)
            }
        };
        for v in 0..nn {
            if self.key[v] == NO_KEY || self.dir[v] < 8 || self.ended[v] != 0 {
                continue;
            }
            let mut best: Option<(i64, usize, u8)> = None;
            for d in 0..8u8 {
                let Some(y) = to(v, d) else { continue };
                if self.key[y] == NO_KEY || self.key[y] > self.key[v] {
                    continue;
                }
                // Does the course from `y` lead back to `v`?
                let (mut p, mut steps) = (y, 0);
                let mut back = false;
                while steps <= nn {
                    if p == v {
                        back = true;
                        break;
                    }
                    if self.dir[p] >= 8 {
                        break;
                    }
                    match to(p, self.dir[p]) {
                        Some(t) if self.key[t] != NO_KEY => p = t,
                        _ => break,
                    }
                    steps += 1;
                }
                if !back && best.is_none_or(|(k, i, _)| (self.key[y], y) < (k, i)) {
                    best = Some((self.key[y], y, d));
                }
            }
            match best {
                Some((_, _, d)) => self.dir[v] = d,
                None => {
                    self.reset_position(seed, w, v);
                    self.key[v] = NO_KEY;
                    self.area[v] = 0;
                    self.basin[v] = 0;
                    self.q[v] = 0;
                    self.wet[v] = 0;
                }
            }
        }
    }

    /// Where a line doubles back or is taken over by a lower one, the rest of it
    /// has lost its upper course: drop it down to the next confluence.
    fn drop_orphaned_courses(&mut self, seed: u64, w: &Window, came_in: &[bool]) {
        let n = w.n;
        let nn = n * n;
        let to = |v: usize, d: u8| {
            let (i, j) = (
                (v % n) as i64 + DX[d as usize],
                (v / n) as i64 + DZ[d as usize],
            );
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
                self.q[v] = 0;
                self.wet[v] = 0;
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
