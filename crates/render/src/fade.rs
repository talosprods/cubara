//! **A detail swap slides** (issue #380, R6): when the streaming replaces
//! drawn nodes by others over the same ground -- finer ones on the way in,
//! coarser ones on the way out -- the two are drawn together for [`FADE`]
//! instead of trading places on one frame.
//!
//! - **The incoming nodes rise.** A node that replaces drawn nodes arrives
//!   its swap's `delta` below its place (`MeshedNode::rise`) and rises to it
//!   over the first half.
//! - **The outgoing nodes hold, then sink.** A node whose Remove is ready
//!   (`crate::Leaving::sink`) stays at full height for the first half -- its
//!   replacements arrived no later than that, so they finish rising under it
//!   -- and sinks by its `delta` over the second, and only then leaves.
//!
//! What is seen is the higher of the two surfaces, moving from old to new:
//! a height step of up to `delta` slides; only what differs by more pops.
//! The distance morph (`docs/PHASE3_ARCHITECTURE.md` §9.6) already makes a
//! swap that happens where it should move nothing; this is for the swaps
//! that do not -- a late one (the swap lag of a slow machine, a fast
//! camera), and ground the morph does not move.
//!
//! **A node below its place loses every depth tie** (#380 amendment H). The
//! streaming slides every swap, on time or not, and an on-time one trades
//! two copies of one surface: drawn together with one of them lifted, their
//! tops part but their walls lie in one plane, textures a lift apart, and
//! two meshes interpolate one plane's depth only up to rounding -- a flicker
//! the swap at once never showed. `mesh.wgsl` draws a lifted node's depth
//! a little farther back (`node_lifted`, `LIFTED_DEPTH_SCALE`), and some
//! node over every column stands at its place at every instant (decision
//! 5, [`HOLD_BIAS`] 0), so a lifted node shows only where it stands above
//! that cover: still the higher of the two surfaces, never a tie.
//!
//! **One node's slide is a pure function of its own times**
//! ([`lift`], decision 4): how long since it began to rise and from where,
//! and how long since its Remove became ready and by how much it sinks. The
//! renderer hands every frame's step in (`Renderer::advance_fades`); nothing
//! here reads a clock.
//!
//! **Overlaps resolve to a defined state** (decision 5, amendment B):
//!
//! - a node asked to leave while it is still rising keeps rising through its
//!   hold and sinks from full height -- never frozen part-way;
//! - a leaving node whose id is handed over again (it is wanted back) rises
//!   from wherever it is, over one half;
//! - an Insert for a node already drawn and not sliding is an edit and
//!   stands at once (decision 3);
//! - a Remove with no `sink` (nothing replaces the node, or the arena has no
//!   room) applies at once.
//!
//! **No node holds below full height** ([`HOLD_BIAS`] is 0; the lead's
//! amendment of 2026-12-01 to decision 2). A held node is the cover over
//! ground whose replacements are still rising under it, and a cover a
//! hundredth of a block low leaves a slit that high at every seam it shares
//! with a node that is not sliding, through which a grazing ray reaches into
//! the neighbour's solid ground and out to the sky
//! (`a_held_node_below_full_height_opens_a_slit_at_its_seam`). At 0 the
//! cover is always exactly where the node is drawn when nothing slides, so
//! no seam moves; the price is that a replacement which has finished rising
//! is coplanar with the held node until the hold ends -- the coexistence the
//! streaming had before this (a swap's first children drawn with their held
//! parent until the last arrived), 125 ms later and never longer.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::arena::NodeId;
use crate::dissolve::{Changed, Dissolves, Transition};

/// How long a detail swap takes, both halves (decision 1: "about 250 ms of
/// wall time"). The game's; `Renderer::set_swap_fade` sets another (zero:
/// every swap at once, as before R6).
pub const FADE: Duration = Duration::from_millis(250);

/// How far below full height a leaving node holds, in blocks. **0**: the
/// lead's amendment of 2026-12-01 to #380 decision 2 (whose 0.01 opened a
/// see-through slit at every seam a held node shares with a node that is
/// not sliding; this module's doc, and `docs/PHASE3_ARCHITECTURE.md`
/// §9.17). One constant so the issue's value is one line away.
pub const HOLD_BIAS: f32 = 0.0;

/// A node is never lowered this far, in blocks (exclusive). `mesh.wgsl` and
/// `trees.wgsl` find the morph's slab from a node's origin
/// (`docs/PHASE3_ARCHITECTURE.md` §9.6.3), and a sliding node's origin is
/// lowered by its lift: they recover the floor by rounding the lifted
/// height to a multiple of 16 blocks ([`crate::arena::node_floor`]), which
/// is exact for every lift under 8 -- every node's floor is a multiple of 16
/// blocks from the render anchor, a multiple of 4,096. The largest swap
/// `delta` is a level-3 cell, 4 blocks.
pub const MAX_LIFT: f32 = 8.0;

/// Where a node stands, in blocks below full height (`<= 0`), `rising`
/// after it began to rise from `from` (`<= 0`; 0 for a node that never
/// rose) and, once its Remove is ready, `since` after that with a sink of
/// `delta`: the whole slide of one node, as a pure function of its own
/// times (decision 4). `half` is half of the fade; `bias` how far below
/// full height a leaving node holds ([`HOLD_BIAS`]).
///
/// - Rising: from `from` to 0, linearly over `half`.
/// - Holding (`since < half`): the rise goes on, capped at `-bias` -- a
///   node asked to leave while still rising is never frozen (amendment B).
/// - Sinking (`since >= half`): from where it held to `-delta`, linearly
///   over the next `half`; never upward, should it hold lower than that.
pub fn lift(
    from: f32,
    rising: Duration,
    leaving: Option<(f32, Duration)>,
    half: Duration,
    bias: f32,
) -> f32 {
    let along = |t: Duration| {
        if half.is_zero() {
            1.0
        } else {
            (t.as_secs_f64() / half.as_secs_f64()).min(1.0) as f32
        }
    };
    let risen = |t: Duration| from * (1.0 - along(t));
    let Some((delta, since)) = leaving else {
        return risen(rising);
    };
    if since < half {
        return risen(rising).min(-bias);
    }
    // Where it held when the hold ended: the rise went on that long less.
    let held = risen(rising.saturating_sub(since - half)).min(-bias);
    let sunk = held + (-delta - held) * along(since - half);
    sunk.min(held)
}

/// One node's slide ([`lift`]'s arguments) and whether its trees are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
    from: f32,
    rising: Duration,
    leaving: Option<(f32, Duration)>,
    /// A node's trees go in when its rise is complete and out when its hold
    /// ends (#380 amendment C): both moments have old and new at full
    /// height, so the same oak drawn by both hands over unseen.
    trees: bool,
}

impl Slide {
    fn risen(&self, half: Duration) -> bool {
        self.from == 0.0 || self.rising >= half
    }

    fn held(&self, half: Duration) -> bool {
        self.leaving.is_some_and(|(_, since)| since >= half)
    }

    fn sunk(&self, half: Duration) -> bool {
        self.leaving.is_some_and(|(_, since)| since >= half * 2)
    }
}

/// What one [`Fades::advance`] asks of the arena and the trees, in `NodeId`
/// order within each list.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FadeStep {
    /// Nodes whose lift changed, and the lift now.
    pub lifts: Vec<(NodeId, f32)>,
    /// Nodes whose cover changed ([`Transition::Dither`]), and the cover
    /// now.
    pub covers: Vec<(NodeId, [f32; 2])>,
    /// Nodes whose rise is complete: their trees go in now.
    pub trees_in: Vec<NodeId>,
    /// Nodes whose hold ended: their trees go out now.
    pub trees_out: Vec<NodeId>,
    /// Nodes fully sunk: they leave the arena now.
    pub gone: Vec<NodeId>,
}

impl FadeStep {
    pub fn clear(&mut self) {
        self.lifts.clear();
        self.covers.clear();
        self.trees_in.clear();
        self.trees_out.clear();
        self.gone.clear();
    }
}

/// Every node sliding now, and how long a slide takes. Off (a zero fade)
/// until the caller says otherwise: every swap is then at once, as before.
#[derive(Debug, Default)]
pub(crate) struct Fades {
    half: Duration,
    bias: f32,
    /// Keyed and visited in `NodeId` order, so a step's lists -- and what
    /// the arena does with them -- never depend on a hash.
    slides: BTreeMap<NodeId, Slide>,
    /// Whether a swap slides or dissolves (issue #492's A/B): one or the
    /// other, so of `slides` and `dissolves` one is always empty.
    transition: Transition,
    /// The whole fade: what a dissolve takes.
    fade: Duration,
    /// Every swap dissolving now or waiting to ([`crate::dissolve`]).
    dissolves: Dissolves,
    /// Dissolving: the nodes nobody sees once what hides them is drawn
    /// ([`Leaving::UNSEEN`](crate::Leaving::UNSEEN)), and for how long they have
    /// stood since. A coarser level closes the mouth of a cave: until it has come in
    /// the open mouth is still seen, and the sky through it if the ground inside
    /// had gone.
    unseen: BTreeMap<NodeId, Duration>,
    /// The fade's length changed: the next step says every dissolving
    /// node's cover again, changed by the step or not -- a node the new
    /// length puts all the way in is otherwise forgotten with the cover of
    /// the old length still in the renderer's buffer.
    resend: bool,
}

impl Fades {
    pub fn new() -> Self {
        Self {
            half: Duration::ZERO,
            bias: HOLD_BIAS,
            slides: BTreeMap::new(),
            transition: Transition::Morph,
            fade: Duration::ZERO,
            dissolves: Dissolves::default(),
            unseen: BTreeMap::new(),
            resend: false,
        }
    }

    /// Slide every swap from now on over `fade` (zero: none). What is
    /// sliding finishes on the new timing.
    pub fn set_fade(&mut self, fade: Duration) {
        self.half = fade / 2;
        self.resend |= fade != self.fade;
        self.fade = fade;
    }

    /// Slide the swaps ([`Transition::Morph`], as ever) or dissolve them
    /// ([`Transition::Dither`], issue #492) from now on. Set before any
    /// node is handed over: what is sliding or dissolving is forgotten, not
    /// carried from one to the other.
    pub fn set_transition(&mut self, transition: Transition) {
        debug_assert!(self.is_empty(), "the transition changed mid-swap");
        self.transition = transition;
        self.slides.clear();
        self.dissolves.clear();
    }

    fn dithers(&self) -> bool {
        self.transition == Transition::Dither
    }

    /// `id`'s cover now ([`crate::dissolve`]):
    /// [`FULL`](crate::dissolve::FULL) for a node not dissolving.
    pub fn cover_of(&self, id: NodeId) -> [f32; 2] {
        self.dissolves.cover_of(id, self.fade)
    }

    /// The hold's bias, for the tests that show what the issue's 0.01
    /// would open ([`HOLD_BIAS`]; `Renderer::set_hold_bias`).
    pub fn set_bias(&mut self, bias: f32) {
        self.bias = bias;
    }

    /// Nodes leaving whose hold is not over: drawn at full height beside
    /// what replaces them.
    pub fn holding(&self) -> usize {
        self.slides
            .values()
            .filter(|s| s.leaving.is_some() && !s.held(self.half))
            .count()
            + self.dissolves.leaving_count()
            + self.unseen.len()
    }

    pub fn is_on(&self) -> bool {
        !self.half.is_zero()
    }

    /// Nodes sliding now: still to settle.
    pub fn len(&self) -> usize {
        self.slides.len() + self.dissolves.len() + self.unseen.len()
    }

    /// Nothing slides.
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty() && self.dissolves.is_empty() && self.unseen.is_empty()
    }

    /// Where `id` stands now, in blocks below full height.
    pub fn lift_of(&self, id: NodeId) -> f32 {
        self.slides.get(&id).map_or(0.0, |s| {
            lift(s.from, s.rising, s.leaving, self.half, self.bias)
        })
    }

    /// Whether `id` is on its way out: drawn until its fade is over.
    pub fn leaving(&self, id: NodeId) -> bool {
        self.slides.get(&id).is_some_and(|s| s.leaving.is_some())
            || self.dissolves.leaving(id)
            || self.unseen.contains_key(&id)
    }

    /// Whether `id`'s trees are drawn now: not while it rises (amendment C).
    pub fn trees_drawn(&self, id: NodeId) -> bool {
        self.slides.get(&id).is_none_or(|s| s.trees) && self.dissolves.trees_drawn(id)
    }

    /// An Insert for `id` was placed, `rise` blocks below its place if it
    /// replaces drawn nodes (0 if not); `resident`: whether `id` was in the
    /// arena already. Returns where it stands now.
    ///
    /// - Sinking, and handed over again: it is wanted back, and rises from
    ///   where it is, over one half (decision 5).
    /// - Holding or rising: it goes on as it was, the leave undone -- new
    ///   geometry, the same rise. A fresh one would end later than the
    ///   nodes it replaced were told, and they would sink from under it.
    /// - Drawn and not sliding: an edit, and stands at once (decision 3),
    ///   whatever `rise` says.
    /// - New: `rise` below its place, rising; at its place if `rise` is 0.
    ///
    /// Dissolving ([`Transition::Dither`]) it always stands at its place,
    /// and [`cover_of`](Self::cover_of) says where it shows: a new node
    /// that replaces drawn ones nowhere yet, until its swap is complete; an
    /// edit, or a node that replaces nothing, everywhere at once
    /// ([`Dissolves::arrive`]).
    pub fn arrive(&mut self, id: NodeId, rise: f32, resident: bool) -> f32 {
        if self.dithers() {
            self.unseen.remove(&id);
            let stage = self.is_on() && !resident && rise > 0.0;
            self.dissolves.arrive(id, stage);
            return 0.0;
        }
        if !self.is_on() {
            self.slides.remove(&id);
            return 0.0;
        }
        let (half, bias) = (self.half, self.bias);
        let from = match self.slides.get_mut(&id) {
            // Sinking: back up from where it is, over one half -- what it
            // replaced again holds that long after this lands.
            Some(s) if s.held(half) => Some(lift(s.from, s.rising, s.leaving, half, bias)),
            // Holding, or rising: what it was doing goes on, the leave
            // undone. Not a new rise: whatever it replaced began to sink
            // when this one's first rise was due to end (#380 decision 5).
            Some(s) => {
                s.leaving = None;
                None
            }
            None if resident || rise <= 0.0 => return 0.0,
            None => {
                debug_assert!(
                    rise < MAX_LIFT,
                    "a swap's rise of {rise} blocks is past MAX_LIFT"
                );
                Some(-rise.min(MAX_LIFT - 1.0))
            }
        };
        if let Some(from) = from {
            self.slides.insert(
                id,
                Slide {
                    from,
                    rising: Duration::ZERO,
                    leaving: None,
                    trees: from == 0.0,
                },
            );
        }
        let s = self.slides[&id];
        if s.risen(half) && s.leaving.is_none() && s.trees {
            self.slides.remove(&id);
        }
        self.lift_of(id)
    }

    /// The Remove for `id` is ready: nothing it waits for is still to land.
    /// `sink` is its swap's `delta` (0: nothing replaces it); `room`: false
    /// when the arena could not place an Insert this frame -- space beats
    /// smoothness (#380, cost). Returns true when it must leave now; false
    /// when it slides out ([`advance`](Self::advance) says when it has).
    ///
    /// Dissolving, a node that slides out here is **held and drawn** until
    /// its whole swap can go, and then dissolves out; one that was never
    /// drawn leaves now.
    ///
    /// One that is only no longer seen ([`Leaving::UNSEEN`](crate::Leaving::UNSEEN))
    /// stands for two fades more: one is for the swap that hides it, the other for
    /// that swap to be uploaded and begin. It takes no part in any swap.
    pub fn leave(&mut self, id: NodeId, sink: f32, room: bool) -> bool {
        if self.dithers() && self.is_on() && room && sink == crate::Leaving::UNSEEN {
            self.dissolves.forget(id);
            self.unseen.entry(id).or_default();
            return false;
        }
        if !self.is_on() || sink <= 0.0 || !room {
            self.forget(id);
            return true;
        }
        if self.dithers() {
            return self.dissolves.leave(id);
        }
        debug_assert!(
            sink < MAX_LIFT,
            "a swap's sink of {sink} blocks is past MAX_LIFT"
        );
        let s = self.slides.entry(id).or_insert(Slide {
            from: 0.0,
            rising: Duration::ZERO,
            leaving: None,
            trees: true,
        });
        if s.leaving.is_none() {
            s.leaving = Some((sink.min(MAX_LIFT - 1.0), Duration::ZERO));
        }
        false
    }

    /// Every node still rising stands at its place now, and the nodes that
    /// moved: what a full arena asks (#380's cost, "space beats
    /// smoothness"). A swap's Remove then applies at once, and nothing it
    /// covered may be left below its place -- a hole at any loading speed
    /// is what the slide must never open. Their trees go in at the next
    /// step.
    ///
    /// Dissolving: every node staged or coming in is all the way in now.
    pub fn stand_all(&mut self) -> Vec<NodeId> {
        let half = self.half;
        let mut moved = self.dissolves.stand_all();
        for (&id, s) in self.slides.iter_mut() {
            if !s.risen(half) {
                s.from = 0.0;
                moved.push(id);
            }
        }
        moved
    }

    /// `id` left the arena outright (or the world did): forget its slide.
    pub fn forget(&mut self, id: NodeId) {
        self.slides.remove(&id);
        self.unseen.remove(&id);
        if self.dithers() {
            self.dissolves.forget(id);
        }
    }

    pub fn clear(&mut self) {
        self.slides.clear();
        self.dissolves.clear();
        self.unseen.clear();
    }

    /// Move every slide on by `step` (the frame's, from the caller) and say
    /// in `out` what changed: lifts, trees in and out, nodes gone. A node
    /// that has finished -- risen and staying, or sunk -- is forgotten.
    pub fn advance(&mut self, step: Duration, out: &mut FadeStep) {
        out.clear();
        let resend = std::mem::take(&mut self.resend);
        if self.dithers() {
            let changed = Changed {
                covers: &mut out.covers,
                trees_in: &mut out.trees_in,
                gone: &mut out.gone,
            };
            self.dissolves.advance(step, self.fade, resend, changed);
            let stands = self.fade * 2;
            self.unseen.retain(|&id, stood| {
                *stood += step;
                if *stood >= stands {
                    out.gone.push(id);
                }
                *stood < stands
            });
            out.gone.sort_unstable();
            return;
        }
        let (half, bias) = (self.half, self.bias);
        self.slides.retain(|&id, s| {
            let before = lift(s.from, s.rising, s.leaving, half, bias);
            s.rising += step;
            if let Some((_, since)) = s.leaving.as_mut() {
                *since += step;
            }
            let after = lift(s.from, s.rising, s.leaving, half, bias);
            if after != before {
                out.lifts.push((id, after));
            }
            if !s.trees && s.risen(half) && !s.held(half) {
                s.trees = true;
                out.trees_in.push(id);
            }
            if s.trees && s.held(half) {
                s.trees = false;
                out.trees_out.push(id);
            }
            if s.sunk(half) {
                out.gone.push(id);
                return false;
            }
            !(s.leaving.is_none() && s.risen(half) && s.trees)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissolve::{FULL, HIDDEN};

    const HALF: Duration = Duration::from_millis(125);
    const FRAME: Duration = Duration::from_nanos(16_666_667);

    fn id(n: i32) -> NodeId {
        NodeId {
            level: 0,
            pos: [n, 0, 0],
        }
    }

    fn on() -> Fades {
        let mut f = Fades::new();
        f.set_fade(FADE);
        f
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_hold_is_at_full_height_and_the_largest_swap_is_under_max_lift() {
        // The lead's amendment of 2026-12-01: no node holds below its place.
        const _: () = assert!(HOLD_BIAS == 0.0);
        // The shaders' floor recovery is exact under MAX_LIFT; the largest
        // swap is a level-3 cell, 4 blocks.
        const _: () = assert!(4.0 < MAX_LIFT);
        assert_eq!(FADE, HALF * 2);
    }

    #[test]
    fn a_node_coming_in_rises_from_its_delta_to_its_place_over_the_first_half() {
        assert_eq!(lift(-1.0, Duration::ZERO, None, HALF, 0.0), -1.0);
        assert!((lift(-1.0, ms(25), None, HALF, 0.0) + 0.8).abs() < 1e-6);
        assert!((lift(-4.0, ms(100), None, HALF, 0.0) + 0.8).abs() < 1e-6);
        assert_eq!(lift(-1.0, HALF, None, HALF, 0.0), 0.0);
        assert_eq!(lift(-1.0, ms(400), None, HALF, 0.0), 0.0);
        assert_eq!(lift(0.0, Duration::ZERO, None, HALF, 0.0), 0.0);
    }

    #[test]
    fn a_node_going_out_holds_a_half_then_sinks_its_delta_over_the_next() {
        let out = |since| lift(0.0, ms(999), Some((1.0, since)), HALF, 0.0);
        assert_eq!(out(Duration::ZERO), 0.0);
        assert_eq!(out(ms(124)), 0.0, "it holds at full height");
        assert_eq!(out(HALF), 0.0);
        assert!((out(ms(150)) + 0.2).abs() < 1e-6, "{}", out(ms(150)));
        assert_eq!(out(HALF * 2), -1.0);
        assert_eq!(out(ms(400)), -1.0);
        // With the issue's bias it would hold a hundredth low.
        assert_eq!(lift(0.0, ms(999), Some((1.0, ms(10))), HALF, 0.01), -0.01);
    }

    #[test]
    fn a_node_asked_to_leave_while_rising_keeps_rising_through_its_hold() {
        // Arrived 4 blocks low; its Remove ready 50 ms later.
        let at = |t: u64| {
            let since = t.checked_sub(50).map(ms);
            lift(-4.0, ms(t), since.map(|s| (4.0, s)), HALF, 0.0)
        };
        assert!((at(50) + 2.4).abs() < 1e-5, "{}", at(50));
        assert!(at(100) > at(50), "frozen mid-rise");
        assert_eq!(at(125), 0.0, "it finishes rising in its hold");
        assert_eq!(at(175), 0.0, "and sinks only from full height");
        assert!(at(200) < 0.0);
        assert_eq!(at(300), -4.0);
    }

    #[test]
    fn a_sink_never_moves_up() {
        // Held below its delta (it cannot in the game: a node rises for at
        // least as long as it has been leaving, and a rise ends within a
        // half): the sink stays where it held rather than rising to -delta.
        let half = ms(100);
        let held = lift(-3.0, ms(60), None, half, 0.0);
        assert!((held + 1.2).abs() < 1e-6, "{held}");
        let l = lift(-3.0, ms(110), Some((1.0, ms(150))), half, 0.0);
        assert!((l - held).abs() < 1e-6, "it rose from {held} to {l}");
    }

    #[test]
    fn a_fade_of_zero_swaps_at_once() {
        let mut f = Fades::new();
        assert!(!f.is_on());
        assert_eq!(f.arrive(id(1), 1.0, false), 0.0);
        assert!(f.leave(id(2), 1.0, true));
        assert_eq!(f.len(), 0);
    }

    #[test]
    fn an_edit_stands_at_once_whatever_its_rise_says() {
        let mut f = on();
        assert_eq!(f.arrive(id(1), 1.0, true), 0.0);
        assert_eq!(f.len(), 0);
        assert!(f.trees_drawn(id(1)));
    }

    #[test]
    fn a_node_that_replaces_nothing_stands_at_once() {
        let mut f = on();
        assert_eq!(f.arrive(id(1), 0.0, false), 0.0);
        assert_eq!(f.len(), 0);
    }

    #[test]
    fn a_full_arena_stands_every_rising_node_at_its_place() {
        let mut f = on();
        f.arrive(id(1), 1.0, false);
        f.arrive(id(2), 4.0, false);
        assert!(!f.leave(id(3), 1.0, true));
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        assert_eq!(f.stand_all(), [id(1), id(2)]);
        assert_eq!((f.lift_of(id(1)), f.lift_of(id(2))), (0.0, 0.0));
        assert_eq!(f.lift_of(id(3)), 0.0, "a holding node was moved");
        f.advance(FRAME, &mut s);
        assert_eq!(s.trees_in, [id(1), id(2)], "their trees did not go in");
    }

    #[test]
    fn a_remove_with_no_sink_or_no_room_applies_at_once() {
        let mut f = on();
        assert!(f.leave(id(1), 0.0, true), "nothing replaces it");
        assert!(f.leave(id(2), 1.0, false), "a full arena");
        assert!(!f.leave(id(3), 1.0, true), "a swap slides");
        assert_eq!(f.len(), 1);
    }

    /// Step `f` by `step` until nothing slides, collecting every step.
    fn run_out(f: &mut Fades, step: Duration) -> Vec<FadeStep> {
        let mut steps = Vec::new();
        for _ in 0..1000 {
            if f.is_empty() {
                return steps;
            }
            let mut s = FadeStep::default();
            f.advance(step, &mut s);
            steps.push(s);
        }
        panic!("a slide never finished");
    }

    #[test]
    fn trees_go_in_when_the_rise_ends_and_out_when_the_hold_ends() {
        let mut f = on();
        assert_eq!(f.arrive(id(1), 1.0, false), -1.0);
        assert!(!f.trees_drawn(id(1)));
        let steps = run_out(&mut f, FRAME);
        let landed = steps.iter().position(|s| s.trees_in == [id(1)]).unwrap();
        assert_eq!(
            steps[landed].lifts.last(),
            Some(&(id(1), 0.0)),
            "the trees go in on the frame the node reaches its place"
        );
        assert!(f.trees_drawn(id(1)));

        assert!(!f.leave(id(1), 1.0, true));
        let steps = run_out(&mut f, FRAME);
        let out = steps.iter().position(|s| s.trees_out == [id(1)]).unwrap();
        assert!(
            steps[..out].iter().all(|s| s.lifts.is_empty()),
            "the node sank before its hold ended"
        );
        assert!(
            !steps[out].lifts.is_empty(),
            "the trees left before the node began to sink"
        );
        assert!(steps.last().unwrap().gone == [id(1)]);
        assert_eq!(
            steps.iter().filter(|s| s.gone == [id(1)]).count(),
            1,
            "gone once"
        );
    }

    #[test]
    fn a_leaving_node_handed_over_again_rises_back_from_where_it_is() {
        let mut f = on();
        assert!(!f.leave(id(1), 1.0, true));
        let mut s = FadeStep::default();
        for _ in 0..12 {
            f.advance(FRAME, &mut s);
        }
        let low = f.lift_of(id(1));
        assert!(low < -0.2 && low > -1.0, "{low}");
        assert_eq!(f.arrive(id(1), 1.0, true), low, "no jump when it returns");
        let steps = run_out(&mut f, FRAME);
        assert!(steps.iter().all(|s| s.gone.is_empty()), "it left after all");
        assert_eq!(f.lift_of(id(1)), 0.0);
        assert!(f.trees_drawn(id(1)));
        assert!(
            steps.len() <= 8,
            "back within a half: {} frames",
            steps.len()
        );
    }

    #[test]
    fn a_rising_node_handed_over_again_keeps_its_slide() {
        let mut f = on();
        f.arrive(id(1), 1.0, false);
        let mut s = FadeStep::default();
        f.advance(ms(50), &mut s);
        let at = f.lift_of(id(1));
        assert_eq!(
            f.arrive(id(1), 1.0, true),
            at,
            "an edit mid-rise restarted it"
        );
    }

    /// **#380's cost, made measurable**: the CPU of one frame's step of
    /// 2,000 slides -- rising, holding and sinking -- and of handing the
    /// changed lifts on. Budget, chosen in the issue: 0.05 ms on the M3. A
    /// report, not a pass mark (a machine's clock is not CI's):
    ///
    /// ```text
    /// cargo test -p cubara-render --release --lib -- --ignored --nocapture fade_cost_report
    /// ```
    #[test]
    #[ignore = "a measurement: cargo test -p cubara-render --release --lib -- --ignored --nocapture fade_cost_report"]
    fn fade_cost_report() {
        let mut f = on();
        for n in 0..2000 {
            f.arrive(id(n), 1.0, false);
            if n % 2 == 0 {
                assert!(!f.leave(id(n), 1.0, true));
            }
        }
        let mut out = FadeStep::default();
        let mut mirror = vec![0.0f32; 2000];
        let mut frames = 0u32;
        let started = std::time::Instant::now();
        while !f.is_empty() {
            f.advance(FRAME, &mut out);
            for &(i, l) in &out.lifts {
                mirror[i.pos[0] as usize] = l;
            }
            frames += 1;
        }
        let took = started.elapsed();
        println!(
            "2,000 slides over {frames} frames: {:.4} ms a frame (budget 0.05 ms)",
            took.as_secs_f64() * 1e3 / frames as f64
        );
        assert!(mirror.iter().all(|&l| l == 0.0 || l == -1.0));
    }

    fn dithering() -> Fades {
        let mut f = Fades::new();
        f.set_transition(Transition::Dither);
        f.set_fade(crate::dissolve::DITHER_FADE);
        // The new length has been said.
        f.advance(Duration::ZERO, &mut FadeStep::default());
        f
    }

    /// A coarse node and the eight finer ones over its ground.
    const COARSE: NodeId = NodeId {
        level: 1,
        pos: [-1, 0, 3],
    };

    fn fine() -> [NodeId; 8] {
        std::array::from_fn(|i| NodeId {
            level: 0,
            pos: [-2 + (i as i32 >> 2), i as i32 >> 1 & 1, 6 + (i as i32 & 1)],
        })
    }

    /// `f` with [`COARSE`] drawn and settled.
    fn dithering_over_coarse() -> Fades {
        let mut f = dithering();
        f.arrive(COARSE, 0.0, false);
        assert!(f.is_empty());
        f
    }

    /// **Nothing of a swap shows before all of it is there** (issue #492):
    /// the finer nodes land one by one, seconds apart, and the picture is
    /// the old one until the last has landed and the coarse node may leave.
    /// Then every one of them comes in, and the coarse one goes out, over
    /// the same frames.
    #[test]
    fn a_swap_waits_for_its_last_node_and_then_dissolves_as_one() {
        let mut f = dithering_over_coarse();
        let mut s = FadeStep::default();
        for n in fine() {
            f.arrive(n, 1.0, false);
            for _ in 0..60 {
                f.advance(FRAME, &mut s);
                assert_eq!(s, FadeStep::default(), "something changed early");
                assert_eq!((f.cover_of(n), f.cover_of(COARSE)), (HIDDEN, FULL));
                assert!(!f.trees_drawn(n));
            }
        }
        assert!(!f.leave(COARSE, 1.0, true));
        let mut frames = 0;
        while !f.is_empty() {
            f.advance(FRAME, &mut s);
            frames += 1;
            assert!(s.lifts.is_empty() && s.trees_out.is_empty());
            // The trees go in with the first pixels, drawn with the cover.
            assert_eq!(s.trees_in == fine(), frames == 1, "frame {frames}");
            assert_eq!(s.gone == [COARSE], f.is_empty(), "frame {frames}");
            let shown = f.cover_of(fine()[0]);
            assert!(shown[0] > 0.0 && shown[1] == 0.0, "frame {frames}");
            assert!(fine().iter().all(|&n| f.cover_of(n) == shown));
            if !f.is_empty() {
                assert_eq!(f.cover_of(COARSE), [1.0, shown[0]], "out of step");
                assert_eq!(s.covers.len(), 9);
            }
        }
        assert_eq!(frames, 24, "400 ms of 1/60 s frames");
        assert!(fine().iter().all(|&n| f.cover_of(n) == FULL));
    }

    /// The other way: the coarse node lands, and the finer ones are let go
    /// one by one. Nothing changes until the last may go.
    #[test]
    fn a_coarse_node_waits_until_every_finer_one_may_go() {
        let mut f = dithering();
        for n in fine() {
            f.arrive(n, 0.0, false);
        }
        f.arrive(COARSE, 1.0, false);
        let mut s = FadeStep::default();
        for n in fine() {
            f.advance(FRAME, &mut s);
            assert_eq!(s, FadeStep::default(), "something changed early");
            assert!(!f.leave(n, 1.0, true));
        }
        f.advance(FRAME, &mut s);
        assert_eq!(s.covers.len(), 9);
        let shown = f.cover_of(COARSE)[0];
        assert!(shown > 0.0 && fine().iter().all(|&n| f.cover_of(n) == [1.0, shown]));
        let steps = run_out(&mut f, FRAME);
        assert_eq!(steps.last().unwrap().gone, fine());
    }

    /// Another change asked for while a swap dissolves waits for its end:
    /// the coarse node wanted back comes back after it has gone out, and
    /// one of the fine nodes that splits again goes on coming in first.
    #[test]
    fn a_change_of_mind_waits_for_the_dissolve_to_end() {
        let mut f = dithering_over_coarse();
        for n in fine() {
            f.arrive(n, 1.0, false);
        }
        assert!(!f.leave(COARSE, 1.0, true));
        let mut s = FadeStep::default();
        for _ in 0..12 {
            f.advance(FRAME, &mut s);
        }
        f.arrive(COARSE, 1.0, true);
        for n in fine() {
            assert!(!f.leave(n, 1.0, true));
        }
        let mut before = f.cover_of(COARSE)[1];
        for frame in 12..24 {
            f.advance(FRAME, &mut s);
            assert!(s.gone.is_empty(), "the node wanted back went");
            let now = f.cover_of(COARSE);
            assert!(now == HIDDEN || now[1] > before, "it turned round");
            assert_eq!(now == HIDDEN, frame == 23);
            before = now[1];
        }
        assert!(fine().iter().all(|&n| f.cover_of(n) == FULL));
        let steps = run_out(&mut f, FRAME);
        assert_eq!(steps.len(), 24, "the way back is a whole dissolve");
        assert_eq!(steps.last().unwrap().gone, fine());
        assert_eq!(f.cover_of(COARSE), FULL);
    }

    /// A node let go before anyone saw it leaves at once, and what it was
    /// to replace stays as it is.
    #[test]
    fn a_staged_node_let_go_was_never_seen() {
        let mut f = dithering_over_coarse();
        let n = fine()[2];
        f.arrive(n, 1.0, false);
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        assert!(f.leave(n, 1.0, true), "it was held");
        f.advance(FRAME, &mut s);
        assert_eq!(s, FadeStep::default());
        assert!(f.is_empty() && f.cover_of(COARSE) == FULL);
    }

    /// Two swaps side by side do not wait for one another.
    #[test]
    fn swaps_over_other_ground_dissolve_by_themselves() {
        let mut f = dithering_over_coarse();
        let beside = NodeId {
            level: 1,
            pos: [0, 0, 3],
        };
        f.arrive(beside, 0.0, false);
        // One swap stays incomplete.
        f.arrive(fine()[0], 1.0, false);
        let child = NodeId {
            level: 0,
            pos: [0, 0, 6],
        };
        f.arrive(child, 1.0, false);
        assert!(!f.leave(beside, 1.0, true));
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        assert!(f.cover_of(child)[0] > 0.0);
        assert_eq!(f.cover_of(fine()[0]), HIDDEN);
    }

    /// A fade made shorter, or none, while a swap dissolves: every cover is
    /// said again, and the swap is over on the next step.
    #[test]
    fn a_fade_made_shorter_mid_swap_still_says_the_incoming_node_is_in() {
        for shorter in [ms(16), Duration::ZERO] {
            let mut f = dithering_over_coarse();
            let new = fine()[0];
            f.arrive(new, 1.0, false);
            assert!(!f.leave(COARSE, 1.0, true));
            let mut s = FadeStep::default();
            f.advance(ms(16), &mut s);
            f.advance(ms(16), &mut s);
            assert!(f.cover_of(new)[0] < 0.1);
            f.set_fade(shorter);
            f.advance(ms(16), &mut s);
            assert_eq!(s.covers, [(new, FULL)], "{shorter:?}");
            assert_eq!(s.gone, [COARSE], "{shorter:?}");
            assert!(f.is_empty(), "{shorter:?}");
        }
    }

    /// **A node nobody sees any more stands until what hides it is drawn** (the
    /// review of #612): a coarser level that closes the mouth of a cave comes in
    /// over a whole fade, and the ground inside has to be behind it until then.
    #[test]
    fn a_node_no_longer_seen_outlives_the_swap_that_hides_it() {
        let mut f = dithering();
        let mut out = FadeStep::default();
        f.arrive(id(0), 0.0, false);
        f.arrive(id(9), 0.0, false);
        // The swap that hides node 9 lands one frame after 9 is let go.
        assert!(!f.leave(id(9), crate::Leaving::UNSEEN, true));
        assert!(f.leaving(id(9)));
        f.advance(FRAME, &mut out);
        f.arrive(id(1), 1.0, false);
        assert!(!f.leave(id(0), 1.0, true));
        let (mut swap, mut unseen) = (None, None);
        for frame in 0..200 {
            f.advance(FRAME, &mut out);
            assert_eq!(f.cover_of(id(9)), FULL, "it stands whole");
            if out.gone.contains(&id(0)) {
                swap = Some(frame);
            }
            if out.gone.contains(&id(9)) {
                unseen = Some(frame);
                break;
            }
        }
        let (swap, unseen) = (swap.expect("the swap ended"), unseen.expect("node 9 left"));
        assert!(
            swap < unseen,
            "node 9 left on frame {unseen}, the swap ended on {swap}"
        );
        assert!(f.is_empty(), "nothing is kept of it");
        // Taken back while it stands: it is a node like any other again.
        f.arrive(id(9), 0.0, false);
        assert!(!f.leave(id(9), crate::Leaving::UNSEEN, true));
        f.arrive(id(9), 0.0, true);
        assert!(!f.leaving(id(9)));
        // No room, or no dissolve: at once.
        assert!(f.leave(id(9), crate::Leaving::UNSEEN, false));
        assert!(on().leave(id(9), crate::Leaving::UNSEEN, true));
    }

    #[test]
    fn dissolving_an_edit_or_a_node_that_replaces_nothing_is_drawn_at_once() {
        let mut f = dithering();
        f.arrive(id(1), 1.0, true);
        f.arrive(id(2), 0.0, false);
        assert_eq!((f.cover_of(id(1)), f.cover_of(id(2))), (FULL, FULL));
        assert!(f.is_empty());
        assert!(f.leave(id(3), 0.0, true), "nothing replaces it");
        assert!(f.leave(id(4), 1.0, false), "a full arena");
        assert!(f.is_empty());
        // And a fade of zero dissolves nothing.
        f.set_fade(Duration::ZERO);
        f.arrive(id(5), 1.0, false);
        assert!(f.leave(id(6), 1.0, true));
        assert!(f.is_empty());
    }

    /// A full arena lets a swap's old node go at once, so every node staged
    /// or coming in is all the way in on that frame: nothing it covered is
    /// left half shown.
    #[test]
    fn a_full_arena_shows_every_incoming_dissolving_node_everywhere() {
        let mut f = dithering_over_coarse();
        for n in fine() {
            f.arrive(n, 1.0, false);
        }
        assert_eq!(f.stand_all(), fine());
        assert!(fine().iter().all(|&n| f.cover_of(n) == FULL));
        assert!(f.leave(COARSE, 1.0, false));
        assert!(!f.is_empty(), "their trees are still to go in");
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        assert_eq!(s.trees_in, fine());
        assert!(f.is_empty());
    }

    #[test]
    fn a_step_names_each_change_once_in_node_order() {
        let mut f = on();
        for n in [3, 1, 2] {
            f.arrive(id(n), 1.0, false);
        }
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        let ids: Vec<NodeId> = s.lifts.iter().map(|&(i, _)| i).collect();
        assert_eq!(ids, [id(1), id(2), id(3)]);
    }
}

/// Decision 5's property, over the real queue ([`crate::uploads::Uploads`])
/// and the real slides, driven by a small streamer that keeps the
/// streaming's contract: a node's Remove is pushed only once every node
/// selected over its space has been handed over, with a `sink` when
/// something replaces it, and an arriving node carries a `rise` when it
/// replaces drawn nodes (`cubara-app`'s `streaming.rs`).
#[cfg(test)]
mod property {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Duration;

    use super::{FadeStep, Fades, FADE};
    use crate::arena::NodeId;
    use crate::dissolve::{Transition, DITHER_FADE, FULL, HIDDEN};
    use crate::uploads::{Leaving, Sink, Uploads};

    /// A row of `CELLS` columns, tiled by nodes of a binary tree: a node at
    /// `level` and `pos` covers columns `pos << level ..` `(pos + 1) << level`.
    const CELLS: i32 = 8;
    const TOP: u32 = 3;
    const DELTA: f32 = 1.0;

    fn node(level: u32, pos: i32) -> NodeId {
        NodeId {
            level,
            pos: [pos, 0, 0],
        }
    }

    fn span(n: NodeId) -> (i32, i32) {
        (n.pos[0] << n.level, (n.pos[0] + 1) << n.level)
    }

    fn overlaps(a: NodeId, b: NodeId) -> bool {
        let ((a0, a1), (b0, b1)) = (span(a), span(b));
        a0 < b1 && b0 < a1
    }

    fn children(n: NodeId) -> [NodeId; 2] {
        [
            node(n.level - 1, 2 * n.pos[0]),
            node(n.level - 1, 2 * n.pos[0] + 1),
        ]
    }

    fn parent(n: NodeId) -> NodeId {
        node(n.level + 1, n.pos[0].div_euclid(2))
    }

    /// The arena, as far as the slides are concerned: what is drawn, and
    /// how far below its place. Applies Inserts and Removes exactly as
    /// `render.rs`'s `ArenaSink` does.
    #[derive(Default)]
    struct Drawn {
        lift: BTreeMap<NodeId, f32>,
        fades: Fades,
    }

    impl Sink<f32> for Drawn {
        fn try_insert(&mut self, id: NodeId, rise: f32) -> Result<(), f32> {
            let resident = self.lift.contains_key(&id);
            let lift = self.fades.arrive(id, rise, resident);
            self.lift.insert(id, lift);
            Ok(())
        }

        fn remove(&mut self, id: NodeId, sink: f32) {
            if !self.lift.contains_key(&id) {
                self.fades.forget(id);
                return;
            }
            if self.fades.leave(id, sink, true) {
                self.lift.remove(&id);
            } else {
                self.lift.insert(id, self.fades.lift_of(id));
            }
        }
    }

    /// The streamer's side: what is selected, handed over, held, and on
    /// its way, and the frames each request still takes.
    struct World {
        selection: BTreeSet<NodeId>,
        resident: BTreeSet<NodeId>,
        held: BTreeSet<NodeId>,
        in_flight: BTreeMap<NodeId, u32>,
        queue: Uploads<f32>,
        drawn: Drawn,
        /// The sink each pushed Remove carried, to check a node is gone
        /// only once it has sunk that far.
        sinks: BTreeMap<NodeId, f32>,
        frame: u32,
        log: Vec<String>,
    }

    impl World {
        /// Everything at level 1, drawn and settled.
        fn new(bias: f32) -> Self {
            let mut w = Self {
                selection: BTreeSet::new(),
                resident: BTreeSet::new(),
                held: BTreeSet::new(),
                in_flight: BTreeMap::new(),
                queue: Uploads::new(),
                drawn: Drawn::default(),
                sinks: BTreeMap::new(),
                frame: 0,
                log: Vec::new(),
            };
            w.drawn.fades = Fades::new();
            w.drawn.fades.set_fade(FADE);
            w.drawn.fades.set_bias(bias);
            for p in 0..CELLS / 2 {
                let n = node(1, p);
                w.selection.insert(n);
                w.resident.insert(n);
                w.drawn.lift.insert(n, 0.0);
            }
            w
        }

        /// The same, with the swaps dissolving (issue #492).
        fn dithering() -> Self {
            let mut w = Self::new(0.0);
            w.drawn.fades.set_transition(Transition::Dither);
            w.drawn.fades.set_fade(DITHER_FADE);
            for &n in &w.selection {
                w.drawn.fades.arrive(n, 0.0, false);
            }
            w
        }

        fn split(&mut self, n: NodeId) {
            if n.level == 0 || !self.selection.remove(&n) {
                return;
            }
            self.log.push(format!("{}: split {n:?}", self.frame));
            self.selection.extend(children(n));
        }

        fn merge(&mut self, n: NodeId) {
            if n.level >= TOP {
                return;
            }
            let p = parent(n);
            let under: Vec<NodeId> = self
                .selection
                .iter()
                .copied()
                .filter(|&s| overlaps(s, p))
                .collect();
            if under.iter().any(|s| s.level > p.level) {
                return;
            }
            self.log.push(format!("{}: merge into {p:?}", self.frame));
            for s in under {
                self.selection.remove(&s);
            }
            self.selection.insert(p);
        }

        /// One frame: the streamer's update, then the renderer's (slides
        /// first, then the queue), with `delay(node)` frames for each new
        /// request.
        fn frame(&mut self, step: Duration, mut delay: impl FnMut(NodeId) -> u32) -> FadeStep {
            self.frame += 1;
            // What the selection no longer has is held; what it has again
            // is not (`take_answer`).
            for &n in &self.resident {
                if !self.selection.contains(&n) {
                    self.held.insert(n);
                }
            }
            self.held.retain(|n| !self.selection.contains(n));
            for &n in &self.selection {
                if !self.resident.contains(&n) && !self.in_flight.contains_key(&n) {
                    self.in_flight.insert(n, delay(n));
                }
            }
            self.in_flight.retain(|n, _| self.selection.contains(n));
            // Arrivals: a node that replaces drawn nodes rises.
            let mut meshed = Vec::new();
            for (n, left) in self.in_flight.iter_mut() {
                if *left == 0 {
                    let rise = if self.held.iter().any(|&h| overlaps(h, *n)) {
                        DELTA
                    } else {
                        0.0
                    };
                    meshed.push((*n, rise));
                } else {
                    *left -= 1;
                }
            }
            for (n, _) in &meshed {
                self.in_flight.remove(n);
                self.resident.insert(*n);
            }
            // A held node leaves once all that is selected over its space
            // is handed over, in the same push as the last of it.
            let ready: Vec<NodeId> = self
                .held
                .iter()
                .copied()
                .filter(|&h| {
                    self.selection
                        .iter()
                        .filter(|&&s| overlaps(s, h))
                        .all(|s| self.resident.contains(s))
                })
                .collect();
            for h in &ready {
                self.held.remove(h);
                self.resident.remove(h);
                self.sinks.insert(*h, DELTA);
            }
            self.queue
                .push(ready.iter().map(|&id| Leaving { id, sink: DELTA }), meshed);
            // The renderer: the slides move on, then the queue drains.
            let mut out = FadeStep::default();
            let dithers = self.drawn.fades.dithers();
            let hidden: BTreeMap<NodeId, f32> = self
                .drawn
                .lift
                .keys()
                .map(|&n| (n, self.drawn.fades.cover_of(n)[1]))
                .collect();
            self.drawn.fades.advance(step, &mut out);
            for &(id, l) in &out.lifts {
                if let Some(at) = self.drawn.lift.get_mut(&id) {
                    *at = l;
                }
            }
            for &id in &out.gone {
                let at = self
                    .drawn
                    .lift
                    .remove(&id)
                    .expect("a node gone that was not drawn");
                if dithers {
                    // Let go only once all the way out: this step took it
                    // there from where it was.
                    let share = step.as_secs_f32() / DITHER_FADE.as_secs_f32();
                    assert!(
                        at == 0.0 && hidden[&id] + share >= 1.0 - 1e-5,
                        "frame {}: {id:?} left {} hidden, lifted {at}\n{:#?}",
                        self.frame,
                        hidden[&id],
                        self.log
                    );
                    continue;
                }
                let sink = self.sinks.get(&id).copied().unwrap_or(0.0);
                assert!(
                    (at + sink).abs() < 1e-5,
                    "frame {}: {id:?} left at {at}, not sunk by {sink}\n{:#?}",
                    self.frame,
                    self.log
                );
            }
            self.queue.drain(usize::MAX, || false, &mut self.drawn);
            out
        }

        /// Decision 5: every column has a node drawn at full height over
        /// it -- or within `bias`, the issue's reading.
        fn assert_covered(&self, bias: f32) {
            for c in 0..CELLS {
                let up = self.drawn.lift.iter().any(|(&n, &l)| {
                    let (a, b) = span(n);
                    a <= c && c < b && l >= -bias - 1e-6
                });
                assert!(
                    up,
                    "frame {}: column {c} has nothing at full height: {:?}\n{:#?}",
                    self.frame, self.drawn.lift, self.log
                );
            }
        }

        fn settled(&self) -> bool {
            self.held.is_empty()
                && self.in_flight.is_empty()
                && self.queue.len() == 0
                && self.drawn.fades.is_empty()
        }
    }

    /// A small deterministic generator (xorshift64*), seeded per case.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    const STEPS_MS: [u64; 6] = [1, 4, 8, 16, 33, 70];

    /// Fly one random case; every frame keeps decision 5, no node's height
    /// jumps, and once the streamer stops changing its mind everything
    /// settles where it is selected, at full height.
    fn fly(seed: u64, frames: u32) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut w = World::new(0.0);
        let mut before: BTreeMap<NodeId, f32> = w.drawn.lift.clone();
        let half = FADE / 2;
        for f in 0..frames + 400 {
            if f < frames {
                for _ in 0..rng.below(3) {
                    let pick: Vec<NodeId> = w.selection.iter().copied().collect();
                    let n = pick[rng.below(pick.len() as u64) as usize];
                    if rng.below(2) == 0 {
                        w.split(n);
                    } else {
                        w.merge(n);
                    }
                }
            }
            let step = Duration::from_millis(STEPS_MS[rng.below(STEPS_MS.len() as u64) as usize]);
            let delays: Vec<u32> = (0..64).map(|_| rng.below(5) as u32).collect();
            let mut k = 0;
            w.frame(step, |_| {
                k += 1;
                delays[k % delays.len()]
            });
            w.assert_covered(0.0);
            // No node moves faster than a delta a half.
            let most = DELTA * step.as_secs_f32() / half.as_secs_f32() + 1e-4;
            for (n, &l) in &w.drawn.lift {
                if let Some(&b) = before.get(n) {
                    assert!(
                        (l - b).abs() <= most,
                        "seed {seed}, frame {}: {n:?} jumped {b} -> {l}\n{:#?}",
                        w.frame,
                        w.log
                    );
                }
            }
            before = w.drawn.lift.clone();
            if f >= frames && w.settled() {
                break;
            }
        }
        assert!(w.settled(), "seed {seed}: never settled\n{:#?}", w.log);
        let drawn: BTreeSet<NodeId> = w.drawn.lift.keys().copied().collect();
        assert_eq!(
            drawn, w.selection,
            "seed {seed}: settled on the wrong nodes"
        );
        assert!(w.drawn.lift.values().all(|&l| l == 0.0), "seed {seed}");
    }

    #[test]
    fn at_every_instant_some_node_over_every_column_is_at_full_height() {
        for seed in 1..=300 {
            fly(seed, 240);
        }
    }

    /// The same flights with the swaps dissolving (issue #492): **on every
    /// frame every pixel of every column shows exactly one node**, however
    /// late the nodes land and however often the streamer changes its mind
    /// -- no hole, and never two levels over one another. No cover steps by
    /// more than the frame's share of the fade, nothing is lowered, and
    /// everything settles where it is selected, drawn everywhere.
    fn fly_dithering(seed: u64, frames: u32) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut w = World::dithering();
        let cover = |w: &World| -> BTreeMap<NodeId, [f32; 2]> {
            w.drawn
                .lift
                .keys()
                .map(|&n| (n, w.drawn.fades.cover_of(n)))
                .collect()
        };
        let mut before = cover(&w);
        for f in 0..frames + 800 {
            if f < frames {
                for _ in 0..rng.below(3) {
                    let pick: Vec<NodeId> = w.selection.iter().copied().collect();
                    let n = pick[rng.below(pick.len() as u64) as usize];
                    if rng.below(2) == 0 {
                        w.split(n);
                    } else {
                        w.merge(n);
                    }
                }
            }
            let step = Duration::from_millis(STEPS_MS[rng.below(STEPS_MS.len() as u64) as usize]);
            let delays: Vec<u32> = (0..64).map(|_| rng.below(5) as u32).collect();
            let mut k = 0;
            w.frame(step, |_| {
                k += 1;
                delays[k % delays.len()]
            });
            assert!(w.drawn.lift.values().all(|&l| l == 0.0), "seed {seed}");
            let now = cover(&w);
            let share = step.as_secs_f32() / DITHER_FADE.as_secs_f32() + 1e-5;
            for c in 0..CELLS {
                for level in 0..64 {
                    let t = (level as f32 + 0.5) / 64.0;
                    let shown: Vec<NodeId> = now
                        .iter()
                        .filter(|&(&n, &cover)| {
                            let (a, b) = span(n);
                            a <= c && c < b && crate::dissolve::picked(cover, t)
                        })
                        .map(|(&n, _)| n)
                        .collect();
                    assert!(
                        shown.len() == 1,
                        "seed {seed}, frame {}: column {c}, threshold {t} shows {shown:?}\n{:#?}",
                        w.frame,
                        w.log
                    );
                    // And it is the node it showed, or the new one's share
                    // of the pixels has come to it: nothing steps.
                    let was = before.get(&shown[0]).copied().unwrap_or(HIDDEN);
                    let is = now[&shown[0]];
                    let gap = if crate::dissolve::picked(was, t) {
                        0.0
                    } else {
                        (is[0] - was[0]).abs().min((is[0] - was[1]).abs())
                    };
                    assert!(
                        gap <= share,
                        "seed {seed}, frame {}: {:?} jumped {was:?} -> {is:?}",
                        w.frame,
                        shown[0]
                    );
                }
            }
            before = now;
            if f >= frames && w.settled() {
                break;
            }
        }
        assert!(w.settled(), "seed {seed}: never settled\n{:#?}", w.log);
        let drawn: BTreeSet<NodeId> = w.drawn.lift.keys().copied().collect();
        assert_eq!(
            drawn, w.selection,
            "seed {seed}: settled on the wrong nodes"
        );
        assert!(cover(&w).values().all(|&c| c == FULL), "seed {seed}");
    }

    #[test]
    fn dissolving_every_pixel_of_every_column_shows_exactly_one_node() {
        for seed in 1..=300 {
            fly_dithering(seed, 240);
        }
    }

    /// Run `w` with every request landing after `delay` frames, `frames`
    /// frames of `step`, checking decision 5 on each.
    fn run(w: &mut World, frames: u32, step: Duration, delay: u32) {
        for _ in 0..frames {
            w.frame(step, |_| delay);
            w.assert_covered(0.0);
        }
    }

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    /// Decision 9, by name: a node rising in as a child is asked to leave
    /// as a parent before its rise is over -- O splits into N, and N into
    /// N' while N still rises. N keeps rising through its hold (amendment
    /// B): it is at full height by the frame O begins to sink, and sinks
    /// itself only from there.
    #[test]
    fn a_child_still_rising_that_splits_again_rises_on_and_sinks_from_full_height() {
        let mut w = World::new(0.0);
        // O: a level-2 node, settled.
        w.merge(node(1, 0));
        run(&mut w, 40, FRAME, 0);
        assert!(w.settled());
        let o = node(2, 0);
        let n = children(o)[0];
        w.split(o);
        run(&mut w, 1, FRAME, 0);
        assert_eq!(w.drawn.lift.get(&n), Some(&-DELTA), "N came in a delta low");
        w.split(n);
        run(&mut w, 2, FRAME, 0);
        assert!(
            w.drawn.fades.slides[&n].leaving.is_some() && w.drawn.lift[&n] < 0.0,
            "N was not asked to leave while rising"
        );
        let mut last = w.drawn.lift[&n];
        let mut o_sank = false;
        while !w.drawn.fades.slides[&n].held(FADE / 2) {
            let l = w.drawn.lift[&n];
            assert!(l >= last, "N sank or froze in its hold: {last} -> {l}");
            if !o_sank && w.drawn.lift.get(&o).is_some_and(|&lo| lo < 0.0) {
                assert_eq!(l, 0.0, "O began to sink with N below its place");
                o_sank = true;
            }
            last = l;
            run(&mut w, 1, FRAME, 0);
        }
        assert!(o_sank, "O did not sink during N's hold");
        assert_eq!(last, 0.0, "N's hold ended below full height");
        run(&mut w, 30, FRAME, 0);
        assert!(w.settled());
        assert!(!w.drawn.lift.contains_key(&o) && !w.drawn.lift.contains_key(&n));
    }

    /// Decision 9, by name: a node whose id comes back while it sinks --
    /// O split, its children landed, O sinking; then the children merge
    /// back. O rises again from where it is, and the children hold until it
    /// is up.
    #[test]
    fn a_node_wanted_back_while_it_sinks_rises_from_where_it_is() {
        let mut w = World::new(0.0);
        let o = node(1, 1);
        w.split(o);
        // The children land on the first frame; O's hold and part of its
        // sink pass.
        run(&mut w, 11, FRAME, 0);
        let low = w.drawn.lift[&o];
        assert!(low < 0.0 && low > -DELTA, "O is not sinking: {low}");
        w.merge(children(o)[0]);
        // O is asked for again and lands a few frames on.
        run(&mut w, 1, FRAME, 3);
        run(&mut w, 60, FRAME, 3);
        assert!(w.settled(), "{:#?}", w.log);
        assert_eq!(w.drawn.lift.get(&o), Some(&0.0));
        assert!(children(o).iter().all(|c| !w.drawn.lift.contains_key(c)));
    }

    /// **What the issue's hold bias does** (#380 decision 2, amendment B;
    /// the lead's amendment of 2026-12-01): with a leaving node held 0.01
    /// below full height, a column whose replacement is still rising has
    /// nothing at full height over it for the whole hold -- the slit
    /// [`super::super::slit`] shows a ray going through. At 0 there is never
    /// such a column (the property test above).
    #[test]
    fn with_the_issues_bias_a_held_node_is_the_only_cover_and_is_low() {
        let mut w = World::new(0.01);
        let o = node(1, 2);
        w.split(o);
        let mut low_frames = 0;
        for _ in 0..30 {
            w.frame(FRAME, |_| 0);
            let (a, _) = span(o);
            let full = w
                .drawn
                .lift
                .iter()
                .any(|(&n, &l)| span(n).0 <= a && a < span(n).1 && l == 0.0);
            low_frames += u32::from(!full);
        }
        assert!(
            low_frames >= 5,
            "the bias left a column without a node at full height on only {low_frames} frames"
        );
    }
}

/// **The slit the issue's hold bias opens, by geometry** (the lead's
/// amendment of 2026-12-01, condition 1). A cross-section through a seam:
/// ground at height 10 everywhere; over `[0, 16)` a swap -- the old node
/// held and sinking, the new one rising -- and over `[16, 32)` a neighbour
/// that does not slide. Where two columns stand equally high nothing is
/// drawn between them, so a ray that reaches the neighbour's side of the
/// seam below its top is inside its ground, where no face looks back:
/// whatever lies beyond shows through. Grazing rays from the old node's
/// side, each frame of a real slide ([`Fades`]).
#[cfg(test)]
mod slit {
    use std::time::Duration;

    use super::{FadeStep, Fades, FADE};
    use crate::arena::NodeId;

    /// Whether a ray descending `k` blocks a block, which crosses the
    /// ground's height at `x10`, passes `x = 32` without meeting a top
    /// face: the old node's at `old`, the new one's at `new` (offsets from
    /// the ground's height; `None`: not drawn) over `[0, 16)`, the
    /// neighbour's at 0 over `[16, 32)`, and ground at 0 before 0.
    fn sees_through(x10: f32, k: f32, old: Option<f32>, new: Option<f32>) -> bool {
        // Where the ray is at the ground's height plus `off`.
        let at = |off: f32| x10 - off / k;
        let tops = [
            (f32::NEG_INFINITY, 0.0, Some(0.0)),
            (0.0, 16.0, old),
            (0.0, 16.0, new),
            (16.0, 32.0, Some(0.0)),
        ];
        let first = tops
            .iter()
            .filter_map(|&(a, b, off)| {
                let x = at(off?);
                (a <= x && x < b).then_some(x)
            })
            .fold(f32::INFINITY, f32::min);
        first >= 32.0
    }

    /// The most rays of the fan that see through, over every frame of one
    /// swap with the hold at `bias`.
    fn worst_frame(bias: f32) -> usize {
        let old = NodeId {
            level: 1,
            pos: [0, 0, 0],
        };
        let new = NodeId {
            level: 0,
            pos: [0, 0, 0],
        };
        let mut f = Fades::new();
        f.set_fade(FADE);
        f.set_bias(bias);
        // The swap's last child lands with its parent's Remove (the
        // streaming's one push): both slide from the same frame.
        f.arrive(new, 1.0, false);
        assert!(!f.leave(old, 1.0, true));
        let mut drawn_old = true;
        let mut worst = 0;
        let mut step = FadeStep::default();
        for _ in 0..40 {
            let (lo, ln) = (f.lift_of(old), f.lift_of(new));
            let mut through = 0;
            for k in [0.002, 0.01, 0.05] {
                for i in 0..2000 {
                    let x10 = 8.0 + 16.0 * i as f32 / 2000.0;
                    through += usize::from(sees_through(x10, k, drawn_old.then_some(lo), Some(ln)));
                }
            }
            worst = worst.max(through);
            f.advance(Duration::from_nanos(16_666_667), &mut step);
            if step.gone.contains(&old) {
                drawn_old = false;
            }
        }
        worst
    }

    #[test]
    fn a_held_node_below_full_height_opens_a_slit_at_its_seam() {
        assert!(
            worst_frame(0.01) > 0,
            "the issue's 0.01 opened no slit: the geometry here is wrong"
        );
        assert_eq!(worst_frame(super::HOLD_BIAS), 0, "the hold opens a slit");
    }

    #[test]
    fn the_fan_is_aimed_at_the_seam() {
        // Before any swap, every ray of the fan meets ground.
        assert!(!sees_through(15.9, 0.01, Some(0.0), None));
        assert!(!sees_through(16.1, 0.01, Some(0.0), None));
        // With nothing over [0, 16) a ray through the gap shows the sky.
        assert!(sees_through(15.9, 0.01, None, None));
    }
}
