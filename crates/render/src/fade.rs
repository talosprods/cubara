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
use crate::dissolve::{Dissolve, Transition, FULL};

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
    /// Every node dissolving now ([`crate::dissolve`]), in `NodeId` order.
    dissolves: BTreeMap<NodeId, Dissolve>,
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
            dissolves: BTreeMap::new(),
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

    /// `id`'s cover now ([`crate::dissolve`]): [`FULL`] for a node not
    /// dissolving.
    pub fn cover_of(&self, id: NodeId) -> [f32; 2] {
        self.dissolves.get(&id).map_or(FULL, |d| d.cover(self.fade))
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
            + self.dissolves.values().filter(|d| d.leaving).count()
    }

    pub fn is_on(&self) -> bool {
        !self.half.is_zero()
    }

    /// Nodes sliding now: still to settle.
    pub fn len(&self) -> usize {
        self.slides.len() + self.dissolves.len()
    }

    /// Nothing slides.
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty() && self.dissolves.is_empty()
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
            || self.dissolves.get(&id).is_some_and(|d| d.leaving)
    }

    /// Whether `id`'s trees are drawn now: not while it rises (amendment C).
    pub fn trees_drawn(&self, id: NodeId) -> bool {
        self.slides.get(&id).is_none_or(|s| s.trees)
            && self.dissolves.get(&id).is_none_or(|d| d.trees)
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
    /// that replaces drawn ones comes in from nothing; one already
    /// dissolving goes on as it was, wanted again -- if it was going out it
    /// comes back from where it is; an edit, or a node that replaces
    /// nothing, is drawn everywhere at once.
    pub fn arrive(&mut self, id: NodeId, rise: f32, resident: bool) -> f32 {
        if !self.is_on() {
            self.slides.remove(&id);
            self.dissolves.remove(&id);
            return 0.0;
        }
        if self.dithers() {
            match self.dissolves.get_mut(&id) {
                Some(d) => d.leaving = false,
                None if resident || rise <= 0.0 => {}
                None => {
                    self.dissolves.insert(id, Dissolve::ARRIVING);
                }
            }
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
    /// Dissolving, a node that slides out here goes out from where it is
    /// over the whole fade instead, **held and drawn until it is all the
    /// way out**.
    pub fn leave(&mut self, id: NodeId, sink: f32, room: bool) -> bool {
        if !self.is_on() || sink <= 0.0 || !room {
            self.slides.remove(&id);
            self.dissolves.remove(&id);
            return true;
        }
        if self.dithers() {
            self.dissolves
                .entry(id)
                .or_insert(Dissolve::standing(self.fade))
                .leaving = true;
            return false;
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
    /// Dissolving: every node still coming in is all the way in now.
    pub fn stand_all(&mut self) -> Vec<NodeId> {
        let half = self.half;
        let mut moved = Vec::new();
        for (&id, d) in self.dissolves.iter_mut() {
            if !d.is_in(self.fade) {
                d.shown = self.fade;
                moved.push(id);
            }
        }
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
        self.dissolves.remove(&id);
    }

    pub fn clear(&mut self) {
        self.slides.clear();
        self.dissolves.clear();
    }

    /// Move every slide on by `step` (the frame's, from the caller) and say
    /// in `out` what changed: lifts, trees in and out, nodes gone. A node
    /// that has finished -- risen and staying, or sunk -- is forgotten.
    pub fn advance(&mut self, step: Duration, out: &mut FadeStep) {
        out.clear();
        let fade = self.fade;
        let resend = std::mem::take(&mut self.resend);
        self.dissolves.retain(|&id, d| {
            let before = d.cover(fade);
            d.step(step, fade);
            if resend || d.cover(fade) != before {
                out.covers.push((id, d.cover(fade)));
            }
            if d.is_out(fade) {
                out.gone.push(id);
                return false;
            }
            if !d.trees && d.is_in(fade) {
                d.trees = true;
                out.trees_in.push(id);
            }
            !d.settled(fade)
        });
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
        f
    }

    /// **The hold** (issue #492): a node a swap replaces is not let go
    /// when its Remove is ready but held, drawn, until its dissolve is all
    /// the way out -- the whole fade later, whatever the frames are -- and
    /// its trees stay with it. It is never lowered.
    #[test]
    fn a_dissolving_node_is_held_until_it_is_all_the_way_out() {
        for frame_ms in [2u64, 16, 33, 70, 250] {
            let mut f = dithering();
            assert!(!f.leave(id(1), 1.0, true), "it left at once");
            assert_eq!(f.cover_of(id(1)), FULL, "it began to go before a step");
            assert_eq!(f.holding(), 1);
            let (mut t, mut s) = (Duration::ZERO, FadeStep::default());
            let mut last = 0.0;
            loop {
                f.advance(ms(frame_ms), &mut s);
                t += ms(frame_ms);
                assert!(s.lifts.is_empty() && f.lift_of(id(1)) == 0.0, "lowered");
                assert!(s.trees_out.is_empty(), "its trees left before it did");
                if s.gone == [id(1)] {
                    break;
                }
                assert!(
                    t < crate::dissolve::DITHER_FADE,
                    "{frame_ms} ms frames: still drawn after {t:?}"
                );
                assert_eq!(f.holding(), 1);
                let hidden = f.cover_of(id(1))[1];
                assert!(hidden > last && hidden < 1.0, "{last} -> {hidden}");
                assert_eq!(s.covers, [(id(1), [1.0, hidden])]);
                last = hidden;
            }
            assert!(
                t >= crate::dissolve::DITHER_FADE,
                "{frame_ms} ms frames: let go after {t:?}, before the fade was over"
            );
            assert!(f.is_empty());
        }
    }

    /// A fade made shorter, or none, while a swap dissolves: the node
    /// coming in is said to be drawn everywhere on the next step, though
    /// that step did not move it -- the renderer still holds the cover of
    /// the old length -- and the node going out goes.
    #[test]
    fn a_fade_made_shorter_mid_swap_still_says_the_incoming_node_is_in() {
        for shorter in [ms(16), Duration::ZERO] {
            let mut f = dithering();
            f.arrive(id(2), 1.0, false);
            assert!(!f.leave(id(1), 1.0, true));
            let mut s = FadeStep::default();
            f.advance(ms(16), &mut s);
            f.advance(ms(16), &mut s);
            assert!(f.cover_of(id(2))[0] < 0.1);
            f.set_fade(shorter);
            f.advance(ms(16), &mut s);
            assert!(
                s.covers.contains(&(id(2), FULL)),
                "{shorter:?}: the renderer is left with the old cover: {:?}",
                s.covers
            );
            assert_eq!(s.gone, [id(1)], "{shorter:?}");
            assert_eq!(s.trees_in, [id(2)], "{shorter:?}");
            assert!(f.is_empty(), "{shorter:?}");
        }
    }

    /// A swap whose two sides begin on one frame -- the streaming's one
    /// push -- stays complementary on every frame: every pixel of a tile is
    /// picked by exactly one of the two, and the new one's trees go in on
    /// the step the old node goes.
    #[test]
    fn a_dissolving_swap_shows_each_pixel_through_exactly_one_of_its_two_nodes() {
        let mut f = dithering();
        assert_eq!(
            f.arrive(id(2), 1.0, false),
            0.0,
            "a dissolving node is lowered"
        );
        assert!(!f.trees_drawn(id(2)));
        assert!(!f.leave(id(1), 1.0, true));
        let mut s = FadeStep::default();
        let mut frames = 0;
        while !f.is_empty() {
            let (new, old) = (f.cover_of(id(2)), f.cover_of(id(1)));
            assert_eq!(new[0], old[1], "the two fades are out of step");
            for y in 0..8 {
                for x in 0..8 {
                    let t = crate::dissolve::threshold(x, y);
                    assert!(
                        crate::dissolve::picked(new, t) != crate::dissolve::picked(old, t),
                        "frame {frames}: pixel ({x}, {y}) is picked by both or neither"
                    );
                }
            }
            f.advance(FRAME, &mut s);
            frames += 1;
            assert_eq!(s.trees_in == [id(2)], s.gone == [id(1)]);
        }
        assert_eq!(frames, 24, "400 ms of 1/60 s frames");
        assert!(f.trees_drawn(id(2)));
        assert_eq!(f.cover_of(id(2)), FULL);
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

    /// A full arena lets a swap's old node go at once, so every node still
    /// coming in is all the way in on that frame: nothing it covered is
    /// left half shown.
    #[test]
    fn a_full_arena_shows_every_incoming_dissolving_node_everywhere() {
        let mut f = dithering();
        f.arrive(id(1), 1.0, false);
        assert!(!f.leave(id(3), 1.0, true));
        let mut s = FadeStep::default();
        f.advance(FRAME, &mut s);
        assert!(f.cover_of(id(1))[0] < 1.0);
        assert_eq!(f.stand_all(), [id(1)]);
        assert_eq!(f.cover_of(id(1)), FULL);
        assert!(f.cover_of(id(3))[1] > 0.0, "a leaving node was put back");
        f.advance(FRAME, &mut s);
        assert_eq!(s.trees_in, [id(1)]);
    }

    /// A node wanted back while it goes out comes back from where it is.
    #[test]
    fn a_dissolving_node_handed_over_again_comes_back_from_where_it_is() {
        let mut f = dithering();
        assert!(!f.leave(id(1), 1.0, true));
        let mut s = FadeStep::default();
        for _ in 0..12 {
            f.advance(FRAME, &mut s);
        }
        let at = f.cover_of(id(1));
        assert!((at[1] - 0.5).abs() < 1e-3, "{at:?}");
        f.arrive(id(1), 1.0, true);
        assert_eq!(f.cover_of(id(1)), at, "it jumped when it came back");
        let steps = run_out(&mut f, FRAME);
        assert!(steps.iter().all(|s| s.gone.is_empty()), "it left after all");
        assert_eq!(f.cover_of(id(1)), FULL);
        assert!(steps.len() <= 13, "back in {} frames", steps.len());
        assert!(f.trees_drawn(id(1)));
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
    use crate::dissolve::{Transition, DITHER_FADE, FULL};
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

    /// The same flights with the swaps dissolving (issue #492): on every
    /// frame every column has a node drawn over it -- the hold: what a swap
    /// replaces stays until it is all the way out, which `World::frame`
    /// checks of every node that goes -- no cover steps by more than the
    /// frame's share of the fade, nothing is ever lowered, and everything
    /// settles where it is selected, drawn everywhere. Returns the most
    /// (column, threshold) pairs of a frame that no node over the column
    /// picks: what is then shown by a pushed-back fragment.
    fn fly_dithering(seed: u64, frames: u32) -> usize {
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
        let mut unpicked = 0;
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
            let out = w.frame(step, |_| {
                k += 1;
                delays[k % delays.len()]
            });
            // A node that went and is asked for again is a new arrival.
            for gone in &out.gone {
                before.remove(gone);
            }
            // Drawn over every column, and never lowered.
            w.assert_covered(0.0);
            assert!(w.drawn.lift.values().all(|&l| l == 0.0), "seed {seed}");
            let now = cover(&w);
            let share = step.as_secs_f32() / DITHER_FADE.as_secs_f32() + 1e-5;
            for (n, c) in &now {
                // A node that lands comes in from nothing.
                let b =
                    before
                        .get(n)
                        .copied()
                        .unwrap_or(if *c == FULL { FULL } else { [0.0, 0.0] });
                assert!(
                    (c[0] - b[0]).abs() <= share && (c[1] - b[1]).abs() <= share,
                    "seed {seed}, frame {}: {n:?} jumped {b:?} -> {c:?}\n{:#?}",
                    w.frame,
                    w.log
                );
            }
            let mut open = 0;
            for c in 0..CELLS {
                for level in 0..64 {
                    let t = (level as f32 + 0.5) / 64.0;
                    open += usize::from(!now.iter().any(|(&n, &cover)| {
                        let (a, b) = span(n);
                        a <= c && c < b && crate::dissolve::picked(cover, t)
                    }));
                }
            }
            unpicked = unpicked.max(open);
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
        unpicked
    }

    #[test]
    fn dissolving_every_column_has_a_node_drawn_over_it_until_its_replacement_is_in() {
        let mut worst = 0;
        for seed in 1..=300 {
            worst = worst.max(fly_dithering(seed, 240));
        }
        // Not zero, and not asked to be: a node wanted back half-way and
        // the ones it replaces again are not in step, so some pixels are
        // picked by neither -- and shown all the same, by the nearer of
        // the two pushed back (`dissolve.wgsl`; the GPU test). What this
        // pins is that such pixels exist in these flights, so the push
        // back is not dead code under a streamer that changes its mind.
        println!("most (column, threshold) pairs no node picks in a frame: {worst}");
        assert!(worst > 0, "no flight left a pixel to the push back");
    }

    /// With the streamer never changing its mind mid-swap -- one split, one
    /// merge, each left to finish -- every pixel of every column is picked
    /// by a node on every frame: the cross-fade itself leaves nothing to
    /// the push back where both levels have land.
    #[test]
    fn a_dissolving_swap_left_to_finish_picks_every_pixel_on_every_frame() {
        for delay in [0, 1, 3, 7] {
            let mut w = World::dithering();
            let o = node(1, 1);
            for turn in 0..2 {
                if turn == 0 {
                    w.split(o);
                } else {
                    w.merge(children(o)[0]);
                }
                let mut frames = 0;
                loop {
                    w.frame(FRAME, |n| delay + n.pos[0] as u32 % 2 * 2);
                    w.assert_covered(0.0);
                    for c in 0..CELLS {
                        for level in 0..64 {
                            let t = (level as f32 + 0.5) / 64.0;
                            assert!(
                                w.drawn.lift.keys().any(|&n| {
                                    let (a, b) = span(n);
                                    a <= c
                                        && c < b
                                        && crate::dissolve::picked(w.drawn.fades.cover_of(n), t)
                                }),
                                "delay {delay}, turn {turn}, frame {frames}: column {c}, \
                                 threshold {t} is picked by no node"
                            );
                        }
                    }
                    frames += 1;
                    if w.settled() {
                        break;
                    }
                    assert!(frames < 200, "never settled");
                }
                assert!(
                    frames >= 24,
                    "the swap took {frames} frames, under the fade"
                );
            }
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
