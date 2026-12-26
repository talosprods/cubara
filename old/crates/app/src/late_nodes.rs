//! **How many nodes near the eye are drawn coarser than their ring says, for
//! how long, and what holds each one** (issue #492): the `LATE NODES` line of
//! `--bench flight`.
//!
//! `SWAP LAG` says how late a swap is over the whole render distance, which on
//! a fast flight is mostly land hundreds of blocks off. The owner's words are
//! about what stands close by: "at times very coarse blocks stand close to
//! the camera". So this looks at the nodes within [`NEAR_BLOCKS`] of the eye,
//! every frame, and asks of each one that is drawn whether the rings round the
//! chunk the eye is in *now* would draw it finer
//! (`cubara_world::node::coarser_than_its_ring`) -- not whether the last
//! search did: a search that has not answered is one of the reasons.

use std::collections::BTreeMap;

use cubara_world::node::NodeKey;

/// How near the eye a node is looked at, in blocks to its nearest point: the
/// game's level-0 ring.
pub const NEAR_BLOCKS: f32 = 160.0;

/// What a late node waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Waits {
    /// The search has not answered from the chunk the eye is in: the
    /// selection still draws this node.
    Search,
    /// Something that is to replace it has not been asked for.
    Unasked,
    /// Something that is to replace it waits in the queue for a mesh worker.
    Queue,
    /// Nothing waits in the queue; a worker is on the last of it.
    Worker,
    /// All that replaces it is meshed; ground beside it, drawn by nothing
    /// yet, is not (`streaming::can_unload_each`).
    Beside,
    /// The streamer has let it go; what replaces it waits for the renderer's
    /// upload budget.
    Upload,
}

impl Waits {
    pub const ALL: [Waits; 6] = [
        Waits::Search,
        Waits::Unasked,
        Waits::Queue,
        Waits::Worker,
        Waits::Beside,
        Waits::Upload,
    ];

    fn name(self) -> &'static str {
        match self {
            Waits::Search => "search",
            Waits::Unasked => "not asked for",
            Waits::Queue => "queue",
            Waits::Worker => "worker",
            Waits::Beside => "beside",
            Waits::Upload => "upload",
        }
    }
}

/// How far `eye` is from the nearest point of `node`, in blocks.
pub fn blocks_to(node: NodeKey, eye: [f32; 3]) -> f32 {
    let (lo, hi) = cubara_world::node::node_box(node);
    (0..3)
        .map(|a| {
            let (lo, hi) = ((lo[a] * 16) as f32, (hi[a] * 16) as f32);
            (lo - eye[a]).max(eye[a] - hi).max(0.0).powi(2)
        })
        .sum::<f32>()
        .sqrt()
}

/// One late node as a frame drew it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Late {
    pub node: NodeKey,
    pub waits: Waits,
    pub in_view: bool,
}

/// The late nodes of a flight, frame by frame.
#[derive(Clone, Debug, Default)]
pub struct LateTally {
    frames: usize,
    seconds: f64,
    /// Late nodes a frame, and those of them in view.
    per_frame: Vec<(u32, u32)>,
    /// Of the frames, those with a node in view of blocks of 4 or wider
    /// within [`NEAR_BLOCKS`].
    coarse_frames: usize,
    /// Node-seconds each reason held a late node.
    held: BTreeMap<Waits, f64>,
    /// Since when each node late now is late, in seconds of flight.
    since: BTreeMap<NodeKey, f64>,
    /// How long each node was late, in seconds: those that are no longer.
    lasted: Vec<f64>,
}

impl LateTally {
    /// The late nodes of the frame at `t`, `step` seconds after the last.
    pub fn frame(&mut self, t: f64, step: f64, late: &[Late]) {
        self.frames += 1;
        self.seconds += step;
        let in_view = late.iter().filter(|l| l.in_view);
        self.per_frame
            .push((late.len() as u32, in_view.clone().count() as u32));
        self.coarse_frames += usize::from(in_view.clone().any(|l| l.node.level >= 2));
        for l in late {
            *self.held.entry(l.waits).or_default() += step;
            self.since.entry(l.node).or_insert(t);
        }
        let now: std::collections::BTreeSet<NodeKey> = late.iter().map(|l| l.node).collect();
        let lasted = &mut self.lasted;
        self.since.retain(|n, &mut from| {
            let still = now.contains(n);
            if !still {
                lasted.push(t - from);
            }
            still
        });
    }

    /// The `LATE NODES` line.
    pub fn line(&self) -> String {
        let at = |values: &[f64], share: f64| {
            let mut v = values.to_vec();
            v.sort_by(f64::total_cmp);
            let last = v.len().saturating_sub(1);
            v.get((last as f64 * share) as usize)
                .copied()
                .unwrap_or(0.0)
        };
        let counts = |of: fn(&(u32, u32)) -> u32| -> Vec<f64> {
            self.per_frame.iter().map(|c| f64::from(of(c))).collect()
        };
        let (all, seen) = (counts(|c| c.0), counts(|c| c.1));
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        // What is late at the end has been for at least that long.
        let mut lasted = self.lasted.clone();
        lasted.extend(self.since.values().map(|from| self.seconds - from));
        let total: f64 = self.held.values().sum();
        let held: Vec<String> = Waits::ALL
            .iter()
            .map(|w| {
                let share = self.held.get(w).copied().unwrap_or(0.0) / total.max(1e-9);
                format!("{} {:.0}%", w.name(), share * 100.0)
            })
            .collect();
        format!(
            "LATE NODES: within {NEAR_BLOCKS:.0} blocks, coarser than their ring: a frame mean \
             {:.1} p50 {:.0} p99 {:.0} max {:.0}; in view mean {:.1} p50 {:.0} p99 {:.0} max \
             {:.0}; frames with none in view {:.0}%, with blocks of 4 or wider in view {:.0}% | \
             late for p50/p90/p99/max {:.0}/{:.0}/{:.0}/{:.0} ms ({} nodes) | held by {} of \
             {total:.0} node-seconds",
            mean(&all),
            at(&all, 0.5),
            at(&all, 0.99),
            at(&all, 1.0),
            mean(&seen),
            at(&seen, 0.5),
            at(&seen, 0.99),
            at(&seen, 1.0),
            seen.iter().filter(|&&n| n == 0.0).count() as f64 * 100.0 / seen.len().max(1) as f64,
            self.coarse_frames as f64 * 100.0 / self.frames.max(1) as f64,
            at(&lasted, 0.5) * 1e3,
            at(&lasted, 0.9) * 1e3,
            at(&lasted, 0.99) * 1e3,
            at(&lasted, 1.0) * 1e3,
            lasted.len(),
            held.join(", "),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_node_is_counted_for_as_long_as_it_is_late_and_under_what_holds_it() {
        let node = NodeKey::new(1, [2, 0, 0]);
        let late = |waits, in_view| Late {
            node,
            waits,
            in_view,
        };
        let mut tally = LateTally::default();
        tally.frame(0.0, 0.0, &[]);
        tally.frame(0.1, 0.1, &[late(Waits::Search, false)]);
        tally.frame(0.2, 0.1, &[late(Waits::Queue, true)]);
        tally.frame(0.3, 0.1, &[late(Waits::Queue, true)]);
        tally.frame(0.4, 0.1, &[]);
        assert_eq!(tally.lasted.len(), 1);
        assert!((tally.lasted[0] - 0.3).abs() < 1e-9);
        assert!((tally.held[&Waits::Queue] - 0.2).abs() < 1e-9);
        assert!((tally.held[&Waits::Search] - 0.1).abs() < 1e-9);
        let line = tally.line();
        assert!(
            line.contains("late for p50/p90/p99/max 300/300/300/300 ms (1 nodes)"),
            "{line}"
        );
        assert!(line.contains("search 33%"), "{line}");
        assert!(line.contains("frames with none in view 60%"), "{line}");
    }

    #[test]
    fn a_node_is_as_far_off_as_its_nearest_point() {
        let node = NodeKey::new(1, [1, 0, 0]);
        assert_eq!(blocks_to(node, [40.0, 8.0, 8.0]), 0.0);
        assert_eq!(blocks_to(node, [0.0, 8.0, 8.0]), 32.0);
        assert_eq!(blocks_to(node, [29.0, 36.0, 8.0]), 5.0);
    }
}
