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
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::node::{flag, wet_state, MapNode, NodeWater, DX, DZ};
use crate::worldgen::map::river_line::{line_mode, river_line, LineEnv, LinePoint, LineWater};
use crate::worldgen::map::rivers::{RiverList, RiverNode};
use crate::worldgen::map::seeds::LINE_STEPS;
use crate::worldgen::map::steepness::Steepness;
use crate::worldgen::map::{LEVELS, REGION_NODES, SPACING};

/// Cells of 32 x 32 blocks to a square kilometre.
const KM2: f64 = 976.5625;

/// A river's width in blocks from the square kilometres of water that drain
/// through it (the prototype's `river_w`; decision 4 of the issue says the width
/// follows from the water).
pub fn river_width(km2: f64) -> f64 {
    1.0 + 0.55 * km2.sqrt()
}

/// How wide a wet river is where `q` water runs (the prototype's `q / KM2 * 2`).
pub fn wet_width(q: i64) -> f64 {
    river_width(q as f64 / KM2 * 2.0)
}

/// Half the width of a dry bed that drains `area` cells.
/// PROVISIONAL: the prototype's number, a look decision (#354).
pub fn dry_half_width(area: i64) -> f64 {
    (0.3 * river_width(area as f64 / KM2)).min(14.0)
}

/// The height under which a river is drawn at sea level, 1/256 block.
const SEA_SNAP: i64 = 256;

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
    line: Vec<LinePoint>,
    held: Vec<(RegionKey, Arc<Made>)>,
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
        self.pieces
            .iter()
            .map(|p| (p, &self.points[p.first as usize..(p.first + p.len) as usize]))
    }
}

/// A line to draw: the nodes as the line reads them and how the water runs.
struct Job {
    level: usize,
    gx: i64,
    gz: i64,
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

    /// Every river line that comes within `radius` blocks of `(x, z)`.
    pub fn near(&self, x: f64, z: f64, radius: f64) -> Near {
        let mut out = Near::default();
        self.near_into(x, z, radius, 0, &mut out);
        out
    }

    /// [`near`](Self::near) without the channels too narrow to see at a footprint
    /// of `q` blocks (a far quad's width): those under `q / 32` across.
    pub fn near_lod(&self, x: f64, z: f64, radius: f64, q: i32) -> Near {
        let mut out = Near::default();
        self.near_into(x, z, radius, q, &mut out);
        out
    }

    /// [`near_lod`](Self::near_lod) into `out`, which is cleared first (`q` 0
    /// leaves nothing out).
    pub fn near_into(&self, x: f64, z: f64, radius: f64, q: i32, out: &mut Near) {
        self.collect(
            [x - radius, z - radius],
            [x + radius, z + radius],
            Some(([x, z], radius)),
            q,
            out,
        );
    }

    /// Every river line that touches the rectangle `[min, max]` (blocks), as a
    /// tile of a chunk or a node asks, into `out` (cleared first).
    pub fn near_area(&self, min: [f64; 2], max: [f64; 2], q: i32, out: &mut Near) {
        self.collect(min, max, None, q, out);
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
        q: i32,
        out: &mut Near,
    ) {
        out.clear();
        out.jobs.clear();
        let thin = q as f64 / 32.0;
        let r = REGION_NODES as i64;
        for level in 0..LEVELS {
            let sp = SPACING[level];
            let rsz = r as f64 * sp;
            // A line lies within two spacings of its node.
            let pad = 2.0 * sp;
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
                    let first = list.nodes.partition_point(|n| n.iz < row0);
                    for n in &list.nodes[first..] {
                        let (nx, nz) = (ox + n.x as f64 / 256.0, oz + n.z as f64 / 256.0);
                        if n.iz as i64 > (hi[1] / sp).floor() as i64 - rz * r + 1 {
                            break;
                        }
                        if n.state == wet_state::NEVER
                            || nz < lo[1]
                            || nx < lo[0]
                            || nx > hi[0]
                        {
                            continue;
                        }
                        self.jobs_of(out, level, (rx, rz), list, n, (ox, oz), thin);
                    }
                }
            }
        }
        if out.jobs.is_empty() {
            return;
        }
        // The land the lines are drawn on: remembered over the area they lie in.
        let jobs = std::mem::take(&mut out.jobs);
        let widest = jobs.iter().map(|j| SPACING[j.level]).fold(0.0, f64::max);
        let (lo, hi) = (
            [(min[0] - 2.0 * widest) as i32, (min[1] - 2.0 * widest) as i32],
            [(max[0] + 2.0 * widest) as i32, (max[1] + 2.0 * widest) as i32],
        );
        let seas = NearSeas::over(lo, hi);
        let sampler = LandSampler::new(self.maps.land(), &seas);
        let steep = self.maps.steepness();
        let steep_near = steep.near(
            [lo[0] as f64, lo[1] as f64],
            [hi[0] as f64, hi[1] as f64],
        );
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
            self.push_piece(out, j, min, max, around, thin);
        }
        out.jobs = jobs;
        out.jobs.clear();
    }

    /// The lines through node `n`: one for every arm that carries water (or a
    /// dry bed, or is the start of this river), or one from the node itself if
    /// nothing runs into it.
    #[allow(clippy::too_many_arguments)]
    fn jobs_of(
        &self,
        out: &mut Near,
        level: usize,
        (rx, rz): (i64, i64),
        list: &RiverList,
        n: &RiverNode,
        (ox, oz): (f64, f64),
        thin: f64,
    ) {
        let r = REGION_NODES as i64;
        let (gx, gz) = (rx * r + n.ix as i64, rz * r + n.iz as i64);
        let node_water = NodeWater {
            q: n.q,
            state: n.state,
        };
        let node = n.map_node(ox, oz);
        let source = n.main_dir >= 8;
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
        let wide = |a: i64| {
            // Could any point of the line be as wide as `thin`? (Only wet water
            // can be bounded; a dry bed is always drawn.)
            thin <= 0.0 || wet_width(a) >= thin
        };
        if source {
            if n.state == wet_state::WET && !wide(n.q) {
                return;
            }
            out.jobs.push(Job {
                level,
                gx,
                gz,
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
        for d in 0..8u8 {
            let Some((u, (ux, uz))) = arms[d as usize] else {
                continue;
            };
            if n.state == wet_state::WET && u.state != wet_state::DRY && !wide(n.q.max(u.q)) {
                continue;
            }
            out.jobs.push(Job {
                level,
                gx,
                gz,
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

    fn push_piece(
        &self,
        out: &mut Near,
        j: &Job,
        min: [f64; 2],
        max: [f64; 2],
        around: Option<([f64; 2], f64)>,
        thin: f64,
    ) {
        let pts = &out.line;
        let first = pts.iter().position(|p| p.w != wet_state::NEVER);
        let last = pts.iter().rposition(|p| p.w != wet_state::NEVER);
        let (Some(a), Some(b)) = (first, last) else {
            return;
        };
        let start = out.points.len();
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
            out.points.push(PiecePoint {
                x: p.x,
                z: p.z,
                bed: if p.h < SEA_SNAP { 0 } else { p.h as i32 },
                q: p.q,
                state: p.w,
                half_width: hw as f32,
            });
        }
        let seen = bbox[0] <= max[0] && bbox[2] >= min[0] && bbox[1] <= max[1] && bbox[3] >= min[1];
        let near = around.is_none_or(|(c, r)| {
            out.points[start..].windows(2).any(|w| {
                let d = segment_distance(c, [w[0].x, w[0].z], [w[1].x, w[1].z]);
                d - w[0].half_width.max(w[1].half_width) as f64 <= r
            })
        });
        if !seen || !near || widest < thin {
            out.points.truncate(start);
            return;
        }
        out.pieces.push(Piece {
            level: j.level as u8,
            gx: j.gx,
            gz: j.gz,
            arm: j.arm,
            first: start as u32,
            len: (out.points.len() - start) as u32,
        });
    }
}

/// The distance from `c` to the segment `a b`.
fn segment_distance(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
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
