//! **A detail swap dissolves** (issue #492, the A/B against the morph and
//! the slide): the old and the new level are both drawn for [`DITHER_FADE`]
//! and every pixel shows one of them, picked by an ordered-dither mask.
//! Nothing moves and nothing jumps; the change dissolves.
//!
//! **The mask.** A node has a cover `[shown, hidden]`, both 0 to 1, and a
//! pixel has a threshold ([`threshold`]: an 8 x 8 Bayer matrix, 64 levels,
//! on the framebuffer's pixels). The node is *picked* at the pixels with
//! `hidden <= threshold < shown` ([`picked`]): everywhere at [`FULL`]. A
//! node coming in raises `shown` from 0 to 1; a node going out raises
//! `hidden` from 0 to 1. One threshold, two comparisons: where the incoming
//! node's `shown` is the outgoing node's `hidden` -- they began on one
//! frame -- every pixel picks exactly one of the two.
//!
//! **One swap, one clock** (issue #492, part two). The nodes that change
//! places over one piece of ground -- a coarse node and all that lies over
//! it -- are a **group**, and a group changes as one:
//!
//! - a node that arrives in the place of drawn ones is **staged**: uploaded
//!   and not drawn ([`HIDDEN`]), while what it replaces is drawn as before;
//! - once every drawn node of the group may leave, the group **commits**:
//!   on one frame all its staged nodes begin to come in and all its leaving
//!   ones to go out, and they finish on one frame too;
//! - whatever changes meanwhile waits for that end.
//!
//! So on every frame, at every pixel, one group shows its old nodes or its
//! new ones, whole and never both or neither. Each of the two is a set the
//! streaming could have drawn by itself: it covers the ground, and its steps
//! are sealed (§9.20). So the mask never opens a hole, however late a mesh
//! is, and a skyline dissolves like the rest: a pixel shows the sky only
//! where one of the two levels has sky.
//!
//! Before this each node had its own clock. The first children of a swap
//! were then drawn in and over their parent for as long as the last one took
//! to arrive -- seconds, along a canyon -- and every dissolving node had to
//! be drawn a second time behind everything, because a pixel could pick
//! neither level. That second drawing is also what changed the skylines on
//! one frame.
//!
//! **A dissolve is a pure function of the steps it was handed**
//! ([`Dissolves::advance`]): no clock is read here
//! (`Renderer::advance_fades`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use crate::arena::NodeId;

/// How a detail swap is shown (issue #492).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transition {
    /// The distance morph and the slide (issues #436, #438, #380): the
    /// game's until 2026-12-24, kept behind `--transition morph`.
    Morph,
    /// The dithered cross-fade of this module; every level at its own
    /// heights. **The game's**: no block shifts and none jumps.
    #[default]
    Dither,
}

impl Transition {
    /// How long the game takes over a swap shown this way.
    pub const fn fade(self) -> Duration {
        match self {
            Self::Morph => crate::fade::FADE,
            Self::Dither => DITHER_FADE,
        }
    }
}

/// How long a detail swap dissolves (issue #492: "about 400 ms").
pub const DITHER_FADE: Duration = Duration::from_millis(400);

/// A node drawn everywhere: not dissolving.
pub const FULL: [f32; 2] = [1.0, 0.0];

/// A node drawn nowhere: staged, waiting for the rest of its swap.
pub const HIDDEN: [f32; 2] = [0.0, 0.0];

/// How many times as deep the late covers are drawn while swaps dissolve
/// (`scene.rs`): the far end of their viewport's depth range, whose near end
/// is 0. They then show against the sky alone. Depth is
/// reversed (`render::reverse_z`): about `NEAR_PLANE / distance`, 0 at the
/// far plane. Land 100 km off is at 1e-6; a fragment pushed back from the
/// near plane itself is at 2^-20, under that. A power of two, so the order
/// of the pushed fragments among themselves is kept exactly.
pub const PUSH_BACK: f32 = 1.0 / 1_048_576.0;

/// The 8 x 8 Bayer matrix at pixel `(x, y)`: 0 to 63, each once in every
/// 8 x 8 tile, and spread so that any run of them is as even over the tile
/// as 64 pixels can be. Bit-reversed interleaving of `x ^ y` and `y`;
/// `dither.wgsl`'s `bayer` is this line for line.
pub fn bayer(x: u32, y: u32) -> u32 {
    let q = x ^ y;
    ((q & 1) << 5)
        | ((y & 1) << 4)
        | ((q & 2) << 2)
        | ((y & 2) << 1)
        | ((q & 4) >> 1)
        | ((y & 4) >> 2)
}

/// The dither threshold of pixel `(x, y)`: strictly between 0 and 1, so a
/// cover of [`FULL`] picks every pixel and a `shown` of 0 none.
pub fn threshold(x: u32, y: u32) -> f32 {
    (bayer(x, y) as f32 + 0.5) / 64.0
}

/// Whether a node with `cover` is picked at a pixel with `threshold`.
pub fn picked(cover: [f32; 2], threshold: f32) -> bool {
    cover[1] <= threshold && threshold < cover[0]
}

/// The highest level a node's ancestors are looked for at. Above every ring
/// schedule's last level (3 today), and small: it is a few lookups a node.
const TOP_LEVEL: u32 = 7;

/// Every coarser node that covers `id`'s ground, nearest level first.
fn ancestors(id: NodeId) -> impl Iterator<Item = NodeId> {
    (id.level + 1..=TOP_LEVEL).map(move |level| {
        let by = level - id.level;
        NodeId {
            level,
            pos: id.pos.map(|p| p >> by),
        }
    })
}

/// Where one node of a swap is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Uploaded, and not drawn yet.
    Staged,
    /// Coming in, for so long.
    In(Duration),
    /// Drawn everywhere, and asked to leave: it waits for its group.
    Waits,
    /// Going out, for so long.
    Out(Duration),
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    phase: Phase,
    /// Its Remove has not come, or it was handed over again since.
    wanted: bool,
}

/// Every swap that is dissolving or waiting to, in `NodeId` order, and which
/// nodes the arena holds -- what says whether a swap is complete. A node
/// that is drawn everywhere and stays has no entry.
#[derive(Debug, Default)]
pub(crate) struct Dissolves {
    entries: BTreeMap<NodeId, Entry>,
    /// Every node placed and not gone. Looked up, never iterated.
    resident: HashSet<NodeId>,
    /// How many resident nodes lie under each coarser one.
    under: HashMap<NodeId, u32>,
    /// Trees to put in at the next step ([`stand_all`](Self::stand_all)).
    trees: Vec<NodeId>,
    /// Something came, left or finished: a group may be complete now.
    changed: bool,
}

/// What one [`Dissolves::advance`] changed, in the lists it is handed.
pub(crate) struct Changed<'a> {
    pub covers: &'a mut Vec<(NodeId, [f32; 2])>,
    pub trees_in: &'a mut Vec<NodeId>,
    pub gone: &'a mut Vec<NodeId>,
}

impl Dissolves {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.trees.is_empty()
    }

    /// Nodes asked to leave and still held.
    pub fn leaving_count(&self) -> usize {
        self.entries.values().filter(|e| !e.wanted).count()
    }

    pub fn leaving(&self, id: NodeId) -> bool {
        self.entries.get(&id).is_some_and(|e| !e.wanted)
    }

    /// Where `id` shows now, of dissolves that take `fade`.
    pub fn cover_of(&self, id: NodeId, fade: Duration) -> [f32; 2] {
        let along = |t: Duration| {
            if t >= fade {
                1.0
            } else {
                (t.as_secs_f64() / fade.as_secs_f64()) as f32
            }
        };
        match self.entries.get(&id).map(|e| e.phase) {
            None | Some(Phase::Waits) => FULL,
            Some(Phase::Staged) => HIDDEN,
            Some(Phase::In(t)) => [along(t), 0.0],
            Some(Phase::Out(t)) => [1.0, along(t)],
        }
    }

    /// Whether `id`'s trees are in the tree arena: not while it is staged.
    /// From the frame its swap commits they are drawn with its cover.
    pub fn trees_drawn(&self, id: NodeId) -> bool {
        self.entries
            .get(&id)
            .is_none_or(|e| e.phase != Phase::Staged)
    }

    fn hold(&mut self, id: NodeId) {
        if self.resident.insert(id) {
            for a in ancestors(id) {
                *self.under.entry(a).or_insert(0) += 1;
            }
        }
        self.changed = true;
    }

    /// `id` is gone from the arena.
    pub fn forget(&mut self, id: NodeId) {
        self.entries.remove(&id);
        if self.resident.remove(&id) {
            for a in ancestors(id) {
                if let Some(n) = self.under.get_mut(&a) {
                    *n -= 1;
                    if *n == 0 {
                        self.under.remove(&a);
                    }
                }
            }
        }
        self.changed = true;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// `id` was placed; `stage`: it is new and replaces drawn nodes. A node
    /// already in a swap goes on as it was, wanted again: one going out goes
    /// out, and is then staged to come back.
    pub fn arrive(&mut self, id: NodeId, stage: bool) {
        self.hold(id);
        match self.entries.get_mut(&id) {
            Some(e) if e.phase == Phase::Waits => {
                self.entries.remove(&id);
            }
            Some(e) => e.wanted = true,
            None if stage => {
                self.entries.insert(
                    id,
                    Entry {
                        phase: Phase::Staged,
                        wanted: true,
                    },
                );
            }
            None => {}
        }
    }

    /// `id`'s Remove is ready, and something replaces it. Returns true when
    /// it can go now: it was staged, so nobody saw it.
    pub fn leave(&mut self, id: NodeId) -> bool {
        self.changed = true;
        let e = self.entries.entry(id).or_insert(Entry {
            phase: Phase::Waits,
            wanted: true,
        });
        e.wanted = false;
        if e.phase == Phase::Staged {
            self.forget(id);
            return true;
        }
        false
    }

    /// Every node staged or coming in is drawn everywhere now (a full
    /// arena, which lets the nodes under them go at once), and which they
    /// are. Their trees go in at the next step.
    pub fn stand_all(&mut self) -> Vec<NodeId> {
        let mut moved = Vec::new();
        for (&id, e) in self.entries.iter_mut() {
            if matches!(e.phase, Phase::Staged | Phase::In(_)) {
                e.phase = Phase::Waits;
                moved.push(id);
            }
        }
        self.entries
            .retain(|_, e| !(e.phase == Phase::Waits && e.wanted));
        self.trees.extend(&moved);
        self.changed = true;
        moved
    }

    /// Begin the dissolve of every group that is complete.
    fn commit(&mut self, trees_in: &mut Vec<NodeId>) {
        // A group is named by the coarsest resident node over it.
        let mut groups: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for &id in self.entries.keys() {
            let over = ancestors(id).filter(|a| self.resident.contains(a)).last();
            groups.entry(over.unwrap_or(id)).or_default().push(id);
        }
        let mut below: HashMap<NodeId, u32> = HashMap::new();
        for group in groups.values() {
            let phase = |id: &NodeId| self.entries[id].phase;
            if group
                .iter()
                .any(|id| matches!(phase(id), Phase::In(_) | Phase::Out(_)))
            {
                continue;
            }
            // Every node over or under a staged one has to be waiting to
            // leave: one that is not has no entry, or is staged itself.
            below.clear();
            for a in group.iter().flat_map(|&id| ancestors(id)) {
                *below.entry(a).or_insert(0) += 1;
            }
            let complete = group
                .iter()
                .filter(|id| phase(id) == Phase::Staged)
                .all(|&id| {
                    let free = |n: &u32| *n == below.get(&id).copied().unwrap_or(0);
                    self.under.get(&id).is_none_or(free)
                        && ancestors(id)
                            .filter(|a| self.resident.contains(a))
                            .all(|a| {
                                self.entries
                                    .get(&a)
                                    .is_some_and(|e| e.phase == Phase::Waits)
                            })
                });
            if !complete {
                continue;
            }
            for id in group {
                let e = self.entries.get_mut(id).expect("a node of the group");
                e.phase = match e.phase {
                    Phase::Staged => {
                        trees_in.push(*id);
                        Phase::In(Duration::ZERO)
                    }
                    _ => Phase::Out(Duration::ZERO),
                };
            }
        }
    }

    /// Commit what is complete, then move every dissolve on by `step`.
    /// `resend`: say every cover again, changed or not.
    pub fn advance(&mut self, step: Duration, fade: Duration, resend: bool, out: Changed<'_>) {
        out.trees_in.append(&mut self.trees);
        if std::mem::take(&mut self.changed) {
            self.commit(out.trees_in);
        }
        let mut done = Vec::new();
        for (&id, e) in self.entries.iter_mut() {
            match &mut e.phase {
                Phase::In(t) | Phase::Out(t) => {
                    *t += step;
                    if *t >= fade {
                        done.push(id);
                    }
                }
                _ if resend => {}
                _ => continue,
            }
            out.covers.push((id, HIDDEN));
        }
        for id in done {
            self.changed = true;
            let e = self.entries.get_mut(&id).expect("a node just stepped");
            match (e.phase, e.wanted) {
                (Phase::In(_), true) => {
                    self.entries.remove(&id);
                }
                (Phase::In(_), false) => e.phase = Phase::Waits,
                (_, true) => e.phase = Phase::Staged,
                (_, false) => {
                    self.forget(id);
                    out.gone.push(id);
                }
            }
        }
        for (id, cover) in out.covers.iter_mut() {
            *cover = self.cover_of(*id, fade);
        }
        // In order, as `entries` was gone through.
        out.covers
            .retain(|(id, _)| out.gone.binary_search(id).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pixel of a tile, as thresholds.
    fn tile() -> Vec<f32> {
        (0..8)
            .flat_map(|y| (0..8).map(move |x| threshold(x, y)))
            .collect()
    }

    #[test]
    fn the_matrix_holds_every_level_once_and_repeats_every_eight_pixels() {
        let mut seen = [0u32; 64];
        for y in 0..8 {
            for x in 0..8 {
                seen[bayer(x, y) as usize] += 1;
                assert_eq!(bayer(x + 8, y), bayer(x, y) & 63);
                assert_eq!(bayer(x, y + 8), bayer(x, y) & 63);
            }
        }
        assert_eq!(seen, [1; 64], "a level is missing or doubled");
        // Half-way, a checkerboard: the finest pattern there is.
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(picked([0.5, 0.0], threshold(x, y)), (x + y) % 2 == 0);
            }
        }
    }

    /// **The masks are complementary**: a node coming in and the node it
    /// replaces going out, begun on one frame, between them pick every
    /// pixel exactly once, at every fade value -- and the share of the
    /// incoming one is the fade value, to a level of the matrix.
    #[test]
    fn a_node_coming_in_and_the_one_going_out_pick_every_pixel_exactly_once() {
        for step in 0..=1000 {
            let f = step as f32 / 1000.0;
            let (incoming, outgoing) = ([f, 0.0], [1.0, f]);
            let mut new = 0;
            for t in tile() {
                let (a, b) = (picked(incoming, t), picked(outgoing, t));
                assert!(a != b, "fade {f}, threshold {t}: picked by {a} and {b}");
                new += usize::from(a);
            }
            assert!(
                (new as f32 / 64.0 - f).abs() <= 0.5 / 64.0 + 1e-6,
                "fade {f}: {new} of 64 pixels show the new level"
            );
        }
        assert!(tile().iter().all(|&t| picked(FULL, t)));
        assert!(tile().iter().all(|&t| !picked([0.0, 0.0], t)));
        assert!(tile().iter().all(|&t| !picked([1.0, 1.0], t)));
    }

    /// The pushed-back depth is behind land at any distance the frame draws
    /// and keeps the order of what it pushes.
    #[test]
    fn a_pushed_fragment_is_behind_all_land_and_in_front_of_the_sky() {
        // Reversed depth of a point `d` blocks off, for the renderer's
        // planes (0.1 and 1e7): near / d, less a hair.
        let depth = |d: f32| 0.1 / d - 1.0e-8;
        let nearest_pushed = depth(0.1) * PUSH_BACK;
        assert!(
            nearest_pushed < depth(100_000.0),
            "a pushed fragment hides land 100 km off"
        );
        let far_pushed = depth(2_000.0) * PUSH_BACK;
        assert!(far_pushed > 0.0, "a pushed fragment is behind the sky");
        assert!(depth(50.0) * PUSH_BACK > depth(51.0) * PUSH_BACK);
        // A power of two: the scaling is exact.
        assert_eq!(PUSH_BACK.to_bits() & 0x007f_ffff, 0);
    }

    /// `dither.wgsl` is this module's twin.
    #[test]
    fn the_shader_reads_the_same_matrix_and_cover() {
        let wgsl = include_str!("shaders/dither.wgsl");
        for line in [
            "let q = x ^ y;",
            "return ((q & 1u) << 5u) | ((y & 1u) << 4u) | ((q & 2u) << 2u) | ((y & 2u) << 1u) | ((q & 4u) >> 1u) | ((y & 4u) >> 2u);",
            "let threshold = (f32(bayer(px.x & 7u, px.y & 7u)) + 0.5) / 64.0;",
            "return cover.y <= threshold && threshold < cover.x;",
        ] {
            assert!(wgsl.contains(line), "dither.wgsl lost: {line}");
        }
    }
}
