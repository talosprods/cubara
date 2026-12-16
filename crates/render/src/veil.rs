//! Nodes uploaded and not drawn: the veil (issue #465).
//!
//! After a jump the voxels' box opens from nothing, and the far terrain
//! stays drawn inside it until the voxels round the camera are complete
//! (`cubara`'s `streaming::opening_far_hole`). A node meshed beyond that
//! frontier used to be drawn as soon as it was uploaded, on ground the far
//! terrain was still drawing: two drawers of one piece of ground, and a far
//! quad's top standing in front of the finer voxels behind it. Such a node
//! is **veiled** instead: uploaded as it arrives, at the uploads' own pace,
//! and left out of the draw list until the caller lifts the veil -- in the
//! frame it hands that ground's far terrain to the voxels, so the two
//! change places in one frame and are never both drawn, nor neither.
//!
//! Which nodes, and when, is the caller's to say: this crate knows no box
//! and no frontier (Rule 3). It only keeps the set, leaves a veiled node
//! and its trees out of [`ChunkArena::prepare_veiled`]
//! (crate::ChunkArena::prepare_veiled) and
//! [`TreeArena::prepare_veiled`](crate::TreeArena::prepare_veiled) -- the
//! one cull each has -- and forgets a node that is gone.
//!
//! **A node's veil is what the caller last said of it, and every mesh
//! handed over says** ([`Renderer::apply_node_updates_veiled`]
//! (crate::Renderer::apply_node_updates_veiled) -> [`Veil::arrive`]): behind
//! the veil, or out from behind it. There is no handing a mesh over without
//! saying which, and that is what keeps this set and the caller's one. A
//! caller forgets a node it lets go, and this set forgets it only when it is
//! gone from the arena -- and a node can be back before it has gone: a
//! newer upload takes the place of its queued drop ([`crate::uploads`],
//! newest wins), or it is handed over again while it slides out
//! ([`crate::fade`]), and the drop never comes. A set that only ever heard
//! "veil this" kept such a node hidden for good: uploaded, never drawn, a
//! hole once the far terrain had given way there (the review of #510).
//! After that only [`Renderer::unveil_nodes`](crate::Renderer::unveil_nodes)
//! changes it, for the nodes the caller's frontier has reached, and
//! [`Renderer::veil_nodes`](crate::Renderer::veil_nodes), for drawn nodes
//! whose ground the far terrain draws again after a jump.
//!
//! **What it costs.** With nothing veiled -- every frame but those of a box
//! opening -- one test of an empty set per node the frustum holds, in each
//! of the two culls, and one per mesh handed over. While nodes are veiled,
//! a lookup instead; a veiled node's draws are not listed, so the frame
//! draws less, not more.

use std::collections::HashSet;

use crate::arena::NodeId;

/// The nodes that are uploaded and not drawn. Looked up by id and never
/// iterated, so its order reaches no result.
#[derive(Debug, Default)]
pub struct Veil {
    nodes: HashSet<NodeId>,
}

impl Veil {
    /// Leave `id` out of every frame from now on, whether it is uploaded
    /// yet or still on its way.
    pub fn veil(&mut self, id: NodeId) {
        self.nodes.insert(id);
    }

    /// Draw `id` again.
    pub fn unveil(&mut self, id: NodeId) {
        if !self.nodes.is_empty() {
            self.nodes.remove(&id);
        }
    }

    /// **A mesh of `id` is handed over, and says which it is**: `veiled`,
    /// uploaded and not drawn, or to be drawn -- whatever an earlier mesh
    /// of that id was, and whether or not that one has left the arena yet
    /// (the module's doc: it may never).
    pub fn arrive(&mut self, id: NodeId, veiled: bool) {
        if veiled {
            self.veil(id);
        } else {
            self.unveil(id);
        }
    }

    /// `id` is gone from the arena: the next node of that id starts shown.
    pub(crate) fn forget(&mut self, id: NodeId) {
        if !self.nodes.is_empty() {
            self.nodes.remove(&id);
        }
    }

    /// Nothing is veiled any more.
    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Whether `id` is left out of the frame.
    pub fn hides(&self, id: NodeId) -> bool {
        !self.nodes.is_empty() && self.nodes.contains(&id)
    }

    /// How many nodes are veiled.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: i32) -> NodeId {
        NodeId {
            level: 1,
            pos: [n, 0, 0],
        }
    }

    #[test]
    fn a_veiled_node_is_hidden_until_it_is_unveiled_or_gone() {
        let mut veil = Veil::default();
        assert!(!veil.hides(id(1)), "nothing is veiled to begin with");
        veil.veil(id(1));
        veil.veil(id(2));
        assert!(veil.hides(id(1)) && veil.hides(id(2)));
        assert!(!veil.hides(id(3)), "a node nobody veiled");
        veil.unveil(id(1));
        assert!(!veil.hides(id(1)) && veil.hides(id(2)));
        // Gone from the arena: the next node of that id is not hidden.
        veil.forget(id(2));
        assert!(!veil.hides(id(2)));
        assert!(veil.is_empty());
        veil.veil(id(4));
        veil.clear();
        assert_eq!(veil.len(), 0);
    }

    /// **The veil is what the latest mesh of a node said** (the review of
    /// #510): one handed over to be drawn is not hidden, though an earlier
    /// mesh of its id was veiled and never forgotten.
    #[test]
    fn a_mesh_handed_over_says_whether_its_node_is_veiled() {
        let mut veil = Veil::default();
        veil.arrive(id(1), true);
        veil.arrive(id(2), true);
        veil.arrive(id(3), false);
        assert!(veil.hides(id(1)) && veil.hides(id(2)) && !veil.hides(id(3)));
        // Back before it was forgotten, to be drawn this time.
        veil.arrive(id(1), false);
        assert!(!veil.hides(id(1)), "still hidden by its earlier mesh");
        assert!(veil.hides(id(2)), "another node's veil went with it");
        // And the other way: drawn before, veiled now.
        veil.arrive(id(3), true);
        assert!(veil.hides(id(3)));
        assert_eq!(veil.len(), 2);
    }
}
