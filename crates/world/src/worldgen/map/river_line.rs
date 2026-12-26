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
use super::land::LandSampler;
use super::node::{wet_state, MapNode, NodeWater, KEY_MASK, KEY_SHIFT};
use super::steepness::{Steepness, LIFTS_WITHIN};
use super::water::{QEND, QSTART};
use super::SPACING;

/// A point of a river line.
#[derive(Clone, Copy, Debug, Default)]
pub struct LinePoint {
    pub x: f64,
    pub z: f64,
    /// Height in 1/256 block.
    pub h: i64,
    /// How high of that a mountain's own form carries it
    /// ([`Steepness::lift`]), 1/256 block.
    pub lift: i32,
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
    /// The lakes the line may cross (those of the level and handed down to it): a
    /// line **falls only outside its lakes** (the river the climb drew stands at the
    /// lake's level inside it and leaves at its outlet, #353 decision 6, §12.28).
    /// Empty without lakes.
    pub lake_list: &'a [super::lakes::Lake],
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

/// **Where a line is** at fraction `t` of its way (0 the start, 1 the end): the Hermite
/// curve between its `ends` ([`line_ends`] of the same two nodes), warped on map levels 0
/// to 2. The place alone, which reads no land and no height: [`river_line`] draws its
/// points with it, and the query walks a river's lines down with it to find the lake they
/// run into (`Hydro::lake_ahead`), so both stand on the same points.
pub fn line_place(
    seed: u64,
    level: usize,
    from: Option<&MapNode>,
    n: &MapNode,
    ends: &LineEnds,
    t: f64,
) -> (f64, f64) {
    let ([ax, az], t0, t1, [ex, ez]) = *ends;
    let (t2, t3) = (t * t, t * t * t);
    // The Hermite basis.
    let (a, b, c, d) = (
        2.0 * t3 - 3.0 * t2 + 1.0,
        t3 - 2.0 * t2 + t,
        3.0 * t2 - 2.0 * t3,
        t3 - t2,
    );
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
        let (s, u, v) = (seed + 400 + level as u64 * 4, x / l, z / l);
        let wx = 0.085 * gradient_noise(s, u * 2.0, v * 2.0)
            + 0.04 * gradient_noise(s + 1, u * 4.7, v * 4.7);
        let wz = 0.085 * gradient_noise(s + 2, u * 2.0, v * 2.0)
            + 0.04 * gradient_noise(s + 3, u * 4.7, v * 4.7);
        x += k * l * wx;
        z += k * l * wz;
    }
    (x, z)
}

/// No two points of a line that goes round a mountain lie further apart than this, blocks: a
/// quarter of a node of map level 1, whose cells take their course from the line. A line of map
/// level 0 has a point in some 340 blocks, and what ran past the mountain's middle is drawn out
/// along half its foot, many kilometres: with those points alone it skipped cells, the river
/// ended before the gap, and all the land above it drained nowhere.
const APART_ROUND: f64 = SPACING[1] / 4.0;

/// The places between two of a line that lie further apart than [`APART_ROUND`], as many as it
/// takes, in their order: each `(t, place)`, half way along what is left between two others.
fn between(
    place: &dyn Fn(f64) -> (f64, f64),
    (t0, p0): (f64, (f64, f64)),
    (t1, p1): (f64, (f64, f64)),
    each: &mut dyn FnMut(f64, (f64, f64)),
) {
    let (dx, dz) = (p1.0 - p0.0, p1.1 - p0.1);
    // (A line straight at the middle turns off there in no length at all: 1e-9 of it is a
    // part of a block.)
    if dx * dx + dz * dz <= APART_ROUND * APART_ROUND || t1 - t0 < 1e-9 {
        return;
    }
    let t = 0.5 * (t0 + t1);
    let p = place(t);
    between(place, (t0, p0), (t, p), each);
    each(t, p);
    between(place, (t, p), (t1, p1), each);
}

/// The line of the river from `from` through `node` towards the node it runs to,
/// on map level `level`, as `steps + 1` points in `out`, and more where a line of map level 0
/// goes round a mountain ([`APART_ROUND`]).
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
    let (ka, aa, half) = match from {
        Some(u) => (u.mid, u.area, steps / 2),
        None => (n.key, n.area * 3 / 20, 0),
    };
    let ends = line_ends(from, node);
    let mut add = |t: f64, (x, z): (f64, f64)| {
        let area = if from.is_none() || main {
            aa + ((n.area - aa) as f64 * t) as i64
        } else {
            aa
        };
        let (q, w) = water.map_or((0, 0), |lw| lw.at(t));
        out.push(LinePoint {
            x,
            z,
            h: 0,
            lift: 0,
            s: 0,
            a: area,
            q,
            w,
        });
        out.len() - 1
    };
    let raw = |t: f64| line_place(env.seed, level, from, node, &ends, t);
    let round = |(x, z): (f64, f64)| env.steep.round_a_mountain(env.near, x, z);
    // The points at the end of the first half and at the end of the line.
    let (mut half_at, mut last) = (0, 0);
    let mut before = (0.0, (0.0, 0.0), false);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let mut at = raw(t);
        if level == 0 {
            let plain = at;
            at = round(plain);
            let pushed = at != plain;
            if i > 0 && (pushed || before.2) {
                between(
                    &|t| round(raw(t)),
                    (before.0, before.1),
                    (t, at),
                    &mut |t, at| {
                        add(t, at);
                    },
                );
            }
            before = (t, at, pushed);
        }
        last = add(t, at);
        if i == half {
            half_at = last;
        }
    }

    // How high a mountain's form carries each point, 1/256 block; empty where nothing does.
    let middle = out[out.len() / 2];
    let long = out.iter().fold(0.0f64, |far, p| {
        far.max((p.x - middle.x).abs() + (p.z - middle.z).abs())
            .min(LIFTS_WITHIN)
    });
    let lift: Vec<i64> = if level > 0 && env.steep.lifts_within(env.near, middle.x, middle.z, long)
    {
        let at = |p: &LinePoint| (env.steep.lift(env.near, level, p.x, p.z) * 256.0).floor();
        out.iter().map(|p| at(p) as i64).collect()
    } else {
        Vec::new()
    };
    for (p, &l) in out.iter_mut().zip(&lift) {
        p.lift = l as i32;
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
            // A stretch inside a lake costs nothing: the line does not fall there.
            let inside = env.lake_list.iter().any(|k| k.sdf(mx, mz) < 0.0);
            cum[i - i0 + 1] = cum[i - i0] + if inside { 0.0 } else { l * st };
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
            // On a mountain a river falls as the form does: both ends are carried to the
            // place, and what is left of the drop is spread.
            let carried = |k: usize, h: i64| lift.get(i).map_or(h, |l| h - lift[k] + l);
            let (g0, g1) = (carried(i0, h0), carried(i1, h1));
            out[i].h = match rock {
                Some((stack, tm, r0, r1)) if i != i0 && i != i1 => {
                    // The fraction of the drop is taken in whole 1/256 blocks of R,
                    // the one rounding the plain line has: with every hardness 1
                    // the line is the plain one to the last unit.
                    let (r0, r1) = if lift.is_empty() {
                        (r0, r1)
                    } else {
                        (stack.r(g0 - tm), stack.r(g1 - tm))
                    };
                    let drop = ((r0 - r1) as f64 * f / 65536.0) as i64;
                    (tm + stack.rinv(r0 - (drop << 16))).min(h0).max(h1)
                }
                _ => g0 - ((g0 - g1) as f64 * f) as i64,
            };
            if !lift.is_empty() {
                // It never runs up over a ridge: it cuts through, and ends where it ends.
                let above = if i > i0 { out[i - 1].h } else { h0 };
                out[i].h = out[i].h.min(above).max(h1);
            }
            out[i].s = s0 - ((s0 - s1) as f64 * t) as i64;
        }
    };
    part(0, half_at, ka, n.key);
    part(half_at, last, n.key, n.mid);
}
