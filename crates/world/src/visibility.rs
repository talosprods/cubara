//! Which nodes the camera could possibly see: everything else need not be
//! meshed, uploaded or drawn.
//!
//! **The rule this must never break: if any straight line from the camera
//! reaches a node through open air, that node is in the set.** It may include
//! nodes nobody can see -- that only costs time -- but leaving out one that can
//! be seen is a hole in the world.
//!
//! # How
//!
//! A search outward from the camera's node, from node to neighbouring node
//! across faces, entering a node through one face and leaving through another
//! only if air inside joins the two ([`FaceLinks`]). What makes it cull anything
//! at all is one more rule: **never step in the direction opposite one already
//! taken.** A path that has gone down may not come back up.
//!
//! Why that loses nothing: a straight line moves in one direction along each
//! axis, so it never steps against a direction it already took, and inside
//! every node it crosses, the air along it joins the face it came in by to the
//! face it leaves by. So each straight line of sight is one of the paths the
//! search follows.
//!
//! When two paths reach a node through the same face, the one that has taken
//! fewer directions forbids less; keeping the *intersection* of what each has
//! taken forbids no more than either, so merging can never block a line of
//! sight either.
//!
//! The camera's own direction of view plays no part, so the set only changes
//! when the camera moves to another node or a node's contents change -- not
//! every frame. The frustum is culled separately, per frame, as before.
//!
//! This is the approach known from other voxel engines as cave culling; the
//! proof above is why it is safe here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::BuildHasher;

use cubara_voxel::{BlockRegistry, Chunk, ChunkCoord, Face, FaceLinks, NodeChunk};

use crate::node::{node_box, ChunkBox, FastHash, NodeKey, NodeSet};

/// Sub-blocks per node along each axis. The search runs over these rather
/// than over whole nodes: a far node is 128 blocks wide, and one cave touching
/// two of its faces used to make all of it see-through. Measured on the radius-64
/// scene with caves at every level of detail: 1.74M triangles reachable at
/// grain 1, 1.25M at grain 2, 1.12M at grain 4 -- which also searched nine
/// times longer, for a tenth of the gain.
pub const GRAIN: usize = 2;

/// What joins what inside each of a node's `GRAIN`³ sub-blocks, indexed
/// `(z * GRAIN + y) * GRAIN + x`.
pub type NodeLinks = [FaceLinks; GRAIN * GRAIN * GRAIN];

/// Every sub-block of an empty node is open.
pub const OPEN: NodeLinks = [FaceLinks::ALL; GRAIN * GRAIN * GRAIN];

/// The sub-block links of a generated node; `None` (nothing generated, it is
/// empty) is [`OPEN`].
///
/// Takes [`NodeChunk`] (R1b, issue #327 decision 6), not a plain [`Chunk`]:
/// a coarse node's lattice has its own vertical cell count now, different
/// from its horizontal one, so each of the `GRAIN`³ sub-blocks' own region
/// size is per-axis -- `chunk.mesh_dims()[axis] / GRAIN` -- rather than one
/// shared `Chunk::SIZE / GRAIN`. `GRAIN` divides every axis's cell count
/// evenly for every level/`v` combination R1b produces (checked by
/// `node_links_region_size_divides_every_level_evenly` below), so this never
/// rounds.
///
/// **The links are those of the lattice the node is drawn on**
/// ([`NodeChunk::mesh_dims`], [`NodeChunk::drawn`]), which for a level-3
/// node is not the one it stores: its rows of four are cut off at each
/// column's top (issue #423), and the blocks above a top are air. The rule
/// in this module's header rests on the links describing that air; worked
/// out on the stored rows they called it rock, and the search left out
/// nodes that the drawn lattice keeps (14 distinct level-3 nodes over 48
/// eye positions, review of #432). `the_links_of_a_node_are_those_of_what_it_draws`
/// holds the two together.
pub fn node_links(chunk: Option<&NodeChunk>, registry: &BlockRegistry) -> NodeLinks {
    let Some(chunk) = chunk else {
        return OPEN;
    };
    let dims = chunk.mesh_dims();
    let size = [dims[0] / GRAIN, dims[1] / GRAIN, dims[2] / GRAIN];
    std::array::from_fn(|i| {
        let (x, y, z) = (i % GRAIN, i / GRAIN % GRAIN, i / GRAIN / GRAIN);
        let min = [x * size[0], y * size[1], z * size[2]];
        FaceLinks::of_region_node(chunk, registry, min, size)
    })
}

const FACES: [Face; 6] = [
    Face::PosX,
    Face::NegX,
    Face::PosY,
    Face::NegY,
    Face::PosZ,
    Face::NegZ,
];

fn opposite(face: Face) -> Face {
    match face {
        Face::PosX => Face::NegX,
        Face::NegX => Face::PosX,
        Face::PosY => Face::NegY,
        Face::NegY => Face::PosY,
        Face::PosZ => Face::NegZ,
        Face::NegZ => Face::PosZ,
    }
}

fn step_of(face: Face) -> [i32; 3] {
    let n = face.normal();
    [n[0] as i32, n[1] as i32, n[2] as i32]
}

/// The coarsest level a region's nodes are looked for at.
const MAX_LEVEL: u32 = 8;

/// The nodes being searched, numbered, so per-sub-block state is a flat array.
struct Index {
    nodes: Vec<NodeKey>,
    of: HashMap<NodeKey, u32, FastHash>,
    /// What lies across each face of each node ([`Across`]), worked out when
    /// it is first asked for: a node's four sub-blocks on a face share it, and
    /// the search comes by each of them several times.
    across: Vec<Option<Across>>,
    /// Whether a step may go into finer nodes. From a camera inside the
    /// region it never needs to: distance from the camera only grows along a
    /// line from it. From outside, a line enters through the coarse outer
    /// nodes and travels towards finer ones, so it must.
    finer: bool,
}

/// What lies across a face of a node: the node of its own level there, or
/// the one coarser -- the only neighbours a line of sight from inside the
/// region can step into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Across {
    /// This node of the same level: its sub-blocks stand against ours.
    Same(u32),
    /// This node of one level coarser, and which eighth of it (0 or 1 along
    /// each axis) a node of our level there would be.
    Coarser(u32, [usize; 3]),
    /// Neither.
    Neither,
}

/// A sub-block's number from its place in its node.
fn sub_at(c: [usize; 3]) -> usize {
    (c[2] * GRAIN + c[1]) * GRAIN + c[0]
}

/// A sub-block's place in its node.
fn place_of(sub: usize) -> [usize; 3] {
    [sub % GRAIN, sub / GRAIN % GRAIN, sub / GRAIN / GRAIN]
}

impl Index {
    fn new<S: BuildHasher>(set: &HashSet<NodeKey, S>, finer: bool) -> Self {
        let mut nodes: Vec<NodeKey> = set.iter().copied().collect();
        nodes.sort_unstable();
        let of = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (*n, i as u32))
            .collect();
        Self {
            across: vec![None; nodes.len() * FACES.len()],
            nodes,
            of,
            finer,
        }
    }

    /// What lies across `face` of node `n`.
    fn across(&mut self, n: u32, face: Face) -> Across {
        let at = n as usize * FACES.len() + face as usize;
        if let Some(found) = self.across[at] {
            return found;
        }
        let (node, d) = (self.nodes[n as usize], step_of(face));
        let there = NodeKey::new(node.level, [0, 1, 2].map(|k| node.pos[k] + d[k]));
        let found = if let Some(&m) = self.of.get(&there) {
            Across::Same(m)
        } else if let Some(&m) = self.of.get(&there.parent()) {
            Across::Coarser(m, there.pos.map(|p| p.rem_euclid(2) as usize))
        } else {
            Across::Neither
        };
        self.across[at] = Some(found);
        found
    }

    /// The finer sub-block containing world block `p`, in the node of `level`
    /// there, if it is one of these.
    fn finer_at(&self, p: [i32; 3], level: u32) -> Option<(u32, usize)> {
        let node = NodeKey::containing(ChunkCoord::from_block(p[0], p[1], p[2]), level);
        let &n = self.of.get(&node)?;
        let origin = node.world_origin();
        let size = (Chunk::SIZE / GRAIN) as i32 * node.extent_chunks();
        Some((
            n,
            sub_at([0, 1, 2].map(|k| ((p[k] - origin[k]) / size) as usize)),
        ))
    }

    /// A block just outside the face `d` of sub-block `c` of `node`, `along`
    /// quarters of the way across it.
    fn beyond(&self, node: NodeKey, c: [usize; 3], d: [i32; 3], along: [i32; 2]) -> [i32; 3] {
        let origin = node.world_origin();
        let size = (Chunk::SIZE / GRAIN) as i32 * node.extent_chunks();
        let mut t = 0;
        [0, 1, 2].map(|k| {
            let min = origin[k] + c[k] as i32 * size;
            match d[k] {
                1 => min + size,
                -1 => min - 1,
                _ => {
                    let at = min + size * along[t] / 4;
                    t += 1;
                    at
                }
            }
        })
    }

    /// Whether `face` of sub-block `sub` of node `n` is the outside of the
    /// whole region: no node of any size holds the block beyond it. (That
    /// [`neighbours`](Self::neighbours) finds nothing there does not say so --
    /// from a camera inside the region it never looks into finer nodes.)
    fn leaves_region(&self, n: u32, sub: usize, face: Face) -> bool {
        let node = self.nodes[n as usize];
        let p = self.beyond(node, place_of(sub), step_of(face), [2, 2]);
        let chunk = ChunkCoord::from_block(p[0], p[1], p[2]);
        !(0..=MAX_LEVEL).any(|l| self.of.contains_key(&NodeKey::containing(chunk, l)))
    }

    /// The sub-blocks across `face` of sub-block `sub` of node `n`: its
    /// sibling, or the same-level or one-coarser sub-block beyond the face --
    /// or, when [`finer`](Self::finer) steps are allowed and neither exists,
    /// the finer sub-blocks touching it.
    ///
    /// Kept in place, not on the heap: the search asks this once for every
    /// step it takes, a million times over a full render distance, and
    /// allocating each answer was a fifth of what a search cost (#451). And
    /// what lies across a face is looked up once ([`across`](Self::across)):
    /// looked up for every step, in tables with the standard library's
    /// hasher, it was two thirds of it (2026-12-16).
    fn neighbours(&mut self, n: u32, sub: usize, face: Face) -> Neighbours {
        let mut found = Neighbours::default();
        let c = place_of(sub);
        let d = step_of(face);
        // Its place one step on, wrapped round to the side it enters by.
        let wide = GRAIN as i32;
        let on = [0, 1, 2].map(|k| c[k] as i32 + d[k]);
        let entered = on.map(|v| v.rem_euclid(wide) as usize);
        if on.iter().all(|v| (0..wide).contains(v)) {
            found.push((n, sub_at(entered)));
            return found;
        }
        match self.across(n, face) {
            Across::Same(m) => found.push((m, sub_at(entered))),
            // Its sub-blocks are twice as wide as ours.
            Across::Coarser(m, eighth) => {
                let at = [0, 1, 2].map(|k| (eighth[k] * GRAIN + entered[k]) / 2);
                found.push((m, sub_at(at)));
            }
            Across::Neither => {
                let node = self.nodes[n as usize];
                if !self.finer || node.level == 0 {
                    return found;
                }
                for along in [[1, 1], [3, 1], [1, 3], [3, 3]] {
                    let p = self.beyond(node, c, d, along);
                    if let Some(v) = self.finer_at(p, node.level - 1) {
                        if !found.contains(v) {
                            found.push(v);
                        }
                    }
                }
            }
        }
        found
    }
}

/// [`Index::neighbours`]' answer: at most the four finer sub-blocks touching
/// a face.
#[derive(Clone, Copy, Default)]
struct Neighbours {
    found: [(u32, usize); 4],
    len: usize,
}

impl Neighbours {
    fn push(&mut self, v: (u32, usize)) {
        self.found[self.len] = v;
        self.len += 1;
    }

    fn contains(&self, v: (u32, usize)) -> bool {
        self.found[..self.len].contains(&v)
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl IntoIterator for Neighbours {
    type Item = (u32, usize);
    type IntoIter = std::iter::Take<std::array::IntoIter<(u32, usize), 4>>;

    fn into_iter(self) -> Self::IntoIter {
        self.found.into_iter().take(self.len)
    }
}

/// What to search a node through while its own links are not known yet.
///
/// **Why this exists: the holes of 2026-09-27.** An unknown node used to be a
/// wall. Flying forward, every node crossing the edge of a ring splits into
/// eight new ones, so a whole curtain of unknown nodes stood across the view --
/// and everything behind it left the visible set, and was unloaded, until the
/// curtain had been meshed. Hundreds of blocks of ground vanished and came
/// back every few seconds (`crate`'s caller measures it: `--bench flight`).
///
/// - **It split** (its parent, or a coarser ancestor, is known): **open**.
///   What the ancestor drew there says nothing safe about it, because a
///   finer node shows openings its ancestor does not: a coarse cell is cave
///   only where all of its ground is, and its top is the mean of its
///   columns, so some of them stand below it (issue #423). Open joins
///   everything the node's own links can, so nothing a line of sight
///   reaches through it is left out; what it costs is the nodes behind it
///   that turn out to be hidden, generated once and dropped by the search
///   that knows its links (23% more nodes generated over that flight).
///
///   It used to be the part of the ancestor it is, as the ancestor drew it,
///   and **that was the hole of 2026-11-21** (the low flight, `--bench
///   flight --eye 8,120,8`). A pit's floor lay in the top row of a level-0
///   node, five blocks of it, with the floor one block higher in the row
///   behind. Its level-1 parent drew all of that floor at the higher block
///   -- a cell two blocks wide is cave only where both rows are -- which is
///   in the node above, so as the parent drew it no air touched the plane
///   between the two nodes, and the search did not step down. The node with
///   the floor was asked for only after its sibling's own links had arrived
///   and another search had run: ten frames of sky at the bottom of the
///   pit. Not that one spot: searched as their ancestors drew them, that
///   flight's 41 chunk crossings left out 62 nodes whose space had been
///   drawn until then (45 on the tree before #423, whose coarse cells were
///   cave by a vote: the same defect, which happened not to show in that
///   flight). `docs/PHASE3_ARCHITECTURE.md` §9.5 has the measurement.
/// - **It merged** (some of its children are known): **open** as well. A
///   coarser node is not the less open one either. Its top is the mean of
///   what the sky sees of its columns, a pit's floor among them
///   (`docs/PHASE3_ARCHITECTURE.md` §9.9), so a cell beside a pit sinks
///   where the finer cells under it stood whole, and its dent reaches a
///   face of the node that the children's narrower pit did not.
///
///   It used to be searched as its children drew it -- each sub-block one
///   child -- on the argument that caves nest, "not a proof: a mean top can
///   join two columns' air that level 0 keeps apart". With a pit in the mean
///   that case is a common one: stepping from the mountain column
///   (336, 213), the level-2 node (82, 0, 53) merges; as its one known
///   child drew it, its sub-block joined one pair of faces, and as the node
///   is, three -- and the node beside it, (82, 0, 52), was seen only once
///   another search had run
///   (`the_first_search_after_a_crossing_leaves_out_nothing_that_was_drawn`).
///   What open costs is the nodes behind a merged node that turn out to be
///   hidden: over the low flight's 41 crossings the first searches ask for
///   15,393 nodes where they asked for 15,300, 0.6% more (§9.9 has the
///   replay).
/// - **Neither**: new ground, at the edge of what is streamed or on the first
///   frame. It stays a wall, so what is generated grows outward along what can
///   be seen.
fn stand_in(node: NodeKey, links: &impl Fn(NodeKey) -> Option<NodeLinks>) -> Option<NodeLinks> {
    let mut ancestor = node;
    for _ in 1..=3 {
        ancestor = ancestor.parent();
        if links(ancestor).is_some() {
            return Some(OPEN);
        }
    }
    node.children()
        .into_iter()
        .any(|child| links(child).is_some())
        .then_some(OPEN)
}

/// What a search from the camera found: [`search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sight {
    /// Every node a line of sight from anywhere in the nodes the search
    /// started from could reach.
    pub nodes: NodeSet,
    /// **Where the answer holds**: the chunks the search was asked for whose
    /// nodes it started from -- all of them, when the camera is inside the
    /// region -- or the camera's own alone.
    pub holds_for: Vec<ChunkCoord>,
    /// Whether a line of sight could leave the region for the sky: out of
    /// its top or one of its sides, where the far terrain is drawn
    /// (`docs/PROPOSAL_FAR_VIEW.md` §3.4).
    ///
    /// `false` only when the search is sure: every path it followed ended at
    /// rock, inside the region. An eye shut in underground -- the owner's
    /// cave of 2026-11-14 (issue #424). Anything the search cannot tell is
    /// `true`: a path stopping at a node nothing is known about (it may be
    /// air), a camera outside the region, an empty region.
    ///
    /// The floor does not count. Nothing is drawn below it, so a cave that
    /// runs out of the bottom of the region shows no far terrain.
    ///
    /// This is exact in the way the search is: the same paths, so by the
    /// proof in this module's header every straight line to the sky is one of
    /// them. A fixed depth below the surface would be wrong at a cave mouth
    /// and under an overhang.
    pub open_to_sky: bool,
    /// **How far out the search is sure** (#454), in chunks: the least gap,
    /// on any one axis, between the box it started from ([`from`](Self::from))
    /// and a node the search stopped at because nothing is known about it --
    /// `None` when it stopped at none. A node no part of which lies that far
    /// from that box and that the search did not reach is hidden for sure: a
    /// line of sight never turns back on an axis, so its distance from a box
    /// it starts in only grows, on every axis, and one that went through
    /// an unknown node is that far out before it gets anywhere behind it.
    /// Anything farther the search cannot tell from what it knows. `Some(0)`
    /// when the camera is outside the region (nothing is sure).
    pub sure_within: Option<i32>,
    /// The nodes it came by that nothing was known about and that are empty
    /// air for certain (`sky`): searched through as [`OPEN`], and there is
    /// nothing in them to mesh. In the order it came by them.
    pub sky: Vec<NodeKey>,
    /// **The walls: the nodes it stopped at**, because nothing is known about
    /// them nor about what drew their space before ([`stand_in`]). What lies
    /// behind one is not known either: at least as far out as it on every
    /// axis it lies off the box the search started from on, as a line of
    /// sight never turns back on an axis. A node that split or merged is
    /// none: it is searched through as [`OPEN`], and nothing behind it is
    /// left out.
    pub walls: Vec<NodeKey>,
    /// The box round the nodes the search started from: what
    /// [`sure_within`](Self::sure_within) is measured from. `None` when the
    /// camera is outside the region.
    pub from: Option<ChunkBox>,
}

/// The gap, in chunks, between the box `from` and `node` on the axis where it
/// is largest -- 0 where they touch or overlap: [`Sight::sure_within`]'s
/// measure.
pub fn gap_chunks(from: ChunkBox, node: NodeKey) -> i32 {
    let (min, max) = node_box(node);
    let gap = |a: usize| (min[a] - from.1[a]).max(from.0[a] - max[a]).max(0);
    gap(0).max(gap(1)).max(gap(2))
}

/// **Whether `node` may be seen through `wall` and not be known of**
/// ([`Sight::walls`]), for a search from the box `from`: whether some of it
/// lies at least as far out as the wall on every axis the wall is off that
/// box on. A line of sight never turns back on an axis, so what is
/// not behind any wall the search has told for sure
/// (`what_a_wall_hides_lies_behind_it`).
pub fn may_lie_behind(from: ChunkBox, wall: NodeKey, node: NodeKey) -> bool {
    let (w, n) = (node_box(wall), node_box(node));
    (0..3)
        .all(|a| (w.0[a] < from.1[a] || n.1[a] > w.0[a]) && (w.1[a] > from.0[a] || n.0[a] < w.1[a]))
}

/// How far, in chunks, the farthest part of `node` lies from the box `from` on
/// the axis where it is farthest: no part of it is [`Sight::sure_within`] or
/// more from where the search started exactly when this is less than it.
pub fn reach_chunks(from: ChunkBox, node: NodeKey) -> i32 {
    let (min, max) = node_box(node);
    // The farthest a chunk of the node (by its far edge) stands outside the
    // box's span on one axis.
    let far = |a: usize| (max[a] - from.1[a]).max(from.0[a] - min[a]).max(0);
    far(0).max(far(1)).max(far(2))
}

/// Every node in `nodes` a line of sight from anywhere in `camera`'s node could
/// reach: [`search`]'s [`Sight::nodes`].
pub fn visible_nodes<S: BuildHasher>(
    camera: ChunkCoord,
    nodes: &HashSet<NodeKey, S>,
    links: impl Fn(NodeKey) -> Option<NodeLinks>,
) -> NodeSet {
    search(&[camera], nodes, links, |_| false).nodes
}

/// Every node in `nodes` a line of sight from anywhere in `cameras`' nodes could
/// reach, and whether one could reach the sky ([`Sight::open_to_sky`]).
///
/// `links(node)` is what joins what inside each of a node's sub-blocks; `None`
/// means not known yet (not generated). An unknown node is included -- it may
/// well be seen -- and searched through on what is known of the nodes that
/// drew its space before it did ([`stand_in`]: open, where it split or
/// merged); only a node nothing is known about is
/// not searched through, which is what lets a caller generate outward along
/// what can be seen instead of generating everything.
///
/// **`sky(node)` is whether a node nothing is known about is empty air for
/// certain** (`WorldSnapshot::is_known_sky`). Such a node is no wall: it is
/// searched through at once, and reported ([`Sight::sky`]). Without it the
/// search crossed the sky a node per search, each waiting for a mesh worker
/// to say that a node of air has no mesh: some fifty searches from a first
/// frame to the rings' edge, and the ground a fast flight came by was asked
/// for after it was needed (2026-12-16). A caller with no world says `false`.
///
/// The search starts from **every** sub-block of the camera's node, not only
/// the one the camera is in, so the result holds for any position in that
/// node and only needs working out again when the camera changes node.
///
/// **And from every chunk of `cameras`** (2026-12-16): the camera's own, the
/// first, and the ones it may be in before another search has answered. A
/// search takes longer than a fast camera stays in a chunk, so an answer for
/// one chunk alone was out of date when it came: at 125 blocks a second it
/// held for one frame in six. One that holds for the next few chunks as well
/// costs the nodes seen from there and not from here -- which the camera is
/// about to see. Every line of sight from each is one of the paths followed,
/// as from one; starting in more places only leaves more out that a path may
/// not turn back on, so nothing is lost by merging them. Those outside the
/// region are left out ([`Sight::holds_for`]).
pub fn search<S: BuildHasher>(
    cameras: &[ChunkCoord],
    nodes: &HashSet<NodeKey, S>,
    links: impl Fn(NodeKey) -> Option<NodeLinks>,
    sky: impl Fn(NodeKey) -> bool,
) -> Sight {
    let camera = *cameras.first().expect("a search from no chunk");
    let start_of = |c: ChunkCoord| {
        (0..=MAX_LEVEL)
            .map(|level| NodeKey::containing(c, level))
            .find(|n| nodes.contains(n))
    };
    let mut starts: Vec<NodeKey> = Vec::new();
    let mut holds_for = vec![camera];
    let mut from: Option<ChunkBox> = None;
    if start_of(camera).is_some() {
        holds_for.clear();
        for &c in cameras {
            let Some(start) = start_of(c) else { continue };
            holds_for.push(c);
            if starts.contains(&start) {
                continue;
            }
            starts.push(start);
            let b = node_box(start);
            from = Some(from.map_or(b, |f| {
                (
                    [0, 1, 2].map(|a| f.0[a].min(b.0[a])),
                    [0, 1, 2].map(|a| f.1[a].max(b.1[a])),
                )
            }));
        }
    }
    if nodes.is_empty() {
        return Sight {
            nodes: NodeSet::default(),
            holds_for,
            open_to_sky: true,
            sure_within: Some(0),
            sky: Vec::new(),
            walls: Vec::new(),
            from,
        };
    }
    // From outside the region the camera is already under the sky...
    let outside = starts.is_empty();
    let mut open_to_sky = outside;
    // ...and nothing is sure, as no path's distance from it is known.
    let mut sure_within = outside.then_some(0);
    let mut index = Index::new(nodes, outside);
    let subs = GRAIN * GRAIN * GRAIN;
    // What to search each node through, worked out when the search first
    // comes by it: it comes by a part of them, and a node nothing is known
    // about takes a dozen lookups.
    let mut known: Vec<Option<Option<NodeLinks>>> = vec![None; index.nodes.len()];
    let (mut in_sky, mut walls) = (Vec::new(), Vec::new());
    let mut inside_of = |n: u32, node: NodeKey| {
        *known[n as usize].get_or_insert_with(|| {
            links(node).or_else(|| {
                if sky(node) {
                    in_sky.push(node);
                    return Some(OPEN);
                }
                let before = stand_in(node, &links);
                if before.is_none() {
                    walls.push(node);
                }
                before
            })
        })
    };
    let mut seen = vec![false; index.nodes.len()];
    // For each (node, sub-block, face entered by): the directions taken to get
    // there, kept as the intersection over every path that has arrived, and
    // what of it has been followed on from there. `NONE_YET` is a value no
    // set of six directions can be.
    const NONE_YET: u8 = 0xFF;
    let mut arrived = vec![NONE_YET; index.nodes.len() * subs * FACES.len()];
    let mut followed = vec![NONE_YET; arrived.len()];
    let mut queue: VecDeque<(u32, u8, Face)> = VecDeque::new();
    let bit = |f: Face| 1u8 << f as u8;
    let slot = |n: u32, sub: usize, by: Face| (n as usize * subs + sub) * FACES.len() + by as usize;
    // A path has come to sub-block `sub` of node `n` through its face `by`,
    // having taken the directions `taken`: to be followed, unless an earlier
    // one forbids no more than it does.
    let arrive = |arrived: &mut Vec<u8>,
                  queue: &mut VecDeque<(u32, u8, Face)>,
                  (n, sub, by, taken): (u32, usize, Face, u8)| {
        let before = &mut arrived[slot(n, sub, by)];
        let merged = match *before {
            NONE_YET => taken,
            before => before & taken,
        };
        if merged != *before {
            *before = merged;
            queue.push_back((n, sub as u8, by));
        }
    };

    for start in &starts {
        let start_n = index.of[start];
        seen[start_n as usize] = true;
        // Not searched through from here -- the camera may be anywhere in
        // it -- but it is seen, so it is told with the rest.
        inside_of(start_n, *start);
        for sub in 0..subs {
            for face in FACES {
                for (n, s) in index.neighbours(start_n, sub, face) {
                    let path = (n, s, opposite(face), bit(face));
                    arrive(&mut arrived, &mut queue, path);
                }
            }
        }
    }
    // **A camera outside the region altogether.** A line of sight from
    // there enters through an outer face on the camera's side of it, moving
    // inward; which other ways it is moving is unknown, so only inward is
    // taken. Every such face is a place to start.
    if outside {
        for n in 0..index.nodes.len() {
            let (min, max) = node_box(index.nodes[n]);
            let c = [camera.x, camera.y, camera.z];
            for sub in 0..subs {
                for face in FACES {
                    if !index.neighbours(n as u32, sub, face).is_empty() {
                        continue;
                    }
                    let d = step_of(face);
                    let k = (0..3).find(|&k| d[k] != 0).expect("an axis");
                    let facing_camera = if d[k] > 0 {
                        c[k] >= max[k]
                    } else {
                        c[k] < min[k]
                    };
                    if facing_camera {
                        let path = (n as u32, sub, face, bit(opposite(face)));
                        arrive(&mut arrived, &mut queue, path);
                    }
                }
            }
        }
    }

    while let Some((n, sub, entered_by)) = queue.pop_front() {
        let sub = usize::from(sub);
        let at = slot(n, sub, entered_by);
        let taken = arrived[at];
        if followed[at] == taken {
            continue; // Followed since it was queued.
        }
        followed[at] = taken;
        seen[n as usize] = true;
        let node = index.nodes[n as usize];
        let Some(inside) = inside_of(n, node) else {
            // Nothing is known of it: it may be open air, and what lies
            // behind it may be seen.
            open_to_sky = true;
            let gap = from.map_or(0, |f| gap_chunks(f, node));
            sure_within = Some(sure_within.map_or(gap, |g: i32| g.min(gap)));
            continue;
        };
        for out in FACES {
            if taken & bit(opposite(out)) != 0 || !inside[sub].joins(entered_by, out) {
                continue;
            }
            let next = index.neighbours(n, sub, out);
            if !open_to_sky
                && next.is_empty()
                && out != Face::NegY
                && index.leaves_region(n, sub, out)
            {
                open_to_sky = true;
            }
            for (m, s) in next {
                let path = (m, s, opposite(out), taken | bit(out));
                arrive(&mut arrived, &mut queue, path);
            }
        }
    }
    let visible = seen
        .into_iter()
        .zip(&index.nodes)
        .filter_map(|(was, &n)| was.then_some(n))
        .collect();
    Sight {
        nodes: visible,
        holds_for,
        open_to_sky,
        sure_within,
        sky: in_sky,
        walls,
        from,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::desired_nodes_3d;
    use crate::{TerrainBlocks, World};
    use cubara_voxel::{BlockId, BlockRegistry, Chunk, DropRule, Faces, Interact, Material, Shape};

    /// `node_links` divides each axis's own cell count by `GRAIN` (2); this
    /// must never round, at any level/`v` combination R1b produces, or
    /// `node_links` silently drops cells off the edge of its sub-block
    /// regions. Level 0's `[16, 16, 16]` divides trivially; levels 1-3 are
    /// R1b's real anisotropic shapes.
    #[test]
    fn node_links_region_size_divides_every_level_evenly() {
        for level in 0u32..=3 {
            let dims = NodeKey::new(level, [0, 0, 0]).lattice_dims();
            for (axis, &n) in dims.iter().enumerate() {
                assert_eq!(
                    n % GRAIN as i32,
                    0,
                    "level {level} axis {axis}: {n} cells does not divide evenly by GRAIN={GRAIN}"
                );
            }
        }
    }

    /// **The links of a node are those of what it draws** (review of #432,
    /// B2). A level-3 node stores rows of four blocks and is drawn cut off
    /// at each column's top, so the lattice it stores is not the one the
    /// camera sees. Every generated level-3 node around the default seed's
    /// mountains, three ways:
    ///
    /// - as it is: `node_links` of the node the game makes;
    /// - **as drawn**: a lattice of block rows built from `NodeChunk::drawn`,
    ///   with nothing left to cut;
    /// - as stored: its rows of four, drawn whole.
    ///
    /// The first must be the second, node for node. And the third must
    /// differ from them somewhere, and only ever by calling air rock -- or
    /// this could not tell which lattice `node_links` reads. (It read the
    /// stored one until the review: the search then left out nodes the
    /// drawn lattice keeps.)
    #[test]
    fn the_links_of_a_node_are_those_of_what_it_draws() {
        use cubara_voxel::AnisoChunk;
        let registry = registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let (mut nodes, mut differ) = (0, 0);
        for (world, gen) in worlds() {
            // The mountain of each world, found by rule (`places::mountain`):
            // the level-3 nodes round it, and the rows the ground stands in.
            let (mx, mz) = crate::worldgen::places::mountain(&gen);
            let (bx, bz) = (mx.div_euclid(128), mz.div_euclid(128));
            let by = gen.surface_height(mx, mz).div_euclid(128);
            for nx in bx - 4..bx + 4 {
                for nz in bz - 4..bz + 4 {
                    for ny in by - 1..=by + 1 {
                        let node = NodeKey::new(3, [nx, ny, nz]);
                        let Some(chunk) = world.node_at(node, blocks) else {
                            continue;
                        };
                        let NodeChunk::Aniso(lattice) = &chunk else {
                            panic!("a level-3 node is an anisotropic lattice");
                        };
                        assert_eq!(lattice.scale()[1], 4, "level 3 stores rows of four");
                        let as_drawn = NodeChunk::Aniso(AnisoChunk::from_fn(
                            chunk.mesh_dims(),
                            chunk.mesh_scale(),
                            |x, y, z| chunk.drawn(x, y, z),
                        ));
                        let as_stored = NodeChunk::Aniso(AnisoChunk::from_fn(
                            lattice.dims(),
                            lattice.scale(),
                            |x, y, z| lattice.get(x, y, z),
                        ));
                        let links = node_links(Some(&chunk), &registry);
                        let drawn = node_links(Some(&as_drawn), &registry);
                        let stored = node_links(Some(&as_stored), &registry);
                        assert_eq!(links, drawn, "{node:?}: the links are not what it draws");
                        nodes += 1;
                        if stored != drawn {
                            differ += 1;
                            // A stored row is solid wherever a drawn one is: it
                            // can only join less.
                            for (s, d) in stored.iter().zip(&drawn) {
                                for a in FACES {
                                    for b in FACES {
                                        assert!(
                                        !s.joins(a, b) || d.joins(a, b),
                                        "{node:?}: the stored rows join {a:?} to {b:?} and the drawn ones do not"
                                    );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("{nodes} level-3 nodes, {differ} whose stored rows join less than what they draw");
        assert!(
            nodes >= 60 && differ >= 3,
            "{nodes} nodes, {differ} of them told apart: not enough to say which lattice the links read"
        );
    }

    fn worlds() -> Vec<(World, crate::WorldGen)> {
        crate::worldgen::tests::world_pairs()
    }

    fn registry() -> BlockRegistry {
        let material = |name: &str| {
            (
                std::path::PathBuf::from("test-fixture.ron"),
                Material {
                    pass: Default::default(),
                    name: name.to_string(),
                    solid: true,
                    faces: Faces::All(name.to_string()),
                    shapes: vec![Shape::Full],
                    drops: DropRule::SameName,
                    requires_tier: 0,
                    hardness: Some(1),
                    tool: None,
                    interact: Interact::None,
                    wood: cubara_voxel::Wood::None,
                    sapling_of: None,
                    light: None,
                    emits: 0,
                },
            )
        };
        BlockRegistry::from_materials(vec![
            material("cubara:grass"),
            material("cubara:soil"),
            material("cubara:stone"),
            // Water: the one block that is not solid (issue #340).
            {
                let mut water = material("cubara:water");
                water.1.solid = false;
                water.1.pass = cubara_voxel::RenderPass::Water;
                water
            },
        ])
        .expect("fixture registry")
    }

    /// A small world region and what every node in it draws.
    struct Scene {
        nodes: HashSet<NodeKey>,
        chunks: HashMap<NodeKey, Option<NodeChunk>>,
        links: HashMap<NodeKey, NodeLinks>,
        blocks: TerrainBlocks,
    }

    impl Scene {
        fn around(world: &World, camera: ChunkCoord, registry: &BlockRegistry) -> Self {
            Self::of(world, camera, registry, 2, &[(0u32, 3), (1, 6), (2, 12)])
        }

        fn of(
            world: &World,
            camera: ChunkCoord,
            registry: &BlockRegistry,
            squash: i32,
            schedule: &[(u32, i32)],
        ) -> Self {
            let blocks = TerrainBlocks::from_registry(registry);
            let nodes: HashSet<NodeKey> = desired_nodes_3d(camera, squash, schedule)
                .into_iter()
                .collect();
            let mut chunks = HashMap::new();
            let mut links = HashMap::new();
            for &n in &nodes {
                let chunk = world.node_at(n, blocks);
                links.insert(n, node_links(chunk.as_ref(), registry));
                chunks.insert(n, chunk);
            }
            Self {
                nodes,
                chunks,
                links,
                blocks,
            }
        }

        /// The node drawing block `b`, and whether it draws it solid.
        fn at(&self, b: [i32; 3]) -> Option<(NodeKey, bool)> {
            let chunk = ChunkCoord::from_block(b[0], b[1], b[2]);
            let node = (0..=2)
                .map(|l| NodeKey::containing(chunk, l))
                .find(|n| self.nodes.contains(n))?;
            let o = node.world_origin();
            let (sy, sh) = (node.cell_height_blocks(), node.extent_chunks());
            let i = |k: usize, step: i32| ((b[k] - o[k]) / step) as usize;
            let solid = self.chunks[&node]
                .as_ref()
                .is_some_and(|c| self.blocks.is_solid(c.get(i(0, sh), i(1, sy), i(2, sh))));
            Some((node, solid))
        }
    }

    /// Walk the blocks a ray passes through (Amanatides & Woo), returning the
    /// first node that draws one of them solid, if the ray hits anything
    /// before leaving the scene.
    fn first_hit(scene: &Scene, eye: [f32; 3], dir: [f32; 3]) -> Option<NodeKey> {
        let mut cell = [
            eye[0].floor() as i32,
            eye[1].floor() as i32,
            eye[2].floor() as i32,
        ];
        let mut step = [0i32; 3];
        let mut t_max = [f32::INFINITY; 3];
        let mut t_delta = [f32::INFINITY; 3];
        for k in 0..3 {
            if dir[k] > 0.0 {
                step[k] = 1;
                t_max[k] = (cell[k] as f32 + 1.0 - eye[k]) / dir[k];
                t_delta[k] = 1.0 / dir[k];
            } else if dir[k] < 0.0 {
                step[k] = -1;
                t_max[k] = (eye[k] - cell[k] as f32) / -dir[k];
                t_delta[k] = 1.0 / -dir[k];
            }
        }
        let mut entered = false;
        for _ in 0..4000 {
            let Some((node, solid)) = scene.at(cell) else {
                // Outside the scene: before entering, keep going; after
                // leaving, the ray is done.
                if entered {
                    return None;
                }
                let k = if t_max[0] < t_max[1] && t_max[0] < t_max[2] {
                    0
                } else if t_max[1] < t_max[2] {
                    1
                } else {
                    2
                };
                cell[k] += step[k];
                t_max[k] += t_delta[k];
                continue;
            };
            entered = true;
            if solid {
                return Some(node);
            }
            let k = if t_max[0] < t_max[1] && t_max[0] < t_max[2] {
                0
            } else if t_max[1] < t_max[2] {
                1
            } else {
                2
            };
            cell[k] += step[k];
            t_max[k] += t_delta[k];
        }
        None
    }

    /// **How far out a search is sure** (#454): a straight row of air nodes
    /// from the camera's along +x, the ones from `wall` on unknown -- the
    /// search stops at the first of them, and is sure of nothing as far out
    /// as it; with none unknown it is sure of everything; from outside the
    /// region, of nothing. And what lies nearer is hidden for sure by the
    /// measure the streamer reads ([`reach_chunks`]).
    #[test]
    fn a_search_is_sure_out_to_the_first_unknown_node_it_meets() {
        let camera = ChunkCoord::new(0, 0, 0);
        let row: HashSet<NodeKey> = (0..8).map(|x| NodeKey::new(0, [x, 0, 0])).collect();
        for wall in [3, 5] {
            // Only the row's own nodes are known: no ancestor stands in.
            let links = |n: NodeKey| (n.level == 0 && n.pos[0] < wall).then_some(OPEN);
            let sight = search(&[camera], &row, links, |_| false);
            assert_eq!(sight.from, Some(([0, 0, 0], [1, 1, 1])));
            // The wall is `wall - 1` chunks clear of the camera's node.
            assert_eq!(sight.sure_within, Some(wall - 1), "wall at {wall}");
            assert!(sight.nodes.contains(&NodeKey::new(0, [wall, 0, 0])));
            assert!(!sight.nodes.contains(&NodeKey::new(0, [wall + 1, 0, 0])));
        }
        let all_known = search(
            &[camera],
            &row,
            |n: NodeKey| (n.level == 0).then_some(OPEN),
            |_| false,
        );
        assert_eq!(all_known.sure_within, None);
        // Two unknown nodes, either side: it is sure only out to the nearer.
        let both: HashSet<NodeKey> = (-8..8).map(|x| NodeKey::new(0, [x, 0, 0])).collect();
        let links = |n: NodeKey| (n.level == 0 && (-6..3).contains(&n.pos[0])).then_some(OPEN);
        let between = search(&[camera], &both, links, |_| false);
        assert_eq!(between.sure_within, Some(2));
        let outside = search(
            &[ChunkCoord::new(0, 50, 0)],
            &row,
            |_| Some(OPEN),
            |_| false,
        );
        assert_eq!((outside.from, outside.sure_within), (None, Some(0)));
        // The measures: a node two chunks out reaches 2, the wall 3 chunks out
        // is 2 clear -- so it is not sure of a node as far out as the wall.
        let c = node_box(NodeKey::new(0, [0, 0, 0]));
        assert_eq!(gap_chunks(c, NodeKey::new(0, [3, 0, 0])), 2);
        assert_eq!(reach_chunks(c, NodeKey::new(0, [2, 0, 0])), 2);
        assert_eq!(reach_chunks(c, NodeKey::new(1, [1, 0, 0])), 3);
        assert_eq!(gap_chunks(c, NodeKey::new(0, [-1, 0, 0])), 0);
        assert_eq!(reach_chunks(c, NodeKey::new(0, [0, 0, 0])), 0);
    }

    /// **The search goes through known sky at once**, to the ground it lies
    /// on, with no link of anything known: every node of air is told as sky
    /// and every one of ground as unknown -- those are what is left to mesh,
    /// and walls still. Not told that it is sky, it stops at the first node.
    #[test]
    fn a_search_goes_through_known_sky_to_the_ground_under_it() {
        // Six columns of four nodes; the ground is in the lowest of each,
        // and in the one over it in the fourth column: a hill.
        let ground = |n: NodeKey| n.pos[1] == 0 || (n.pos[0] == 3 && n.pos[1] == 1);
        let nodes: HashSet<NodeKey> = (0..6)
            .flat_map(|x| (0..4).map(move |y| NodeKey::new(0, [x, y, 0])))
            .collect();
        let camera = ChunkCoord::new(0, 2, 0);
        let nothing = |_: NodeKey| None;
        let sight = search(&[camera], &nodes, nothing, |n| !ground(n));
        let told = |v: &[NodeKey]| v.iter().copied().collect::<HashSet<_>>();
        let seen = |n: &NodeKey| *n != NodeKey::new(0, [3, 0, 0]);
        assert_eq!(
            sight.nodes,
            nodes.iter().copied().filter(seen).collect(),
            "all but the node inside the hill"
        );
        let (sky, unknown) = (told(&sight.sky), told(&sight.walls));
        assert_eq!(
            (sky.len(), unknown.len()),
            (sight.sky.len(), sight.walls.len())
        );
        assert!(sky.iter().all(|&n| !ground(n)) && unknown.iter().all(|&n| ground(n)));
        assert_eq!(
            sky.union(&unknown).copied().collect::<NodeSet>(),
            sight.nodes
        );
        // The camera's node looks down on ground it knows nothing of.
        assert_eq!(sight.sure_within, Some(1));

        let blind = search(&[camera], &nodes, nothing, |_| false);
        assert_eq!(
            blind.nodes.len(),
            4,
            "the camera's node and the three beside it"
        );
        assert!(blind.sky.is_empty());
        // What is known by its links is neither.
        let known = search(
            &[camera],
            &nodes,
            |n| (!ground(n)).then_some(OPEN),
            |_| true,
        );
        assert!(
            known.sky.iter().all(|&n| ground(n)),
            "asked of a node with links"
        );
    }

    /// Nodes of two levels, fine ones beside a coarse slab, each closed or
    /// open by chance -- what the searches below are tried on.
    fn rooms(chance: &mut impl FnMut(u64) -> bool) -> HashMap<NodeKey, NodeLinks> {
        let mut nodes = std::collections::BTreeSet::new();
        for (x, y, z) in (0..64).map(|i| (i % 8 - 4, i / 32 - 1, i / 8 % 4 - 2)) {
            nodes.insert(NodeKey::new(0, [x, y, z]));
        }
        for (x, z) in (0..8).map(|i| (i % 4 - 2, i / 4 + 1)) {
            nodes.insert(NodeKey::new(1, [x, 0, z]));
            nodes.insert(NodeKey::new(1, [x, -1, z]));
        }
        let closed = [FaceLinks::NONE; GRAIN * GRAIN * GRAIN];
        nodes
            .into_iter()
            .map(|n| (n, if chance(3) { closed } else { OPEN }))
            .collect()
    }

    /// A chance of one in `in_`, the same on every run.
    fn chances(mut seed: u64) -> impl FnMut(u64) -> bool {
        move |in_: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33).is_multiple_of(in_)
        }
    }

    /// **What lies across a sub-block's face is what holds the block beyond
    /// it** ([`Index::neighbours`]): the sub-block of the node of the same
    /// level there, or of the one coarser, that holds the block beyond the
    /// middle of the face -- and, from outside the region, where there is
    /// neither, the finer ones that hold a block beyond each quarter of it.
    /// Asked twice, the second time of what was kept of the first.
    #[test]
    fn what_lies_across_a_face_is_what_holds_the_block_beyond_it() {
        let nodes: HashSet<NodeKey> = rooms(&mut chances(3)).into_keys().collect();
        // The sub-block of the node of `level` that holds block `p`.
        let holding = |p: [i32; 3], level: u32| {
            let n = NodeKey::containing(ChunkCoord::from_block(p[0], p[1], p[2]), level);
            let (o, size) = (n.world_origin(), 8 << level);
            nodes.contains(&n).then(|| {
                (
                    n,
                    sub_at([0, 1, 2].map(|k| ((p[k] - o[k]) / size) as usize)),
                )
            })
        };
        let mut kinds = [0; 4];
        for finer in [false, true] {
            let mut index = Index::new(&nodes, finer);
            for n in 0..index.nodes.len() as u32 {
                for (sub, face) in (0..8).flat_map(|s| FACES.map(|f| (s, f))) {
                    let node = index.nodes[n as usize];
                    let d = step_of(face);
                    let beyond = |along| index.beyond(node, place_of(sub), d, along);
                    let same = holding(beyond([2, 2]), node.level);
                    let coarser = || holding(beyond([2, 2]), node.level + 1);
                    let mut expected: Vec<(NodeKey, usize)> =
                        same.or_else(coarser).into_iter().collect();
                    if finer && expected.is_empty() && node.level > 0 {
                        for along in [[1, 1], [3, 1], [1, 3], [3, 3]] {
                            let found = holding(beyond(along), node.level - 1);
                            expected.extend(found.filter(|f| !expected.contains(f)));
                        }
                    }
                    for _ in 0..2 {
                        let found: Vec<(NodeKey, usize)> = index
                            .neighbours(n, sub, face)
                            .into_iter()
                            .map(|(m, s)| (index.nodes[m as usize], s))
                            .collect();
                        assert_eq!(found, expected, "{node:?} {sub} {face:?}");
                    }
                    kinds[match expected.first() {
                        None => 0,
                        Some((m, _)) if m.level == node.level => 1,
                        Some((m, _)) if m.level > node.level => 2,
                        Some(_) => 3,
                    }] += 1;
                }
            }
        }
        assert!(kinds.iter().all(|&k| k > 10), "{kinds:?} of each kind");
    }

    /// **A search from several chunks holds for each of them**
    /// ([`Sight::holds_for`]): it sees all that a search from any one of them
    /// sees, is sure of nothing that one is not, finds the sky where one of
    /// them does -- and little more than all of them together. A chunk
    /// outside the region is left out, and does not make the whole search
    /// one from outside; the camera's own outside does.
    #[test]
    fn a_search_from_several_chunks_holds_for_each_of_them() {
        let mut chance = chances(11);
        let (mut several, mut together, mut one) = (0, 0, 0);
        for _ in 0..60 {
            let links = rooms(&mut chance);
            let nodes: HashSet<NodeKey> = links.keys().copied().collect();
            let mut unknown: Vec<NodeKey> = nodes.iter().copied().collect();
            unknown.sort_unstable();
            unknown.retain(|_| chance(8));
            let some = |n: NodeKey| links.get(&n).copied().filter(|_| !unknown.contains(&n));
            let way: Vec<ChunkCoord> = (-2..2).map(|x| ChunkCoord::new(x, 0, 0)).collect();
            let all = search(&way, &nodes, some, |_| false);
            assert_eq!(all.holds_for, way);
            assert_eq!(all.from, Some(([-2, 0, 0], [2, 1, 1])));
            let mut union = HashSet::new();
            for &c in &way {
                let single = search(&[c], &nodes, some, |_| false);
                assert!(single.nodes.iter().all(|n| all.nodes.contains(n)), "{c:?}");
                assert!(all.open_to_sky || !single.open_to_sky);
                // What it is sure is hidden, the one from here does not see.
                for n in &single.nodes {
                    let from = all.from.expect("inside");
                    let near = all.sure_within.is_none_or(|w| reach_chunks(from, *n) < w);
                    assert!(all.nodes.contains(n) || !near);
                }
                if c == way[0] {
                    one += single.nodes.len();
                }
                union.extend(single.nodes);
            }
            several += all.nodes.len();
            together += union.len();
        }
        assert!(several > one, "no more than from one chunk: {several}");
        assert!(
            several * 100 <= together * 105,
            "{several} nodes, where {together} are seen from one of them"
        );
        // A chunk outside the region.
        let links = rooms(&mut chance);
        let nodes: HashSet<NodeKey> = links.keys().copied().collect();
        let known = |n: NodeKey| links.get(&n).copied();
        let (inside, out) = (ChunkCoord::new(0, 0, 0), ChunkCoord::new(0, 90, 0));
        let alone = search(&[inside], &nodes, known, |_| false);
        assert_eq!(search(&[inside, out], &nodes, known, |_| false), alone);
        let outside = search(&[out, inside], &nodes, known, |_| false);
        assert_eq!((outside.from, outside.holds_for), (None, vec![out]));
    }

    /// **Only a node the search stopped at is a wall**: of a row of nodes
    /// none has links of its own, the one whose parent is known (it split)
    /// and the one whose child is (it merged) are gone through, and what
    /// lies behind them is seen; the next, of which nothing is known, is the
    /// wall, and nothing behind it is. The far hole grows by this
    /// (`cubara`'s streamer): a flight always has nodes that split or merge,
    /// and as walls they held it still however fast the meshes came
    /// (2026-12-16).
    #[test]
    fn a_node_that_split_or_merged_is_no_wall() {
        let camera = ChunkCoord::new(0, 0, 0);
        let fine = |x: i32| NodeKey::new(0, [x, 0, 0]);
        let coarse = |x: i32| NodeKey::new(1, [x, 0, 0]);
        let (split, merged, wall) = (fine(1), coarse(1), coarse(2));
        let row: HashSet<NodeKey> = [fine(0), split, merged, wall, coarse(3)].into();
        let known = [fine(0), split.parent(), merged.children()[3]];
        let links = |n: NodeKey| known.contains(&n).then_some(OPEN);
        let sight = search(&[camera], &row, links, |_| false);
        assert_eq!(sight.walls, [wall]);
        let seen: NodeSet = [fine(0), split, merged, wall].into_iter().collect();
        assert_eq!(sight.nodes, seen, "behind what split and what merged");
        assert_eq!(sight.sure_within, Some(3));
    }

    /// **What a wall hides lies behind it** ([`may_lie_behind`]): in rooms of
    /// nodes that join their faces by chance, some of them unknown, every
    /// node seen once all of them are known and not before lies behind one of
    /// the walls the search had stopped at. The other way about it is not
    /// told of every node there is, or it would say nothing.
    #[test]
    fn what_a_wall_hides_lies_behind_it() {
        let mut chance = chances(7);
        let (mut came, mut behind, mut spared) = (0, 0, 0);
        for _ in 0..60 {
            let links = rooms(&mut chance);
            let nodes: HashSet<NodeKey> = links.keys().copied().collect();
            let camera = ChunkCoord::new(0, 0, 0);
            let start = NodeKey::containing(camera, 0);
            let unknown: HashSet<NodeKey> = links
                .keys()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .filter(|&n| n != start && chance(6))
                .collect();
            let all = |n: NodeKey| links.get(&n).copied();
            let some = |n: NodeKey| all(n).filter(|_| !unknown.contains(&n));
            let (before, after) = (
                search(&[camera], &nodes, some, |_| false),
                search(&[camera], &nodes, all, |_| false),
            );
            let hid = |n: NodeKey| {
                let walls = &before.walls;
                walls.iter().any(|&w| may_lie_behind(node_box(start), w, n))
            };
            for &n in after.nodes.difference(&before.nodes) {
                assert!(hid(n), "{n:?} came from behind none of {:?}", before.walls);
                came += 1;
            }
            let unseen = nodes.iter().copied().filter(|n| !before.nodes.contains(n));
            let (b, s): (Vec<NodeKey>, Vec<NodeKey>) = unseen.partition(|&n| hid(n));
            behind += b.len();
            spared += s.len();
        }
        assert!(
            came > 100 && spared > 100,
            "{came} came, {behind} behind, {spared} not"
        );
    }

    /// A split node is open whatever its ancestor drew in its place: the
    /// ancestor's rock is no promise about a finer node (`stand_in`).
    #[test]
    fn a_split_node_is_searched_as_open() {
        let parent = NodeKey::new(4, [3, -1, 0]);
        // Only the sub-block at x 1, y 0, z 1 (index 5) is open.
        let mut drawn = [FaceLinks::NONE; 8];
        drawn[5] = FaceLinks::ALL;
        let links = |n: NodeKey| (n == parent).then_some(drawn);
        let children = parent.children();
        assert_eq!(stand_in(children[5], &links), Some(OPEN));
        assert_eq!(
            stand_in(children[0], &links),
            Some(OPEN),
            "where the parent drew rock"
        );
        // Two and three levels down, inside the open part and outside it.
        let inside = children[5].children()[2];
        let outside = children[4].children()[1];
        assert_eq!(stand_in(inside, &links), Some(OPEN));
        assert_eq!(stand_in(outside, &links), Some(OPEN));
        assert_eq!(stand_in(outside.children()[7], &links), Some(OPEN));
        // Four levels down nothing is known of it, nor beside the parent.
        assert_eq!(stand_in(outside.children()[7].children()[0], &links), None);
        assert_eq!(stand_in(NodeKey::new(1, [50, 50, 50]), &links), None);
    }

    /// A merged node is open whatever its children drew in its place: a
    /// child's rock is no promise about the coarser node, whose cells sink
    /// for a pit the child drew narrower (`stand_in`). One known child is
    /// enough to say something was drawn here.
    #[test]
    fn a_merged_node_is_searched_as_open() {
        let node = NodeKey::new(1, [0, 2, -3]);
        let children = node.children();
        let solid = children[3];
        let links = |n: NodeKey| (n == solid).then_some([FaceLinks::NONE; 8]);
        assert_eq!(
            stand_in(node, &links),
            Some(OPEN),
            "where its one known child drew rock"
        );
        let all = |n: NodeKey| children.contains(&n).then_some([FaceLinks::NONE; 8]);
        assert_eq!(stand_in(node, &all), Some(OPEN));
        assert_eq!(
            stand_in(NodeKey::new(1, [50, 50, 50]), &links),
            None,
            "new ground stands in for nothing"
        );
    }

    /// **The holes of 2026-09-27.** The moment the camera crosses into another
    /// chunk, some nodes around it split and some merge, and none of those is
    /// meshed yet. Everything the camera could see before and still can must
    /// stay in the set meanwhile -- dropping it unloads it, and that was
    /// hundreds of blocks of ground vanishing while flying.
    #[test]
    fn a_node_split_or_merged_since_the_last_search_hides_nothing_behind_it() {
        let registry = registry();
        let world = World::new();
        let surface = world.surface_height(8, 8);
        let before = ChunkCoord::from_world_pos([8.3, surface as f32 + 20.7, 8.1]);
        let known = Scene::around(&world, before, &registry);
        for step in [[1, 0, 0], [0, -2, 0], [0, 2, 0], [-2, 0, 1]] {
            let after = ChunkCoord::new(before.x + step[0], before.y + step[1], before.z + step[2]);
            let now = Scene::around(&world, after, &registry);
            assert!(
                now.nodes.iter().any(|n| !known.links.contains_key(n)),
                "{step:?} split or merged nothing, so this proves nothing"
            );
            let full = visible_nodes(after, &now.nodes, |n| now.links.get(&n).copied());
            // What the streamer knows the moment the camera has moved: the
            // links of everything from before, and nothing of what is new.
            let partial = visible_nodes(after, &now.nodes, |n| known.links.get(&n).copied());
            // Lost is allowed in one place only: new ground at the edge of
            // the region, which nothing drew before -- it is generated as the
            // search reaches it. (Until #423 a node all under the ground's
            // surface was let off as well: "a glimpse into the dark, never
            // open ground". The node under a pit's floor is one of those, and
            // was the low flight's hole.)
            let stand_in_of = |n: NodeKey| stand_in(n, &|k| known.links.get(&k).copied());
            let lost: Vec<NodeKey> = full
                .iter()
                .filter(|n| !partial.contains(n))
                .filter(|&&n| stand_in_of(n).is_some())
                .copied()
                .collect();
            assert!(
                lost.is_empty(),
                "{step:?}: {} of {} visible nodes dropped until the new ones are meshed: {lost:?}",
                lost.len(),
                full.len()
            );
        }
    }

    /// What a streamer knows of a world: the links of every node a search
    /// of its has seen so far, each worked out as a mesh job does.
    struct Streamed<'a> {
        world: &'a World,
        registry: &'a BlockRegistry,
        schedule: &'a [(u32, i32)],
        links: HashMap<NodeKey, NodeLinks>,
    }

    impl<'a> Streamed<'a> {
        fn new(world: &'a World, registry: &'a BlockRegistry, schedule: &'a [(u32, i32)]) -> Self {
            Self {
                world,
                registry,
                schedule,
                links: HashMap::new(),
            }
        }

        /// One search from `camera` on what is known now: what the streamer
        /// asks for the moment the camera is there.
        fn search(&self, camera: ChunkCoord) -> NodeSet {
            // The game's own vertical squash (`VERTICAL_LOD_SQUASH`).
            let desired: NodeSet = desired_nodes_3d(camera, 2, self.schedule)
                .into_iter()
                .collect();
            visible_nodes(camera, &desired, |n| self.links.get(&n).copied())
        }

        /// Search, generate what is seen and not known yet, and search again
        /// until nothing new is seen: what is drawn once the camera has
        /// stood still at `camera`.
        fn settle(&mut self, camera: ChunkCoord) -> NodeSet {
            let blocks = TerrainBlocks::from_registry(self.registry);
            loop {
                let seen = self.search(camera);
                let new: Vec<NodeKey> = seen
                    .iter()
                    .filter(|n| !self.links.contains_key(n))
                    .copied()
                    .collect();
                if new.is_empty() {
                    return seen;
                }
                for n in new {
                    let chunk = self.world.node_at(n, blocks);
                    self.links
                        .insert(n, node_links(chunk.as_ref(), self.registry));
                }
            }
        }

        /// Move the camera to `to` and return the nodes **left out for a
        /// moment**: seen once everything there has loaded, not asked for by
        /// the first search after the move, and standing where something was
        /// drawn until then (new ground at the edge of the region is
        /// generated as the search reaches it, and is no hole: the far
        /// terrain stands there meanwhile). Also returns how many nodes that
        /// first search went through on a guess, per level.
        fn cross(&mut self, to: ChunkCoord) -> (Vec<NodeKey>, [usize; 4]) {
            let known: HashSet<NodeKey> = self.links.keys().copied().collect();
            let drawn_before = |n: NodeKey| stand_in(n, &|k| known.contains(&k).then_some(OPEN));
            let first = self.search(to);
            let mut guessed = [0usize; 4];
            for n in first.iter().filter(|n| !known.contains(n)) {
                if drawn_before(*n).is_some() {
                    guessed[n.level as usize] += 1;
                }
            }
            let settled = self.settle(to);
            let mut lost: Vec<NodeKey> = settled
                .iter()
                .filter(|n| !first.contains(n) && drawn_before(**n).is_some())
                .copied()
                .collect();
            lost.sort();
            (lost, guessed)
        }
    }

    /// **The low flight's hole of 2026-11-21** (`--bench flight --eye 8,120,8
    /// --look 1,-0.15,0.3`, frames 489 to 498 at 1920 x 1080; issue #423).
    ///
    /// Crossing from chunk (12, 5, 3) into (12, 5, 4), the level-1 node
    /// (11, 0, 2) comes inside the level-0 ring and splits. One of its
    /// children, the level-0 node (22, 0, 5), holds five blocks of a pit's
    /// floor in its top row. The first search after the crossing has to ask
    /// for it: the parent leaves when the children that search sees have
    /// arrived, and a child it did not see is then sky until another search
    /// has run.
    ///
    /// The game's own ring for level 0; level 1 only as far as it takes to
    /// hold the parent, so this generates a few thousand nodes and not the
    /// whole render distance.
    #[test]
    fn the_node_under_a_pits_floor_is_asked_for_when_its_parent_splits() {
        let registry = registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        // (Its five columns in a row are the picture tests' land's: the game's caves open
        // no pit so wide.)
        let seed = crate::DEFAULT_SEED;
        let old = crate::WorldGen::over_test_land(seed);
        for (world, gen) in [(World::over_test_land(seed), old)] {
            let (x0, y, z) = crate::worldgen::places::pit_floor(&gen)
                .expect("a pit with a flat floor at the top row of a node");
            let at = ChunkCoord::new(x0.div_euclid(16), y.div_euclid(16), z.div_euclid(16));
            let floor = NodeKey::new(0, [at.x, at.y, at.z]);
            // The pit is there: under an open sky the highest block of these
            // five columns is the node's top row, and the node above them is air.
            for x in x0..x0 + 5 {
                assert!(
                    world.is_solid_at(x, y, z, blocks) && !world.is_solid_at(x, y + 1, z, blocks),
                    "the pit's floor is not at ({x}, {y}, {z})"
                );
            }
            // The eye crosses from ten chunks west, five over and two short of
            // the floor's chunk, one chunk along z (the low flight's, from
            // (12, 5, 3) to (12, 5, 4) for the floor at (22, 0, 5)).
            let (before_at, after_at) = (
                ChunkCoord::new(at.x - 10, at.y + 5, at.z - 2),
                ChunkCoord::new(at.x - 10, at.y + 5, at.z - 1),
            );
            let schedule = [(0u32, 10), (1, 12)];
            let mut streamed = Streamed::new(&world, &registry, &schedule);
            let before = streamed.settle(before_at);
            assert!(
                before.contains(&floor.parent()) && !before.contains(&floor),
                "the parent is not what is drawn before the crossing"
            );
            let first = streamed.search(after_at);
            assert!(
                !first.contains(&floor.parent()),
                "the parent did not split at this crossing"
            );
            assert!(
                first.contains(&floor),
                "the node that holds the pit's floor is not asked for when its parent splits"
            );
            assert!(
                streamed.settle(after_at).contains(&floor),
                "the floor cannot be seen at all, so this proves nothing"
            );
        }
    }

    /// **The first search after a crossing asks for everything that will be
    /// seen there**, wherever something was drawn before.
    ///
    /// The streamer drops a node the moment the nodes replacing it *that
    /// the search sees* have arrived (`cubara-app`'s `can_unload`). So a
    /// node the first search leaves out, and a later one finds, is a hole
    /// for as long as that takes -- ten frames, in the low flight of
    /// 2026-11-21. Camera paths through a seeded set of places in the
    /// default world -- the hills at the origin, on the ground and in the
    /// air, a mountain, and the pit of that flight -- one chunk at a time
    /// along every axis, both ways, so nodes split ahead and merge behind at
    /// every level.
    ///
    /// The rings are the game's in kind and smaller (3, 6, 10 and 16
    /// chunks), so every level splits within a few crossings and a place
    /// costs hundreds of nodes, not ten thousand.
    #[test]
    fn the_first_search_after_a_crossing_leaves_out_nothing_that_was_drawn() {
        let registry = registry();
        let world = World::new();
        let schedule = [(0u32, 3), (1, 6), (2, 10), (3, 16)];
        let ground = |x: i32, z: i32| world.surface_height(x * 16 + 8, z * 16 + 8).div_euclid(16);
        // (chunk column, chunks above the ground there).
        let places = [
            ((0, 0), 0),
            ((0, 0), 4),
            // The steepest of the arena test's seeded columns: a mountain.
            ((336, 213), 1),
            // Above the pit of the low flight.
            ((20, 4), 3),
        ];
        let path = [
            [1, 0, 0],
            [1, 0, 0],
            [1, 0, 0],
            [0, 0, 1],
            [0, -1, 0],
            [1, 0, 0],
            [0, 0, 1],
            [0, 1, 0],
            [-1, 0, 0],
            [-1, 0, 0],
            [0, 0, -1],
            [0, 1, 0],
        ];
        let mut guessed = [0usize; 4];
        for ((x, z), up) in places {
            let mut camera = ChunkCoord::new(x, ground(x, z) + up, z);
            let mut streamed = Streamed::new(&world, &registry, &schedule);
            streamed.settle(camera);
            for step in path {
                camera =
                    ChunkCoord::new(camera.x + step[0], camera.y + step[1], camera.z + step[2]);
                let (lost, on_a_guess) = streamed.cross(camera);
                assert!(
                    lost.is_empty(),
                    "from chunk column ({x}, {z}), stepping {step:?} into {camera:?}: {} nodes are \
                     seen there and not asked for until another search has run: {lost:?}",
                    lost.len()
                );
                for (level, n) in on_a_guess.iter().enumerate() {
                    guessed[level] += n;
                }
            }
        }
        // Levels 0 to 2 split and levels 1 to 3 merge along these paths.
        assert!(
            guessed.iter().all(|&n| n >= 20),
            "nodes searched on a guess, by level: {guessed:?} -- a level hardly split or merged, \
             so this proves little about it"
        );
    }

    /// **Nothing a straight line of sight reaches is left out.** About 1,200
    /// rays each from a camera above the ground, one inside a cave and one high in
    /// the air, through a real world with caves and levels of detail.
    #[test]
    fn every_node_a_line_of_sight_hits_is_visible() {
        let registry = registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let surface = world.surface_height(8, 8);
        // A cave: the first air below the surface near the origin.
        let cave = (0..400)
            .flat_map(|i| {
                let (x, z) = (i % 20, i / 20);
                (surface - 60..surface - 4).map(move |y| [x, y, z])
            })
            .find(|p| !world.is_solid_at(p[0], p[1], p[2], blocks))
            .expect("a cave below the origin");
        // Each camera with the centre of the region it looks at. The last is
        // far outside its region, the way the bench's orbit is.
        let cases = [
            ([8.3, surface as f32 + 6.7, 8.1], None),
            (
                [
                    cave[0] as f32 + 0.37,
                    cave[1] as f32 + 0.41,
                    cave[2] as f32 + 0.53,
                ],
                None,
            ),
            ([5.2, 190.6, -3.3], None),
            ([350.4, 420.3, -280.7], Some(ChunkCoord::new(0, 1, 0))),
        ];

        let mut culled_something = false;
        for (eye, around) in cases {
            let camera = ChunkCoord::from_world_pos(eye);
            let scene = Scene::around(&world, around.unwrap_or(camera), &registry);
            let visible = visible_nodes(camera, &scene.nodes, |n| scene.links.get(&n).copied());
            culled_something |= visible.len() < scene.nodes.len();

            // Every direction on a lattice, nudged off it so no ray runs exactly
            // along an axis or through an edge. The walk does not need them
            // normalised, and this crate keeps floating-point trigonometry out
            // of simulation code (`scripts/check-architecture.sh`, Rule 1).
            let mut dirs = Vec::new();
            for x in -7i32..=7 {
                for y in -7i32..=7 {
                    for z in -7i32..=7 {
                        if x.abs().max(y.abs()).max(z.abs()) == 7 {
                            dirs.push([x as f32 + 0.137, y as f32 + 0.071, z as f32 + 0.229]);
                        }
                    }
                }
            }
            for dir in dirs {
                if let Some(hit) = first_hit(&scene, eye, dir) {
                    assert!(
                        visible.contains(&hit),
                        "eye {eye:?}: a ray along {dir:?} sees {hit:?}, which was culled"
                    );
                }
            }
        }
        assert!(
            culled_something,
            "nothing was culled anywhere, so this proves nothing"
        );
    }

    /// A cube of level-0 nodes around `camera`, each solid rock unless
    /// `links` says otherwise -- and whether a search from `camera` finds a
    /// way out to the sky.
    fn sky_from(camera: ChunkCoord, links: impl Fn(NodeKey) -> Option<NodeLinks>) -> bool {
        let nodes: HashSet<NodeKey> = desired_nodes_3d(camera, 1, &[(0u32, 4)])
            .into_iter()
            .collect();
        assert!(nodes.contains(&NodeKey::containing(camera, 0)));
        search(&[camera], &nodes, links, |_| false).open_to_sky
    }

    const ROCK: NodeLinks = [FaceLinks::NONE; GRAIN * GRAIN * GRAIN];

    /// **Issue #424's rule, on worlds small enough to read.** The far terrain
    /// is drawn for an eye that a line of sight could leave the region from,
    /// by its top or a side; it is not for one shut in.
    #[test]
    fn only_a_way_out_of_the_region_is_open_to_the_sky() {
        let camera = ChunkCoord::new(3, -5, 7);
        let column = |n: NodeKey| n.pos[0] == camera.x && n.pos[2] == camera.z;
        let row = |n: NodeKey| n.pos[1] == camera.y && n.pos[2] == camera.z;

        // Rock on every side.
        assert!(!sky_from(camera, |_| Some(ROCK)), "shut in");
        // A shaft straight up to the top of the region.
        let shaft = |n: NodeKey| {
            Some(if column(n) && n.pos[1] > camera.y {
                OPEN
            } else {
                ROCK
            })
        };
        assert!(sky_from(camera, shaft), "a shaft up");
        // The same shaft, blocked one node short of the top.
        let top = (camera.y + 1..)
            .take_while(|&y| shaft_node_exists(camera, y))
            .last()
            .expect("nodes above the camera");
        let blocked = |n: NodeKey| {
            if n.pos[1] == top {
                Some(ROCK)
            } else {
                shaft(n)
            }
        };
        assert!(!sky_from(camera, blocked), "a shaft that stops short");
        // A tunnel out of a side.
        let tunnel = |n: NodeKey| {
            Some(if row(n) && n.pos[0] < camera.x {
                OPEN
            } else {
                ROCK
            })
        };
        assert!(sky_from(camera, tunnel), "a tunnel out of a side");
        // A shaft down and out of the floor: nothing is drawn below it.
        let pit = |n: NodeKey| {
            Some(if column(n) && n.pos[1] < camera.y {
                OPEN
            } else {
                ROCK
            })
        };
        assert!(!sky_from(camera, pit), "a pit out of the floor");
        // A node nothing is known about may be air.
        let unknown = NodeKey::new(0, [camera.x, camera.y + 1, camera.z]);
        assert!(
            sky_from(camera, |n| (n.level == 0 && n != unknown).then_some(ROCK)),
            "an unknown node next to the camera"
        );
        // ...but not one the search never reaches.
        let unreached = NodeKey::new(0, [camera.x, camera.y + 3, camera.z]);
        assert!(
            !sky_from(camera, |n| (n.level == 0 && n != unreached).then_some(ROCK)),
            "an unknown node behind rock"
        );
        // From outside the region, or with no region, nothing is sure.
        let nodes: HashSet<NodeKey> = desired_nodes_3d(camera, 1, &[(0u32, 4)])
            .into_iter()
            .collect();
        let outside = ChunkCoord::new(camera.x + 40, camera.y, camera.z);
        assert!(search(&[outside], &nodes, |_| Some(ROCK), |_| false).open_to_sky);
        assert!(search(&[camera], &HashSet::new(), |_| Some(ROCK), |_| false).open_to_sky);
    }

    /// A cavern spanning two levels of detail, with rock all round it, is
    /// still shut in: the search carries the answer across a change of level.
    ///
    /// (This does not tell `leaves_region` from "no neighbour found". The two
    /// differ only where a path steps from a coarse node towards finer ones,
    /// which a path that never reverses does not do while detail only
    /// coarsens away from the camera. The check stays because paths are
    /// merged by intersecting what they have taken, and nothing proves a
    /// merged path keeps that property.)
    #[test]
    fn a_coarse_node_beside_finer_ones_is_not_the_edge_of_the_region() {
        let camera = ChunkCoord::new(3, -5, 7);
        let nodes: HashSet<NodeKey> = desired_nodes_3d(camera, 1, &[(0u32, 3), (1, 10)])
            .into_iter()
            .collect();
        // Open: every node wholly within 6 chunks of the camera.
        let near = |n: NodeKey| {
            let (o, e) = (n.chunk_origin(), n.extent_chunks());
            let c = [camera.x, camera.y, camera.z];
            [o.x, o.y, o.z]
                .iter()
                .zip(c)
                .all(|(&lo, c)| lo >= c - 6 && lo + e - 1 <= c + 6)
        };
        let open: Vec<NodeKey> = nodes.iter().copied().filter(|&n| near(n)).collect();
        assert!(
            open.iter().any(|n| n.level == 0) && open.iter().any(|n| n.level == 1),
            "the cavern is all one level, so this proves nothing"
        );
        let sight = search(
            &[camera],
            &nodes,
            |n| Some(if near(n) { OPEN } else { ROCK }),
            |_| false,
        );
        assert!(open.iter().all(|n| sight.nodes.contains(n)));
        assert!(!sight.open_to_sky, "a cavern walled in by rock");
    }

    /// Whether the cube around `camera` has a node at height `y` in the
    /// camera's column.
    fn shaft_node_exists(camera: ChunkCoord, y: i32) -> bool {
        desired_nodes_3d(camera, 1, &[(0u32, 4)])
            .contains(&NodeKey::new(0, [camera.x, y, camera.z]))
    }

    /// **The owner's cave, and its mouth** (issue #424), in the real world:
    /// a room dug out of solid rock under the ground sees no sky, the surface
    /// above it does, and so does the same room once a shaft is dug from it
    /// to the surface -- the cave mouth a depth threshold gets wrong.
    #[test]
    fn a_room_underground_is_shut_in_until_a_shaft_opens_it() {
        let registry = registry();
        let mut world = World::new();
        let gen = crate::WorldGen::new(world.seed());
        let size = Chunk::SIZE as i32;
        let solid_chunk = |c: ChunkCoord| {
            let o = [c.x * size, c.y * size, c.z * size];
            (0..size).all(|x| {
                (0..size).all(|y| (0..size).all(|z| gen.is_solid(o[0] + x, o[1] + y, o[2] + z)))
            })
        };
        // The first chunk under the ground near the origin with rock on all
        // six sides: nothing natural can lead out of a room inside it.
        let room = (0..400)
            .map(|i| {
                let (cx, cz) = (i % 20 - 10, i / 20 - 10);
                let lowest = (0..size)
                    .flat_map(|x| (0..size).map(move |z| (x, z)))
                    .map(|(x, z)| world.surface_height(cx * size + x, cz * size + z))
                    .min()
                    .expect("a chunk has columns");
                ChunkCoord::new(cx, lowest.div_euclid(size) - 2, cz)
            })
            .find(|&c| {
                [
                    [0, 0, 0],
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ]
                .into_iter()
                .all(|d| solid_chunk(ChunkCoord::new(c.x + d[0], c.y + d[1], c.z + d[2])))
            })
            .expect("solid rock under the ground somewhere near the origin");
        let o = [room.x * size, room.y * size, room.z * size];
        for x in 4..12 {
            for y in 4..12 {
                for z in 4..12 {
                    world.set_block(o[0] + x, o[1] + y, o[2] + z, BlockId::AIR);
                }
            }
        }
        let sky = |world: &World, camera: ChunkCoord| {
            let scene = Scene::of(world, camera, &registry, 1, &[(0u32, 4)]);
            search(
                &[camera],
                &scene.nodes,
                |n| scene.links.get(&n).copied(),
                |_| false,
            )
            .open_to_sky
        };
        assert!(!sky(&world, room), "a room in solid rock sees no sky");
        // Standing on the ground above it.
        let surface = world.surface_height(o[0] + 8, o[2] + 8);
        let above = ChunkCoord::from_block(o[0] + 8, surface + 3, o[2] + 8);
        assert!(sky(&world, above), "the surface is under the sky");
        // The shaft: the room's own width, up through everything above it.
        for x in 4..12 {
            for z in 4..12 {
                for y in o[1] + 12..=surface + 2 {
                    world.set_block(o[0] + x, y, o[2] + z, BlockId::AIR);
                }
            }
        }
        assert!(
            sky(&world, room),
            "the same room, with a shaft to the surface"
        );
    }
}
