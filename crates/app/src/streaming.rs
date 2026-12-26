//! Node streaming: decides which nodes should be resident around the camera
//! and drives `cubara_world`'s mesh pool to keep them that way, handing
//! finished geometry to the renderer.
//!
//! This is the piece `cubara-render` itself can no longer do
//! (`ARCHITECTURE.md` §1, issue #38's tracking arc sub-issue #110): its
//! inputs are meshes, origins and a camera, nothing that knows what a
//! `World` or a `NodeKey` is. `cubara-app` is the one crate that depends on
//! both `cubara-render` and `cubara-world`, so the glue lives here.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;

use cubara_render::{Leaving, MeshedNode, NodeId, Renderer};
use cubara_voxel::{BlockRegistry, ChunkCoord};
use cubara_world::light::FactsCache;
use cubara_world::mesh::{sort_batch, BuiltNode, Eye, MeshPool};
use cubara_world::node::{self, node_box, ChunkBox, FastHash, NodeKey, NodeSet};
use cubara_world::visibility;
use cubara_world::TerrainBlocks;
use cubara_world::{World, WorldSnapshot};

use crate::far_streaming::{hole_in_blocks, VoxelBox};
use crate::frame_work::{Count, Laps, Phase};
use crate::late_nodes::Waits;
use crate::threads::{ThreadBudget, SEARCH_THREADS};

/// How many times sooner detail coarsens with height and depth than with
/// horizontal distance (`cubara_world::node::desired_nodes_3d`).
///
/// **There is no vertical band any more.** It used to stream only ±2
/// chunk-layers around the camera, chosen to pass the perf gate by drawing
/// less: build 40 blocks up and the ground stopped existing. The render
/// distance is now the same in every direction, paid for by leaving out
/// covered faces, and only the *detail* falls off faster vertically.
///
/// **Two, measured** (radius 64, `--bench 64 --eye … --squash k`, Windows /
/// RTX 4060; `BENCHMARKS.md`): at the surface 5,603 FPS with `2` against 6,293
/// with `4`, deep underground 5,096 against 6,985. `4` is faster, but caves
/// exist only at full detail and it keeps that only 40 blocks up and down, so
/// the bottom of a shaft you look into turns to solid rock. `2` kept 80.
///
/// **Only beyond the near field** (`cubara_world::node::squashed_gap`, 2026-11-27):
/// height counts once out to 96 blocks, so level 0 is a ball around the eye
/// there -- standing on a peak, the ground 75 blocks down is level 0 too -- and
/// every ring reaches 48 blocks further up and down than this squash alone
/// would put it: level 0 now 128 blocks (`docs/PHASE3_ARCHITECTURE.md` §9.6.2).
pub(crate) const VERTICAL_LOD_SQUASH: i32 = 2;

use crate::ring_schedule::Rings;

/// The distance morph's bands for the game's ring schedule and squash
/// (issue #380's study; `cubara_world::morph`): what the renderer moves
/// each level's vertices to their parent's height over. The tests' short
/// hand: the game and the flights hand theirs over by [`set_lod_bands`].
#[cfg(test)]
pub(crate) fn morph_params() -> cubara_render::MorphParams {
    morph_params_for(node::DEFAULT_RING_SCHEDULE, VERTICAL_LOD_SQUASH)
}

/// The distance morph's bands for any ring schedule and squash.
pub(crate) fn morph_params_for(
    schedule: &node::RingSchedule,
    squash: i32,
) -> cubara_render::MorphParams {
    cubara_render::MorphParams {
        bands: cubara_world::morph::morph_bands(schedule, squash)
            .map(|band| band.map(|b| (b.start, b.end))),
        squash: squash as f32,
        shift: cubara_world::morph::vertical_shift_blocks(squash),
    }
}

/// **The bands a renderer draws and picks its late nodes by**, for a ring
/// schedule, a squash and how detail swaps are shown: `(drawn, late)`.
///
/// - `drawn` ([`cubara_render::Renderer::set_morph`]): the distance morph's
///   bands where the transition is the morph and it was not turned off
///   (`--no-morph`); off otherwise -- dissolving, every level stands at its
///   own heights.
/// - `late` ([`cubara_render::Renderer::set_late_bands`]): the schedule's
///   bands **always**. A coarse node still drawn where the selection has
///   split it is late whatever the frame draws, and the cover pass stands it
///   over what should have replaced it (issue #423). As first written the
///   cover read the drawn bands alone, so under `--transition dither` and
///   `--no-morph` nothing ever stood late and a slow machine showed sky
///   through land again, with no test red.
pub(crate) fn lod_bands(
    schedule: &node::RingSchedule,
    squash: i32,
    morph: bool,
    transition: cubara_render::Transition,
) -> (cubara_render::MorphParams, cubara_render::MorphParams) {
    let bands = morph_params_for(schedule, squash);
    let drawn = if morph && transition == cubara_render::Transition::Morph {
        bands
    } else {
        cubara_render::MorphParams::OFF
    };
    (drawn, bands)
}

/// Hand `renderer` [`lod_bands`]: the one place the game's window and the
/// flight harness set what is morphed and what stands late, so neither can
/// set one and forget the other.
pub(crate) fn set_lod_bands(
    renderer: &mut cubara_render::Renderer,
    schedule: &node::RingSchedule,
    squash: i32,
    morph: bool,
    transition: cubara_render::Transition,
) {
    let (drawn, late) = lod_bands(schedule, squash, morph, transition);
    renderer.set_morph(drawn);
    renderer.set_late_bands(late);
}

/// How far the voxel nodes reach, in chunks: the outer edge of
/// [`node::DEFAULT_RING_SCHEDULE`]'s last (coarsest) ring. Beyond it the far
/// terrain takes over (`crate::far_streaming`).
pub(crate) fn render_radius_chunks() -> i32 {
    node::DEFAULT_RING_SCHEDULE
        .last()
        .expect("the ring schedule is never empty")
        .1
}

/// Whether what `node` joins is worth keeping while `desired` is the render
/// distance.
///
/// What a node joins does not depend on where the camera is, but a node
/// outside the render distance is not worth remembering -- except one level
/// either side of it: a node that has just split or merged is searched through
/// on what is known of the nodes that drew its space before, until its own
/// links arrive (`cubara_world::visibility`'s stand-in). Forgetting the parent
/// the moment it split made the new children walls again, one search later.
fn worth_remembering<S: BuildHasher>(node: NodeKey, desired: &HashSet<NodeKey, S>) -> bool {
    desired.contains(&node)
        || desired.contains(&node.parent())
        || node.each_child().any(|c| desired.contains(&c))
}

/// What joins what inside each node generated so far.
type Links = HashMap<NodeKey, visibility::NodeLinks, FastHash>;

/// The nodes of `links` no longer [`worth_remembering`] while `desired` is
/// the render distance, sorted: what an answer drops (#454 -- worked out on
/// the search thread, so the main thread does not look at every link).
fn links_to_forget<S: BuildHasher>(links: &Links, desired: &HashSet<NodeKey, S>) -> Vec<NodeKey> {
    let mut forget: Vec<NodeKey> = links
        .keys()
        .copied()
        .filter(|&n| !worth_remembering(n, desired))
        .collect();
    forget.sort();
    forget
}

/// The level the selection's octree starts from
/// (`cubara_world::node::desired_nodes_3d`): its coarsest ring's. Each node
/// of it the selection takes, it tiles whole.
const ROOT_LEVEL: u32 = node::DEFAULT_RING_SCHEDULE[node::DEFAULT_RING_SCHEDULE.len() - 1].0;

/// The node of [`ROOT_LEVEL`] that `node` lies in (`node` itself at that
/// level or coarser).
fn root_of(node: NodeKey) -> NodeKey {
    let mut n = node;
    while n.level < ROOT_LEVEL {
        n = n.parent();
    }
    n
}

/// **How far a detail swap slides** (issue #380, R6, decision 2): one
/// vertical cell of the coarser of the two levels it swaps between --
/// `NodeKey::cell_height_blocks`, 1 block at levels 0 to 2, 4 at level 3.
/// The renderer cannot work it out: the level rule is `cubara-world`'s
/// (amendment A).
fn swap_delta(coarser: u32) -> f32 {
    NodeKey::new(coarser, [0, 0, 0]).cell_height_blocks() as f32
}

/// How far below its place each of `arriving` comes in (issue #380,
/// amendment A): its swap's [`swap_delta`] when it replaces a drawn node the
/// selection has moved on from -- a `held` node over its space, coarser (it
/// split) or finer (they merge into it) -- and 0 when it replaces nothing
/// drawn: an edge node new to the render distance, ground first seen, an
/// edit (which the renderer stands at once whatever this says). The
/// coarser of the two sets the delta; the largest, should it replace
/// several.
///
/// Its work is the held nodes times the levels above them, plus the
/// arrivals times theirs -- never a node's descendants, which at level 3
/// are hundreds.
fn rises_of<S: BuildHasher>(arriving: &[NodeKey], held: &HashSet<NodeKey, S>) -> Vec<f32> {
    let mut rise = vec![0.0f32; arriving.len()];
    if held.is_empty() {
        return rise;
    }
    let at: HashMap<NodeKey, usize> = arriving.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    // A held node under an arrival: they merge into it.
    for &h in held {
        let mut up = h;
        while up.level < ROOT_LEVEL {
            up = up.parent();
            if let Some(&i) = at.get(&up) {
                rise[i] = rise[i].max(swap_delta(up.level));
            }
        }
    }
    // A held node over an arrival: it split.
    for (i, &n) in arriving.iter().enumerate() {
        let mut up = n;
        while up.level < ROOT_LEVEL {
            up = up.parent();
            if held.contains(&up) {
                rise[i] = rise[i].max(swap_delta(up.level));
            }
        }
    }
    rise
}

/// How far a drawn node sinks before it leaves (issue #380, amendment A):
/// its swap's [`swap_delta`] when the selection draws its space with other
/// nodes -- finer (it split) or coarser (it merged) -- and 0 when nothing
/// selected does (its space left the render distance), which leaves at once,
/// as every node did before. [`Leaving::UNSEEN`] for one still selected: the
/// search is sure nothing of it can be seen. `tiling` is scratch.
fn sink_of(node: NodeKey, selection: &Selection, tiling: &mut Vec<NodeKey>) -> f32 {
    tiling.clear();
    selection.tiling(node, tiling);
    if tiling.is_empty() {
        return 0.0;
    }
    if tiling.contains(&node) {
        return Leaving::UNSEEN;
    }
    swap_delta(tiling.iter().map(|n| n.level).fold(node.level, u32::max))
}

/// `ids`, each with the sink [`sink_of`] gives it under `selection`: what
/// the renderer is handed to drop.
fn leaving(ids: Vec<NodeId>, selection: &Selection) -> Vec<Leaving> {
    let mut tiling = Vec::new();
    ids.into_iter()
        .map(|id| Leaving {
            id,
            sink: sink_of(NodeKey::new(id.level, id.pos), selection, &mut tiling),
        })
        .collect()
}

/// What a search's answer selected: every node of the render distance
/// around its chunk (`cubara_world::node::desired_nodes_3d`), and the
/// [`ROOT_LEVEL`] nodes it was split down from -- each tiled whole by it.
#[derive(Default)]
struct Selection {
    nodes: NodeSet,
    roots: NodeSet,
}

impl Selection {
    fn of(nodes: impl IntoIterator<Item = NodeKey>) -> Self {
        let nodes: NodeSet = nodes.into_iter().collect();
        let roots = nodes.iter().map(|&n| root_of(n)).collect();
        Self { nodes, roots }
    }

    fn contains(&self, node: &NodeKey) -> bool {
        self.nodes.contains(node)
    }

    /// Whether something selected draws `node`'s space in its place: it is
    /// not selected itself and its root is ([`tiling`](Self::tiling) is not
    /// empty, without working it out).
    fn replaced(&self, node: NodeKey) -> bool {
        !self.nodes.contains(&node) && self.roots.contains(&root_of(node))
    }

    /// Whether `node`'s space has left the render distance: nothing
    /// selected draws it ([`tiling`](Self::tiling) is empty). Its ground
    /// is the far terrain's now ([`NodeStreaming::hand_over`]).
    fn beyond(&self, node: NodeKey) -> bool {
        !self.nodes.contains(&node) && !self.roots.contains(&root_of(node))
    }

    /// **The selected nodes that draw `node`'s space now**, into `out`:
    /// `node` itself; or the one selected node it lies in, however many
    /// levels coarser (it merged); or the selected nodes that lie in it,
    /// however many levels finer (it split); or none, when its space has
    /// left the render distance (its root is not selected).
    ///
    /// Not one level either way, as a swap's replacements were (#262): an
    /// answer can come several chunks after the last one -- a slow machine's
    /// search outrun by the camera (#454) -- and a node whose space went from
    /// level 2 to level 0 between them had no replacement one level away,
    /// so it was let go as though nothing took its place.
    fn tiling(&self, node: NodeKey, out: &mut Vec<NodeKey>) {
        if self.nodes.contains(&node) {
            out.push(node);
            return;
        }
        if !self.roots.contains(&root_of(node)) {
            return;
        }
        let mut up = node;
        while up.level < ROOT_LEVEL {
            up = up.parent();
            if self.nodes.contains(&up) {
                out.push(up);
                return;
            }
        }
        self.below(node, out);
    }

    /// The selected nodes inside `node`, into `out`: no list of its own to
    /// make, for the thousands of held nodes an answer asks about (#492).
    fn below(&self, node: NodeKey, out: &mut Vec<NodeKey>) {
        for child in node.each_child() {
            if self.nodes.contains(&child) {
                out.push(child);
            } else {
                self.below(child, out);
            }
        }
    }
}

/// **What a search's answer is sure is hidden** (#454): what it did not see
/// and that lies nearer its camera's node than the nearest node it met that
/// nothing is known about ([`visibility::Sight::sure_within`]). A search can
/// only say what it reached; this is the part of the rest it can vouch for.
/// When the camera outruns the meshes the unknown is all round it and
/// nothing is sure -- drawn ground stays, seen or not. When the search met
/// no unknown node, everything it did not see is hidden, as before #454.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sure {
    /// The box the search started from ([`visibility::Sight::from`]).
    from: Option<ChunkBox>,
    within: i32,
}

impl Sure {
    /// Nothing is sure: what a streamer knows before its first answer.
    const NOTHING: Sure = Sure {
        from: None,
        within: 0,
    };

    fn of(from: Option<ChunkBox>, sure_within: Option<i32>) -> Self {
        Self {
            from,
            within: sure_within.unwrap_or(i32::MAX),
        }
    }

    /// Whether `node`, not seen (`seen`), is hidden for sure.
    fn hidden<S: BuildHasher>(self, node: NodeKey, seen: &HashSet<NodeKey, S>) -> bool {
        !seen.contains(&node)
            && self
                .from
                .is_some_and(|b| visibility::reach_chunks(b, node) < self.within)
    }
}

/// Record that `node` has just left the selection, if it is worth
/// measuring as a swap at all (design decision 1, issue #378): something
/// selected still draws its space ([`Selection::replaced`]). A node nothing replaces is not a swap and is never
/// added -- it simply leaves. `or_insert` keeps the *first* frame `node` was
/// found stale: a later search re-confirming the same staleness must not
/// reset the clock, or a node held across several searches would only ever
/// show the latest one's short remaining wait.
fn mark_stale<P: BuildHasher>(
    pending: &mut HashMap<NodeKey, u64, P>,
    node: NodeKey,
    selection: &Selection,
    frame: u64,
) {
    if selection.replaced(node) {
        pending.entry(node).or_insert(frame);
    }
}

/// `node` has just unloaded -- its replacement landed, or (checked again,
/// because the visible set can have moved on since it was marked) nothing
/// replaces it any more. Returns the swap lag in frames, `now` minus the
/// frame it was first found stale, when it was a genuine swap; `None` when
/// it was not pending at all (never went stale, or was dropped by
/// [`forget_visible_again`]) or nothing replaces it any more.
fn resolve_swap<P: BuildHasher>(
    pending: &mut HashMap<NodeKey, u64, P>,
    node: NodeKey,
    selection: &Selection,
    now: u64,
) -> Option<u64> {
    let since = pending.remove(&node)?;
    selection.replaced(node).then(|| now - since)
}

/// A node seen visible again before its replacement ever landed was not a
/// swap after all -- the camera came back (issue #378's done-when list).
/// Dropped silently rather than recorded, and rather than left to linger:
/// the next time this node goes stale it starts a fresh clock.
fn forget_visible_again<P: BuildHasher>(
    pending: &mut HashMap<NodeKey, u64, P>,
    selection: &Selection,
) {
    pending.retain(|node, _| !selection.contains(node));
}

/// Whether each of `nodes` can leave the arena this frame without leaving a
/// hole.
///
/// **This is the whole fix for #262.** A node used to be unloaded the moment
/// it left the visible set, while what replaces it was still being meshed on
/// the worker pool -- tens of milliseconds during which nothing at all was
/// drawn there, so walking towards a mountain showed sky through it, over and
/// over as the search re-ran. Waiting costs a few frames of a slightly coarser
/// (or finer) mountain; not waiting costs a hole.
///
/// Drawing both meanwhile is not the alternative: a node and its replacement
/// approximate the same surface, so both in the arena at once is z-fighting
/// rather than a hole. Hence *swap*, in one `apply_node_updates` call.
///
/// **What replaces it is every selected node over its space**, at whatever
/// level ([`Selection::tiling`]) and seen or not (#454): a node whose space
/// went two levels finer between two answers has no replacement one level
/// away, and one whose replacements are not seen yet is not therefore
/// hidden -- a search can only say what it reached. A node nothing selected
/// replaces has left the render distance, and leaves at once.
///
/// **Nor does it leave while a bare node beside it is still loading**
/// (`loading`: the nodes seen and not drawn yet). The nodes replacing this
/// one can show openings it did not: a pit's floor a block lower, a cave it
/// drew shut (issue #423; the low flight's hole of 2026-11-21). The node seen
/// through such an opening may be one nothing has drawn so far -- under the
/// pit's floor, behind the cave's mouth. The search asks for it in the same
/// answer as the replacements (`cubara_world::visibility`'s stand-in), but it
/// replaces nothing, so nothing kept this node drawn until it had arrived:
/// sky in the opening for the frames between. A line of sight leaves this
/// node's space through one of its faces, so the nodes waited for are the
/// ones [`beside`] it, and of those only the [`bare`] ones: a neighbour that
/// is itself a replacement still has the node it replaces drawn in its place.
///
/// **In one pass whose work grows with the nodes and the nodes `loading`,
/// not with their product** (#454: `held` up to 53 ms on the Linux laptop,
/// 3,751 held against 5,900 in flight, and the same scan in every search
/// answer's `leave_or_hold`).
///
/// A node whose replacements are not all drawn stays, and one nothing
/// replaces leaves, without looking at what is loading. Only the rest --
/// the replacements all here -- can be kept by a bare node beside it, and
/// those are found from the loading nodes' side: each is looked up by its
/// faces in a [`FaceIndex`] of them, and [`bare`] is asked only of a loading
/// node beside at least one. Exactly the verdicts of testing every pair.
fn can_unload_each<S: BuildHasher, V: BuildHasher>(
    nodes: &[NodeKey],
    selection: &Selection,
    (seen, sure): (&HashSet<NodeKey, V>, Sure),
    resident: &HashSet<NodeKey, S>,
    loading: &[NodeKey],
) -> Unloads {
    let mut leave = vec![false; nodes.len()];
    let mut blockers = vec![None; nodes.len()];
    let mut waiting = Vec::new();
    let mut tiling = Vec::new();
    for (i, &node) in nodes.iter().enumerate() {
        // Still selected: drawn where it belongs, unless the search is sure
        // nothing of it can be seen.
        if selection.contains(&node) {
            leave[i] = sure.hidden(node, seen);
            continue;
        }
        tiling.clear();
        selection.tiling(node, &mut tiling);
        let missing = |r: &NodeKey| !resident.contains(r) && !sure.hidden(*r, seen);
        if tiling.is_empty() {
            leave[i] = true;
        } else if let Some(&r) = tiling.iter().find(|r| missing(r)) {
            blockers[i] = Some(Blocker::Tile(r));
        } else {
            waiting.push(i);
        }
    }
    let mut work = UnloadWork {
        waiting: waiting.len(),
        ..UnloadWork::default()
    };
    if !waiting.is_empty() {
        let index = FaceIndex::of(waiting.iter().map(|&i| nodes[i]));
        let mut kept: HashMap<NodeKey, NodeKey, FastHash> = HashMap::default();
        let mut found = Vec::new();
        for &n in loading {
            found.clear();
            work.probes += index.for_each_beside(n, |held| found.push(held));
            if !found.is_empty() && bare(n, resident) {
                for &held in &found {
                    kept.entry(held).or_insert(n);
                }
            }
        }
        for i in waiting {
            match kept.get(&nodes[i]) {
                Some(&n) => blockers[i] = Some(Blocker::Beside(n)),
                None => leave[i] = true,
            }
        }
    }
    Unloads {
        leave,
        blockers,
        work,
    }
}

/// **One node that keeps a held node drawn**, as the pass that judged it
/// found: while it still does, the held node need not be judged again (#492).
/// Judging every held node every frame and again in every answer was the
/// larger part of an answer, and 2 ms of every frame of a fast flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blocker {
    /// A node of the selection over its space that is not drawn and may be
    /// seen.
    Tile(NodeKey),
    /// A bare node beside it that is loading.
    Beside(NodeKey),
}

/// [`can_unload_each`]'s verdicts, in the order of the nodes asked about,
/// and what the pass did to reach them.
struct Unloads {
    leave: Vec<bool>,
    /// For each node that stays because of what replaces it or what loads
    /// beside it: one node that says so.
    blockers: Vec<Option<Blocker>>,
    /// Read by the replay and the test of the pass's bound, not the game.
    #[cfg_attr(not(test), allow(dead_code))]
    work: UnloadWork,
}

/// What [`NodeStreaming::take_answer`] leaves the renderer and the pool to
/// do.
struct Answered {
    /// Drawn nodes to drop now.
    unload: Vec<NodeId>,
    /// Nodes to ask the pool for, each with the drawn node that waits for it
    /// ([`requests`]).
    load: Vec<(NodeKey, Option<NodeKey>)>,
}

/// [`NodeStreaming::leave_or_hold`]'s answer.
struct Stale {
    /// Drawn nodes that leave now.
    leave: Vec<NodeKey>,
    /// Drawn nodes kept until what draws their space is drawn.
    hold: Vec<NodeKey>,
    /// Seen, not drawn: to ask for.
    seen: Vec<NodeKey>,
    /// What draws the held nodes' space at the selection's levels, drawn or
    /// not: to ask for, seen or not.
    replacing: NodeSet,
    /// What keeps each of `hold` drawn.
    blocked: HashMap<NodeKey, Blocker, FastHash>,
}

/// What a [`can_unload_each`] pass did: how many nodes had to be checked
/// against the loading ones, and how many indexed nodes the loading ones'
/// faces turned up to be tested with [`beside`] -- the work that used to be
/// every such node times every loading one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct UnloadWork {
    waiting: usize,
    probes: usize,
}

/// The width of a [`FaceIndex`] cell, in chunks: a level-3 node's, the
/// coarsest the ring schedule draws, so a face lies in one cell. Chosen,
/// not derived: any width finds the same nodes (every candidate is tested
/// with [`beside`]); a narrower one files a coarse face under more cells,
/// a wider one tests more candidates per lookup.
const FACE_CELL: i32 = 8;

/// Nodes filed under the faces they could share with another node (#454),
/// so the nodes [`beside`] a given one are found from its own faces instead
/// of by testing every pair.
///
/// Two nodes are beside each other when a face of one lies on the plane of
/// a face of the other, the two facing, and the faces overlap. So each node
/// is filed under its six faces -- the axis, which side, the plane -- and
/// the [`FACE_CELL`] cells its face covers on that plane, and a query looks
/// up, for each of its own faces, the facing faces on the same plane in the
/// cells it covers, and tests what it finds with `beside` itself. Two
/// overlapping faces share a cell, so nothing beside the query is missed,
/// at any two levels -- a held node is from an earlier selection than the
/// nodes in flight, and a bare node beside it can be two levels away (#455),
/// where a walk of the neighbourhood one level either side would miss it.
struct FaceIndex {
    faces: HashMap<FaceKey, Vec<NodeKey>, FastHash>,
}

/// One face plane and one cell of it: the axis the face looks along,
/// whether it is the node's high face on that axis, the plane's coordinate
/// in chunks, and the cell's two coordinates on the plane.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FaceKey {
    axis: u8,
    high: bool,
    plane: i32,
    cell: [i32; 2],
}

impl FaceIndex {
    fn of(nodes: impl IntoIterator<Item = NodeKey>) -> Self {
        let mut faces: HashMap<FaceKey, Vec<NodeKey>, _> = HashMap::default();
        for node in nodes {
            let (lo, hi) = node_box(node);
            for axis in 0..3 {
                for (high, plane) in [(false, lo[axis]), (true, hi[axis])] {
                    face_cells(lo, hi, axis, |cell| {
                        faces
                            .entry(FaceKey {
                                axis: axis as u8,
                                high,
                                plane,
                                cell,
                            })
                            .or_default()
                            .push(node);
                    });
                }
            }
        }
        Self { faces }
    }

    /// Call `f` with every indexed node [`beside`] `node` (a node filed
    /// under several cells can come more than once). Returns how many
    /// indexed nodes were tested.
    fn for_each_beside(&self, node: NodeKey, mut f: impl FnMut(NodeKey)) -> usize {
        let (lo, hi) = node_box(node);
        let mut probes = 0;
        for axis in 0..3 {
            // What lies beside `node` on its high side has its low face on
            // `node`'s high plane, and the other way round.
            for (high, plane) in [(false, hi[axis]), (true, lo[axis])] {
                face_cells(lo, hi, axis, |cell| {
                    let key = FaceKey {
                        axis: axis as u8,
                        high,
                        plane,
                        cell,
                    };
                    for &other in self.faces.get(&key).into_iter().flatten() {
                        probes += 1;
                        if beside(node, other) {
                            f(other);
                        }
                    }
                });
            }
        }
        probes
    }
}

/// The [`FACE_CELL`] cells that the faces looking along `axis` of the box
/// `lo..hi` (chunks) cover, on the plane across that axis.
fn face_cells(lo: [i32; 3], hi: [i32; 3], axis: usize, mut f: impl FnMut([i32; 2])) {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    for cu in lo[u].div_euclid(FACE_CELL)..=(hi[u] - 1).div_euclid(FACE_CELL) {
        for cv in lo[v].div_euclid(FACE_CELL)..=(hi[v] - 1).div_euclid(FACE_CELL) {
            f([cu, cv]);
        }
    }
}

/// Whether the boxes of `a` and `b` share a face: they touch along one axis
/// and overlap along the other two. Sharing only an edge or a corner is not
/// beside -- a line of sight crosses from node to node through faces.
fn beside(a: NodeKey, b: NodeKey) -> bool {
    let ((a0, a1), (b0, b1)) = (node_box(a), node_box(b));
    (0..3).any(|i| {
        (a1[i] == b0[i] || b1[i] == a0[i])
            && (0..3)
                .filter(|&j| j != i)
                .all(|j| a0[j] < b1[j] && b0[j] < a1[j])
    })
}

/// Whether nothing is drawn in `node`'s place while it loads: not the parent
/// it would split from, not a child it would merge from, and not an earlier
/// mesh of its own (a node meshed again after an edit stays drawn). Ground
/// the search has only now reached.
fn bare<S: BuildHasher>(node: NodeKey, resident: &HashSet<NodeKey, S>) -> bool {
    !resident.contains(&node)
        && !resident.contains(&node.parent())
        && !node.each_child().any(|c| resident.contains(&c))
}

/// `to_load`, each with the drawn node that stays until it is there: what
/// the mesh pool is asked for. **The pool works them in `cubara_world::mesh::job_order`**, from
/// where the eye is when a worker takes one, so no order is made here: the
/// pool's is total, and sorting before it was a large part of an answer
/// (#492).
///
/// The drawn node a swap replaces: the parent its children replace, the
/// children's parent itself, or the held node a bare one is beside
/// ([`can_unload_each`]); `None` for ground nothing is drawn of and nothing
/// waits for.
fn requests<S: BuildHasher>(
    to_load: Vec<NodeKey>,
    resident: &HashSet<NodeKey, S>,
    held: &HashSet<NodeKey, S>,
    center: ChunkCoord,
) -> Vec<(NodeKey, Option<NodeKey>)> {
    let waited_for = HeldBeside::new(held, center);
    let swap_of = |n: NodeKey| {
        if resident.contains(&n.parent()) {
            Some(n.parent())
        } else if n.each_child().any(|c| resident.contains(&c)) {
            Some(n)
        } else {
            waited_for.nearest(n)
        }
    };
    to_load.into_iter().map(|n| (n, swap_of(n))).collect()
}

/// The `held` nodes as [`requests`] asks about them: which held node a node
/// is [`beside`], of those one level apart or less (a selection's neighbours
/// differ by at most one level, `cubara_world::node::desired_nodes_3d`), the
/// nearest to `center` if several.
///
/// Looked up from the node's own six faces: the node of its level there, the
/// coarser one that holds that, and the four finer ones against the face. An
/// index over every held node, made afresh in each answer, was 5 ms of an
/// answer with 7,000 held (#492); this asks at most 36 lookups of each node
/// to load.
struct HeldBeside<'a, S> {
    held: &'a HashSet<NodeKey, S>,
    center: ChunkCoord,
}

impl<'a, S: BuildHasher> HeldBeside<'a, S> {
    fn new(held: &'a HashSet<NodeKey, S>, center: ChunkCoord) -> Self {
        Self { held, center }
    }

    /// The held node `node` is beside, one level apart or less, nearest
    /// first ([`node::sort_nearest_first`]'s order); `None` if none.
    fn nearest(&self, node: NodeKey) -> Option<NodeKey> {
        if self.held.is_empty() {
            return None;
        }
        let key = |h: NodeKey| (node::node_dist_sq(h, self.center), h);
        let mut best: Option<NodeKey> = None;
        let mut offer = |h: NodeKey| {
            if self.held.contains(&h) && best.is_none_or(|b| key(h) < key(b)) {
                best = Some(h);
            }
        };
        let parent = node.parent();
        for axis in 0..3 {
            for step in [-1, 1] {
                let mut pos = node.pos;
                pos[axis] += step;
                let same = NodeKey::new(node.level, pos);
                offer(same);
                // Inside the node's own parent there is no coarser neighbour
                // across this face.
                if same.parent() != parent {
                    offer(same.parent());
                }
                // The finer ones on `same`'s side that faces the node.
                let faces = i32::from(step < 0);
                same.each_child()
                    .filter(|c| c.pos[axis] & 1 == faces)
                    .for_each(&mut offer);
            }
        }
        best
    }
}

/// **Whether the voxels draw everything the stand-in over the strip draws**,
/// so it can go (the box grows back, [`next_far_hole`]): the search's view
/// is final -- it holds where the eye is, none running, no links arrived
/// since the last one started (`search.pending`) -- and every node that
/// `may_show` by it is `drawn`.
///
/// Only then: the stand-in draws all of the strip's ground, the voxels only
/// what the search sees, and a search not yet final has not seen all it
/// will. A node being meshed anywhere -- seen, its links not known -- hides
/// whatever lies behind it from the search, the strip's nodes included.
/// Letting the stand-in go once the nodes seen *so far* inside the strip
/// were drawn left ground the stand-in had drawn drawn by nothing, until
/// the next search found the nodes behind and they were meshed: the low
/// flight's hole at t 11.15 s, pixel (530, 369) (#454), and what the owner
/// ruled out on 2026-11-29 at any speed -- "als een traag proces
/// doorschijnende pixels oplevert, is dat niet goed". Waiting costs only
/// the stand-in staying up behind the drawn nodes a little longer.
fn strip_drawn(
    search: SearchState,
    may_show: impl IntoIterator<Item = NodeKey>,
    drawn: impl Fn(NodeKey) -> bool,
) -> bool {
    search.here && !search.pending && may_show.into_iter().all(drawn)
}

/// A box in blocks, `(min, max)` with `max` exclusive: what the streamer
/// reports a node's, or the far hole's, extent as to a measurement.
pub type BlockBox = ([f32; 3], [f32; 3]);

/// The far terrain's next hole: `prev` cut down to `want` at once, and grown
/// to all of `want` only once `drawn(kept)` says the voxels draw what lies
/// outside `kept` -- or at once when nothing of `prev` is kept (a first frame,
/// a jump). See [`NodeStreaming::voxel_box`].
pub(crate) fn next_far_hole(
    prev: ([i32; 3], [i32; 3]),
    want: ([i32; 3], [i32; 3]),
    drawn: impl FnOnce(([i32; 3], [i32; 3])) -> bool,
) -> ([i32; 3], [i32; 3]) {
    let kept = intersect(prev, want);
    if kept == EMPTY || kept == want || drawn(kept) {
        want
    } else {
        kept
    }
}

/// **The far terrain's next hole while the voxels' box loads from nothing**
/// (issue #465: the first frame, or a jump such as F4 out of Spectator or
/// `/tp` that keeps none of the old box): the hole opens **behind the
/// voxels' completed frontier**, and grows with it.
///
/// [`next_far_hole`] used to hand the whole new box to the voxels the
/// moment nothing of the old one was kept. The far terrain is cached and
/// cheap and was complete outside it within half a second, while the voxels
/// filled the box from the camera outward over seconds: the horizon drawn
/// round an empty box, the owner's layers loading one behind the other. Now
/// the far terrain stays drawn inside the box, at its own selection -- finer
/// the nearer the eye, as everywhere -- and gives way only where the voxels
/// draw:
///
/// - `frontier`, the box round the camera inside which the voxels draw all
///   they will (`frontier_box`), cut to `want`, is the hole -- once it
///   holds what the hole already was. It never shrinks but with `want`.
/// - `drawn(kept)` -- the search final, all it sees drawn ([`strip_drawn`])
///   -- hands over all of `want`, as for a strip.
///
/// Returns the hole, and whether the box is still opening this way: once it
/// is all of `want`, a move of the box is a strip's hand-over again
/// ([`next_far_hole`], #318), untouched by this.
pub(crate) fn opening_far_hole(
    prev: ([i32; 3], [i32; 3]),
    want: ([i32; 3], [i32; 3]),
    frontier: impl FnOnce() -> ([i32; 3], [i32; 3]),
    drawn: impl FnOnce(([i32; 3], [i32; 3])) -> bool,
) -> (([i32; 3], [i32; 3]), bool) {
    let kept = intersect(prev, want);
    if kept == want || drawn(kept) {
        return (want, false);
    }
    let reached = intersect(frontier(), want);
    let hole = if reached != EMPTY && (kept == EMPTY || contains(reached, kept)) {
        reached
    } else {
        kept
    };
    (hole, hole != want)
}

/// Whether a move from the hole `prev` to the box `want` starts from
/// nothing: none of the old box is kept (a first frame, a jump), so there is
/// no strip to stand in for and the box opens behind the voxels
/// ([`opening_far_hole`]).
pub(crate) fn far_hole_starts_over(prev: ([i32; 3], [i32; 3]), want: ([i32; 3], [i32; 3])) -> bool {
    intersect(prev, want) == EMPTY
}

/// **Whether the camera has jumped out of the voxels' box** (#465): its
/// chunk lies outside `last`, the box the voxels wanted the frame before
/// ([`EMPTY`] before there was one: no jump). The two boxes may still share
/// a sliver -- they do up to 2.2 km -- but it does not hold the camera, and
/// the hole is one box: it cannot be that sliver and open round the camera
/// as well. So the hole starts over, and what is drawn of the old box is
/// given back to the far terrain ([`NodeStreaming::give_back`]).
///
/// **Movement is never one**, however slow the machine. The box reaches the
/// last ring past the camera on every side, 1,024 blocks, and one frame
/// moves the player five ticks at most (`Game::advance`): two blocks at his
/// fastest flight. `last` is the box *wanted*, not the hole: a flight that
/// outruns the mesh workers does leave the hole behind, with voxels drawn
/// all round the camera.
pub(crate) fn jumped(last: ChunkBox, camera: ChunkCoord) -> bool {
    let c = [camera.x, camera.y, camera.z];
    last != EMPTY && !contains(last, (c, c.map(|v| v + 1)))
}

/// The step, in chunks, the frontier opens the far hole by
/// (`frontier_box`): a level-1 node. Every move of the hole is a new
/// selection of the far terrain and a new prefetch round it, so it does
/// not move for every chunk -- and the rings are round, so the box inside
/// a finished ring is about 0.7 of its radius (7, 12 and 22 chunks for
/// levels 0 to 2): a coarser step would skip level 0's altogether. Chosen,
/// not derived; what a move costs the far worker is not measured apart.
const FRONTIER_STEP: i32 = 2;

/// **The cube the frontier was** (replaced by [`grow_frontier`], which the
/// tests hold to it): the box, in chunks, of the camera's
/// node `camera` grown `within` chunks across the ground on every side and
/// `within / VERTICAL_LOD_SQUASH` up and down -- the shape of the rings the
/// voxels load in -- with `within` cut down to a whole [`FRONTIER_STEP`].
/// `within` is how far out nothing the voxels will draw of the ground is
/// missing ([`frontier_gap`]): the nearest of the nodes the search could
/// not see through and of the nodes it sees that are not drawn yet.
/// [`EMPTY`] under one step.
#[cfg(test)]
fn frontier_box(camera: NodeKey, within: i32) -> ([i32; 3], [i32; 3]) {
    let within = within / FRONTIER_STEP * FRONTIER_STEP;
    if within <= 0 {
        return EMPTY;
    }
    let (lo, hi) = node_box(camera);
    let by = [within, within / VERTICAL_LOD_SQUASH, within];
    (
        [0, 1, 2].map(|a| lo[a].saturating_sub(by[a])),
        [0, 1, 2].map(|a| hi[a].saturating_add(by[a])),
    )
}

/// How far `node` lies from the camera's node `camera`, in the frontier's
/// measure (`frontier_box`, #465): its gap in chunks across the ground,
/// or [`VERTICAL_LOD_SQUASH`] times its gap up or down, whichever is more
/// (0 where the boxes touch or overlap) -- so a box of that size does not
/// reach it. `None` if it holds no height ground can have
/// (`far::ground_range`).
///
/// A search never turns back on an axis (`visibility::Sight::sure_within`):
/// what it reaches through a node lies as far out as that node on every
/// axis, so outside any box the node is outside of. And what it reaches
/// through a node over all the ground is higher still: no ground, which is
/// all the far terrain draws.
///
/// Squashed as the rings are: the nodes over and under the camera turn
/// coarse within a few chunks, and are meshed with their rings, last. In
/// plain chunks they held the frontier at those few chunks until the whole
/// box was drawn; measured this way a ring's nodes over the camera are as
/// far as its nodes beside it.
fn frontier_gap(camera: NodeKey, node: NodeKey) -> Option<i32> {
    let (lo, hi) = cubara_world::far::ground_range();
    let (min, max) = node_box(node);
    if (max[1] * 16) as f64 <= lo || hi <= (min[1] * 16) as f64 {
        return None;
    }
    let (c_min, c_max) = node_box(camera);
    let gap = |a: usize| (min[a] - c_max[a]).max(c_min[a] - max[a]).max(0);
    Some(
        gap(0)
            .max(gap(2))
            .max(gap(1).saturating_mul(VERTICAL_LOD_SQUASH)),
    )
}

/// Where a side of the far hole may stand ([`grow_frontier`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lines {
    /// Whole [`FRONTIER_STEP`]s from the camera's node, single chunks up and
    /// down: a box that opens round it.
    FromCamera,
    /// The grid of nodes this many chunks wide, the selection's coarsest: no
    /// node lies across a side there, and a strip is made of them.
    Grid(i32),
}

impl Lines {
    /// The line at or before `at` going out along `axis` from `from`, a side
    /// of the camera's node (`up`: the high one).
    fn before(self, axis: usize, from: i32, at: i32, up: bool) -> i32 {
        let out = if up { 1 } else { -1 };
        match self {
            Self::FromCamera => {
                let step = if axis == 1 { 1 } else { FRONTIER_STEP };
                from + (at - from) / step * step
            }
            Self::Grid(wide) => out * (out * at).div_euclid(wide) * wide,
        }
    }
}

/// Whether `node`'s ground is drawn though `node` is not: by a node it lies
/// in, or by all of the eight that lie in it. A change of detail on its way
/// -- those stay drawn until `node` replaces them ([`can_unload_each`]) --
/// and no ground the far terrain has to draw.
fn drawn_in_its_place<S: BuildHasher>(node: NodeKey, resident: &HashSet<NodeKey, S>) -> bool {
    let mut up = node;
    while up.level < ROOT_LEVEL {
        up = up.parent();
        if resident.contains(&up) {
            return true;
        }
    }
    node.level > 0 && node.each_child().all(|c| resident.contains(&c))
}

/// **The voxels' completed frontier, a side at a time** (#465): the box in
/// `want` that holds `core` and no node of `missing` outside `kept` -- the
/// undrawn nodes the search sees and the ones it could not see through --
/// each side grown for itself. `frontier_box` is a cube as wide as the
/// nearest missing node in *any* direction: one node missing six chunks off
/// held the other five sides at six, and a search that found a nearer one
/// no longer held the hole as it was, which stalled it on every side.
///
/// Start from `want`. The missing nodes nearest first ([`frontier_gap`],
/// then key): one that reaches into the box outside `kept` cuts it on the
/// axis, among those it lies beside the core on, where it is furthest from
/// the camera's node (a chunk up or down counted as [`VERTICAL_LOD_SQUASH`]
/// across), the side going in to its near edge, rounded down to
/// [`FRONTIER_STEP`] chunks from the camera's node (one on the vertical
/// axis, where the cube of `frontier_box` is `within / VERTICAL_LOD_SQUASH`)
/// and never into the core.
///
/// The core is `kept`, or the camera's node where there is none (a first
/// frame, a jump). Where the camera's node lies outside `kept` it is the
/// hull of both -- the box must hold the camera's node, or "a search never
/// turns back on an axis" says nothing of it -- and if a missing node lies
/// in the hull outside `kept`, the hole stays `kept` this frame.
///
/// **Where the cube of `frontier_box` holds the core, this holds the cube**
/// (cut to `want`): a node is cut on its largest gap, which is its
/// [`frontier_gap`], never less than the cube's `within`. Where the cube did
/// not hold the core the hole stood still, and this holds the core: so it
/// is never the smaller of the two. And where the camera's node is not in
/// `kept` it is [`EMPTY`] where the cube is: under one step.
///
/// A node of `kept` that is not drawn holds no side: what lies behind it has
/// been seen, or is in `missing` itself ([`SearchDone::behind`]).
///
/// The sides stand on `lines`.
fn grow_frontier(
    camera: NodeKey,
    kept: ChunkBox,
    want: ChunkBox,
    missing: &[NodeKey],
    lines: Lines,
) -> ChunkBox {
    let cam = node_box(camera);
    let holds = kept != EMPTY && contains(kept, cam);
    let within = nearest_frontier_gap(camera, missing.iter().copied());
    if !holds && within < FRONTIER_STEP {
        return EMPTY;
    }
    let core = match kept {
        EMPTY => cam,
        _ if holds => kept,
        _ => {
            let both = hull(kept, cam);
            let outside = |n: &NodeKey| {
                let nb = node_box(*n);
                intersect(nb, both) != EMPTY && intersect(nb, kept) == EMPTY
            };
            if missing.iter().any(outside) {
                return kept;
            }
            both
        }
    };
    let mut nodes: Vec<(i32, NodeKey)> = missing
        .iter()
        .filter_map(|&n| frontier_gap(camera, n).map(|gap| (gap, n)))
        .collect();
    nodes.sort_unstable();
    let mut b = want;
    for (_, n) in nodes {
        let nb = node_box(n);
        if b == EMPTY {
            break;
        }
        if intersect(nb, b) == EMPTY || (kept != EMPTY && intersect(nb, kept) != EMPTY) {
            continue;
        }
        // Per axis: how far the node is from the camera's node, scaled as
        // the box is, and whether it lies beside the core on that axis.
        let cut = [0usize, 2, 1]
            .into_iter()
            .filter(|&a| nb.0[a] >= core.1[a] || nb.1[a] <= core.0[a])
            .max_by_key(|&a| {
                let gap = (nb.0[a] - cam.1[a]).max(cam.0[a] - nb.1[a]).max(0);
                (
                    gap * if a == 1 { VERTICAL_LOD_SQUASH } else { 1 },
                    std::cmp::Reverse(a),
                )
            });
        let Some(a) = cut else { continue };
        if nb.0[a] >= core.1[a] {
            let at = lines.before(a, cam.1[a], nb.0[a], true);
            b.1[a] = b.1[a].min(at.max(core.1[a]));
        } else {
            let at = lines.before(a, cam.0[a], nb.1[a], false);
            b.0[a] = b.0[a].max(at.min(core.0[a]));
        }
        if !(0..3).all(|i| b.0[i] < b.1[i]) {
            b = EMPTY;
        }
    }
    b
}

/// The smallest box round `a` and `b`.
fn hull(a: ChunkBox, b: ChunkBox) -> ChunkBox {
    (
        [0, 1, 2].map(|i| a.0[i].min(b.0[i])),
        [0, 1, 2].map(|i| a.1[i].max(b.1[i])),
    )
}

/// **The frontier box cut back until no node of `nodes` lies across a side
/// of it** (issue #465, the clip): every node is in the box whole or out of
/// it whole, so "the voxels inside the box, the far terrain outside it" can
/// be said node by node -- a node is drawn or it is not
/// ([`veiled_on_arrival`]) -- and nothing has to be cut through a mesh.
///
/// `nodes` is the selection, which tiles the render distance. A node across
/// a side is outside `core` -- the part of the box that must stay: the hole
/// as it is, or the camera's node before there is one -- on some axis, and
/// the box is cut back to the node's near edge on the axis that costs the
/// least (a chunk up or down counted as [`VERTICAL_LOD_SQUASH`] across, as
/// the box is that much lower than it is wide). Every cut of one pass is
/// worked out against the same box, so the answer does not depend on the
/// order the nodes come in; then again, until a pass cuts nothing.
///
/// `core` itself has no node across a side when it was cut back by this
/// for the same selection, so a box that holds it is cut back to a box that
/// holds it: the hole only grows ([`opening_far_hole`]). A node across the
/// box that reaches into `core` -- a selection that changed under the hole,
/// the eye having crossed a chunk while the box opens -- cannot be cut out
/// and is left across the side; such a node is drawn whole
/// ([`reaches`]), never hidden where the far terrain has given way.
fn cut_to_nodes(
    frontier: ([i32; 3], [i32; 3]),
    core: ([i32; 3], [i32; 3]),
    nodes: impl Iterator<Item = NodeKey> + Clone,
) -> ([i32; 3], [i32; 3]) {
    let mut b = frontier;
    while b != EMPTY {
        let mut next = b;
        for n in nodes.clone() {
            let nb = node_box(n);
            if intersect(nb, b) == EMPTY || contains(b, nb) {
                continue;
            }
            // The cuts that leave `core` whole: on each axis the node lies
            // beside it, the side moved in to the node's near edge. One
            // through the side the node sticks out of comes first: the
            // nodes beside this one along that side stick out of it too,
            // so that side moves whatever is cut for this node.
            let cost =
                |a: usize, chunks: i32| chunks * if a == 1 { VERTICAL_LOD_SQUASH } else { 1 };
            let cut = [0usize, 2, 1]
                .into_iter()
                .filter_map(|a| {
                    if nb.0[a] >= core.1[a] {
                        let through = nb.1[a] > b.1[a];
                        Some((!through, cost(a, b.1[a] - nb.0[a]), a, true, nb.0[a]))
                    } else if nb.1[a] <= core.0[a] {
                        let through = nb.0[a] < b.0[a];
                        Some((!through, cost(a, nb.1[a] - b.0[a]), a, false, nb.1[a]))
                    } else {
                        None
                    }
                })
                .min_by_key(|&(elsewhere, cost, ..)| (elsewhere, cost))
                .map(|(_, cost, a, high, at)| (cost, a, high, at));
            match cut {
                Some((_, a, true, at)) => next.1[a] = next.1[a].min(at),
                Some((_, a, false, at)) => next.0[a] = next.0[a].max(at),
                None => {}
            }
        }
        if next == b {
            break;
        }
        b = if (0..3).all(|a| next.0[a] < next.1[a]) {
            next
        } else {
            EMPTY
        };
    }
    b
}

/// **A patch the far terrain draws with quads wider than a chunk**, across
/// the ground in chunks: its low corner, its width and one quad's
/// (`FarStreaming::coarse_quads`). What [`ragged_margin`] needs of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FarQuads {
    pub min: [i32; 2],
    pub size: i32,
    pub quad: i32,
}

/// A piece of ground, in chunks: `(min, max)` across x and z.
type Ground = ([i32; 2], [i32; 2]);

/// **The quads of the far terrain that a side of `hole` runs through**, as
/// ground in chunks, in order and each once: where the far terrain cannot
/// be relied on to draw the ground. Empty when every side is on the lines
/// of every patch of `far` it crosses.
///
/// The far terrain gives way a quad at a time (`cubara_render::far::place`).
/// A quad the hole's side runs through is neither in the hole nor out of
/// it: its corners inside are moved as for a quad in the hole, and what the
/// far terrain draws of that quad *outside* the hole is not the ground any
/// more. The settled box has its sides on the lines of every quad drawn
/// beside it; a box that opens after a jump has them where the voxels have
/// got to, through the patches the far terrain still draws for an eye
/// kilometres away -- quads of 128 and 512 blocks, coarser the longer the
/// jump -- until their finer replacements are generated. Until the veil
/// (#465) the voxels meshed beyond the hole covered that; veiled, they
/// left it open: the lead's bench of the 20 km jump, 9 of 558 frames with
/// a nearer band holed behind a farther one. So a node over such a quad is
/// not veiled ([`over_cut_quad`]): the voxels are drawn there as they were
/// before the veil, over whatever the far terrain makes of it.
fn cut_quads(hole: ChunkBox, far: &[FarQuads]) -> Vec<Ground> {
    let mut cut = Vec::new();
    if hole == EMPTY {
        return cut;
    }
    for p in far {
        // `a`: the axis a side is on; `o`: the one it runs along.
        for (i, (a, o)) in [(0usize, 2usize), (2, 0)].into_iter().enumerate() {
            let (run_lo, run_hi) = (p.min[1 - i], p.min[1 - i] + p.size);
            if run_lo >= hole.1[o] || run_hi <= hole.0[o] {
                continue;
            }
            let (lo, hi) = (p.min[i], p.min[i] + p.size);
            let under = |c: i32, from: i32| from + (c - from).div_euclid(p.quad) * p.quad;
            // The quads along the side: the hole's run, out to quad lines.
            let run = (
                under(hole.0[o], run_lo).max(run_lo),
                (under(hole.1[o] - 1, run_lo) + p.quad).min(run_hi),
            );
            for c in [hole.0[a], hole.1[a]] {
                let line = under(c, lo);
                if lo < c && c < hi && line != c {
                    let (mut min, mut max) = ([0; 2], [0; 2]);
                    (min[i], max[i]) = (line, line + p.quad);
                    (min[1 - i], max[1 - i]) = run;
                    cut.push((min, max));
                }
            }
        }
    }
    cut.sort();
    cut.dedup();
    cut
}

/// Whether `node` stands over one of the quads `cut` ([`cut_quads`]).
fn over_cut_quad(cut: &[Ground], node: NodeKey) -> bool {
    let (min, max) = node_box(node);
    cut.iter()
        .any(|&(lo, hi)| min[0] < hi[0] && lo[0] < max[0] && min[2] < hi[1] && lo[1] < max[2])
}

/// Whether `node` reaches into the box `hole` (both in chunks): some of
/// its space is ground the far terrain has given way on.
fn reaches(hole: ([i32; 3], [i32; 3]), node: NodeKey) -> bool {
    intersect(hole, node_box(node)) != EMPTY
}

/// **Whether a mesh that arrives is uploaded behind the veil** (issue #465,
/// `cubara_render::Veil`): while the box opens after a jump and the far
/// terrain is drawn (`opening`), a node that does not reach into the far
/// terrain's hole is on ground the far terrain still draws, and drawing it too is two drawers of one piece
/// of ground -- a far quad's top standing in front of the finer voxels
/// behind it. So it is uploaded and not drawn, until the hole reaches it
/// ([`NodeStreaming::unveil`]): the voxels drawn only inside the frontier
/// box, the far terrain only outside it.
///
/// `hidden` is whether nothing of the node has been drawn so far -- it is
/// new, or veiled already. A node that has been drawn stays drawn (§9.13),
/// whatever the hole does: a mesh that replaces a drawn node's own (an
/// edit) is never veiled.
fn veiled_on_arrival(
    opening: bool,
    hole: ([i32; 3], [i32; 3]),
    node: NodeKey,
    hidden: bool,
) -> bool {
    opening && hidden && !reaches(hole, node)
}

/// [`frontier_gap`] to the nearest of `nodes`; `i32::MAX` if there is none.
fn nearest_frontier_gap(camera: NodeKey, nodes: impl IntoIterator<Item = NodeKey>) -> i32 {
    nodes
        .into_iter()
        .filter_map(|n| frontier_gap(camera, n))
        .min()
        .unwrap_or(i32::MAX)
}

/// How many frames arriving meshes wait before another search is started
/// (issue #465): [`VISIBILITY_EVERY_FRAMES`], but **none while the box
/// opens after a jump** (`opening`). Ground nothing is known about is seen
/// but not searched through, so after a jump the visible set grows one wave
/// of meshes per search -- some fifty of them -- and at one search every
/// ten frames the mesh workers sat idle a quarter of the time. Still one
/// search at a time (`searching`); only for the loading period.
fn search_every(opening: bool) -> u32 {
    if opening {
        1
    } else {
        VISIBILITY_EVERY_FRAMES
    }
}

/// A box with nothing in it.
const EMPTY: ([i32; 3], [i32; 3]) = ([0; 3], [0; 3]);

/// **How far out the frame draws land, in blocks: where the edge fog ends**
/// (issue #491 decision 1). The voxels' edge until the far terrain is drawn
/// there, then as far as the far terrain is drawn without a gap
/// (`FarStreaming::drawn_to`): its whole reach at rest, which is where the
/// fog has ended since the far terrain existed.
///
/// The one place this is decided (Rule 5), beside the far terrain's hole
/// ([`next_far_hole`]), which is the same question asked of the voxels. Fog
/// set for the far terrain's reach while none of it was drawn left the
/// voxels' box ending in a straight line against the sky, about a kilometre
/// out, for as long as a fresh world's far terrain took to load (the owner,
/// 2026-12-05).
pub(crate) fn drawn_reach(voxel_edge: f32, far_drawn_to: f64) -> f32 {
    (far_drawn_to as f32).max(voxel_edge)
}

/// How fast the fog follows [`drawn_reach`]: the rate of a critically
/// damped spring, per second. At 4 it is nine tenths of the way in a
/// second and at rest in under three.
const FOG_FOLLOW_PER_S: f64 = 4.0;

/// The longest step the fog moves by in one frame. A frame longer than
/// this is a hitch -- the far terrain arriving is exactly when one happens
/// -- and the fog takes it as this long, so the frame after a hitch does
/// not show the fog somewhere else.
const FOG_LONGEST_STEP: std::time::Duration = std::time::Duration::from_millis(100);

/// How near its target, as a fraction of the radius (and of it per
/// second), the fog counts as there: it then is, exactly.
const FOG_AT_REST: f64 = 1.0e-3;

/// **The edge fog's radius on its way to what is drawn** (issue #491
/// decision 1: "it moves out smoothly over a short time, never as a
/// one-frame change"): a critically damped spring on the radius's
/// logarithm, so each second multiplies the radius by as much as the last
/// -- it has a kilometre to 262 km to cross, and a straight line would have
/// left the voxels in the first hundredth of it.
///
/// **A value, stepped by the time handed in** ([`step`](Self::step)): no
/// clock is read and nothing is kept but this (Rules 1 and 2). The step is
/// the spring's exact solution over `dt`, not an approximation of it, so
/// the fog is where it is whatever frames the time was cut into -- and a
/// target that moves under it, as it does while a cold start's patches
/// arrive nearest first, bends the path without starting it again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FogFade {
    /// The radius's natural logarithm now, and its rate per second.
    ln_now: f64,
    ln_per_s: f64,
    /// The radius it is on its way to, in blocks.
    to: f32,
}

impl FogFade {
    /// At rest at `radius` blocks.
    pub(crate) fn at(radius: f32) -> Self {
        Self {
            ln_now: Self::ln(radius),
            ln_per_s: 0.0,
            to: radius,
        }
    }

    fn ln(radius: f32) -> f64 {
        f64::from(radius.max(1.0)).ln()
    }

    /// This fade `dt` later, on its way to `drawn` blocks.
    pub(crate) fn step(self, drawn: f32, dt: std::time::Duration) -> Self {
        let target = Self::ln(drawn);
        let t = dt.min(FOG_LONGEST_STEP).as_secs_f64();
        let w = FOG_FOLLOW_PER_S;
        // x'' = -2w x' - w^2 (x - target), solved: with d the distance to
        // the target, d(t) = (d0 + (v0 + w d0) t) e^(-wt).
        let d0 = self.ln_now - target;
        let c = self.ln_per_s + w * d0;
        let decay = (-w * t).exp();
        let d = (d0 + c * t) * decay;
        let v = (self.ln_per_s - c * w * t) * decay;
        // There, or past it (a target that came back toward a moving fog):
        // at rest on it. The fog never ends beyond what it is heading for.
        let arrived = d.abs() < FOG_AT_REST && v.abs() < FOG_AT_REST;
        if arrived || d * d0 <= 0.0 {
            return Self::at(drawn);
        }
        Self {
            ln_now: target + d,
            ln_per_s: v,
            to: drawn,
        }
    }

    /// Whether it has arrived: the fog is where the drawn land ends.
    pub(crate) fn at_rest(self) -> bool {
        self.ln_per_s == 0.0 && self.ln_now == Self::ln(self.to)
    }

    /// The radius now, in blocks: exactly the target's once at rest.
    pub(crate) fn now(self) -> f32 {
        if self.at_rest() {
            self.to
        } else {
            self.ln_now.exp() as f32
        }
    }

    /// What the renderer fogs this frame with (`cubara_render::FogReach`):
    /// the radius now, and for the mesh pipeline's constants the radius it
    /// rests at -- or, on its way, `farthest`, the farthest any fade ends:
    /// one pipeline for every frame of every fade, and its fog never the
    /// thicker of the two.
    pub(crate) fn reach(self, farthest: f32) -> cubara_render::FogReach {
        cubara_render::FogReach {
            now: self.now(),
            steady: if self.at_rest() {
                self.to
            } else {
                farthest.max(self.to)
            },
        }
    }
}

/// The overlap of two boxes; [`EMPTY`] when there is none.
fn intersect(a: ([i32; 3], [i32; 3]), b: ([i32; 3], [i32; 3])) -> ([i32; 3], [i32; 3]) {
    let min = [0, 1, 2].map(|i| a.0[i].max(b.0[i]));
    let max = [0, 1, 2].map(|i| a.1[i].min(b.1[i]));
    if (0..3).all(|i| min[i] < max[i]) {
        (min, max)
    } else {
        EMPTY
    }
}

#[cfg(test)]
fn overlaps(a: ([i32; 3], [i32; 3]), b: ([i32; 3], [i32; 3])) -> bool {
    (0..3).all(|i| a.0[i] < b.1[i] && b.0[i] < a.1[i])
}

fn contains(outer: ([i32; 3], [i32; 3]), inner: ([i32; 3], [i32; 3])) -> bool {
    (0..3).all(|i| outer.0[i] <= inner.0[i] && inner.1[i] <= outer.1[i])
}

pub(crate) fn to_node_id(node: NodeKey) -> NodeId {
    NodeId {
        level: node.level,
        pos: node.pos,
    }
}

/// Which model (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R2, issue #332
/// decision 3, #433) a node at `level` would draw its trees with: the real
/// oak at levels 1-2, its silhouette from level 3 up. Level 0 never matters -- it has no
/// trees to convert (`cubara_world::mesh::build_node` only populates
/// `BuiltNode::trees` at `level >= 1`) -- so this is total rather than an
/// `Option`, for the simplicity of always having an answer to plug into
/// [`MeshedNode::tree_model`] even where `trees` ends up empty.
pub(crate) fn tree_model_for(level: u32) -> cubara_render::TreeModel {
    if level <= 2 {
        cubara_render::TreeModel::Oak
    } else {
        cubara_render::TreeModel::Silhouette
    }
}

/// A node's trees as `cubara-render` draws them: where each trunk stands,
/// its height and its morph (`cubara_world::mesh::NodeTree`, #433). The one
/// conversion, for the live path, `--bench` and the transition study alike.
pub(crate) fn tree_placements(
    trees: &[cubara_world::mesh::NodeTree],
) -> Vec<cubara_render::TreePlacement> {
    trees
        .iter()
        .map(|t| cubara_render::TreePlacement {
            base: [t.site.x, t.site.base, t.site.z],
            height: t.site.height,
            morph: t.morph,
            rise: t.rise,
            drop: t.drop,
            boxes: t.boxes,
            look: t.site.look,
        })
        .collect()
}

/// The nodes that cover `node`'s ground more coarsely: its ancestors, up to
/// the coarsest level a ring is drawn at ([`ROOT_LEVEL`], whatever the
/// rings' radii). What the renderer's water arena is told with a node's
/// water (issue #341, `cubara_render::WaterMesh`), so that the sea is drawn
/// once while a node and its replacement are both resident -- the renderer
/// has no tree of its own to find them in (Rule 3).
pub(crate) fn coarser_nodes(node: NodeKey) -> Vec<NodeId> {
    let mut coarser = Vec::new();
    let mut at = node;
    while at.level < ROOT_LEVEL {
        at = at.parent();
        coarser.push(to_node_id(at));
    }
    coarser
}

/// A finished `cubara_world::mesh` job, converted to what `cubara-render`
/// understands -- `None` if the node was empty: neither a block's face nor
/// water's. Shared by the live (worker-pool) path here and the one-shot
/// `--bench`/`--screenshot` paths, since both end up needing exactly this
/// conversion.
pub(crate) fn to_meshed_node(built: BuiltNode) -> Option<MeshedNode> {
    let tree_model = tree_model_for(built.node.level);
    let water = built.water.map(|mesh| cubara_render::WaterMesh {
        mesh,
        coarser: coarser_nodes(built.node),
    });
    let Some(geometry) = built.geometry else {
        // A node of nothing but water (issue #341): the sea's surface over
        // a bed that is another node's. It has no blocks to draw, and no
        // trees -- only its water goes to the renderer.
        return Some(MeshedNode {
            id: to_node_id(built.node),
            origin: built.node.world_origin(),
            scale: (1u32 << built.node.level) as f32,
            mesh: cubara_voxel::Mesh::default(),
            late_cover: Default::default(),
            local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::ZERO),
            trees: Vec::new(),
            tree_model,
            rise: 0.0,
            water: Some(water?),
        });
    };
    Some(MeshedNode {
        id: to_node_id(built.node),
        origin: geometry.origin,
        scale: geometry.scale,
        mesh: geometry.mesh,
        late_cover: geometry.late_cover,
        local_aabb: geometry.local_aabb,
        trees: tree_placements(&built.trees),
        tree_model,
        rise: 0.0,
        water,
    })
}

/// A node with nothing left to draw, in place of what was drawn of it.
fn nothing_at(node: NodeKey) -> MeshedNode {
    MeshedNode {
        id: to_node_id(node),
        origin: node.world_origin(),
        scale: (1u32 << node.level) as f32,
        mesh: cubara_voxel::Mesh::default(),
        late_cover: Default::default(),
        local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::ZERO),
        trees: Vec::new(),
        tree_model: tree_model_for(node.level),
        rise: 0.0,
        water: None,
    }
}

/// Whether an eye at `eye` is under water as it is drawn (issue #341,
/// decision 5): its cell is water -- `is_water` of a block position, the
/// world's to answer -- and it is not above the surface, which is drawn
/// [`WATER_SURFACE_DROP_16THS`](cubara_voxel::WATER_SURFACE_DROP_16THS)
/// sixteenths under the top of a water cell with no water over it. Without
/// the second half the frame would turn to the view from within an eighth
/// of a block before the eye went through the surface it sees.
pub(crate) fn eye_under_water(eye: glam::DVec3, is_water: impl Fn([i32; 3]) -> bool) -> bool {
    let cell = eye.floor();
    let [x, y, z] = [cell.x as i32, cell.y as i32, cell.z as i32];
    if !is_water([x, y, z]) {
        return false;
    }
    let surface = 1.0 - cubara_voxel::WATER_SURFACE_DROP_16THS as f64 / 16.0;
    eye.y - cell.y < surface || is_water([x, y + 1, z])
}

/// How many blocks under the water's surface an eye at `eye` is, as it is
/// drawn, or 0 with the eye not under water (issue #341, decision 7: the
/// haze deepens with it): the surface over the eye's cell is the top of the
/// water in its column -- the first cell above that is not water -- less the
/// drop it is drawn at ([`eye_under_water`]). Continuous as the eye moves:
/// within a column it is the surface's height less the eye's, so it falls
/// to 0 as the eye rises to the surface, where [`eye_under_water`] turns
/// false; and it reads the world's blocks only, so a chunk's edge is
/// nothing to it. A column of more than [`MAX_WATER_DEPTH_SCAN`] cells of
/// water is read as that deep: past it the haze has long since saturated.
pub(crate) fn eye_water_depth(eye: glam::DVec3, is_water: impl Fn([i32; 3]) -> bool) -> f32 {
    if !eye_under_water(eye, &is_water) {
        return 0.0;
    }
    let cell = eye.floor();
    let [x, y, z] = [cell.x as i32, cell.y as i32, cell.z as i32];
    let mut top = y;
    while top - y < MAX_WATER_DEPTH_SCAN && is_water([x, top + 1, z]) {
        top += 1;
    }
    let surface = top as f64 + 1.0 - cubara_voxel::WATER_SURFACE_DROP_16THS as f64 / 16.0;
    (surface - eye.y).max(0.0) as f32
}

/// How many cells above the eye [`eye_water_depth`] looks for the surface
/// (chosen, not derived: the haze's depth scale is 6 blocks).
const MAX_WATER_DEPTH_SCAN: i32 = 64;

/// Where a node is in the **rendering** lifecycle
/// (`docs/PHASE2_ARCHITECTURE.md` §11.1).
///
/// This is the other half of block 2.6, and the half that deliberately did
/// **not** move into `cubara-world`. A node is a rendering unit: it exists at
/// the level it does because of its distance from a *camera*, and above level 0
/// one node covers up to 512 chunks. The simulation's lifecycle
/// ([`cubara_world::ChunkState`]) is per chunk and keyed off the *player*. As
/// one enum, a chunk would go dormant because it was far from the camera.
///
/// The states were always here -- as `HashSet` membership plus whatever
/// `MeshPool` was holding. This names them, and changes nothing: #47's bar for
/// this half is explicitly "re-expressed in terms of states with no behaviour
/// change", and restructuring the two containers into one would be a real
/// change with real risk and no behavioural benefit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeResidency {
    /// Not wanted, or not asked for yet.
    Absent,
    /// Requested; a worker is meshing it.
    InFlight,
    /// Meshed and handed to the renderer (or known to be empty).
    Resident,
}

/// Owns the mesh-worker pool and the resident node set; drives
/// [`Renderer::apply_node_updates`] each frame. One per live `Renderer` (they
/// share a lifecycle -- see `main.rs`).
pub struct NodeStreaming {
    /// Which ids the terrain is made of, including the oak.
    blocks: TerrainBlocks,
    registry: Arc<BlockRegistry>,
    layer_of: Arc<dyn Fn(&str) -> u32 + Send + Sync>,
    mesh_pool: MeshPool,
    /// Nodes meshed and uploaded (or known empty) -- a `NodeKey` already
    /// names both position and detail level, so residency is just set
    /// membership.
    resident: NodeSet,
    /// The chunk the camera was in as of the last [`update`](Self::update)
    /// call; `None` before the first one, so it always streams in the
    /// initial region rather than needing a separate priming call.
    center: Option<ChunkCoord>,
    /// What joins what inside each node generated so far -- kept after a node's
    /// mesh is dropped for being out of sight, so the search can still pass
    /// through it without generating it again. Behind an [`Arc`] so a search
    /// can take a snapshot without copying it; a write while a search holds
    /// one copies once.
    links: Arc<Links>,
    /// Nodes the selection has moved on from but are still drawn, because
    /// what draws their space at its levels is not all resident yet (#262,
    /// #454). Dropping them on time is what made mountains flicker; they
    /// leave in the same `apply_node_updates` call that brings the last of
    /// it in.
    held: NodeSet,
    /// What keeps each of `held` drawn, as far as it is known: made anew by
    /// every answer, so none names a node of an earlier selection.
    blocked: HashMap<NodeKey, Blocker, FastHash>,
    /// Drawn nodes whose space has left the render distance, still drawn
    /// until the far terrain draws their ground ([`hand_over`](Self::hand_over),
    /// #465). Leaving at once, they left the old box's ground drawn by
    /// nothing after a jump of a kilometre or more, for as long as the far
    /// terrain took to generate it.
    beyond: NodeSet,
    /// The chunks the last search applied holds for ([`SearchDone::holds_for`]):
    /// what `visible` was worked out from. None before the first.
    searched: Vec<ChunkCoord>,
    /// The box of the render distance it was asked for, in chunks
    /// ([`node::covered_box_3d`]): it tells nothing of a node outside it.
    searched_box: ChunkBox,
    /// The box, in chunks, every node of which is drawn now, and the box the
    /// nodes draw once loaded ([`voxel_box`](Self::voxel_box)). Empty
    /// (`min == max`) before the first frame.
    far_hole: ([i32; 3], [i32; 3]),
    far_want: ([i32; 3], [i32; 3]),
    /// The box is opening from nothing behind the voxels' frontier
    /// ([`opening_far_hole`], #465): from a first frame or a jump until the
    /// hole is all of the box.
    far_opening: bool,
    /// Nodes uploaded and not drawn: meshed while the box opens, on ground
    /// the far terrain still draws ([`veiled_on_arrival`], #465). A subset
    /// of `resident`; each leaves it when the hole reaches it
    /// ([`unveil`](Self::unveil)) or when it leaves `resident`.
    veiled: NodeSet,
    /// Nodes beyond the far hole that are drawn while the box opens, until
    /// the far terrain draws their ground ([`give_back`](Self::give_back),
    /// #465): what a short jump keeps of the old box, or a hole that has
    /// gone on with the camera leaves behind, and what arrives there before
    /// the far terrain's patches. A subset of `resident`, apart from
    /// `veiled`; empty but while a box opens after a jump.
    given: NodeSet,
    /// The box round the nodes last given back, in chunks: ground the far
    /// terrain has nothing of until it has generated it. [`EMPTY`] when
    /// nothing was: a jump that keeps nothing of the old box.
    far_given: ChunkBox,
    /// The box opens, but not after a jump: a flight has outrun the voxels
    /// so far that nothing is left of the hole. Nothing is hidden or given
    /// back then ([`veils`](Self::veils), #465).
    far_outrun: bool,
    /// Whether a far terrain draws the ground the voxels do not, as the
    /// last [`voxel_box`](Self::voxel_box) was told: with none drawn -- its
    /// quality off, or none of it in sight of an eye shut in underground --
    /// nothing is veiled, for there is nothing to draw the ground twice.
    /// False until told: a streamer with no far terrain veils nothing.
    far_draws: bool,
    /// The far terrain's quads that a side of the far hole runs through
    /// ([`cut_quads`]), as the last [`voxel_box`](Self::voxel_box) worked
    /// them out from the patches it was told of: over these no node is
    /// veiled. Empty while no box opens behind a far terrain that draws.
    far_cut: Vec<Ground>,
    /// The last frontier cut back to the selection's nodes
    /// ([`cut_to_nodes`]): the box and the core it was asked for, and the
    /// answer -- the same until the selection changes, and asked every
    /// frame the box is opening.
    frontier_cut: std::cell::Cell<Option<[ChunkBox; 3]>>,
    /// The edge fog's radius, on its way to what is drawn
    /// ([`fog_reach`](Self::fog_reach), issue #491); `None` before the first
    /// frame and in a new world: at rest at the voxels' edge.
    fog: Option<FogFade>,
    /// The nodes the camera could see ([`visibility::search`]): what is
    /// asked for -- ground nothing has drawn yet is meshed only once it is
    /// seen.
    visible: NodeSet,
    /// The render distance of the last answer ([`Selection`]): what is drawn
    /// stays drawn while it is in it, seen or not, until the nodes that
    /// draw its space at the selection's own levels are drawn (#454).
    selection: Selection,
    /// What of the selection that search did not see it is sure is hidden
    /// ([`Sure`]).
    sure: Sure,
    /// The ground that search left out and a wall may hide
    /// ([`SearchDone::behind`]).
    behind: Vec<NodeKey>,
    /// Whether that search found a way out to the sky
    /// ([`visibility::Sight::open_to_sky`]): what the far terrain is drawn
    /// for ([`far_in_sight`](Self::far_in_sight)).
    open_to_sky: bool,
    /// New links arrived since the last search was started.
    visibility_stale: bool,
    /// Frames since the last search was started, to spread searches over a
    /// burst of arriving meshes.
    frames_since_visibility: u32,
    /// Searches run here, off the frame: over a full render distance one takes
    /// tens of milliseconds, which on the main thread would be a hitch every
    /// time the camera crossed a chunk.
    searcher: Searcher,
    /// The rings the selection is made by: the game's
    /// (`node::DEFAULT_RING_SCHEDULE`) unless [`with_rings`](Self::with_rings)
    /// set others.
    rings: Rings,
    /// The newest search started, so an older answer arriving late is ignored.
    generation: u64,
    /// A search is running that has not answered yet.
    searching: bool,
    /// The chunks the newest search was started for, the eye's own at the
    /// time first ([`Course::chunks`]).
    asked_from: Vec<ChunkCoord>,
    /// Where the eye is going, and how long an answer takes to come: what a
    /// search is started for.
    course: Course,
    /// The way the eye looks, as the mesh pool was last told
    /// ([`look`](Self::look)).
    look: Option<glam::Vec3>,
    search_takes: u64,
    /// This streamer's own [`update`](Self::update) calls, counted rather
    /// than timed (rule 2: no clock inside `NodeStreaming`). The only frame
    /// index [`swap_lags`](Self::swap_lags) knows about -- the bench
    /// converts it to milliseconds with its own frame times, and to blocks
    /// with the flight speed (issue #378).
    frame: u64,
    /// Nodes something still replaces, not yet landed: the frame
    /// ([`frame`](Self::frame)) the search that first found each one stale
    /// was started. Cleared without being counted if the node becomes
    /// visible again ([`forget_visible_again`]) or the world is forgotten
    /// ([`forget_world`](Self::forget_world)) -- the whole cost of this
    /// measurement while it is not being read.
    swap_pending: HashMap<NodeKey, u64, FastHash>,
    /// Every swap's lag so far, in frames: [`frame`](Self::frame) when it
    /// unloaded minus when it was first found stale. Only genuine swaps
    /// (issue #378 decision 1) -- a node simply left behind, or one that
    /// became visible again first, never adds one.
    swap_lags: Vec<u64>,
}

/// One search to run: the camera's chunk and a snapshot of what is known.
struct SearchJob {
    generation: u64,
    /// [`NodeStreaming::frame`] when this search was started -- carried
    /// through to the answer so a node this search first finds stale
    /// remembers the frame the *search* started on, not the (later) one its
    /// answer is applied on. That gap is the search's own latency, which
    /// issue #378 decision 1 counts as part of the swap lag.
    frame: u64,
    /// The chunks to search from, the eye's own first: the render distance is
    /// the one around that.
    cameras: Vec<ChunkCoord>,
    /// The rings the render distance is selected by: the streamer's own
    /// ([`NodeStreaming::with_rings`]), carried with each job so the search
    /// thread has no schedule of its own.
    rings: Rings,
    links: Arc<Links>,
    /// The world as it was when the search started: what says which of the
    /// nodes no link is known of are empty air (`WorldSnapshot::is_known_sky`).
    world: WorldSnapshot,
    blocks: TerrainBlocks,
}

/// A search's answer: the whole render distance around `center`, and what of it
/// can be seen from there and from where the eye was going.
struct SearchDone {
    generation: u64,
    /// The job's own [`SearchJob::frame`], echoed back.
    frame: u64,
    center: ChunkCoord,
    /// The chunks it holds for, `center` among them
    /// ([`visibility::Sight::holds_for`]). With the eye in any other it is not
    /// applied: what it is sure is hidden from here may be seen from there.
    holds_for: Vec<ChunkCoord>,
    /// The links the search started from that are no longer worth
    /// remembering ([`worth_remembering`]) under its render distance: worked
    /// out on the search thread, so the answer only drops them (#454: a
    /// `retain` over every link was the largest part of an answer at the
    /// Linux laptop's counts). A link that arrived after the search started
    /// is kept until the next one looks at it; nothing reads a link outside
    /// the render distance and the level either side of it.
    forget: Vec<NodeKey>,
    /// The render distance around `center`: what is drawn stays drawn while
    /// it is in it, seen or not (#454).
    selection: Selection,
    visible: NodeSet,
    /// What of the rest it is sure is hidden ([`Sure`]).
    sure: Sure,
    /// The nodes of `visible` no link was known of that are empty air for
    /// certain (`Sight::sky`): nothing to mesh.
    sky: Vec<NodeKey>,
    /// **The ground it cannot tell of**: the nodes it did not see that may
    /// hold some of the land (`WorldSnapshot::known_land`) and lie behind a
    /// node it stopped at ([`visibility::may_lie_behind`]). The far hole
    /// takes none of it that is not drawn ([`NodeStreaming::missing`]), and
    /// what it needs for its next step is asked for, seen or not
    /// ([`NodeStreaming::ahead`]).
    ///
    /// The walls themselves held the hole before, on every side they may hide
    /// ground past. A flight always has some: at 125 blocks a second new
    /// ground came into sight at every crossing, 30 to 50 nodes of it were on
    /// their way to the workers at any moment, and the hole gained nothing
    /// for as long as the flight went on, with every node the search saw
    /// drawn (2026-12-16). What they hid of the row of nodes the hole needed
    /// was a dozen nodes.
    behind: Vec<NodeKey>,
    open_to_sky: bool,
}

impl SearchDone {
    /// Take out of [`sky`](Self::sky) what is no longer empty. The search
    /// worked on the world as it was when it began; what somebody built in the
    /// air since, or water that ran through it, is meshed like any ground.
    /// [`NodeStreaming::invalidate`] does not ask for it: it asks for what is
    /// selected or drawn, and this node may become both with this very answer.
    fn drop_sky_built_in(&mut self, world: &World) {
        self.sky.retain(|&n| !world.is_edited(n));
    }
}

/// The answer to the search `(generation, frame, cameras)`: the render
/// distance of `rings` round the first of `cameras`, and what of it can be
/// seen from any of them by the
/// `links` known, through the nodes `sky` says are empty air. `land` is the
/// lowest and the highest block of the land over a node's columns
/// (`WorldSnapshot::known_land`). The search itself worked out `slow` times
/// ([`Searcher::new`]).
fn search_done(
    (generation, frame, cameras): (u64, u64, &[ChunkCoord]),
    rings: Rings,
    links: &Links,
    sky: impl Fn(NodeKey) -> bool,
    land: impl Fn(NodeKey) -> (i32, i32),
    slow: u32,
) -> SearchDone {
    let center = *cameras.first().expect("a search from no chunk");
    let desired: NodeSet = node::desired_nodes_3d(center, VERTICAL_LOD_SQUASH, rings.schedule())
        .into_iter()
        .collect();
    let search = || visibility::search(cameras, &desired, |n| links.get(&n).copied(), &sky);
    let mut sight = search();
    for _ in 1..slow {
        sight = search();
    }
    let forget = links_to_forget(links, &desired);
    let behind = match sight.from {
        Some(from) if !sight.walls.is_empty() => {
            // A column's nodes ask about the same land.
            let mut lands: HashMap<(u32, i32, i32), (i32, i32), FastHash> = HashMap::default();
            let mut holds_land = |n: NodeKey| {
                let column = (n.level, n.pos[0], n.pos[2]);
                let (lo, hi) = *lands.entry(column).or_insert_with(|| land(n));
                let (min, max) = node_box(n);
                min[1] * 16 <= hi && lo < max[1] * 16
            };
            let mut behind: Vec<NodeKey> = desired
                .iter()
                .copied()
                .filter(|n| !sight.nodes.contains(n) && holds_land(*n))
                .filter(|&n| {
                    let mut walls = sight.walls.iter();
                    walls.any(|&w| visibility::may_lie_behind(from, w, n))
                })
                .collect();
            behind.sort_unstable();
            behind
        }
        _ => Vec::new(),
    };
    SearchDone {
        generation,
        frame,
        center,
        holds_for: sight.holds_for,
        forget,
        selection: Selection::of(desired),
        visible: sight.nodes,
        sure: Sure::of(sight.from, sight.sure_within),
        sky: sight.sky,
        behind,
        open_to_sky: sight.open_to_sky,
    }
}

/// A thread that works out the render distance and what of it is visible.
///
/// **One thread**, the [`ThreadBudget`]'s `search` ([`SEARCH_THREADS`]):
/// only the newest search matters, so a second would only race this one to
/// an answer nobody waits for. The budget counts it among the threads it
/// hands out, so the main thread keeps a core while it runs.
struct Searcher {
    jobs: std::sync::mpsc::Sender<SearchJob>,
    done: std::sync::mpsc::Receiver<SearchDone>,
    _thread: std::thread::JoinHandle<()>,
}

// The budget counts the search as exactly as many threads as `Searcher`
// spawns: one. Counting more would hand a core to nobody; this would have
// to become a pool first.
const _: () = assert!(SEARCH_THREADS == 1);

impl Searcher {
    /// Each search worked out `slow` times (1 in the game; a slow machine's
    /// test sets more).
    fn new(slow: u32) -> Self {
        let (jobs, job_rx) = std::sync::mpsc::channel::<SearchJob>();
        let (done_tx, done) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("cubara-visibility".into())
            .spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // Only the newest matters; skip any that queued behind it.
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let SearchJob {
                        generation,
                        frame,
                        cameras,
                        rings,
                        links,
                        world,
                        blocks,
                    } = job;
                    let sky = |n| world.is_known_sky(n, blocks);
                    let land = |n| world.known_land(n, blocks);
                    let asked = (generation, frame, cameras.as_slice());
                    let answer = search_done(asked, rings, &links, sky, land, slow);
                    // Let go of the links before answering: the answer's
                    // `Arc::make_mut` then has no one to copy them for.
                    drop(links);
                    if done_tx.send(answer).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn visibility thread");
        Self {
            jobs,
            done,
            _thread: thread,
        }
    }
}

/// What is known of the last search, for [`far_in_sight`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchState {
    /// The last search applied holds for the chunk the eye is in
    /// ([`visibility::Sight::holds_for`]); never before the first.
    pub here: bool,
    /// Another search is running or due: the last answer may be out of date.
    pub pending: bool,
    /// The last search's [`visibility::Sight::open_to_sky`].
    pub open_to_sky: bool,
}

/// Whether any of the far terrain could be seen from the eye's chunk -- issue
/// #424: an eye shut in underground sees none of it, and should pay for none
/// of it.
///
/// **Not drawn only when the search says so about this very place**: its
/// answer holds for the chunk the eye is in now, nothing has changed since,
/// and it found no way out to the sky. Whenever that is not certain -- the
/// eye has crossed into a chunk not searched from yet, a search is running,
/// the world was just replaced -- the far terrain is drawn. Drawing it unseen
/// costs a few frames of time; not drawing it where it can be seen is a hole
/// in the horizon, at the mouth of every cave.
pub fn far_in_sight(search: SearchState) -> bool {
    let sure = search.here && !search.pending;
    !sure || search.open_to_sky
}

/// **Where the eye is going**: how far it moves in a frame, as of late. What
/// a search is started for ([`chunks`](Self::chunks)).
#[derive(Clone, Copy, Debug, Default)]
struct Course {
    last: Option<[f32; 3]>,
    /// Blocks a frame, each frame's own move counted for a quarter.
    step: [f32; 3],
}

impl Course {
    /// A move of more than this in one frame, in blocks, is a jump and says
    /// nothing of where the eye goes next: 60 blocks a frame is 3,600 a second.
    const JUMP: f32 = 60.0;
    /// How far ahead a search is started for at most, in blocks: every chunk
    /// more is more to see from, so more to mesh.
    const AHEAD: f32 = 96.0;
    /// How far beside its course a moving eye is taken to stray, in blocks.
    const ASIDE: f32 = 2.0;

    /// The eye is at `eye` this frame.
    fn follow(&mut self, eye: [f32; 3]) {
        let moved = self
            .last
            .map_or([0.0; 3], |last| [0, 1, 2].map(|a| eye[a] - last[a]));
        self.last = Some(eye);
        self.step = if moved.iter().any(|m| m.abs() > Self::JUMP) {
            [0.0; 3]
        } else {
            [0, 1, 2].map(|a| self.step[a] + (moved[a] - self.step[a]) / 4.0)
        };
    }

    /// How many frames an eye at `eye` stays in its chunk if it goes on as it
    /// does: for good when it stands still, a thousand at most.
    fn stays(&self, eye: [f32; 3]) -> u64 {
        let leaves = [0, 1, 2].map(|a| {
            let into = eye[a].rem_euclid(16.0);
            let left = if self.step[a] > 0.0 {
                16.0 - into
            } else {
                into
            };
            left / self.step[a].abs()
        });
        // Not moving on an axis: a division by zero, infinitely long.
        leaves.into_iter().fold(1_000.0, f32::min) as u64
    }

    /// The chunks an eye at `eye` is in over the next `frames` frames if it
    /// goes on as it does, its own first: those within [`ASIDE`](Self::ASIDE)
    /// of its course, at most [`AHEAD`](Self::AHEAD) blocks on. Its own alone
    /// when it stands still.
    fn chunks(&self, eye: [f32; 3], frames: u64) -> Vec<ChunkCoord> {
        let mut chunks = vec![ChunkCoord::from_world_pos(eye)];
        let fastest = self.step.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let far = (fastest * frames as f32).min(Self::AHEAD);
        if far < 0.1 {
            return chunks;
        }
        let aside = (fastest * 4.0).min(Self::ASIDE);
        // Looked at every four blocks or less: within `aside` of the course
        // there too.
        let looks = (far / 4.0).ceil() as usize;
        for i in 0..=looks {
            let on = far * i as f32 / looks as f32 / fastest;
            let at = [0, 1, 2].map(|a| eye[a] + self.step[a] * on);
            let (lo, hi) = (
                ChunkCoord::from_world_pos(at.map(|v| v - aside)),
                ChunkCoord::from_world_pos(at.map(|v| v + aside)),
            );
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    for x in lo.x..=hi.x {
                        let c = ChunkCoord::new(x, y, z);
                        if !chunks.contains(&c) {
                            chunks.push(c);
                        }
                    }
                }
            }
        }
        chunks
    }
}

/// How many frames arriving meshes may wait before another search is started.
/// Searches run on their own thread, but each takes tens of milliseconds, so
/// starting one every frame during a load would only queue answers nobody
/// waits for.
const VISIBILITY_EVERY_FRAMES: u32 = 10;

impl NodeStreaming {
    /// Takes the registry already behind an [`Arc`] rather than wrapping one
    /// itself: `Game` needs the *same* registry to resolve a broken block's
    /// name to an item (block 2.1d, #143), and two loads would be two id
    /// spaces -- ids are assigned per registry by sorted name (§1.2), so the
    /// same number would mean different materials on each side.
    ///
    /// `threads` is the game's one budget of threads (issue #454): the mesh
    /// pool runs `threads.mesh` workers and the search its one thread, never
    /// a number of their own.
    pub fn new(
        registry: Arc<BlockRegistry>,
        structures: &cubara_voxel::StructureRegistry,
        ores: &cubara_voxel::OreRegistry,
        layer_of: impl Fn(&str) -> u32 + Send + Sync + 'static,
        threads: ThreadBudget,
    ) -> Self {
        assert_eq!(
            threads.search, SEARCH_THREADS,
            "the visibility search is one thread ({threads:?})"
        );
        // Resolved once, here, and carried with every meshing job.
        // Meshing used to re-derive this per node from the registry, which
        // was both wasted work and blind to structures (block 2.3a).
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(structures, &registry)
            .with_ores(ores, &registry);
        // In the light of the world (`docs/LIGHT.md`), as the game is played:
        // `with_light(false)` is `--light off`.
        let mut mesh_pool = MeshPool::new(threads.mesh, threads.slow);
        mesh_pool.light(Some(Arc::new(FactsCache::new(blocks, &registry))));
        Self {
            blocks,
            registry,
            layer_of: Arc::new(layer_of),
            mesh_pool,
            resident: NodeSet::default(),
            held: NodeSet::default(),
            blocked: HashMap::default(),
            beyond: NodeSet::default(),
            searched: Vec::new(),
            searched_box: EMPTY,
            far_hole: ([0; 3], [0; 3]),
            far_want: ([0; 3], [0; 3]),
            far_opening: false,
            given: NodeSet::default(),
            far_given: EMPTY,
            far_outrun: false,
            veiled: NodeSet::default(),
            far_draws: false,
            far_cut: Vec::new(),
            frontier_cut: std::cell::Cell::new(None),
            fog: None,
            center: None,
            links: Arc::default(),
            visible: NodeSet::default(),
            selection: Selection::default(),
            sure: Sure::NOTHING,
            behind: Vec::new(),
            open_to_sky: true,
            visibility_stale: false,
            frames_since_visibility: 0,
            searcher: Searcher::new(threads.slow),
            rings: Rings::GAME,
            generation: 0,
            searching: false,
            asked_from: Vec::new(),
            course: Course::default(),
            look: None,
            search_takes: 0,
            frame: 0,
            swap_pending: HashMap::default(),
            swap_lags: Vec::new(),
        }
    }

    /// Stream by `rings` instead of the game's schedule
    /// (`--ring-schedule`, issue #492): every selection from here on, and
    /// the box the far terrain leaves for the voxels. Asked for before the
    /// first [`update`](Self::update); the renderer's morph bands and arena
    /// follow from the same rings, at the caller
    /// ([`morph_params_for`], `crate::arena_capacity::capacity_for`).
    pub fn with_rings(mut self, rings: Rings) -> Self {
        self.rings = rings;
        self
    }

    /// Mesh in the light of the world or without it (`--light on|off`,
    /// `docs/LIGHT.md` step 7). Without it every face is as bright as under
    /// the open sky and light keeps no two faces apart: the game as it was
    /// before there was light, in the same build, so that what light costs
    /// can be measured against it. Asked for before the first
    /// [`update`](Self::update).
    pub fn with_light(mut self, on: bool) -> Self {
        if on != self.mesh_pool.land().is_some() {
            let land = on.then(|| Arc::new(FactsCache::new(self.blocks, &self.registry)));
            self.mesh_pool.light(land);
        }
        self
    }

    /// What the land is to light, as the mesh jobs read it, or `None` without
    /// light. The game asks it what an edit changed of the light
    /// (`Game::light_by`), so both read one cache: round a player the jobs
    /// have filled it, and an edit there makes no land a second time. Another
    /// one after [`reset`](Self::reset).
    pub fn land(&self) -> Option<Arc<FactsCache>> {
        self.mesh_pool.land().cloned()
    }

    /// **Stream by `rings` from now on, in play** (the quality changed,
    /// [`Rings::at`]): the next search picks by them, and what is drawn stays
    /// until what replaces it is there, as for any swap -- a machine that
    /// steps down because it is slow must not show the sky for it. Only where
    /// the arena is too small for them is everything streamed anew.
    pub fn set_rings(&mut self, renderer: &mut Renderer, rings: Rings) {
        let has = renderer.arena_usage();
        if let Some(needed) = self.take_rings(rings, (has.vertices_capacity, has.indices_capacity))
        {
            self.forget_nodes();
            renderer.clear_nodes();
            renderer.set_arena_capacity(needed);
        }
    }

    /// [`forget_world`](Self::forget_world), to stream **the same world**
    /// anew: what its land is to light stays, and stays the one the game asks
    /// ([`land`](Self::land)).
    fn forget_nodes(&mut self) -> Vec<NodeId> {
        let land = self.land();
        let unload = self.forget_world();
        self.mesh_pool.light(land);
        unload
    }

    /// [`set_rings`](Self::set_rings)'s bookkeeping, apart from the GPU, for
    /// an arena of `(vertices, indices)`: the size it has to be made first,
    /// if it is too small.
    fn take_rings(
        &mut self,
        rings: Rings,
        (vertices, indices): (u32, u32),
    ) -> Option<cubara_render::ArenaCapacity> {
        if rings == self.rings {
            return None;
        }
        self.rings = rings;
        self.visibility_stale = true;
        let needed = crate::arena_capacity::capacity_for(rings.schedule(), VERTICAL_LOD_SQUASH);
        (needed.vertices > vertices || needed.indices > indices).then_some(needed)
    }

    /// How this streaming's renderer shows a swap (the morph by default):
    /// dissolved, no level ever leaves its own heights, and the meshes are
    /// made without the morph (issue #492, [`MeshPool::set_morph`]). Set
    /// before the first [`update`](Self::update).
    pub fn with_transition(mut self, transition: cubara_render::Transition) -> Self {
        self.mesh_pool
            .set_morph(transition == cubara_render::Transition::Morph);
        self
    }

    /// The way the eye looks: what is in view is meshed first
    /// (`cubara_world::mesh::job_order`). Told to the pool once it has turned by
    /// [`TURNED`](Self::TURNED).
    pub fn look(&mut self, look: glam::Vec3) {
        let look = look.normalize_or_zero();
        if look != glam::Vec3::ZERO && self.look.is_none_or(|l| l.dot(look) < Self::TURNED) {
            self.look = Some(look);
            self.tell_pool();
        }
    }

    /// The cosine of ten degrees: what the cone of [`Eye`] is wider than the
    /// view.
    const TURNED: f32 = 0.985;

    fn tell_pool(&self) {
        if let Some(chunk) = self.center {
            let look = self.look.map(|l| l.to_array());
            self.mesh_pool.set_eye(Eye { chunk, look });
        }
    }

    /// Bring the streamed set in line with the camera's current chunk (if it
    /// moved), and apply whatever's finished meshing since the last call.
    /// Cheap when nothing changed: `stream_around` only runs on a
    /// chunk-boundary crossing.
    pub fn update(&mut self, renderer: &mut Renderer, world: &World, eye: [f32; 3]) {
        self.update_lapped(renderer, world, eye, &mut ());
    }

    /// How others offer the mesh workers background work when they have no
    /// node to mesh ([`FarStreaming::lend_helpers`](crate::far_streaming::FarStreaming::lend_helpers)).
    pub fn help_offers(&self) -> cubara_world::mesh::HelpOffers {
        self.mesh_pool.help_offers()
    }

    /// [`update`](Self::update), telling `laps` where its work went as it
    /// goes (issue #454): the search answers applied, the meshes taken, the
    /// held nodes let go -- and how many of each. Still no clock in here:
    /// whether one is read is the caller's `laps`' business, and the game's
    /// reads none.
    pub fn update_lapped(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        eye: [f32; 3],
        laps: &mut impl Laps,
    ) {
        // The frame index `swap_lags` is measured in (decision 2, #378): no
        // clock in here, just this call's own count.
        self.frame += 1;
        // The regions the workers make, for where the eye is: one read lock a
        // frame, a new list (and the idle mesh workers told) only when the eye
        // crosses a level-3 region. The frame makes none itself.
        let maps = world.maps();
        if maps.follow(
            [f64::from(eye[0]), f64::from(eye[2])],
            [0.0, 0.0],
            crate::far_streaming::FAR_VIEW_RADIUS,
        ) {
            self.mesh_pool.pump_regions(maps);
        }
        let center = ChunkCoord::from_world_pos(eye);
        self.course.follow(eye);
        self.frames_since_visibility += 1;
        if self.center != Some(center) {
            self.center = Some(center);
            self.tell_pool();
        }
        while let Ok(done) = self.searcher.done.try_recv() {
            if self.answer_holds(&done, center) {
                laps.count(Count::Answers, 1);
                self.follow_visibility(renderer, world, done, laps);
            }
        }
        if self.search_due(center) {
            self.start_search(world, eye);
        }
        laps.lap(Phase::Search);
        self.drain_meshes(renderer, laps);
    }

    /// Force a re-mesh of `chunks`, in which something changed: the workers
    /// re-read the edit overlay, and the next [`update`](Self::update)'s
    /// `drain_meshes` swaps the geometry in atomically, so there's no gap.
    ///
    /// Always their level-0 nodes: a coarser node does not show edits
    /// (`World::node_at`). **Only where one is drawn or may be**: what a
    /// player does is within his reach, but water runs on to where the ground
    /// is drawn coarser (`docs/WATER_FLOW.md` §6.3), four times a second, and
    /// a node asked for later is meshed from the world as it is then.
    ///
    /// **What was in flight for any of them is forgotten**, drawn or not: a
    /// mesh of before the change must not land after it. An edit names every
    /// chunk its light reaches (`docs/LIGHT.md` §5.5), and most of those are
    /// rock or sky that nobody draws, whose mesh would be thrown away when it
    /// came (`take_meshes`); selected again, such a chunk is meshed from the
    /// world as it is then.
    ///
    /// The jobs share one [`World::snapshot`] taken now (issue #387): the
    /// edits are in it, and the tick that follows does not copy the world for
    /// it.
    pub fn invalidate(&mut self, world: &World, chunks: &[ChunkCoord]) {
        let changed = || chunks.iter().map(|&cc| NodeKey::containing(cc, 0));
        self.mesh_pool.cancel(changed());
        let nodes: Vec<(NodeKey, Option<NodeKey>)> = changed()
            .filter(|n| self.selection.contains(n) || self.resident.contains(n))
            // Its own earlier mesh, if it has one, waits for it: what was just
            // broken or placed is what the player looks at.
            .map(|n| (n, self.resident.contains(&n).then_some(n)))
            .collect();
        if nodes.is_empty() {
            return;
        }
        let snapshot = Arc::new(world.snapshot());
        self.mesh_pool.request_all(
            &snapshot,
            &self.registry,
            &self.layer_of,
            nodes,
            self.blocks,
        );
    }

    /// Drop everything streamed from the world that was just replaced -- the
    /// pause menu's New World -- so the next [`update`](Self::update) streams
    /// the new one in from nothing.
    ///
    /// **Not** the #262 swap, which keeps a node drawn until what replaces it
    /// has arrived: that is right for a change of detail over the *same*
    /// terrain, and wrong here, where every resident mesh is of terrain that
    /// no longer exists. A frame of sky while the new world meshes is correct;
    /// the old world's hills standing in for it are not.
    pub fn reset(&mut self, renderer: &mut Renderer) {
        // Every node goes now, and so does whatever was queued for the
        // renderer: the new world reuses the old one's node ids.
        self.forget_world();
        renderer.clear_nodes();
    }

    /// [`reset`](Self::reset)'s bookkeeping, apart from the GPU: forget every
    /// node, every link and every search, and return what the renderer must
    /// drop.
    fn forget_world(&mut self) -> Vec<NodeId> {
        // `held` is a subset of `resident` (still drawn, already superseded),
        // so draining `resident` unloads both.
        let unload = self.resident.drain().map(to_node_id).collect();
        self.held.clear();
        self.blocked.clear();
        self.beyond.clear();
        // What the old world's land was to light is not the new one's. A new
        // cache rather than this one emptied: a job of the old world that is
        // still running would put its land into it.
        if self.mesh_pool.land().is_some() {
            let land = FactsCache::new(self.blocks, &self.registry);
            self.mesh_pool.light(Some(Arc::new(land)));
        }
        // Pending swaps are for terrain that no longer exists either; none of
        // them landed, so none is counted.
        self.swap_pending.clear();
        let in_flight: Vec<NodeKey> = self.mesh_pool.in_flight().collect();
        self.mesh_pool.cancel(in_flight);
        // What the old world's air joined says nothing about the new one's.
        self.links = Arc::default();
        self.visible.clear();
        self.selection = Selection::default();
        self.sure = Sure::NOTHING;
        self.behind.clear();
        self.open_to_sky = true;
        self.visibility_stale = false;
        // A search still running was for the old world's links; moving the
        // generation on is what makes its answer land ignored.
        self.generation += 1;
        self.searching = false;
        // No centre, and no search asked for, means the next update starts one
        // wherever the camera is, the same way the very first frame does.
        self.center = None;
        self.asked_from.clear();
        // Nor is anything of the new world drawn: its box opens from
        // nothing, behind its voxels ([`opening_far_hole`], #465), and no
        // search has answered for it.
        self.searched.clear();
        self.searched_box = EMPTY;
        (self.far_hole, self.far_want) = (EMPTY, EMPTY);
        self.far_opening = false;
        // The renderer forgets its veil with its nodes (`clear_nodes`).
        self.veiled.clear();
        self.given.clear();
        self.far_given = EMPTY;
        self.far_cut.clear();
        self.frontier_cut.set(None);
        // And the fog is the first frame's: at the voxels' edge, at once.
        self.fog = None;
        unload
    }

    /// Whether the answer `done` is to be applied with the eye in the chunk
    /// `center`: it is the newest search's, and holds there.
    fn answer_holds(&mut self, done: &SearchDone, center: ChunkCoord) -> bool {
        if done.generation != self.generation {
            return false;
        }
        self.searching = false;
        // The longest of late, forgotten a quarter at a time.
        let took = self.frame - done.frame;
        self.search_takes = took.max(self.search_takes * 3 / 4);
        done.holds_for.contains(&center)
    }

    /// Whether to start a search this frame, with the eye in the chunk
    /// `center`: it has moved on from the chunk the last one was started
    /// from, or something has been learnt since.
    ///
    /// **Not while one is running that will hold here** ([`Course::chunks`]).
    /// Every crossing used to start one and throw the running one's answer
    /// away: with the eye in a chunk for no longer than a search takes, no
    /// answer was ever taken (2026-12-16; at 125 blocks a second one frame in
    /// six had an answer from where it was).
    fn search_due(&self, center: ChunkCoord) -> bool {
        if self.asked_from.first() != Some(&center) {
            return !(self.searching && self.asked_from.contains(&center));
        }
        self.visibility_stale
            && !self.searching
            && self.frames_since_visibility >= search_every(self.far_opening)
    }

    /// Hand the search thread the chunks the eye is in and about to be in,
    /// and what is known now.
    fn start_search(&mut self, world: &World, eye: [f32; 3]) {
        let (generation, frame, cameras) = self.next_search(eye);
        let job = SearchJob {
            generation,
            frame,
            cameras,
            rings: self.rings,
            links: Arc::clone(&self.links),
            world: world.snapshot(),
            blocks: self.blocks,
        };
        // A closed channel means the thread died with a panic, which it
        // reports itself; drawing what is already loaded is the best left.
        let _ = self.searcher.jobs.send(job);
    }

    /// [`start_search`](Self::start_search)'s bookkeeping, apart from the
    /// thread and the world: what [`search_done`] is asked.
    fn next_search(&mut self, eye: [f32; 3]) -> (u64, u64, Vec<ChunkCoord>) {
        self.generation += 1;
        self.searching = true;
        self.visibility_stale = false;
        self.frames_since_visibility = 0;
        // It is to hold until the one after it has answered: that one starts
        // when the eye leaves its chunk, or once this one has answered.
        let frames = self.course.stays(eye) + 2 * self.search_takes + 2;
        self.asked_from = self.course.chunks(eye, frames);
        (self.generation, self.frame, self.asked_from.clone())
    }

    /// Apply a search's answer ([`take_answer`](Self::take_answer)): let go
    /// of what the selection has moved on from, and ask for what is seen and
    /// not drawn yet, nearest first.
    ///
    /// **Ground nothing has drawn yet is meshed only once it is seen** -- and
    /// a node the search has not been able to reach is never even generated.
    /// A node not yet generated counts as seen but is not searched through
    /// until its links arrive -- unless it is empty air for certain
    /// (`WorldSnapshot::is_known_sky`), which is never generated at all -- so
    /// the visible set grows outward along what can be seen as meshes come
    /// in.
    fn follow_visibility(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        done: SearchDone,
        laps: &mut impl Laps,
    ) {
        let Answered { unload, load } = self.take_answer_today(world, done);
        renderer.apply_node_updates(leaving(unload, &self.selection), std::iter::empty());
        laps.count(Count::Asked, load.len() as u64);
        // One snapshot for the whole batch (issue #387 decision 2): every job
        // this search starts meshes the same world, and shares the one copy.
        let snapshot = Arc::new(world.snapshot());
        self.mesh_pool
            .request_all(&snapshot, &self.registry, &self.layer_of, load, self.blocks);
    }

    /// [`take_answer`](Self::take_answer), less what `world` says has changed
    /// since the search began ([`SearchDone::drop_sky_built_in`]).
    fn take_answer_today(&mut self, world: &World, mut done: SearchDone) -> Answered {
        done.drop_sky_built_in(world);
        self.take_answer(done)
    }

    /// [`follow_visibility`](Self::follow_visibility)'s bookkeeping, apart
    /// from the GPU and the world: the answer taken in, what in flight
    /// nobody asks for any more given up, and what the renderer must drop
    /// and the pool be asked for, in the order to ask.
    fn take_answer(&mut self, done: SearchDone) -> Answered {
        self.searched = done.holds_for;
        self.searched_box = node::covered_box_3d(done.center, self.rings.schedule());
        // What the search found no longer worth remembering, worked out on
        // its thread: only dropped here -- but not a drawn node's. The search
        // goes through the space a drawn node draws on what is known of it
        // (`cubara_world::visibility`'s stand-in), however far the selection
        // has moved on from its level: forgetting a held node two levels from
        // the selection made the ground around a slow machine's camera
        // unknown, a wall on every side (#454).
        let links = Arc::make_mut(&mut self.links);
        for n in &done.forget {
            if !self.resident.contains(n) {
                links.remove(n);
            }
        }
        // Empty air is drawn as it stands: nothing to mesh or to wait for.
        // What a mesh job found in the meantime is newer -- a block placed
        // there since the search started -- and stays.
        for &n in &done.sky {
            links.entry(n).or_insert(visibility::OPEN);
            self.resident.insert(n);
        }
        self.visible = done.visible;
        self.selection = done.selection;
        // Cut back to the old selection's nodes, if it was.
        self.frontier_cut.set(None);
        self.sure = done.sure;
        self.behind = done.behind;
        self.open_to_sky = done.open_to_sky;

        // **What is drawn stays drawn while it is selected -- unless the
        // search is sure it is hidden** (#454, the owner's rule of
        // 2026-11-29). A search can only say what it reached, and on a
        // machine slower than the camera it reaches little: an answer whose
        // camera had flown into ground no mesh had arrived for yet reached 7
        // nodes, and every drawn node it did not reach was let go at once --
        // half the screen sky. What it did not reach is hidden only where it
        // is sure ([`Sure`]: nearer than any node it met that nothing is
        // known about); the rest stays drawn. And a drawn node the selection
        // has moved on from leaves only once what draws its space at the
        // selection's levels is drawn, where it may be seen
        // (`leave_or_hold`) -- or its space has left the render distance.
        // A node seen visible again before it ever swapped was not a swap
        // (issue #378's done-when list) -- drop any pending measurement of it
        // before the loop below can start a fresh one for something else.
        forget_visible_again(&mut self.swap_pending, &self.selection);
        let resident_stale: Vec<NodeKey> = self
            .resident
            .iter()
            .copied()
            .filter(|&n| !self.selection.contains(&n) || self.sure.hidden(n, &self.visible))
            .collect();
        // This search's answer is what first makes each of these nodes stale
        // (if nothing already had); #378 decision 1 starts the clock here,
        // on `done.frame`, not on `self.frame` when this call runs -- the gap
        // between the two is the search's own latency, which is part of what
        // the player waits for.
        for &node in &resident_stale {
            mark_stale(&mut self.swap_pending, node, &self.selection, done.frame);
        }
        let Stale {
            leave,
            hold: held,
            seen,
            replacing,
            blocked,
        } = self.leave_or_hold(resident_stale);
        self.blocked = blocked;
        // **Ground that leaves the voxels' box stays drawn until the far
        // terrain draws it** (#465): a node whose space has left the render
        // distance waits for [`hand_over`](Self::hand_over) -- the rule of
        // #454 across the hand-over to the far terrain as well. A node
        // waiting so is stale again on every answer, so it is decided
        // afresh: back in the render distance, it is the selection's again.
        let (beyond, unload_now): (Vec<NodeKey>, Vec<NodeKey>) =
            leave.into_iter().partition(|&n| self.selection.beyond(n));
        self.beyond = beyond.into_iter().collect();
        // Where the eye is now, if it has gone on since.
        let eye_in = self.center.filter(|c| self.searched.contains(c));
        let ahead = self.ahead(eye_in.unwrap_or(done.center));
        for &node in &unload_now {
            self.resident.remove(&node);
            self.veiled.remove(&node);
            if let Some(lag) =
                resolve_swap(&mut self.swap_pending, node, &self.selection, self.frame)
            {
                self.swap_lags.push(lag);
            }
        }
        // Nothing in flight is worth finishing once nothing asks for it --
        // not seen, drawing no held node's space, and not what the far hole
        // waits for -- that is work, not geometry, and cancelling it is what
        // keeps walking back and forth from queueing meshes nobody wants. But
        // a drawn node is being meshed again because something in it changed:
        // given up, it would show what is no longer there until the next
        // change, and nobody would ask for it.
        let wanted = |n: &NodeKey| {
            self.visible.contains(n)
                || replacing.contains(n)
                || ahead.contains(n)
                || self.resident.contains(n)
        };
        let unwanted: Vec<NodeKey> = self.mesh_pool.in_flight().filter(|n| !wanted(n)).collect();
        self.mesh_pool.cancel(unwanted);
        self.held = held.into_iter().collect();
        // Asked for: what is seen and not drawn, and -- seen or not -- what
        // draws a held node's space, without which it could never go, and
        // what the far hole needs for its next step.
        let load: Vec<NodeKey> = seen
            .into_iter()
            .chain(replacing.into_iter().filter(|n| !self.resident.contains(n)))
            .chain(ahead)
            .filter(|n| !self.mesh_pool.is_in_flight(*n))
            .collect::<NodeSet>()
            .into_iter()
            .collect();
        Answered {
            unload: unload_now.into_iter().map(to_node_id).collect(),
            load: requests(load, &self.resident, &self.held, done.center),
        }
    }

    /// The voxels' box this frame, for an eye at `eye`, as the far terrain
    /// must know it (`crate::far_streaming::VoxelBox`): the box the nodes
    /// draw once loaded, and the part of it they draw now -- the owner's
    /// holes while flying (2026-11-09: "laag detail niveau, dan is het weg,
    /// heel kort daarna laadt het op een hoger niveau").
    ///
    /// The nodes' own box ([`node::covered_box_3d`]) moves the moment the eye
    /// crosses a chunk, by a whole coarsest node on its far side -- 128 blocks
    /// of ground about a kilometre ahead. Handing that to the voxels at once
    /// sank the far terrain there while the nodes that draw it were still
    /// being meshed: sky, then the finer ground. So the part they draw
    /// **shrinks at once** (where the voxels stop drawing, the far terrain
    /// draws again) and **grows only when the voxels draw everything the
    /// stand-in draws** ([`strip_drawn`]: the search's view final, every node
    /// it sees drawn); until then the far terrain stands in for the strip
    /// (`FarPlan::step`), and there is never a frame of neither -- at any
    /// speed of the mesh workers.
    ///
    /// With nothing kept -- the first frame, a new world, or a jump such as
    /// `/tp` or F4 out of Spectator that leaves the old box behind entirely
    /// -- there is no strip: the far terrain keeps drawing inside the box,
    /// and the part the voxels draw opens from nothing behind their
    /// completed frontier ([`opening_far_hole`], #465). Taking the new box
    /// at once, as this did, drew the horizon round an empty box for
    /// seconds. **A jump that keeps a sliver of the old box opens the same
    /// way** ([`jumped`]): the sliver does not hold the camera, and waiting
    /// for all of the new box beside it drew the far terrain in front of
    /// the voxels over most of the view meanwhile.
    ///
    /// **And the voxels are drawn only inside that part while it opens**
    /// (the clip, #465): a node meshed beyond it is uploaded behind the
    /// renderer's veil ([`veiled_on_arrival`]), and the veil is lifted
    /// here, for the nodes the hole has reached -- in the call that hands
    /// the far terrain its new hole, so the two change places in one frame.
    /// `far_draws`: whether the far terrain is drawn at all this frame
    /// (`FarStreaming::draws`, and [`far_in_sight`](Self::far_in_sight));
    /// while it is not, no node waits behind the veil. `far_quads`: its
    /// patches of quads wider than a chunk (`FarStreaming::coarse_quads`),
    /// asked for only while a box opens with the far terrain drawn: round
    /// over a quad of one that the hole's side runs through, no node is
    /// veiled ([`cut_quads`]).
    pub fn voxel_box(
        &mut self,
        renderer: &mut Renderer,
        eye: [f32; 3],
        far_draws: bool,
        far_quads: impl FnOnce() -> Vec<FarQuads>,
    ) -> VoxelBox {
        let uploading: NodeSet = renderer
            .uploading()
            .map(|id| NodeKey::new(id.level, id.pos))
            .collect();
        let (voxels, shown) = self.open_box(&uploading, eye, far_draws, far_quads);
        if !shown.is_empty() {
            renderer.unveil_nodes(shown);
        }
        voxels
    }

    /// [`voxel_box`](Self::voxel_box)'s bookkeeping, apart from the GPU,
    /// with the meshes of `uploading` still on their way to the GPU: the box,
    /// and the veiled nodes that are drawn from this frame on
    /// ([`unveil`](Self::unveil)).
    ///
    /// The far terrain's cut quads ([`cut_quads`]) are worked out here for
    /// the hole as it is now, in every frame a box opens behind a far
    /// terrain that draws -- whether or not anything is veiled yet: the
    /// next mesh to arrive is judged by them ([`take_meshes`]
    /// (Self::take_meshes)).
    fn open_box(
        &mut self,
        uploading: &NodeSet,
        eye: [f32; 3],
        far_draws: bool,
        far_quads: impl FnOnce() -> Vec<FarQuads>,
    ) -> (VoxelBox, Vec<NodeId>) {
        self.far_draws = far_draws;
        let voxels = self.voxel_box_after(uploading, eye);
        self.far_cut = if self.veils() {
            cut_quads(self.far_hole, &far_quads())
        } else {
            Vec::new()
        };
        (voxels, self.unveil())
    }

    /// **The veiled nodes the far terrain's hole has reached, which are
    /// drawn from this frame on** (#465), in key order: every one that
    /// reaches into the hole ([`reaches`]) -- with the frontier cut back to
    /// the nodes ([`cut_to_nodes`]) that is every one inside it -- or
    /// stands over a far quad a side of the hole runs through
    /// ([`over_cut_quad`]), and all of them once the box has opened or no
    /// far terrain draws. [`voxel_box`](Self::voxel_box)'s bookkeeping,
    /// apart from the GPU.
    ///
    /// Every veiled node is looked at in every frame there is one: at most
    /// a ring's nodes, for the seconds a box opens. Remembering the hole
    /// they were last looked through for, to skip the frames it had not
    /// moved, cost a hole of its own (the review of #510): a hole stepping
    /// onto the very box an earlier opening had stopped at was taken for
    /// one already looked through, and the node it reached stayed hidden
    /// where the far terrain had given way.
    fn unveil(&mut self) -> Vec<NodeId> {
        if self.veiled.is_empty() {
            return Vec::new();
        }
        let all = !self.veils();
        let (hole, cut) = (self.far_hole, &self.far_cut);
        let mut shown: Vec<NodeKey> = self
            .veiled
            .iter()
            .copied()
            .filter(|&n| all || reaches(hole, n) || over_cut_quad(cut, n))
            .collect();
        shown.sort();
        for n in &shown {
            self.veiled.remove(n);
        }
        shown.into_iter().map(to_node_id).collect()
    }

    /// Whether a node beyond the far hole is the far terrain's to draw now,
    /// and hidden ([`veiled_on_arrival`], [`give_back`](Self::give_back),
    /// #465): the box opens after a jump or from a first frame, and there is
    /// a far terrain drawn. **Not while the box opens because a flight has
    /// outrun the voxels**: the hole opens round one chunk and the camera is
    /// in the next before it has grown, so what is loaded on the way would
    /// stay hidden for as long as the flight goes on.
    fn veils(&self) -> bool {
        self.far_opening && !self.far_outrun && self.far_draws
    }

    /// How many nodes are uploaded and not drawn, behind the veil (#465)
    /// -- for a measurement's log (`crate::reload`).
    pub fn veiled(&self) -> usize {
        self.veiled.len()
    }

    /// How many of the veiled nodes reach into the box `chunks` round the
    /// chunk `eye` is in -- for a measurement's log (`crate::reload`).
    pub fn veiled_near(&self, eye: [f32; 3], chunks: i32) -> usize {
        let c = ChunkCoord::from_world_pos(eye);
        let near = (
            [c.x - chunks, c.y - chunks, c.z - chunks],
            [c.x + chunks + 1, c.y + chunks + 1, c.z + chunks + 1],
        );
        self.veiled.iter().filter(|&&n| reaches(near, n)).count()
    }

    /// [`voxel_box`](Self::voxel_box), with the meshes of `uploading` still on
    /// their way to the GPU.
    fn voxel_box_after(&mut self, uploading: &NodeSet, eye: [f32; 3]) -> VoxelBox {
        let center = ChunkCoord::from_world_pos(eye);
        let want = node::covered_box_3d(center, self.rings.schedule());
        let here = [center.x, center.y, center.z];
        let here = (here, here.map(|v| v + 1));
        let jumped = jumped(self.far_want, center);
        let kept = intersect(self.far_hole, want);
        if jumped {
            (self.far_opening, self.far_outrun) = (true, false);
            self.far_given = EMPTY;
        } else if self.far_hole != EMPTY && !contains(kept, here) {
            // A flight that has left the hole behind is no jump, whether
            // the box was open or still opening.
            (self.far_opening, self.far_outrun) = (true, true);
        } else if !self.far_opening && far_hole_starts_over(self.far_hole, want) {
            // A first frame and a new world open as a jump does.
            (self.far_opening, self.far_outrun) = (true, self.far_want != EMPTY);
        }
        let hole = if self.far_opening {
            // The hole is the camera's: what a jump keeps of the old one
            // does not hold it. (A camera that walks on while the box
            // opens keeps the hole it has: §9.30 gives what the other way
            // measured.)
            let mut from = if jumped { EMPTY } else { kept };
            let mut frontier = self.frontier(uploading, center, from, want);
            if from != EMPTY && !contains(from, here) && !contains(frontier, here) {
                // The camera has left the hole, and it cannot follow:
                // ground is missing between the two. It opens round the
                // camera again as soon as anything there is drawn.
                let anew = self.frontier(uploading, center, EMPTY, want);
                if anew != EMPTY {
                    (from, frontier) = (EMPTY, anew);
                }
            }
            let (hole, opening) = opening_far_hole(
                from,
                want,
                || frontier,
                |_| self.drawn_within(uploading, center, want),
            );
            self.far_opening = opening;
            if !contains(hole, kept) {
                self.give_up(hole, want);
            }
            hole
        } else {
            match next_far_hole(self.far_hole, want, |_| {
                self.drawn_within(uploading, center, want)
            }) {
                hole if hole == want => hole,
                kept => self.strip_toward(uploading, center, kept, want),
            }
        };
        self.far_hole = hole;
        self.far_want = want;
        VoxelBox {
            wanted: hole_in_blocks(want),
            drawn: hole_in_blocks(hole),
        }
    }

    /// **The far hole has left ground of the voxels' box behind** (#465):
    /// all that is drawn of `want` outside the new `hole` is to be given
    /// back ([`give_back`](Self::give_back)).
    fn give_up(&mut self, hole: ChunkBox, want: ChunkBox) {
        let veiled = &self.veiled;
        self.given = self
            .resident
            .iter()
            .copied()
            .filter(|&n| reaches(want, n) && !reaches(hole, n) && !veiled.contains(&n))
            .collect();
        for &n in &self.given {
            self.far_given = match self.far_given {
                EMPTY => node_box(n),
                round => hull(round, node_box(n)),
            };
        }
    }

    /// **Let go of the nodes out of the render distance whose ground the
    /// far terrain draws now** (#465): `takes_over` is the far terrain's
    /// word (`FarStreaming::takes_over`), asked after it has been brought
    /// up to date this frame, so the ground is drawn by one of the two in
    /// every frame. With no far terrain, `|_| true`: nothing is waited for.
    ///
    /// And while the box opens after a jump, the nodes beyond the hole are
    /// hidden where it draws and drawn where it does not
    /// ([`give_back`](Self::give_back)).
    pub fn hand_over(&mut self, renderer: &mut Renderer, takes_over: impl Fn(NodeKey) -> bool) {
        if !self.beyond.is_empty() {
            let gone = self.take_over(&takes_over);
            if !gone.is_empty() {
                // Nothing selected replaces them: they leave at once, sinking
                // nowhere (`sink_of`).
                renderer.apply_node_updates(leaving(gone, &self.selection), std::iter::empty());
            }
        }
        let (hide, show) = self.give_back(takes_over);
        if !hide.is_empty() {
            renderer.veil_nodes(hide);
        }
        if !show.is_empty() {
            renderer.unveil_nodes(show);
        }
    }

    /// **The ground beyond the far hole, given back to the far terrain**
    /// (#465), while the box opens after a jump ([`veils`](Self::veils)):
    /// the nodes to hide from this frame on and the nodes to draw, each in
    /// key order. [`hand_over`](Self::hand_over)'s bookkeeping, apart from
    /// the GPU; `takes_over` is the far terrain's word after its update.
    ///
    /// - A drawn node ([`given`](Self::given)) is hidden in the frame the
    ///   far terrain draws all of its ground. It stays resident: the hole
    ///   reaching it draws it again ([`unveil`](Self::unveil)), and no mesh
    ///   of it is made twice.
    /// - A hidden node where drawn ones were given back ([`far_given`]
    ///   (Self::far_given)) is drawn while the far terrain does *not* draw
    ///   its ground. That was its hole, and it has nothing there at first:
    ///   a node arriving before its patches, in place of a drawn one that
    ///   then leaves, would be ground nobody draws.
    ///
    /// So on ground that was drawn before the jump a node is hidden only
    /// where the far terrain is drawn, whatever the speed of either. Where
    /// that does not draw a node's ground whole -- over a quad a side of the
    /// hole runs through ([`cut_quads`]), and over or under the hole itself
    /// -- a drawn node stays drawn.
    fn give_back(&mut self, takes_over: impl Fn(NodeKey) -> bool) -> (Vec<NodeId>, Vec<NodeId>) {
        if !self.veils() {
            self.given.clear();
            return (Vec::new(), Vec::new());
        }
        let hole = self.far_hole;
        // The voxels' by now, or gone.
        let resident = &self.resident;
        self.given
            .retain(|n| resident.contains(n) && !reaches(hole, *n));
        let below = [([hole.0[0], hole.0[2]], [hole.1[0], hole.1[2]])];
        let mut hide: Vec<NodeKey> = self
            .given
            .iter()
            .copied()
            .filter(|&n| !over_cut_quad(&self.far_cut, n) && !over_cut_quad(&below, n))
            .filter(|&n| takes_over(n))
            .collect();
        let mut show: Vec<NodeKey> = self
            .veiled
            .iter()
            .copied()
            .filter(|&n| reaches(self.far_given, n) && !takes_over(n))
            .collect();
        hide.sort();
        show.sort();
        for &n in &hide {
            self.given.remove(&n);
            self.veiled.insert(n);
        }
        for &n in &show {
            self.veiled.remove(&n);
            self.given.insert(n);
        }
        let ids = |nodes: Vec<NodeKey>| nodes.into_iter().map(to_node_id).collect();
        (ids(hide), ids(show))
    }

    /// [`hand_over`](Self::hand_over)'s bookkeeping, apart from the GPU:
    /// the nodes that leave, in key order.
    fn take_over(&mut self, takes_over: impl Fn(NodeKey) -> bool) -> Vec<NodeId> {
        let mut gone: Vec<NodeKey> = self
            .beyond
            .iter()
            .copied()
            .filter(|&n| takes_over(n))
            .collect();
        gone.sort();
        for n in &gone {
            self.beyond.remove(n);
            self.resident.remove(n);
            self.veiled.remove(n);
        }
        gone.into_iter().map(to_node_id).collect()
    }

    /// **The edge fog for the frame `step` after the last** (issue #491):
    /// its radius moved on toward where the drawn land ends
    /// ([`drawn_reach`]) -- the voxels' edge, or as far as the far terrain
    /// is drawn, `far_drawn_to` (`FarStreaming::drawn_to`; `0.0` with no far
    /// terrain). Once a frame, after the far terrain's update; what the
    /// renderer is handed as its fog.
    ///
    /// The first frame's fog, and a new world's, is at the voxels' edge at
    /// once: that is where it starts from, not a change.
    pub fn fog_reach(
        &mut self,
        far_drawn_to: f64,
        step: std::time::Duration,
    ) -> cubara_render::FogReach {
        let edge = self.voxel_edge_blocks();
        let fade = self
            .fog
            .unwrap_or(FogFade::at(edge))
            .step(drawn_reach(edge, far_drawn_to), step);
        self.fog = Some(fade);
        self.fog()
    }

    /// The edge fog as [`fog_reach`](Self::fog_reach) last left it, for a
    /// frame drawn again without time passing.
    pub fn fog(&self) -> cubara_render::FogReach {
        self.fog
            .unwrap_or(FogFade::at(self.voxel_edge_blocks()))
            .reach(crate::far_streaming::FAR_VIEW_RADIUS as f32)
    }

    /// How far the voxels reach, in blocks: the last ring's radius.
    fn voxel_edge_blocks(&self) -> f32 {
        (self.rings.reach_chunks() * 16) as f32
    }

    /// What a frame from `eye` is told of its view of the water (issue
    /// #341): whether the eye is under it, by the world's own blocks, and --
    /// when there is a far terrain (`far`) -- that the far terrain takes
    /// over where the voxels end, which is where the water has to be opaque
    /// by.
    pub fn water_view(
        &self,
        world: &World,
        blocks: TerrainBlocks,
        eye: glam::DVec3,
        far: bool,
    ) -> cubara_render::WaterView {
        cubara_render::WaterView {
            under_water: eye_under_water(eye, |[x, y, z]| world.is_water_at(x, y, z, blocks)),
            depth: eye_water_depth(eye, |[x, y, z]| world.is_water_at(x, y, z, blocks)),
            join: far.then(|| self.voxel_edge_blocks()),
            clock: 0.0,
            drops: false,
        }
    }

    /// Whether the voxels draw everything the stand-in over the strip draws
    /// ([`strip_drawn`]), no mesh of it still among `uploading`.
    fn drawn_within(&self, uploading: &NodeSet, center: ChunkCoord, want: ChunkBox) -> bool {
        let drawn = |n| self.resident.contains(&n) && !uploading.contains(&n);
        self.searched_box == want && strip_drawn(self.search_state(center), self.may_show(), drawn)
    }

    /// The nodes that may show: what the search sees, and what a wall may hide
    /// from it ([`SearchDone::behind`]).
    fn may_show(&self) -> impl Iterator<Item = NodeKey> + '_ {
        self.visible.iter().chain(&self.behind).copied()
    }

    /// The node of the chunk `center` the eye is in, if the last search
    /// applied holds there: what the hole is grown round. `None` with no
    /// search to go by.
    fn camera_node(&self, center: ChunkCoord) -> Option<NodeKey> {
        let here = self.searched.contains(&center);
        here.then(|| NodeKey::containing(center, 0))
    }

    /// **The hole `kept` grown into the strip as far as the voxels draw
    /// it**, each side for itself, a coarsest node at a time
    /// ([`grow_frontier`]) -- and as it is while no search holds here.
    ///
    /// The strip used to be handed over whole or not at all, once every node
    /// the search saw anywhere was drawn and no search was due
    /// ([`drawn_within`](Self::drawn_within)). A camera at 60 blocks a
    /// second never had such a moment for seconds on end: the hole lost its
    /// trailing side at every crossing and gained nothing, until the camera
    /// had left it, and the voxels round it were drawn under the far
    /// terrain or not at all.
    ///
    /// And only in a frame with no mesh at all on its way to the GPU: at 125
    /// blocks a second one frame in three, and those seldom the ones with an
    /// answer from where the camera was. What is on its way is not drawn
    /// (`uploading`), and holds the hole where it is missing and nowhere else.
    fn strip_toward(
        &self,
        uploading: &NodeSet,
        center: ChunkCoord,
        kept: ChunkBox,
        want: ChunkBox,
    ) -> ChunkBox {
        let Some(camera) = self.camera_node(center) else {
            return kept;
        };
        // What lies outside the box the search was asked for it says nothing
        // of.
        let told = intersect(want, self.searched_box);
        if !contains(told, kept) {
            return kept;
        }
        let missing = self.missing(uploading, kept, camera);
        grow_frontier(camera, kept, told, &missing, Lines::Grid(1 << ROOT_LEVEL))
    }

    /// Whether nothing draws the ground of `node`: neither it -- its mesh may
    /// be on its way to the GPU (`uploading`) -- nor anything in its place
    /// ([`drawn_in_its_place`]).
    fn undrawn(&self, node: NodeKey, uploading: &NodeSet) -> bool {
        (!self.resident.contains(&node) || uploading.contains(&node))
            && !drawn_in_its_place(node, &self.resident)
    }

    /// The nodes that may show ([`may_show`](Self::may_show)) and whose ground
    /// nothing is drawing.
    /// With the camera's node `camera` in the hole `kept`, only those not
    /// wholly in it: nothing else holds a side ([`grow_frontier`]), and in a
    /// flight that is a few hundred nodes to look up of ten thousand.
    fn missing(&self, uploading: &NodeSet, kept: ChunkBox, camera: NodeKey) -> Vec<NodeKey> {
        let inside = if contains(kept, node_box(camera)) {
            kept
        } else {
            EMPTY
        };
        self.may_show()
            .filter(|&n| !contains(inside, node_box(n)) && self.undrawn(n, uploading))
            .collect()
    }

    /// **The ground the far hole needs for its next step that the search did
    /// not see** ([`SearchDone::behind`]): asked for as what is seen is. Its
    /// next step is a coarsest node further out on every side, inside the
    /// box searched -- in a flight the row of nodes ahead, which the hole can
    /// only take whole. With the camera out of the hole, round the camera's
    /// own node: it opens there again ([`voxel_box_after`]
    /// (Self::voxel_box_after)).
    fn ahead(&self, center: ChunkCoord) -> NodeSet {
        let Some(camera) = self.camera_node(center) else {
            return NodeSet::default();
        };
        let from = if contains(self.far_hole, node_box(camera)) {
            self.far_hole
        } else {
            node_box(camera)
        };
        let step = 1 << ROOT_LEVEL;
        let next = (from.0.map(|v| v - step), from.1.map(|v| v + step));
        let next = intersect(next, self.searched_box);
        let none = NodeSet::default();
        self.behind
            .iter()
            .copied()
            .filter(|&n| reaches(next, n) && !reaches(self.far_hole, n) && self.undrawn(n, &none))
            .collect()
    }

    /// The voxels' completed frontier round the camera (`frontier_box`),
    /// as the last search -- which holds in the chunk `center` -- and what is
    /// drawn since say, with the meshes of `uploading` still on their way to
    /// the GPU: nothing before a search from here has answered. Cut back to
    /// the selection's nodes ([`cut_to_nodes`]) round `kept`, the hole as
    /// it is: no node lies across a side of it.
    fn frontier(
        &self,
        uploading: &NodeSet,
        center: ChunkCoord,
        kept: ChunkBox,
        want: ChunkBox,
    ) -> ChunkBox {
        let Some(camera) = self.camera_node(center) else {
            return EMPTY;
        };
        let told = intersect(want, self.searched_box);
        let missing = self.missing(uploading, kept, camera);
        let raw = grow_frontier(camera, kept, told, &missing, Lines::FromCamera);
        // What must stay: the hole as it is, where the frontier holds it,
        // else the camera's own node.
        let core = if kept != EMPTY && contains(raw, kept) {
            kept
        } else {
            node_box(camera)
        };
        if let Some([r, c, cut]) = self.frontier_cut.get() {
            if (r, c) == (raw, core) {
                return cut;
            }
        }
        let cut = cut_to_nodes(raw, core, self.selection.nodes.iter().copied());
        self.frontier_cut.set(Some([raw, core, cut]));
        cut
    }

    /// What is known of the last search ([`SearchState`]), for an eye in the
    /// chunk `center`.
    fn search_state(&self, center: ChunkCoord) -> SearchState {
        SearchState {
            here: self.searched.contains(&center),
            // A search running, or due because links arrived or a block
            // changed, may answer differently from the last one.
            pending: self.searching || self.visibility_stale,
            open_to_sky: self.open_to_sky,
        }
    }

    /// Whether any of the far terrain could be seen by an eye at `eye`
    /// ([`far_in_sight`]): what the renderer is told before it draws
    /// (`Renderer::set_far_shown`).
    pub fn far_in_sight(&self, eye: [f32; 3]) -> bool {
        far_in_sight(self.search_state(ChunkCoord::from_world_pos(eye)))
    }

    /// How many nodes are drawn, held for a replacement, being meshed, and
    /// seen -- for a measurement's log (`crate::flight`).
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.resident.len(),
            self.held.len(),
            self.mesh_pool.in_flight().count(),
            self.visible.len(),
        )
    }

    /// How many nodes of each level, 0 to 3, are drawn (held ones included)
    /// -- for a measurement's log (`crate::reload`): which ring the nodes
    /// arriving after a jump belong to.
    pub fn drawn_per_level(&self) -> [usize; 4] {
        let mut out = [0; 4];
        for node in &self.resident {
            if let Some(n) = out.get_mut(node.level as usize) {
                *n += 1;
            }
        }
        out
    }

    /// How many drawn nodes out of the render distance wait for the far
    /// terrain to draw their ground ([`hand_over`](Self::hand_over), #465)
    /// -- for a measurement's log (`crate::reload`).
    pub fn waiting_for_far(&self) -> usize {
        self.beyond.len()
    }

    /// Nothing left to do for this camera: no search running or due, nothing
    /// being meshed, nothing drawn in place of what replaces it, and the
    /// fog where the drawn land ends (#491). What a finished frame waits
    /// for (`crate::flight`).
    pub fn settled(&self) -> bool {
        !self.searching
            && !self.visibility_stale
            && self.held.is_empty()
            && self.beyond.is_empty()
            && self.mesh_pool.in_flight().next().is_none()
            && self.far_hole == self.far_want
            && self.fog.is_none_or(FogFade::at_rest)
    }

    /// Where `node` is in the rendering lifecycle (§11.1).
    ///
    /// Derived from the existing containers rather than stored separately --
    /// two sources of truth for one fact is how they drift apart.
    ///
    /// Nothing calls this yet: naming the states is what #47 asked for, and the
    /// streaming loop reads the containers directly because that is the code
    /// that already worked. It is the accessor anything asking "what is this
    /// node doing" should use rather than reaching into `resident`.
    #[allow(dead_code)]
    pub fn residency(&self, node: NodeKey) -> NodeResidency {
        if self.resident.contains(&node) {
            NodeResidency::Resident
        } else if self.mesh_pool.is_in_flight(node) {
            NodeResidency::InFlight
        } else {
            NodeResidency::Absent
        }
    }

    /// Take finished meshes from the worker pool and hand them to the
    /// renderer, in a fixed order (ascending `NodeKey`, [`sort_batch`])
    /// rather than whatever order the workers happened to finish in --
    /// issue #83. Marks nodes resident immediately (so they aren't
    /// re-requested); [`Renderer::apply_node_updates`] paces the actual GPU
    /// upload itself.
    fn drain_meshes(&mut self, renderer: &mut Renderer, laps: &mut impl Laps) {
        let built = self.mesh_pool.poll();
        laps.count(Count::Meshes, built.len() as u64);
        let meshed = self.take_meshes(built);
        laps.lap(Phase::Meshes);
        // The arriving meshes may be exactly what a held node was waiting for
        // (#262). Release those in the *same* call, so the coarse node and the
        // fine ones that replace it are never both in the arena -- and never
        // neither.
        let released = leaving(self.release_held(laps), &self.selection);
        laps.lap(Phase::Held);
        self.upload(renderer, released, meshed);
        laps.lap(Phase::Meshes);
    }

    /// Hand the renderer the meshes taken in ([`take_meshes`]
    /// (Self::take_meshes)) and the nodes `released` with them, **each mesh
    /// saying whether its node waits behind the veil** (#465,
    /// `Renderer::apply_node_updates_veiled`): the ones in `veiled` do, and
    /// every other is out from behind it -- also a node this streamer let
    /// go while it was veiled, and wants back before the renderer has
    /// dropped it (the review of #510).
    fn upload(&self, renderer: &mut Renderer, released: Vec<Leaving>, meshed: Vec<MeshedNode>) {
        let veiled = &self.veiled;
        renderer.apply_node_updates_veiled(released, meshed, |id| {
            veiled.contains(&NodeKey::new(id.level, id.pos))
        });
    }

    /// [`drain_meshes`](Self::drain_meshes)'s bookkeeping, apart from the
    /// GPU: the meshes `built` taken in, in a fixed order -- what each joins
    /// remembered, each node still selected made resident -- and what the
    /// renderer is to upload.
    fn take_meshes(&mut self, built: Vec<BuiltNode>) -> Vec<MeshedNode> {
        let mut meshed: Vec<MeshedNode> = sort_batch(built)
            .into_iter()
            .filter_map(|built| {
                if self.links.get(&built.node) != Some(&built.links) {
                    Arc::make_mut(&mut self.links).insert(built.node, built.links);
                    self.visibility_stale = true;
                }
                // Left the selection, or found hidden for sure, while it was
                // being meshed: remember what it joins, but do not upload it.
                // Merely not seen is no reason: a node still asked for is
                // seen, or draws a held node's space where the search cannot
                // tell (`take_answer`). Nor is any of it for a node that is
                // drawn: as long as it is, it shows the world as it is.
                let drawn = self.resident.contains(&built.node);
                if !drawn
                    && (!self.selection.contains(&built.node)
                        || self.sure.hidden(built.node, &self.visible))
                {
                    return None;
                }
                let node = built.node;
                let new = self.resident.insert(node);
                // Drawn before and nothing in it now: the renderer takes what
                // it had away.
                let meshed = to_meshed_node(built).or_else(|| (!new).then(|| nothing_at(node)));
                // Beyond the frontier of a box still opening, it is
                // uploaded and not drawn (#465). An empty node has nothing
                // to hide.
                let hidden = new || self.veiled.contains(&node);
                if meshed.is_some()
                    && veiled_on_arrival(self.veils(), self.far_hole, node, hidden)
                    && !over_cut_quad(&self.far_cut, node)
                {
                    self.veiled.insert(node);
                } else {
                    self.veiled.remove(&node);
                }
                meshed
            })
            .collect();
        // A node replacing a held one comes in below its place and rises
        // (issue #380, R6): what it replaces is drawn until it is up.
        let arriving: Vec<NodeKey> = meshed
            .iter()
            .map(|m| NodeKey::new(m.id.level, m.id.pos))
            .collect();
        for (m, rise) in meshed.iter_mut().zip(rises_of(&arriving, &self.held)) {
            m.rise = rise;
        }
        meshed
    }

    /// Let go of the held nodes that can leave now ([`can_unload_each`]), and
    /// return them for the renderer to drop:
    /// [`drain_meshes`](Self::drain_meshes)'s bookkeeping, apart from the
    /// GPU.
    fn release_held(&mut self, laps: &mut impl Laps) -> Vec<NodeId> {
        if self.held.is_empty() {
            return Vec::new();
        }
        let look = self.held_to_judge(|n| self.mesh_pool.is_in_flight(n));
        // What is seen and not drawn yet is being meshed
        // (`follow_visibility` asks for all of it), so the pool's own short
        // list is read rather than `visible`, which is a hundred times
        // longer. A node being meshed again after an edit is in it too, and
        // is not bare.
        let loading: Vec<NodeKey> = if look.is_empty() {
            Vec::new()
        } else {
            self.mesh_pool.in_flight().collect()
        };
        laps.count(Count::Held, self.held.len() as u64);
        laps.count(Count::InFlight, self.mesh_pool.in_flight().count() as u64);
        let ready = self.let_go(look, &loading);
        laps.count(Count::Released, ready.len() as u64);
        ready.into_iter().map(to_node_id).collect()
    }

    /// The held nodes to judge again, with `is_loading` saying what is being
    /// meshed: those that nothing is known to keep any more. What a blocker
    /// was found by is the same until the next answer -- the selection, what
    /// is seen and what is sure -- so only what has arrived or been given up
    /// since is asked.
    fn held_to_judge(&self, is_loading: impl Fn(NodeKey) -> bool) -> Vec<NodeKey> {
        self.held
            .iter()
            .copied()
            .filter(|n| match self.blocked.get(n) {
                Some(&Blocker::Tile(r)) => self.resident.contains(&r),
                Some(&Blocker::Beside(b)) => !is_loading(b) || !bare(b, &self.resident),
                None => true,
            })
            .collect()
    }

    /// Judge the held nodes `look` against the nodes `loading`
    /// ([`can_unload_each`]): let go of those that can leave, returning them,
    /// and remember what keeps the others.
    fn let_go(&mut self, look: Vec<NodeKey>, loading: &[NodeKey]) -> Vec<NodeKey> {
        let verdicts = can_unload_each(
            &look,
            &self.selection,
            (&self.visible, self.sure),
            &self.resident,
            loading,
        );
        let mut ready = Vec::new();
        for ((node, leave), blocker) in look.into_iter().zip(verdicts.leave).zip(verdicts.blockers)
        {
            if let Some(blocker) = blocker {
                self.blocked.insert(node, blocker);
            }
            if leave {
                ready.push(node);
            }
        }
        for node in &ready {
            self.held.remove(node);
            self.blocked.remove(node);
            self.resident.remove(node);
            self.veiled.remove(node);
            if let Some(lag) =
                resolve_swap(&mut self.swap_pending, *node, &self.selection, self.frame)
            {
                self.swap_lags.push(lag);
            }
        }
        ready
    }

    /// Whether what kept `node` drawn in the answer before still does under
    /// this one, whose nodes seen and not drawn are loading: then it need not
    /// be judged. The same verdict as judging it: the blocker is a node over
    /// its space that the selection still has, not drawn and not sure hidden,
    /// or a bare one seen beside it.
    fn still_blocked(&self, node: NodeKey) -> bool {
        if !self.selection.replaced(node) {
            return false;
        }
        match self.blocked.get(&node) {
            Some(&Blocker::Tile(r)) => {
                self.selection.contains(&r)
                    && !self.resident.contains(&r)
                    && !self.sure.hidden(r, &self.visible)
            }
            Some(&Blocker::Beside(b)) => self.visible.contains(&b) && bare(b, &self.resident),
            None => false,
        }
    }

    /// Of the drawn nodes a search's answer has made stale -- no longer
    /// selected: the ones that leave at once, the ones held until they can
    /// ([`can_unload_each`]), and -- since both need them -- what the answer
    /// sees that is not drawn yet, and what draws the held nodes' space at
    /// the selection's levels ([`Selection::tiling`]): asked for whether
    /// seen or not, or the held node could never go.
    /// [`follow_visibility`](Self::follow_visibility)'s decision, apart from
    /// the GPU.
    fn leave_or_hold(&self, stale: Vec<NodeKey>) -> Stale {
        // Asked for by `follow_visibility` next, or already being meshed. A
        // stale node waits for the bare ones beside it as well as for its
        // replacements.
        let seen = loading_nodes(&self.visible, &self.resident);
        // Most of the stale nodes were held before and are kept by what
        // kept them then ([`Blocker`]): only the others are judged.
        let known: Vec<bool> = stale.iter().map(|&n| self.still_blocked(n)).collect();
        let look: Vec<NodeKey> = stale
            .iter()
            .zip(&known)
            .filter_map(|(&n, &known)| (!known).then_some(n))
            .collect();
        let verdicts = can_unload_each(
            &look,
            &self.selection,
            (&self.visible, self.sure),
            &self.resident,
            &seen,
        );
        let mut judged = verdicts.leave.into_iter().zip(verdicts.blockers);
        let (mut leave, mut hold) = (Vec::new(), Vec::new());
        let mut blocked = HashMap::default();
        for (n, known) in stale.into_iter().zip(known) {
            let (goes, blocker) = if known {
                (false, self.blocked.get(&n).copied())
            } else {
                judged.next().expect("a verdict each")
            };
            if goes {
                leave.push(n);
            } else {
                hold.push(n);
                if let Some(blocker) = blocker {
                    blocked.insert(n, blocker);
                }
            }
        }
        let mut replacing = NodeSet::default();
        let mut tiling = Vec::new();
        for &n in &hold {
            tiling.clear();
            self.selection.tiling(n, &mut tiling);
            replacing.extend(
                tiling
                    .iter()
                    .copied()
                    .filter(|&r| !self.sure.hidden(r, &self.visible)),
            );
        }
        Stale {
            leave,
            hold,
            seen,
            replacing,
            blocked,
        }
    }

    /// Every swap's lag so far, in frames (issue #378): a node with a
    /// replacement counted from the frame the search that first found it
    /// stale was started to the frame it actually unloaded, because its
    /// replacement had landed. A node nothing replaces, and one seen visible
    /// again before it swapped, never adds one (design decision 1 and the
    /// done-when list). No clock in here (rule 2) -- the caller converts
    /// frames to milliseconds with its own frame times, and to blocks with
    /// the flight speed.
    pub fn swap_lags(&self) -> &[u64] {
        &self.swap_lags
    }

    /// The boxes, in blocks (`max` exclusive), of the nodes whose swap lag
    /// is open right now: found stale by a search, still drawn because what
    /// replaces them has not landed. What `--bench flight` attributes a kept
    /// frame's stale terrain to (issue #384 decision 3). Sorted, so the
    /// `HashMap`'s order never reaches a result.
    pub fn open_swaps(&self) -> Vec<BlockBox> {
        let mut nodes: Vec<NodeKey> = self.swap_pending.keys().copied().collect();
        nodes.sort();
        boxes_in_blocks(nodes)
    }

    /// The boxes, in blocks (`max` exclusive), of the nodes the last search
    /// could see that are not drawn yet: being meshed, or awaiting their
    /// request -- the frontier the search marked seen but has not searched
    /// through, since its links have not arrived. Where a kept frame shows
    /// the far terrain, or nothing, in place of land that is still loading
    /// (issue #398 decision 1, share (b)). Sorted, like
    /// [`open_swaps`](Self::open_swaps).
    pub fn loading_nodes(&self) -> Vec<BlockBox> {
        let mut nodes: Vec<NodeKey> = loading_nodes(&self.visible, &self.resident);
        nodes.sort();
        boxes_in_blocks(nodes)
    }

    /// **The drawn nodes near `eye` that are coarser than their ring says**,
    /// and what each one waits for (issue #492, [`crate::late_nodes`]): of
    /// what `renderer` has in its arena, not of `resident` -- a node let go
    /// here is drawn until its replacements are uploaded. One whose
    /// replacements are drawn and that is only fading out is not late.
    /// Nothing in a frame of the game asks.
    pub fn late_near(
        &self,
        renderer: &Renderer,
        eye: [f32; 3],
        within: f32,
    ) -> Vec<(NodeKey, Waits)> {
        let center = ChunkCoord::from_world_pos(eye);
        let late: Vec<NodeKey> = renderer
            .resident_nodes()
            .filter(|&(id, leaving)| id.level > 0 && !leaving)
            .map(|(id, _)| NodeKey::new(id.level, id.pos))
            .filter(|&n| crate::late_nodes::blocks_to(n, eye) < within)
            .filter(|&n| {
                let rings = self.rings.schedule();
                node::coarser_than_its_ring(n, center, VERTICAL_LOD_SQUASH, rings)
            })
            .collect();
        if late.is_empty() {
            return Vec::new();
        }
        let queued = self.mesh_pool.queued();
        let mut tiling = Vec::new();
        let waits = |n: NodeKey, tiling: &mut Vec<NodeKey>| {
            if !self.resident.contains(&n) {
                return Waits::Upload;
            }
            if self.selection.contains(&n) {
                return Waits::Search;
            }
            tiling.clear();
            self.selection.tiling(n, tiling);
            tiling.retain(|r| !self.resident.contains(r) && !self.sure.hidden(*r, &self.visible));
            if tiling.is_empty() {
                Waits::Beside
            } else if tiling.iter().any(|&r| !self.mesh_pool.is_in_flight(r)) {
                Waits::Unasked
            } else if tiling.iter().any(|r| queued.contains(r)) {
                Waits::Queue
            } else {
                Waits::Worker
            }
        };
        late.into_iter()
            .map(|n| (n, waits(n, &mut tiling)))
            .collect()
    }

    /// Whether the search for the camera's current chunk has not been applied
    /// yet: the visible set is still the previous chunk's, so a node the new
    /// chunk wants and the old did not is in nobody's list (issue #398, the
    /// "not yet searched" part of share (b) that
    /// [`loading_nodes`](Self::loading_nodes) cannot name). For the
    /// measurement's log.
    pub fn search_behind(&self) -> bool {
        self.center.is_some_and(|c| !self.searched.contains(&c))
    }

    /// The blocks the terrain and its trees are made of: what the far
    /// terrain's stand-in grows the strip's trees from (#459,
    /// `FarStreaming::with_trees`), so they are the nodes' own, and what
    /// the far terrain's own trees are placed with (issue #433 item 1,
    /// `FarStreaming::with_far_trees`).
    pub fn blocks(&self) -> TerrainBlocks {
        self.blocks
    }

    /// The box, in blocks, every node of which is drawn now, and the box the
    /// nodes draw once loaded ([`voxel_box`](Self::voxel_box)); `None` while
    /// the two agree. Where they differ, the far terrain stands in for nodes
    /// not drawn yet -- requested, in flight, or not even searched for; as
    /// level 3 draws them once its stand-in is generated
    /// (`crate::far_streaming::far_stand`) -- so ground seen there in a kept
    /// frame is land still loading (issue #398 decision 1, share (b)),
    /// whichever list the node is or is not in yet.
    pub fn far_strip(&self) -> Option<(BlockBox, BlockBox)> {
        (self.far_hole != self.far_want).then(|| self.far_boxes())
    }

    /// The far terrain's hole and the box the voxels want, in blocks
    /// ([`voxel_box`](Self::voxel_box)), equal or not -- for a
    /// measurement's log (`crate::reload`).
    pub fn far_boxes(&self) -> (BlockBox, BlockBox) {
        let blocks = |(min, max): ([i32; 3], [i32; 3])| {
            (min.map(|c| (c * 16) as f32), max.map(|c| (c * 16) as f32))
        };
        (blocks(self.far_hole), blocks(self.far_want))
    }
}

/// The nodes in `visible` that are not in `resident`: seen, wanted, not
/// drawn -- in flight on the mesh pool or about to be requested. Pure, so
/// the rule is tested on its own.
fn loading_nodes<S: BuildHasher>(
    visible: &HashSet<NodeKey, S>,
    resident: &HashSet<NodeKey, S>,
) -> Vec<NodeKey> {
    visible
        .iter()
        .filter(|n| !resident.contains(n))
        .copied()
        .collect()
}

/// `nodes`' boxes in blocks, `max` exclusive, in the order given.
fn boxes_in_blocks(nodes: Vec<NodeKey>) -> Vec<BlockBox> {
    nodes
        .into_iter()
        .map(|n| {
            let (min, max) = node_box(n);
            (min.map(|c| (c * 16) as f32), max.map(|c| (c * 16) as f32))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_world::mesh::job_order;

    /// Issue #341, decision 5: the eye is under water when its cell is
    /// water and it is below the surface as that is drawn -- an eighth of a
    /// block under the top of a water cell with none over it. Standing in
    /// the top cell with the eye above the lowered surface is not under
    /// water; one cell down, under more water, it is at any height.
    /// Issue #341, decision 7: the depth the haze deepens with is how far
    /// under the water's drawn surface the eye is, and it is continuous: it
    /// falls to 0 as the eye rises to the surface (where the eye turns out
    /// of the water), does not step at a cell border, and is the same
    /// either side of a chunk's edge.
    #[test]
    fn the_eye_depth_is_the_distance_to_the_surface_over_it() {
        // Water in cells y 3..=9 of every column: its surface is drawn an
        // eighth under the top of cell 9.
        let sea = |[_, y, _]: [i32; 3]| (3..=9).contains(&y);
        let surface = 10.0 - cubara_voxel::WATER_SURFACE_DROP_16THS as f64 / 16.0;
        let at = |x: f64, y: f64| eye_water_depth(glam::DVec3::new(x, y, 0.5), sea);
        for y in [3.0, 3.5, 4.0, 5.99, 6.0, 8.5, 9.5, 9.8] {
            let want = (surface - y) as f32;
            assert!(
                (at(0.5, y) - want).abs() < 1e-5,
                "y {y}: {} vs {want}",
                at(0.5, y)
            );
        }
        // Across a cell border and a chunk's edge (x = 16, x = -0.0) the
        // value is the same function of the eye's height.
        for x in [15.999, 16.001, -0.001, 0.001] {
            assert_eq!(at(x, 5.0), at(0.5, 5.0));
        }
        let eps = 1.0e-3;
        assert!((at(0.5, 5.999) - at(0.5, 6.0 + eps)).abs() < 3.0 * eps as f32);
        // Rising to the surface, it goes to 0 where the eye comes out.
        assert!(at(0.5, surface - 1.0e-6) < 1.0e-5);
        assert_eq!(at(0.5, surface + 0.01), 0.0);
        // Out of the water altogether.
        assert_eq!(at(0.5, 2.5), 0.0);
        assert_eq!(at(0.5, 12.0), 0.0);
        // A column deeper than the scan reads as the scan's depth, not more.
        let deep = |[_, y, _]: [i32; 3]| (-1000..=0).contains(&y);
        let d = eye_water_depth(glam::DVec3::new(0.5, -500.0, 0.5), deep);
        assert!(
            d <= MAX_WATER_DEPTH_SCAN as f32 + 1.0 && d >= MAX_WATER_DEPTH_SCAN as f32 - 1.0,
            "{d}"
        );
    }

    /// **The game's frame is told that depth** (issue #341, decision 7):
    /// [`NodeStreaming::water_view`] is where the game and a flight take
    /// their view of the water from. Five cells of water high in the air and
    /// the eye in the lowest: without the depth the haze would stay the
    /// surface's however deep the eye went, and no other test would say so.
    #[test]
    fn the_games_view_of_the_water_carries_the_eyes_depth() {
        let s = real_streaming();
        let blocks = s.blocks();
        let mut world = crate::biomes::the_games_world();
        for y in 300..=304 {
            world.set_block(4, y, 4, blocks.water);
        }
        let surface = 305.0 - cubara_voxel::WATER_SURFACE_DROP_16THS as f64 / 16.0;
        let eye = glam::DVec3::new(4.5, 300.5, 4.5);
        let under = s.water_view(&world, blocks, eye, false);
        assert!(under.under_water);
        let want = (surface - eye.y) as f32;
        assert!(
            (under.depth - want).abs() < 1.0e-5,
            "{} vs {want}",
            under.depth
        );
        let above = s.water_view(&world, blocks, eye + glam::DVec3::Y * 6.0, false);
        assert!(!above.under_water);
        assert_eq!(above.depth, 0.0);
    }

    #[test]
    fn the_eye_is_under_water_below_the_surface_it_sees() {
        // Water in the column x = z = 0 from y = 10 up to and with y = 19.
        let sea = |[x, y, z]: [i32; 3]| x == 0 && z == 0 && (10..20).contains(&y);
        let at = |y: f64| eye_under_water(glam::DVec3::new(0.5, y, 0.5), sea);
        let drop = cubara_voxel::WATER_SURFACE_DROP_16THS as f64 / 16.0;
        assert!(drop > 0.0, "the surface is drawn below the cell's top");
        // The top cell: under water below the drawn surface, not above it.
        assert!(at(19.5));
        assert!(at(20.0 - drop - 0.01));
        assert!(!at(20.0 - drop + 0.01), "above the surface, in its cell");
        assert!(!at(20.5), "in the air over the sea");
        // A cell under more water: at any height in it.
        assert!(at(18.99), "the top of a cell with water over it");
        assert!(at(10.0));
        // Under the bed, and beside the water.
        assert!(!at(9.5));
        assert!(!eye_under_water(glam::DVec3::new(1.5, 15.0, 0.5), sea));
        // Below zero the cell is the floor's, not the truncation's.
        let low = |[_, y, _]: [i32; 3]| y == -1;
        assert!(eye_under_water(glam::DVec3::new(-0.5, -0.5, -0.5), low));
        assert!(!eye_under_water(glam::DVec3::new(-0.5, 0.5, -0.5), low));
    }

    /// Issue #341: a node's water names every node over its ground at a
    /// coarser level, nearest first, up to the coarsest a ring is drawn at
    /// -- and a node of that level names none.
    #[test]
    fn a_nodes_water_names_every_coarser_node_over_it() {
        let low = NodeKey::new(0, [5, -3, 9]);
        let named = coarser_nodes(low);
        let mut at = low;
        let mut expected = Vec::new();
        while at.level < ROOT_LEVEL {
            at = at.parent();
            expected.push(to_node_id(at));
        }
        assert_eq!(named.len(), ROOT_LEVEL as usize);
        assert_eq!(named, expected, "its ancestors, in order");
        assert!(coarser_nodes(NodeKey::new(ROOT_LEVEL, [1, 0, -1])).is_empty());
    }

    /// Issue #380, amendment A: a node that replaces a held one comes in
    /// one cell of the coarser level low -- whether it split from it (the
    /// held node is coarser, however many levels) or they merge into it --
    /// and a node that replaces nothing drawn does not.
    #[test]
    fn a_node_replacing_a_held_one_rises_by_the_coarser_levels_cell() {
        let top = NodeKey::new(3, [0, 0, 0]);
        let mid = NodeKey::new(2, [1, 0, 0]);
        let low = NodeKey::new(1, [2, 0, 0]);
        assert_eq!(mid.parent(), top);
        assert_eq!(low.parent(), mid);
        let elsewhere = NodeKey::new(1, [40, 0, 0]);
        let held = |n: &[NodeKey]| n.iter().copied().collect::<NodeSet>();
        // Split: below a held level-3 node, one and two levels down.
        assert_eq!(
            rises_of(&[mid, low, elsewhere], &held(&[top])),
            [4.0, 4.0, 0.0]
        );
        // Split below level 3: a level-2 cell.
        assert_eq!(rises_of(&[low], &held(&[mid])), [1.0]);
        // Merge: into level 2 and, two levels up, into level 3.
        assert_eq!(rises_of(&[mid], &held(&[low])), [1.0]);
        assert_eq!(rises_of(&[top], &held(&[low])), [4.0]);
        // Nothing held over or under it.
        assert_eq!(rises_of(&[mid], &held(&[elsewhere])), [0.0]);
        assert_eq!(rises_of(&[mid], &NodeSet::default()), [0.0]);
    }

    /// Issue #380, amendment A, through the streamer: the mesh of a node
    /// whose parent is held is handed to the renderer to rise by the
    /// parent's cell; with nothing held over it, to stand at once.
    #[test]
    fn a_mesh_replacing_a_held_node_is_handed_over_to_rise() {
        let world = crate::biomes::the_games_world();
        let surface = world.surface_height(8, 8);
        let child = NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 0);
        let parent = child.parent();
        let snapshot = Arc::new(world.snapshot());
        let mut rises = Vec::new();
        for held in [true, false] {
            let mut s = real_streaming();
            s.selection = Selection::of([child]);
            if held {
                s.held.insert(parent);
                s.resident.insert(parent);
            }
            s.mesh_pool
                .request(&snapshot, &s.registry, &s.layer_of, child, s.blocks);
            let mut built = Vec::new();
            for _ in 0..4_000 {
                built.extend(s.mesh_pool.poll());
                if !built.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let meshed = s.take_meshes(built);
            assert_eq!(meshed.len(), 1, "the surface's node has nothing to draw");
            rises.push(meshed[0].rise);
        }
        assert_eq!(rises, [swap_delta(parent.level), 0.0]);
    }

    /// Issue #380, amendment A: a node the selection draws with others
    /// sinks one cell of the coarser level before it leaves; one whose space
    /// nothing selected draws leaves at once, and one that is still selected is
    /// only no longer seen.
    #[test]
    fn a_swapped_node_sinks_by_the_coarser_levels_cell_and_a_dropped_one_not_at_all() {
        let node = NodeKey::new(2, [0, 0, 0]);
        let mut tiling = Vec::new();
        let split = Selection::of(node.each_child());
        assert_eq!(sink_of(node, &split, &mut tiling), 1.0);
        let deeper = Selection::of(node.each_child().flat_map(|c| c.children()));
        assert_eq!(sink_of(node, &deeper, &mut tiling), 1.0);
        let merged = Selection::of([node.parent()]);
        assert_eq!(sink_of(node, &merged, &mut tiling), 4.0);
        assert_eq!(
            sink_of(node.each_child().next().unwrap(), &split, &mut tiling),
            Leaving::UNSEEN
        );
        let gone = Selection::of([NodeKey::new(3, [9, 0, 0])]);
        assert_eq!(sink_of(node, &gone, &mut tiling), 0.0);
        let kept = Selection::of([node]);
        assert_eq!(sink_of(node, &kept, &mut tiling), Leaving::UNSEEN);
        // The renderer is handed each id with its sink.
        assert_eq!(
            leaving(vec![to_node_id(node)], &merged),
            [Leaving {
                id: to_node_id(node),
                sink: 4.0
            }]
        );
    }

    /// The renderer finds a sliding node's floor only while it is drawn
    /// under `cubara_render::MAX_LIFT` blocks low (`node_floor`): no swap
    /// slides one that far.
    #[test]
    fn no_swap_slides_a_node_further_than_the_renderer_can_follow() {
        for level in 0..=ROOT_LEVEL {
            assert!(swap_delta(level) < cubara_render::MAX_LIFT, "level {level}");
        }
        assert_eq!(swap_delta(0), 1.0);
        assert_eq!(swap_delta(3), 4.0);
    }

    /// Issue #424: the far terrain is left out only on the search's own
    /// word, about the chunk the eye is in, with nothing pending.
    #[test]
    fn the_far_terrain_is_out_of_sight_only_when_the_search_is_sure() {
        let shut_in = SearchState {
            here: true,
            pending: false,
            open_to_sky: false,
        };
        assert!(!far_in_sight(shut_in), "shut in underground");
        // A cave mouth, or the surface: the search found the sky.
        let open = SearchState {
            open_to_sky: true,
            ..shut_in
        };
        assert!(far_in_sight(open));
        // The eye has walked into the next chunk, not searched from yet: it
        // may be the one with the shaft in its roof. Nor is anything searched
        // on the first frame, or in a new world.
        let elsewhere = SearchState {
            here: false,
            ..shut_in
        };
        assert!(far_in_sight(elsewhere));
        // A block was dug out, or meshes arrived: the answer may change.
        let pending = SearchState {
            pending: true,
            ..shut_in
        };
        assert!(far_in_sight(pending));
    }

    /// The last search applied holds in `center` alone, and was asked for the
    /// box round it.
    fn answered_from(s: &mut NodeStreaming, center: ChunkCoord) {
        s.searched = vec![center];
        s.searched_box = node::covered_box_3d(center, s.rings.schedule());
    }

    /// No mesh on its way to the GPU.
    fn all_up() -> NodeSet {
        NodeSet::default()
    }

    fn real_streaming() -> NodeStreaming {
        streaming_with(ThreadBudget::of_this_machine())
    }

    fn streaming_with(threads: ThreadBudget) -> NodeStreaming {
        let registry = Arc::new(cubara_render::load_registry());
        NodeStreaming::new(
            registry,
            &cubara_server::assets::load_structure_registry(),
            &cubara_server::assets::load_ore_registry(),
            |_: &str| 0,
            threads,
        )
    }

    /// **A streamer selects by the rings it was given** (`--ring-schedule`,
    /// issue #492): the chunk 13 east of the eye is level 1's in the game's
    /// schedule (level 0 ends at 10) and level 0's with level 0 out to 16;
    /// and the search's answer is the selection `desired_nodes_3d` makes
    /// of those rings, whole.
    #[test]
    fn a_search_selects_by_the_streamers_own_rings() {
        let wide = Rings::parse("0:16,1:24,2:38,3:64").expect("a schedule the flag accepts");
        let center = ChunkCoord::new(0, 4, 0);
        let chunk = ChunkCoord::new(13, 4, 0);
        for (rings, level) in [(Rings::GAME, 1), (wide, 0)] {
            let mut s = real_streaming().with_rings(rings);
            s.start_search(&crate::biomes::the_games_world(), [8.0, 72.0, 8.0]);
            let done = s
                .searcher
                .done
                .recv_timeout(std::time::Duration::from_secs(120))
                .expect("the search answers");
            let holding: Vec<u32> = (0..=ROOT_LEVEL)
                .filter(|&l| {
                    done.selection
                        .nodes
                        .contains(&NodeKey::containing(chunk, l))
                })
                .collect();
            assert_eq!(holding, [level], "{rings}");
            let whole = node::desired_nodes_3d(center, VERTICAL_LOD_SQUASH, rings.schedule());
            assert_eq!(done.selection.nodes.len(), whole.len(), "{rings}");
            assert!(whole.iter().all(|n| done.selection.nodes.contains(n)));
        }
    }

    /// **The mesh pool runs the budget's workers**, not a number of its own
    /// (issue #454): two machines' budgets, so a pool that sized itself
    /// could not pass by matching the one it runs on.
    #[test]
    fn the_mesh_pool_takes_its_size_from_the_budget() {
        for cores in [4, 12] {
            let threads = ThreadBudget::for_cores(cores);
            let s = streaming_with(threads);
            assert_eq!(s.mesh_pool.workers(), threads.mesh, "{threads:?}");
        }
    }

    /// The search is one thread, and a budget that counts it as more is
    /// refused rather than handed a core nobody would use.
    #[test]
    #[should_panic(expected = "the visibility search is one thread")]
    fn a_budget_with_more_than_one_search_thread_is_refused() {
        let threads = ThreadBudget {
            search: 2,
            ..ThreadBudget::for_cores(8)
        };
        streaming_with(threads);
    }

    /// **What the node streaming asks of the mesh pool, and how long a swap
    /// waits for it, along the bench's flights** (#451's quiet bench: the
    /// swap lag rose with the near field's added nodes). GPU-free: the
    /// flight's eye at 60 frames a second; the game's selection and
    /// visibility search as [`NodeStreaming`] runs them (a search when the
    /// eye crosses a chunk, and ten frames after new links arrived); every
    /// node a search asks for built on this thread by the pool's own job
    /// (`build_node_shared`, one snapshot and parent cache per batch) and
    /// timed. Each job is classed by what it turned out to be: sky (above all
    /// the generator places, free), air (generated, nothing solid), rock
    /// (solid, nothing to draw) or ground (a mesh). Each batch is then run
    /// through a modelled pool of `MODEL_WORKERS` workers at the measured
    /// costs, in the order the game asks ([`request_order`]) and in nearest-
    /// first order alone, and for every node held for a swap the time until
    /// the last job it waits for is done ([`can_unload`]) is added to the
    /// search's own: a model of the swap lag without the frames between a
    /// search and its answer, or between a mesh and its upload. The spawn is loaded first, as the bench does,
    /// and not counted. Prints per flight; asserts nothing.
    #[test]
    #[ignore = "builds every node three flights ask for: cargo test -p cubara --release streaming_work_report -- --ignored --nocapture"]
    fn streaming_work_report() {
        use crate::flight::{eye_at, gate_flights, Flight, FLY_SPEED};
        use cubara_world::mesh::{build_node_shared, JobCache};
        use std::time::Instant;

        /// The pool the model runs: the mesh workers the thread budget
        /// gives the M3's eight hardware threads (#454).
        const MODEL_WORKERS: usize = ThreadBudget::for_cores(8).mesh;
        const CLASSES: [&str; 4] = ["sky", "air", "rock", "ground"];

        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(&cubara_server::assets::load_structure_registry(), &registry)
            .with_ores(&cubara_server::assets::load_ore_registry(), &registry);
        let layer_of = |_: &str| 0u32;
        let world = crate::biomes::the_games_world();
        let sky_from = cubara_world::WorldGen::highest_generated_y(blocks);
        let [low, _, down, peak] = gate_flights(&world.worldgen().fresh());
        let flights = [low, peak, down];
        // When each job of `order` is done if it goes through the modelled
        // pool, each taking `cost` -- in milliseconds from the batch's start.
        let finish = |order: &[NodeKey], cost: &HashMap<NodeKey, f64>| -> HashMap<NodeKey, f64> {
            let mut free = [0.0f64; MODEL_WORKERS];
            let mut done = HashMap::new();
            for n in order {
                let w = (0..MODEL_WORKERS)
                    .min_by(|&a, &b| free[a].total_cmp(&free[b]))
                    .unwrap_or(0);
                free[w] += cost[n];
                done.insert(*n, free[w]);
            }
            done
        };
        let quantiles = |mut v: Vec<f64>| -> String {
            v.sort_by(f64::total_cmp);
            let q = |p: f64| {
                v.get(((v.len() as f64 - 1.0) * p).round() as usize)
                    .copied()
                    .unwrap_or(0.0)
            };
            format!(
                "p50/p90/p99/max {:.0}/{:.0}/{:.0}/{:.0} ms",
                q(0.5),
                q(0.9),
                q(0.99),
                q(1.0)
            )
        };
        for (name, start, look, seconds) in flights {
            let flight = Flight {
                hour: None,
                start,
                look,
                speed: FLY_SPEED,
                seconds,
                fps: 60,
                every: 1.0,
                size: (1, 1),
                quality: crate::far_streaming::FarQuality::Off,
                far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
                far_trees: true,
                morph: true,
                transition: cubara_render::Transition::Morph,
                swap_fade: cubara_render::FADE,
                rings: crate::ring_schedule::Rings::GAME,
            };
            let mut links = Links::default();
            let mut resident: HashSet<NodeKey> = HashSet::new();
            let mut jobs = [0u64; 4];
            let mut time = [0.0f64; 4];
            let mut levels = [[0u64; 4]; 4];
            let (mut searches, mut search_ms, mut select_ms) = (0u64, Vec::new(), Vec::new());
            let (mut swaps_asked, mut swaps_nearest) = (Vec::new(), Vec::new());
            // One search and the batch it asks for, as `follow_visibility`
            // does it; `count` false for the spawn's.
            let mut round = |center: ChunkCoord, count: bool| -> usize {
                let began = Instant::now();
                let desired: HashSet<NodeKey> = node::desired_nodes_3d(
                    center,
                    VERTICAL_LOD_SQUASH,
                    node::DEFAULT_RING_SCHEDULE,
                )
                .into_iter()
                .collect();
                let selected = began.elapsed().as_secs_f64() * 1000.0;
                let known = |n: NodeKey| links.get(&n).copied();
                let sight = visibility::search(&[center], &desired, known, |_| false);
                let searched = began.elapsed().as_secs_f64() * 1000.0;
                links.retain(|&n, _| worth_remembering(n, &desired));
                let visible = sight.nodes;
                let selection = Selection::of(desired.iter().copied());
                let sure = Sure::of(sight.from, sight.sure_within);
                // Drawn nodes the selection has moved on from, or hidden for
                // sure: held while what tiles their space where it may be
                // seen is not all drawn -- and that asked for, seen or not --
                // gone at once otherwise.
                let stale: Vec<NodeKey> = resident
                    .iter()
                    .copied()
                    .filter(|&n| !selection.contains(&n) || sure.hidden(n, &visible))
                    .collect();
                let mut replacing: HashSet<NodeKey> = HashSet::new();
                let held: HashSet<NodeKey> = stale
                    .iter()
                    .copied()
                    .filter(|&n| {
                        if selection.contains(&n) {
                            return false;
                        }
                        let mut tiling = Vec::new();
                        selection.tiling(n, &mut tiling);
                        tiling.retain(|&r| !resident.contains(&r) && !sure.hidden(r, &visible));
                        let waits = !tiling.is_empty();
                        replacing.extend(tiling);
                        waits
                    })
                    .collect();
                resident.retain(|&n| {
                    (selection.contains(&n) && !sure.hidden(n, &visible)) || held.contains(&n)
                });
                let to_load: Vec<NodeKey> = visible
                    .iter()
                    .copied()
                    .chain(replacing)
                    .collect::<HashSet<NodeKey>>()
                    .into_iter()
                    .filter(|n| !resident.contains(n))
                    .collect();
                let asked: Vec<NodeKey> = request_order(to_load.clone(), &resident, &held, center)
                    .into_iter()
                    .map(|(n, _)| n)
                    .collect();
                // What each held node waits for: what replaces it, and the
                // bare nodes beside it (`can_unload`).
                let swaps: Vec<Vec<NodeKey>> = held
                    .iter()
                    .map(|&h| {
                        to_load
                            .iter()
                            .copied()
                            .filter(|&n| {
                                contains(node_box(h), node_box(n))
                                    || contains(node_box(n), node_box(h))
                                    || (bare(n, &resident) && beside(h, n))
                            })
                            .collect::<Vec<_>>()
                    })
                    .filter(|waits| !waits.is_empty())
                    .collect();
                let mut nearest = to_load;
                node::sort_nearest_first(&mut nearest, center);
                let snapshot = Arc::new(world.snapshot());
                let cache = JobCache::default();
                let mut cost = HashMap::new();
                for &node in &asked {
                    let began = Instant::now();
                    let built = build_node_shared(
                        &snapshot, &registry, &layer_of, node, blocks, &cache, true, None,
                    );
                    let took = began.elapsed().as_secs_f64() * 1000.0;
                    cost.insert(node, took);
                    let class = if built.geometry.is_some() {
                        3
                    } else if built.links != visibility::OPEN {
                        2
                    } else if node.world_origin()[1] > sky_from {
                        0
                    } else {
                        1
                    };
                    if count {
                        jobs[class] += 1;
                        time[class] += took;
                        levels[class][node.level as usize] += 1;
                    }
                    links.insert(node, built.links);
                }
                if count {
                    searches += 1;
                    search_ms.push(searched);
                    select_ms.push(selected);
                    for (order, lags) in
                        [(&asked, &mut swaps_asked), (&nearest, &mut swaps_nearest)]
                    {
                        let done = finish(order, &cost);
                        for waits in &swaps {
                            let last = waits.iter().map(|n| done[n]).fold(0.0, f64::max);
                            lags.push(searched + last);
                        }
                    }
                }
                // Everything asked for has arrived; what it replaces leaves.
                resident.retain(|n| visible.contains(n));
                resident.extend(asked.iter().copied());
                asked.len()
            };
            let at = ChunkCoord::from_world_pos(eye_at(&flight, 0.0));
            while round(at, false) > 0 {}
            let (mut center, mut since, mut fresh) = (at, 0u32, false);
            for f in 1..=(seconds * 60.0) as u32 {
                let here = ChunkCoord::from_world_pos(eye_at(&flight, f as f32 / 60.0));
                since += 1;
                if here != center || (fresh && since >= VISIBILITY_EVERY_FRAMES) {
                    center = here;
                    since = 0;
                    fresh = round(here, true) > 0;
                }
            }
            let total: f64 = time.iter().sum();
            println!(
                "FLIGHT {name} ({seconds} s): jobs {} = {}; job time {:.0} ms = {} ({:.0} ms per second of flight)",
                jobs.iter().sum::<u64>(),
                (0..4).map(|k| format!("{} {}", CLASSES[k], jobs[k])).collect::<Vec<_>>().join(", "),
                total,
                (0..4).map(|k| format!("{} {:.0}", CLASSES[k], time[k])).collect::<Vec<_>>().join(", "),
                total / seconds as f64,
            );
            for k in 0..4 {
                println!(
                    "  {name} {}: jobs by level {:?}, {:.3} ms a job",
                    CLASSES[k],
                    levels[k],
                    time[k] / jobs[k].max(1) as f64
                );
            }
            println!(
                "  {name} searches: {searches}, {} (of which the selection {})",
                quantiles(search_ms),
                quantiles(select_ms)
            );
            println!(
                "  {name} modelled swap lag, {} swaps that wait for a job: asked as the game asks {}; nearest first {}",
                swaps_asked.len(),
                quantiles(swaps_asked),
                quantiles(swaps_nearest)
            );
        }
    }

    /// **A node's trees reach the renderer with their own height, foot and
    /// morph** (#433 item 2): the conversion the live path, `--bench` and
    /// the transition study share. Distinct values in every field, so that
    /// a field read from the wrong place (or a constant) is seen.
    #[test]
    fn a_trees_placement_carries_its_own_height_foot_and_morph() {
        use cubara_world::mesh::NodeTree;
        use cubara_world::TreeSite;
        let tree = |x, z, base, height, morph| NodeTree {
            site: TreeSite {
                x,
                z,
                base,
                height,
                canopy_radius: 2,
                look: Default::default(),
            },
            morph,
            rise: morph.abs() + 1,
            drop: 0,
            boxes: false,
        };
        let placed = tree_placements(&[tree(10, -20, 31, 4, -2), tree(-7, 3, 55, 6, 3)]);
        assert_eq!(placed.len(), 2);
        assert_eq!(
            (
                placed[0].base,
                placed[0].height,
                placed[0].morph,
                placed[0].rise
            ),
            ([10, 31, -20], 4, -2, 3)
        );
        assert_eq!(
            (
                placed[1].base,
                placed[1].height,
                placed[1].morph,
                placed[1].rise
            ),
            ([-7, 55, 3], 6, 3, 4)
        );
    }

    /// Issue #332 decision 3 (#433: the silhouette): the real oak at levels
    /// 1-2, its silhouette from level 3 up -- the line `lod_probe.rs`'s M6 table's "instanced" column
    /// describes in prose rather than asserting against directly.
    #[test]
    fn tree_model_for_splits_at_level_three() {
        assert_eq!(tree_model_for(1), cubara_render::TreeModel::Oak);
        assert_eq!(tree_model_for(2), cubara_render::TreeModel::Oak);
        assert_eq!(tree_model_for(3), cubara_render::TreeModel::Silhouette);
        assert_eq!(tree_model_for(4), cubara_render::TreeModel::Silhouette);
    }

    /// New World replaces every block: nothing streamed from the old world may
    /// survive into the new one, or the old hills are drawn over the new
    /// terrain -- a resident node the new world also wants is never meshed
    /// again, because it looks already there.
    #[test]
    fn forgetting_the_world_leaves_nothing_of_it() {
        let mut s = real_streaming();
        let world = Arc::new(crate::biomes::the_games_world().snapshot());
        let (drawn, superseded, meshing) = (
            NodeKey::new(0, [0, 0, 0]),
            NodeKey::new(1, [1, 0, 0]),
            NodeKey::new(0, [5, 0, 5]),
        );
        s.resident.insert(drawn);
        s.resident.insert(superseded);
        s.held.insert(superseded);
        s.visible.insert(drawn);
        s.mesh_pool
            .request(&world, &s.registry, &s.layer_of, meshing, s.blocks);
        let built =
            cubara_world::mesh::build_node(&world, &s.registry, &|_: &str| 0, drawn, s.blocks);
        Arc::make_mut(&mut s.links).insert(drawn, built.links);
        s.center = Some(ChunkCoord::new(0, 0, 0));
        s.searching = true;
        let generation = s.generation;

        let unloaded: HashSet<NodeId> = s.forget_world().into_iter().collect();

        assert_eq!(
            unloaded,
            HashSet::from([to_node_id(drawn), to_node_id(superseded)]),
            "the renderer keeps drawing the old world"
        );
        assert!(
            s.resident.is_empty(),
            "the new world's meshes would be skipped"
        );
        assert!(s.held.is_empty());
        assert!(s.visible.is_empty());
        assert!(s.links.is_empty(), "the search walks the old world's caves");
        assert!(
            !s.mesh_pool.is_in_flight(meshing),
            "an old-world mesh can land"
        );
        assert_eq!(s.center, None, "the next update would not search again");
        assert!(!s.searching, "waiting on a search that no longer counts");
        assert!(
            s.generation > generation,
            "an old-world search can still land"
        );
    }

    /// Chunks a node covers: `2^level` on each axis from its own grid position.
    fn covers(node: NodeKey) -> Vec<[i32; 3]> {
        let e = 1i32 << node.level;
        let [x, y, z] = node.pos;
        let mut out = Vec::new();
        for cx in x * e..x * e + e {
            for cy in y * e..y * e + e {
                for cz in z * e..z * e + e {
                    out.push([cx, cy, cz]);
                }
            }
        }
        out
    }

    fn children_of(node: NodeKey) -> Vec<NodeKey> {
        let finer = node.level - 1;
        let [x, y, z] = node.pos;
        let mut out = Vec::new();
        for dx in 0..2 {
            for dy in 0..2 {
                for dz in 0..2 {
                    out.push(NodeKey::new(finer, [2 * x + dx, 2 * y + dy, 2 * z + dz]));
                }
            }
        }
        out
    }

    /// The owner walked towards a mountain and saw it flicker (#262): the
    /// coarse node left the arena the instant it stopped being visible, while
    /// its eight replacements were still on the worker pool.
    #[test]
    fn a_node_stays_until_every_child_replacing_it_has_arrived() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let kids = children_of(parent);
        let visible: HashSet<NodeKey> = kids.iter().copied().collect();

        // Nothing has arrived: holding it is the only thing that is not a hole.
        let mut resident: HashSet<NodeKey> = HashSet::from([parent]);
        assert!(!can_unload(parent, &visible, &resident, &[]));

        // Seven of eight is still a hole -- an `any` here instead of `all`
        // would leave one eighth of the mountain missing, which is precisely
        // the shape of the bug being fixed.
        for kid in kids.iter().take(7) {
            resident.insert(*kid);
            assert!(
                !can_unload(parent, &visible, &resident, &[]),
                "released with {kid:?} the last one missing"
            );
        }
        resident.insert(kids[7]);
        assert!(can_unload(parent, &visible, &resident, &[]));
    }

    /// Walking away merges eight into one, and had the identical hole. A fix
    /// that only handled splitting would pass the test above and still flicker
    /// on the way back down the mountain.
    #[test]
    fn eight_children_stay_until_the_parent_replacing_them_has_arrived() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let kids = children_of(parent);
        let visible: HashSet<NodeKey> = HashSet::from([parent]);
        let resident: HashSet<NodeKey> = kids.iter().copied().collect();

        for kid in &kids {
            assert!(!can_unload(*kid, &visible, &resident, &[]));
        }
        let with_parent: HashSet<NodeKey> = resident.union(&visible).copied().collect();
        for kid in &kids {
            assert!(can_unload(*kid, &visible, &with_parent, &[]));
        }
    }

    /// **The low flight's hole, on the side that lets a node go** (issue
    /// #423). A level-1 node splits; its eight children have arrived. One of
    /// them shows a pit the parent drew shut, and the pit's floor is in the
    /// node below -- which nothing has drawn so far and which is still being
    /// meshed. Letting the parent go now shows sky at the bottom of the pit.
    #[test]
    fn a_node_stays_until_the_bare_node_beside_it_has_arrived() {
        let parent = NodeKey::new(1, [11, 1, 2]);
        let kids = children_of(parent);
        // Under the parent's box, beside it: the level-0 node below a child.
        let below = NodeKey::new(0, [22, 1, 5]);
        assert!(beside(parent, below) && !kids.contains(&below));
        let visible: HashSet<NodeKey> = kids.iter().copied().chain([below]).collect();
        let mut resident: HashSet<NodeKey> = kids.iter().copied().chain([parent]).collect();

        assert!(
            !can_unload(parent, &visible, &resident, &[below]),
            "released with the node under the pit's floor still loading"
        );
        // It arrived: nothing is loading, and the parent goes.
        resident.insert(below);
        assert!(can_unload(parent, &visible, &resident, &[]));
    }

    /// A split parent whose children are all drawn, held, with the bare
    /// node under one of them seen: the streamer's own state for the two
    /// tests below.
    fn held_parent_beside_a_bare_node(s: &mut NodeStreaming) -> (NodeKey, NodeKey) {
        let parent = NodeKey::new(1, [11, 1, 2]);
        let below = NodeKey::new(0, [22, 1, 5]);
        for kid in children_of(parent) {
            s.visible.insert(kid);
            s.resident.insert(kid);
        }
        s.visible.insert(below);
        s.selection = sel(&s.visible);
        s.resident.insert(parent);
        (parent, below)
    }

    /// The rule above reaches the frame: as meshes land, a held node is let
    /// go only once the bare node beside it is no longer **in the mesh
    /// pool** -- which is where the frame reads what is still loading from.
    #[test]
    fn a_held_node_is_not_released_while_the_pool_meshes_a_bare_node_beside_it() {
        let mut s = real_streaming();
        let world = Arc::new(crate::biomes::the_games_world().snapshot());
        let (parent, below) = held_parent_beside_a_bare_node(&mut s);
        s.held.insert(parent);
        s.mesh_pool
            .request(&world, &s.registry, &s.layer_of, below, s.blocks);

        assert_eq!(
            s.release_held(&mut ()),
            Vec::new(),
            "released while the node beside it was being meshed"
        );
        assert!(s.held.contains(&parent) && s.resident.contains(&parent));
        // The pool no longer meshes it -- it landed, or was given up -- and
        // the parent goes. Read from the pool and not from what is seen and
        // not drawn: a node nobody is meshing would never land, and waiting
        // for it would hold the parent for ever.
        s.mesh_pool.cancel([below]);
        assert_eq!(s.release_held(&mut ()), vec![to_node_id(parent)]);
        assert!(!s.held.contains(&parent) && !s.resident.contains(&parent));
    }

    /// And it reaches a search's answer: a stale node whose replacements are
    /// all drawn already is still held for the bare node that answer has
    /// just seen beside it, which is about to be asked for.
    #[test]
    fn a_search_answer_holds_a_node_for_the_bare_node_it_sees_beside_it() {
        let mut s = real_streaming();
        let (parent, below) = held_parent_beside_a_bare_node(&mut s);

        let stale = s.leave_or_hold(vec![parent]);
        assert_eq!(
            (stale.leave, stale.hold),
            (Vec::new(), vec![parent]),
            "left with the node beside it not asked for yet"
        );
        assert_eq!(stale.seen, vec![below], "what is seen and not drawn");
        // With that node drawn nothing is loading, and the parent leaves.
        s.resident.insert(below);
        let stale = s.leave_or_hold(vec![parent]);
        assert_eq!(
            (stale.leave, stale.hold, stale.seen),
            (vec![parent], Vec::new(), Vec::new())
        );
    }

    /// An answer from `center` of `s`'s current search that selects
    /// `selected` and sees `seen`, and is sure of nothing else -- the search
    /// of a camera that has outrun the meshes ([`Sure::NOTHING`]).
    fn answer_of(
        s: &NodeStreaming,
        center: ChunkCoord,
        selected: impl IntoIterator<Item = NodeKey>,
        seen: impl IntoIterator<Item = NodeKey>,
    ) -> SearchDone {
        SearchDone {
            generation: s.generation,
            frame: s.frame,
            center,
            holds_for: vec![center],
            forget: Vec::new(),
            selection: Selection::of(selected),
            visible: seen.into_iter().collect(),
            sure: Sure::NOTHING,
            sky: Vec::new(),
            behind: Vec::new(),
            open_to_sky: true,
        }
    }

    /// The selection round a chunk near the origin, as the search thread
    /// works it out.
    fn selection_round(center: ChunkCoord) -> Vec<NodeKey> {
        node::desired_nodes_3d(center, VERTICAL_LOD_SQUASH, node::DEFAULT_RING_SCHEDULE)
    }

    /// **Drawn ground stays while it is selected, seen or not, where the
    /// search cannot be sure it is hidden** (#454, the owner's rule of
    /// 2026-11-29). A search can only say what it reached, and on a machine
    /// slower than the camera it reaches little: on the low flight with one
    /// mesh worker ten times slow, the camera flew into ground no mesh had
    /// arrived for, an answer saw 7 nodes, and every drawn node it did not
    /// reach was let go at once -- 6,292 of them, half the screen sky. Every
    /// node of the selection drawn, an answer that sees one and is sure of
    /// nothing else ([`Sure::NOTHING`]): nothing leaves, nothing is held,
    /// nothing is asked for.
    #[test]
    fn drawn_ground_stays_while_it_is_selected_seen_or_not() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        s.resident.extend(selected.iter().copied());
        let seen = NodeKey::containing(center, 0);
        assert!(selected.contains(&seen));

        let answered = s.take_answer(answer_of(&s, center, selected.iter().copied(), [seen]));
        assert!(
            answered.unload.is_empty(),
            "{} drawn nodes let go for not being seen",
            answered.unload.len()
        );
        assert!(s.held.is_empty(), "{} held", s.held.len());
        assert_eq!(s.resident.len(), selected.len());
        assert!(answered.load.is_empty(), "{:?}", answered.load);
    }

    /// **Empty air is drawn as it stands** (2026-12-16): what the search saw
    /// and knew for sky is resident at once, open from then on, and nobody is
    /// asked to mesh it; the ground it saw is asked for. Where a mesh has
    /// said what is there since the search started -- a block placed in the
    /// sky -- that is newer, and stays.
    #[test]
    fn known_sky_is_drawn_without_asking_for_a_mesh() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let here = NodeKey::containing(center, 0);
        let over = NodeKey::containing(ChunkCoord::new(3, 5, -2), 0);
        let built_in = NodeKey::containing(ChunkCoord::new(4, 5, -2), 0);
        let under = NodeKey::containing(ChunkCoord::new(3, 3, -2), 0);
        let seen = [here, over, built_in, under];
        assert!(seen.iter().all(|n| selected.contains(n)));
        let closed = [cubara_voxel::FaceLinks::NONE; 8];
        Arc::make_mut(&mut s.links).insert(built_in, closed);

        let done = SearchDone {
            sky: vec![here, over, built_in],
            ..answer_of(&s, center, selected.iter().copied(), seen)
        };
        let answered = s.take_answer(done);
        assert_eq!(answered.load, [(under, None)], "only ground is meshed");
        assert!(answered.unload.is_empty());
        assert!(s.resident.contains(&here) && s.resident.contains(&over));
        assert_eq!(s.links.get(&over), Some(&visibility::OPEN));
        assert_eq!(s.links.get(&built_in), Some(&closed), "what a mesh found");
        assert!(!s.links.contains_key(&under));
    }

    /// **Air that somebody built in while the search ran is meshed**: the
    /// search began when it was empty and says it is sky, and nobody else asks
    /// for it, for it was neither selected nor drawn when the block came.
    #[test]
    fn a_block_put_in_the_sky_while_the_search_ran_is_meshed() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let here = NodeKey::containing(center, 0);
        let built_in = NodeKey::containing(ChunkCoord::new(3, 5, -2), 0);
        let done = SearchDone {
            sky: vec![here, built_in],
            ..answer_of(&s, center, selected.iter().copied(), [here, built_in])
        };

        let mut world = crate::biomes::the_games_world();
        world.set_block(
            3 * 16 + 15,
            5 * 16,
            -2 * 16 + 7,
            cubara_voxel::BlockId::STONE,
        );
        let answered = s.take_answer_today(&world, done);
        assert_eq!(answered.load, [(built_in, None)], "only what was built in");
        assert!(s.resident.contains(&here) && !s.resident.contains(&built_in));
    }

    /// **A drawn node leaves only once all that draws its space at the
    /// selection's levels is drawn -- however many levels away, seen or
    /// not.** A level-2 node round the camera whose space the selection now
    /// draws as 64 level-0 nodes (the camera came two rings closer between
    /// two answers, as a slow machine's search lets it): held, every one of
    /// the 64 asked for though the answer sees one, and let go with the
    /// last. The swap rule's replacements were one level either way, and
    /// seen: none here, so it left at once with nothing in its place.
    #[test]
    fn a_node_waits_for_all_that_tiles_its_space_however_many_levels_away() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let coarse = NodeKey::containing(center, 2);
        let tiles: Vec<NodeKey> = selected
            .iter()
            .copied()
            .filter(|&n| contains(node_box(coarse), node_box(n)))
            .collect();
        assert!(
            tiles.len() == 64 && tiles.iter().all(|n| n.level == 0),
            "{tiles:?}"
        );
        s.resident.insert(coarse);

        let answered = s.take_answer(answer_of(&s, center, selected.iter().copied(), [tiles[0]]));
        assert!(
            answered.unload.is_empty(),
            "let go with nothing drawn in its place"
        );
        assert!(s.held.contains(&coarse));
        for t in &tiles {
            let asked = answered.load.iter().any(|(n, _)| n == t);
            assert!(asked, "{t:?} not asked for");
        }
        for &t in &tiles[..63] {
            s.resident.insert(t);
        }
        assert!(
            s.release_held(&mut ()).is_empty(),
            "let go before the last of its space was drawn"
        );
        s.resident.insert(tiles[63]);
        assert_eq!(s.release_held(&mut ()), vec![to_node_id(coarse)]);
    }

    /// What a held node waits for is not given up while it waits: the next
    /// answer, seeing as little, leaves every unseen node of its space in
    /// the pool. Given up, it would never land, and the node would be held
    /// for ever.
    #[test]
    fn a_held_nodes_unseen_replacements_are_not_given_up() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let coarse = NodeKey::containing(center, 2);
        s.resident.insert(coarse);
        let seen = NodeKey::containing(center, 0);
        let answered = s.take_answer(answer_of(&s, center, selected.iter().copied(), [seen]));
        let world = Arc::new(crate::biomes::the_games_world().snapshot());
        for &n in &answered.load {
            s.mesh_pool
                .request_all(&world, &s.registry, &s.layer_of, [n], s.blocks);
        }
        assert!(answered.load.len() > 1);
        s.take_answer(answer_of(&s, center, selected.iter().copied(), [seen]));
        for (n, _) in &answered.load {
            assert!(
                s.mesh_pool.is_in_flight(*n),
                "{n:?} given up while held for"
            );
        }
    }

    /// `docs/WATER_FLOW.md` §6.3: what changed is meshed again where level 0
    /// is drawn. Water that runs on beyond asks the workers for nothing.
    #[test]
    fn a_changed_chunk_is_meshed_again_only_where_level_0_is_drawn() {
        let mut s = real_streaming();
        let near = ChunkCoord::new(3, 4, -2);
        let far = ChunkCoord::new(near.x + 14, near.y, near.z);
        s.selection = Selection::of(selection_round(near));
        let [here, there] = [near, far].map(|cc| NodeKey::containing(cc, 0));
        assert!(s.selection.contains(&here) && !s.selection.contains(&there));
        s.invalidate(&crate::biomes::the_games_world(), &[near, far]);
        assert!(s.mesh_pool.is_in_flight(here));
        assert!(!s.mesh_pool.is_in_flight(there), "a mesh nobody draws");
    }

    /// `docs/WATER_FLOW.md` D11 (T44): water runs in every chunk that is drawn at
    /// level 0, so none is seen that stands still because nobody is near. The
    /// eye's chunk is his body's, or the one over it.
    #[test]
    fn water_runs_in_every_chunk_level_0_draws() {
        for eye in [ChunkCoord::new(3, 4, -2), ChunkCoord::new(-8, -5, 7)] {
            let level_0 = selection_round(eye).into_iter().filter(|n| n.level == 0);
            let drawn: Vec<ChunkCoord> = level_0
                .map(|n| ChunkCoord::new(n.pos[0], n.pos[1], n.pos[2]))
                .collect();
            assert!(drawn.len() > 5_000, "{} chunks", drawn.len());
            for body in [eye, ChunkCoord::new(eye.x, eye.y - 1, eye.z)] {
                for &chunk in &drawn {
                    let near = cubara_world::fluid::near_a_player(&[body], chunk);
                    assert!(near.is_some(), "{chunk:?} is drawn from {body:?}");
                }
            }
        }
    }

    /// A drawn chunk that changed shows it, though the search does not see the
    /// chunk, or another level is to draw it soon: water runs behind the
    /// player too. Given up, the old mesh stood there when he turned round.
    #[test]
    fn a_drawn_chunk_that_changed_is_never_given_up() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let world = crate::biomes::the_games_world();
        let ground = |x: i32, z: i32| {
            let top = world.surface_height(x * 16, z * 16);
            ChunkCoord::from_block(x * 16, top, z * 16)
        };
        // One drawn where the search does not look, and one held: it has left
        // the selection, and what draws its space is not there yet.
        let (behind, held) = (ground(9, -2), ground(30, -2));
        let [unseen, leaving] = [behind, held].map(|cc| NodeKey::containing(cc, 0));
        s.resident.extend([unseen, leaving]);
        s.invalidate(&world, &[behind, held]);
        let camera = NodeKey::containing(center, 0);
        let mut done = answer_of(&s, center, selected.iter().copied(), [camera]);
        done.sure = Sure::NOTHING;
        s.take_answer(done);
        assert!(s.resident.contains(&unseen) && s.held.contains(&leaving));
        for n in [unseen, leaving] {
            assert!(s.mesh_pool.is_in_flight(n), "{n:?} is given up");
        }
        let mut built = Vec::new();
        for _ in 0..4_000 {
            built.extend(s.mesh_pool.poll());
            if built.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let drawn: HashSet<NodeId> = s.take_meshes(built).iter().map(|m| m.id).collect();
        let both = HashSet::from([to_node_id(unseen), to_node_id(leaving)]);
        assert_eq!(drawn, both, "the new mesh is not drawn");
    }

    /// A mesh that lands is drawn while its node is selected and may be
    /// seen -- a held node's unseen replacement is one -- and not once its
    /// node has left the selection, or the search is sure it is hidden;
    /// what it joins is remembered either way.
    #[test]
    fn a_mesh_lands_drawn_if_it_is_selected_seen_or_not() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let camera = NodeKey::containing(center, 0);
        s.selection = Selection::of(selected.iter().copied());
        s.sure = Sure {
            from: Some(node_box(camera)),
            within: 6,
        };
        let near = NodeKey::containing(ChunkCoord::new(5, 4, -2), 0);
        let unseen = selected
            .iter()
            .copied()
            .find(|&n| visibility::reach_chunks(node_box(camera), n) > 20)
            .expect("a node far out");
        let gone = NodeKey::new(0, [500, 4, 0]);
        assert!(s.selection.contains(&near) && !s.selection.contains(&gone));
        let world = Arc::new(crate::biomes::the_games_world().snapshot());
        for n in [unseen, near, gone] {
            s.mesh_pool
                .request(&world, &s.registry, &s.layer_of, n, s.blocks);
        }
        let mut built = Vec::new();
        for _ in 0..4_000 {
            built.extend(s.mesh_pool.poll());
            if built.len() == 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(built.len(), 3, "the pool never meshed them");
        s.take_meshes(built);
        assert!(
            s.resident.contains(&unseen),
            "selected, unseen, not sure: not drawn"
        );
        assert!(!s.resident.contains(&near), "hidden for sure, drawn");
        assert!(!s.resident.contains(&gone), "drawn out of the selection");
        assert!(
            s.links.contains_key(&gone) && s.links.contains_key(&near),
            "what they join forgotten"
        );
    }

    /// **Ground the search is sure is hidden leaves** (#454): drawn and
    /// selected, not seen, and nearer the camera's node than any node the
    /// search met that nothing is known about. What lies as far out as that
    /// stays, seen or not: the search cannot tell. A search that met no
    /// unknown node is sure of everything it did not see -- the streamer
    /// before #454, which keeps a hidden cave drawn behind a crack in the
    /// ground in front of it out of a finished frame whose frame in flight
    /// did not draw it (the down flight at t 12.33 s).
    #[test]
    fn ground_the_search_is_sure_is_hidden_leaves() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let camera = NodeKey::containing(center, 0);
        assert!(selected.contains(&camera));
        let near = NodeKey::containing(ChunkCoord::new(5, 4, -2), 0);
        let far = selected
            .iter()
            .copied()
            .find(|&n| visibility::reach_chunks(node_box(camera), n) > 20)
            .expect("a node far out");
        s.resident.extend([camera, near, far]);
        let mut done = answer_of(&s, center, selected.iter().copied(), [camera]);
        done.sure = Sure {
            from: Some(node_box(camera)),
            within: 6,
        };
        let answered = s.take_answer(done);
        assert_eq!(
            answered.unload,
            vec![to_node_id(near)],
            "hidden for sure, and drawn"
        );
        assert!(
            s.resident.contains(&far),
            "beyond what it is sure of: stays"
        );
        assert!(s.resident.contains(&camera));
        // Sure of everything: the far one goes too.
        let mut done = answer_of(&s, center, selected.iter().copied(), [camera]);
        done.sure = Sure::of(Some(node_box(camera)), None);
        let answered = s.take_answer(done);
        assert_eq!(answered.unload, vec![to_node_id(far)]);
    }

    /// A node the selection has moved on from waits only for what of its
    /// space may be seen: the selected nodes over it that the search is
    /// sure are hidden are neither waited for nor asked for.
    #[test]
    fn a_swap_waits_for_none_of_its_space_the_search_is_sure_is_hidden() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let coarse = NodeKey::containing(center, 2);
        let tiles: Vec<NodeKey> = selected
            .iter()
            .copied()
            .filter(|&n| contains(node_box(coarse), node_box(n)))
            .collect();
        assert_eq!(tiles.len(), 64);
        s.resident.insert(coarse);
        // The camera's node is one of them; the search sees it and one more.
        let camera = NodeKey::containing(center, 0);
        assert!(tiles.contains(&camera) && tiles[0] != camera);
        let seen = [camera, tiles[0]];
        let mut done = answer_of(&s, center, selected.iter().copied(), seen);
        done.sure = Sure::of(Some(node_box(camera)), None);
        let answered = s.take_answer(done);
        assert!(
            s.held.contains(&coarse),
            "let go before what may be seen was drawn"
        );
        let mut load: Vec<NodeKey> = answered.load.iter().map(|(n, _)| *n).collect();
        load.sort();
        let mut want = seen.to_vec();
        want.sort();
        assert_eq!(load, want, "asked for what is hidden for sure");
        s.resident.insert(camera);
        assert!(
            s.release_held(&mut ()).is_empty(),
            "let go before what is seen was drawn"
        );
        s.resident.insert(tiles[0]);
        assert_eq!(s.release_held(&mut ()), vec![to_node_id(coarse)]);
    }

    /// A drawn node whose space has left the render distance -- nothing
    /// selected draws any of it -- leaves at once: the far terrain draws
    /// there.
    #[test]
    fn a_node_out_of_the_render_distance_stays_until_the_far_terrain_draws_its_ground() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let gone = NodeKey::new(3, [40, 0, 40]);
        let other = NodeKey::new(3, [41, 0, 40]);
        s.resident.extend([gone, other]);
        let answered = s.take_answer(answer_of(&s, center, selection_round(center), []));
        // Not let go with the answer, nor held for a replacement: nothing
        // selected draws its space.
        assert!(answered.unload.is_empty(), "{:?}", answered.unload);
        assert!(s.held.is_empty() && s.resident.contains(&gone));
        assert_eq!(s.beyond.len(), 2);
        assert!(!s.settled(), "ground waiting for the far terrain");
        // The far terrain draws one of them: that one goes, the other stays.
        assert!(s.take_over(|_| false).is_empty());
        assert_eq!(s.take_over(|n| n == gone), vec![to_node_id(gone)]);
        assert!(!s.resident.contains(&gone) && s.resident.contains(&other));
        // Back in the render distance before it went: the selection's again.
        let home = ChunkCoord::new(41 * 8, 4, 40 * 8);
        s.take_answer(answer_of(&s, home, selection_round(home), [other]));
        assert!(s.beyond.is_empty() && s.resident.contains(&other));
        // With no far terrain nothing is waited for: the next hand-over.
        s.take_answer(answer_of(&s, center, selection_round(center), []));
        assert_eq!(s.take_over(|_| true), vec![to_node_id(other)]);
        assert!(s.beyond.is_empty() && !s.resident.contains(&other));
    }

    /// An answer drops the links it found not worth remembering -- but not
    /// a drawn node's: the search goes through the space a drawn node draws
    /// on what is known of it (`cubara_world::visibility`'s stand-in), and a
    /// held node two levels from the selection whose links were forgotten
    /// left the ground round a slow machine's camera unknown, a wall on
    /// every side: the 7 nodes above.
    #[test]
    fn an_answer_forgets_no_drawn_nodes_links() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(3, 4, -2);
        let (drawn, gone) = (NodeKey::new(2, [50, 0, 50]), NodeKey::new(2, [52, 0, 50]));
        let links = Arc::make_mut(&mut s.links);
        links.insert(drawn, visibility::OPEN);
        links.insert(gone, visibility::OPEN);
        s.resident.insert(drawn);
        let mut done = answer_of(&s, center, [NodeKey::containing(center, 0)], []);
        done.forget = vec![drawn, gone];
        s.take_answer(done);
        assert!(
            s.links.contains_key(&drawn),
            "a drawn node's links forgotten"
        );
        assert!(!s.links.contains_key(&gone));
    }

    /// **What tiles a node's space is exactly its space**
    /// ([`Selection::tiling`]): for nodes up to three levels either side of
    /// a real selection's, the nodes it gives are the selected nodes that
    /// overlap it -- the one holding it, or those inside it filling it once
    /// -- and none when no selected node does.
    #[test]
    fn the_tiling_is_the_selected_nodes_over_a_nodes_space() {
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let selection = Selection::of(selected.iter().copied());
        let mut probes: Vec<NodeKey> =
            vec![NodeKey::new(3, [40, 0, 40]), NodeKey::new(0, [500, 4, 0])];
        for &n in selected.iter().step_by(400) {
            let mut up = n;
            while up.level < ROOT_LEVEL {
                up = up.parent();
                probes.push(up);
            }
            let mut down = vec![n];
            for _ in 0..3 {
                down = down.iter().flat_map(|d| d.each_child()).collect();
                probes.extend(down.iter().step_by(7).copied());
            }
        }
        let volume = |n: NodeKey| i64::from(n.extent_chunks()).pow(3);
        let (mut coarser, mut finer, mut none) = (0, 0, 0);
        for p in probes {
            let mut tiling = Vec::new();
            selection.tiling(p, &mut tiling);
            tiling.sort();
            let mut over: Vec<NodeKey> = selected
                .iter()
                .copied()
                .filter(|&n| overlaps(node_box(n), node_box(p)))
                .collect();
            over.sort();
            assert_eq!(tiling, over, "{p:?}");
            match tiling.as_slice() {
                [] => none += 1,
                [one] if contains(node_box(*one), node_box(p)) => coarser += 1,
                _ => {
                    finer += 1;
                    assert_eq!(
                        tiling.iter().map(|&n| volume(n)).sum::<i64>(),
                        volume(p),
                        "{p:?}"
                    );
                }
            }
        }
        // Not vacuous: every case met.
        assert!(
            coarser > 10 && finer > 10 && none >= 2,
            "{coarser} {finer} {none}"
        );
    }

    /// Only a **bare** node **beside** it holds a node back. Anything else
    /// that is loading has something drawn in its place, or cannot be seen
    /// into from this node's space -- and waiting for those would tie every
    /// swap to every other.
    #[test]
    fn a_node_does_not_wait_for_what_is_drawn_meanwhile_or_not_beside_it() {
        let parent = NodeKey::new(1, [11, 1, 2]);
        let kids = children_of(parent);
        let with = |more: &[NodeKey]| -> HashSet<NodeKey> {
            kids.iter().copied().chain(more.iter().copied()).collect()
        };
        let drawn = |more: &[NodeKey]| -> HashSet<NodeKey> {
            kids.iter()
                .copied()
                .chain([parent])
                .chain(more.iter().copied())
                .collect()
        };

        // A neighbour's child, with that neighbour still drawn: the
        // neighbour stands in its place until it arrives.
        let neighbour = NodeKey::new(1, [12, 1, 2]);
        let its_child = children_of(neighbour)[0];
        assert!(beside(parent, its_child));
        assert!(can_unload(
            parent,
            &with(&[its_child]),
            &drawn(&[neighbour]),
            &[its_child]
        ));
        // The same child with the neighbour gone is bare, and is waited for.
        assert!(!can_unload(
            parent,
            &with(&[its_child]),
            &drawn(&[]),
            &[its_child]
        ));

        // A coarser node merging beside it, its children still drawn.
        let merging = NodeKey::new(2, [6, 0, 1]);
        let one_of_its = children_of(merging)[0];
        assert!(beside(parent, merging));
        assert!(can_unload(
            parent,
            &with(&[merging]),
            &drawn(&[one_of_its]),
            &[merging]
        ));
        assert!(!can_unload(
            parent,
            &with(&[merging]),
            &drawn(&[]),
            &[merging]
        ));

        // A node beside it that is being meshed again after an edit: its
        // earlier mesh is drawn meanwhile.
        let edited = NodeKey::new(0, [22, 1, 5]);
        assert!(beside(parent, edited));
        assert!(can_unload(
            parent,
            &with(&[edited]),
            &drawn(&[edited]),
            &[edited]
        ));

        // Bare, and not beside: two nodes away, and touching only an edge.
        let far = NodeKey::new(0, [26, 2, 4]);
        let edge = NodeKey::new(0, [24, 1, 4]);
        assert!(!beside(parent, far) && !beside(parent, edge));
        assert!(can_unload(
            parent,
            &with(&[far, edge]),
            &drawn(&[]),
            &[far, edge]
        ));

        // And a node nothing replaces leaves at once whatever is loading
        // beside it: its place is not being looked into any more.
        let gone = NodeKey::new(1, [40, 0, 40]);
        let beside_it = NodeKey::new(1, [41, 0, 40]);
        assert!(can_unload(
            gone,
            &HashSet::from([beside_it]),
            &HashSet::from([gone]),
            &[beside_it]
        ));
    }

    /// **The links an answer forgets are exactly those `retain` used to
    /// drop** (#454): worked out on the search thread from the links it
    /// started from, they leave the same map behind as keeping only what
    /// is worth remembering -- a node of the render distance, its parent,
    /// its children -- did.
    #[test]
    fn the_links_an_answer_forgets_are_those_not_worth_remembering() {
        let desired: HashSet<NodeKey> = node::desired_nodes_3d(
            ChunkCoord::new(0, 2, 0),
            VERTICAL_LOD_SQUASH,
            node::DEFAULT_RING_SCHEDULE,
        )
        .into_iter()
        .collect();
        let mut draws = Draws(0x1ce_1ce_1ce);
        let mut links = Links::default();
        for &n in desired.iter().take(500) {
            links.insert(n, visibility::OPEN);
            links.insert(n.parent(), visibility::OPEN);
        }
        for _ in 0..2_000 {
            links.insert(draws.node(0..4), visibility::OPEN);
        }
        let mut retained = links.clone();
        retained.retain(|&n, _| worth_remembering(n, &desired));
        let forget = links_to_forget(&links, &desired);
        assert!(!forget.is_empty() && forget.len() < links.len());
        let mut dropped = links.clone();
        for n in &forget {
            dropped.remove(n);
        }
        assert_eq!(dropped, retained);
    }

    /// A small deterministic generator for the tests below (xorshift64*):
    /// the same nodes on every run and machine.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        /// A whole number in `lo..hi`.
        fn within(&mut self, lo: i32, hi: i32) -> i32 {
            lo + (self.next() % (hi - lo) as u64) as i32
        }

        /// A node at a level in `levels`, near the origin: a few of the
        /// coarsest nodes wide, so nodes of every level meet.
        fn node(&mut self, levels: std::ops::Range<u32>) -> NodeKey {
            let level = self.within(levels.start as i32, levels.end as i32) as u32;
            let span = 64 >> level;
            NodeKey::new(level, [0, 1, 2].map(|_| self.within(-span, span)))
        }
    }

    /// **The face index finds exactly the nodes [`beside`] a node**: for
    /// nodes of levels 0 to 5 -- so faces of one cell, and the wider ones
    /// of levels 4 and 5 that cover several -- every indexed node `beside`
    /// says shares a face with the query, and nothing else, against every
    /// indexed node tested pair by pair.
    #[test]
    fn the_face_index_finds_exactly_the_nodes_beside_a_node() {
        let mut draws = Draws(0x9e37_79b9_7f4a_7c15);
        for round in 0..20 {
            let indexed: Vec<NodeKey> = (0..400).map(|_| draws.node(0..6)).collect();
            let index = FaceIndex::of(indexed.iter().copied());
            for _ in 0..200 {
                let query = draws.node(0..6);
                let mut found = HashSet::new();
                index.for_each_beside(query, |n| {
                    found.insert(n);
                });
                let truth: HashSet<NodeKey> = indexed
                    .iter()
                    .copied()
                    .filter(|&n| beside(query, n))
                    .collect();
                assert_eq!(found, truth, "round {round}, beside {query:?}");
            }
        }
        // Not vacuous: neighbours at two levels apart are among them.
        let held = NodeKey::new(2, [0, 0, 0]);
        let fine = NodeKey::new(0, [4, 1, 2]);
        assert!(beside(held, fine));
        let mut found = Vec::new();
        FaceIndex::of([fine]).for_each_beside(held, |n| found.push(n));
        assert_eq!(found, vec![fine]);
    }

    /// **The held nodes' pass reaches the pair-by-pair rule's verdicts**
    /// ([`can_unload_pairwise`]): held nodes whose replacements are all
    /// drawn, some, or none, nodes loading beside them and away from them,
    /// bare or with something drawn in their place, up to three levels
    /// apart -- the shapes a held node of an earlier selection meets.
    #[test]
    fn the_held_pass_is_the_pairwise_rule() {
        let mut draws = Draws(0x0123_4567_89ab_cdef);
        let mut kept_by_a_bare_node = 0;
        for round in 0..200 {
            let held: Vec<NodeKey> = (0..30).map(|_| draws.node(1..4)).collect();
            let mut visible = HashSet::new();
            let mut resident: HashSet<NodeKey> = held.iter().copied().collect();
            for &h in &held {
                // Replaced by its children or its parent, all drawn or
                // not: what decides whether the loading ones matter.
                let replacements = if draws.next().is_multiple_of(2) {
                    h.children()
                } else {
                    vec![h.parent()]
                };
                let drawn = !draws.next().is_multiple_of(4);
                for r in replacements {
                    visible.insert(r);
                    if drawn {
                        resident.insert(r);
                    }
                }
            }
            let loading: Vec<NodeKey> = (0..120)
                .map(|_| draws.node(0..4))
                .filter(|n| !resident.contains(n))
                .collect();
            // Some with something drawn in their place: not bare.
            for &n in loading.iter().step_by(5) {
                resident.insert(n.parent());
            }
            visible.extend(loading.iter().copied());
            let selection = sel(&visible);
            // Sure, out to a few chunks round a camera at the origin, of
            // what it did not see: some of the replacements hidden for sure.
            let seen: HashSet<NodeKey> = loading.iter().copied().step_by(2).collect();
            let sure = Sure {
                from: Some(node_box(NodeKey::new(0, [0, 0, 0]))),
                within: 20,
            };
            let pass = can_unload_each(&held, &selection, (&seen, sure), &resident, &loading);
            for (&h, &leave) in held.iter().zip(&pass.leave) {
                let rule = can_unload_pairwise(h, &selection, (&seen, sure), &resident, &loading);
                assert_eq!(leave, rule, "round {round}: {h:?}");
                let mut replacements = Vec::new();
                selection.tiling(h, &mut replacements);
                if !rule && replacements.iter().all(|r| resident.contains(r)) {
                    kept_by_a_bare_node += 1;
                }
            }
        }
        // Not vacuous: the loading nodes did keep some held nodes.
        assert!(
            kept_by_a_bare_node > 50,
            "only {kept_by_a_bare_node} held nodes kept by a bare one"
        );
    }

    /// **The held nodes' pass probes each loading node's faces, not each
    /// pair** (#454: the pairs were 53 ms on the Linux laptop). Two
    /// thousand held level-1 nodes, every one's children drawn -- so every
    /// one is checked against what loads -- and four thousand nodes loading
    /// in the same space: the pass may test at most 16 indexed nodes per
    /// loading node (a face plane's cell holds at most 16 level-1 faces), a
    /// hundredth of the pairs.
    #[test]
    fn the_held_pass_probes_each_loading_node_not_each_pair() {
        let mut draws = Draws(0xfeed_beef_dead_cafe);
        let mut held = HashSet::new();
        while held.len() < 2_000 {
            held.insert(NodeKey::new(1, [0, 1, 2].map(|_| draws.within(-24, 24))));
        }
        let held: Vec<NodeKey> = held.into_iter().collect();
        let visible: HashSet<NodeKey> = held.iter().flat_map(|h| h.children()).collect();
        let resident: HashSet<NodeKey> = held
            .iter()
            .copied()
            .chain(visible.iter().copied())
            .collect();
        let mut loading = HashSet::new();
        while loading.len() < 4_000 {
            let n = NodeKey::new(0, [0, 1, 2].map(|_| draws.within(-60, 60)));
            if !resident.contains(&n) && !resident.contains(&n.parent()) {
                loading.insert(n);
            }
        }
        let loading: Vec<NodeKey> = loading.into_iter().collect();
        let unseen: HashSet<NodeKey> = HashSet::new();
        let pass = can_unload_each(
            &held,
            &sel(&visible),
            (&unseen, Sure::NOTHING),
            &resident,
            &loading,
        );
        assert_eq!(pass.work.waiting, held.len());
        let pairs = held.len() * loading.len();
        assert!(
            pass.work.probes <= 16 * loading.len() && pass.work.probes * 100 <= pairs,
            "{} indexed nodes probed for {} loading, {pairs} pairs",
            pass.work.probes,
            loading.len()
        );
        // Not vacuous: some held nodes are kept, some go.
        let kept = pass.leave.iter().filter(|&&l| !l).count();
        assert!(
            kept > 0 && kept < held.len(),
            "{kept} of {} kept",
            held.len()
        );
    }

    /// **The held pass of a jump of 1,000 blocks and back grows with the
    /// nodes, not with their product** (#466: one frame of 17 s with 8,020
    /// nodes in flight, the rule then asked of every held node against every
    /// loading one). The jump's own shape rather than drawn nodes: the
    /// selection round the eye 1,008 blocks off is drawn, the eye is back
    /// home, and the two selections overlap in part -- so what was drawn
    /// away and is selected at another level at home is held, thousands of
    /// nodes, while the home selection loads. Every other root-wide stripe
    /// of the home selection has arrived: the held nodes in those stripes
    /// have all that tiles them drawn, so each is checked against what
    /// loads, and the stripes between are bare nodes loading beside them.
    /// The pass may test a tenth of the pairs at most, and no more than
    /// [`JUMP_PROBES_PER_NODE`] indexed nodes per loading one -- and it
    /// reaches the pair-by-pair rule's verdicts.
    #[test]
    fn a_jumps_held_pass_grows_with_the_nodes_not_their_product() {
        let home = selection_round(ChunkCoord::new(0, 7, 0));
        let away = selection_round(ChunkCoord::new(63, 7, 0));
        let selected: HashSet<NodeKey> = home.iter().copied().collect();
        let selection = sel(&selected);
        let held: Vec<NodeKey> = away
            .iter()
            .copied()
            .filter(|&n| selection.replaced(n))
            .collect();
        let arrived = |n: NodeKey| root_of(n).pos[2].rem_euclid(2) == 0;
        let resident: HashSet<NodeKey> = held
            .iter()
            .copied()
            .chain(home.iter().copied().filter(|&n| arrived(n)))
            .collect();
        let loading: Vec<NodeKey> = home.iter().copied().filter(|&n| !arrived(n)).collect();
        let unseen: HashSet<NodeKey> = HashSet::new();
        let none = (&unseen, Sure::NOTHING);

        let pass = can_unload_each(&held, &selection, none, &resident, &loading);
        let UnloadWork { waiting, probes } = pass.work;
        println!(
            "JUMP: {} held, {waiting} checked against {} loading: {probes} probes, {} pairs",
            held.len(),
            loading.len(),
            waiting * loading.len()
        );
        // The issue's size: thousands of each.
        assert!(waiting >= 2_000, "only {waiting} held nodes checked");
        assert!(loading.len() >= 2_000, "only {} loading", loading.len());
        let pairs = waiting * loading.len();
        assert!(
            probes * 10 <= pairs && probes <= JUMP_PROBES_PER_NODE * loading.len(),
            "{probes} indexed nodes probed for {} loading, {pairs} pairs",
            loading.len()
        );
        // The rule's verdicts, on every seventh held node (every pair of
        // all of them is the minutes this pass exists to avoid).
        let (mut kept, mut gone) = (0, 0);
        for (&h, &leave) in held.iter().zip(&pass.leave).step_by(7) {
            let rule = can_unload_pairwise(h, &selection, none, &resident, &loading);
            assert_eq!(leave, rule, "{h:?}");
            if leave {
                gone += 1;
            } else {
                kept += 1;
            }
        }
        // Not vacuous: some held nodes are kept, some go.
        assert!(kept > 0 && gone > 0, "{kept} kept, {gone} gone");
    }

    /// How many indexed nodes [`can_unload_each`] may test per loading node
    /// on a jump (`a_jumps_held_pass_grows_with_the_nodes_not_their_product`).
    /// Chosen, not derived: the pass tests 4,314 for 8,416 loading nodes, half
    /// a node each, where every pair is 5,191 each (43.7 million); 4 leaves
    /// room for another ring schedule and none for the pairs.
    const JUMP_PROBES_PER_NODE: usize = 4;

    /// Beside is a shared face, at any two levels; an edge or a corner in
    /// common is not, and neither is a node inside the other.
    #[test]
    fn beside_is_a_shared_face() {
        let node = NodeKey::new(1, [0, 0, 0]); // chunks 0..2 on every axis
        for (other, want) in [
            (NodeKey::new(1, [1, 0, 0]), true),
            (NodeKey::new(1, [-1, 0, 0]), true),
            (NodeKey::new(1, [0, 1, 0]), true),
            (NodeKey::new(1, [0, -1, 0]), true),
            (NodeKey::new(1, [0, 0, 1]), true),
            (NodeKey::new(1, [0, 0, -1]), true),
            // A finer node on a face, and a coarser one that holds a face.
            (NodeKey::new(0, [2, 1, 0]), true),
            (NodeKey::new(0, [1, -1, 1]), true),
            (NodeKey::new(2, [0, 0, -1]), true),
            // An edge, a corner.
            (NodeKey::new(1, [1, 1, 0]), false),
            (NodeKey::new(1, [1, 1, 1]), false),
            (NodeKey::new(0, [2, 2, 0]), false),
            // Apart.
            (NodeKey::new(1, [2, 0, 0]), false),
            (NodeKey::new(0, [3, 0, 0]), false),
            // Inside it, around it, itself.
            (NodeKey::new(0, [1, 1, 1]), false),
            (NodeKey::new(2, [0, 0, 0]), false),
            (node, false),
        ] {
            assert_eq!(beside(node, other), want, "{other:?}");
            assert_eq!(beside(other, node), want, "{other:?}, the other way round");
        }
    }

    /// Only *replacement* is worth waiting for. A node the camera has simply
    /// left behind must go at once, or the render distance stops bounding
    /// anything and the arena fills with the world behind you.
    #[test]
    fn what_split_or_merged_is_remembered_until_its_replacement_is_known() {
        let node = NodeKey::new(1, [2, -1, 5]);
        let desired: HashSet<NodeKey> = [node].into_iter().collect();
        assert!(worth_remembering(node, &desired));
        assert!(
            worth_remembering(node.parent(), &desired),
            "forgot the parent it split from"
        );
        assert!(
            worth_remembering(node.children()[3], &desired),
            "forgot a child it merged from"
        );
        assert!(!worth_remembering(node.parent().parent(), &desired));
        assert!(!worth_remembering(NodeKey::new(1, [9, 9, 9]), &desired));
    }

    #[test]
    fn a_node_nothing_is_replacing_leaves_immediately() {
        let gone = NodeKey::new(1, [40, 0, 40]);
        let elsewhere: HashSet<NodeKey> = HashSet::from([NodeKey::new(1, [-40, 0, -40])]);
        let resident: HashSet<NodeKey> = HashSet::from([gone]);
        assert!(can_unload(gone, &elsewhere, &resident, &[]));
        // Including when nothing at all is visible (walked into a cave).
        assert!(can_unload(gone, &HashSet::new(), &resident, &[]));
    }

    /// The property the old code broke, stated over chunks rather than nodes:
    /// while detail changes, every chunk that was drawn stays drawn.
    #[test]
    fn no_chunk_is_ever_uncovered_while_the_detail_changes() {
        let parent = NodeKey::new(2, [1, 0, 1]);
        let kids = children_of(parent);
        let before: HashSet<[i32; 3]> = covers(parent).into_iter().collect();
        let visible: HashSet<NodeKey> = kids.iter().copied().collect();

        // Feed the children in one at a time, unloading the parent as soon as
        // the policy allows, and check coverage after every single step.
        let mut resident: HashSet<NodeKey> = HashSet::from([parent]);
        let mut parent_gone = false;
        for kid in kids.iter().chain(std::iter::once(&kids[7])) {
            resident.insert(*kid);
            if !parent_gone && can_unload(parent, &visible, &resident, &[]) {
                resident.remove(&parent);
                parent_gone = true;
            }
            let drawn: HashSet<[i32; 3]> = resident.iter().flat_map(|&n| covers(n)).collect();
            for chunk in &before {
                assert!(
                    drawn.contains(chunk),
                    "chunk {chunk:?} was drawn and then was not"
                );
            }
        }
        assert!(
            parent_gone,
            "the coarse node must leave once it is replaced"
        );
    }

    /// The rendering lifecycle is a *different* lifecycle from the simulation's
    /// (§11.1), and this is where that is asserted rather than only written
    /// down: the two enums are not convertible, and nothing here mentions a
    /// `ChunkCoord`.
    /// The far terrain gives ground to the voxels only once they draw it, and
    /// takes it back at once: never neither (the owner's holes while flying).
    #[test]
    fn the_far_hole_grows_only_when_the_voxels_are_drawn_and_shrinks_at_once() {
        let old = ([0, 0, 0], [8, 8, 8]);
        // The eye moved +x: the box gains x 8..16 and loses x 0..8.
        let moved = ([8, 0, 0], [16, 8, 8]);
        let shifted = ([4, 0, 0], [12, 8, 8]);
        // Overlapping: keep the overlap until the new part is drawn...
        assert_eq!(
            next_far_hole(old, shifted, |_| false),
            ([4, 0, 0], [8, 8, 8])
        );
        // ...and take all of it once it is, asked about exactly the overlap.
        let mut asked = None;
        let grown = next_far_hole(old, shifted, |kept| {
            asked = Some(kept);
            true
        });
        assert_eq!(grown, shifted);
        assert_eq!(asked, Some(([4, 0, 0], [8, 8, 8])));
        // Shrinking is never waited for.
        assert_eq!(
            next_far_hole(old, ([0, 0, 0], [4, 8, 8]), |_| false),
            ([0, 0, 0], [4, 8, 8])
        );
        // Nothing kept (first frame, a jump) is not this rule's: the box
        // opens behind the voxels (`opening_far_hole`, #465).
        assert!(far_hole_starts_over(EMPTY, old));
        assert!(far_hole_starts_over(old, moved));
        assert!(!far_hole_starts_over(old, shifted));
    }

    /// **After a jump the far hole opens behind the voxels' frontier**
    /// (#465): nothing of the box is handed to the voxels before they draw
    /// it, the hole follows the frontier outward and never falls back, and
    /// only the search's last word hands over the rest.
    #[test]
    fn after_a_jump_the_far_hole_opens_behind_the_voxels_frontier() {
        let want = ([-72, -64, -72], [72, 64, 72]);
        let camera = NodeKey::new(0, [3, 7, -2]);
        let never = |_| false;
        // The jump: none of the old box kept, nothing drawn, no frontier --
        // no hole at all, the far terrain draws the whole box.
        let old = ([300, -64, 300], [444, 64, 444]);
        assert!(far_hole_starts_over(old, want));
        assert_eq!(opening_far_hole(old, want, || EMPTY, never), (EMPTY, true));
        // The voxels draw everything eight chunks round the camera's node:
        // that box is the hole, no more.
        // (A whole step of it: under one, nothing; half as far up and down.)
        assert_eq!(frontier_box(camera, 1), EMPTY);
        let two = frontier_box(camera, 8);
        assert_eq!(two, ([-5, 3, -10], [12, 12, 7]));
        assert_eq!(frontier_box(camera, 9), two);
        assert_eq!(opening_far_hole(EMPTY, want, || two, never), (two, true));
        // It grows with the frontier...
        let nine = frontier_box(camera, 24);
        assert_eq!(opening_far_hole(two, want, || nine, never), (nine, true));
        // ...does not fall back when the frontier does (a mesh on its way
        // up, a search not answered yet)...
        assert_eq!(opening_far_hole(nine, want, || two, never), (nine, true));
        assert_eq!(opening_far_hole(nine, want, || EMPTY, never), (nine, true));
        // ...and stops at the box the voxels want: a frontier past it on
        // one side opens no more than the box there, and is not the end.
        let (far_x, opening) = opening_far_hole(nine, want, || frontier_box(camera, 72), never);
        assert!(
            contains(want, far_x) && far_x != want && opening,
            "{far_x:?}"
        );
        assert_eq!(far_x.1[0], want.1[0], "cut to the box on +x");
        // A frontier over all of the box, or the search's last word with
        // all it sees drawn, is the end: the box is the voxels'.
        assert_eq!(
            opening_far_hole(far_x, want, || frontier_box(camera, i32::MAX), never),
            (want, false)
        );
        let mut asked = None;
        let done = opening_far_hole(
            nine,
            want,
            || unreachable!("not asked once all is drawn"),
            |kept| {
                asked = Some(kept);
                true
            },
        );
        assert_eq!((done, asked), ((want, false), Some(nine)));
        // Nothing sure, not even the camera's own node: no box.
        assert_eq!(frontier_box(camera, 0), EMPTY);
    }

    /// The frontier is measured as the rings are shaped, to nodes that can
    /// hold ground ([`frontier_gap`], #465): twice as far for a node over or
    /// under the camera, and a node over every hill does not count.
    #[test]
    fn the_frontier_is_measured_as_the_rings_are_shaped_to_nodes_that_hold_ground() {
        let camera = NodeKey::new(0, [0, 6, 0]);
        let (lo, hi) = cubara_world::far::ground_range();
        let sky = NodeKey::new(3, [0, (hi / 128.0).ceil() as i32 + 1, 0]);
        let deep = NodeKey::new(0, [0, (lo / 16.0).floor() as i32 - 2, 0]);
        assert_eq!(frontier_gap(camera, sky), None, "over every hill");
        assert_eq!(frontier_gap(camera, deep), None, "under every pit");
        // Three chunks under the camera's node: as far as six beside it.
        assert_eq!(frontier_gap(camera, NodeKey::new(0, [0, 2, 0])), Some(6));
        assert_eq!(frontier_gap(camera, camera), Some(0));
        assert_eq!(frontier_gap(camera, NodeKey::new(0, [4, 6, -7])), Some(6));
        assert_eq!(frontier_gap(camera, NodeKey::new(1, [-3, 2, 0])), Some(4));
        assert_eq!(
            nearest_frontier_gap(camera, [sky, NodeKey::new(0, [4, 6, -7])]),
            6
        );
        assert_eq!(nearest_frontier_gap(camera, [sky, deep]), i32::MAX);
    }

    /// **The streamer's frontier is the nearest thing missing** (#465): the
    /// search's nearest unknown node, or a node it sees that is not drawn
    /// yet, whichever is nearer -- and nothing while a mesh is still on its
    /// way to the renderer or the search is another chunk's. And while the
    /// box opens, a search starts on the next frame.
    #[test]
    fn the_frontier_stops_at_the_nearest_node_seen_and_not_drawn() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(0, 6, 0);
        let eye = [8.0, 104.0, 8.0];
        assert_eq!(ChunkCoord::from_world_pos(eye), center);
        let camera = NodeKey::new(0, [0, 6, 0]);
        let near = NodeKey::new(0, [1, 6, 0]);
        let far = NodeKey::new(0, [9, 6, 0]);
        answered_from(&mut s, center);
        s.searching = true;
        s.behind = Vec::new();
        s.visible = [camera, near, far].into_iter().collect();
        s.resident = [camera, near].into_iter().collect();
        // `far` is seen, not drawn, eight chunks from the camera's node: it
        // holds the east side there, and nothing else (the box is the cube
        // of 16 chunks, `want`). Nor is it drawn with its mesh on its way up.
        let want = frontier_box(camera, 16);
        let east = (want.0, [frontier_box(camera, 8).1[0], want.1[1], want.1[2]]);
        assert_ne!(frontier_box(camera, 8), EMPTY);
        assert_eq!(s.frontier(&all_up(), center, EMPTY, want), east);
        assert_eq!(
            s.frontier(&all_up(), ChunkCoord::new(1, 6, 0), EMPTY, want),
            EMPTY,
            "another chunk's search"
        );
        s.resident.insert(far);
        let coming: NodeSet = [far].into_iter().collect();
        assert_eq!(
            s.frontier(&coming, center, EMPTY, want),
            east,
            "its mesh is still to go up"
        );
        // Drawn: the ground a wall may hide is the limit, until it is too.
        assert_eq!(s.frontier(&all_up(), center, EMPTY, want), want);
        let hidden = NodeKey::new(0, [0, 6, 12]);
        s.behind = vec![hidden];
        assert_eq!(
            s.frontier(&all_up(), center, EMPTY, want),
            (want.0, [want.1[0], want.1[1], 11]),
            "it holds its own side, a step from the camera"
        );
        s.resident.insert(hidden);
        assert_eq!(s.frontier(&all_up(), center, EMPTY, want), want);
        s.resident.remove(&hidden);
        s.behind = Vec::new();
        // Cut back to the selection's nodes (the clip): a level-1 node the
        // box's east side runs through is left outside it, whole.
        let across = NodeKey::new(1, [8, 3, 0]);
        assert!(reaches(frontier_box(camera, 16), across));
        s.selection = Selection::of([camera, near, far, across]);
        s.frontier_cut.set(None);
        let cut = s.frontier(&all_up(), center, EMPTY, want);
        assert_eq!(cut.1[0], 16, "{cut:?}");
        assert!(!reaches(cut, across) && contains(frontier_box(camera, 16), cut));
        s.selection = Selection::default();
        s.frontier_cut.set(None);
        // The game's frame: a jump here opens the box to that frontier, not
        // to all of it, and says so: `far` is missing again, its side holds.
        s.resident.remove(&far);
        s.far_hole = ([900, 0, 900], [1044, 128, 1044]);
        let opened = s.voxel_box_after(&all_up(), eye);
        assert!(s.far_opening);
        assert_eq!(s.far_hole.1[0], 9);
        assert_eq!(s.far_hole.0, s.far_want.0, "the other sides are the box's");
        assert_ne!(opened.drawn, opened.wanted);
        assert!(!s.settled(), "the box is not the voxels' yet");
        // Searches every frame while it opens, every ten otherwise.
        assert_eq!(search_every(true), 1);
        assert_eq!(search_every(false), VISIBILITY_EVERY_FRAMES);
    }

    /// **The frontier grows a side at a time, and never less than the cube**
    /// (#465): over seeded sets of missing nodes, the box holds its core, no
    /// missing node outside `kept` reaches into it, and where the cube of
    /// `frontier_box` holds `kept` it holds the cube (cut to `want`) -- so
    /// the hole is never smaller than it was with the cube, which stood
    /// still where it did not hold `kept`.
    #[test]
    fn the_frontier_holds_the_core_and_the_cube_and_no_missing_node() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: i32| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % n as u64) as i32
        };
        let mut asymmetric = 0;
        for _ in 0..4_000 {
            let camera = NodeKey::new(0, [next(40) - 20, 6 + next(3) - 1, next(40) - 20]);
            let want = ([-60, 0, -60], [60, 14, 60]);
            let missing: Vec<NodeKey> = (0..next(25))
                .map(|_| {
                    let level = next(3) as u32;
                    let (x, y, z) = (next(80) - 40, 5 + next(4), next(80) - 40);
                    NodeKey::new(level, [x >> level, y, z >> level])
                })
                .collect();
            // `kept`: nothing, the camera's node, or a box round it grown a
            // little that the missing nodes keep out of.
            let cam = node_box(camera);
            let kept = match next(4) {
                0 => EMPTY,
                1 => cam,
                2 => (cam.0.map(|v| v - next(3)), cam.1.map(|v| v + next(3))),
                // A hole the camera has left: beside its node.
                _ => (
                    [cam.0[0] + 3, cam.0[1] - 1, cam.0[2] - 1],
                    [cam.1[0] + 6, cam.1[1] + 1, cam.1[2] + 1],
                ),
            };
            let kept = if (0..3).all(|a| kept.0[a] < kept.1[a]) {
                kept
            } else {
                EMPTY
            };
            let b = grow_frontier(camera, kept, want, &missing, Lines::FromCamera);
            let within = nearest_frontier_gap(camera, missing.iter().copied());
            if b == EMPTY {
                assert!(
                    within / FRONTIER_STEP * FRONTIER_STEP <= 0 || within == 0,
                    "{within}"
                );
                continue;
            }
            if b == kept && kept != EMPTY && !contains(kept, cam) {
                continue;
            }
            let core = match kept {
                EMPTY => cam,
                _ if contains(kept, cam) => kept,
                _ => hull(kept, cam),
            };
            assert!(contains(b, core), "{b:?} does not hold {core:?}");
            let cube = intersect(frontier_box(camera, within), want);
            // Where `kept` reaches out of the cube a node can lie beside it
            // on an axis the cube is wide enough on: it cuts there, where
            // the cube would have been taken for a hole it does not hold.
            let cube_kept = kept == EMPTY || contains(frontier_box(camera, within), kept);
            if cube_kept {
                assert!(contains(b, cube), "{b:?} does not hold the cube {cube:?}");
            }
            for n in &missing {
                let nb = node_box(*n);
                if frontier_gap(camera, *n).is_some()
                    && (kept == EMPTY || intersect(nb, kept) == EMPTY)
                {
                    assert!(intersect(nb, b) == EMPTY, "{n:?} reaches into {b:?}");
                }
            }
            let cube_of = frontier_box(camera, within);
            asymmetric += usize::from(b != intersect(cube_of, want));
        }
        assert!(asymmetric > 500, "{asymmetric}: the sides grew alike");
        // The hull case: the camera's node lies beside `kept`, and a node
        // is missing in the gap between them: the hole stays as it is.
        let camera = NodeKey::new(0, [0, 6, 0]);
        let kept = ([5, 5, -1], [12, 8, 2]);
        let want = ([-60, 0, -60], [60, 14, 60]);
        let gap = NodeKey::new(0, [3, 6, 0]);
        let grown =
            |missing: &[NodeKey]| grow_frontier(camera, kept, want, missing, Lines::FromCamera);
        assert_eq!(grown(&[gap]), kept);
        // Without it the box holds the hull of both.
        let far = NodeKey::new(0, [30, 6, 0]);
        let b = grown(&[far]);
        assert!(
            contains(b, hull(kept, node_box(camera))) && b.1[0] <= 30,
            "{b:?}"
        );
    }

    /// A node's ground is drawn in its place by any node it lies in, or by
    /// all eight that lie in it -- seven leave a gap -- and not by its own
    /// neighbours.
    #[test]
    fn a_nodes_ground_is_drawn_in_its_place_by_what_holds_it_or_all_it_holds() {
        let node = NodeKey::new(1, [5, 3, -4]);
        let drawn = |by: &[NodeKey]| {
            let resident: HashSet<NodeKey> = by.iter().copied().collect();
            drawn_in_its_place(node, &resident)
        };
        assert!(!drawn(&[]));
        assert!(drawn(&[node.parent()]));
        assert!(drawn(&[node.parent().parent()]), "two levels up");
        let eight = node.children();
        assert!(drawn(&eight));
        assert!(!drawn(&eight[..7]), "an eighth of it is drawn by nothing");
        assert!(!drawn(&[NodeKey::new(1, [6, 3, -4])]), "a neighbour");
        // The finest have nothing in them, and no children to ask for.
        let resident = HashSet::from([NodeKey::new(0, [1, 0, 0])]);
        assert!(!drawn_in_its_place(NodeKey::new(0, [0, 0, 0]), &resident));
    }

    /// **What a wall hides is not taken for ground that is drawn, and what
    /// the far hole needs of it is asked for** (2026-12-16). Flat land, the
    /// eye low over it, and a ridge across the whole view 40 chunks to the
    /// east whose nodes nothing is known of yet. The search sees the land up
    /// to the ridge, the ridge itself, and nothing behind it: that ground it
    /// tells, all of it and nothing else. With the ridge known for closed it
    /// tells of none: it is sure.
    ///
    /// Through the streamer, with the hole one row of nodes short in the
    /// east and everything that is seen drawn: the row is asked for -- and
    /// not the land between, which no step of the hole needs -- the hole
    /// waits for the last of it, and takes it then, with the ridge still a
    /// wall.
    #[test]
    fn the_ground_a_wall_may_hide_is_told_and_the_next_row_asked_for() {
        let center = ChunkCoord::new(7, 6, 0);
        let top = |n: NodeKey| {
            if node_box(n).0[0] / 8 == 40 / 8 {
                200
            } else {
                80
            }
        };
        let air = |n: NodeKey| node_box(n).0[1] * 16 > top(n);
        let ground = |n: NodeKey| !air(n) && node_box(n).1[1] * 16 > 80;
        let ridge = |n: NodeKey| top(n) > 80 && !air(n);
        // All but the ridge is known: open over the ground, closed in it.
        let mut s = real_streaming();
        let links = Arc::make_mut(&mut s.links);
        for n in selection_round(center) {
            if !ridge(n) {
                let open = air(n) || ground(n);
                let closed = [cubara_voxel::FaceLinks::NONE; 8];
                links.insert(n, if open { visibility::OPEN } else { closed });
            }
        }
        let search = |s: &NodeStreaming| {
            let here = [center];
            let asked = (s.generation, s.frame, here.as_slice());
            search_done(asked, Rings::GAME, &s.links, air, |n| (80, top(n)), 1)
        };
        let done = search(&s);
        let hidden: Vec<NodeKey> = {
            let mut all = selection_round(center);
            all.retain(|&n| ground(n) && !done.visible.contains(&n));
            all.sort_unstable();
            all
        };
        assert!(hidden.iter().all(|&n| node_box(n).0[0] >= 48), "{hidden:?}");
        assert!(hidden.len() > 40, "{} nodes behind the ridge", hidden.len());
        assert_eq!(done.behind, hidden);

        let want = node::covered_box_3d(center, node::DEFAULT_RING_SCHEDULE);
        let mut short = want;
        short.1[0] -= 8;
        (s.far_hole, s.far_want) = (short, want);
        answered_from(&mut s, center);
        s.resident.extend(done.visible.iter().copied());
        let eye = [7.0 * 16.0 + 8.0, 104.0, 8.0];
        let row = |n: &NodeKey| node_box(*n).1[0] == want.1[0];
        let mut asked: Vec<NodeKey> = s.take_answer(done).load.iter().map(|l| l.0).collect();
        asked.sort_unstable();
        let needed: Vec<NodeKey> = hidden.iter().copied().filter(row).collect();
        assert_eq!(asked, needed);
        assert!(needed.len() > 10 && needed.len() < hidden.len());
        for (i, &n) in needed.iter().enumerate() {
            s.voxel_box_after(&all_up(), eye);
            assert_eq!(s.far_hole, short, "{i} of {} drawn", needed.len());
            s.resident.insert(n);
        }
        s.voxel_box_after(&all_up(), eye);
        assert_eq!(s.far_hole, want);

        let links = Arc::make_mut(&mut s.links);
        for n in selection_round(center).into_iter().filter(|&n| ridge(n)) {
            links.insert(n, [cubara_voxel::FaceLinks::NONE; 8]);
        }
        assert_eq!(search(&s).behind, []);
    }

    /// **A strip is handed over as far as it is drawn, and no further**:
    /// over seeded sets of missing nodes, the hole grown on the coarsest
    /// nodes' grid holds the hole as it was and stays in the box, no node
    /// missing outside the old hole reaches into it, and every side of it
    /// stands where it stood or on the grid, so no node lies across one.
    #[test]
    fn a_strip_is_handed_over_to_the_last_whole_row_of_drawn_nodes() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: i32| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % n as u64) as i32
        };
        let camera = NodeKey::new(0, [3, 6, -5]);
        let want = ([-72, -64, -72], [72, 72, 72]);
        let (mut moved, mut held) = (0, 0);
        for _ in 0..4_000 {
            // What is left of the old box: up to four rows gone on a side.
            let mut kept = want;
            for a in [0, 2] {
                match next(3) {
                    0 => kept.0[a] += 8 * next(5),
                    1 => kept.1[a] -= 8 * next(5),
                    _ => {}
                }
            }
            let missing: Vec<NodeKey> = (0..next(6))
                .map(|_| {
                    let level = next(4) as u32;
                    let (x, z) = (next(150) - 75, next(150) - 75);
                    NodeKey::new(level, [x >> level, (4 + next(4)) >> level, z >> level])
                })
                .collect();
            let b = grow_frontier(camera, kept, want, &missing, Lines::Grid(8));
            assert!(contains(b, kept) && contains(want, b), "{b:?} of {kept:?}");
            for n in &missing {
                let nb = node_box(*n);
                assert!(
                    intersect(nb, kept) != EMPTY || intersect(nb, b) == EMPTY,
                    "{n:?} reaches into {b:?}, out of {kept:?}"
                );
            }
            for a in 0..3 {
                for (side, old) in [(b.0[a], kept.0[a]), (b.1[a], kept.1[a])] {
                    assert!(side == old || side % 8 == 0, "{b:?} of {kept:?}");
                }
            }
            moved += usize::from(b != kept);
            held += usize::from(b != want);
        }
        assert!(moved > 1_000 && held > 300, "{moved} moved, {held} held");
    }

    /// **The strip is handed over a side at a time, and what is missing
    /// inside the hole holds nothing** -- through the streamer. The eye
    /// crosses into a new box east and south of the old one, a search from
    /// there has answered, and another is due: meshes keep arriving, so one
    /// always is. A node in the hole changes detail, its parent drawn until
    /// it is here. The south strip is drawn, a node of the east one is not:
    /// the hole takes the south and stands still in the east, until that
    /// node is here. (It waited for one moment with nothing missing anywhere
    /// and no search due, which a camera at speed never has.)
    #[test]
    fn the_strip_is_handed_over_a_side_at_a_time_while_meshes_keep_arriving() {
        let mut s = real_streaming();
        let (before, after) = (ChunkCoord::new(7, 6, 7), ChunkCoord::new(8, 6, 8));
        let old = node::covered_box_3d(before, node::DEFAULT_RING_SCHEDULE);
        let new = node::covered_box_3d(after, node::DEFAULT_RING_SCHEDULE);
        assert!(old.1[0] < new.1[0] && old.1[2] < new.1[2], "two strips");
        (s.far_hole, s.far_want) = (old, old);
        let eye = [133.0, 101.0, 133.0];
        assert_eq!(ChunkCoord::from_world_pos(eye), after);
        let east = NodeKey::containing(ChunkCoord::new(old.1[0], 6, 3), 3);
        let south = NodeKey::containing(ChunkCoord::new(3, 6, old.1[2]), 3);
        let finer = NodeKey::new(0, [-2, 5, 4]);
        answered_from(&mut s, after);
        s.visibility_stale = true;
        s.visible = [east, south, finer].into_iter().collect();
        s.resident = [south, finer.parent()].into_iter().collect();
        let kept = intersect(old, new);
        // The south's mesh still on its way to the GPU: nothing moves.
        let coming: NodeSet = [south].into_iter().collect();
        assert_eq!(s.voxel_box_after(&coming, eye).drawn, hole_in_blocks(kept));
        // Others on their way, a flight always has some, are no matter.
        let others: NodeSet = [finer, NodeKey::new(0, [1, 5, 4])].into_iter().collect();
        s.voxel_box_after(&others, eye);
        let half = (kept.0, [kept.1[0], kept.1[1], new.1[2]]);
        assert_eq!(s.far_hole, half, "the south is drawn, the east is not");
        s.resident.insert(east);
        let done = s.voxel_box_after(&all_up(), eye);
        assert_eq!(done, VoxelBox::settled(hole_in_blocks(new)));
        assert!(!s.far_opening);
    }

    /// **An answer says what is drawn in every chunk its search was started
    /// for, and nothing of what lies past the box it was asked about.** The
    /// eye goes on into the next box with an answer that holds there and was
    /// asked in the old one: the hole keeps what both have and takes no strip.
    /// Asked in the new one, it takes them, from any chunk the answer holds
    /// in, and from no other.
    #[test]
    fn the_hole_grows_where_an_answer_holds_over_the_box_it_was_asked_about() {
        let mut s = real_streaming();
        let [a, b, c, d] = [(7, 7), (8, 8), (9, 8), (8, 9)].map(|(x, z)| ChunkCoord::new(x, 6, z));
        let of = |at| node::covered_box_3d(at, node::DEFAULT_RING_SCHEDULE);
        let (old, new) = (of(a), of(b));
        assert!(old != new && new == of(c) && new == of(d));
        let eye = |at: ChunkCoord| [at.x, at.y, at.z].map(|v| v as f32 * 16.0 + 8.0);
        (s.far_hole, s.far_want) = (old, old);
        answered_from(&mut s, a);
        s.searched = vec![a, b];
        s.voxel_box_after(&all_up(), eye(b));
        let kept = intersect(old, new);
        assert_eq!(s.far_hole, kept, "asked about the old box");
        answered_from(&mut s, b);
        s.searched = vec![b, c];
        s.voxel_box_after(&all_up(), eye(d));
        assert_eq!(s.far_hole, kept, "it does not hold there");
        s.voxel_box_after(&all_up(), eye(c));
        assert_eq!(s.far_hole, new);
    }

    /// **A camera that leaves a box still opening gets the voxels round it
    /// back, and a hole of its own** (2026-12-16: a flight from a cold start
    /// at 60 blocks a second drew no voxel at all -- the hole had stopped
    /// behind the camera, and the veil hid every node beyond it for good).
    /// Nothing is hidden from the frame the camera is outside the hole; and
    /// once a search from there has answered and the nodes round it are
    /// drawn, the hole opens round it, whatever is missing on the way back.
    #[test]
    fn a_camera_that_leaves_a_box_still_opening_is_not_left_behind_a_veil() {
        let mut s = real_streaming();
        let start = NodeKey::new(0, [0, 6, 0]);
        let eye = |x: i32| [(x * 16 + 8) as f32, 104.0, 8.0];
        let want = node::covered_box_3d(ChunkCoord::new(0, 6, 0), node::DEFAULT_RING_SCHEDULE);
        let camera = NodeKey::new(0, [12, 6, 0]);
        let (gap, ahead) = (NodeKey::new(0, [8, 6, 0]), NodeKey::new(0, [14, 6, 0]));
        (s.far_opening, s.far_hole, s.far_want) = (true, frontier_box(start, 4), want);
        s.resident = [camera, ahead].into_iter().collect();
        s.veiled = [camera, ahead].into_iter().collect();
        // In the hole: what lies beyond it waits behind the veil.
        let (_, shown) = s.open_box(&all_up(), eye(2), true, Vec::new);
        assert!(shown.is_empty() && s.veils(), "{shown:?}");
        // Out of it: drawn at once, though the hole cannot move yet.
        let (_, shown) = s.open_box(&all_up(), eye(12), true, Vec::new);
        assert_eq!(shown, [to_node_id(camera), to_node_id(ahead)]);
        assert!(!s.veils() && s.veiled.is_empty());
        assert!(!contains(s.far_hole, node_box(camera)));
        // A search from there: the node on the way back is missing.
        answered_from(&mut s, ChunkCoord::new(12, 6, 0));
        s.visible = [camera, gap, ahead].into_iter().collect();
        s.voxel_box_after(&all_up(), eye(12));
        assert!(
            contains(s.far_hole, node_box(camera)) && !reaches(s.far_hole, gap),
            "{:?}",
            s.far_hole
        );
        assert!(contains(s.far_hole, node_box(ahead)), "{:?}", s.far_hole);
        assert!(!s.veils(), "still a flight's");
    }

    /// **The far hole keeps up with a camera at 125 blocks a second, and
    /// takes only ground the voxels draw.** Four seconds over a modelled
    /// land of ridges, through the streamer's own searches, answers and box,
    /// on a machine whose search takes longer than the camera stays in a
    /// chunk (nine frames; it is in one for seven or eight),
    /// with as many meshes a frame as the M3's workers make, each a frame on
    /// its way to the GPU -- so in no frame is there nothing on its way. In
    /// every frame the hole holds the camera and ends no more than three
    /// coarsest nodes short of the box ahead of it. And whatever ground it
    /// gained in a frame is drawn: asked of the land itself, searched with
    /// everything known, not of what the streamer believes it can see.
    #[test]
    fn the_far_hole_keeps_up_with_a_fast_flight_and_takes_only_drawn_ground() {
        // Ridges across the flight, one every 24 chunks, 3 chunks high.
        let top = |x: i32| 80 + (x.rem_euclid(24 * 16) - 12 * 16).abs() / 4;
        let heights = |n: NodeKey| {
            let (lo, hi) = node_box(n);
            let over = (lo[0] * 16..hi[0] * 16).step_by(8).map(top);
            over.fold((i32::MAX, i32::MIN), |(a, b), h| (a.min(h), b.max(h)))
        };
        let air = |n: NodeKey| node_box(n).0[1] * 16 > heights(n).1;
        let ground = |n: NodeKey| !air(n) && node_box(n).1[1] * 16 > heights(n).0;
        let links = |n: NodeKey| {
            if ground(n) || air(n) {
                visibility::OPEN
            } else {
                [cubara_voxel::FaceLinks::NONE; 8]
            }
        };
        const MESHES_A_FRAME: usize = 16;
        const LATE: u64 = 9;
        let eye = |frame: u32| [8.0 + frame as f32 * 125.0 / 60.0, 200.0, 8.0];

        let mut s = real_streaming();
        let mut waiting: Vec<NodeKey> = Vec::new();
        // The search thread: what it is on, and when that is done.
        let mut running: Option<(u64, SearchDone)> = None;
        // One frame at `at`, as `update_lapped` goes about it: an answer
        // applied, a search started, meshes in. Those, still on their way to
        // the GPU, and whether anything is left to do.
        let mut step = |s: &mut NodeStreaming, at: [f32; 3]| -> (NodeSet, bool) {
            let center = ChunkCoord::from_world_pos(at);
            s.frame += 1;
            s.center = Some(center);
            s.course.follow(at);
            s.frames_since_visibility += 1;
            if running.as_ref().is_some_and(|&(when, _)| when <= s.frame) {
                let (_, done) = running.take().expect("running");
                if s.answer_holds(&done, center) {
                    // As the pool works them.
                    let eye = Eye::at(done.center);
                    let mut asked = s.take_answer(done).load;
                    asked.sort_by_cached_key(|&(n, waits)| job_order(n, waits, eye));
                    waiting = asked.into_iter().map(|(n, _)| n).collect();
                }
            }
            if s.search_due(center) {
                let (generation, frame, cameras) = s.next_search(at);
                let asked = (generation, frame, cameras.as_slice());
                let done = search_done(asked, Rings::GAME, &s.links, air, heights, 1);
                // One given up for this one is still gone through first.
                let begins = running.as_ref().map_or(s.frame, |&(when, _)| when);
                running = Some((begins + LATE, done));
            }
            let mut coming = NodeSet::default();
            for n in waiting.drain(..waiting.len().min(MESHES_A_FRAME)) {
                Arc::make_mut(&mut s.links).insert(n, links(n));
                s.visibility_stale = true;
                if s.selection.contains(&n) {
                    s.resident.insert(n);
                    coming.insert(n);
                }
            }
            s.release_held(&mut ());
            let busy = !waiting.is_empty() || running.is_some() || s.visibility_stale;
            (coming, busy)
        };
        // The box at rest first.
        for frame in 0.. {
            let (coming, busy) = step(&mut s, eye(0));
            s.voxel_box_after(&coming, eye(0));
            if !busy && coming.is_empty() {
                break;
            }
            assert!(frame < 5_000, "the start never loads");
        }
        assert_eq!(s.far_hole, s.far_want, "at rest");

        let (mut gained, mut least, mut held_here) = (0, i32::MAX, 0);
        for f in 1..=240u32 {
            let at = eye(f);
            let center = ChunkCoord::from_world_pos(at);
            let (coming, _) = step(&mut s, at);
            let was = s.far_hole;
            s.voxel_box_after(&coming, at);
            let (hole, want) = (s.far_hole, s.far_want);
            held_here += u32::from(s.searched.contains(&center));
            let camera = node_box(NodeKey::containing(center, 0));
            assert!(contains(hole, camera), "frame {f}: {hole:?} left behind");
            assert!(
                want.1[0] - hole.1[0] <= 24,
                "frame {f}: {} chunks of the box ahead are not the voxels' yet",
                want.1[0] - hole.1[0]
            );
            least = least.min(hole.1[0] - center.x);
            if contains(was, hole) {
                continue;
            }
            // Everything the land shows from here, with all of it known.
            gained += 1;
            let selected = &s.selection.nodes;
            let seen = visibility::search(&[center], selected, |n| Some(links(n)), |_| false);
            for n in seen.nodes {
                let new = reaches(hole, n) && !reaches(intersect(was, hole), n);
                assert!(
                    !new || !ground(n) || !s.undrawn(n, &coming),
                    "frame {f}: the hole took {n:?}, which nothing draws"
                );
            }
        }
        assert!(gained >= 3, "the hole moved on {gained} times");
        assert!(least >= 40, "as near as {least} chunks ahead of the camera");
        assert!(held_here > 230, "an answer from here in {held_here} of 240");
    }

    /// **A search is started for where the eye will be** ([`Course`]): the
    /// eye's own chunk alone when it stands still; moving, every chunk it
    /// goes through in the frames asked for, its own first, whatever way it
    /// goes and however near a border -- and none more than a chunk off its
    /// way, nor past [`Course::AHEAD`]. A jump says nothing of where it goes.
    #[test]
    fn a_search_is_started_for_the_chunks_the_eye_is_about_to_be_in() {
        let start = [1_000.5, 103.9, -7.25];
        let course = |step: [f32; 3]| {
            let mut c = Course::default();
            for f in 0..40 {
                c.follow([0, 1, 2].map(|a| start[a] + step[a] * (f - 39) as f32));
            }
            c
        };
        assert_eq!(
            course([0.0; 3]).chunks(start, 60),
            [ChunkCoord::from_world_pos(start)]
        );
        for step in [
            [0.4, 0.0, 0.0],
            [0.0, -0.4, 0.0],
            [2.1, 0.0, 0.3],
            [-1.3, 0.2, 1.6],
            [0.07, 0.01, -0.05],
        ] {
            let frames = 18;
            let chunks = course(step).chunks(start, frames);
            assert_eq!(chunks[0], ChunkCoord::from_world_pos(start));
            let at = |f: f32| [0, 1, 2].map(|a| start[a] + step[a] * f);
            for i in 0..=frames * 8 {
                let c = ChunkCoord::from_world_pos(at(i as f32 / 8.0));
                assert!(chunks.contains(&c), "{step:?}: {c:?} not of {chunks:?}");
            }
            // Each of them within two blocks of the way.
            for c in &chunks {
                let lo = [c.x, c.y, c.z].map(|v| v as f32 * 16.0);
                let near = (0..=frames * 8).any(|i| {
                    let p = at(i as f32 / 8.0);
                    (0..3).all(|a| p[a] > lo[a] - 2.3 && p[a] < lo[a] + 18.3)
                });
                assert!(near, "{step:?}: {c:?} is off the way");
            }
        }
        // A long way at speed: no further than `AHEAD`.
        let far = course([2.75, 0.0, 0.0]).chunks(start, 600);
        let last = far.iter().map(|c| c.x).max().expect("chunks");
        assert_eq!(last, ((start[0] + Course::AHEAD + 2.0) / 16.0) as i32);
        // A jump is no course, and what it was going before is forgotten.
        let mut c = course([2.75, 0.0, 0.0]);
        let there = [5_000.0, 200.0, 5_000.0];
        c.follow(there);
        assert_eq!(c.chunks(there, 60), [ChunkCoord::from_world_pos(there)]);
    }

    /// How long an eye stays in its chunk if it goes on as it does, which is
    /// how long a search has to hold at least ([`Course::stays`]): to the first
    /// side it comes to, and for good when it stands still.
    #[test]
    fn an_eye_stays_in_its_chunk_until_the_first_side_it_comes_to() {
        // 4 blocks into its chunk along x and y, 12 along z.
        let eye = [20.0, 100.0, -4.0];
        for (step, frames) in [
            ([0.0; 3], 1_000),
            ([0.001, 0.0, 0.0], 1_000),
            ([2.0, 0.0, 0.0], 6),
            ([-2.0, 0.0, 0.0], 2),
            ([0.5, -1.0, 0.0], 4),
            ([0.1, 0.1, 1.0], 4),
            ([0.0, 0.0, -0.5], 24),
        ] {
            let course = Course { last: None, step };
            assert_eq!(course.stays(eye), frames, "{step:?}");
        }
        // On a side of its chunk: there it has left already, or just come in.
        let on = [32.0, 100.0, -4.0];
        let leaving = Course {
            last: None,
            step: [-1.0, 0.0, 0.0],
        };
        assert_eq!(leaving.stays(on), 0);
        assert_eq!(Course::default().stays(on), 1_000);
    }

    /// **A search running is not given up for one that would say the same**
    /// ([`NodeStreaming::search_due`]): with the eye gone on into a chunk it
    /// was started for, its answer is waited for, and applied there; the next
    /// is started then, round the chunk the eye is in. Gone anywhere else,
    /// the next is started at once, and the old answer is not applied:
    /// neither when it comes first -- what it is sure is hidden from there may
    /// be seen from here -- nor after.
    #[test]
    fn a_search_that_holds_where_the_eye_went_is_waited_for() {
        let mut s = real_streaming();
        let block = |x: f32| [x, 104.0, 8.0];
        let frame = |s: &mut NodeStreaming, at: [f32; 3]| {
            s.frame += 1;
            s.frames_since_visibility += 1;
            s.course.follow(at);
            let here = ChunkCoord::from_world_pos(at);
            s.center = Some(here);
            here
        };
        // Along x at two blocks a frame, an answer six frames away.
        s.search_takes = 6;
        for x in 0..20 {
            frame(&mut s, block(-40.0 + 2.0 * x as f32));
        }
        let a = frame(&mut s, block(2.0));
        assert!(s.search_due(a), "nothing asked yet");
        let (generation, started, cameras) = s.next_search(block(2.0));
        assert_eq!(cameras[..2], [a, ChunkCoord::new(1, 6, 0)]);
        assert!(!s.search_due(a), "asked, nothing learnt since");
        let answer = |s: &NodeStreaming, cameras: &[ChunkCoord]| SearchDone {
            generation,
            frame: started,
            holds_for: cameras.to_vec(),
            ..answer_of(s, a, [], [])
        };
        // Into the next chunk: it holds there.
        let b = frame(&mut s, block(17.0));
        s.visibility_stale = true;
        assert!(!s.search_due(b), "given up for one that says the same");
        let done = answer(&s, &cameras);
        assert!(s.answer_holds(&done, b));
        s.take_answer(done);
        assert!(s.searched.contains(&b) && !s.search_behind());
        assert!(s.search_due(b), "the next is for where the eye is now");

        // And into one it was not started for.
        let (generation, started, cameras) = s.next_search(block(17.0));
        let aside = ChunkCoord::new(1, 6, 5);
        assert!(!cameras.contains(&aside));
        s.frame += 1;
        s.center = Some(aside);
        assert!(s.search_due(aside));
        let old = SearchDone {
            generation,
            frame: started,
            holds_for: cameras,
            ..answer_of(&s, b, [], [])
        };
        assert!(
            !s.answer_holds(&old, aside),
            "applied where it does not hold"
        );
        s.searching = true;
        s.next_search([24.0, 104.0, 88.0]);
        assert!(!s.answer_holds(&old, b), "an older one's");
        assert!(s.searching, "the newest has not answered");
    }

    /// **With the eye out of the hole, what a wall may hide round the eye is
    /// asked for** ([`NodeStreaming::ahead`]), not round the hole it left
    /// behind: it opens again only round the eye, and only over ground that
    /// is drawn. (At 165 blocks a second the hole was lost, and stayed lost
    /// for as long as the flight went on: the nodes asked for were the ones
    /// round the old hole.)
    #[test]
    fn what_is_asked_for_ahead_is_round_the_eye_once_it_has_left_the_hole() {
        let mut s = real_streaming();
        let center = ChunkCoord::new(40, 6, 0);
        answered_from(&mut s, center);
        s.center = Some(center);
        let by_hole = NodeKey::new(3, [1, 0, 0]);
        let by_eye = NodeKey::new(0, [44, 6, 0]);
        let asked = |s: &NodeStreaming| {
            let mut asked: Vec<NodeKey> = s.ahead(center).into_iter().collect();
            asked.sort_unstable();
            asked
        };
        s.behind = vec![by_eye, by_hole];
        s.far_hole = ([-8, 0, -8], [8, 8, 8]);
        assert_eq!(asked(&s), [by_eye]);
        // In the hole, round the hole.
        s.far_hole = ([16, 0, -8], [48, 16, 8]);
        let (next, after) = (NodeKey::new(3, [6, 0, 0]), NodeKey::new(3, [7, 0, 0]));
        s.behind = vec![after, next, by_hole];
        assert_eq!(asked(&s), [by_hole, next]);
    }

    /// **Over a quad of the far terrain that the hole's side runs through,
    /// no node is veiled** (#465, the lead's bench of the 20 km jump: 9 of
    /// 558 frames outside-in with every node beyond the hole veiled).
    #[test]
    fn no_node_is_veiled_over_a_far_quad_the_holes_side_runs_through() {
        // Quads of 8 chunks east of x = 0, of 32 west of it; over all z.
        let far = [
            FarQuads {
                min: [0, -256],
                size: 512,
                quad: 8,
            },
            FarQuads {
                min: [-1024, -1024],
                size: 1024,
                quad: 32,
            },
        ];
        // On every line: none.
        assert_eq!(cut_quads(([-32, 0, -32], [16, 8, 32]), &far), vec![]);
        // The east side through a row of quads of 8: that row, as far along
        // z as the hole runs.
        let east = ([-32, 0, -32], [20, 8, 32]);
        assert_eq!(cut_quads(east, &far), vec![([16, -32], [24, 32])]);
        // The north side through both patches' rows as well: each row as
        // far along x as the hole runs, out to that patch's quad lines.
        assert_eq!(
            cut_quads(([-32, 0, -30], [20, 8, 32]), &far),
            vec![
                ([-32, -32], [0, 0]),
                ([0, -32], [24, -24]),
                ([16, -32], [24, 32])
            ]
        );
        // A patch beside the hole asks nothing; nor no hole, nor no far.
        assert_eq!(cut_quads(([4, 0, 300], [20, 8, 310]), &far), vec![]);
        assert_eq!(cut_quads(EMPTY, &far), vec![]);
        assert_eq!(cut_quads(east, &[]), vec![]);
        // The west side through quads of 32, the east through quads of 8.
        let both = cut_quads(([-20, 0, -32], [20, 8, 32]), &far);
        assert_eq!(both, vec![([-32, -32], [0, 0]), ([16, -32], [24, 32])]);
        // A node over the cut row is not veiled; one past it is, and one
        // beside the row along z.
        let cut = cut_quads(east, &far);
        assert!(over_cut_quad(&cut, NodeKey::new(0, [22, 2, 0])));
        assert!(
            over_cut_quad(&cut, NodeKey::new(0, [23, -9, 31])),
            "at any height"
        );
        assert!(!over_cut_quad(&cut, NodeKey::new(0, [24, 2, 0])));
        assert!(!over_cut_quad(&cut, NodeKey::new(0, [22, 2, 32])));
        assert!(!over_cut_quad(&[], NodeKey::new(0, [22, 2, 0])));
    }

    /// **The far quads [`cut_quads`] names are the ones whose ground outside
    /// the hole the far terrain's join gives up** (#465, §9.26) -- the cause
    /// of the 20 km jump's outside-in frames with every node beyond the
    /// hole veiled, through the join's own rule
    /// (`cubara_render::far::place`, what `far.wgsl` does to a vertex)
    /// rather than argued from it.
    ///
    /// The far terrain gives way a corner at a time: a top's corner inside
    /// the voxels' box is folded onto the box's side or sent out of sight,
    /// whichever face it belongs to. A quad the side runs through has
    /// corners on both sides of it, so the part of it *outside* the box goes
    /// with the corners inside: ground nobody draws once the voxels there
    /// wait behind the veil. On a flat patch of 8-chunk quads, for boxes
    /// with their sides on quad lines and off them: a quad with ground
    /// outside the box has a corner moved exactly when [`cut_quads`] names
    /// it. And a box thinner than a quad moves no corner at all: the quads
    /// round it are named all the same, which costs the overlap there and
    /// never a hole.
    #[test]
    fn the_cut_quads_are_the_far_quads_the_join_gives_up_outside_the_hole() {
        use cubara_render::far::{hidden_height, place, FarDir, FarFace, FAR_QUADS};
        use glam::Vec3;
        const QUAD: i32 = 8;
        const GROUND: i32 = 70;
        const SKIRT: f32 = 40.0;
        let patch = FarQuads {
            min: [-128, -128],
            size: FAR_QUADS as i32 * QUAD,
            quad: QUAD,
        };
        // Each quad of the patch, as ground in chunks, with whether the
        // join moves a corner of its top for the box `hole`.
        let quads = |hole: ChunkBox| {
            let blocks = |c: [i32; 3]| Vec3::from(c.map(|v| (v * 16) as f32));
            let (min, max) = (blocks(hole.0), blocks(hole.1));
            let hidden = hidden_height(min, max, (min + max) / 2.0, GROUND as f32 - SKIRT);
            let placement = (
                patch.min.map(|c| (c * 16) as f32),
                (QUAD * 16) as f32,
                SKIRT,
            );
            let mut out = Vec::new();
            for i in 0..FAR_QUADS as u8 {
                for j in 0..FAR_QUADS as u8 {
                    let face = FarFace {
                        dir: FarDir::Top,
                        i0: i,
                        j0: j,
                        i1: i + 1,
                        j1: j + 1,
                        top: GROUND,
                        rise: 0,
                        border: false,
                        mix: [0, 0],
                        open: 255,
                        trees: 0,
                        water: false,
                        rock: 0,
                        surface: 0,
                        mean: 0,
                    };
                    let moved = face.corners().iter().any(|v| {
                        place(v, placement, Some((min, max)), hidden)
                            != place(v, placement, None, hidden)
                    });
                    let lo = [
                        patch.min[0] + i32::from(i) * QUAD,
                        patch.min[1] + i32::from(j) * QUAD,
                    ];
                    out.push(((lo, [lo[0] + QUAD, lo[1] + QUAD]), moved));
                }
            }
            out
        };
        let within = |(lo, hi): Ground, hole: ChunkBox| {
            hole.0[0] <= lo[0] && hi[0] <= hole.1[0] && hole.0[2] <= lo[1] && hi[1] <= hole.1[2]
        };
        let named = |cut: &[Ground], (lo, hi): Ground| {
            cut.iter()
                .any(|&(a, b)| lo[0] < b[0] && a[0] < hi[0] && lo[1] < b[1] && a[1] < hi[1])
        };
        // The ground is at a height the boxes hold, so the join acts on it.
        let boxes = [
            // Every side off the quad lines.
            ([-20, 0, -37], [45, 8, 26]),
            // Every side on one: nothing is given up, nothing named.
            ([-24, 0, -40], [40, 8, 24]),
            // Two and two.
            ([-24, 0, -37], [45, 8, 24]),
            // The east side past the patch, the west side through it.
            ([100, 0, -20], [200, 8, 30]),
            // An opening box's first steps: two quads wide, off the lines.
            ([-3, 0, -5], [14, 8, 12]),
        ];
        let mut given_up = 0;
        for hole in boxes {
            let cut = cut_quads(hole, &[patch]);
            for (quad, moved) in quads(hole) {
                let spoiled = moved && !within(quad, hole);
                assert_eq!(
                    spoiled,
                    named(&cut, quad),
                    "the quad {quad:?} for the box {hole:?}: the join {} a corner of it",
                    if moved { "moves" } else { "moves no" }
                );
                given_up += usize::from(spoiled);
            }
        }
        assert!(given_up > 50, "only {given_up} quads were given up");
        // A box inside one quad: no corner lies in it and none moves. The
        // quad is named all the same -- the far terrain draws all of it,
        // the voxels beside the box are drawn on it too: overlap, no hole.
        let thin = ([2, 0, 2], [5, 8, 5]);
        assert!(quads(thin).iter().all(|&(_, moved)| !moved));
        assert_eq!(cut_quads(thin, &[patch]), vec![([0, 0], [8, 8])]);
    }

    /// **No node lies across a side of the frontier** (#465, the clip): cut
    /// back to a real selection's nodes ([`cut_to_nodes`]), the box holds
    /// every node it reaches whole, at every size the frontier takes on its
    /// way out -- so the voxels inside it and the far terrain outside it
    /// are whole nodes -- it grows as the frontier does, and it gives up
    /// less than two coarsest nodes on any side.
    #[test]
    fn the_frontier_is_cut_back_until_no_node_lies_across_it() {
        for center in [ChunkCoord::new(3, 7, -2), ChunkCoord::new(-17, 5, 40)] {
            let selected = selection_round(center);
            let camera = NodeKey::containing(center, 0);
            assert!(selected.contains(&camera));
            let want = node::covered_box_3d(center, node::DEFAULT_RING_SCHEDULE);
            let across = |b: ([i32; 3], [i32; 3])| {
                selected
                    .iter()
                    .copied()
                    .filter(|&n| reaches(b, n) && !contains(b, node_box(n)))
                    .count()
            };
            let mut hole = EMPTY;
            let mut some_cut = false;
            for within in (2..=160).step_by(2) {
                let raw = intersect(frontier_box(camera, within), want);
                let core = if hole == EMPTY {
                    node_box(camera)
                } else {
                    hole
                };
                let cut = cut_to_nodes(raw, core, selected.iter().copied());
                assert_eq!(across(cut), 0, "within {within}: {cut:?}");
                assert!(
                    contains(raw, cut) && contains(cut, core),
                    "within {within}: {cut:?} of {raw:?} round {core:?}"
                );
                // Less given up than two coarsest nodes are wide: one for
                // the side's own line, and one more where a coarsest node
                // beside the hole sticks out over or under it -- the hole's
                // floor and ceiling are on finer lines until they reach
                // that node's, and the hole does not fall back to them.
                for a in 0..3 {
                    assert!(
                        cut.0[a] - raw.0[a] < 16 && raw.1[a] - cut.1[a] < 16,
                        "within {within}, axis {a}: {cut:?} of {raw:?}"
                    );
                }
                some_cut |= cut != raw;
                // Level 0's ring: every node is a chunk, nothing to cut.
                if within <= 4 {
                    assert_eq!(cut, raw, "within {within}");
                }
                hole = cut;
            }
            assert!(some_cut, "no frontier ran through a node: nothing tested");
            assert_eq!(hole, want, "the whole box is the frontier in the end");
        }
        // The side a node sticks out through is the one moved in, though a
        // cut elsewhere costs less: a coarsest node over the box's ceiling,
        // 7 chunks of it under it (14, counted as the box is squashed), and
        // 8 chunks in from the east side, which it does not reach past.
        // Cut along x the box would lose 8 chunks of ground for it -- and
        // as many again for each of its neighbours along the ceiling.
        let over = NodeKey::new(3, [1, 1, 0]);
        assert_eq!(node_box(over), ([8, 8, 0], [16, 16, 8]));
        let b = ([-16, -8, -16], [16, 15, 16]);
        assert_eq!(
            cut_to_nodes(b, ([0, 0, 0], [1, 1, 1]), [over].into_iter()),
            ([-16, -8, -16], [16, 8, 16])
        );
        // A node across the box that reaches into what must stay cannot be
        // cut out: it is left across, and the cut ends.
        let camera = NodeKey::new(0, [0, 0, 0]);
        let wide = NodeKey::new(3, [0, 0, 0]);
        let raw = frontier_box(camera, 4);
        assert_eq!(cut_to_nodes(raw, node_box(camera), [wide].into_iter()), raw);
        // And one beside it is cut out on the side that costs least.
        let beside = NodeKey::new(2, [1, 0, 0]);
        assert_eq!(
            cut_to_nodes(raw, node_box(camera), [beside].into_iter()),
            ([-4, -2, -4], [4, 3, 5])
        );
        // A node over the box's top, and wide: the top comes down, though
        // a cut beside it would cost less.
        let over = NodeKey::new(3, [1, 0, 0]);
        let tall = ([-4, -2, -4], [9, 3, 5]);
        assert_eq!(
            cut_to_nodes(tall, node_box(camera), [over].into_iter()),
            ([-4, -2, -4], [8, 3, 5])
        );
    }

    /// Mesh `nodes` -- ground nodes, each with something to draw -- on the
    /// streamer's own pool and take the meshes in as a frame does
    /// ([`NodeStreaming::take_meshes`]): what the renderer is handed.
    fn mesh_now(
        s: &mut NodeStreaming,
        snapshot: &Arc<cubara_world::WorldSnapshot>,
        nodes: &[NodeKey],
    ) -> Vec<MeshedNode> {
        for &n in nodes {
            s.mesh_pool
                .request(snapshot, &s.registry, &s.layer_of, n, s.blocks);
        }
        let mut built = Vec::new();
        for _ in 0..4_000 {
            built.extend(s.mesh_pool.poll());
            if built.len() == nodes.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let meshed = s.take_meshes(built);
        assert_eq!(meshed.len(), nodes.len(), "a surface node drew nothing");
        meshed
    }

    /// **While the box opens, a node meshed beyond the far terrain's hole
    /// is uploaded and not drawn; the hole reaching it draws it** (#465,
    /// the clip). Through the streamer's own bookkeeping: what arrives
    /// inside the hole is drawn at once, what arrives outside waits behind
    /// the veil until the hole reaches it or the box has opened, a node
    /// drawn before stays drawn whatever the hole does, and a veiled node
    /// that leaves is forgotten.
    #[test]
    fn while_the_box_opens_a_node_beyond_the_hole_waits_behind_the_veil() {
        let world = crate::biomes::the_games_world();
        let ground = |x: i32| {
            NodeKey::containing(ChunkCoord::from_block(x, world.surface_height(x, 8), 8), 0)
        };
        let (inside, outside) = (ground(8), ground(8 + 6 * 16));
        let snapshot = Arc::new(world.snapshot());
        let mut s = real_streaming();
        let mesh = |s: &mut NodeStreaming, nodes: &[NodeKey]| {
            mesh_now(s, &snapshot, nodes);
        };
        s.selection = Selection::of([inside, outside]);
        // The box opening, its hole two chunks round the camera's node.
        let near = frontier_box(inside, 2);
        assert!(reaches(near, inside) && !reaches(near, outside));
        s.far_opening = true;
        s.far_hole = near;
        // No far terrain drawn (off, or the eye shut in underground): there
        // is nothing to draw the ground twice, and nothing is veiled.
        mesh(&mut s, &[outside]);
        assert!(s.veiled.is_empty(), "veiled with no far terrain drawn");
        s.resident.clear();
        s.far_draws = true;
        mesh(&mut s, &[inside, outside]);
        assert!(s.resident.contains(&inside) && s.resident.contains(&outside));
        assert_eq!(s.veiled.iter().copied().collect::<Vec<_>>(), [outside]);
        assert_eq!(s.veiled(), 1);
        assert!(s.unveil().is_empty(), "the hole has not reached it");
        // A mesh of the veiled node again (an edit): still not drawn. Of
        // the drawn one, with the hole gone from under it: still drawn.
        s.far_hole = EMPTY;
        mesh(&mut s, &[inside, outside]);
        assert_eq!(s.veiled.iter().copied().collect::<Vec<_>>(), [outside]);
        // The hole reaches it: drawn from this frame on, and only once.
        s.far_hole = frontier_box(inside, 8);
        assert_eq!(s.unveil(), [to_node_id(outside)]);
        assert!(s.veiled.is_empty() && s.unveil().is_empty());
        // The box opened with a node still veiled: every one is drawn.
        s.far_hole = near;
        s.veiled.insert(outside);
        assert!(s.unveil().is_empty());
        s.far_opening = false;
        assert_eq!(s.unveil(), [to_node_id(outside)]);
        // Or the far terrain is not drawn any more: the same.
        s.far_opening = true;
        s.veiled.insert(outside);
        assert!(s.unveil().is_empty());
        s.far_draws = false;
        assert_eq!(s.unveil(), [to_node_id(outside)]);
        (s.far_opening, s.far_draws) = (false, true);
        // With no box opening nothing is veiled.
        s.resident.clear();
        mesh(&mut s, &[outside]);
        assert!(s.veiled.is_empty(), "veiled with no box opening");
        // A veiled node that leaves is not veiled the next time it comes.
        s.veiled.insert(outside);
        s.beyond.insert(outside);
        assert_eq!(s.take_over(|_| true), [to_node_id(outside)]);
        assert!(s.veiled.is_empty(), "a node that left stayed veiled");
        // The rule itself.
        assert!(veiled_on_arrival(true, near, outside, true));
        assert!(!veiled_on_arrival(false, near, outside, true), "no opening");
        assert!(!veiled_on_arrival(true, near, inside, true), "in the hole");
        assert!(
            !veiled_on_arrival(true, near, outside, false),
            "drawn before"
        );
    }

    /// **A camera outside the box the voxels wanted the frame before has
    /// jumped, whatever the two boxes share** (#465): at 1.2 to 2 km they
    /// share a sliver, which made the jump a strip's hand-over. A jump of up
    /// to a kilometre stays in the old box and is one still. And a frame
    /// moves the player a five-hundredth of the way out of it at most.
    #[test]
    fn a_camera_out_of_the_voxels_box_has_jumped_whatever_the_boxes_share() {
        let rings = Rings::GAME;
        let box_at = |c: ChunkCoord| node::covered_box_3d(c, rings.schedule());
        // Wherever the camera stands in a coarsest node, whichever way.
        for at in 0..8 {
            let from = ChunkCoord::new(at, 7 - at, -at);
            let last = box_at(from);
            for (blocks, share) in [
                (0, true),
                (16, true),
                (1_000, true),
                (1_200, true),
                (1_500, true),
                (2_000, true),
                (5_000, false),
            ] {
                let d = blocks / 16;
                for [x, y, z] in [[d, 0, 0], [-d, 0, 0], [0, 0, d], [0, 0, -d], [0, d, 0]] {
                    let to = ChunkCoord::new(from.x + x, from.y + y, from.z + z);
                    assert_eq!(jumped(last, to), blocks > 1_000, "{blocks} blocks off");
                    assert_eq!(!far_hole_starts_over(last, box_at(to)), share);
                }
            }
        }
        // Before the first box there is none to have left.
        assert!(!jumped(EMPTY, ChunkCoord::new(0, 0, 0)));
        let least = (rings.reach_chunks() * 16) as f32;
        let frame = crate::flight::FLY_SPEED
            * cubara_sim::TICK_DT
            * crate::game::MAX_TICKS_PER_FRAME as f32;
        assert!(frame * 500.0 <= least, "{frame} blocks a frame of {least}");
    }

    /// **A short jump opens from the camera, and what it keeps of the old
    /// box is given back to the far terrain** (#465; at 2 km the far terrain
    /// stood in front of drawn voxels in 384 of 386 frames). Through the
    /// streamer's own bookkeeping: no hole but the one that opens round the
    /// camera; a node drawn in the sliver stays drawn until the far terrain
    /// draws its ground, is hidden from that frame on, stays resident and is
    /// drawn again when the hole reaches it; and one that arrives there
    /// before the far terrain's patches is drawn, not hidden over nothing.
    #[test]
    fn a_short_jump_opens_from_the_camera_and_gives_the_old_box_back() {
        let world = crate::biomes::the_games_world();
        let surface = |x: i32| world.surface_height(x, 8);
        let ground = |x: i32| NodeKey::containing(ChunkCoord::from_block(x, surface(x), 8), 0);
        let eye = |x: i32| [x as f32, (surface(x) + 2) as f32, 8.0];
        let snapshot = Arc::new(world.snapshot());
        let mut s = real_streaming();
        let fine = Vec::new;

        // At rest at the old place: the box is the voxels'.
        let old = eye(8);
        answered_from(&mut s, ChunkCoord::from_world_pos(old));
        let (voxels, _) = s.open_box(&all_up(), old, true, fine);
        assert_eq!(voxels.drawn, voxels.wanted);
        assert!(!s.far_opening && !s.veils());
        // 600 blocks on, in both boxes: drawn. 600 back, in the old only.
        // `late` lies between two nodes that were drawn: inside the ground
        // that is given back.
        let (kept, late, kept2) = (ground(608), ground(640), ground(672));
        let gone = ground(-592);
        let near = ground(1_508);
        s.selection = Selection::of([kept, late, kept2, gone, near]);
        mesh_now(&mut s, &snapshot, &[kept, kept2, gone]);

        // 1,500 blocks on: the boxes share the ground of `kept`, and the
        // hole keeps none of it. Nothing drawn is hidden yet: that ground
        // was the far terrain's hole, and it has nothing there.
        let (voxels, shown) = s.open_box(&all_up(), eye(1_508), true, fine);
        assert_eq!(voxels.drawn, hole_in_blocks(EMPTY), "a hole off the camera");
        assert!(s.veils() && shown.is_empty() && s.veiled.is_empty());
        let mut given: Vec<_> = s.given.iter().copied().collect();
        given.sort();
        let mut both = [kept, kept2];
        both.sort();
        assert_eq!(given, both);
        assert_eq!(s.give_back(|_| false), (vec![], vec![]));
        assert!(s.resident.contains(&kept) && s.veiled.is_empty());

        // Arriving in the sliver before the far terrain: drawn, from its
        // first frame. At the camera: hidden, as after any jump.
        mesh_now(&mut s, &snapshot, &[near, late]);
        assert_eq!(
            s.give_back(|_| false),
            (vec![], vec![to_node_id(late)]),
            "a node arriving on ground nothing else draws is drawn"
        );
        assert_eq!(s.veiled.iter().copied().collect::<Vec<_>>(), [near]);

        // The far terrain draws `kept`'s ground: hidden in that frame, once,
        // and still resident. Not while a side of the hole runs through the
        // far quad there, which gives that ground up.
        let chunk = kept.chunk_origin();
        s.far_cut = vec![([chunk.x, chunk.z], [chunk.x + 1, chunk.z + 1])];
        assert_eq!(s.give_back(|n| n == kept), (vec![], vec![]));
        s.far_cut.clear();
        assert_eq!(
            s.give_back(|n| n == kept),
            (vec![to_node_id(kept)], vec![]),
            "the far terrain and the voxels both draw the old box's ground"
        );
        assert!(s.resident.contains(&kept));
        assert_eq!(s.give_back(|n| n == kept), (vec![], vec![]));
        // It stops drawing there: the node is drawn again.
        assert_eq!(s.give_back(|n| n == near), (vec![], vec![to_node_id(kept)]));
        s.give_back(|n| n == kept);

        // The hole grows to the sliver: what was hidden in it is drawn, and
        // what is drawn in it is the voxels', not given back any more.
        s.far_hole = s.far_want;
        let mut reached = vec![to_node_id(kept), to_node_id(near)];
        reached.sort_by_key(|n| (n.level, n.pos));
        assert_eq!(s.unveil(), reached);
        assert_eq!(s.give_back(|_| true), (vec![], vec![]));
        assert!(s.given.is_empty() && s.veiled.is_empty());
        // Over the hole, not in it, what is drawn stays drawn: the far
        // terrain draws nothing in the hole's own ground.
        let (lo, hi) = node_box(kept);
        s.far_hole = ([lo[0], lo[1] - 4, lo[2]], [hi[0], lo[1] - 2, hi[2]]);
        s.given.insert(kept);
        assert_eq!(s.give_back(|_| true), (vec![], vec![]));
        // And with the box open nothing is given back.
        s.far_opening = false;
        assert_eq!(s.give_back(|_| true), (vec![], vec![]));
        assert!(s.given.is_empty());
    }

    /// **A flight hides no node and gives none back, however far behind it
    /// the voxels are** (#465: the risk of the short jump's rule). The
    /// slowest machine there is -- after the first box nothing is finished
    /// any more, where ten times slow only most of it is not -- at the
    /// fastest flight, five ticks to a frame, for 3 km: past the side of
    /// the hole at about 1,050 blocks, where a rule by the hole itself
    /// would have taken it for a jump, and past all of it at 2,180. And the
    /// longest fall, from 4 km up. In every frame the hole only shrinks,
    /// nothing drawn is hidden, and what arrives is drawn.
    #[test]
    fn a_flight_hides_no_node_however_far_behind_it_the_voxels_are() {
        let world = crate::biomes::the_games_world();
        let snapshot = Arc::new(world.snapshot());
        let tick = f64::from(cubara_sim::TICK_DT);
        let ticks = crate::game::MAX_TICKS_PER_FRAME;
        let flight = |frame: u32| {
            let t = f64::from(frame * ticks) * tick;
            [8.0 + t * f64::from(crate::flight::FLY_SPEED), 150.0, 8.0]
        };
        let fall = |frame: u32| {
            let t = f64::from(frame * ticks) * tick;
            [8.0, 4_000.0 - 16.0 * t * t, 8.0]
        };
        type Path<'a> = (&'a str, &'a dyn Fn(u32) -> [f64; 3], u32);
        let along: [Path; 2] = [("flying", &flight, 1_500), ("falling", &fall, 180)];
        for (name, at, frames) in along {
            let mut s = real_streaming();
            let eye = |frame| at(frame).map(|v| v as f32);
            answered_from(&mut s, ChunkCoord::from_world_pos(eye(0)));
            let (voxels, _) = s.open_box(&all_up(), eye(0), true, Vec::new);
            assert_eq!(voxels.drawn, voxels.wanted, "{name}: the first box");
            let (mut left, mut nothing_left) = (None, None);
            for frame in 1..=frames {
                let was = s.far_hole;
                // A mesh always on its way: no box is ever finished again.
                let (_, shown) = s.open_box(&all_up(), eye(frame), true, Vec::new);
                let here = ChunkCoord::from_world_pos(eye(frame));
                assert!(
                    !s.veils() && s.given.is_empty() && shown.is_empty(),
                    "{name}: frame {frame}, at {:?}, opened the box as a jump does",
                    eye(frame)
                );
                assert!(contains(was, s.far_hole) || s.far_hole == EMPTY, "{name}");
                if !contains(s.far_hole, node_box(NodeKey::containing(here, 0))) {
                    left.get_or_insert(frame);
                }
                if s.far_hole == EMPTY {
                    nothing_left.get_or_insert(frame);
                }
                if name == "flying" && frame % 250 == 0 {
                    let x = eye(frame)[0] as i32;
                    let y = world.surface_height(x, 8);
                    let node = NodeKey::containing(ChunkCoord::from_block(x, y, 8), 0);
                    s.selection = Selection::of([node]);
                    mesh_now(&mut s, &snapshot, &[node]);
                    assert!(s.veiled.is_empty(), "{name}: a node arrived hidden");
                }
            }
            // Not vacuous: the camera did leave the hole, and all of it.
            let (left, nothing_left) = (left.expect(name), nothing_left.expect(name));
            assert!(left < nothing_left && nothing_left < frames, "{name}");
        }
    }

    /// **The hole reaching a veiled node draws it, whatever box an earlier
    /// opening stopped at** (the review of #510, its second finding).
    /// [`NodeStreaming::unveil`] remembered the hole it had last looked
    /// through its veiled nodes for, and skipped a hole equal to it -- but
    /// recorded nothing in a frame with no node veiled. A hole stepping onto
    /// the very box an earlier opening had stopped at was then taken for one
    /// already looked through, and the node it reached stayed hidden over
    /// ground the far terrain had given way on. (The game's frame could not
    /// get there by itself -- a mesh that arrives is in the upload queue
    /// for that frame, and nothing opens while one is -- which was a rule
    /// somewhere else holding this one up.)
    #[test]
    fn the_hole_reaching_a_veiled_node_draws_it_whatever_an_earlier_opening_stopped_at() {
        let camera = NodeKey::new(0, [0, 4, 0]);
        let (near, wide) = (frontier_box(camera, 2), frontier_box(camera, 8));
        // `gone` lies beyond both boxes; `back` between them.
        let (gone, back) = (NodeKey::new(0, [20, 4, 0]), NodeKey::new(0, [6, 4, 0]));
        assert!(!reaches(wide, gone) && !reaches(near, back) && reaches(wide, back));
        let mut s = real_streaming();
        (s.far_opening, s.far_draws) = (true, true);
        // An opening stops at `wide`, a node veiled beyond it.
        s.far_hole = wide;
        s.veiled.insert(gone);
        assert!(s.unveil().is_empty());
        // The eye jumps away and back: that node is let go, and the box
        // opens again from the camera's node, nothing veiled yet.
        s.veiled.clear();
        s.far_hole = near;
        assert!(s.unveil().is_empty());
        // A node arrives beyond the hole, and the hole's next step is onto
        // the box the earlier opening stopped at.
        s.veiled.insert(back);
        s.far_hole = wide;
        assert_eq!(
            s.unveil(),
            [to_node_id(back)],
            "the hole reached a veiled node and it stayed hidden"
        );
        assert!(s.veiled.is_empty());
    }

    /// **Over a far quad the hole's side runs through the voxels are drawn,
    /// from the frame the far terrain has such a quad** (#465, §9.26): what
    /// [`NodeStreaming::voxel_box`] makes of the patches it is told of,
    /// through [`NodeStreaming::open_box`]. The cut quads are worked out
    /// for the hole in every frame of an opening, veiled nodes or none, so
    /// a mesh that arrives over one is never veiled; a veiled node a cut
    /// quad comes to lie under -- the far terrain's patch there replaced by
    /// a coarser one, or the hole moved -- is drawn in that call; and with
    /// the box open, or no far terrain drawn, no quad is cut at all.
    #[test]
    fn over_a_far_quad_the_holes_side_runs_through_the_voxels_are_drawn() {
        let world = crate::biomes::the_games_world();
        let ground = |cx: i32| {
            let x = cx * 16 + 8;
            NodeKey::containing(ChunkCoord::from_block(x, world.surface_height(x, 8), 8), 0)
        };
        // The camera's chunk, and three beyond the hole to its east: 5 and 6
        // chunks out, under the row of 8-chunk quads the hole's east side
        // runs through, and 9 out, past that row.
        let (inside, under, beside, past) = (ground(0), ground(5), ground(6), ground(9));
        let eye = {
            let o = inside.chunk_origin();
            [8.0, (o.y * 16 + 8) as f32, 8.0]
        };
        let snapshot = Arc::new(world.snapshot());
        let mut s = real_streaming();
        s.selection = Selection::of([inside, under, beside, past]);
        // The box opening, its hole two chunks round the camera's node; a
        // mesh still in the upload queue, so the hole stays where it is.
        let near = frontier_box(inside, 2);
        (s.far_opening, s.far_hole) = (true, near);
        let fine = || Vec::new();
        let coarse = || {
            vec![FarQuads {
                min: [-64, -64],
                size: 128,
                quad: 8,
            }]
        };
        // The far terrain's quads all a chunk wide or less: none is cut,
        // and what arrives beyond the hole is veiled.
        let (voxels, shown) = s.open_box(&all_up(), eye, true, fine);
        assert_eq!(voxels.drawn, hole_in_blocks(near), "the hole moved");
        assert!(shown.is_empty() && s.far_cut.is_empty() && s.far_opening);
        mesh_now(&mut s, &snapshot, &[under]);
        assert_eq!(s.veiled.iter().copied().collect::<Vec<_>>(), [under]);
        // A patch of 8-chunk quads is drawn there now. The hole's sides are
        // 2 chunks west and 3 east of a quad line, so they run through the
        // rows of quads on both sides of it, each as long as the hole
        // reaches along it, out to quad lines -- and the veiled node under
        // one of them is drawn from this frame on.
        let (_, shown) = s.open_box(&all_up(), eye, true, coarse);
        assert_eq!(
            s.far_cut,
            vec![
                ([-8, -8], [0, 8]),
                ([-8, -8], [8, 0]),
                ([-8, 0], [8, 8]),
                ([0, -8], [8, 8])
            ]
        );
        assert_eq!(shown, [to_node_id(under)], "veiled under a cut quad");
        assert!(s.veiled.is_empty());
        // What arrives under the row is not veiled; past it, it is.
        mesh_now(&mut s, &snapshot, &[beside, past]);
        assert_eq!(s.veiled.iter().copied().collect::<Vec<_>>(), [past]);
        // Nothing veiled at all, and the cut is still worked out: the next
        // arrival is judged by it.
        s.veiled.clear();
        s.resident.clear();
        s.far_cut.clear();
        let (_, shown) = s.open_box(&all_up(), eye, true, coarse);
        assert!(shown.is_empty());
        assert_eq!(s.far_cut.len(), 4, "no cut worked out with nothing veiled");
        mesh_now(&mut s, &snapshot, &[beside]);
        assert!(s.veiled.is_empty(), "veiled over a cut quad");
        // No far terrain drawn: nothing is cut, and its patches not asked.
        let (_, shown) = s.open_box(&all_up(), eye, false, || {
            panic!("asked with no far terrain")
        });
        assert!(shown.is_empty() && s.far_cut.is_empty());
        // Nor once the box has opened.
        s.far_opening = false;
        s.far_hole = node::covered_box_3d(ChunkCoord::from_world_pos(eye), s.rings.schedule());
        s.open_box(&all_up(), eye, true, || panic!("asked with the box open"));
        assert!(s.far_cut.is_empty() && !s.far_opening);
    }

    /// **A node let go while it was veiled, and wanted back before the
    /// renderer has dropped it, is drawn** (the review of #510, its first
    /// finding) -- through the streamer's own hand-overs and the window's
    /// renderer. The streamer forgets a node it lets go, and the renderer's
    /// veil forgets it only when it is gone from the arena; back before
    /// that -- its new mesh in place of the queued drop -- it was veiled
    /// there for good while the streamer drew it: uploaded and never drawn,
    /// a hole once the far terrain had given way. Every mesh handed over
    /// says which it is now ([`NodeStreaming::upload`]). Needs a GPU.
    #[test]
    fn a_node_let_go_while_veiled_and_back_before_it_was_dropped_is_drawn() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let world = crate::biomes::the_games_world();
        let surface = world.surface_height(8, 8);
        let camera = cubara_render::CameraPose {
            eye: glam::DVec3::new(8.0, f64::from(surface) + 24.0, 8.0),
            look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
        };
        let Some((mut renderer, _assets)) =
            Renderer::offscreen_of_the_game(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
        else {
            cubara_render::headless::skip_or_require_gpu(
                "a_node_let_go_while_veiled_and_back_before_it_was_dropped_is_drawn",
            );
            return;
        };
        let draw = |renderer: &mut Renderer| {
            renderer.render(
                camera,
                None,
                None,
                &[],
                cubara_render::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            renderer.read_frame().expect("an offscreen frame").pixels
        };
        let node = NodeKey::containing(ChunkCoord::from_block(8, surface, 8), 0);
        let snapshot = Arc::new(world.snapshot());
        let mut s = real_streaming();
        s.selection = Selection::of([node]);
        let sky = draw(&mut renderer);

        // A box opening behind a far terrain that draws, its hole nowhere
        // near: the node arrives veiled, is uploaded, and no pixel is drawn.
        (s.far_opening, s.far_draws) = (true, true);
        s.far_hole = frontier_box(NodeKey::new(0, [400, node.pos[1], 400]), 2);
        let meshed = mesh_now(&mut s, &snapshot, &[node]);
        assert_eq!(s.veiled(), 1);
        s.upload(&mut renderer, Vec::new(), meshed);
        assert_eq!(draw(&mut renderer), sky, "a veiled node is drawn");
        assert_eq!(
            (renderer.uploads_pending(), renderer.veiled_nodes()),
            (0, 1)
        );

        // The streamer lets it go -- out of the render distance, the far
        // terrain drawing its ground -- and the drop is queued, not applied:
        // no frame is drawn before the node is wanted again.
        s.selection = Selection::default();
        s.beyond.insert(node);
        s.hand_over(&mut renderer, |_| true);
        assert!(s.veiled.is_empty() && !s.resident.contains(&node));
        assert_eq!(renderer.veiled_nodes(), 1, "nothing was dropped yet");

        // Back, the box open by now: the streamer does not veil it, and its
        // mesh takes the queued drop's place. It is drawn.
        s.selection = Selection::of([node]);
        s.far_opening = false;
        let meshed = mesh_now(&mut s, &snapshot, &[node]);
        assert!(s.veiled.is_empty() && s.resident.contains(&node));
        s.upload(&mut renderer, Vec::new(), meshed);
        assert_ne!(
            draw(&mut renderer),
            sky,
            "the streamer draws the node and the renderer keeps it veiled"
        );
        assert_eq!(
            (renderer.uploads_pending(), renderer.veiled_nodes()),
            (0, 0)
        );
    }

    /// **A machine that steps down to Low keeps the ground it draws** (issue
    /// #492): the narrower rings are searched by at once, nothing resident is
    /// let go for them, and the arena that held the wide ones is kept. Up from
    /// Low the arena is too small, and says what it has to be.
    #[test]
    fn stepping_down_to_the_narrow_rings_drops_nothing() {
        use crate::arena_capacity::capacity_for;
        let of = |rings: Rings| capacity_for(rings.schedule(), VERTICAL_LOD_SQUASH);
        let size = |c: cubara_render::ArenaCapacity| (c.vertices, c.indices);
        let mut s = real_streaming().with_rings(Rings::WIDE);
        s.resident.insert(NodeKey::new(0, [12, 3, 0]));
        assert_eq!(s.take_rings(Rings::WIDE, (0, 0)), None, "no change");
        assert!(!s.visibility_stale);

        let wide = size(of(Rings::WIDE));
        assert_eq!(s.take_rings(Rings::GAME, wide), None);
        assert_eq!(s.rings, Rings::GAME);
        assert!(s.visibility_stale, "nobody searches by the new rings");
        assert_eq!(s.resident.len(), 1, "what is drawn was let go");

        let needed = s.take_rings(Rings::WIDE, size(of(Rings::GAME)));
        assert_eq!(needed.map(size), Some(wide));
    }

    /// **Streamed anew for wider rings, the world is the same one**: every
    /// node goes, and what the land is to light stays the very one the game
    /// asks what an edit changed (`Game::light_by`). Another world has
    /// another.
    #[test]
    fn the_same_world_streamed_anew_keeps_what_its_land_is_to_light() {
        let mut s = real_streaming();
        let land = s.land().expect("lit, as the game is");
        s.resident.insert(NodeKey::new(0, [12, 3, 0]));
        assert_eq!(s.forget_nodes().len(), 1);
        assert!(s.resident.is_empty());
        assert!(Arc::ptr_eq(&land, &s.land().expect("still lit")));
        s.forget_world();
        assert!(!Arc::ptr_eq(&land, &s.land().expect("still lit")));
    }

    const VOXEL_EDGE: f32 = 1024.0;
    const FAR_REACH: f32 = crate::far_streaming::FAR_VIEW_RADIUS as f32;

    fn ms(n: u64) -> std::time::Duration {
        std::time::Duration::from_millis(n)
    }

    /// `fade` after `time`, cut into frames of `frame`, the target `drawn`
    /// throughout; and the largest share of the whole way (on the radius's
    /// logarithm, as the fade moves) any one frame covered.
    fn faded(
        mut fade: FogFade,
        drawn: f32,
        time: std::time::Duration,
        frame: std::time::Duration,
    ) -> (FogFade, f64) {
        let whole = (f64::from(drawn).ln() - f64::from(fade.now()).ln()).abs();
        let mut largest = 0.0f64;
        let mut left = time;
        while !left.is_zero() {
            let dt = frame.min(left);
            left -= dt;
            let before = f64::from(fade.now()).ln();
            fade = fade.step(drawn, dt);
            largest = largest.max((f64::from(fade.now()).ln() - before).abs() / whole);
        }
        (fade, largest)
    }

    /// **The fog ends where the drawn land ends** (issue #491 decision 1):
    /// at the voxels' edge until the far terrain is drawn there, then as
    /// far as that is drawn -- and at rest, with all of it drawn, exactly
    /// where it has ended since the far terrain existed, so no frame of a
    /// loaded world (the gate's eyes, every golden image) is fogged
    /// differently.
    #[test]
    fn the_fog_ends_where_the_drawn_land_ends() {
        // No far terrain, or none drawn yet: the voxels' edge.
        assert_eq!(drawn_reach(VOXEL_EDGE, 0.0), VOXEL_EDGE);
        // Drawn part of the way: that far, never nearer than the voxels.
        assert_eq!(drawn_reach(VOXEL_EDGE, 300.0), VOXEL_EDGE);
        assert_eq!(drawn_reach(VOXEL_EDGE, 40_000.0), 40_000.0);
        // All of it: the far terrain's reach, the number the renderer was
        // handed on every frame before this.
        let all = drawn_reach(VOXEL_EDGE, crate::far_streaming::FAR_VIEW_RADIUS);
        assert_eq!(all, FAR_REACH);
        let rest = FogFade::at(all).reach(FAR_REACH);
        assert_eq!(rest, cubara_render::FogReach::from(FAR_REACH));
        assert_eq!(
            cubara_render::Lighting::fog_range(rest.now),
            cubara_render::Lighting::fog_range(FAR_REACH),
        );
    }

    /// **The streamer's fog starts at the voxels' edge, moves out once the
    /// far terrain is drawn and comes to rest exactly at its reach**
    /// (issue #491): the game's own calls, frame by frame -- and
    /// [`settled`](NodeStreaming::settled) waits for it, so a finished
    /// frame is never one with the fog still on its way.
    #[test]
    fn the_streamers_fog_follows_the_far_terrain_out_and_rests_at_its_reach() {
        let mut s = real_streaming();
        let edge = s.voxel_edge_blocks();
        assert_eq!(edge, (render_radius_chunks() * 16) as f32);
        // Before any frame, and for as long as no far terrain is drawn.
        assert_eq!(s.fog(), cubara_render::FogReach::from(edge));
        for _ in 0..10 {
            assert_eq!(
                s.fog_reach(0.0, ms(16)),
                cubara_render::FogReach::from(edge)
            );
        }
        assert!(s.settled(), "a fog at rest holds nothing up");
        // The far terrain drawn: on its way, by a little a frame, the
        // pipeline's constants at the far end from the first frame on.
        let far = crate::far_streaming::FAR_VIEW_RADIUS;
        let mut last = edge;
        let mut frames = 0;
        loop {
            let fog = s.fog_reach(far, ms(16));
            assert!(fog.now >= last && fog.now <= FAR_REACH, "{fog:?}");
            assert!(fog.now / last < 1.2, "a jump from {last} to {}", fog.now);
            assert_eq!(fog.steady, FAR_REACH);
            assert_eq!(fog, s.fog(), "drawn again, the same fog");
            last = fog.now;
            frames += 1;
            if s.settled() {
                break;
            }
            assert!(frames < 600, "the fog never came to rest: {fog:?}");
        }
        assert!(frames > 30, "the fog was there in {frames} frames");
        assert_eq!(s.fog(), cubara_render::FogReach::from(FAR_REACH));
        // A new world starts at the voxels' edge again, at once.
        s.forget_world();
        assert_eq!(s.fog(), cubara_render::FogReach::from(edge));
    }

    /// **The fog never moves in one frame** (issue #491 decision 1), however
    /// long the frame: from rest, the first frame after the far terrain
    /// appears covers a small part of the way, and so does every frame
    /// after it -- at 240 frames a second, at 10, and at a frame that hung
    /// for ten seconds.
    #[test]
    fn the_fog_never_jumps_in_one_frame() {
        let start = FogFade::at(VOXEL_EDGE);
        for frame in [ms(4), ms(16), ms(33), ms(100), ms(10_000)] {
            let first = start.step(FAR_REACH, frame);
            let way = (f64::from(first.now()).ln() - f64::from(VOXEL_EDGE).ln())
                / (f64::from(FAR_REACH).ln() - f64::from(VOXEL_EDGE).ln());
            assert!(
                (0.0..0.07).contains(&way),
                "a first frame of {frame:?} moved the fog {way} of the way"
            );
            assert!(!first.at_rest());
            for (from, to) in [(VOXEL_EDGE, FAR_REACH), (FAR_REACH, VOXEL_EDGE)] {
                let time = std::time::Duration::from_secs(30).max(frame * 100);
                let (end, largest) = faded(FogFade::at(from), to, time, frame);
                assert!(
                    largest < 0.16,
                    "{from} to {to} in frames of {frame:?}: one covered {largest} of the way"
                );
                assert!(end.at_rest(), "{from} to {to}: never arrived ({end:?})");
                assert_eq!(end.now(), to, "at rest it is exactly there");
            }
        }
    }

    /// **The same fade whatever the frame length** (issue #491): the fog a
    /// second and a half after the far terrain appeared is the same at 30,
    /// 60, 144 and 1,000 frames a second and in one piece of uneven frames
    /// -- the step is the spring's exact solution, not an approximation
    /// that a shorter frame would make better.
    #[test]
    fn the_fog_fade_does_not_depend_on_the_frame_length() {
        for (from, to) in [(VOXEL_EDGE, FAR_REACH), (FAR_REACH, VOXEL_EDGE)] {
            for at in [ms(100), ms(500), ms(1500)] {
                let (reference, _) = faded(FogFade::at(from), to, at, ms(1));
                assert!(!reference.at_rest(), "{at:?} is mid-fade");
                let moved = (f64::from(reference.now()).ln() - f64::from(from).ln()).abs();
                assert!(moved > 0.01, "{from} to {to} at {at:?} has not moved");
                for frame in [ms(33), ms(16), ms(7), ms(100)] {
                    let (fade, _) = faded(FogFade::at(from), to, at, frame);
                    let off = (f64::from(fade.now()) / f64::from(reference.now()))
                        .ln()
                        .abs();
                    assert!(
                        off < 1.0e-4,
                        "{from} to {to} at {at:?}: frames of {frame:?} give {}, of 1 ms {}",
                        fade.now(),
                        reference.now()
                    );
                }
                // Uneven frames: 5, 40, 11, 27 ms, round and round.
                let mut fade = FogFade::at(from);
                let mut left = at;
                for dt in [ms(5), ms(40), ms(11), ms(27)].into_iter().cycle() {
                    let dt = dt.min(left);
                    left -= dt;
                    fade = fade.step(to, dt);
                    if left.is_zero() {
                        break;
                    }
                }
                let off = (f64::from(fade.now()) / f64::from(reference.now()))
                    .ln()
                    .abs();
                assert!(off < 1.0e-4, "{from} to {to} at {at:?}, uneven frames");
            }
        }
    }

    /// **A target that moves bends the fade and does not start it again**
    /// (issue #491): a cold start's far terrain arrives nearest first, so
    /// what is drawn moves out every few frames. A fade that began again
    /// from a standstill each time would never get going; this one keeps
    /// the speed it has. And a target that comes back -- the far terrain
    /// gone again -- turns it round, never past the far reach it was
    /// heading for, and brings it to rest at the voxels' edge exactly.
    #[test]
    fn a_moving_target_bends_the_fade() {
        let mut fade = FogFade::at(VOXEL_EDGE);
        let mut last = fade.now();
        // The drawn land's edge moves out on every frame for a second and a
        // half -- a little more each time, the voxels' edge to the far
        // reach -- and then stays. (Found by injecting it: with the edge
        // doubling every twelfth frame, a fade that began again at each
        // move still got there.)
        let frames = 94;
        let whole = (FAR_REACH / VOXEL_EDGE).ln();
        for frame in 1..=125 {
            let share = (frame as f32 / frames as f32).min(1.0);
            let drawn = if frame >= frames {
                FAR_REACH
            } else {
                VOXEL_EDGE * (whole * share).exp()
            };
            fade = fade.step(drawn, ms(16));
            assert!(fade.now() >= last && fade.now() <= drawn, "{fade:?}");
            last = fade.now();
            // It has kept up: the moment the last of it is drawn the fog
            // is 43 km out. Begun again at every move, it is at 1.7 km.
            assert!(
                frame != frames || last > 16.0 * VOXEL_EDGE,
                "with all of the far terrain just drawn the fog is only at {last}"
            );
        }
        assert!(
            last > 0.5 * FAR_REACH,
            "half a second after the far terrain was all there the fog is at {last}"
        );
        // Gone again: back toward the voxels, from where it was and as fast
        // as it was going -- it turns, it does not stop dead.
        let mut back = fade;
        for _ in 0..400 {
            back = back.step(VOXEL_EDGE, ms(16));
            assert!(
                back.now() <= FAR_REACH && back.now() >= VOXEL_EDGE,
                "{back:?}"
            );
        }
        assert!(back.at_rest());
        assert_eq!(back.now(), VOXEL_EDGE);
        // On its way the pipeline is the far one; at rest, the fog's own.
        assert_eq!(
            fade.step(VOXEL_EDGE, ms(16)).reach(FAR_REACH).steady,
            FAR_REACH
        );
        assert_eq!(
            back.reach(FAR_REACH),
            cubara_render::FogReach::from(VOXEL_EDGE)
        );
    }

    /// **The strip's stand-in goes only when the voxels draw all it draws**
    /// ([`strip_drawn`], #454): the search's view of this chunk final --
    /// none running or due -- and every node it sees drawn, wherever it is.
    /// The low flight's hole at t 11.14 s (frame 664, pixel (530, 369), on
    /// #457 and #458): the box grew back once the nodes the search had seen
    /// *so far* inside the strip were drawn, while a node being meshed
    /// outside it hid strip ground behind it from the search; the stand-in
    /// had drawn that ground, and nothing drew it until a later search
    /// found it.
    #[test]
    fn the_stand_in_stays_until_the_search_is_final_and_all_it_sees_is_drawn() {
        let strip = [NodeKey::new(3, [10, 0, -1]), NodeKey::new(3, [10, 1, -1])];
        // Seen, outside the strip: what it hides from the search is unknown
        // until it is meshed.
        let near = NodeKey::new(0, [17, 5, 5]);
        let seen = [strip[0], strip[1], near];
        let final_here = SearchState {
            here: true,
            pending: false,
            open_to_sky: true,
        };
        assert!(strip_drawn(final_here, seen, |_| true));
        assert!(
            !strip_drawn(final_here, seen, |n| strip.contains(&n)),
            "grew back with a node it sees still being meshed"
        );
        let running = SearchState {
            pending: true,
            ..final_here
        };
        assert!(
            !strip_drawn(running, seen, |_| true),
            "grew back on a view a search still running may change"
        );
        let elsewhere = SearchState {
            here: false,
            ..final_here
        };
        assert!(
            !strip_drawn(elsewhere, seen, |_| true),
            "grew back on another chunk's view"
        );
    }

    #[test]
    fn node_residency_names_the_states_that_already_existed() {
        let states = [
            NodeResidency::Absent,
            NodeResidency::InFlight,
            NodeResidency::Resident,
        ];
        // Distinct, and exhaustive: absent, asked for, arrived.
        for (i, a) in states.iter().enumerate() {
            for (j, b) in states.iter().enumerate() {
                assert_eq!(i == j, a == b, "{a:?} vs {b:?}");
            }
        }
    }

    // Issue #378's swap-lag measurement: `mark_stale`/`resolve_swap`/
    // `forget_visible_again` are the pure bookkeeping `follow_visibility` and
    // `drain_meshes` call, kept separate so they can be tested without a GPU
    // or a `World` -- the same reason `can_unload` and `Selection::tiling`
    // above are free functions rather than inlined.

    /// Done-when #1: a node swapped on the frame its replacement lands has a
    /// lag equal to that frame minus the one the search that found it stale
    /// started on.
    #[test]
    fn swap_lag_is_the_frames_between_going_stale_and_landing() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let replacement: HashSet<NodeKey> = children_of(parent).into_iter().collect();
        let mut pending = HashMap::new();

        mark_stale(&mut pending, parent, &sel(&replacement), 10);
        assert_eq!(
            resolve_swap(&mut pending, parent, &sel(&replacement), 42),
            Some(32),
            "landed 32 frames after the search that first found it stale"
        );
        assert!(pending.is_empty(), "a resolved swap must not stay pending");
    }

    /// A later search re-confirming the same staleness must not push the
    /// start of the clock later -- `mark_stale` keeps the first frame.
    #[test]
    fn mark_stale_keeps_the_first_frame_not_the_latest() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let replacement: HashSet<NodeKey> = children_of(parent).into_iter().collect();
        let mut pending = HashMap::new();

        mark_stale(&mut pending, parent, &sel(&replacement), 5);
        mark_stale(&mut pending, parent, &sel(&replacement), 50);
        assert_eq!(pending[&parent], 5);
        assert_eq!(
            resolve_swap(&mut pending, parent, &sel(&replacement), 60),
            Some(55)
        );
    }

    /// Done-when #2 (half): a node nothing replaces is never even marked --
    /// it is not a swap, so there is nothing to time.
    #[test]
    fn mark_stale_ignores_a_node_nothing_replaces() {
        let gone = NodeKey::new(1, [40, 0, 40]);
        let elsewhere: HashSet<NodeKey> = HashSet::from([NodeKey::new(1, [-40, 0, -40])]);
        let mut pending = HashMap::new();

        mark_stale(&mut pending, gone, &sel(&elsewhere), 7);
        assert!(pending.is_empty());
    }

    /// Done-when #2 (other half): a node marked stale while something
    /// replaced it, which later stops being replaced (the camera moved on
    /// again before it swapped), must not be counted as a swap when it
    /// finally leaves.
    #[test]
    fn resolve_swap_forgets_a_node_nothing_replaces_any_more() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let replacement: HashSet<NodeKey> = children_of(parent).into_iter().collect();
        let mut pending = HashMap::new();
        mark_stale(&mut pending, parent, &sel(&replacement), 3);

        let nothing_replaces_it_now: HashSet<NodeKey> = HashSet::new();
        assert_eq!(
            resolve_swap(&mut pending, parent, &sel(&nothing_replaces_it_now), 9),
            None,
            "left because nothing replaces it, not because a replacement landed"
        );
        assert!(
            pending.is_empty(),
            "left either way -- resolved, not retried"
        );
    }

    /// Done-when #3: a node seen visible again before it ever swapped was
    /// not a swap after all, and records nothing when it is later dropped.
    #[test]
    fn a_node_visible_again_before_swapping_records_nothing() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let replacement: HashSet<NodeKey> = children_of(parent).into_iter().collect();
        let mut pending = HashMap::new();
        mark_stale(&mut pending, parent, &sel(&replacement), 1);

        let visible_again: HashSet<NodeKey> = HashSet::from([parent]);
        forget_visible_again(&mut pending, &sel(&visible_again));
        assert!(pending.is_empty());
        assert_eq!(
            resolve_swap(&mut pending, parent, &sel(&replacement), 100),
            None,
            "nothing was pending any more -- it must not silently restart"
        );
    }

    /// `forget_visible_again` only drops nodes that actually came back; a
    /// node still legitimately held keeps its stale-since frame.
    #[test]
    fn forget_visible_again_leaves_nodes_still_stale_alone() {
        let parent = NodeKey::new(2, [3, 0, -4]);
        let replacement: HashSet<NodeKey> = children_of(parent).into_iter().collect();
        let mut pending = HashMap::new();
        mark_stale(&mut pending, parent, &sel(&replacement), 4);

        // `parent` is still not in the visible set -- only its replacement is.
        forget_visible_again(&mut pending, &sel(&replacement));
        assert_eq!(
            pending[&parent], 4,
            "still genuinely stale, not visible again"
        );
    }

    /// Done-when #4: `reset` (`forget_world`) forgets pending swaps rather
    /// than counting them as having landed -- the terrain they were waiting
    /// on no longer exists either.
    #[test]
    fn forget_world_drops_pending_swaps_without_counting_them() {
        let mut s = real_streaming();
        s.swap_pending.insert(NodeKey::new(0, [9, 9, 9]), 1);
        s.frame = 500;

        s.forget_world();

        assert!(
            s.swap_pending.is_empty(),
            "a reset world has nothing pending"
        );
        assert!(
            s.swap_lags.is_empty(),
            "an unresolved swap must not be counted as a landed one"
        );
    }

    #[test]
    fn swap_lags_starts_empty() {
        let s = real_streaming();
        assert!(s.swap_lags().is_empty());
    }

    /// Issue #398 decision 1, share (b): a node the search can see and the
    /// renderer does not draw yet is loading -- whether it is in flight or
    /// still waiting to be requested -- and a node that is drawn, or one the
    /// search cannot see, is not.
    /// **New ground is asked for first, then one swap after another**: ground
    /// nothing is drawn of goes ahead of the children replacing a resident
    /// parent and the parent replacing resident children, however near those
    /// are, nearest first -- a bare node beside a node held until it arrives
    /// as near as that one; then the swaps, the nodes of one together, the
    /// nearest swap first (#451); nothing dropped or asked for twice. Goes
    /// red with the nearest-first order alone, with the swaps first, with
    /// the held node's neighbour as far off as itself, or with a swap's
    /// nodes interleaved with another's.
    #[test]
    fn new_ground_is_asked_for_first_then_one_swap_after_another() {
        let center = ChunkCoord::new(0, 0, 0);
        // Two level-1 nodes splitting, as far from the eye as each other:
        // their children replace them, and by distance alone they interleave.
        let split_a = NodeKey::new(1, [5, 0, 0]);
        let split_b = NodeKey::new(1, [0, 0, 5]);
        // Children of a level-1 node merging into it: it replaces them.
        let merged = NodeKey::new(1, [-6, 0, 0]);
        let merging_child = merged.children()[0];
        // A level-0 node held until the bare node beside it arrives, which
        // is farther off than the ground below.
        let held_node = NodeKey::new(0, [0, 0, 15]);
        let beside_held = NodeKey::new(0, [0, 0, 16]);
        // Ground only now seen: nearer than all of the above, and farther.
        let frontier = [
            NodeKey::new(0, [1, 1, 0]),
            NodeKey::new(0, [0, -2, 1]),
            NodeKey::new(0, [0, 5, 15]),
            NodeKey::new(3, [0, 0, 5]),
        ];
        let resident: HashSet<NodeKey> = [split_a, split_b, merging_child, held_node]
            .into_iter()
            .collect();
        let held: HashSet<NodeKey> = [held_node].into_iter().collect();
        let (children_a, children_b) = (split_a.children(), split_b.children());
        let mut to_load: Vec<NodeKey> = children_a.iter().chain(&children_b).copied().collect();
        to_load.extend([merged, beside_held]);
        to_load.extend(frontier);
        let order: Vec<NodeKey> = request_order(to_load.clone(), &resident, &held, center)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(order.len(), to_load.len());
        let set: HashSet<NodeKey> = order.iter().copied().collect();
        assert_eq!(set.len(), order.len(), "a node asked for twice");
        // New ground, nearest first: the held node's neighbour counts as 15
        // chunks out, so before the node at 15 and 5 up.
        let [a, b, c, d] = frontier;
        assert_eq!(order[..5], [a, b, beside_held, c, d], "{order:?}");
        // One swap after another, the nearest swap first: each splitting
        // node's eight children together (11 chunks out; the tie goes by
        // key), then the merge (12 chunks out).
        let swap = |range: std::ops::Range<usize>| -> HashSet<NodeKey> {
            order[range].iter().copied().collect()
        };
        assert_eq!(
            swap(5..13),
            HashSet::from_iter(children_b.clone()),
            "{order:?}"
        );
        assert_eq!(
            swap(13..21),
            HashSet::from_iter(children_a.clone()),
            "{order:?}"
        );
        assert_eq!(order[21..], [merged], "{order:?}");
    }

    /// What [`HeldBeside`] replaced, as it was: a walk round each held
    /// node's neighbourhood, nearest held node first, keeping the first held
    /// node each neighbour is beside. The oracle for the tests below.
    fn beside_held_walk<S: BuildHasher>(
        held: &HashSet<NodeKey, S>,
        center: ChunkCoord,
    ) -> HashMap<NodeKey, NodeKey> {
        let mut nearest_first: Vec<NodeKey> = held.iter().copied().collect();
        node::sort_nearest_first(&mut nearest_first, center);
        let mut found = HashMap::new();
        for n in nearest_first {
            for axis in 0..3 {
                for step in [-1, 1] {
                    let mut pos = n.pos;
                    pos[axis] += step;
                    let across = NodeKey::new(n.level, pos);
                    for candidate in std::iter::once(across)
                        .chain(std::iter::once(across.parent()))
                        .chain(across.children())
                    {
                        if beside(n, candidate) {
                            found.entry(candidate).or_insert(n);
                        }
                    }
                }
            }
        }
        found
    }

    /// **[`HeldBeside`] answers as the walk round every held node did**:
    /// for crowds of held nodes at levels 0-3 and nodes all round them,
    /// the same held node, or none, for every one.
    #[test]
    fn held_beside_answers_as_the_walk_did() {
        let mut draws = Draws(0x5eed_5eed_5eed_5eed);
        let center = ChunkCoord::new(3, 1, -2);
        let mut answered = 0;
        for round in 0..30 {
            let held: HashSet<NodeKey> = (0..60).map(|_| draws.node(0..4)).collect();
            let walk = beside_held_walk(&held, center);
            let index = HeldBeside::new(&held, center);
            for _ in 0..400 {
                let n = draws.node(0..4);
                assert_eq!(
                    index.nearest(n),
                    walk.get(&n).copied(),
                    "round {round}: {n:?}"
                );
                answered += usize::from(walk.contains_key(&n));
            }
            for (&n, &h) in &walk {
                assert_eq!(index.nearest(n), Some(h), "round {round}: {n:?}");
            }
        }
        assert!(answered > 100, "only {answered} nodes beside a held one");
    }

    /// [`HeldBeside`] finds exactly the nodes one level apart or less that
    /// share a face with one of its nodes: against every such node in a
    /// neighbourhood, tested pair by pair with [`beside`].
    #[test]
    fn held_beside_is_every_node_beside_one_of_them() {
        for n in [
            NodeKey::new(0, [3, -2, 5]),
            NodeKey::new(1, [-1, 0, 2]),
            NodeKey::new(2, [0, 1, -1]),
        ] {
            let held: HashSet<NodeKey> = [n].into_iter().collect();
            let index = HeldBeside::new(&held, ChunkCoord::new(0, 0, 0));
            let mut found = HashSet::new();
            let mut expected = HashSet::new();
            // Two levels either side, so that the nodes beside it two
            // levels apart are seen not to be found.
            for level in n.level.saturating_sub(2)..=n.level + 2 {
                let c = n.pos.map(|p| {
                    if level >= n.level {
                        p.div_euclid(1 << (level - n.level))
                    } else {
                        p * (1 << (n.level - level))
                    }
                });
                for dx in -5..=6 {
                    for dy in -5..=6 {
                        for dz in -5..=6 {
                            let m = NodeKey::new(level, [c[0] + dx, c[1] + dy, c[2] + dz]);
                            if beside(n, m) && level.abs_diff(n.level) <= 1 {
                                expected.insert(m);
                            }
                            if index.nearest(m) == Some(n) {
                                found.insert(m);
                            }
                        }
                    }
                }
            }
            assert!(!expected.is_empty());
            assert_eq!(found, expected, "{n:?}");
        }
    }

    #[test]
    fn a_loading_node_is_visible_and_not_resident() {
        let (drawn, meshing, waiting, unseen) = (
            NodeKey::new(1, [0, 0, 0]),
            NodeKey::new(1, [1, 0, 0]),
            NodeKey::new(2, [1, 0, 1]),
            NodeKey::new(1, [5, 0, 5]),
        );
        let visible = HashSet::from([drawn, meshing, waiting]);
        let resident = HashSet::from([drawn, unseen]);
        let mut loading = loading_nodes(&visible, &resident);
        loading.sort();
        assert_eq!(loading, vec![meshing, waiting]);
        // Through the streamer, in blocks and sorted: level 1 at grid x 1 is
        // blocks 32..64, level 2 at grid (1, 0, 1) is 64..128.
        let mut s = real_streaming();
        s.visible = visible.into_iter().collect();
        s.resident = resident.into_iter().collect();
        assert_eq!(
            s.loading_nodes(),
            vec![
                ([32.0, 0.0, 0.0], [64.0, 32.0, 32.0]),
                ([64.0, 0.0, 64.0], [128.0, 64.0, 128.0]),
            ]
        );
    }

    /// The far terrain's strip is the two boxes, in blocks, while the hole
    /// it leaves lags behind what the voxels want; nothing while they agree.
    /// **The voxels' box hands the far terrain both boxes**: after the eye
    /// crosses into a new box, the box the nodes want and -- until the
    /// search for the new chunk has answered and every node it sees in the
    /// strip is drawn -- the part of it they draw, which the far terrain
    /// stands in for the rest of (`crate::far_streaming::far_stand`). Then
    /// the two agree.
    #[test]
    fn the_voxel_box_hands_over_the_strip_only_once_its_nodes_are_drawn() {
        let mut s = real_streaming();
        let (before, after) = (ChunkCoord::new(7, 6, 2), ChunkCoord::new(8, 6, 2));
        let old = node::covered_box_3d(before, node::DEFAULT_RING_SCHEDULE);
        let new = node::covered_box_3d(after, node::DEFAULT_RING_SCHEDULE);
        (s.far_hole, s.far_want) = (old, old);
        let eye = [133.0, 101.0, 45.0];
        assert_eq!(ChunkCoord::from_world_pos(eye), after);
        let waiting = s.voxel_box_after(&all_up(), eye);
        assert_eq!(
            waiting.wanted,
            hole_in_blocks(new),
            "the box the nodes want"
        );
        assert_eq!(
            waiting.drawn,
            hole_in_blocks(next_far_hole(old, new, |_| false)),
            "the part they draw while the strip's nodes are not searched for"
        );
        assert_ne!(
            waiting.drawn, waiting.wanted,
            "no strip waits: the test tells nothing"
        );
        // The search has answered and sees nothing in the strip undrawn but
        // one node whose mesh is still on its way to the GPU, then that too.
        answered_from(&mut s, after);
        let strip = NodeKey::containing(ChunkCoord::new(old.1[0], 6, 2), 3);
        s.visible.insert(strip);
        s.resident.insert(strip);
        let coming: NodeSet = [strip].into_iter().collect();
        assert_eq!(
            s.voxel_box_after(&coming, eye),
            waiting,
            "a mesh still to go up"
        );
        let done = s.voxel_box_after(&all_up(), eye);
        assert_eq!(
            done,
            VoxelBox::settled(hole_in_blocks(new)),
            "all of it drawn"
        );
    }

    #[test]
    fn the_far_strip_is_the_hole_and_the_want_while_they_differ() {
        let mut s = real_streaming();
        assert_eq!(s.far_strip(), None, "nothing wanted yet");
        s.far_hole = ([0, 0, 0], [8, 8, 8]);
        s.far_want = ([4, 0, 0], [12, 8, 8]);
        assert_eq!(
            s.far_strip(),
            Some((
                ([0.0, 0.0, 0.0], [128.0, 128.0, 128.0]),
                ([64.0, 0.0, 0.0], [192.0, 128.0, 128.0]),
            ))
        );
        s.far_hole = s.far_want;
        assert_eq!(s.far_strip(), None, "the voxels draw all they want");
    }

    /// The search is behind the camera between the chunk crossing and the
    /// answer being applied -- not before the first frame, and not once the
    /// answer for the current chunk has landed.
    #[test]
    fn the_search_is_behind_between_a_crossing_and_its_answer() {
        let mut s = real_streaming();
        assert!(!s.search_behind(), "nothing asked for yet");
        s.center = Some(ChunkCoord::new(3, 0, 3));
        assert!(s.search_behind(), "crossed, no answer yet");
        answered_from(&mut s, ChunkCoord::new(2, 0, 3));
        assert!(s.search_behind(), "the answer is the old chunk's");
        s.searched.push(ChunkCoord::new(3, 0, 3));
        assert!(!s.search_behind(), "it holds here too");
    }

    /// The worst of one quantity over a replayed flight, and when.
    #[derive(Clone, Copy, Default)]
    struct Worst {
        value: f64,
        t: f32,
    }

    impl Worst {
        fn offer(&mut self, value: f64, t: f32) {
            if value > self.value {
                *self = Worst { value, t };
            }
        }
    }

    impl std::fmt::Display for Worst {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{:.0} (t {:.2} s)", self.value, self.t)
        }
    }

    /// [`requests`] in the order the pool would work them from `center`
    /// ([`job_order`]).
    fn request_order<S: BuildHasher>(
        to_load: Vec<NodeKey>,
        resident: &HashSet<NodeKey, S>,
        held: &HashSet<NodeKey, S>,
        center: ChunkCoord,
    ) -> Vec<(NodeKey, Option<NodeKey>)> {
        let mut order = requests(to_load, resident, held, center);
        order.sort_by_cached_key(|&(n, waits)| job_order(n, waits, Eye::at(center)));
        order
    }

    /// The selection of exactly `nodes` ([`Selection::of`]).
    fn sel<S: BuildHasher>(nodes: &HashSet<NodeKey, S>) -> Selection {
        Selection::of(nodes.iter().copied())
    }

    /// One node's verdict: [`can_unload_each`] for a pass of one, with
    /// `selected` the selection.
    fn can_unload<S: BuildHasher>(
        node: NodeKey,
        selected: &HashSet<NodeKey, S>,
        resident: &HashSet<NodeKey, S>,
        loading: &[NodeKey],
    ) -> bool {
        let unseen: HashSet<NodeKey> = HashSet::new();
        can_unload_each(
            &[node],
            &sel(selected),
            (&unseen, Sure::NOTHING),
            resident,
            loading,
        )
        .leave[0]
    }

    /// [`can_unload`]'s rule as it reads, pair by pair: every loading node
    /// tested against `node`. The tests' oracle for [`can_unload_each`],
    /// which reaches the same verdicts without the pairs (#454).
    fn can_unload_pairwise<S: BuildHasher, V: BuildHasher>(
        node: NodeKey,
        selection: &Selection,
        (seen, sure): (&HashSet<NodeKey, V>, Sure),
        resident: &HashSet<NodeKey, S>,
        loading: &[NodeKey],
    ) -> bool {
        if selection.contains(&node) {
            return sure.hidden(node, seen);
        }
        let mut replacements = Vec::new();
        selection.tiling(node, &mut replacements);
        replacements.is_empty()
            || (replacements
                .iter()
                .all(|&r| resident.contains(&r) || sure.hidden(r, seen))
                && !loading
                    .iter()
                    .any(|&n| beside(node, n) && bare(n, resident)))
    }

    /// A node held for a bare one beside it that the next answer selects
    /// again, sure that it is hidden, or leaves out of the render distance,
    /// is not held for that neighbour any longer: what kept it drawn counts
    /// only while something selected draws its space in its place.
    #[test]
    fn a_remembered_neighbour_keeps_only_a_node_something_replaces() {
        let held = NodeKey::new(1, [3, 0, 0]);
        let beside_it = NodeKey::new(1, [4, 0, 0]);
        let center = ChunkCoord::new(0, 0, 0);
        for gone_for in ["hidden", "beyond"] {
            let mut s = real_streaming();
            s.resident = held.each_child().chain([held]).collect();
            let tiles = held.each_child().chain([beside_it]);
            s.take_answer(answer_of(&s, center, tiles, [beside_it]));
            assert_eq!(s.blocked.get(&held), Some(&Blocker::Beside(beside_it)));
            let mut done = if gone_for == "hidden" {
                answer_of(&s, center, [held, beside_it], [beside_it])
            } else {
                answer_of(&s, center, [beside_it], [beside_it])
            };
            if gone_for == "hidden" {
                done.sure = Sure::of(Some(node_box(NodeKey::containing(center, 0))), None);
            }
            s.take_answer(done);
            assert!(!s.held.contains(&held), "{gone_for}: still held");
            assert_eq!(s.beyond.contains(&held), gone_for == "beyond");
        }
    }

    /// **Remembering what keeps a held node changes no verdict** (#492):
    /// flights of answers round a wandering eye -- each seeing a different
    /// part and sure of a different part -- with meshes arriving and being
    /// given up between them. Every answer lets go of exactly the stale nodes
    /// the pair-by-pair rule ([`can_unload_pairwise`]) lets go of, and so does
    /// every frame's pass over the held ones, though neither judges a node a
    /// blocker still keeps.
    #[test]
    fn what_keeps_a_held_node_is_remembered_and_changes_no_verdict() {
        const SCHEDULE: &[(u32, i32)] = &[(0, 2), (1, 4), (2, 7), (3, 12)];
        let mut draws = Draws(0x0b10_c4ed_0b10_c4ed);
        // How often each thing happened: none of them may be never.
        let (mut answer_kept, mut frame_kept, mut answer_gone, mut frame_gone) = (0, 0, 0, 0);
        let (mut by_tile, mut by_beside) = (0, 0);
        for flight in 0..12 {
            let mut s = real_streaming();
            let mut center = ChunkCoord::new(draws.within(-40, 40), 4, draws.within(-40, 40));
            let selected = |c| node::desired_nodes_3d(c, VERTICAL_LOD_SQUASH, SCHEDULE);
            s.selection = Selection::of(selected(center));
            s.resident = s.selection.nodes.clone();
            // What the pool would be meshing.
            let mut loading = NodeSet::default();
            for step in 0..60 {
                // Some meshes arrive, some are given up and asked again.
                let mut waiting: Vec<NodeKey> = loading.iter().copied().collect();
                waiting.sort();
                for n in waiting {
                    match draws.within(0, 12) {
                        0 | 1 => {
                            loading.remove(&n);
                            if s.selection.contains(&n) {
                                s.resident.insert(n);
                            }
                        }
                        2 if draws.within(0, 8) == 0 => {
                            loading.remove(&n);
                        }
                        _ => {}
                    }
                }
                if step % 6 == 0 {
                    // On and back, and now and then off: what was held comes
                    // to be selected again, or leaves the render distance.
                    let off = if draws.within(0, 8) == 0 { 14 } else { 0 };
                    center.x += draws.within(-3, 5) + off;
                    center.z += draws.within(-2, 3);
                    let selection = selected(center);
                    let see = draws.within(20, 101);
                    let visible: NodeSet = selection
                        .iter()
                        .copied()
                        .filter(|_| draws.within(0, 100) < see)
                        .collect();
                    let mut done = answer_of(&s, center, selection, visible.iter().copied());
                    if draws.within(0, 2) == 0 {
                        let from = node_box(NodeKey::containing(center, 0));
                        done.sure = Sure::of(Some(from), Some(draws.within(1, 6)));
                    }
                    let new = Selection::of(done.selection.nodes.iter().copied());
                    let sure = done.sure;
                    let stale: Vec<NodeKey> = s
                        .resident
                        .iter()
                        .copied()
                        .filter(|&n| !new.contains(&n) || sure.hidden(n, &visible))
                        .collect();
                    let seen = loading_nodes(&visible, &s.resident);
                    let goes: NodeSet = stale
                        .iter()
                        .copied()
                        .filter(|&n| {
                            let none = (&visible, sure);
                            can_unload_pairwise(n, &new, none, &s.resident, &seen)
                        })
                        .collect();
                    let stays: NodeSet = stale
                        .iter()
                        .copied()
                        .filter(|n| !goes.contains(n))
                        .collect();
                    let drawn = s.resident.clone();
                    let answered = s.take_answer(done);
                    assert_eq!(s.held, stays, "flight {flight}, step {step}");
                    let unloaded: NodeSet =
                        goes.iter().copied().filter(|&n| !new.beyond(n)).collect();
                    let left: NodeSet = drawn.difference(&s.resident).copied().collect();
                    assert_eq!(left, unloaded, "flight {flight}, step {step}");
                    answer_kept += stays.len();
                    answer_gone += goes.len();
                    loading.extend(answered.load.iter().map(|l| l.0));
                }
                // Not after every change: the next answer then finds what a
                // frame's pass has not looked at yet.
                if draws.within(0, 3) == 0 {
                    continue;
                }
                let flying: Vec<NodeKey> = loading.iter().copied().collect();
                let goes: NodeSet = s
                    .held
                    .iter()
                    .copied()
                    .filter(|&n| {
                        let now = (&s.visible, s.sure);
                        can_unload_pairwise(n, &s.selection, now, &s.resident, &flying)
                    })
                    .collect();
                let held = s.held.len();
                let look = s.held_to_judge(|n| loading.contains(&n));
                frame_kept += held - look.len();
                let ready: NodeSet = s.let_go(look, &flying).into_iter().collect();
                assert_eq!(ready, goes, "flight {flight}, step {step}");
                assert_eq!(s.held.len(), held - goes.len());
                frame_gone += goes.len();
                by_tile += s
                    .blocked
                    .values()
                    .filter(|b| matches!(b, Blocker::Tile(_)))
                    .count();
                by_beside += s
                    .blocked
                    .values()
                    .filter(|b| matches!(b, Blocker::Beside(_)))
                    .count();
            }
        }
        let seen = [
            answer_kept,
            frame_kept,
            answer_gone,
            frame_gone,
            by_tile,
            by_beside,
        ];
        assert!(
            seen.iter().all(|&n| n > 100),
            "too little happened: {seen:?}"
        );
    }

    /// **What the voxel nodes ask of the main thread, frame by frame, along
    /// the gate's four flights** (issue #454: rare frames of 17-34 ms, and
    /// which main-thread work grows with a burst). GPU-free: the flight's
    /// eye at 60 frames a second; the game's selection and visibility search
    /// as [`NodeStreaming`] runs them (a search when the eye crosses a
    /// chunk, and ten frames after new links arrived), its answer applied as
    /// many frames later as the search took here; every node asked for built
    /// on this thread by the pool's own job (`build_node_shared`), timed,
    /// and run through a modelled pool of `workers` workers in the
    /// order asked; a finished mesh taken on the first frame after it is
    /// done. Each flight is replayed once for each pool size of `models`:
    /// the mesh workers the thread budget gives the M3's 8 hardware threads
    /// and the Linux laptop's 12, and what `MeshPool` took on its own before
    /// it (#454) -- the job times measured once and shared, so the sizes
    /// differ in nothing else -- and the budget's on the M3 a second time,
    /// for the noise of the searches' measured latency. For each it prints
    /// the swap lag as [`NodeStreaming`] measures it (the frames from the
    /// search that first found a node stale to the frame it unloads, with
    /// the bench's own [`crate::flight::SwapLagStats`]) and the mesh work
    /// asked -- and once more at the Linux laptop's burst counts, its jobs
    /// slowed until its sets are as large. Per frame it counts what
    /// [`NodeStreaming::update`] does in proportion to a burst: the nodes an
    /// answer asks for and the stale ones it sorts, the meshes taken and
    /// what they upload, the held nodes checked against the nodes in flight
    /// ([`can_unload_each`]'s probes, in an answer and in `release_held`),
    /// and the maps -- and it times the game's own passes: the answer's
    /// bookkeeping with its [`request_order`], the meshes taken, the held
    /// nodes' pass, and their sum, the frame's main-thread node work. The
    /// start is loaded first, as the bench does, and not counted. Prints the
    /// worst frame of each; asserts only that the passes' verdicts are the
    /// pair-by-pair rule's ([`can_unload_pairwise`], every tenth frame).
    #[test]
    #[ignore = "builds every node four flights ask for: cargo test -p cubara --release node_burst_report -- --ignored --nocapture"]
    fn node_burst_report() {
        use crate::flight::{eye_at, gate_flights, Flight, FLY_SPEED};
        use cubara_world::mesh::{build_node_shared, JobCache};
        use std::time::Instant;

        const FRAME_MS: f64 = 1000.0 / 60.0;
        // The pools the model runs (#454): the budget's mesh workers on the
        // M3's 8 hardware threads and the Linux laptop's 12, and what
        // `MeshPool` took on its own before the budget -- every hardware
        // thread but one.
        // And the Linux laptop's burst counts (#454: up to 3,751 held and
        // 5,900 in flight, answers of 1,000-1,568 nodes): its budget's
        // workers with every job `SLOW` times as long as here -- a slower
        // pool, not a bigger world, is what made its sets that large.
        // Chosen, not derived: the factor that brings this replay's worst
        // counts near the laptop's (6 reached 3,485 held and 3,770 in
        // flight; 10 is nearer its 5,900 in flight).
        const SLOW: f64 = 10.0;
        let models = [
            ("budget at 8 threads", ThreadBudget::for_cores(8).mesh, 1.0),
            ("before at 8 threads", 7, 1.0),
            (
                "budget at 12 threads",
                ThreadBudget::for_cores(12).mesh,
                1.0,
            ),
            ("before at 12 threads", 11, 1.0),
            (
                "budget at 8 threads, again",
                ThreadBudget::for_cores(8).mesh,
                1.0,
            ),
            (
                "the laptop's counts",
                ThreadBudget::for_cores(12).mesh,
                SLOW,
            ),
            // The slow machine the owner's rule is for (#454, 2026-11-29):
            // one mesh worker, every job ten times as long.
            ("one worker, every job x10", 1, 10.0),
        ];
        // Every this-many frames, the pass's verdicts are checked pair by
        // pair ([`can_unload_pairwise`]): on the replay's real sets, at the
        // laptop's counts too, without paying for the pairs on every frame.
        const ORACLE_EVERY: u32 = 10;
        // The main thread's node work a frame may take, in ms, on this
        // machine: a tenth of a 60 Hz frame. Chosen, not derived; printed
        // against, not asserted (a timing on a shared machine is not a
        // test -- the work's bound is, `the_held_pass_probes_each_loading_node_not_each_pair`).
        const BUDGET_MS: f64 = 1.7;

        /// What a node's job came to: its time on this thread, its links,
        /// and the bytes its mesh uploads (none when nothing is drawn).
        #[derive(Clone, Copy)]
        struct Job {
            ms: f64,
            links: visibility::NodeLinks,
            bytes: u64,
        }
        struct Answer {
            due: u32,
            /// The frame the search started on: what a node it first finds
            /// stale counts its swap lag from (#378 decision 1).
            frame: u32,
            center: ChunkCoord,
            /// What the search found no longer worth remembering, worked
            /// out with it ([`links_to_forget`]).
            forget: Vec<NodeKey>,
            selection: Selection,
            visible: NodeSet,
            sure: Sure,
        }
        /// The worst frame of everything counted.
        #[derive(Default)]
        struct Report {
            answers: u64,
            asked: Worst,
            stale: Worst,
            loading: Worst,
            answer_checks: Worst,
            answer_ms: Worst,
            meshes: Worst,
            uploads: Worst,
            upload_mb: Worst,
            held: Worst,
            in_flight: Worst,
            release_checks: Worst,
            release_ms: Worst,
            links: Worst,
            visible: Worst,
            resident: Worst,
            checks: u64,
            check_ms: f64,
            /// The frame's main-thread work on the nodes, all of it the
            /// replay times: an answer applied, the meshes taken, the
            /// held nodes' pass -- and which parts, in ms.
            frame_ms: Worst,
            frame_parts: (f64, f64, f64),
            /// The longest answer's parts, in ms: retain, the stale nodes,
            /// the swap-lag bookkeeping, the verdicts, letting go and what
            /// to load, the order.
            answer_parts: [f64; 6],
            /// Frames whose main-thread node work was over `BUDGET_MS`.
            over_budget: u32,
            /// The same frames' work as it was before #454's second half,
            /// timed beside it: the held pass and an answer's verdicts pair
            /// by pair ([`can_unload_pairwise`]), the walk round every held
            /// node ([`beside_held_walk`]), the `retain` over every link.
            before_held: Worst,
            before_verdicts: Worst,
            before_walk: Worst,
            before_retain: Worst,
            /// Every frame's `release_held` pass: when, held, in flight,
            /// indexed nodes probed, ms.
            releases: Vec<(f32, usize, usize, u64, f64)>,
            /// Every answer: when, the links before `retain`, stale nodes,
            /// loading nodes, and the answer's own work in ms (`retain`
            /// alone, then the whole).
            answer_list: Vec<(f32, usize, usize, usize, f64, f64)>,
        }

        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(&cubara_server::assets::load_structure_registry(), &registry)
            .with_ores(&cubara_server::assets::load_ore_registry(), &registry);
        let layer_of = |_: &str| 0u32;
        let world = crate::biomes::the_games_world();
        let cache = JobCache::default();
        let mut jobs: HashMap<NodeKey, Job> = HashMap::new();
        let flights = gate_flights(&world.worldgen().fresh());
        // Every flight once for each pool size.
        let runs = flights.iter().flat_map(|&(name, start, look, seconds)| {
            models.iter().map(move |&(model, pool_size, slow)| {
                (name, start, look, seconds, model, pool_size, slow)
            })
        });
        for (name, start, look, seconds, model, pool_size, slow) in runs {
            let flight = Flight {
                hour: None,
                start,
                look,
                speed: FLY_SPEED,
                seconds,
                fps: 60,
                every: 1.0,
                size: (1, 1),
                quality: crate::far_streaming::FarQuality::Off,
                far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
                far_trees: true,
                morph: true,
                transition: cubara_render::Transition::Morph,
                swap_fade: cubara_render::FADE,
                rings: crate::ring_schedule::Rings::GAME,
            };
            let mut links = Links::default();
            // The streamer's own sets, with its hasher; the links and what
            // is in flight with the standard one, as the game keeps them.
            let mut resident = NodeSet::default();
            let mut held = NodeSet::default();
            let mut visible = NodeSet::default();
            let mut selection = Selection::default();
            let mut sure = Sure::NOTHING;
            // Each node being meshed, and when its job is done (ms).
            let mut in_flight: HashMap<NodeKey, f64> = HashMap::new();
            let mut workers = vec![0.0f64; pool_size];
            // The swap lag as `NodeStreaming` keeps it, and the mesh work
            // the flight asked for.
            let mut swap_pending: HashMap<NodeKey, u64, FastHash> = HashMap::default();
            let mut lags: Vec<u64> = Vec::new();
            let (mut asked_ms, mut start_ms) = (0.0f64, 0.0f64);
            let mut answer: Option<Answer> = None;
            let (mut center, mut stale_links, mut since) = (None, false, 0u32);
            let mut report = Report::default();
            // One frame, `at` the flight's time or `None` while the start
            // loads (not counted). Returns whether anything is still to do.
            let mut frame = |f: u32, eye: [f32; 3], at: Option<f32>, report: &mut Report| -> bool {
                let now = f64::from(f) * FRAME_MS;
                let count = at.is_some();
                let t = at.unwrap_or(0.0);
                let here = ChunkCoord::from_world_pos(eye);
                since += 1;
                let searching = answer.is_some();
                if center != Some(here) || (stale_links && !searching && since >= 10) {
                    center = Some(here);
                    stale_links = false;
                    since = 0;
                    let began = Instant::now();
                    let desired: HashSet<NodeKey> = node::desired_nodes_3d(
                        here,
                        VERTICAL_LOD_SQUASH,
                        node::DEFAULT_RING_SCHEDULE,
                    )
                    .into_iter()
                    .collect();
                    let known = |n: NodeKey| links.get(&n).copied();
                    let sight = visibility::search(&[here], &desired, known, |_| false);
                    let forgot = Instant::now();
                    let forget = links_to_forget(&links, &desired);
                    // The `retain` the answer did on the main thread before.
                    let retain_was = forgot.elapsed().as_secs_f64() * 1000.0;
                    if count {
                        report.before_retain.offer(retain_was, t);
                    }
                    let took = began.elapsed().as_secs_f64() * 1000.0;
                    answer = Some(Answer {
                        due: f + ((took / FRAME_MS).ceil() as u32).max(1),
                        frame: f,
                        center: here,
                        forget,
                        selection: Selection::of(desired),
                        visible: sight.nodes,
                        sure: Sure::of(sight.from, sight.sure_within),
                    });
                }
                let mut asked = 0usize;
                let mut answer_total = 0.0f64;
                if answer.as_ref().is_some_and(|a| a.due <= f) {
                    let a = answer.take().expect("due");
                    // The answer's work in parts: the links it forgets, the
                    // stale nodes, the swap-lag bookkeeping, the verdicts,
                    // letting go and what to load, the order.
                    let mut parts = [0.0f64; 6];
                    let mut lap = Instant::now();
                    let mut split = |part: usize, lap: &mut Instant| {
                        parts[part] += lap.elapsed().as_secs_f64() * 1000.0;
                        *lap = Instant::now();
                    };
                    let links_before = links.len();
                    for n in &a.forget {
                        if !resident.contains(n) {
                            links.remove(n);
                        }
                    }
                    split(0, &mut lap);
                    visible = a.visible;
                    selection = a.selection;
                    sure = a.sure;
                    let resident_stale: Vec<NodeKey> = resident
                        .iter()
                        .copied()
                        .filter(|&n| !selection.contains(&n) || sure.hidden(n, &visible))
                        .collect();
                    let stale = &resident_stale;
                    split(1, &mut lap);
                    // `follow_visibility`'s swap-lag bookkeeping.
                    forget_visible_again(&mut swap_pending, &selection);
                    for &n in &resident_stale {
                        mark_stale(&mut swap_pending, n, &selection, u64::from(a.frame));
                    }
                    split(2, &mut lap);
                    let loading = loading_nodes(&visible, &resident);
                    let verdicts = can_unload_each(
                        &resident_stale,
                        &selection,
                        (&visible, sure),
                        &resident,
                        &loading,
                    );
                    let (leave, hold): (Vec<NodeKey>, Vec<NodeKey>) = {
                        let (l, h): (Vec<_>, Vec<_>) = resident_stale
                            .iter()
                            .zip(&verdicts.leave)
                            .partition(|&(_, &leave)| leave);
                        (
                            l.into_iter().map(|(&n, _)| n).collect(),
                            h.into_iter().map(|(&n, _)| n).collect(),
                        )
                    };
                    let mut replacing = NodeSet::default();
                    let mut tiling = Vec::new();
                    for &h in &hold {
                        tiling.clear();
                        selection.tiling(h, &mut tiling);
                        replacing.extend(
                            tiling
                                .iter()
                                .copied()
                                .filter(|&r| !sure.hidden(r, &visible)),
                        );
                    }
                    in_flight.retain(|n, _| visible.contains(n) || replacing.contains(n));
                    split(3, &mut lap);
                    let checks = verdicts.work.probes as u64;
                    // Every answer's verdicts against the pairs, and the pairs
                    // timed: what this part of the answer was before.
                    let pairs = Instant::now();
                    let rule: Vec<bool> = resident_stale
                        .iter()
                        .map(|&n| {
                            can_unload_pairwise(
                                n,
                                &selection,
                                (&visible, sure),
                                &resident,
                                &loading,
                            )
                        })
                        .collect();
                    if count {
                        report
                            .before_verdicts
                            .offer(pairs.elapsed().as_secs_f64() * 1000.0, t);
                    }
                    for ((&n, &ok), &rule) in resident_stale.iter().zip(&verdicts.leave).zip(&rule)
                    {
                        assert_eq!(ok, rule, "{name}: the pass and the pairs disagree on {n:?}");
                    }
                    // Not the game's work: the oracle is not timed.
                    lap = Instant::now();
                    for n in &leave {
                        resident.remove(n);
                        if let Some(lag) =
                            resolve_swap(&mut swap_pending, *n, &selection, u64::from(f))
                        {
                            lags.push(lag);
                        }
                    }
                    held = hold.into_iter().collect();
                    let to_load: Vec<NodeKey> = loading
                        .iter()
                        .copied()
                        .chain(replacing.iter().copied().filter(|n| !resident.contains(n)))
                        .filter(|n| !in_flight.contains_key(n))
                        .collect::<NodeSet>()
                        .into_iter()
                        .collect();
                    split(4, &mut lap);
                    // The order `follow_visibility` asks in (#451).
                    let to_load = request_order(to_load, &resident, &held, a.center);
                    split(5, &mut lap);
                    let walked = Instant::now();
                    std::hint::black_box(beside_held_walk(&held, a.center));
                    if count {
                        report
                            .before_walk
                            .offer(walked.elapsed().as_secs_f64() * 1000.0, t);
                    }
                    let answer_ms: f64 = parts.iter().sum();
                    let retain_ms = parts[0];
                    if count && answer_ms > report.answer_ms.value {
                        report.answer_parts = parts;
                    }
                    asked = to_load.len();
                    let snapshot = Arc::new(world.snapshot());
                    for (n, _) in to_load {
                        let job = *jobs.entry(n).or_insert_with(|| {
                            let began = Instant::now();
                            let built = build_node_shared(
                                &snapshot, &registry, &layer_of, n, blocks, &cache, true, None,
                            );
                            let ms = began.elapsed().as_secs_f64() * 1000.0;
                            let bytes = built.geometry.as_ref().map_or(0, |g| {
                                (g.mesh.vertices.len()
                                    * std::mem::size_of::<cubara_voxel::Vertex>()
                                    + g.mesh.indices.len() * 4)
                                    as u64
                            });
                            Job {
                                ms,
                                links: built.links,
                                bytes,
                            }
                        });
                        let w = (0..pool_size)
                            .min_by(|&x, &y| workers[x].total_cmp(&workers[y]))
                            .unwrap_or(0);
                        workers[w] = workers[w].max(now) + job.ms * slow;
                        in_flight.insert(n, workers[w]);
                        if count {
                            asked_ms += job.ms;
                        } else {
                            start_ms += job.ms;
                        }
                    }
                    answer_total = answer_ms;
                    if count {
                        report.answers += 1;
                        report.stale.offer(stale.len() as f64, t);
                        report.loading.offer(loading.len() as f64, t);
                        report.answer_checks.offer(checks as f64, t);
                        report.answer_ms.offer(answer_ms, t);
                        report.answer_list.push((
                            t,
                            links_before,
                            stale.len(),
                            loading.len(),
                            retain_ms,
                            answer_ms,
                        ));
                        report.checks += checks;
                        report.check_ms += answer_ms;
                    }
                }
                // The meshes done by now, in the order `sort_batch` takes them.
                let mut done: Vec<NodeKey> = in_flight
                    .iter()
                    .filter(|&(_, &at)| at <= now)
                    .map(|(&n, _)| n)
                    .collect();
                done.sort();
                let (mut uploads, mut bytes) = (0u64, 0u64);
                // Timed from here: `poll`'s own work is the meshes it hands
                // over, not finding them among those in flight as this
                // model must.
                let began = Instant::now();
                for n in &done {
                    in_flight.remove(n);
                    let job = jobs[n];
                    if links.get(n) != Some(&job.links) {
                        links.insert(*n, job.links);
                        stale_links = true;
                    }
                    if !selection.contains(n) || sure.hidden(*n, &visible) {
                        continue;
                    }
                    resident.insert(*n);
                    if job.bytes > 0 {
                        uploads += 1;
                        bytes += job.bytes;
                    }
                }
                let intake_ms = began.elapsed().as_secs_f64() * 1000.0;
                let (mut release_checks, mut release_ms) = (0u64, 0.0f64);
                let (held_now, flying) = (held.len(), in_flight.len());
                if !held.is_empty() {
                    let began = Instant::now();
                    let loading: Vec<NodeKey> = in_flight.keys().copied().collect();
                    let held_now: Vec<NodeKey> = held.iter().copied().collect();
                    let verdicts = can_unload_each(
                        &held_now,
                        &selection,
                        (&visible, sure),
                        &resident,
                        &loading,
                    );
                    let ready: Vec<NodeKey> = held_now
                        .iter()
                        .zip(&verdicts.leave)
                        .filter_map(|(&n, &leave)| leave.then_some(n))
                        .collect();
                    release_ms = began.elapsed().as_secs_f64() * 1000.0;
                    release_checks = verdicts.work.probes as u64;
                    if f.is_multiple_of(ORACLE_EVERY) {
                        let pairs = Instant::now();
                        let rule: Vec<bool> = held_now
                            .iter()
                            .map(|&n| {
                                can_unload_pairwise(
                                    n,
                                    &selection,
                                    (&visible, sure),
                                    &resident,
                                    &loading,
                                )
                            })
                            .collect();
                        if count {
                            report
                                .before_held
                                .offer(pairs.elapsed().as_secs_f64() * 1000.0, t);
                        }
                        for ((&n, &ok), &rule) in held_now.iter().zip(&verdicts.leave).zip(&rule) {
                            assert_eq!(
                                ok, rule,
                                "{name}: the pass and the pairs disagree on {n:?}"
                            );
                        }
                    }
                    for n in &ready {
                        held.remove(n);
                        resident.remove(n);
                        if let Some(lag) =
                            resolve_swap(&mut swap_pending, *n, &selection, u64::from(f))
                        {
                            lags.push(lag);
                        }
                    }
                }
                if count {
                    let work = answer_total + intake_ms + release_ms;
                    if work > report.frame_ms.value {
                        report.frame_parts = (answer_total, intake_ms, release_ms);
                    }
                    report.frame_ms.offer(work, t);
                    report.over_budget += u32::from(work > BUDGET_MS);
                    report.asked.offer(asked as f64, t);
                    report.meshes.offer(done.len() as f64, t);
                    report.uploads.offer(uploads as f64, t);
                    report.upload_mb.offer(bytes as f64 / (1024.0 * 1024.0), t);
                    report.held.offer(held_now as f64, t);
                    report.in_flight.offer(flying as f64, t);
                    report.release_checks.offer(release_checks as f64, t);
                    report.release_ms.offer(release_ms, t);
                    report.links.offer(links.len() as f64, t);
                    report.visible.offer(visible.len() as f64, t);
                    report.resident.offer(resident.len() as f64, t);
                    report.checks += release_checks;
                    report.check_ms += release_ms;
                    if held_now > 0 {
                        report
                            .releases
                            .push((t, held_now, flying, release_checks, release_ms));
                    }
                }
                answer.is_some() || stale_links || !in_flight.is_empty() || !held.is_empty()
            };
            // The start, loaded completely, as `--bench flight` does.
            let at = eye_at(&flight, 0.0);
            let mut f = 0u32;
            let mut ignored = Report::default();
            while frame(f, at, None, &mut ignored) {
                f += 1;
                assert!(f < 100_000, "{name}: the start never loaded");
            }
            let loaded = f;
            for k in 1..=(seconds * 60.0) as u32 {
                let eye = eye_at(&flight, k as f32 / 60.0);
                frame(loaded + k, eye, Some(k as f32 / 60.0), &mut report);
            }
            let r = &report;
            let lag = crate::flight::SwapLagStats::of(&lags, 60.0, FLY_SPEED);
            println!(
                "SWAP LAG {name}, {model} ({pool_size} mesh workers): n {}, p50/p90/p99/max \
                 {:.0}/{:.0}/{:.0}/{:.0} ms, {} still open at the end; mesh work asked {:.0} ms, \
                 {:.0} ms per second of flight; the start {start_ms:.0} ms of mesh work, {loaded} \
                 frames to load",
                lag.count,
                lag.p50_ms,
                lag.p90_ms,
                lag.p99_ms,
                lag.max_ms,
                swap_pending.len(),
                asked_ms,
                asked_ms / f64::from(seconds),
            );
            // Seconds of the flight replayed: `t` counts from the start.
            let mb = r.upload_mb;
            let (a_ms, m_ms, h_ms) = r.frame_parts;
            println!(
                "BEFORE {name}, {model}: the same work as it was, timed beside it -- the held \
                 pass pair by pair {:.2} ms (t {:.2} s, every {ORACLE_EVERY}th frame), an \
                 answer's verdicts pair by pair {:.2} ms (t {:.2} s), the walk round every held \
                 node {:.2} ms (t {:.2} s), the retain over every link {:.2} ms (t {:.2} s)",
                r.before_held.value,
                r.before_held.t,
                r.before_verdicts.value,
                r.before_verdicts.t,
                r.before_walk.value,
                r.before_walk.t,
                r.before_retain.value,
                r.before_retain.t,
            );
            println!(
                "MAIN THREAD {name}, {model}: the worst frame's node work {:.2} ms (t {:.2} s) = \
                 answer {a_ms:.2} + meshes taken {m_ms:.2} + held {h_ms:.2}; {} frames over \
                 {BUDGET_MS} ms; the longest answer's parts: forget {:.2}, stale {:.2}, swap \
                 lags {:.2}, verdicts {:.2}, letting go {:.2}, order {:.2} ms",
                r.frame_ms.value,
                r.frame_ms.t,
                r.over_budget,
                r.answer_parts[0],
                r.answer_parts[1],
                r.answer_parts[2],
                r.answer_parts[3],
                r.answer_parts[4],
                r.answer_parts[5],
            );
            println!(
                "NODES {name}, {model} ({seconds} s, {} answers): per frame, worst: nodes asked {}, stale \
                 {}, loading {}; can_unload in an answer {} indexed nodes probed, its answer {:.2} ms \
                 (t {:.2} s); meshes taken {}, uploads {} nodes {:.1} MB (t {:.2} s); held {}, in \
                 flight {}, release_held {} probed, {:.2} ms (t {:.2} s); links {}, \
                 visible {}, resident {}; {:.1} ns a probe over the flight",
                r.answers,
                r.asked,
                r.stale,
                r.loading,
                r.answer_checks,
                r.answer_ms.value,
                r.answer_ms.t,
                r.meshes,
                r.uploads,
                mb.value,
                mb.t,
                r.held,
                r.in_flight,
                r.release_checks,
                r.release_ms.value,
                r.release_ms.t,
                r.links,
                r.visible,
                r.resident,
                r.check_ms * 1e6 / r.checks.max(1) as f64,
            );
            let mut answers = r.answer_list.clone();
            answers.sort_by(|a, b| b.5.total_cmp(&a.5));
            println!(
                "  {name} answers, the longest: {}",
                answers
                    .iter()
                    .take(3)
                    .map(|(t, l, s, n, retain, ms)| format!(
                        "t {t:.2} s {ms:.2} ms ({l} links, forget {retain:.2} ms; {s} stale, {n} \
                         loading)"
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let mut releases = r.releases.clone();
            releases.sort_by(|a, b| b.4.total_cmp(&a.4));
            let over = |ms: f64| releases.iter().filter(|r| r.4 > ms).count();
            println!(
                "  {name} release_held: {} frames ran it; over 1/2/4/8 ms: {}/{}/{}/{}; the \
                 longest: {}",
                releases.len(),
                over(1.0),
                over(2.0),
                over(4.0),
                over(8.0),
                releases
                    .iter()
                    .take(5)
                    .map(|(t, h, n, c, ms)| format!(
                        "t {t:.2} s {ms:.2} ms ({h} held x {n} in flight, {c} probed)"
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }

    /// the last block of a chunk, broken, leaves the screen. The way the
    /// game does it: the edit, `invalidate`, the mesh of the pool, the
    /// window's renderer. Needs a GPU.
    #[test]
    fn the_last_block_of_a_chunk_leaves_the_screen() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        let mut world = crate::biomes::the_games_world();
        // In the air: a chunk with nothing in it but what is put there.
        let y = (world.surface_height(8, 8).div_euclid(16) + 4) * 16 + 8;
        let camera = cubara_render::CameraPose {
            eye: glam::DVec3::new(8.5, f64::from(y) + 5.0, 8.5),
            look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
        };
        let Some((mut renderer, _assets)) =
            Renderer::offscreen_of_the_game(64, 48, camera, cubara_render::ArenaCapacity::FLOOR)
        else {
            cubara_render::headless::skip_or_require_gpu(
                "the_last_block_of_a_chunk_leaves_the_screen",
            );
            return;
        };
        let draw = |renderer: &mut Renderer| {
            renderer.render(
                camera,
                None,
                None,
                &[],
                cubara_render::Hud {
                    hotbar: None,
                    panel: None,
                    health: None,
                    breath: None,
                    crosshair: false,
                    menu: None,
                },
                0.0,
            );
            renderer.read_frame().expect("an offscreen frame").pixels
        };
        let mut s = real_streaming();
        let chunk = ChunkCoord::from_block(8, y, 8);
        s.selection = Selection::of([NodeKey::containing(chunk, 0)]);
        let sky = draw(&mut renderer);
        let mut change = |s: &mut NodeStreaming, renderer: &mut Renderer, block| {
            world.set_block(8, y, 8, block);
            s.invalidate(&world, &[chunk]);
            let mut built = Vec::new();
            for _ in 0..4_000 {
                built.extend(s.mesh_pool.poll());
                if !built.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(built.len(), 1, "the pool meshed the chunk");
            let meshed = s.take_meshes(built);
            s.upload(renderer, Vec::new(), meshed);
        };
        let stone = s.blocks.stone;
        change(&mut s, &mut renderer, stone);
        let placed = draw(&mut renderer);
        change(&mut s, &mut renderer, cubara_voxel::BlockId::AIR);
        let mut broken = draw(&mut renderer);
        // Not a frame too early either.
        for _ in 0..30 {
            broken = draw(&mut renderer);
        }
        assert_ne!(placed, sky, "a block placed is not drawn");
        assert_eq!(broken, sky, "a block broken is still on screen");
    }

    /// An edit names every chunk its light reaches (`docs/LIGHT.md` §5.5),
    /// and most of those are neither drawn nor selected: no mesh is asked
    /// for such a chunk, which would be thrown away when it came, and one
    /// in flight for it from before the edit is forgotten. A chunk that is
    /// selected, or drawn, is asked for as ever.
    #[test]
    fn a_change_to_a_chunk_nobody_draws_asks_for_no_mesh() {
        let mut s = real_streaming();
        let world = crate::biomes::the_games_world();
        let changed = ChunkCoord::new(5, 4, -2);
        let there = NodeKey::containing(changed, 0);
        s.invalidate(&world, &[changed]);
        assert!(!s.mesh_pool.is_in_flight(there), "a mesh nobody would take");

        // Asked for before the edit, by a selection that has moved on since.
        let before = Arc::new(world.snapshot());
        s.mesh_pool
            .request_all(&before, &s.registry, &s.layer_of, [(there, None)], s.blocks);
        assert!(s.mesh_pool.is_in_flight(there));
        s.invalidate(&world, &[changed]);
        assert!(
            !s.mesh_pool.is_in_flight(there),
            "the mesh of before the edit"
        );

        s.selection = Selection::of([there]);
        s.invalidate(&world, &[changed]);
        assert!(s.mesh_pool.is_in_flight(there), "a selected chunk");

        s.mesh_pool.cancel([there]);
        s.selection = Selection::of(std::iter::empty());
        s.resident.insert(there);
        s.invalidate(&world, &[changed]);
        assert!(s.mesh_pool.is_in_flight(there), "a drawn chunk");
    }

    /// a block changed in a chunk that is drawn and not in sight just
    /// then -- a friend builds behind a hill -- is in the picture once the
    /// chunk is in sight.
    #[test]
    fn a_change_out_of_sight_is_drawn_once_in_sight() {
        let mut s = real_streaming();
        let world = crate::biomes::the_games_world();
        let center = ChunkCoord::new(3, 4, -2);
        let selected = selection_round(center);
        let here = NodeKey::containing(center, 0);
        let changed = ChunkCoord::new(5, 4, -2);
        let there = NodeKey::containing(changed, 0);
        s.resident.extend(selected.iter().copied());
        // The change, and in the same frame the answer of a search that did
        // not reach the chunk and is not sure of it: it stays drawn.
        s.invalidate(&world, &[changed]);
        assert!(s.mesh_pool.is_in_flight(there), "asked for");
        s.take_answer(answer_of(&s, center, selected.iter().copied(), [here]));
        assert!(s.resident.contains(&there), "still drawn, as it was");
        let kept = s.mesh_pool.is_in_flight(there);
        // And then it is seen.
        let answered = s.take_answer(answer_of(
            &s,
            center,
            selected.iter().copied(),
            [here, there],
        ));
        let asked = answered.load.iter().any(|&(n, _)| n == there);
        assert!(kept || asked, "the change is never drawn");
    }
}
