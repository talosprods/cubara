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

use crate::worldgen::map::basin::Basin;
use crate::worldgen::map::cache::RegionKey;
use crate::worldgen::map::ground::Made;
use crate::worldgen::map::lakes::{Lake, LAKE_LIFT_REACH, LAKE_REACH};
use crate::worldgen::map::land::{LandSampler, NearSeas};
use crate::worldgen::map::maps::{lod_level, Maps};
use crate::worldgen::map::node::{flag, wet_state, MapNode, NodeWater, DX, DZ};
use crate::worldgen::map::river_line::{
    line_box, line_ends, line_mode, line_place, river_line, LineEnv, LinePoint, LineWater, WARP,
};
use crate::worldgen::map::rivers::{RiverList, RiverNode};
use crate::worldgen::map::seeds::LINE_STEPS;
use crate::worldgen::map::steepness::Steepness;
use crate::worldgen::map::{REGION_NODES, SPACING};

pub use crate::worldgen::map::rivers::{dry_half_width, river_width, wet_width, KM2};

/// How far a node's box (and so every line through the node) reaches from the
/// node's own position, in spacings of its map level. The nodes of a line lie at
/// most 1.72 spacings apart (orthogonal, with jitter 0.36) or 2.43 (diagonal), a
/// line starts in the middle of its edge and runs to the middle of the next,
/// bends by at most 0.31, the warp adds 0.28, and the channel and a block add a
/// little: under 2. Three leaves room, and `a_nodes_box_holds_every_line...`
/// checks it on every node it draws. Chosen, not derived.
pub const REACH: f64 = 3.0;

/// **How far a lake can stand over the bed of the river that runs into it**, 1/256 block:
/// where a line looks for the lake its river runs into ([`Hydro::lake_ahead`], §12.30), it
/// stops looking once the river has fallen this far below the line's own lowest bed, since
/// no lake further down stands over the line then. Chosen with room, not derived: the
/// deepest a bed lies under the lake it enters is 9.4 blocks over the lakes looked at, and
/// `a_lake_past_the_walk_stands_under_a_block_over_a_lines_bed` looks four times as deep.
pub const LAKE_DIP: i32 = 16 * 256;

/// **How many nodes down its river a line looks at most** for the lake it runs into: the
/// bound of what a line can cost on flat land, where the river does not fall
/// ([`LAKE_DIP`] ends the walk everywhere else). It is not the rule, which has no distance
/// in it. Chosen, not derived: with 8 nodes 11 of 557 small lakes kept a joint that steps
/// by more than a block, with 16 nodes 4, with 32 and with 64 none. The same test
/// measures what it leaves (flat land where a river lies a fraction of a block under its
/// lake for more than 32 nodes: a step of under a block where the walk ends).
pub const LAKE_WALK: usize = 32;

/// **How many lines up its river a line looks at most** for the lake that still holds it
/// ([`Hydro::hold_out`], §12.31): a river that leaves a lake over a lobe of its outline is
/// held at the lake's level until its own bed is at or under the water, and that can last
/// over several lines. The bound of what a line can cost, not the rule, which has no
/// distance in it. Chosen, not derived: of 40 holds at 205,957 river nodes round lakes the
/// lake was left 1 line up at 26, 2 at 8, 3 or 4 at 5, 5 to 8 at 1 and further up at none
/// (`the_holds_past_the_walk_measured`); with 4 lines the lake of #609 kept a step of 3.05
/// blocks where the walk ended, with 8 none. A line whose hold comes from further up than
/// this starts at its own bed: a step up there.
pub const HOLD_WALK: usize = 8;

/// How many steps down a river a [`Near`] remembers ([`Step`]). Chosen, not derived.
const MEMO_STEPS: usize = 8192;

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

/// The height of a lake's water, 1/256 block above the sea, if it has any: the
/// lake's height with decision 12 applied as for a river's bed, so that a river
/// that ends at the shore and the lake say the same height. A dry lake has none.
pub fn lake_top(l: &Lake) -> Option<i32> {
    (!l.dry).then(|| bed_height(l.h))
}

/// The ground at `(x, z)` if it is inside the lake's outline, in blocks above the
/// sea: one rule for every caller (#354 decision 6, the prototype's). A lake that
/// holds water has its ground below the water, `0.12` per block from the shore, at
/// most 40 and half a block more; a dry lake is a flat of bare ground at the lake's
/// height. Outside the outline the lake says nothing (`None`).
pub fn lake_ground(l: &Lake, x: f64, z: f64) -> Option<f64> {
    let d = -l.sdf(x, z);
    if d <= 0.0 {
        return None;
    }
    let top = bed_height(l.h) as f64 / 256.0;
    Some(if l.dry {
        top
    } else {
        top - lake_floor_depth(d)
    })
}

/// **The lake that holds `(x, z)`** among `lakes`: where lakes overlap the one with the
/// highest water wins, a tie the lower id. One rule for the column, the coarse cell
/// and the end of a river's line (review of #575, point 8): each used to take another
/// (the last, the highest, the first found).
pub fn lake_over<'a>(
    lakes: impl IntoIterator<Item = &'a Lake>,
    x: f64,
    z: f64,
) -> Option<&'a Lake> {
    lakes
        .into_iter()
        .filter(|l| l.sdf(x, z) < 0.0)
        .max_by(|a, b| bed_height(a.h).cmp(&bed_height(b.h)).then(b.id.cmp(&a.id)))
}

/// How far below its water a lake's ground lies `d` blocks inside the shore.
pub fn lake_floor_depth(d: f64) -> f64 {
    (0.12 * d).min(40.0) + 0.5
}

/// The point where the segment from `outside` to `inside` (a point in lake `l`)
/// crosses the shore, as a point of the line: the outside point's own water and
/// width, at the lake's level.
fn shore(outside: &PiecePoint, l: &Lake, inside: &PiecePoint) -> PiecePoint {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let at = |t: f64| {
        (
            outside.x + t * (inside.x - outside.x),
            outside.z + t * (inside.z - outside.z),
        )
    };
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        let (x, z) = at(mid);
        if l.sdf(x, z) < 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let (x, z) = at(lo);
    PiecePoint {
        x,
        z,
        bed: bed_height(l.h),
        ..*outside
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
    /// How high a mountain's own form carries the land there, 1/256 block (`LinePoint::lift`).
    pub lift: i32,
    /// The water at the point ([`wet_state::WET`]: its amount; else 0) and its
    /// state.
    pub q: i64,
    pub state: u8,
    /// Half the width of the channel in blocks: a wet river's from its water, a
    /// dry bed's from the area it drains.
    pub half_width: f32,
    /// The area the point drains, in cells of 32 x 32 blocks (the ground's bank
    /// reach reads it).
    pub area: i64,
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
    /// The lakes the query found (see [`Near::lakes`]).
    lakes: Vec<Lake>,
    /// The nodes of closed basins with water that touch the area (see [`Near::pools`]).
    pools: Vec<Pool>,
    /// Room for the lakes a line is cut by.
    scratch: Vec<Lake>,
    jobs: Vec<Job>,
    order: Vec<usize>,
    line: Vec<LinePoint>,
    held: Vec<(RegionKey, Arc<Made>)>,
    /// The lines drawn for the nodes asked about lately (see [`MemoNode`]).
    memo: Vec<MemoNode>,
    /// The steps down the rivers walked lately (see [`Step`]), by map level and node.
    steps: std::collections::HashMap<(u8, i64, i64), Step>,
    /// What the lines walked up lately do at the lakes near them ([`Leave`]), by map
    /// level, node and arm. A function of the seed and its key, like the steps.
    leaves: std::collections::HashMap<(u8, i64, i64, u8), Leave>,
    /// Which maps `held` and `memo` are of. A `Weak` keeps the allocation, so the
    /// address of other maps made later can never be the same one (a bare address
    /// could come back after the maps were dropped).
    owner: std::sync::Weak<Maps>,
}

/// One node of a closed basin that holds water: the place of the node and the level of
/// the basin's water (§12.26), as the plane of the ground sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pool {
    pub x: f64,
    pub z: f64,
    /// The water's level, blocks above the sea.
    pub level: f64,
    /// The square of the reach of the node in the plane's fit: `2.7` spacings
    /// squared (a column farther than that weighs nothing).
    pub reach2: f64,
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

/// **One step down a river**, from a node to the node it runs to: what a line that looks
/// for the lake ahead reads at every node it passes. A function of the seed, the map level
/// and the node, kept in the caller's own scratch like the lines (the same answer comes
/// whether it is there or not).
#[derive(Clone, Copy)]
struct Step {
    /// The node the river runs to, with its region's corner; `None`: it ends here.
    to: Option<(RiverNode, (f64, f64))>,
    /// The level of the lake the line between the two enters, if it enters one.
    lake: Option<i32>,
}

/// **What a line does at the lakes on its way** (§12.31), read from its place alone: it
/// touches none, it ends in one, or it leaves one (the last it was in) at that lake's level,
/// 1/256 block.
#[derive(Clone, Copy)]
enum Leave {
    Pass,
    Inside,
    Exit(i32),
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
        self.points == o.points
            && self.pieces == o.pieces
            && self.lakes == o.lakes
            && self.pools == o.pools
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
        self.lakes.clear();
        self.pools.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    /// The lakes the query found, by id: every lake of the one map level that
    /// answers the question whose extent (`LAKE_REACH` radii round its centre,
    /// which holds the whole outline) touches the area, or the square of the radius
    /// round the place, and is not thinner than the footprint asks for. A lake may
    /// be listed that does not reach the area itself: ask [`Lake::sdf`]. Each is
    /// the record itself ([`Lake`]: the outline, the height, `dry`); its water top
    /// is [`lake_top`] and the ground inside it [`lake_ground`].
    pub fn lakes(&self) -> &[Lake] {
        &self.lakes
    }

    /// **The nodes of closed basins that hold water**, of the map level that answers the
    /// question, whose reach in the plane's fit touches the area (the lakes' sibling,
    /// §12.26): a column takes the nearest of them and is under water where its ground
    /// is under that node's basin level.
    pub fn pools(&self) -> &[Pool] {
        &self.pools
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
    /// **The lake the line's river runs into**: the level (1/256 block, as
    /// [`bed_height`] draws it) of the first lake a line downstream of the node enters
    /// ([`Hydro::lake_ahead`]), if any. Where the line's own bed lies under it, the bed
    /// stands at that level, as the bed of the line that enters the lake does (§12.30).
    into: Option<i32>,
    /// **The lake that still holds the river where the line starts** (§12.31): the level
    /// the line upstream ends at, held down at the lake it left ([`Hydro::hold_out`] of
    /// the node the arm comes from). The line stays at it until its own bed is at or under
    /// it.
    held: Option<i32>,
    /// **The level every line of the node ends at**, if a lake still holds one of them
    /// there ([`Hydro::hold_out`] of the node itself): an arm that is not held slopes down
    /// to it, so all arms and the line downstream meet at one height.
    ends: Option<i32>,
}

/// The query over the maps of one seed.
#[derive(Clone)]
pub struct Hydro {
    maps: Arc<Maps>,
    /// Whether a lake that meets the land a canyon lifts is left out of what is asked
    /// (LAND.md 5.5: the whole lake or none of it). The canyons themselves are decided
    /// by an unguarded one ([`Maps::canyon_hydro`]): the maps do not hear of the guard.
    guard: bool,
    /// How many nodes down its river a line looks for its lake at most, and how far the
    /// river may fall before it stops looking: [`LAKE_WALK`] and [`LAKE_DIP`], unless a
    /// test measures the rule against the lines without it.
    walk: (usize, i32),
    /// How many lines up its river a line looks for the lake that still holds it:
    /// [`HOLD_WALK`]; 0: a hold ends with its line, as before §12.31.
    hold: usize,
    /// Whether a walk up is left out where no lake is near ([`Hydro::no_lake_above`]):
    /// always, unless a test asks whether the answer is the same without.
    skip: bool,
}

impl Hydro {
    pub fn new(maps: Arc<Maps>) -> Self {
        Self {
            maps,
            guard: true,
            walk: (LAKE_WALK, LAKE_DIP),
            hold: HOLD_WALK,
            skip: true,
        }
    }

    /// A query that leaves no lake out and whose lines do not look for the lake ahead
    /// (§12.30) nor for the lake that holds them from above (§12.31): what the canyons are decided from, the lines as the maps have them.
    pub fn unguarded(maps: Arc<Maps>) -> Self {
        Self {
            maps,
            guard: false,
            walk: (0, LAKE_DIP),
            hold: 0,
            skip: true,
        }
    }

    /// The same query with every walk up made, also where no lake is near.
    #[cfg(test)]
    pub(crate) fn walking_everywhere(mut self) -> Self {
        self.skip = false;
        self
    }

    /// The same query with lines that look `lines` lines up their river for the lake that
    /// still holds them (0: a hold ends with its line, the lines as they were before
    /// §12.31).
    #[cfg(test)]
    pub(crate) fn holding(mut self, lines: usize) -> Self {
        self.hold = lines;
        self
    }

    /// The same query with lines that look `walk` nodes down their river for a lake (0:
    /// no line knows the lake ahead, the lines as they were before §12.30).
    #[cfg(test)]
    pub(crate) fn walking(mut self, walk: usize) -> Self {
        self.walk.0 = walk;
        self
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

    /// Clear `out` and make it the scratch of these maps.
    fn begin(&self, out: &mut Near) {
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
        if !mine || out.steps.len() > MEMO_STEPS {
            out.steps.clear();
        }
        if !mine || out.leaves.len() > MEMO_STEPS {
            out.leaves.clear();
        }
        if !mine {
            out.owner = Arc::downgrade(&self.maps);
        }
    }

    /// The lakes of map level `level` that reach `[min, max]`, with a diameter of at
    /// least `thin`, into `out.lakes` by id (nothing without lakes in the maps).
    fn lakes_of_level(
        &self,
        out: &mut Near,
        level: usize,
        thin: f64,
        min: [f64; 2],
        max: [f64; 2],
    ) {
        if self.maps.has_lakes() {
            let mut found = std::mem::take(&mut out.scratch);
            found.clear();
            self.gather_lakes(out, level, min, max, &mut found);
            for l in &found {
                if 2.0 * l.r >= thin {
                    out.lakes.push(*l);
                }
            }
            out.lakes.sort_by_key(|l| l.id);
            out.scratch = found;
        }
    }

    /// The nodes of map level `level` that drain to a closed basin with a level above
    /// the sea and lie within the plane's reach of `[min, max]`, into `out.pools`
    /// in the fixed order of the nodes (nothing without lakes in the maps).
    fn pools_of_level(&self, out: &mut Near, level: usize, min: [f64; 2], max: [f64; 2]) {
        if !self.maps.has_lakes() {
            return;
        }
        let sp = SPACING[level];
        let reach = 1.64 * sp + 1.0;
        let rsz = REGION_NODES as f64 * sp;
        let r = REGION_NODES as i64;
        let reach2 = 2.7 * sp * sp;
        let (rx0, rx1) = (
            ((min[0] - reach - sp) / rsz).floor() as i64,
            ((max[0] + reach + sp) / rsz).floor() as i64,
        );
        let (rz0, rz1) = (
            ((min[1] - reach - sp) / rsz).floor() as i64,
            ((max[1] + reach + sp) / rsz).floor() as i64,
        );
        // Every node of the box, with the basin it drains to. Only when a node of it is a
        // wet basin's are they listed: the nearest of ALL nodes decides a column (the
        // prototype's heaviest node of the fit), so a column over the rim, whose nearest
        // node is not the basin's, holds none of its water (§12.26).
        let mut all: Vec<(Option<Basin>, f64, f64)> = Vec::new();
        for rz in rz0..=rz1 {
            for rx in rx0..=rx1 {
                let made = self.held(out, RegionKey::new(level, rx, rz));
                let (gx0, gx1) = (
                    (((min[0] - reach) / sp).floor() as i64 - 1).max(rx * r) - rx * r,
                    (((max[0] + reach) / sp).ceil() as i64 + 1).min(rx * r + r - 1) - rx * r,
                );
                let (gz0, gz1) = (
                    (((min[1] - reach) / sp).floor() as i64 - 1).max(rz * r) - rz * r,
                    (((max[1] + reach) / sp).ceil() as i64 + 1).min(rz * r + r - 1) - rz * r,
                );
                for j in gz0..=gz1 {
                    for i in gx0..=gx1 {
                        let n = made.ground.node(i as usize, j as usize);
                        if n.bad
                            || n.x < min[0] - reach
                            || n.x > max[0] + reach
                            || n.z < min[1] - reach
                            || n.z > max[1] + reach
                        {
                            continue;
                        }
                        let basin = made.ground.basin_at(i as usize, j as usize).copied();
                        all.push((basin, n.x, n.z));
                    }
                }
            }
        }
        let first = out.pools.len();
        let mut levels = Vec::with_capacity(all.len());
        for (basin, _, _) in &all {
            // A basin whose water stands less than a block over the sea is the sea's
            // (§12.26, decision 12): the sea's rule draws it.
            let l = basin
                .and_then(|b| self.maps.basin_level(&b))
                .filter(|&l| l >= SEA_SNAP)
                .map_or(f64::NEG_INFINITY, |l| l as f64 / 256.0);
            levels.push(l);
        }
        if levels.iter().all(|l| *l == f64::NEG_INFINITY) {
            return;
        }
        for ((_, x, z), level) in all.into_iter().zip(levels) {
            out.pools.push(Pool {
                x,
                z,
                level,
                reach2,
            });
        }
        debug_assert!(out.pools.len() > first);
    }

    /// **The lakes alone** that touch the rectangle `[min, max]` (blocks) for a
    /// footprint of `q` blocks (a far quad's width), into `out` (cleared first): the
    /// same lakes [`near_area`](Self::near_area) returns, with no river line drawn.
    /// What a far patch of quads wider than a tile's lattice asks, once.
    pub fn lakes_area(&self, min: [f64; 2], max: [f64; 2], q: i32, out: &mut Near) {
        self.begin(out);
        self.lakes_of_level(out, lod_level(q), f64::from(q) / 32.0, min, max);
        self.pools_of_level(out, lod_level(q), min, max);
    }

    fn collect(
        &self,
        min: [f64; 2],
        max: [f64; 2],
        around: Option<([f64; 2], f64)>,
        (level, thin): (usize, f64),
        out: &mut Near,
    ) {
        self.begin(out);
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
            for j in &jobs {
                // The lakes this node's line may cross: it falls only outside them.
                let mut crossed = Vec::new();
                if self.maps.has_lakes() {
                    let r = REACH * SPACING[j.level];
                    let (x, z) = (j.node.x, j.node.z);
                    self.gather_lakes(out, j.level, [x - r, z - r], [x + r, z + r], &mut crossed);
                }
                let env = LineEnv {
                    seed: self.maps.seed(),
                    land: &sampler,
                    steep,
                    near: &steep_near,
                    water: None,
                    lakes: false,
                    lake_list: &crossed,
                };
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
                self.remember(out, j);
            }
            out.jobs = jobs;
            out.jobs.clear();
        }
        // 2b. The lakes of the same level, by the same footprint.
        self.lakes_of_level(out, level, thin, min, max);
        self.pools_of_level(out, level, min, max);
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
    /// to the part that carries water, with the bed as decision 12 says, and
    /// where lakes are on, cut at the shore of every lake it runs into (§12.18).
    fn remember(&self, out: &mut Near, j: &Job) {
        let pts = &out.line;
        let first = pts.iter().position(|p| p.w != wet_state::NEVER);
        let last = pts.iter().rposition(|p| p.w != wet_state::NEVER);
        let (Some(a), Some(b)) = (first, last) else {
            return;
        };
        let (mut all, mut hws) = (Vec::with_capacity(b - a + 1), Vec::with_capacity(b - a + 1));
        for p in &pts[a..=b] {
            let hw = match p.w {
                wet_state::WET => 0.5 * wet_width(p.q),
                wet_state::DRY => dry_half_width(p.a),
                _ => 0.0,
            };
            hws.push(hw);
            all.push(PiecePoint {
                x: p.x,
                z: p.z,
                bed: bed_height(p.h),
                lift: p.lift,
                q: p.q,
                state: p.w,
                half_width: hw as f32,
                area: p.a,
            });
        }
        // The lakes the line could touch.
        let mut lakes = std::mem::take(&mut out.scratch);
        lakes.clear();
        if self.maps.has_lakes() {
            let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for (p, hw) in all.iter().zip(&hws) {
                bb = [
                    bb[0].min(p.x - hw),
                    bb[1].min(p.z - hw),
                    bb[2].max(p.x + hw),
                    bb[3].max(p.z + hw),
                ];
            }
            self.gather_lakes(out, j.level, [bb[0], bb[1]], [bb[2], bb[3]], &mut lakes);
        }
        let m = &mut out.memo[j.entry];
        let covered = |x: f64, z: f64| lake_over(lakes.iter(), x, z);
        // The lake the river has left: until its own bed is at or under the lake's water,
        // the line is held at that level (a river never leaves a lake higher than the
        // lake's water; 136 of 1,051 lakes had such a line). The hold comes with the line
        // from the line upstream (`Job::held`, §12.31) or starts where this line leaves a
        // lake, and ends in a lake.
        if !lakes.is_empty() || j.held.is_some() || j.ends.is_some() {
            let (mut hold, mut inside) = (j.held, None);
            // Where the last stretch outside a lake starts, and the bed there.
            let mut from = (0usize, None);
            for (k, p) in all.iter_mut().enumerate() {
                if let Some(l) = covered(p.x, p.z) {
                    inside = Some(bed_height(l.h));
                    hold = None;
                    from = (k, inside);
                    continue;
                }
                if let Some(top) = inside.take() {
                    hold = Some(top);
                }
                if let Some(top) = hold {
                    if p.bed > top {
                        p.bed = top;
                    } else {
                        hold = None;
                    }
                }
            }
            // A lake holds another arm of the node at the lines' end: this one slopes down
            // to that level from its start (or from the lake it left), so the arms meet at
            // one height and none drops onto the other.
            let last = all.len() - 1;
            let (i0, b0) = (from.0, from.1.unwrap_or(all[0].bed));
            if let Some(te) = j
                .ends
                .filter(|te| inside.is_none() && i0 < last && *te < b0)
            {
                for (k, p) in all.iter_mut().enumerate().skip(i0 + 1) {
                    let fall = i64::from(b0 - te) * (k - i0) as i64 / (last - i0) as i64;
                    p.bed = p.bed.min(b0 - fall as i32);
                }
            }
        }
        if lakes.is_empty() || all.iter().all(|p| covered(p.x, p.z).is_none()) {
            // The river runs into a lake further down: where its bed dips under that
            // lake's level it stands at the level, as the line that enters the lake does.
            if let Some(top) = j.into {
                for p in all.iter_mut() {
                    p.bed = p.bed.max(top);
                }
            }
            Self::keep_run(m, j.arm, &all, &hws);
        } else {
            // The runs outside the lakes, each ending (or starting) on the shore at
            // the lake's own level: the line is the water on land, the lake is the
            // water in the lake, and the two meet at one height.
            let (mut run, mut run_hw): (Vec<PiecePoint>, Vec<f64>) = (Vec::new(), Vec::new());
            // Where the climb has the line dip under the lake's level before the
            // shore, the river stands at the lake's level there: it never rises into
            // the lake. (Out of a lake it never rises either, as the climb has it:
            // `rivers_stop_at_the_shore_at_the_lakes_level` looks.)
            let mut prev: Option<(PiecePoint, f64, Option<&Lake>)> = None;
            let keep = |m: &mut MemoNode,
                        run: &mut Vec<PiecePoint>,
                        hws: &mut Vec<f64>,
                        into: Option<i32>| {
                for p in run.iter_mut() {
                    if let Some(t) = into {
                        p.bed = p.bed.max(t);
                    }
                }
                // A run of the shore alone is no line.
                if run.len() >= 2 {
                    Self::keep_run(m, j.arm, run, hws);
                }
                run.clear();
                hws.clear();
            };
            for (p, &hw) in all.iter().zip(&hws) {
                let here = covered(p.x, p.z);
                match (prev, here) {
                    (Some((q, qhw, None)), Some(l)) => {
                        run.push(shore(&q, l, p));
                        run_hw.push(qhw);
                        keep(m, &mut run, &mut run_hw, Some(bed_height(l.h)));
                    }
                    (Some((q, _, Some(l))), None) => {
                        run.push(shore(p, l, &q));
                        run_hw.push(hw);
                    }
                    _ => {}
                }
                if here.is_none() {
                    run.push(*p);
                    run_hw.push(hw);
                }
                prev = Some((*p, hw, here));
            }
            // The run that reaches the line's end goes on into the next line: the lake
            // that river runs into holds it as it holds the line at its shore.
            keep(m, &mut run, &mut run_hw, j.into);
        }
        out.scratch = lakes;
    }

    /// Keep one run of points as a line of the node.
    fn keep_run(m: &mut MemoNode, arm: u8, pts: &[PiecePoint], hws: &[f64]) {
        if pts.is_empty() {
            return;
        }
        let start = m.points.len();
        let (mut widest, mut bbox) = (0.0f64, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
        for (p, &hw) in pts.iter().zip(hws) {
            widest = widest.max(2.0 * hw);
            bbox = [
                bbox[0].min(p.x - hw),
                bbox[1].min(p.z - hw),
                bbox[2].max(p.x + hw),
                bbox[3].max(p.z + hw),
            ];
            m.points.push(*p);
        }
        m.lines.push(MemoLine {
            arm,
            first: start as u32,
            len: (m.points.len() - start) as u32,
            widest,
            bbox,
        });
    }

    /// **A lake under a canyon's lift is not there** (LAND.md 5.5, the rule for now):
    /// whether the square of the lake's extent (`LAKE_LIFT_REACH` radii, the bank included)
    /// meets land a canyon lifts. Where lakes are read for columns this is the one place
    /// that drops it, so the single column, the tile, the far quads and the spawn agree;
    /// the lake's record, the river's route and its water in the maps stay as they were
    /// (a canyon is chosen by a river's water and never reads what it changed itself).
    fn lifted(&self, l: &Lake) -> bool {
        if !self.guard {
            return false;
        }
        let e = LAKE_LIFT_REACH * l.r;
        self.maps.canyon_meets(
            [(l.x - e).floor() as i32, (l.z - e).floor() as i32],
            [(l.x + e).ceil() as i32, (l.z + e).ceil() as i32],
        )
    }

    /// The lakes of map level `level` (those it chose and those handed down to it)
    /// that cover some of the rectangle `[min, max]`, each once, added to `into`.
    /// A level lists its own lakes by their centre, so the regions a little beyond
    /// the rectangle are read too.
    fn gather_lakes(
        &self,
        out: &mut Near,
        level: usize,
        min: [f64; 2],
        max: [f64; 2],
        into: &mut Vec<Lake>,
    ) {
        let sp = SPACING[level];
        let rsz = REGION_NODES as f64 * sp;
        // An own lake's centre lies at most `LAKE_REACH x 0.22` spacings away from
        // a block it covers.
        let pad = 0.5 * sp;
        let (rx0, rx1) = (
            ((min[0] - pad) / rsz).floor() as i64,
            ((max[0] + pad) / rsz).floor() as i64,
        );
        let (rz0, rz1) = (
            ((min[1] - pad) / rsz).floor() as i64,
            ((max[1] + pad) / rsz).floor() as i64,
        );
        for rz in rz0..=rz1 {
            for rx in rx0..=rx1 {
                let made = self.held(out, RegionKey::new(level, rx, rz));
                for l in made.lakes.iter() {
                    // The lake's extent (every point of its outline lies within
                    // `LAKE_REACH` radii of its centre) touches the rectangle. The
                    // nearest point of the rectangle is no test: the lake is an
                    // ellipse twice as long as wide.
                    let e = LAKE_REACH * l.r;
                    let touches = l.x + e >= min[0]
                        && l.x - e <= max[0]
                        && l.z + e >= min[1]
                        && l.z - e <= max[1];
                    if touches && !into.iter().any(|m| m.id == l.id) && !self.lifted(l) {
                        into.push(*l);
                    }
                }
            }
        }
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
            evap: 0,
            wet: 0,
        };
        let node = n.map_node(ox, oz);
        let into = self
            .lake_ahead(out, level, (gx, gz), n, (ox, oz), self.walk)
            .map(|(top, _)| top);
        // The arms: which run into the node.
        let arms = match n.main_dir {
            8.. => [None; 8],
            _ => self.arms_of(out, level, (rx, rz), list, (gx, gz)),
        };
        // The lake that still holds the river where the node's lines end, and where each
        // arm starts: one line further up for the end than for the arms, so a line held
        // where it starts and still held where it ends finds its own hold there.
        let (ends, held) = match self.hold {
            0 => (None, [None; 8]),
            _ if self.no_lake_above(out, level, (gx, gz), self.hold + 1) => (None, [None; 8]),
            lines => self.holds_of(out, level, (gx, gz), (n, (ox, oz)), &arms, lines + 1, true),
        };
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
                into,
                held: None,
                ends,
            });
            return;
        }
        // Which arm carries the most water.
        let (mut wettest, mut wettest_q) = (8u8, 0i64);
        for d in 0..8u8 {
            if let Some((u, _)) = arms[d as usize] {
                if u.state == wet_state::WET && (wettest == 8 || u.q > wettest_q) {
                    (wettest, wettest_q) = (d, u.q);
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
                        evap: 0,
                        wet: 0,
                    }),
                    node: node_water,
                    mode: line_mode(false, d == n.main_dir, wettest != 8, d == wettest),
                },
                into,
                held: held[d as usize],
                ends,
            });
        }
    }

    /// The arms of the node at `(gx, gz)`, whose region `(rx, rz)` has the list `list`: by
    /// direction, every node that runs down into it and does not end, as its line reads it.
    fn arms_of(
        &self,
        out: &mut Near,
        level: usize,
        (rx, rz): (i64, i64),
        list: &RiverList,
        (gx, gz): (i64, i64),
    ) -> [Option<(RiverNode, (f64, f64))>; 8] {
        let mut arms = [None; 8];
        for d in 0..8u8 {
            let at = (gx + DX[d as usize], gz + DZ[d as usize]);
            if let Some((u, corner)) = self.lookup(out, level, (rx, rz), list, at) {
                if u.down == (d + 4) & 7 && u.flags & (flag::END | flag::SEA | flag::BAD) == 0 {
                    arms[d as usize] = Some((u, corner));
                }
            }
        }
        arms
    }

    /// **Whether no lake lies where a walk of `lines` lines up from the node at `(gx, gz)`
    /// can come** ([`hold_out`](Self::hold_out)): the walk is not made then, which is most
    /// nodes, and it is given up as soon as what is left of it has no lake to find. The
    /// walk reads the lines of nodes less than `lines` nodes away, each within [`REACH`]
    /// spacings of its node. Where the lakes of that
    /// square are all in one region's list, the list answers; on map level 3, which
    /// chooses no lake of its own (`LAKE_CHANCE`), the list of the region of map level 2
    /// answers too. It reads no region the node's own did not come from; where the square
    /// crosses a region's edge the walk is made and finds out by itself. `true` only where
    /// the walk would find nothing: the answer is the same with and without it.
    fn no_lake_above(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz): (i64, i64),
        lines: usize,
    ) -> bool {
        if !self.maps.has_lakes() {
            return true;
        }
        if !self.skip {
            return false;
        }
        let sp = SPACING[level];
        let reach = (lines + 1) as f64 + REACH;
        let (min, max) = (
            [(gx as f64 - reach) * sp, (gz as f64 - reach) * sp],
            [
                (gx as f64 + 1.0 + reach) * sp,
                (gz as f64 + 1.0 + reach) * sp,
            ],
        );
        // Whether `gather_lakes` reads one region of map level `of` for the square.
        let within = |of: usize| {
            let (rsz, pad) = (REGION_NODES as f64 * SPACING[of], 0.5 * SPACING[of]);
            ((min[0] - pad) / rsz).floor() == ((max[0] + pad) / rsz).floor()
                && ((min[1] - pad) / rsz).floor() == ((max[1] + pad) / rsz).floor()
        };
        let of = if within(level) {
            level
        } else if level == 3 && within(2) {
            2
        } else {
            return false;
        };
        let mut lakes = Vec::new();
        self.gather_lakes(out, of, min, max, &mut lakes);
        lakes.is_empty()
    }

    /// **The lake that still holds the river where the lines of the node at `(gx, gz)`
    /// end** (§12.31): its level, 1/256 block, or `None`. A line that leaves a lake is held
    /// at the lake's level until its own bed is at or under the water; where the bed at the
    /// lines' end ([`RiverNode::h_mid`], the lowest of the line) is still over that level,
    /// the hold goes on into the line downstream. It comes from an arm that leaves a lake
    /// ([`Leave::Exit`]) or from an arm that touches no lake and is itself held from above,
    /// at most `lines` lines up ([`HOLD_WALK`]); of several arms the lowest level, since all
    /// end at one point.
    ///
    /// The mirror of [`lake_ahead`](Self::lake_ahead), up a tree that branches. A function
    /// of the seed, the map level and the node alone: it reads the regions' lists, the
    /// lakes' records and the lines' places ([`line_place`]), never a line a question
    /// drew, so the line that is held, the arms beside it and the line downstream have one
    /// answer from every place and in any order.
    pub(crate) fn hold_out(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz): (i64, i64),
        lines: usize,
    ) -> Option<i32> {
        if lines == 0 || self.no_lake_above(out, level, (gx, gz), lines) {
            return None;
        }
        // The node as its own region lists it: the node whose lines are drawn.
        let r = REGION_NODES as i64;
        let rsz = r as f64 * SPACING[level];
        let (rx, rz) = (gx.div_euclid(r), gz.div_euclid(r));
        let made = self.held(out, RegionKey::new(level, rx, rz));
        let n = *made
            .water
            .get((gx - rx * r) as i16, (gz - rz * r) as i16)
            .filter(|n| n.state != wet_state::NEVER)?;
        let arms = match n.main_dir {
            8.. => [None; 8],
            _ => self.arms_of(out, level, (rx, rz), &made.water, (gx, gz)),
        };
        let corner = (rx as f64 * rsz, rz as f64 * rsz);
        self.holds_of(out, level, (gx, gz), (&n, corner), &arms, lines, false)
            .0
    }

    /// [`hold_out`](Self::hold_out) of node `n` at `(gx, gz)` with the arms `arms`, and the
    /// hold of the node each arm comes from, one line less far up (`[None; 8]` unless
    /// `every`: the walk needs it only of an arm that touches no lake, a node's lines of
    /// every arm).
    #[allow(clippy::too_many_arguments)]
    fn holds_of(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz): (i64, i64),
        (n, (ox, oz)): (&RiverNode, (f64, f64)),
        arms: &[Option<(RiverNode, (f64, f64))>; 8],
        lines: usize,
        every: bool,
    ) -> (Option<i32>, [Option<i32>; 8]) {
        let node = n.map_node(ox, oz);
        let low = bed_height(n.h_mid as i64);
        let still = |top: i32| Some(top).filter(|top| *top < low);
        // The lakes the node's lines can touch: those of its box, which holds every line
        // through it. Most nodes have none.
        let mut lakes = Vec::new();
        let b = &n.bbox;
        self.gather_lakes(
            out,
            level,
            [ox + f64::from(b[0]), oz + f64::from(b[1])],
            [ox + f64::from(b[2]), oz + f64::from(b[3])],
            &mut lakes,
        );
        let mut held = [None; 8];
        if n.main_dir >= 8 {
            let hold = match self.leave(out, level, (gx, gz, 8), None, &node, &lakes) {
                Leave::Exit(top) => still(top),
                _ => None,
            };
            return (hold, held);
        }
        let mut hold: Option<i32> = None;
        for d in 0..8u8 {
            let Some((u, (ux, uz))) = arms[d as usize] else {
                continue;
            };
            let from = u.map_node(ux, uz);
            let leave = self.leave(out, level, (gx, gz, d), Some(&from), &node, &lakes);
            if every || matches!(leave, Leave::Pass) {
                let at = (gx + DX[d as usize], gz + DZ[d as usize]);
                held[d as usize] = self.hold_out(out, level, at, lines - 1);
            }
            let top = match leave {
                Leave::Exit(top) => Some(top),
                Leave::Inside => None,
                Leave::Pass => held[d as usize],
            };
            if let Some(top) = top.and_then(still) {
                hold = Some(hold.map_or(top, |h| h.min(top)));
            }
        }
        (hold, held)
    }

    /// **What the line from `from` through `node` does at its lakes** ([`Leave`]), for arm
    /// `arm` of the node at `(gx, gz)`: the line is laid where [`river_line`] lays it and
    /// asked point by point for the lake that holds it, as [`step_made`](Self::step_made)
    /// asks the line down the river. `lakes`: every lake the line can touch.
    fn leave(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz, arm): (i64, i64, u8),
        from: Option<&MapNode>,
        node: &MapNode,
        lakes: &[Lake],
    ) -> Leave {
        // Most lines have no lake near: those are not worth remembering.
        if lakes.is_empty() {
            return Leave::Pass;
        }
        let key = (level as u8, gx, gz, arm);
        if let Some(leave) = out.leaves.get(&key) {
            return *leave;
        }
        let mut leave = Leave::Pass;
        {
            let ends = line_ends(from, node);
            let mut inside = None;
            for i in 0..=LINE_STEPS {
                let t = i as f64 / LINE_STEPS as f64;
                let (x, z) = line_place(self.maps.seed(), level, from, node, &ends, t);
                match lake_over(lakes.iter(), x, z) {
                    Some(l) => {
                        inside = Some(bed_height(l.h));
                        leave = Leave::Inside;
                    }
                    None => {
                        if let Some(top) = inside.take() {
                            leave = Leave::Exit(top);
                        }
                    }
                }
            }
        }
        out.leaves.insert(key, leave);
        leave
    }

    /// **The lake the river of node `n` runs into** (§12.30): the level of the first lake
    /// a line downstream of the node enters, 1/256 block, and how many nodes down the
    /// line that enters it is. `None`: the river ends, or it enters no lake before it has
    /// fallen more than `fall` below the node's lowest bed (no lake further down stands
    /// over the node's lines then, [`LAKE_DIP`]) or passed `nodes` nodes ([`LAKE_WALK`]).
    ///
    /// It walks the river tree: the node's way down says which node is next
    /// ([`step_down`](Self::step_down)). No distance to a lake and no heading are in it: a
    /// river that passes a lake enters none.
    ///
    /// A function of the seed, the map level and the node alone: it reads the regions'
    /// lists and the lakes' records, never the lines a question happened to draw, so
    /// every line of the node has one answer from every place and in any order.
    pub(crate) fn lake_ahead(
        &self,
        out: &mut Near,
        level: usize,
        (mut gx, mut gz): (i64, i64),
        n: &RiverNode,
        corner: (f64, f64),
        (nodes, fall): (usize, i32),
    ) -> Option<(i32, usize)> {
        if !self.maps.has_lakes() {
            return None;
        }
        // The lowest bed of the node's lines: the end they share.
        let low = bed_height(n.h_mid as i64);
        let (mut from, mut from_corner) = (*n, corner);
        for hop in 1..=nodes {
            let step = self.step_down(out, level, (gx, gz), &from, from_corner);
            if let Some(top) = step.lake {
                return Some((top, hop));
            }
            let (to, to_corner) = step.to?;
            if low - bed_height(to.h_mid as i64) > fall {
                return None;
            }
            gx += DX[from.down as usize];
            gz += DZ[from.down as usize];
            (from, from_corner) = (to, to_corner);
        }
        None
    }

    /// **One step down the river** from node `from` at `(gx, gz)`: the node it runs to and
    /// the lake the line between them enters, if any. The line is laid where
    /// [`river_line`] lays it ([`line_place`]: the place of a line reads no height and no
    /// land) and asked, point by point, for the lake that holds it ([`lake_over`], from the
    /// lakes its box touches, with the canyon's guard): the lake `remember` cuts that line
    /// at.
    fn step_down(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz): (i64, i64),
        from: &RiverNode,
        from_corner: (f64, f64),
    ) -> Step {
        let key = (level as u8, gx, gz);
        if let Some(step) = out.steps.get(&key) {
            return *step;
        }
        let step = self.step_made(out, level, (gx, gz), from, from_corner);
        out.steps.insert(key, step);
        step
    }

    fn step_made(
        &self,
        out: &mut Near,
        level: usize,
        (gx, gz): (i64, i64),
        from: &RiverNode,
        from_corner: (f64, f64),
    ) -> Step {
        const END: Step = Step {
            to: None,
            lake: None,
        };
        // The node the river runs to, as the lines' own rule reads it (`jobs_of`: an arm
        // is a node that runs down into this one and does not end).
        if from.down >= 8 || from.flags & (flag::END | flag::SEA | flag::BAD) != 0 {
            return END;
        }
        let r = REGION_NODES as i64;
        let sp = SPACING[level];
        let rsz = r as f64 * sp;
        let (tx, tz) = (gx + DX[from.down as usize], gz + DZ[from.down as usize]);
        let (rx, rz) = (tx.div_euclid(r), tz.div_euclid(r));
        let made = self.held(out, RegionKey::new(level, rx, rz));
        let Some(to) = made
            .water
            .get((tx - rx * r) as i16, (tz - rz * r) as i16)
            .filter(|d| d.state != wet_state::NEVER)
            .copied()
        else {
            return END;
        };
        let to_corner = (rx as f64 * rsz, rz as f64 * rsz);
        let (a, b) = (
            from.map_node(from_corner.0, from_corner.1),
            to.map_node(to_corner.0, to_corner.1),
        );
        // The lakes the line can touch: those of its box, with the warp.
        let pad = if level < 3 { WARP * sp } else { 0.0 };
        let bb = line_box(Some(&a), &b);
        let mut lakes = Vec::new();
        self.gather_lakes(
            out,
            level,
            [bb[0] - pad, bb[1] - pad],
            [bb[2] + pad, bb[3] + pad],
            &mut lakes,
        );
        let mut lake = None;
        if !lakes.is_empty() {
            let ends = line_ends(Some(&a), &b);
            for i in 0..=LINE_STEPS {
                let t = i as f64 / LINE_STEPS as f64;
                let (x, z) = line_place(self.maps.seed(), level, Some(&a), &b, &ends, t);
                if let Some(l) = lake_over(lakes.iter(), x, z) {
                    lake = Some(bed_height(l.h));
                    break;
                }
            }
        }
        Step {
            to: Some((to, to_corner)),
            lake,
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
#[cfg(test)]
mod tests_lakes;
