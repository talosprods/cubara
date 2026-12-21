//! The rivers as a query (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353):
//! which river lines run near a place, with the bed and the water at every
//! point.
//!
//! **There is one line.** A piece returned here is a line the maps already
//! drew: the finer maps climb from it ([`river_line`](map::river_line)), and
//! this module draws it again from the sparse list every region keeps
//! ([`RiverList`]) with the very same function, so the query returns the points
//! the maps' own rivers have (§12.3, item 2). A line runs from the middle of the
//! edge into a node to the middle of the edge out of it: node to node was the
//! open question of decision 5, and the answer is middle to middle.
//!
//! **One map level answers a question** (the lead's decision, replacing "four
//! sizes, one per map level" of the issue): the level whose ground is drawn at the
//! footprint asked for, [`lod_level`] of `q`. A river is one line; every finer
//! level climbs from its parent's lines and takes the parent's water there, so the
//! finest level holds every river, trunks too, and the coarser levels hold the same
//! river again up to some hundreds of blocks beside it.
//!
//! **Pure.** A piece is a function of `(seed, map level, node, arm)`: the
//! answer does not depend on the place it was asked from, the order regions were
//! made in or the cache, and the pieces come in a fixed order (map level, region,
//! node, arm).
//!
//! **Decision 12:** water that stands less than one block above the sea is
//! drawn at the sea's level (the climb cuts a river near its mouth to the height
//! of the cell next to the sea, and two regions can disagree by less than a block
//! about it; both then say the same).
//!
//! What is not here: lakes and basin levels (the second part of #353), the
//! surface's steps and the waterfalls' records, and the flow direction (a
//! piece's own tangent), which #354 and #347 make from the bed and the points.

use std::sync::Arc;

use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::ground::Made;
use crate::worldgen::map::land::{LandSampler, NearSeas};
use crate::worldgen::map::maps::{lod_level, Maps};
use crate::worldgen::map::node::{flag, wet_state, MapNode, NodeWater, DX, DZ};
use crate::worldgen::map::river_line::{line_mode, river_line, LineEnv, LinePoint, LineWater};
use crate::worldgen::map::rivers::{RiverList, RiverNode};
use crate::worldgen::map::seeds::LINE_STEPS;
use crate::worldgen::map::steepness::Steepness;
use crate::worldgen::map::{REGION_NODES, SPACING};

pub use crate::worldgen::map::rivers::{dry_half_width, river_width, wet_width};

/// How far a node's box (and so every line through the node) reaches from the
/// node's own position, in spacings of its map level. The nodes of a line lie at
/// most 1.72 spacings apart (orthogonal, with jitter 0.36) or 2.43 (diagonal), a
/// line starts in the middle of its edge and runs to the middle of the next,
/// bends by at most 0.31, the warp adds 0.28, and the channel and a block add a
/// little: under 2. Three leaves room, and `a_nodes_box_holds_every_line...`
/// checks it on every node it draws. Chosen, not derived.
pub const REACH: f64 = 3.0;

/// The height under which a river is drawn at sea level, 1/256 block (decision 12).
const SEA_SNAP: i64 = 256;

/// The height a river's bed is drawn at, 1/256 block above the sea, from the
/// height the climb gave it: decision 12 draws water that stands less than one
/// block above the sea at the sea's level, so that two regions that disagree by a
/// fraction of a block about it (the climb cuts a river to the height of the cell
/// next to the sea) say the same.
pub fn bed_height(h: i64) -> i32 {
    if h < SEA_SNAP {
        0
    } else {
        h as i32
    }
}

/// One point of a piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PiecePoint {
    pub x: f64,
    pub z: f64,
    /// The bed's height above the sea in 1/256 block (never negative; under one
    /// block it is 0, decision 12).
    pub bed: i32,
    /// The water at the point ([`wet_state::WET`]: its amount; else 0) and its
    /// state.
    pub q: i64,
    pub state: u8,
    /// Half the width of the channel in blocks: a wet river's from its water, a
    /// dry bed's from the area it drains.
    pub half_width: f32,
}

/// A river line: a run of points of one map level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The map level of the river (0 trunk rivers to 3 streams).
    pub level: u8,
    /// The node it runs through, in node indices of its map level, and the
    /// direction of the arm it comes along (8 for a river that starts at the
    /// node).
    pub gx: i64,
    pub gz: i64,
    pub arm: u8,
    first: u32,
    len: u32,
}

/// What a query returns: the pieces and their points, in one buffer each so a
/// caller that keeps a `Near` allocates nothing once it has grown.
#[derive(Default)]
pub struct Near {
    points: Vec<PiecePoint>,
    pieces: Vec<Piece>,
    jobs: Vec<Job>,
    order: Vec<usize>,
    line: Vec<LinePoint>,
    held: Vec<(RegionKey, Arc<Made>)>,
    /// The lines drawn for the nodes asked about lately (see [`MemoNode`]).
    memo: Vec<MemoNode>,
    /// Which maps `held` and `memo` are of. A `Weak` keeps the allocation, so the
    /// address of other maps made later can never be the same one (a bare address
    /// could come back after the maps were dropped).
    owner: std::sync::Weak<Maps>,
}

/// How many nodes' lines a [`Near`] remembers. Chosen, not derived: a walk along
/// a river asks the same few nodes again and again.
const MEMO_NODES: usize = 96;

/// One line of a node, drawn and cut to the part that carries water.
struct MemoLine {
    arm: u8,
    first: u32,
    len: u32,
    /// The widest the channel is, blocks.
    widest: f64,
    /// `[min x, min z, max x, max z]` of its points, widened by their half widths.
    bbox: [f64; 4],
}

/// What a [`Near`] keeps of a node it has drawn: its lines as the query returns
/// them. It is the caller's own scratch, not a cache shared between callers
/// (Rule 2): the same answer comes whether it is there or not.
struct MemoNode {
    key: (u8, i64, i64),
    lines: Vec<MemoLine>,
    points: Vec<PiecePoint>,
}

impl PartialEq for Near {
    fn eq(&self, o: &Self) -> bool {
        self.points == o.points && self.pieces == o.pieces
    }
}

impl std::fmt::Debug for Near {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Near {{ {} pieces, {} points }}",
            self.pieces.len(),
            self.points.len()
        )
    }
}

impl Near {
    pub fn clear(&mut self) {
        self.points.clear();
        self.pieces.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    /// The pieces with their points, in the fixed order.
    pub fn pieces(&self) -> impl Iterator<Item = (&Piece, &[PiecePoint])> + '_ {
        self.pieces.iter().map(|p| {
            (
                p,
                &self.points[p.first as usize..(p.first + p.len) as usize],
            )
        })
    }
}

/// A line to draw: the nodes as the line reads them and how the water runs.
struct Job {
    /// The entry of [`Near::memo`] it fills.
    entry: usize,
    level: usize,
    arm: u8,
    from: Option<MapNode>,
    node: MapNode,
    main: bool,
    water: LineWater,
}

/// The query over the maps of one seed.
#[derive(Clone)]
pub struct Hydro {
    maps: Arc<Maps>,
}

impl Hydro {
    pub fn new(maps: Arc<Maps>) -> Self {
        Self { maps }
    }

    pub fn maps(&self) -> &Arc<Maps> {
        &self.maps
    }

    /// Every river line that comes within `radius` blocks of `(x, z)`, of map
    /// level 3 (the level the ground has at the voxels' footprint; see
    /// [`near_into`](Self::near_into)).
    pub fn near(&self, x: f64, z: f64, radius: f64) -> Near {
        let mut out = Near::default();
        self.near_into(x, z, radius, 0, &mut out);
        out
    }

    /// [`near`](Self::near) for a footprint of `q` blocks (a far quad's width):
    /// the lines of the one map level whose ground is drawn there
    /// ([`lod_level`]), without the channels under `q / 32` across.
    pub fn near_lod(&self, x: f64, z: f64, radius: f64, q: i32) -> Near {
        let mut out = Near::default();
        self.near_into(x, z, radius, q, &mut out);
        out
    }

    /// [`near_lod`](Self::near_lod) into `out`, which is cleared first (`q` 0
    /// leaves nothing out). A `Near` that is kept between calls remembers the
    /// regions and the lines it has met, so a walk along a river costs a scan and
    /// a copy.
    pub fn near_into(&self, x: f64, z: f64, radius: f64, q: i32, out: &mut Near) {
        self.collect(
            [x - radius, z - radius],
            [x + radius, z + radius],
            Some(([x, z], radius)),
            (lod_level(q), q as f64 / 32.0),
            out,
        );
    }

    /// Every river line that touches the rectangle `[min, max]` (blocks), as a
    /// tile of a chunk or a node asks, into `out` (cleared first).
    pub fn near_area(&self, min: [f64; 2], max: [f64; 2], q: i32, out: &mut Near) {
        self.collect(min, max, None, (lod_level(q), q as f64 / 32.0), out);
    }

    /// Every river line of map level `level` that touches the rectangle `[min,
    /// max]` (blocks), however narrow, into `out` (cleared first): what a canyon
    /// reads of the network it is made from (§12.21), where a far quad's
    /// footprint has nothing to say.
    pub fn near_area_of_level(&self, min: [f64; 2], max: [f64; 2], level: usize, out: &mut Near) {
        self.collect(min, max, None, (level, 0.0), out);
    }

    /// How far the nearest wet river line of map level 3 (the finest, which holds
    /// every river) is from `(x, z)`, in blocks, if one lies within `limit`: the
    /// distance to the line's middle, so 0 on the line. Looks in rings of growing
    /// radius, so a near river costs a near query.
    pub fn nearest_river(&self, x: f64, z: f64, limit: f64, out: &mut Near) -> Option<f64> {
        let mut radius = 128.0f64;
        loop {
            radius = radius.min(limit);
            self.collect(
                [x - radius, z - radius],
                [x + radius, z + radius],
                Some(([x, z], radius)),
                (3, 0.0),
                out,
            );
            let best = out
                .pieces()
                .flat_map(|(_, pts)| pts.windows(2))
                .filter(|w| w[0].state == wet_state::WET && w[1].state == wet_state::WET)
                .map(|w| segment_distance([x, z], [w[0].x, w[0].z], [w[1].x, w[1].z]))
                .fold(f64::MAX, f64::min);
            if best <= radius {
                return Some(best);
            }
            if radius >= limit {
                return None;
            }
            radius *= 4.0;
        }
    }

    fn held(&self, out: &mut Near, key: RegionKey) -> Arc<Made> {
        if let Some((_, m)) = out.held.iter().find(|(k, _)| *k == key) {
            return m.clone();
        }
        let m = self.maps.made(key);
        out.held.push((key, m.clone()));
        m
    }

    /// The node at node indices `(gx, gz)` of `level`, as a river line needs it:
    /// first in `home` (the list of the region of the node whose arm it is, where
    /// the guest of a river's start is kept), else in the list of its own region.
    fn lookup(
        &self,
        out: &mut Near,
        level: usize,
        (hx, hz): (i64, i64),
        home: &RiverList,
        (gx, gz): (i64, i64),
    ) -> Option<(RiverNode, (f64, f64))> {
        let r = REGION_NODES as i64;
        let rsz = r as f64 * SPACING[level];
        if let Some(n) = home.get((gx - hx * r) as i16, (gz - hz * r) as i16) {
            return Some((*n, (hx as f64 * rsz, hz as f64 * rsz)));
        }
        let (rx, rz) = (gx.div_euclid(r), gz.div_euclid(r));
        if (rx, rz) == (hx, hz) {
            return None;
        }
        let made = self.held(out, RegionKey::new(level, rx, rz));
        made.water
            .get((gx - rx * r) as i16, (gz - rz * r) as i16)
            .filter(|n| n.state != wet_state::NEVER)
            .map(|n| (*n, (rx as f64 * rsz, rz as f64 * rsz)))
    }

    fn collect(
        &self,
        min: [f64; 2],
        max: [f64; 2],
        around: Option<([f64; 2], f64)>,
        (level, thin): (usize, f64),
        out: &mut Near,
    ) {
        out.clear();
        out.jobs.clear();
        out.order.clear();
        let mine = std::sync::Weak::ptr_eq(&out.owner, &Arc::downgrade(&self.maps));
        if !mine || out.held.len() > 48 {
            out.held.clear();
        }
        if !mine || out.memo.len() > MEMO_NODES {
            out.memo.clear();
        }
        if !mine {
            out.owner = Arc::downgrade(&self.maps);
        }
        let r = REGION_NODES as i64;
        // 1. The nodes whose boxes reach the area, in the fixed order. A node the
        //    scratch has not drawn gets its lines made as jobs.
        // One map level answers (decision of the lead, replacing the issue's "four
        // sizes"): the one whose ground is drawn at this footprint. Every finer
        // level climbs from its parent's lines and takes the parent's water, so
        // the finest level already holds every river, and the coarser ones hold
        // it again some hundreds of blocks beside it.
        {
            let sp = SPACING[level];
            let rsz = r as f64 * sp;
            // The nodes whose boxes can reach the area lie within `REACH` spacings.
            let pad = REACH * sp;
            let (lo, hi) = ([min[0] - pad, min[1] - pad], [max[0] + pad, max[1] + pad]);
            let (rx0, rx1) = ((lo[0] / rsz).floor() as i64, (hi[0] / rsz).floor() as i64);
            let (rz0, rz1) = ((lo[1] / rsz).floor() as i64, (hi[1] / rsz).floor() as i64);
            for rz in rz0..=rz1 {
                for rx in rx0..=rx1 {
                    let made = self.held(out, RegionKey::new(level, rx, rz));
                    let list = &made.water;
                    if list.nodes.is_empty() {
                        continue;
                    }
                    let (ox, oz) = (rx as f64 * rsz, rz as f64 * rsz);
                    // The node's row is the cell its position is in.
                    let row0 = ((lo[1] / sp).floor() as i64 - rz * r - 1).clamp(-2, r + 2) as i16;
                    let row1 = (hi[1] / sp).floor() as i64 - rz * r + 1;
                    let first = list.nodes.partition_point(|n| n.iz < row0);
                    for n in &list.nodes[first..] {
                        if n.iz as i64 > row1 {
                            break;
                        }
                        let b = &n.bbox;
                        if n.state == wet_state::NEVER
                            || ox + b[0] as f64 > max[0]
                            || ox + b[2] as f64 <= min[0]
                            || oz + b[1] as f64 > max[1]
                            || oz + b[3] as f64 <= min[1]
                        {
                            continue;
                        }
                        let key = (level as u8, rx * r + n.ix as i64, rz * r + n.iz as i64);
                        let entry = match out.memo.iter().position(|m| m.key == key) {
                            Some(e) => e,
                            None => {
                                out.memo.push(MemoNode {
                                    key,
                                    lines: Vec::new(),
                                    points: Vec::new(),
                                });
                                let e = out.memo.len() - 1;
                                self.jobs_of(out, e, level, (rx, rz), list, n, (ox, oz));
                                e
                            }
                        };
                        out.order.push(entry);
                    }
                }
            }
        }
        // 2. Draw the lines of the new nodes, on the land round the area.
        if !out.jobs.is_empty() {
            let jobs = std::mem::take(&mut out.jobs);
            // A node found lies within `REACH` spacings of the area, and its lines
            // within `REACH` of the node.
            let far = 2.0 * REACH * jobs.iter().map(|j| SPACING[j.level]).fold(0.0, f64::max);
            let (lo, hi) = (
                [(min[0] - far) as i32, (min[1] - far) as i32],
                [(max[0] + far) as i32, (max[1] + far) as i32],
            );
            let seas = NearSeas::over(lo, hi);
            let sampler = LandSampler::new(self.maps.land(), &seas);
            let steep = self.maps.steepness();
            let steep_near = steep.near([lo[0] as f64, lo[1] as f64], [hi[0] as f64, hi[1] as f64]);
            let env = LineEnv {
                seed: self.maps.seed(),
                land: &sampler,
                steep,
                near: &steep_near,
                water: None,
            };
            for j in &jobs {
                river_line(
                    &env,
                    j.level,
                    j.from.as_ref(),
                    &j.node,
                    j.main,
                    LINE_STEPS,
                    Some(j.water),
                    &mut out.line,
                );
                Self::remember(out, j);
            }
            out.jobs = jobs;
            out.jobs.clear();
        }
        // 3. The pieces: every line of those nodes that the area and the footprint
        //    ask for.
        for k in 0..out.order.len() {
            let e = out.order[k];
            for l in 0..out.memo[e].lines.len() {
                let (m, line) = (&out.memo[e], &out.memo[e].lines[l]);
                let pts = &m.points[line.first as usize..(line.first + line.len) as usize];
                let b = &line.bbox;
                let seen = b[0] <= max[0] && b[2] >= min[0] && b[1] <= max[1] && b[3] >= min[1];
                if !seen || line.widest < thin {
                    continue;
                }
                if let Some((c, r)) = around {
                    let near = pts.windows(2).any(|w| {
                        let d = segment_distance(c, [w[0].x, w[0].z], [w[1].x, w[1].z]);
                        d - w[0].half_width.max(w[1].half_width) as f64 <= r
                    });
                    if !near {
                        continue;
                    }
                }
                let first = out.points.len() as u32;
                out.points.extend_from_slice(pts);
                out.pieces.push(Piece {
                    level: m.key.0,
                    gx: m.key.1,
                    gz: m.key.2,
                    arm: line.arm,
                    first,
                    len: line.len,
                });
            }
        }
    }

    /// Keep the line just drawn (in `out.line`) with the node it belongs to: cut
    /// to the part that carries water, with the bed as decision 12 says.
    fn remember(out: &mut Near, j: &Job) {
        let pts = &out.line;
        let first = pts.iter().position(|p| p.w != wet_state::NEVER);
        let last = pts.iter().rposition(|p| p.w != wet_state::NEVER);
        let (Some(a), Some(b)) = (first, last) else {
            return;
        };
        let m = &mut out.memo[j.entry];
        let start = m.points.len();
        let (mut widest, mut bbox) = (0.0f64, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
        for p in &pts[a..=b] {
            let hw = match p.w {
                wet_state::WET => 0.5 * wet_width(p.q),
                wet_state::DRY => dry_half_width(p.a),
                _ => 0.0,
            };
            widest = widest.max(2.0 * hw);
            bbox = [
                bbox[0].min(p.x - hw),
                bbox[1].min(p.z - hw),
                bbox[2].max(p.x + hw),
                bbox[3].max(p.z + hw),
            ];
            m.points.push(PiecePoint {
                x: p.x,
                z: p.z,
                bed: bed_height(p.h),
                q: p.q,
                state: p.w,
                half_width: hw as f32,
            });
        }
        m.lines.push(MemoLine {
            arm: j.arm,
            first: start as u32,
            len: (m.points.len() - start) as u32,
            widest,
            bbox,
        });
    }

    /// The lines through node `n`: one for every arm that carries water (or a
    /// dry bed, or is the start of this river), or one from the node itself if
    /// nothing runs into it.
    #[allow(clippy::too_many_arguments)]
    fn jobs_of(
        &self,
        out: &mut Near,
        entry: usize,
        level: usize,
        (rx, rz): (i64, i64),
        list: &RiverList,
        n: &RiverNode,
        (ox, oz): (f64, f64),
    ) {
        let r = REGION_NODES as i64;
        let (gx, gz) = (rx * r + n.ix as i64, rz * r + n.iz as i64);
        let node_water = NodeWater {
            q: n.q,
            state: n.state,
        };
        let node = n.map_node(ox, oz);
        if n.main_dir >= 8 {
            // Nothing runs into the node: its river starts here.
            out.jobs.push(Job {
                entry,
                level,
                arm: 8,
                from: None,
                node,
                main: true,
                water: LineWater {
                    from: None,
                    node: node_water,
                    mode: line_mode(true, true, false, false),
                },
            });
            return;
        }
        // The arms: which run into the node, and which carries the most water.
        let mut arms: [Option<(RiverNode, (f64, f64))>; 8] = [None; 8];
        let (mut wettest, mut wettest_q) = (8u8, 0i64);
        for d in 0..8u8 {
            let at = (gx + DX[d as usize], gz + DZ[d as usize]);
            if let Some((u, corner)) = self.lookup(out, level, (rx, rz), list, at) {
                if u.down == (d + 4) & 7 && u.flags & (flag::END | flag::SEA | flag::BAD) == 0 {
                    if u.state == wet_state::WET && (wettest == 8 || u.q > wettest_q) {
                        (wettest, wettest_q) = (d, u.q);
                    }
                    arms[d as usize] = Some((u, corner));
                }
            }
        }
        for d in 0..8u8 {
            let Some((u, (ux, uz))) = arms[d as usize] else {
                continue;
            };
            out.jobs.push(Job {
                entry,
                level,
                arm: d,
                from: Some(u.map_node(ux, uz)),
                node,
                main: d == n.main_dir,
                water: LineWater {
                    from: Some(NodeWater {
                        q: u.q,
                        state: u.state,
                    }),
                    node: node_water,
                    mode: line_mode(false, d == n.main_dir, wettest != 8, d == wettest),
                },
            });
        }
    }
}

/// The distance from `c` to the segment `a b`.
pub fn segment_distance(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 0.0 {
        (((c[0] - a[0]) * dx + (c[1] - a[1]) * dz) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (px, pz) = (a[0] + t * dx - c[0], a[1] + t * dz - c[1]);
    (px * px + pz * pz).sqrt()
}

#[cfg(test)]
mod tests;
