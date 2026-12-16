//! The water of the maps (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353): how
//! much water every node carries, where a river starts, where it dries up.
//!
//! > A river is a line of the climb's tree that carries water.
//!
//! The climb already made the tree: every node has its receiver and the area that
//! drains through it. The water is made in the **same pass that sums the area**
//! (down the tree, from the highest node to the lowest), with the same windows
//! and margins: each node adds its area times a **runoff** that follows from the
//! humidity, the temperature and the height of the node, and what flows down is
//! the square root of the water less what the dry land takes
//! (`sqrt(q) - KAPPA x aridity x length / 1 km`, squared). A node is **wet**
//! where its water reaches [`QSTART`]; a river that falls under [`QEND`] has
//! **dried up**, and a dried-up river does not start again unless a wet tributary
//! joins (its valley goes on as a dry bed). A node of a finer map that a line of
//! its parent crosses takes the parent's water there.
//!
//! The values live **beside** the region ([`NodeWater`], then the sparse list of
//! [`RiverList`]), never in the bytes of the nodes: the heights do not move.
//!
//! **The climate** is the part that is too dear per node (a lattice point costs
//! about 1.5 microseconds, a node's budget is about 0.1). So the humidity and the
//! temperature at sea level are made at the corners of a lattice of
//! [`LATTICE_NODES`] nodes, aligned to the world, and mixed between the four
//! corners; the part that follows from the height (the runoff and the aridity) is
//! per node. A corner is a function of its place alone, so every window that asks
//! gets the same value. [`ClimateSource::Exact`] makes the true climate at every
//! node, for the test that shows what the lattice changes.
//!
//! **Floats:** `+ - * /`, `sqrt` and `floor` only; the sums after the runoff are
//! integers.

use std::collections::HashMap;

use super::ground::{fit_plane, GroundNode};
use super::maps::{RISE, SEA_FLOOR_PER_FIELD};
use super::node::{flag, wet_state, NodeGrid, NodeWater, DX, DZ, NO_KEY};
use super::river_line::LineEnv;
use super::seeds::Seeds;
use super::steepness::Steepness;
use super::{Window, CELL_AREA, SPACING};
use crate::worldgen::climate::{at_point, SHADOW_STEP, SHADOW_STEPS};

/// Water (32 x 32 cells x runoff) that starts a brook.
///
/// PROVISIONAL: owner question in #353 (how dense are rivers, §12.10). The
/// prototype's number, tried on its three seeds only.
pub const QSTART: i64 = 75;
/// Under this a river has dried up (the hysteresis that stops a brook flickering).
/// PROVISIONAL: owner question in #353.
pub const QEND: i64 = 40;
/// What dry land takes: `sqrt(q)` per kilometre of river, times the aridity.
/// PROVISIONAL: owner question in #353 (the desert numbers).
pub const KAPPA: f64 = 2.0;

/// Blocks per kilometre.
const KM: f64 = 1000.0;

/// How many nodes along a line the excess of a river that joined it lasts (§12.19,
/// PROVISIONAL): it fades by a step's share each node, so that the water of a node
/// does not depend on how far back the window began.
pub const FADE: u32 = 8;

/// The excess `x` of a node with `k` steps left goes on to the next nodes of the
/// line, less its share of one step (integers, the same from every window).
fn hand_on(ex_in: &mut [i64], k_in: &mut [u32], x: i64, k: u32, to: [Option<usize>; 2]) {
    if x <= 0 || k <= 1 {
        return;
    }
    let out = x * (k as i64 - 1) / k as i64;
    for u in to.into_iter().flatten() {
        ex_in[u] += out;
        k_in[u] = k_in[u].max(k - 1);
    }
}

/// How many nodes apart the corners of the climate lattice are, per map level.
///
/// Map level 0: 1, that is one corner per node, mixed: a node's climate is the
/// bilinear mix of the four corners round it, not the climate at the node itself
/// (a level-0 region costs up to 40% more for it); levels 1 to 3: 4, 8 and 16
/// (at most 25% more each). Measured on the
/// example `map_water time ranges 1000`, CPU time, in section 12.17. Chosen, not
/// derived: the cost against the budget, with the error the lattice makes
/// (`lattice_against_exact`).
pub const LATTICE_NODES: [i64; 4] = [1, 4, 8, 16];

/// Where the humidity and the sea-level temperature of a node come from.
#[derive(Clone, Copy)]
pub enum ClimateSource<'a> {
    /// The lattice of [`LATTICE_NODES`] nodes, mixed between its corners (the
    /// game).
    Lattice,
    /// The true climate ([`ClimateView`]) at every node: slow, for the test that
    /// shows what the lattice changes.
    Exact,
    /// A function of the place alone, `(humidity 0..1, temperature at sea level
    /// in degrees)`: the prototype's own climate, for the comparison with it.
    Formula(&'a (dyn Fn(f64, f64) -> (f64, f64) + Sync)),
}

/// What the water pass needs besides the nodes: where the climate comes from.
pub struct WaterEnv<'a> {
    /// The ground of map level 0 at a column in 1/256 block (the rain shadow reads
    /// it). `None` on map level 0 itself: it reads its own window.
    pub ground0: Option<&'a (dyn Fn(i32, i32) -> i32 + Sync)>,
    pub source: ClimateSource<'a>,
    /// Nodes between two corners of the lattice; `None` is [`LATTICE_NODES`] (a
    /// test sets another to show what the lattice changes).
    pub lattice_nodes: Option<i64>,
    /// Per-mille added to the humidity of every corner (then kept within 0 to
    /// 1,000): 0 in the game. A test raises it to ask what rain does to the same
    /// land.
    pub wet_shift: i32,
}

/// Runoff per 32 x 32 cell and aridity, from the humidity (0..1), the temperature
/// at sea level (degrees) and the height (blocks). The prototype's `water`, less
/// the evaporation of open water (lakes, #353 part 2).
#[inline]
pub fn runoff(hum: f64, t0: f64, h: f64) -> (f64, f64) {
    let up = clamp01(h / 1500.0);
    let p = hum * (1.0 + 0.5 * up) + 0.12 * up;
    let pet = clamp01((t0 - 0.0065 * h + 4.0) / 34.0);
    (
        (1.1 * p - 0.42 * pet).max(0.02 * p),
        clamp01((0.45 * pet + 0.08 - p) / 0.3),
    )
}

/// What open water loses to the air at sea level, per 32 x 32 cell, in thousandths
/// (the prototype's third value of `water`, at height 0: `max(1.3 pet - p, 0.05)`).
/// A lake that gets less than it loses is dry (§12.18, PROVISIONAL).
#[inline]
pub fn evaporation(hum: f64, t0: f64) -> u16 {
    let pet = clamp01((t0 + 4.0) / 34.0);
    ((1.3 * pet - hum).max(0.05) * 1000.0) as u16
}

/// The water a node passes on: `water` (what flows in and what falls on the
/// node) less what dry land takes along `len` blocks of river, `KAPPA x aridity`
/// of `sqrt(water)` for every kilometre: `(sqrt(water) - KAPPA x aridity x len / 1
/// km)^2`, or nothing.
#[inline]
pub fn downstream(water: i64, arid: f64, len: f64) -> i64 {
    let r = (water as f64).sqrt() - KAPPA * arid * len / KM;
    if r > 0.0 {
        (r * r) as i64
    } else {
        0
    }
}

#[inline]
fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// The corners of the climate lattice over an area.
struct Corners {
    /// Corner index of the first column and row; corners per row and rows.
    i0: i64,
    j0: i64,
    n: usize,
    /// Humidity and temperature at sea level at each corner.
    hum: Vec<f64>,
    t0: Vec<f64>,
    /// Blocks between corners.
    step: f64,
}

impl Corners {
    fn mix(&self, x: f64, z: f64) -> (f64, f64) {
        let (u, v) = (x / self.step, z / self.step);
        let (iu, iv) = (u.floor(), v.floor());
        let (fu, fv) = (u - iu, v - iv);
        let (a, b) = (iu as i64 - self.i0, iv as i64 - self.j0);
        let k = b as usize * self.n + a as usize;
        let at = |f: &[f64]| {
            let (p, q) = (
                f[k] + (f[k + 1] - f[k]) * fu,
                f[k + self.n] + (f[k + self.n + 1] - f[k + self.n]) * fu,
            );
            p + (q - p) * fv
        };
        (at(&self.hum), at(&self.t0))
    }
}

/// The ground of map level 0 at a column, from nodes of map level 0 (a window, or
/// a patch of regions): what `View::ground_lod` answers on map level 0, the plane
/// fitted through the nodes, the sea floor where the land field says sea, and the
/// rise that stands in for the finer levels. Nodes outside the grid are taken as
/// the nearest inside it. 1/256 block.
pub fn ground_of_nodes<S: Steepness>(env: &LineEnv<S>, g: &NodeGrid, x: i32, z: i32) -> i32 {
    let (fx, fz) = (x as f64, z as f64);
    let (w, h) = (g.w as i64, g.h as i64);
    let (t, coast) = fit_plane(SPACING[0], fx, fz, &mut |i, j| {
        let (a, b) = ((i - g.x0).clamp(0, w - 1), (j - g.z0).clamp(0, h - 1));
        let v = (b * w + a) as usize;
        let n = &g.nodes[v];
        GroundNode {
            x: n.x,
            z: n.z,
            h: if n.is_sea() {
                0.0
            } else {
                g.height_256(v) as f64 / 256.0
            },
            sea: n.is_sea(),
            bad: n.flags & flag::BAD != 0,
            tilt: 0,
        }
    });
    let k = env.land.sample(fx, fz).0;
    let mut blocks = if k < 0.0 {
        k * SEA_FLOOR_PER_FIELD
    } else if coast {
        t.max(0.3)
    } else {
        t
    };
    if k >= 0.0 {
        for l in 0..3 {
            blocks += RISE[l] * env.steep.steep(env.near, l + 1, fx, fz, k) * SPACING[l];
        }
    }
    (blocks * 256.0).floor() as i32
}

/// The prototype's own climate (`docs/worldgen/worldmap.rs`, `clim`): humidity 0
/// to 1 and temperature at sea level in degrees at a place. Not the game's
/// climate (that is #361's): it is what the comparison with the prototype's
/// water runs on, so that a difference is the water's and not the climate's.
pub fn prototype_climate(seed: u64, x: f64, z: f64) -> (f64, f64) {
    let (qx, qz) = (x / KM, z / KM);
    let (rx, rz) = (0.8 * qx + 0.6 * qz, 0.8 * qz - 0.6 * qx);
    let gn = super::gradient::gradient_noise;
    let t = 15.0
        + 16.0 * gn(seed + 51, rx / 780.0, rz / 780.0)
        + 2.0 * gn(seed + 52, qx / 140.0, qz / 140.0);
    let h = 0.5
        + 0.85 * gn(seed + 53, rx / 560.0, rz / 560.0)
        + 0.16 * gn(seed + 54, qx / 120.0, qz / 120.0)
        + 0.05 * gn(seed + 55, qx / 22.0, qz / 22.0);
    (clamp01(h), t)
}

/// Whether a lattice of `step` blocks is finer than the rain shadow's own step:
/// then the ground is read at the shadow's points and mixed between them (one
/// more step of ground to read on every side). The one place the condition is
/// written: [`corners`] and [`ground0_area`] both ask it.
fn is_coarse(step: f64) -> bool {
    step <= SHADOW_STEP as f64
}

/// The area of blocks the ground of map level 0 has to be known over, for the
/// climate of a window of map level `level` whose nodes lie in `[lo, hi]`: the
/// corners of the lattice lie up to a lattice step beyond the nodes, and the rain
/// shadow of a corner looks 32 km (and a lattice point) west.
pub fn ground0_area(level: usize, (lo, hi): ([i32; 2], [i32; 2])) -> ([i32; 2], [i32; 2]) {
    let step = (LATTICE_NODES[level] as f64 * SPACING[level]) as i32;
    // `corners` reads the ground at the lattice points the window's nodes lie
    // between (up to a step beyond them), the rain shadow reads west of each in
    // steps of `SHADOW_STEP`, and where the lattice is finer than that step
    // (`coarse` in `corners`) every read is mixed from the two shadow-step
    // points round it: one more step on every side.
    let mix = if is_coarse(step as f64) {
        SHADOW_STEP
    } else {
        0
    };
    let west = step + SHADOW_STEPS * SHADOW_STEP + mix;
    let other = step + mix;
    (
        [lo[0] - west, lo[1] - other],
        [hi[0] + other, hi[1] + other],
    )
}

/// The lattice corners over the nodes of `g` (their positions), made once.
fn corners<S: Steepness>(
    lenv: &LineEnv<S>,
    level: usize,
    g: &NodeGrid,
    land: &(dyn Fn(f64, f64) -> f64 + Sync),
    env: &WaterEnv,
) -> Corners {
    let seed = lenv.seed;
    let step = env.lattice_nodes.unwrap_or(LATTICE_NODES[level]) as f64 * SPACING[level];
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for n in &g.nodes {
        lo = [lo[0].min(n.x), lo[1].min(n.z)];
        hi = [hi[0].max(n.x), hi[1].max(n.z)];
    }
    let (i0, j0) = ((lo[0] / step).floor() as i64, (lo[1] / step).floor() as i64);
    let (i1, j1) = (
        (hi[0] / step).floor() as i64 + 1,
        (hi[1] / step).floor() as i64 + 1,
    );
    let (n, m) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
    let own = |x: i32, z: i32| ground_of_nodes(lenv, g, x, z);
    let ground: &dyn Fn(i32, i32) -> i32 = match env.ground0 {
        Some(f) => f,
        None => &own,
    };
    // The ground of map level 0 at a place, 1/256 block, never under the sea.
    // On map levels 2 and 3 (corners 4,096 blocks or nearer) the ground is read at
    // the places 4,096 blocks apart that the rain shadow itself steps over and
    // mixed between them: the field is a fit through nodes 16,384 apart, so it is
    // smooth over that length, and a corner is then a few reads, not nine fits.
    let mut memo: HashMap<(i32, i32), i32> = HashMap::new();
    let coarse = is_coarse(step);
    let mut sample =
        |x: i32, z: i32| -> i32 { *memo.entry((x, z)).or_insert_with(|| ground(x, z).max(0)) };
    let mut height = |x: i32, z: i32| -> i32 {
        if !coarse {
            return sample(x, z);
        }
        let (i, j) = (x.div_euclid(SHADOW_STEP), z.div_euclid(SHADOW_STEP));
        let (u, v) = ((x - i * SHADOW_STEP) as i64, (z - j * SHADOW_STEP) as i64);
        let s = SHADOW_STEP as i64;
        if u == 0 && v == 0 {
            return sample(x, z);
        }
        let c = [
            sample(i * SHADOW_STEP, j * SHADOW_STEP) as i64,
            sample((i + 1) * SHADOW_STEP, j * SHADOW_STEP) as i64,
            sample(i * SHADOW_STEP, (j + 1) * SHADOW_STEP) as i64,
            sample((i + 1) * SHADOW_STEP, (j + 1) * SHADOW_STEP) as i64,
        ];
        let sum = (s - u) * (s - v) * c[0] + u * (s - v) * c[1] + (s - u) * v * c[2] + u * v * c[3];
        (sum + s * s / 2).div_euclid(s * s) as i32
    };
    let (mut hum, mut t0) = (Vec::with_capacity(n * m), Vec::with_capacity(n * m));
    for j in j0..=j1 {
        for i in i0..=i1 {
            let (x, z) = ((i as f64 * step) as i32, (j as f64 * step) as i32);
            let here = height(x, z);
            let mut shadow = 0;
            for k in 1..=SHADOW_STEPS {
                shadow = shadow.max(height(x - SHADOW_STEP * k, z) - here);
            }
            let c = at_point(seed, x, z, land(x as f64, z as f64), here, shadow);
            hum.push((c.wet + env.wet_shift).clamp(0, 1000) as f64 / 1000.0);
            t0.push(c.t_sl as f64 / 100.0);
        }
    }
    Corners {
        i0,
        j0,
        n,
        hum,
        t0,
        step,
    }
}

/// What the water pass reads of the finished window.
pub struct WaterIn<'a> {
    pub seed: u64,
    pub window: &'a Window,
    /// The finished nodes: positions, keys, basins (for the heights).
    pub grid: &'a NodeGrid,
    /// The climb's order, low to high, and the way down of every node (bit 7: the
    /// shore).
    pub order: &'a [u32],
    pub down: &'a [u8],
    /// Flags as the climb saw them (`SEED`, `SINK`, `SEA`).
    pub flags: &'a [u8],
    /// How steep the land is at every node (blocks per block).
    pub steep: &'a [f64],
    pub seeds: &'a Seeds,
    /// The land field at a place (positive land).
    pub land: &'a (dyn Fn(f64, f64) -> f64 + Sync),
}

/// The water of every node of a window, in the order of its nodes.
///
/// The prototype's accumulation (`docs/worldgen/worldmap.rs`, `compute`, "water:
/// runoff of every node, summed down the tree"), with the climate from the
/// lattice.
pub fn make_water<S: Steepness>(
    lenv: &LineEnv<S>,
    inp: &WaterIn,
    env: &WaterEnv,
) -> Vec<NodeWater> {
    let w = inp.window;
    let (lv, n) = (w.level, w.n);
    let nn = n * n;
    let (sp, cell) = (SPACING[lv], CELL_AREA[lv]);
    let g = inp.grid;
    let step = |v: usize, d: u8| (v as i64 + DZ[d as usize] * n as i64 + DX[d as usize]) as usize;
    // The nodes a line goes on to from `v`: the line's way, and the node's own where
    // it is another.
    let targets = |v: usize, line: u8, own: u8| -> [Option<usize>; 2] {
        [
            (line < 8).then(|| step(v, line)),
            (own < 8 && own != line).then(|| step(v, own)),
        ]
    };

    let lattice =
        matches!(env.source, ClimateSource::Lattice).then(|| corners(lenv, lv, g, inp.land, env));
    let exact_ground = |x: i32, z: i32| ground_of_nodes(lenv, g, x, z);
    let mut exact_memo: HashMap<(i32, i32), i32> = HashMap::new();
    let mut climate_at = |x: f64, z: f64| -> (f64, f64) {
        match env.source {
            ClimateSource::Lattice => lattice.as_ref().unwrap().mix(x, z),
            ClimateSource::Exact => {
                // The climate of the lattice point at the node itself.
                let ground = |x: i32, z: i32| match env.ground0 {
                    Some(f) => f(x, z),
                    None => exact_ground(x, z),
                };
                let mut height = |x: i32, z: i32| -> i32 {
                    *exact_memo
                        .entry((x, z))
                        .or_insert_with(|| ground(x, z).max(0))
                };
                let (ix, iz) = (x as i32, z as i32);
                let here = height(ix, iz);
                let mut shadow = 0;
                for k in 1..=SHADOW_STEPS {
                    shadow = shadow.max(height(ix - SHADOW_STEP * k, iz) - here);
                }
                let c = at_point(inp.seed, ix, iz, (inp.land)(x, z), here, shadow);
                (c.wet as f64 / 1000.0, c.t_sl as f64 / 100.0)
            }
            ClimateSource::Formula(f) => f(x, z),
        }
    };

    let (mut q, mut st) = (vec![0i64; nn], vec![wet_state::NEVER; nn]);
    let mut evap = vec![0u16; nn];
    // What flows into a node: its water, and bits of how its arms arrived: 1 a wet
    // arm, 2 a dried-up arm, 4 a dried-up arm of the parent's river, 8 a dried-up
    // local arm, 16 a parent's arm without water.
    let (mut qi, mut si) = (vec![0i64; nn], vec![0u8; nn]);
    // The water that runs into a node of a line along the line (`qi` is what the
    // nodes off the line bring): a stretch that is carried on needs it (see `carried`).
    let mut chain = vec![0i64; nn];
    // The excess a node of a line hands on to the next ones: what a river that
    // joins the line brings above the line's own water, faded over `FADE` nodes
    // (sum of what arrives, and the most steps any of it has left).
    let (mut ex_in, mut k_in) = (vec![0i64; nn], vec![0u32; nn]);
    // The largest water the parent's line had on the nodes before a node (within
    // `FADE` of them) and the steps that has left: a node of the line is not lower
    // than the lower of that and what the line has within `FADE` nodes after it
    // (the line above has a node where its water dips for a node or two, where it
    // took the water of a small river beside it: a pinch, §12.19).
    let (mut back, mut k_back) = (vec![0i64; nn], vec![0u32; nn]);
    // The node `d` away from `v` if the window has it.
    let step_in = |v: usize, d: u8| -> Option<usize> {
        let (x, z) = (
            (v % n) as i64 + DX[d as usize],
            (v / n) as i64 + DZ[d as usize],
        );
        (0..n as i64)
            .contains(&x)
            .then_some(())
            .and((0..n as i64).contains(&z).then_some(()))
            .map(|_| (z * n as i64 + x) as usize)
    };
    let seeds = inp.seeds;
    // The climb's order, highest first, but never a node before the nodes that run
    // into it: two nodes of one height on a line can be in either order in the
    // climb's keys, and the water of the one must have arrived when the other is
    // worked out.
    let flow = {
        let succ = |v: usize| -> [Option<usize>; 2] {
            let on_line = inp.flags[v] & flag::SEED != 0;
            let ways = if on_line {
                [seeds.dir[v], g.nodes[v].down]
            } else if inp.flags[v] & flag::SINK == 0 {
                [inp.down[v] & 127, 8]
            } else {
                [8, 8]
            };
            let a = (ways[0] < 8).then(|| step(v, ways[0]));
            let b = (ways[1] < 8 && ways[1] != ways[0]).then(|| step(v, ways[1]));
            [a, b]
        };
        let mut rank = vec![0u32; nn];
        for (k, &v) in inp.order.iter().rev().enumerate() {
            rank[v as usize] = k as u32;
        }
        let mut indeg = vec![0u32; nn];
        for &v in inp.order.iter() {
            for u in succ(v as usize).into_iter().flatten() {
                indeg[u] += 1;
            }
        }
        let mut ready = std::collections::BinaryHeap::new();
        for &v in inp.order.iter() {
            if indeg[v as usize] == 0 {
                ready.push(std::cmp::Reverse((rank[v as usize], v as usize)));
            }
        }
        let mut done = vec![false; nn];
        let mut flow = Vec::with_capacity(inp.order.len());
        while let Some(std::cmp::Reverse((_, v))) = ready.pop() {
            done[v] = true;
            flow.push(v);
            for u in succ(v).into_iter().flatten() {
                indeg[u] -= 1;
                if indeg[u] == 0 {
                    ready.push(std::cmp::Reverse((rank[u], u)));
                }
            }
        }
        // A ring (the climb has none) keeps the climb's order.
        for &v in inp.order.iter().rev() {
            if !done[v as usize] {
                flow.push(v as usize);
            }
        }
        flow
    };
    for &v in flow.iter() {
        if inp.flags[v] & flag::SEA != 0 {
            continue;
        }
        // A node on the parent's line has the parent's water, except where the
        // parent's line has none yet (it starts further down) and a wet arm of
        // this level arrives: that water goes on, as it does off the line. Without
        // it a river of this level ends on dry land where it meets the line of the
        // level above (§12.19: about 0.3% of the lines ended there).
        // (A node on the line has no way down in the climb's array: its way is the
        // line's, or the node's own if the line ends here.)
        let on_line = inp.flags[v] & flag::SEED != 0;
        let down_v = if !on_line {
            inp.down[v]
        } else if g.nodes[v].down < 8 {
            g.nodes[v].down
        } else {
            seeds.dir[v]
        };
        let carried =
            on_line && seeds.wet[v] == wet_state::NEVER && si[v] & 1 != 0 && down_v & 127 < 8;
        if inp.flags[v] & flag::SEED != 0 && !carried {
            // The parent's water, unless only dried-up arms arrive here.
            let i = si[v];
            if seeds.wet[v] == wet_state::WET
                && i & 1 == 0
                && (i & 4 != 0 || (i & 8 != 0 && (seeds.head[v] || i & 16 != 0)))
            {
                st[v] = wet_state::DRY;
            } else {
                q[v] = seeds.q[v];
                st[v] = seeds.wet[v];
                // A node of the line carries at least what the nodes of this level
                // bring into it (a coarse line counts a tributary only at its own
                // nodes, and its river starts with the least water that counts), and
                // the excess of the nodes before it, faded (`FADE`): the line's own
                // water is smaller there than the river that joined it, and the river
                // does not shrink to it for a stretch (§12.19).
                if st[v] == wet_state::WET {
                    let base = q[v];
                    let mut made = false;
                    if qi[v] > 0 {
                        let node = &g.nodes[v];
                        let h =
                            (node.key >> super::node::KEY_SHIFT) as f64 / 256.0 + inp.steep[v] * sp;
                        let (hum, t0) = climate_at(node.x, node.z);
                        let (f, arid) = runoff(hum, t0, h);
                        let d = down_v & 127;
                        let len = if d >= 8 || inp.flags[v] & flag::SINK != 0 {
                            0.0
                        } else {
                            let u = &g.nodes[step(v, d)];
                            ((u.x - node.x).powi(2) + (u.z - node.z).powi(2)).sqrt()
                        };
                        let local = downstream(qi[v] + (cell as f64 * f) as i64, arid, len);
                        if local > q[v] {
                            q[v] = local;
                            made = true;
                        }
                    }
                    let lift = base + ex_in[v];
                    if lift > q[v] {
                        q[v] = lift;
                        made = false;
                    }
                    // The dip.
                    let before = if k_back[v] > 0 { back[v] } else { 0 };
                    let mut after = 0;
                    let mut at = v;
                    for _ in 0..FADE {
                        let Some(u) = (seeds.dir[at] < 8)
                            .then(|| step_in(at, seeds.dir[at]))
                            .flatten()
                            .filter(|&u| inp.flags[u] & flag::SEED != 0)
                        else {
                            break;
                        };
                        if seeds.wet[u] == wet_state::WET {
                            after = after.max(seeds.q[u]);
                        }
                        at = u;
                    }
                    let floor = before.min(after);
                    if floor > q[v] {
                        q[v] = floor;
                        made = false;
                    }
                    let (carry, k) = if base >= before {
                        (base, FADE)
                    } else {
                        (before, k_back[v])
                    };
                    if k > 1 {
                        if let Some(u) = (seeds.dir[v] < 8)
                            .then(|| step_in(v, seeds.dir[v]))
                            .flatten()
                        {
                            back[u] = back[u].max(carry);
                            k_back[u] = k_back[u].max(k - 1);
                        }
                    }
                    let k = if made { FADE } else { k_in[v] };
                    hand_on(
                        &mut ex_in,
                        &mut k_in,
                        q[v] - base,
                        k,
                        targets(v, seeds.dir[v], down_v),
                    );
                }
            }
            if seeds.dir[v] < 8 {
                let u = step(v, seeds.dir[v]);
                si[u] |= match st[v] {
                    wet_state::DRY => 4,
                    wet_state::WET => 1,
                    _ => 16,
                };
                if st[v] == wet_state::WET {
                    chain[u] += q[v];
                }
            }
            // Where the node's own way down is another one than the line's (the line
            // ends here, or was mended), the water goes that way too.
            if st[v] == wet_state::WET && down_v < 8 && down_v != seeds.dir[v] {
                let u = step(v, down_v);
                si[u] |= 1;
                chain[u] += q[v];
                // To the node it runs into, the river is a tributary.
                qi[u] += q[v];
            }
            continue;
        }
        let node = &g.nodes[v];
        if down_v == super::node::NO_DIR && node.key == NO_KEY {
            continue;
        }
        let h = (node.key >> super::node::KEY_SHIFT) as f64 / 256.0 + inp.steep[v] * sp;
        let (hum, t0) = climate_at(node.x, node.z);
        let (f, arid) = runoff(hum, t0, h);
        evap[v] = evaporation(hum, t0);
        let d = down_v & 127;
        let sink = inp.flags[v] & flag::SINK != 0;
        let len = if sink || d >= 8 {
            0.0
        } else {
            let u = &g.nodes[step(v, d)];
            ((u.x - node.x) * (u.x - node.x) + (u.z - node.z) * (u.z - node.z)).sqrt()
        };
        if si[v] & 3 == 2 {
            st[v] = wet_state::DRY;
        } else {
            let wq = downstream(qi[v] + chain[v] + (cell as f64 * f) as i64, arid, len);
            if si[v] & 1 != 0 {
                if wq >= QEND {
                    q[v] = wq;
                    st[v] = wet_state::WET;
                } else {
                    st[v] = wet_state::DRY;
                }
            } else {
                q[v] = wq;
                st[v] = if wq >= QSTART {
                    wet_state::WET
                } else {
                    wet_state::NEVER
                };
            }
        }
        if on_line && st[v] == wet_state::WET {
            // A stretch carried on is all excess.
            hand_on(
                &mut ex_in,
                &mut k_in,
                q[v],
                FADE,
                targets(v, seeds.dir[v], down_v),
            );
        }
        if sink {
            continue;
        }
        if down_v < 8 {
            let u = step(v, d);
            if inp.flags[u] & (flag::SEED | flag::SEA) == 0 {
                qi[u] += q[v];
                si[u] |= st[v];
            } else if st[v] == wet_state::WET {
                // (A node of the line takes the water along only where the parent's
                // line has none; see `carried`.)
                if on_line {
                    chain[u] += q[v];
                } else {
                    qi[u] += q[v];
                }
                si[u] |= 1;
            } else if st[v] == wet_state::DRY {
                si[u] |= 8;
            }
        }
    }
    (0..nn)
        .map(|v| NodeWater {
            q: q[v],
            state: st[v],
            evap: evap[v],
        })
        .collect()
}
