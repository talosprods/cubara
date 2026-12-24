//! The river line of an edge: a smooth curve from the middle of the edge into a
//! node to the middle of the edge out of it, with a height at every point.
//!
//! The map below climbs *from* these lines (§12.3, item 2): each of its nodes
//! that a line passes takes the point where the lowest line leaves its cell, at
//! the height the line has there. This is the only place the geometry of a river
//! is made; the heights are the parent's heights, spread along the line in
//! proportion to the cost of the climb along it.
//!
//! **Lakes** would be a stretch of the line whose cost is zero: a lake takes the
//! height of its outlet and the river goes on from there. The cost sum below is
//! where such a stretch would be skipped; nothing of it is built here (#353).

use super::gradient::gradient_noise;
use super::land::{Field, LandSampler};
use super::node::{wet_state, MapNode, NodeWater, KEY_MASK, KEY_SHIFT};
use super::steepness::Steepness;
use super::water::{QEND, QSTART};
use super::SPACING;

/// A point of a river line.
#[derive(Clone, Copy, Debug, Default)]
pub struct LinePoint {
    pub x: f64,
    pub z: f64,
    /// Height in 1/256 block.
    pub h: i64,
    /// Path length, the low bits of the climb's key.
    pub s: i64,
    /// Area drained at this point.
    pub a: i64,
    /// The water at this point (zero unless the river is wet here) and its state
    /// ([`wet_state`]); all zero when the line was drawn without water.
    pub q: i64,
    pub w: u8,
}

/// What a line needs to know of the water, when the map has it (#353): the water
/// of the node the line comes from (if any), of the node it runs through, and
/// how the line takes it.
#[derive(Clone, Copy, Debug)]
pub struct LineWater {
    pub from: Option<NodeWater>,
    pub node: NodeWater,
    /// 2: the line starts a river here or is the main arm of one with no wet arm
    /// (the water grows along it); 1: the wettest arm into the node; 0: any other
    /// arm (a wet one keeps its own water to the confluence).
    pub mode: u8,
}

impl LineWater {
    /// The water and its state at fraction `t` along the line.
    fn at(&self, t: f64) -> (i64, u8) {
        let us = self.from.map_or(0, |u| u.state);
        let sq = |w: &NodeWater| {
            if w.state == wet_state::WET {
                (w.q as f64).sqrt()
            } else {
                0.0
            }
        };
        let (qa, qb) = (self.from.as_ref().map_or(0.0, sq), sq(&self.node));
        let (q, w) = if us == wet_state::WET && self.mode == 0 {
            (self.from.map_or(0, |u| u.q), wet_state::WET)
        } else if us == wet_state::WET || self.mode == 2 {
            let r = qa + (qb - qa) * t;
            let q = (r * r) as i64;
            let w = if us == wet_state::WET {
                if q >= QEND {
                    wet_state::WET
                } else {
                    wet_state::DRY
                }
            } else if q >= QSTART && us == wet_state::NEVER {
                wet_state::WET
            } else {
                us
            };
            (q, w)
        } else {
            (0, us)
        };
        (if w == wet_state::WET { q } else { 0 }, w)
    }
}

/// How the water of the arm `from` runs along its line into a node: the one rule
/// the maps' lines ([`LineWater::mode`]) and the query's follow. `source`: nothing
/// runs into the node; `is_main`: this arm drains the most area; `any_wet`: some
/// arm into the node is wet; `is_wettest`: this arm carries the most water of the
/// wet ones.
pub fn line_mode(source: bool, is_main: bool, any_wet: bool, is_wettest: bool) -> u8 {
    if source || (!any_wet && is_main) {
        2
    } else {
        is_wettest as u8
    }
}

/// What a line needs to know about the land.
pub struct LineEnv<'a, S: Steepness> {
    pub seed: u64,
    pub land: &'a LandSampler<'a>,
    pub steep: &'a S,
    /// What this computation remembers for the steepness.
    pub near: &'a S::Near,
    /// Where the water's climate comes from; `None` makes the map without water.
    pub water: Option<&'a super::water::WaterEnv<'a>>,
    /// Whether lakes are made (§12.18, #353 part 2); off keeps every bit of the maps
    /// as they were.
    pub lakes: bool,
}

/// The ends of a line: start, tangent at the start, tangent at the end, end.
pub type LineEnds = ([f64; 2], (f64, f64), (f64, f64), [f64; 2]);

/// Where a line starts and ends and which way it leans there: `(start, tangent
/// at the start, tangent at the end, end)` (the Hermite ends, before the warp).
/// A node nothing runs into starts a line at itself.
pub fn line_ends(from: Option<&MapNode>, n: &MapNode) -> LineEnds {
    let end = [n.x + n.mx as f64, n.z + n.mz as f64];
    match from {
        Some(u) => (
            [u.x + u.mx as f64, u.z + u.mz as f64],
            (u.tx as f64, u.tz as f64),
            (n.tx as f64, n.tz as f64),
            end,
        ),
        None => (
            [n.x, n.z],
            (n.mx as f64, n.mz as f64),
            (n.tx as f64 * 0.5, n.tz as f64 * 0.5),
            end,
        ),
    }
}

/// The rectangle a line lies in, `[min x, min z, max x, max z]`, before the warp
/// of map levels 0 to 2 (at most [`WARP`] of a spacing): the box of the four
/// control points of the Bezier the Hermite ends make.
pub fn line_box(from: Option<&MapNode>, n: &MapNode) -> [f64; 4] {
    let (a, t0, t1, e) = line_ends(from, n);
    let pts = [
        a,
        [a[0] + t0.0 / 3.0, a[1] + t0.1 / 3.0],
        [e[0] - t1.0 / 3.0, e[1] - t1.1 / 3.0],
        e,
    ];
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in pts {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    b
}

/// The most the warp of a level's lines moves a point, in spacings (`amp` is at
/// most 2.2 and the two noises add to 0.125).
pub const WARP: f64 = 0.28;

/// How near zero the land field must come along a line for every point of it
/// to be asked whether it lies at sea: about 4 km from a shore.
const NEAR_A_SHORE: f64 = 0.03;

/// A point of a line that the curve or the warp has swung out over the sea is
/// put back on the straight way between the nodes, which the climb sampled dry
/// (`docs/LAND.md` §3.5). Beside an arm of the sea a river runs along the
/// shore for a long way, and a finer level would end it at the first water and
/// start the rest of the line beyond it, at the parent's height: a river born
/// on a beach. Every fourth point is asked first; a line that comes nowhere
/// near a shore costs those.
fn dry_course<S: Steepness>(
    env: &LineEnv<S>,
    from: Option<&MapNode>,
    node: &MapNode,
    steps: usize,
    out: &mut [LinePoint],
) {
    let field = |p: &LinePoint| env.land.sample(p.x, p.z).0;
    if !(0..=steps)
        .step_by(4)
        .any(|i| field(&out[i]) < NEAR_A_SHORE)
    {
        return;
    }
    let ([ax, az], _, _, [ex, ez]) = line_ends(from, node);
    for (i, p) in out.iter_mut().enumerate() {
        if field(p) >= 0.0 {
            continue;
        }
        let t = i as f64 / steps as f64;
        // From the middle of the edge above to the node, and on to the middle
        // of the edge below; a line that starts at its node has the second
        // half only.
        let (x, z) = match from {
            Some(_) if t < 0.5 => (ax + (node.x - ax) * 2.0 * t, az + (node.z - az) * 2.0 * t),
            Some(_) => (
                node.x + (ex - node.x) * (2.0 * t - 1.0),
                node.z + (ez - node.z) * (2.0 * t - 1.0),
            ),
            None => (ax + (ex - ax) * t, az + (ez - az) * t),
        };
        if env.land.sample(x, z).0 >= 0.0 {
            p.x = x;
            p.z = z;
        }
    }
}

/// The line of the river from `from` through `node` towards the node it runs to,
/// on map level `level`, as `steps + 1` points in `out`.
///
/// `from` is `None` for a node nothing runs into: the line then starts at the
/// node itself. `main` says whether `from` is the largest of the nodes running
/// in; the others keep their own area to the confluence.
#[allow(clippy::too_many_arguments)]
pub fn river_line<S: Steepness>(
    env: &LineEnv<S>,
    level: usize,
    from: Option<&MapNode>,
    node: &MapNode,
    main: bool,
    steps: usize,
    water: Option<LineWater>,
    out: &mut Vec<LinePoint>,
) {
    out.clear();
    let n = node;
    let ([ax, az], t0, t1, [ex, ez]) = line_ends(from, node);
    let (ka, aa, half) = match from {
        Some(u) => (u.mid, u.area, steps / 2),
        None => (n.key, n.area * 3 / 20, 0),
    };
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let (t2, t3) = (t * t, t * t * t);
        // The Hermite basis.
        let (a, b, c, d) = (
            2.0 * t3 - 3.0 * t2 + 1.0,
            t3 - 2.0 * t2 + t,
            3.0 * t2 - 2.0 * t3,
            t3 - t2,
        );
        let area = if from.is_none() || main {
            aa + ((n.area - aa) as f64 * t) as i64
        } else {
            aa
        };
        let (mut x, mut z) = (
            a * ax + b * t0.0 + c * ex + d * t1.0,
            a * az + b * t0.1 + c * ez + d * t1.1,
        );
        if level < 3 {
            // One smooth warp for all lines of a level: they bend together and
            // cannot cross.
            let amp = from.map_or(n.amp, |u| u.amp) as f64 * (1.0 - t) + n.amp as f64 * t;
            let (l, k) = (
                SPACING[level],
                amp * if n.flags & super::node::flag::END != 0 {
                    1.0 - t
                } else {
                    1.0
                },
            );
            let (s, u, v) = (env.seed + 400 + level as u64 * 4, x / l, z / l);
            let wx = 0.085 * gradient_noise(s, u * 2.0, v * 2.0)
                + 0.04 * gradient_noise(s + 1, u * 4.7, v * 4.7);
            let wz = 0.085 * gradient_noise(s + 2, u * 2.0, v * 2.0)
                + 0.04 * gradient_noise(s + 3, u * 4.7, v * 4.7);
            x += k * l * wx;
            z += k * l * wz;
        }
        let (q, w) = water.map_or((0, 0), |lw| lw.at(t));
        out.push(LinePoint {
            x,
            z,
            h: 0,
            s: 0,
            a: area,
            q,
            w,
        });
    }

    if level <= 1 && env.land.rules().field == Field::Arms {
        dry_course(env, from, node, steps, out);
    }

    // Heights: from the key where the line starts to the key where it ends,
    // spread in proportion to the cost of the climb along each piece.
    let mut part = |i0: usize, i1: usize, k0: i64, k1: i64| {
        if i1 <= i0 {
            return;
        }
        let (h0, h1, s0, s1) = (
            k0 >> KEY_SHIFT,
            k1 >> KEY_SHIFT,
            k0 & KEY_MASK,
            k1 & KEY_MASK,
        );
        let mut cum = vec![0.0; i1 - i0 + 1];
        let mut st = 1.0;
        for i in i0..i1 {
            let (p, q) = (out[i], out[i + 1]);
            let (mx, mz) = ((p.x + q.x) * 0.5, (p.z + q.z) * 0.5);
            if level <= 1 && (i - i0).is_multiple_of(4) {
                st = env
                    .steep
                    .steep(env.near, level, mx, mz, env.land.sample(mx, mz).0.max(0.0));
            }
            let l = ((p.x - q.x) * (p.x - q.x) + (p.z - q.z) * (p.z - q.z)).sqrt();
            cum[i - i0 + 1] = cum[i - i0] + l * st;
        }
        let tot = cum[i1 - i0];
        // On map levels 2 and 3 with rock the drop is spread in R, not in blocks:
        // a river drops more where it crosses hard rock. The ends are exact.
        let rock = env.steep.rock().filter(|_| level >= 2).map(|stack| {
            let (a, b) = (out[i0], out[i1]);
            let tm = env
                .steep
                .tilt(env.near, level, (a.x + b.x) * 0.5, (a.z + b.z) * 0.5)
                as i64;
            (stack, tm, stack.r(h0 - tm), stack.r(h1 - tm))
        });
        for i in i0..=i1 {
            let t = (i - i0) as f64 / (i1 - i0) as f64;
            let f = if tot > 0.0 { cum[i - i0] / tot } else { t };
            out[i].h = match rock {
                Some((stack, tm, r0, r1)) if i != i0 && i != i1 => {
                    // The fraction of the drop is taken in whole 1/256 blocks of R,
                    // the one rounding the plain line has: with every hardness 1
                    // the line is the plain one to the last unit.
                    let drop = ((r0 - r1) as f64 * f / 65536.0) as i64;
                    (tm + stack.rinv(r0 - (drop << 16))).min(h0).max(h1)
                }
                _ => h0 - ((h0 - h1) as f64 * f) as i64,
            };
            out[i].s = s0 - ((s0 - s1) as f64 * t) as i64;
        }
    };
    part(0, half, ka, n.key);
    part(half, steps, n.key, n.mid);
}
