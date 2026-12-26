//! Node meshing — synchronous and backgrounded.
//!
//! Worldgen + greedy meshing is the CPU-heavy part of streaming a node in, and
//! doing it on the main thread means every streaming update stalls the frame (a
//! visible hitch). [`MeshPool`] moves that work onto a pool of worker threads:
//! the caller *requests* a node, the workers generate + mesh it, and finished
//! [`BuiltNode`]s are drained each frame and handed to a renderer (the only step
//! that needs the GPU, and therefore the only step that lives outside this
//! crate). [`mesh_region`] is the synchronous equivalent for callers that build
//! a whole scene in one shot and don't need a worker pool (headless bench,
//! screenshot, golden-image tests).
//!
//! This lives in `cubara-world`, not `cubara-render`, because it is pure CPU
//! work on chunk/node data (`docs/PHASE1_ARCHITECTURE.md` §1) — the renderer's
//! inputs are meshes, origins and a camera, nothing that knows what a `World`
//! or a `NodeKey` is. See issue #38's tracking arc, sub-issue #110.

use std::collections::{BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use cubara_voxel::{
    build_node_bounded, Aabb, Beside, BlockId, BlockRegistry, ChunkCoord, Envelope, LateCover,
    LightPass, Mesh, MeshContext, MeshLight, MorphColumns, NodeChunk, ParentFaces, ParentView,
    Torch, WallLayers, MAX_LIGHT,
};

use crate::coarse_light::CellTop;
use crate::light::FactsCache;
use crate::node::{desired_nodes, node_dist_sq, NodeKey, RingSchedule};
use crate::node_light::{node_light, Around, NodeLight};
use crate::worldgen::{wood::SQUARE, TreeSite};
use crate::{TerrainBlocks, WorldSnapshot};

/// A meshed node's geometry, ready to hand to a renderer: the triangle mesh
/// (node-local, §5.2 -- placing it is a GPU-side per-node origin add), its
/// node-local bounds for frustum culling, and the origin/scale pair a vertex
/// shader needs to do that placement (§5.2/§5.3).
///
/// Nothing in here is an absolute `f32` position (issue #379): the origin is
/// the integer block it is, and the bounds are relative to it, so a renderer
/// re-expresses them against its render anchor with one exact integer
/// subtraction and no `f32` round trip through world space.
pub struct NodeGeometry {
    pub mesh: Mesh,
    /// The mesh's bounds **relative to `origin`**, in blocks.
    pub local_aabb: Aabb,
    /// The node's minimum-corner block ([`NodeKey::world_origin`]): kept as
    /// the integer it is, so the renderer's render anchor (issue #379) is
    /// subtracted from it exactly.
    pub origin: [i32; 3],
    pub scale: f32,
    /// What the node draws over its tops when it is drawn late (issue #423;
    /// `docs/PHASE3_ARCHITECTURE.md` §9.25): the cover pass's own copy of
    /// the corners of every top face that rises
    /// ([`cubara_voxel::LateCover`]), 88 bytes a top. Read off the mesher's
    /// whole quads, before `mesh` is made watertight. Empty at level 0 and
    /// for a node none of whose tops rise.
    pub late_cover: LateCover,
}

impl NodeGeometry {
    /// The bounds in world space -- `local_aabb` moved to `origin` -- for a
    /// CPU-side consumer that frames or culls in absolute coordinates
    /// (`--bench`'s orbit, the LOD probe). Exact below 2^24 blocks; a
    /// renderer should not use this but subtract its anchor from `origin`.
    pub fn world_aabb(&self) -> Aabb {
        self.local_aabb.at_block(self.origin)
    }
}

/// A finished meshing job: the node and its geometry — or `None` if it was empty
/// (still reported so the caller marks it resident and stops re-requesting).
pub struct BuiltNode {
    pub node: NodeKey,
    pub geometry: Option<NodeGeometry>,
    /// The node's water (issue #341): the other mesh of the same pass over
    /// the same blocks, node-local like `geometry`'s and placed at the same
    /// origin ([`NodeKey::world_origin`]) at a scale of 1. `None` where the
    /// node has no water face -- and `Some` beside a `geometry` of `None`
    /// for a node of open sea above its bed, which draws nothing else.
    pub water: Option<Mesh>,
    /// What air joins inside each of the node's sub-blocks, for visibility
    /// culling ([`crate::visibility`]). Worked out from the same blocks the mesh
    /// was, in the same job, so the two can never describe different contents.
    /// An empty node joins everything.
    pub links: crate::visibility::NodeLinks,
    /// Trees `node`'s footprint grows (issue #332, R2 decision 1), standing
    /// on their own drawn top -- empty at level 0 (real voxel trees already
    /// mesh into `geometry`) and whenever `geometry` is `None` (nothing is
    /// drawn here at all, so nothing stands on it either).
    pub trees: Vec<NodeTree>,
}

/// One tree a coarse node draws as an instance (issue #433): its site,
/// standing on the cell of the node that draws the ground under its trunk
/// ([`WorldGen::node_trees`](crate::WorldGen::node_trees): its own trunk
/// height and canopy, its base on that cell's top), and how far the
/// distance morph moves it at the end of the node's band, in blocks.
///
/// `morph` **is the move of the ground under its trunk**: the column of the
/// node's [`MorphColumns`] that holds the trunk, its target minus its top --
/// the number the mesher bakes into that column's top face. So the tree
/// rides the ground it stands on through the band, and stands where the
/// next level stands it when the ring edge swaps them; before #433 it stayed
/// put while the ground moved, and jumped at the swap. Zero where the column
/// does not morph, and at a level that does not ([`crate::morph::MORPH_LEVELS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeTree {
    pub site: TreeSite,
    pub morph: i32,
    /// How far the tree sweeps up when its node is drawn late (issue #423;
    /// `docs/PHASE3_ARCHITECTURE.md` §9.25): the envelope of the cell its
    /// trunk stands on (`WorldSnapshot::cell_envelope`, what the node's top
    /// face there rises to) less the top it stands on, in blocks. No finer
    /// level stands the tree higher than that.
    pub rise: i32,
    /// How far the tree sweeps **down** when its node is drawn late (the
    /// review of 2026-12-09 on #484): the top it stands on less the lowest
    /// column of its trunk's cell (`WorldSnapshot::cell_floor`), in blocks.
    /// The same site at a finer level stands on that level's top for its
    /// cell -- a mean of fewer columns, on a slope as often under this
    /// node's as over it -- and no finer level stands it lower than the
    /// cell's lowest column. Swept up alone, the late tree left a finer
    /// tree's lowest leaves bare wherever that one stood lower.
    pub drop: i32,
    /// A tree at a level that draws it as the fewer boxes of its two models
    /// (`docs/BIOMES.md` §8.3); never in a world without woods.
    pub boxes: bool,
}

/// The trees `node` draws as instances ([`NodeTree`]), their morph read off
/// `columns` -- the node's own [`MorphColumns`], the ones its mesh is built
/// with -- and their rise and drop off `envelope` -- the node's own
/// ([`NodeChunk::envelope`], what its top faces rise to, and its cells'
/// lowest columns) -- or each worked out here where it is not given.
pub fn node_trees(
    world: &WorldSnapshot,
    node: NodeKey,
    blocks: TerrainBlocks,
    columns: Option<&MorphColumns>,
    envelope: Option<&Envelope>,
) -> Vec<NodeTree> {
    let mut sites = world.node_trees(node, blocks);
    // A tree of a wood is drawn by one node, the one that draws the ground under it.
    // (The game's few trees by every node of their column that draws anything.)
    if world.worldgen().wood().is_some() {
        let floor = node.world_origin()[1];
        let rows = floor..floor + node.extent_chunks() * cubara_voxel::Chunk::SIZE as i32;
        sites.retain(|site| rows.contains(&(site.base - 1)));
    }
    if sites.is_empty() {
        return Vec::new();
    }
    let own;
    let columns = match columns {
        Some(c) => Some(c),
        None => {
            own = crate::morph::tree_columns(world, node, blocks);
            own.as_ref()
        }
    };
    let w = node.extent_chunks();
    let [ox, oy, oz] = node.world_origin();
    sites
        .into_iter()
        .map(|site| {
            let morph = columns.map_or(0, |c| {
                let (cx, cz) = ((site.x - ox).div_euclid(w), (site.z - oz).div_euclid(w));
                let [top, target, _, _] = c.at(cx, cz);
                // The column's rows are the node's block rows: its top row
                // is the tree's base, whatever node of the column asks.
                debug_assert_eq!(
                    top + oy,
                    site.base,
                    "the tree at ({}, {}) does not stand on its column's top",
                    site.x,
                    site.z
                );
                target - top
            });
            // The face row over the highest column of the trunk's cell, in
            // the node's rows (its top + 1), as the node's top face there
            // rises to it.
            let (cx, cz) = ((site.x - ox).div_euclid(w), (site.z - oz).div_euclid(w));
            let face = envelope.map_or_else(
                || world.cell_envelope(ox + cx * w, oz + cz * w, w) + 1,
                |e| e.row(cx, cz) + oy,
            );
            let rise = (face - site.base).max(0);
            // And the face row over the cell's lowest column: where the
            // same tree stands at most this far under this node's.
            let floor = envelope.map_or_else(
                || world.cell_floor(ox + cx * w, oz + cz * w, w) + 1,
                |e| e.floor(cx, cz) + oy,
            );
            let drop = (site.base - floor).max(0);
            NodeTree {
                site,
                morph,
                rise,
                drop,
                boxes: world.worldgen().as_fewer_boxes(node.level),
            }
        })
        .collect()
}

/// Generate `node` once, and both mesh it and work out what it joins -- what a
/// meshing job produces.
pub fn build_node(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
) -> BuiltNode {
    build_node_lit(world, registry, layer_of, node, blocks, None)
}

/// [`build_node`] in the light of the world (`docs/LIGHT.md`): `land` is what
/// its land is to light, kept for everybody who asks ([`FactsCache`]). With
/// `None` there is no light to work out and every face is as bright as under
/// the open sky, which is [`build_node`] and the game with `--light off`.
pub fn build_node_lit(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    land: Option<&FactsCache>,
) -> BuiltNode {
    let parents = |parent| parent_faces(world, registry, layer_of, parent, blocks);
    build_node_with(
        world,
        registry,
        layer_of,
        node,
        blocks,
        Some(&parents),
        land,
    )
}

/// [`build_node_lit`], with what other jobs have worked out already from
/// `cache`: what the [`MeshPool`]'s workers do. Without `morph`, the mesh has
/// nothing of the morph in it, for a renderer that draws every level at its
/// own heights (issue #492): no parent to generate and mesh, and no quad cut
/// where the parent's cells end. The light is the same with it and without.
#[allow(clippy::too_many_arguments)]
pub fn build_node_shared(
    world: &Arc<WorldSnapshot>,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    cache: &JobCache,
    morph: bool,
    land: Option<&FactsCache>,
) -> BuiltNode {
    let parents = |parent| {
        cache.parents.get(world, parent, || {
            parent_faces(world, registry, layer_of, parent, blocks)
        })
    };
    let parents = morph.then_some(&parents as &Parents);
    if world.is_certainly_sky(node, blocks) {
        return build_node_in(world, registry, layer_of, node, blocks, parents, land);
    }
    let over = world.over_ground(cache.grounds.get(world, node), node);
    build_node_in(&over, registry, layer_of, node, blocks, parents, land)
}

/// The faces of a parent node, indexed, for the colour morph: made by
/// [`parent_faces`], or read from a [`ParentCache`].
type Parents<'a> = dyn Fn(NodeKey) -> Option<Arc<cubara_voxel::ParentFaces>> + 'a;

fn build_node_with(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    parents: Option<&Parents>,
    land: Option<&FactsCache>,
) -> BuiltNode {
    // **One tile for the whole job** (the cold start of the maps' world): the
    // columns the node, its morph, its borders and its parent read are fitted
    // once, not one at a time. A node in the sky reads none.
    let tiled;
    let world = if world.is_certainly_sky(node, blocks) {
        world
    } else {
        tiled = world.tiled_for(node);
        &tiled
    };
    build_node_in(world, registry, layer_of, node, blocks, parents, land)
}

/// [`build_node_with`] over `world` as it is: tiled or not, the same node
/// (the ground is the same at every column).
#[allow(clippy::too_many_arguments)]
fn build_node_in(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    parents: Option<&Parents>,
    land: Option<&FactsCache>,
) -> BuiltNode {
    let chunk = world.node_over(node, blocks, |chunk| match land {
        Some(land) => Arc::unwrap_or_clone(land.unedited(world, chunk)),
        None => world.unedited_chunk(chunk, blocks),
    });
    let links = crate::visibility::node_links(chunk.as_ref(), registry);
    // Worked out once: the mesh bakes them, and the trees ride them.
    let columns = chunk
        .as_ref()
        .and_then(|_| morph_columns(world, node, blocks, parents?));
    let (geometry, water) = chunk.as_ref().map_or((None, None), |c| {
        let columns = columns.as_ref();
        mesh_chunk_with(world, registry, layer_of, node, blocks, c, columns, land)
    });
    // Both halves of this guard are belt-and-braces, not load-bearing on
    // their own, which is why neither has a dedicated test here (found by
    // `check-tests-can-fail.sh`, recorded rather than chased): `node.level
    // >= 1` is redundant with `World::node_trees`'s own `level == 0` check,
    // and `geometry.is_some()` only skips wasted computation for a node
    // nothing will draw -- `to_meshed_node` (cubara-app) discards `trees`
    // right along with a `None` geometry anyway, so computing it here for a
    // sky node would be silently thrown away, not wrong.
    let trees = if node.level >= 1 && geometry.is_some() {
        let envelope = chunk.as_ref().and_then(|c| c.envelope());
        node_trees(world, node, blocks, columns.as_ref(), envelope.as_ref())
    } else {
        Vec::new()
    };
    BuiltNode {
        node,
        links,
        geometry,
        water,
        trees,
    }
}

/// Put a batch of finished mesh jobs into a fixed order — ascending
/// `NodeKey` — before anything uploads them.
///
/// Worker threads finish jobs in whatever order the OS happens to schedule
/// them, which is not the same order every run, and a GPU arena's suballocator
/// is typically first-fit: whichever job is applied first claims the earliest
/// free slot. Left unsorted, the arena's slab layout — which node ends up at
/// which GPU offset — would depend on thread timing instead of world state
/// (issue #83). Sorting first makes it depend on world state alone, which is
/// `ARCHITECTURE.md` Rule 1's requirement that a parallel step's results are
/// merged in a fixed order. `NodeKey`'s `Ord` is total and fixed (level then
/// pos) for exactly this reason.
pub fn sort_batch(mut batch: Vec<BuiltNode>) -> Vec<BuiltNode> {
    batch.sort_by_key(|b| b.node);
    batch
}

/// Generate + mesh `node`'s content against `world`, resolving textures via
/// `registry`/`layer_of` — the synchronous building block both the worker pool
/// ([`MeshPool`]) and the whole-region helper ([`mesh_region`]) share.
///
/// The opaque geometry: what a census, a probe or a study of the ground
/// reads. A node's water is beside it in [`build_node`]'s [`BuiltNode`].
pub fn mesh_node(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
) -> Option<NodeGeometry> {
    mesh_node_with(world, registry, layer_of, node, blocks, true)
}

/// [`mesh_node`] in the light of the world ([`build_node_lit`]): what a
/// census counts the light's cost in quads on.
pub fn mesh_node_lit(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    land: Option<&FactsCache>,
) -> Option<NodeGeometry> {
    let chunk = world.node_at(node, blocks)?;
    let parents = |parent| parent_faces(world, registry, layer_of, parent, blocks);
    let columns = morph_columns(world, node, blocks, &parents);
    let columns = columns.as_ref();
    mesh_chunk_with(
        world, registry, layer_of, node, blocks, &chunk, columns, land,
    )
    .0
}

/// [`mesh_node`], with the distance morph baked in or not (issue #380's
/// study): `false` is the mesh as it was before the morph, which a census
/// counts the morph's cost against.
pub fn mesh_node_with(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    morph: bool,
) -> Option<NodeGeometry> {
    let chunk = world.node_at(node, blocks)?;
    let parents = |parent| parent_faces(world, registry, layer_of, parent, blocks);
    let columns = morph
        .then(|| morph_columns(world, node, blocks, &parents))
        .flatten();
    mesh_chunk_with(
        world,
        registry,
        layer_of,
        node,
        blocks,
        &chunk,
        columns.as_ref(),
        None,
    )
    .0
}

/// [`mesh_node`]'s faces as the mesher makes them, before the watertight
/// pass ([`Watertight`]): whole quads, the morph baked in. What a census
/// or a study draws each variant from ([`Watertight::drawn`]), so the
/// variants are weighed on one meshing.
pub fn mesh_node_faces(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
) -> Option<NodeGeometry> {
    let chunk = world.node_at(node, blocks)?;
    let parents = |parent| parent_faces(world, registry, layer_of, parent, blocks);
    let columns = morph_columns(world, node, blocks, &parents);
    mesh_faces_with(
        world,
        registry,
        layer_of,
        node,
        blocks,
        &chunk,
        columns.as_ref(),
        None,
    )
    .0
}

/// The distance morph's columns for `node` ([`crate::morph::node_columns`]),
/// with its parent's faces for the colour morph; `None` at a level that
/// does not morph.
fn morph_columns(
    world: &WorldSnapshot,
    node: NodeKey,
    blocks: TerrainBlocks,
    parents: &Parents,
) -> Option<MorphColumns> {
    crate::morph::node_columns(world, node, blocks).map(|mut c| {
        let parent = node.parent();
        let (p, o) = (parent.world_origin(), node.world_origin());
        c.parent = parents(parent)
            .map(|faces| ParentView::new(faces, [o[0] - p[0], o[1] - p[1], o[2] - p[2]]));
        c
    })
}

/// What lies beside a node, for the ambient occlusion across its border
/// (issue #430): a block's face is shaded the same wherever a node border
/// runs, so the mesher is told what the neighbour holds at the cells its
/// corners read. **The one place that is decided**: the game's meshing
/// ([`mesh_node`]) and the consistency harness that holds it to the height
/// field both take it from here.
///
/// Coordinates are the node's lattice's, one step outside it on one axis or
/// several (a corner diagonal to the node).
///
/// - **Level 0** reads the world's own blocks, edits and trees included, as
///   the neighbouring chunk holds them.
/// - **A coarse level** reads what a neighbour *of its own level* draws there
///   (the rule [`border_samples`] decides covering by: the ground's cell top
///   and rows). Which level the neighbour really is depends on the camera,
///   which a mesh built once cannot know; at rest, rings are the same level
///   across most of a border, and a node is shaded as if all were.
///
/// **And for the node's water** (issue #341): whether the cell beside a cell
/// of water at its border is more water, a bank, or open
/// ([`beside`](Self::beside)) -- by the same reading, a neighbour of the
/// node's own level. Water shows a face only toward what is open, so this is
/// what keeps a sea from being cut into sheets at every node border. Where
/// the neighbour is really drawn a level finer or coarser and the two levels
/// disagree at a shore, a side of the water may be missing or drawn against
/// the bank; its surface is never decided here unless water is stacked
/// across a node's top, which generated water is not.
///
/// Each cell is looked up once -- a corner asks the same few cells again and
/// again.
pub struct NeighbourBlocks<'a> {
    world: &'a WorldSnapshot,
    registry: &'a BlockRegistry,
    node: NodeKey,
    blocks: TerrainBlocks,
    /// What was found at each cell a face of the node is shaded from
    /// ([`slot`](Self::slot)), layer by layer (`y` outer, then `z`); `None`
    /// for one not asked yet. With it, whether light passes the cell: a
    /// leaf is solid and light passes it.
    seen: Vec<std::cell::Cell<Option<(Beside, bool)>>>,
    /// The highest water there may be in and round a node of level 0
    /// ([`WorldSnapshot::highest_water_beside`]), once it was asked.
    highest_water: std::cell::OnceCell<i32>,
    ground: std::cell::RefCell<BorderGround>,
}

impl<'a> NeighbourBlocks<'a> {
    pub fn new(
        world: &'a WorldSnapshot,
        registry: &'a BlockRegistry,
        node: NodeKey,
        blocks: TerrainBlocks,
    ) -> Self {
        let layers = (border_rows(node) + 2 * shade_rows(node)) as usize;
        Self {
            world,
            registry,
            node,
            blocks,
            seen: vec![std::cell::Cell::new(None); layers * RING_CELLS * RING_CELLS],
            highest_water: std::cell::OnceCell::new(),
            ground: std::cell::RefCell::new(BorderGround::around(node)),
        }
    }

    /// Whether the neighbour is solid at lattice cell `(gx, gy, gz)` outside
    /// the node.
    pub fn solid(&self, gx: i32, gy: i32, gz: i32) -> bool {
        self.beside(gx, gy, gz) == Beside::Solid
    }

    /// What the neighbour holds at lattice cell `(gx, gy, gz)` outside the
    /// node: a solid block, water, or neither.
    pub fn beside(&self, gx: i32, gy: i32, gz: i32) -> Beside {
        let g = [gx, gy, gz];
        debug_assert!(
            self.slot(g).is_some(),
            "no face of {:?} is shaded from {g:?}",
            self.node
        );
        self.found(g).0
    }

    /// [`beside`](Self::beside) for the faces of the node's own water. In a row over that
    /// they ask of a cell only whether it is water, and at the sea's surface they do so of
    /// every cell round every chunk: over the highest there can be nobody looks.
    pub fn beside_water(&self, gx: i32, gy: i32, gz: i32) -> Beside {
        let highest = || self.world.highest_water_beside(self.node);
        let y = self.node.world_origin()[1] + gy;
        if self.node.level == 0 && y > *self.highest_water.get_or_init(highest) {
            return Beside::Open;
        }
        self.beside(gx, gy, gz)
    }

    /// Whether light passes the lattice cell `(gx, gy, gz)` outside the node
    /// (`docs/LIGHT.md` §4.1): what a face's light is the mean of (§6.1).
    /// Any row of a column beside the node can be asked: the coarse levels'
    /// light climbs to find a way out (§5.4).
    pub fn passes_light(&self, gx: i32, gy: i32, gz: i32) -> bool {
        self.found([gx, gy, gz]).1
    }

    /// What is at `g`, and whether light passes it: looked up once for a
    /// cell a face is shaded from, each time for any other.
    fn found(&self, g: [i32; 3]) -> (Beside, bool) {
        let Some(slot) = self.slot(g) else {
            return self.look_up(g);
        };
        if let Some(found) = self.seen[slot].get() {
            return found;
        }
        let found = self.look_up(g);
        self.seen[slot].set(Some(found));
        found
    }

    /// **Where the bare land ends over the lattice's cell `(x, z)`, as the neighbours at
    /// another level of detail draw it: its ground or its water, the lowest there is.** Those
    /// are the cell of the level above that holds it, and the cells of the level below that
    /// touch the node there ([`border_samples`]). A face that rock of the node's own level
    /// covers is seen over that ground, and lit by it (`NodeLight::covered`).
    pub(crate) fn lowest_top(&self, x: i32, z: i32) -> i32 {
        let (g, level, w) = ([x, 0, z], self.node.level, self.node.extent_chunks());
        let [ox, _, oz] = self.node.world_origin();
        let mut ground = self.ground.borrow_mut();
        let mut top = |[dx, dz]: [i32; 2], at: u32| {
            let (x, z) = (ox + x * w + dx, oz + z * w + dz);
            if at == 0 {
                let column = self.world.column(x, z);
                return column.water_top.map_or(column.top, |w| w.max(column.top));
            }
            CellTop::from(&ground.cell(self.world, x, z, at).ground).bare()
        };
        let above = top([0, 0], level + 1);
        if level == 0 {
            return above;
        }
        let half = w / 2;
        [[0, 0], [half, 0], [0, half], [half, half]]
            .into_iter()
            .filter(|finer| side_of(g).is_none() || finer_halves(g, half).contains(finer))
            .map(|finer| top(finer, level - 1))
            .fold(above, i32::min)
    }

    /// Where [`seen`](Self::seen) keeps the cell `g`: across the ground one
    /// step around the node, up and down as many rows as a shade reaches
    /// ([`shade_rows`]). `None` beyond.
    fn slot(&self, g: [i32; 3]) -> Option<usize> {
        let below = shade_rows(self.node);
        let layers = border_rows(self.node) + 2 * below;
        let across = RING_CELLS as i32;
        let (x, y, z) = (g[0] + 1, g[1] + below, g[2] + 1);
        ((0..across).contains(&x) && (0..layers).contains(&y) && (0..across).contains(&z))
            .then(|| ((y * across + z) * across + x) as usize)
    }

    fn look_up(&self, g: [i32; 3]) -> (Beside, bool) {
        let (level, origin) = (self.node.level, self.node.world_origin());
        // The lattice's cells: `2^level` blocks wide and deep, one block tall
        // at every level (`NodeChunk::mesh_dims`).
        let w = self.node.extent_chunks();
        let step = [w, self.node.drawn_row_blocks(), w];
        let p: [i32; 3] = std::array::from_fn(|k| origin[k] + g[k] * step[k]);
        if level > 0 {
            // A coarse lattice holds ground and water, and no leaf.
            let beside = self.ground.borrow_mut().beside(self.world, p, level);
            return (beside, beside != Beside::Solid);
        }
        let block = self.world.unnamed_block_at(p, self.blocks);
        let beside = if self.registry.is_solid(block) {
            Beside::Solid
        } else if self.registry.is_water(block) {
            Beside::Water
        } else {
            Beside::Open
        };
        (beside, self.registry.light(block).0 != LightPass::Opaque)
    }
}

/// Mesh `node` from its already generated blocks.
///
/// `scale` is always 1.0 now (R1b, issue #327 decision 3): a level-0
/// `Chunk`'s positions were already node-local blocks (its own cell is 1
/// block), and a coarse node's mesh now bakes its own per-axis `[2^level, v,
/// 2^level]` scale straight into its vertex positions
/// ([`cubara_voxel::AnisoChunk::build_mesh_with_neighbours`]) instead of
/// leaving a single scalar for the GPU's `node_origins.w` to multiply by --
/// which a single scalar couldn't represent anyway, once the vertical cell
/// stopped matching the horizontal one.
///
/// The distance morph is baked in where `columns` gives it ([`morph_columns`]:
/// the node's level morphs, and the parent's faces are the colour morph's
/// source, `docs/PHASE3_ARCHITECTURE.md` §9.6); `None` meshes it as built.
///
/// **A coarse node is drawn watertight** ([`cubara_voxel::watertight`],
/// issue #469, `docs/PHASE3_ARCHITECTURE.md` §9.18), as far as this build's
/// [`WATERTIGHT`] goes: one seal direction for every copy of a vertex in a
/// plane of faces the morph leaves still, and, where it splits, no
/// T-junction between two of them either; where the morph is at rest, the
/// same over every face with area. Level 0 is drawn as the mesher makes it
/// (§9.18 says why, and what it would cost).
///
/// The node's water comes out of the same pass, beside the geometry
/// ([`BuiltNode::water`]), as the mesher makes it: the watertight pass is
/// the opaque mesh's.
#[allow(clippy::too_many_arguments)]
fn mesh_chunk_with(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    chunk: &NodeChunk,
    columns: Option<&MorphColumns>,
    land: Option<&FactsCache>,
) -> (Option<NodeGeometry>, Option<Mesh>) {
    let (geometry, water) = mesh_faces_with(
        world, registry, layer_of, node, blocks, chunk, columns, land,
    );
    let geometry = geometry.map(|mut geometry| {
        // What its top faces rise to when it is drawn late (issue #423, §9.25):
        // the envelope its generation worked out (`AnisoChunk::with_envelope`),
        // and the cover's own copy of the corners of the tops that rise. Read
        // off the mesher's whole quads, here, before the watertight pass turns
        // their corner bits into seal directions and fans the ones it splits;
        // `LateCover::of` reads neither, so the order is not what keeps it
        // right (`the_cover_is_the_whole_quads_whatever_the_watertight_pass_split`).
        if let Some(envelope) = chunk.envelope() {
            let walls = WallLayers::of(registry, layer_of);
            geometry.late_cover = LateCover::of(&geometry.mesh, &envelope, &walls);
        }
        geometry.mesh = WATERTIGHT.drawn(node.level, geometry.mesh);
        geometry
    });
    (geometry, water)
}

/// How far the watertight pass goes on a coarse node's mesh (issue #469,
/// `docs/PHASE3_ARCHITECTURE.md` §9.18). **A measurement switch, not a
/// setting**: the build draws by one of them, [`WATERTIGHT`], and the
/// others are built to be flown and benched against it.
///
/// Every one gives each copy of a vertex in a plane of still faces one seal
/// direction -- what closes the shared vertices #469's level-3 eyes opened
/// at -- and every copy in a plane of faces with area one more for where
/// the morph is at rest (`Vertex::with_rest_corner`: #469's third eye).
/// They differ in the T-junctions they split
/// ([`cubara_voxel::watertight::Split`]), each one vertex and one triangle
/// more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watertight {
    /// One seal direction per plane vertex, no T-junction split: not a
    /// triangle more, and some T-junctions left with no overlap at all.
    Seal,
    /// [`Seal`](Self::Seal), and the T-junctions it leaves short of the
    /// overlap the mesher's own push gave them split, at every coarse level:
    /// every T-junction left keeps the overlap main gives it.
    SplitWeakened,
    /// [`Seal`](Self::Seal), and every T-junction of level 3 split -- where
    /// most of them are, on the risers of the coarsest level.
    SplitLevel3,
    /// [`Seal`](Self::Seal), and every T-junction of every coarse level
    /// split: watertight in every still plane by construction.
    SplitAll,
}

impl Watertight {
    /// The T-junctions this variant splits at a coarse `level`.
    pub const fn split(self, level: u32) -> cubara_voxel::watertight::Split {
        use cubara_voxel::watertight::Split;
        match self {
            Self::Seal => Split::Never,
            Self::SplitWeakened => Split::Weakened,
            Self::SplitLevel3 if level >= 3 => Split::Always,
            Self::SplitLevel3 => Split::Never,
            Self::SplitAll => Split::Always,
        }
    }

    /// `mesh`, a `level` node's faces as the mesher makes them, as this
    /// variant draws them: level 0 unchanged, a coarse level through
    /// [`cubara_voxel::watertight()`].
    pub fn drawn(self, level: u32, mesh: Mesh) -> Mesh {
        if level == 0 {
            return mesh;
        }
        cubara_voxel::watertight(&mesh, self.split(level))
    }
}

/// The variant this build draws by: [`Watertight::SplitWeakened`], unless
/// built with one of the features `watertight-seal`, `watertight-split-l3`
/// or `watertight-split-all` (`cargo build --release --features
/// watertight-split-all`), so the variants can be flown and benched against
/// each other. Fixed at build time, like [`crate::TOP_RULE`].
///
/// **Why this one** (§9.18): it is the cheapest that closes #469's eyes.
/// [`Watertight::Seal`] costs nothing and opens new holes -- at the down
/// eye itself, and at T-junctions seen from any angle. What
/// [`Watertight::SplitAll`] closes beyond it are the T-junctions left with
/// main's overlap, which open only seen within a degree or so of edge-on,
/// as main's do; for that it draws three to four times the triangles
/// (+5.15% and +6.10% at the gate's ground and hill eyes, against +1.15%
/// and +1.88%).
pub const WATERTIGHT: Watertight = if cfg!(feature = "watertight-seal") {
    Watertight::Seal
} else if cfg!(feature = "watertight-split-l3") {
    Watertight::SplitLevel3
} else if cfg!(feature = "watertight-split-all") {
    Watertight::SplitAll
} else {
    Watertight::SplitWeakened
};

/// [`mesh_chunk_with`]'s faces as the mesher makes them -- whole quads, as
/// a parent's are read for the colour morph ([`parent_faces`]): the same
/// surface, shaded the same, as the watertight mesh drawn of it. And the
/// node's water mesh, from the same pass.
#[allow(clippy::too_many_arguments)]
fn mesh_faces_with(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    node: NodeKey,
    blocks: TerrainBlocks,
    chunk: &NodeChunk,
    columns: Option<&MorphColumns>,
    land: Option<&FactsCache>,
) -> (Option<NodeGeometry>, Option<Mesh>) {
    let ctx = MeshContext { registry, layer_of };
    let origin = node.world_origin();
    let scale = 1.0f32;
    let neighbours = NeighbourBlocks::new(world, registry, node, blocks);
    // The ground both ask about is the same cells' (a coarse node's border
    // is read for covering and for shading alike): made once.
    let ground = &neighbours.ground;
    // What stands in the node, and past its border in the world.
    let block = |p: [i32; 3]| {
        let size = cubara_voxel::Chunk::SIZE as i32;
        if p.iter().all(|v| (0..size).contains(v)) {
            let [x, y, z] = p.map(|v| v as usize);
            return chunk.get(x, y, z);
        }
        let at: [i32; 3] = std::array::from_fn(|k| origin[k] + p[k]);
        world.unnamed_block_at(at, blocks)
    };
    let springs = with_springs_running(world, registry, node, chunk, block);
    let told = springs.as_ref().unwrap_or(chunk);
    let greens = land.and_then(|land| in_their_greens(world, registry, node, told, blocks, land));
    let covered = |gx, gy, gz| border_samples(world, node, blocks, ground, [gx, gy, gz], Want::All);
    // Where a skirt may be needed: beside a neighbour that may be solid, and in
    // a chunk only over its own rock. Where the chunk has air there itself, a
    // neighbour that is solid beside that air draws its own face to it, at
    // whichever level it is, so there is no crack to close and the strip would
    // hang in the open: a slab under each step of a cave's roof on a border.
    let may_be_solid = |gx: i32, gy: i32, gz: i32| {
        let size = cubara_voxel::Chunk::SIZE as i32;
        let hangs = node.level == 0 && {
            let [x, y, z] = [gx, gy, gz].map(|v| v.clamp(0, size - 1) as usize);
            !blocks.is_solid(chunk.get(x, y, z))
        };
        !hangs && border_samples(world, node, blocks, ground, [gx, gy, gz], Want::Any)
    };
    // The light its faces stand in (`docs/LIGHT.md` §6.1), where there is
    // light to work out: asked for cell by cell, and only for the cells a
    // face reads.
    let light = land.map(|land| {
        let around = Around {
            world,
            registry,
            node,
            chunk,
            neighbours: &neighbours,
        };
        node_light(around, land)
    });
    let cell = |x: i32, y: i32, z: i32| light.as_ref().and_then(|l| l.cell(x, y, z));
    let in_the_ground = |x: i32, y: i32, z: i32| {
        let light = light.as_ref().expect("asked of a node that has light");
        light.covered(x, y, z)
    };
    let lit = match &light {
        None => MeshLight::FULL,
        Some(NodeLight::Uniform(all)) => MeshLight::Uniform(*all),
        Some(_) => MeshLight::Cells {
            cell: &cell,
            covered: &in_the_ground,
        },
    };
    let built = build_node_bounded(
        greens.as_ref().unwrap_or(told),
        &ctx,
        covered,
        may_be_solid,
        |gx, gy, gz| neighbours.solid(gx, gy, gz),
        |gx, gy, gz| neighbours.beside_water(gx, gy, gz),
        columns,
        lit,
    );
    let torches = torches_of(world, node, blocks, light.as_ref());
    let faces = built.opaque.or_else(|| {
        // A torch against a wall that is the next chunk's: nothing but it here.
        (!torches.is_empty()).then(|| (Mesh::default(), Aabb::NOTHING))
    });
    let geometry = faces.map(|(mesh, local_aabb)| NodeGeometry {
        mesh: Mesh { torches, ..mesh },
        local_aabb,
        origin,
        scale,
        late_cover: LateCover::default(),
    });
    let mut water = built.water;
    if built.runs {
        cubara_voxel::stream::lay(water.get_or_insert_default(), registry, block, lit);
    }
    (geometry, water.filter(|w| !w.indices.is_empty()))
}

/// The torches that stand in `node`, each with the daylight in its block:
/// blocks the mesher draws no face of. None on a coarse level, which shows no
/// block a player put (and whose mesh is made anew by the watertight pass,
/// which knows of no torch).
fn torches_of(
    world: &WorldSnapshot,
    node: NodeKey,
    blocks: TerrainBlocks,
    light: Option<&NodeLight>,
) -> Vec<Torch> {
    if node.level > 0 {
        return Vec::new();
    }
    let origin = node.world_origin();
    let coord = ChunkCoord::new(node.pos[0], node.pos[1], node.pos[2]);
    let torches = world.torches_in(coord, blocks).map(|(at, on)| {
        let at: [i32; 3] = std::array::from_fn(|k| at[k] - origin[k]);
        let sky = light.map_or(MAX_LIGHT, |light| {
            light.cell(at[0], at[1], at[2]).map_or(0, |cell| cell.sky)
        });
        Torch {
            at: at.map(|v| v as u8),
            on,
            sky,
        }
    });
    torches.collect()
}

/// `chunk` with every spring in it as water that runs, for the greedy pass: it
/// leaves what runs to the sheet, and a spring is laid with its stream
/// (`cubara_voxel::stream::spring`). `None` where there is no spring. They are
/// looked for only where somebody's water is, in the chunk or right beside it.
fn with_springs_running(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    node: NodeKey,
    chunk: &NodeChunk,
    block: impl Fn([i32; 3]) -> BlockId,
) -> Option<NodeChunk> {
    let NodeChunk::Uniform(cells) = chunk else {
        return None;
    };
    let near = [
        [0, 0, 0],
        [1, 0, 0],
        [-1, 0, 0],
        [0, 0, 1],
        [0, 0, -1],
        [0, -1, 0],
    ];
    let water_in = |d: [i32; 3]| {
        let [x, y, z] = std::array::from_fn(|k| node.pos[k] + d[k]);
        world.water_was_put_in(ChunkCoord::new(x, y, z), registry)
    };
    if !near.into_iter().any(water_in) {
        return None;
    }
    let mut told = None;
    let size = cubara_voxel::Chunk::SIZE;
    for (y, z, x) in (0..size.pow(3)).map(|i| (i / size / size, i / size % size, i % size)) {
        if !cubara_voxel::stream::spring(registry, &block, [x, y, z].map(|v| v as i32)) {
            continue;
        }
        let name = registry.name_of(cells.get(x, y, z))?;
        let runs = registry.fluid_block(name, cubara_voxel::FluidState::Flowing(1))?;
        let cells = told.get_or_insert_with(|| cells.clone());
        cells.set(x, y, z, runs);
    }
    told.map(NodeChunk::Uniform)
}

/// `chunk` with every leaf of a wood in the green of its tree, for the greedy pass
/// ([`BlockRegistry::with_leaf_shades`]): to the world they are all the same leaves.
/// At level 3 a cell is one tree's square; wider ones hold many, and keep the mean of the
/// greens, which the leaves' own is. `None` where there is nothing to say.
fn in_their_greens(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    node: NodeKey,
    chunk: &NodeChunk,
    blocks: TerrainBlocks,
    land: &FactsCache,
) -> Option<NodeChunk> {
    let oak = blocks.oak.filter(|_| registry.has_leaf_shades())?;
    let wood = world.worldgen().wood()?;
    // (The first kind is the oak, whose blocks the job has.)
    let leaves = |kind: usize| match kind {
        0 => oak.leaves,
        _ => wood.blocks[kind].leaves,
    };
    let [x0, y0, z0] = node.world_origin();
    match (chunk, node.level) {
        (NodeChunk::Uniform(cells), _) => {
            let tops = land.land_tops(world, [node.pos[0], node.pos[2]]);
            let canopy = tops.canopy().filter(|canopy| canopy.reaches(y0))?;
            let mut told = None;
            canopy.greens(y0, |[x, y, z], kind, shade| {
                let leaves = leaves(kind.into());
                let green = registry.leaves_of_shade(leaves, shade);
                // (Somebody may have built there, or taken the leaf away.)
                if let Some(green) = green.filter(|_| cells.get(x, y, z) == leaves) {
                    let cells = told.get_or_insert_with(|| cells.clone());
                    cells.set(x, y, z, green);
                }
            });
            told.map(NodeChunk::Uniform)
        }
        (NodeChunk::Aniso(cells), 3) => {
            let gen = world.worldgen();
            let [i0, j0] = [x0, z0].map(|v| v.div_euclid(SQUARE));
            let of = |x: usize, z: usize| gen.shade_in([i0 + x as i32, j0 + z as i32]);
            let told = cells.with_others(|[x, _, z], block| match block {
                _ if block == oak.leaves => registry.leaves_of_shade(block, of(x, z)),
                _ if block == oak.log => registry.under_the_crowns(oak.leaves),
                _ => match wood.is_of(block)? {
                    (_, true) => registry.leaves_of_shade(block, of(x, z)),
                    (kind, false) => registry.under_the_crowns(leaves(kind)),
                },
            });
            told.map(NodeChunk::Aniso)
        }
        _ => None,
    }
}

/// The faces of `parent`, indexed for the colour morph of its children
/// (`cubara_voxel::ParentFaces`, `docs/PHASE3_ARCHITECTURE.md` §9.6): the
/// parent node generated and meshed by the game's own generator and mesher.
///
/// **Meshed without a morph of its own.** The game draws the parent with its
/// own morph keyed in, which cuts its quads at its cells and lays latent
/// risers; neither changes what it shows at rest -- a quad is only ever cut
/// where every cell of it is alike, and a latent riser has no area -- and
/// the parent is at rest wherever its child is swapped for it (its own band
/// starts past its child's ring). Keyed in, it would ask for its own parent
/// in turn.
///
/// `None` where the parent draws nothing (a node of sky); its children then
/// keep their own colours.
fn parent_faces(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    parent: NodeKey,
    blocks: TerrainBlocks,
) -> Option<Arc<ParentFaces>> {
    let tiled;
    let world = if world.is_certainly_sky(parent, blocks) {
        world
    } else {
        tiled = world.tiled_for(parent);
        &tiled
    };
    let chunk = world.node_at(parent, blocks)?;
    // The colour morph reads the parent's faces and their shade, not light.
    let faces = mesh_faces_with(
        world, registry, layer_of, parent, blocks, &chunk, None, None,
    );
    let geometry = faces.0?;
    let w = parent.extent_chunks();
    Some(Arc::new(ParentFaces::from_mesh(&geometry.mesh, [w, 1, w])))
}

/// How many parent nodes a [`ParentCache`] keeps. Chosen, not derived: a
/// node splits into eight children requested together, and a streaming
/// update splits a few parents at once; past this the oldest is made again
/// if asked for.
const PARENT_CACHE: usize = 32;

/// Parent nodes' faces already made ([`parent_faces`]), shared by the
/// workers meshing their children: a node splits into eight, and each child
/// of it needs the same parent generated and meshed. **An accelerator only**
/// (`docs/PHASE3_ARCHITECTURE.md` §3): what it holds is a pure function of
/// the snapshot and the node, so a job finds what it would have made. Keyed
/// by the snapshot itself (held, so no other can take its address) and the
/// node; a worker asking for a parent another is making waits for it rather
/// than making it twice.
#[derive(Default)]
pub struct ParentCache {
    entries: Mutex<std::collections::VecDeque<ParentEntry>>,
}

type ParentEntry = (
    Arc<WorldSnapshot>,
    NodeKey,
    Arc<std::sync::OnceLock<Option<Arc<ParentFaces>>>>,
);

impl ParentCache {
    /// `parent`'s faces in `world`, made by `make` unless already made.
    pub fn get(
        &self,
        world: &Arc<WorldSnapshot>,
        parent: NodeKey,
        make: impl FnOnce() -> Option<Arc<ParentFaces>>,
    ) -> Option<Arc<ParentFaces>> {
        let slot = {
            let mut entries = self.entries.lock().expect("parent cache lock");
            match entries
                .iter()
                .find(|(w, n, _)| Arc::ptr_eq(w, world) && *n == parent)
            {
                Some((_, _, slot)) => Arc::clone(slot),
                None => {
                    let slot = Arc::new(std::sync::OnceLock::new());
                    entries.push_back((Arc::clone(world), parent, Arc::clone(&slot)));
                    if entries.len() > PARENT_CACHE {
                        entries.pop_front();
                    }
                    slot
                }
            }
        };
        slot.get_or_init(make).clone()
    }
}

/// How many columns the grounds a [`GroundCache`] keeps may have together, 8
/// bytes each: 32 MiB. Chosen: the level-0 grounds under a ring of 16 chunks
/// are 3 million columns, and the queue goes through them nearest first.
const GROUND_COLUMNS: usize = 4 << 20;

/// The ground under the nodes being meshed ([`WorldSnapshot::ground_for`]),
/// shared by the nodes of one level over the same columns and beside them:
/// along a canyon eleven level-0 nodes stand over one another, and each
/// worked out the same columns again -- a node of air as many as one of rock
/// -- and so did its neighbours, for the ring round it that each reads.
///
/// **An accelerator only**, like [`ParentCache`]: a ground is a pure function
/// of the maps and the place, and each of its columns is filled in by whoever
/// asks first. An edit is not in it.
#[derive(Default)]
pub struct GroundCache {
    grounds: Mutex<Grounds>,
}

type GroundEntry = ((u32, i32, i32), Arc<std::sync::OnceLock<crate::WorldGen>>);

#[derive(Default)]
struct Grounds {
    /// Whose ground it is: another world's is thrown away.
    maps: Option<Arc<crate::map::maps::Maps>>,
    /// Oldest first, by level and place.
    kept: std::collections::VecDeque<GroundEntry>,
    columns: usize,
}

impl GroundCache {
    fn get(&self, world: &WorldSnapshot, node: NodeKey) -> crate::WorldGen {
        let share = ground_share(node.level);
        let key = (node.level, node.pos[0] >> share, node.pos[2] >> share);
        let slot = {
            let mut g = self.grounds.lock().expect("ground cache lock");
            let maps = world.ground_maps();
            if !g.maps.as_ref().is_some_and(|m| Arc::ptr_eq(m, maps)) {
                *g = Grounds {
                    maps: Some(Arc::clone(maps)),
                    ..Grounds::default()
                };
            }
            match g.kept.iter().rposition(|(k, _)| *k == key) {
                Some(at) => Arc::clone(&g.kept[at].1),
                None => {
                    let slot = Arc::new(std::sync::OnceLock::new());
                    g.kept.push_back((key, Arc::clone(&slot)));
                    g.columns += ground_columns(node.level);
                    while g.columns > GROUND_COLUMNS && g.kept.len() > 1 {
                        let ((level, ..), _) = g.kept.pop_front().expect("more than one");
                        g.columns -= ground_columns(level);
                    }
                    slot
                }
            }
        };
        // Outside the lock: only the workers that want this very ground wait.
        slot.get_or_init(|| world.ground_for(node, share)).clone()
    }
}

/// How many nodes on a side share a ground, as a power of two: four at level
/// 0, where the ring round a node is five times the node. Chosen: about as
/// many columns a ground at every level but the last, whose ring is as wide
/// again and whose nodes are few.
fn ground_share(level: u32) -> u32 {
    2u32.saturating_sub(level)
}

/// How many columns a level's ground has, near enough for a budget.
fn ground_columns(level: u32) -> usize {
    let cells = (16 << ground_share(level)) + 2 * (crate::morph::PAD as usize + 3);
    ((cells << level) + 32).pow(2)
}

/// What the jobs of one pool have worked out for each other.
#[derive(Default)]
pub struct JobCache {
    parents: ParentCache,
    grounds: GroundCache,
}

/// Every chunk whose mesh can change when the block at `pos` changes: its own,
/// and -- since a chunk leaves out border faces its neighbour covers, and
/// shades its faces by the blocks across the border (issue #430) -- every
/// neighbour the block touches: across each border `pos` sits on, and
/// diagonally across two or three of them.
///
/// Without the neighbours, digging out a block at the edge of a chunk leaves
/// the next chunk still hiding the face that now looks into the hole, and
/// shading it as if the block were still there.
pub fn chunks_affected_by_edit(pos: [i32; 3]) -> Vec<ChunkCoord> {
    let size = cubara_voxel::Chunk::SIZE as i32;
    let own = [
        pos[0].div_euclid(size),
        pos[1].div_euclid(size),
        pos[2].div_euclid(size),
    ];
    // The neighbour across each border `pos` sits on, per axis -- and, since
    // a face's ambient occlusion reads the blocks around it (issue #430), the
    // chunks diagonal across two or three of them as well.
    let steps: [Option<i32>; 3] = std::array::from_fn(|axis| match pos[axis].rem_euclid(size) {
        0 => Some(-1),
        l if l == size - 1 => Some(1),
        _ => None,
    });
    let mut out = vec![ChunkCoord::new(own[0], own[1], own[2])];
    // Ascending by how many axes move: the face neighbours, then the edges,
    // then the corner.
    for mask in [0b001, 0b010, 0b100, 0b011, 0b101, 0b110, 0b111] {
        let mut c = own;
        let mut all = true;
        for axis in 0..3 {
            if mask >> axis & 1 == 1 {
                match steps[axis] {
                    Some(step) => c[axis] += step,
                    None => all = false,
                }
            }
        }
        if all {
            out.push(ChunkCoord::new(c[0], c[1], c[2]));
        }
    }
    out
}

/// Every chunk whose running water can change its mesh when the blocks at
/// `changed` do, in order: a sheet asks for blocks further past its chunk's
/// border than a block's faces do (`cubara_voxel::stream`'s `ASIDE` and
/// `ABOVE`), and [`chunks_affected_by_edit`] is of those faces.
///
/// How high the water stands at a border is up to the blocks right beside it.
/// How it foams there and which way it runs is not: left as it was, such a
/// chunk would show a line along its border in the foam and the streaks.
pub fn chunks_whose_water_reads(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    changed: impl IntoIterator<Item = [i32; 3]>,
) -> Vec<ChunkCoord> {
    use cubara_voxel::stream::{ABOVE, ASIDE};
    let size = cubara_voxel::Chunk::SIZE as i32;
    let (mut near, mut last) = (BTreeSet::new(), None);
    for pos in changed {
        let span = [(0, ASIDE), (1, ABOVE), (2, ASIDE)]
            .map(|(k, r)| [pos[k] - r, pos[k] + r].map(|v| v.div_euclid(size)));
        // Edits come a chunk at a time: most ask what the one before did.
        if last.replace(span) == Some(span) {
            continue;
        }
        let [xs, ys, zs] = span.map(|[from, to]| from..=to);
        for (x, y) in xs.flat_map(|x| ys.clone().map(move |y| (x, y))) {
            near.extend(zs.clone().map(|z| ChunkCoord::new(x, y, z)));
        }
    }
    near.retain(|&chunk| world.water_was_put_in(chunk, registry));
    near.into_iter().collect()
}

/// How many cells of a node's own level the node and the one step around it
/// are, a side.
const RING_CELLS: usize = cubara_voxel::Chunk::SIZE + 2;

/// The rows of the lattice a node is drawn on: block rows at every level
/// (`NodeChunk::mesh_dims`), so at most 128, at the coarsest.
fn border_rows(node: NodeKey) -> i32 {
    16 * node.extent_chunks() / node.drawn_row_blocks()
}

/// How many rows under a node and over it a face of it can be shaded from: a
/// coarse wall or top looks along its riser for as many rows as its cell is
/// wide, and no face for more (`cubara_voxel`'s `wall_ao` and `top_ao`).
fn shade_rows(node: NodeKey) -> i32 {
    node.extent_chunks()
}

/// **The ground beside a node, for the levels its neighbours may be drawn
/// at** ([`border_samples`], [`NeighbourBlocks`]): each cell and each border
/// column of it worked out once while the node is meshed.
struct BorderGround {
    node: NodeKey,
    /// The cells of the level one finer than the node's, of its own and of
    /// one coarser, in that order. One of level 0 is a block, asked of the
    /// world and not kept here.
    cells: [CellRing; 3],
    /// What the coarse neighbours draw of each border column, by side
    /// ([`side_of`]) and place along it.
    columns: [[Option<BorderRows>; cubara_voxel::Chunk::SIZE]; 4],
}

/// The cells of one level under a node and the one step around it, each
/// worked out when it is first asked for, row by row (`z` outer).
struct CellRing {
    corner: [i32; 2],
    /// A cell's width in blocks, and how many there are a side.
    width: i32,
    side: i32,
    cells: Vec<Option<Box<RingCell>>>,
}

struct RingCell {
    ground: crate::worldgen::CellGround,
    /// The node's rows this cell is drawn solid in, once somebody asked for
    /// all of them.
    rows: Option<u128>,
}

/// The rows of one border column that the coarse neighbours beside it draw
/// solid, a bit a row: all of them, and any of them.
#[derive(Clone, Copy)]
struct BorderRows {
    all: u128,
    any: u128,
}

impl CellRing {
    /// The cell that holds the column `(x, z)`.
    fn cell(&mut self, world: &WorldSnapshot, x: i32, z: i32) -> &mut RingCell {
        let (i, j) = (
            (x - self.corner[0]).div_euclid(self.width),
            (z - self.corner[1]).div_euclid(self.width),
        );
        assert!(
            (0..self.side).contains(&i) && (0..self.side).contains(&j),
            "column ({x}, {z}) is not beside the node"
        );
        let (corner, width) = (self.corner, self.width);
        self.cells[(j * self.side + i) as usize].get_or_insert_with(|| {
            Box::new(RingCell {
                ground: world.cell_ground(corner[0] + i * width, corner[1] + j * width, width),
                rows: None,
            })
        })
    }
}

impl BorderGround {
    /// Nothing yet, for the ground around `node`.
    fn around(node: NodeKey) -> Self {
        debug_assert_eq!(node.drawn_row_blocks(), 1, "a row is a block");
        let w = node.extent_chunks();
        let [ox, _, oz] = node.world_origin();
        let ring = |width: i32| {
            // One of the node's own cells of margin, or one whole cell where
            // that is wider: a node stands on whole cells of every level up to
            // one coarser than its own.
            let margin = width.max(w);
            let side = if width >= 2 {
                (16 * w + 2 * margin) / width
            } else {
                0 // Level 0, or no level at all.
            };
            CellRing {
                corner: [ox - margin, oz - margin],
                width: width.max(1),
                side,
                cells: (0..side * side).map(|_| None).collect(),
            }
        };
        Self {
            node,
            cells: [ring(w / 2), ring(w), ring(2 * w)],
            columns: [[None; cubara_voxel::Chunk::SIZE]; 4],
        }
    }

    /// The cell of the coarse level `at` that holds the column `(x, z)`.
    fn cell(&mut self, world: &WorldSnapshot, x: i32, z: i32, at: u32) -> &mut RingCell {
        debug_assert!(at >= 1, "a cell of level 0 is a block");
        self.cells[(at + 1 - self.node.level) as usize].cell(world, x, z)
    }

    /// Whether the node of the coarse level `at` that holds block `q` draws it
    /// solid: its cell's top and rows (`World::certainly_solid_at_v`).
    fn solid(&mut self, world: &WorldSnapshot, q: [i32; 3], at: u32) -> bool {
        let cell = self.cell(world, q[0], q[2], at);
        world.certainly_solid_at_v(q[1], at, &cell.ground)
    }

    /// What the node of the coarse level `at` that holds block `q` holds there
    /// for the water beside it ([`Beside`]): solid where it draws the block
    /// ([`solid`](Self::solid)), else water where its cell holds water at that
    /// row (`World::water_at_v`), else open.
    fn beside(&mut self, world: &WorldSnapshot, q: [i32; 3], at: u32) -> Beside {
        let row = q[1] - self.node.world_origin()[1];
        let solid = if (0..border_rows(self.node)).contains(&row) {
            self.rows(world, q[0], q[2], at) >> row & 1 == 1
        } else {
            self.solid(world, q, at)
        };
        if solid {
            Beside::Solid
        } else if world.water_at_v(q[1], at, &self.cell(world, q[0], q[2], at).ground) {
            Beside::Water
        } else {
            Beside::Open
        }
    }

    /// The node's rows that the cell of the coarse level `at` over the column
    /// `(x, z)` is drawn solid in, a bit a row: [`solid`](Self::solid) of
    /// each, asked once for a whole stored row -- the cell is cut off at its
    /// top and otherwise one answer for all of it.
    fn rows(&mut self, world: &WorldSnapshot, x: i32, z: i32, at: u32) -> u128 {
        let (from, rows) = (self.node.world_origin()[1], border_rows(self.node));
        let stored = NodeKey::new(at, [0, 0, 0]).cell_height_blocks();
        let cell = self.cell(world, x, z, at);
        let ground = &cell.ground;
        *cell.rows.get_or_insert_with(|| {
            let end = (from + rows).min(ground.top + 1);
            let mut solid = 0u128;
            let mut y = from;
            while y < end {
                // A node stands on whole stored rows.
                let next = (y + stored).min(end);
                if world.certainly_solid_at_v(y, at, ground) {
                    for row in y - from..next - from {
                        solid |= 1 << row;
                    }
                }
                y = next;
            }
            solid
        })
    }

    /// What the coarse neighbours draw of the border column at the outside
    /// cell `g` of a side ([`side_of`]): the cells [`border_samples`] looks at
    /// there, all rows at once. A neighbour of level 0 is not among them.
    fn column(&mut self, world: &WorldSnapshot, g: [i32; 3], side: usize) -> BorderRows {
        let along = g[if side < 2 { 2 } else { 0 }] as usize;
        if let Some(rows) = self.columns[side][along] {
            return rows;
        }
        let (level, w) = (self.node.level, self.node.extent_chunks());
        let [ox, _, oz] = self.node.world_origin();
        let (x, z) = (ox + g[0] * w, oz + g[2] * w);
        let own = (level >= 1).then_some((x, z, level));
        let finer = (level >= 2)
            .then(|| finer_halves(g, w / 2).map(|[dx, dz]| (x + dx, z + dz, level - 1)));
        let mut found = BorderRows { all: !0, any: 0 };
        for (x, z, at) in std::iter::once((x, z, level + 1))
            .chain(own)
            .chain(finer.into_iter().flatten())
        {
            let rows = self.rows(world, x, z, at);
            found.all &= rows;
            found.any |= rows;
        }
        self.columns[side][along] = Some(found);
        found
    }
}

/// Which side of its node the outside cell `g` lies beside: 0 and 1 west and
/// east, 2 and 3 north and south; `None` for one under or over the node.
fn side_of(g: [i32; 3]) -> Option<usize> {
    let end = cubara_voxel::Chunk::SIZE as i32;
    match (g[0], g[2]) {
        (-1, _) => Some(0),
        (x, _) if x == end => Some(1),
        (_, -1) => Some(2),
        (_, z) if z == end => Some(3),
        _ => None,
    }
}

/// The two half-width cells of the outside cell `g` of a side that touch the
/// node, as steps from its corner: the near half across the border, both
/// halves along it.
fn finer_halves(g: [i32; 3], half: i32) -> [[i32; 2]; 2] {
    let near = |g: i32| if g == -1 { half } else { 0 };
    match side_of(g).expect("a cell beside a side") {
        0 | 1 => [0, half].map(|along| [near(g[0]), along]),
        _ => [0, half].map(|along| [along, near(g[2])]),
    }
}

/// Which answer [`border_samples`] gives over the cells it looks at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    /// Solid for every neighbour: the face may be left out.
    All,
    /// Solid for some neighbour: a skirt may be needed.
    Any,
}

/// What `node`'s neighbours draw at its outside cell `g` -- coordinates in
/// the lattice the node is drawn on (`NodeChunk::mesh_dims`: block rows at
/// every level), with exactly one axis at `-1` or that axis's cell count:
/// whether every neighbour draws it solid ([`Want::All`], so a border face
/// against it can be left out) or some neighbour might ([`Want::Any`], so a
/// skirt beside it may be needed).
///
/// **The neighbour may be drawn at a different level of detail**, and which one
/// depends on where the camera is, which a node's mesh cannot know: it is built
/// once and kept while the camera moves. So a face is dropped only when the
/// outside is solid for *every* neighbour this node could have. Rings of
/// detail are nested one level apart, so that is three:
///
/// - **the same level** -- one cell, sampled where that node samples it;
/// - **one coarser** -- the double-size cell that contains it;
/// - **one finer** -- the four half-size cells that touch the face.
///
/// Each is asked what it draws **at this block row**
/// (`World::certainly_solid_at_v`): a cell is solid at a block at or under
/// its column's exact top, in a row that is not cave. Level 3's rows are
/// four blocks tall and cut off at that top (issue #423), so a row is not
/// the question.
///
/// If any of those is air, some neighbour draws an opening there, and this
/// face is what a player looking through it would see -- so it stays. Drop it
/// and the result is a hole into the inside of the terrain.
///
/// **At the edge of the render distance the walls go too**: the outside is not
/// drawn, but it is solid ground. What used to be a grey cliff where the drawn
/// world stopped is now the terrain simply ending -- which is what it is.
fn border_samples(
    world: &WorldSnapshot,
    node: NodeKey,
    blocks: TerrainBlocks,
    ground: &std::cell::RefCell<BorderGround>,
    g: [i32; 3],
    want: Want,
) -> bool {
    let level = node.level;
    // The lattice this node is drawn on (`NodeChunk::mesh_dims`): cells
    // `2^level` blocks wide and deep, in rows **one block tall at every
    // level**. Level 3 stores rows of four and is drawn cut off at its exact
    // tops, on block rows (issue #423), so its border is asked about block
    // by block too. `g` is a coordinate in that lattice (exactly one axis at
    // `-1` or that axis's own cell count).
    let w = node.extent_chunks();
    let origin = node.world_origin();
    let p = [
        origin[0] + g[0] * w,
        origin[1] + g[1] * node.drawn_row_blocks(),
        origin[2] + g[2] * w,
    ];
    // What a neighbour of level 0 holds at block `q`.
    let block = |q: [i32; 3]| match want {
        // Trees count here: leaving one out could drop a skirt a trunk at the
        // border needs, where for covering it can only keep a face.
        Want::Any => world.is_solid_at(q[0], q[1], q[2], blocks),
        Want::All => {
            let surface = world.column(q[0], q[2]).surface;
            world.certainly_solid_at(q[0], q[1], q[2], surface, blocks)
        }
    };
    // `All` stops at the first air, `Any` at the first solid.
    let decided = |is_solid: bool| match want {
        Want::All => !is_solid,
        Want::Any => is_solid,
    };
    let answer_if_decided = want == Want::Any;

    if let Some(side) = side_of(g) {
        // Beside the node. The coarse neighbours' rows are worked out for the
        // whole border column at once: one cell's ground is asked about at
        // every row, up to 128 of them, and one row costs a lookup.
        let rows = ground.borrow_mut().column(world, g, side);
        let coarse = match want {
            Want::All => rows.all,
            Want::Any => rows.any,
        };
        if decided(coarse >> g[1] & 1 == 1) {
            return answer_if_decided;
        }
        // And the blocks, where a neighbour may be drawn at level 0: the node's
        // own level, or the one finer.
        let found = match level {
            0 => decided(block(p)),
            1 => finer_halves(g, 1)
                .into_iter()
                .any(|[dx, dz]| decided(block([p[0] + dx, p[1], p[2] + dz]))),
            _ => false,
        };
        return if found {
            answer_if_decided
        } else {
            !answer_if_decided
        };
    }
    // Under the node or over it: one row of every cell.
    let solid = |q: [i32; 3], at: u32| {
        if at == 0 {
            block(q)
        } else {
            ground.borrow_mut().solid(world, q, at)
        }
    };
    if decided(solid(p, level)) {
        return answer_if_decided;
    }
    // The coarser neighbour's cell that holds this block.
    if decided(solid(p, level + 1)) {
        return answer_if_decided;
    }
    // The four finer cells that touch the face.
    if level > 0 {
        let half = w / 2;
        for [dx, dz] in [[0, 0], [half, 0], [0, half], [half, half]] {
            if decided(solid([p[0] + dx, p[1], p[2] + dz], level - 1)) {
                return answer_if_decided;
            }
        }
    }
    !answer_if_decided
}

/// Mesh every node [`desired_nodes`] wants for `schedule` around `center`,
/// synchronously, in ascending [`NodeKey`] order (matching [`sort_batch`]'s
/// ordering guarantee) — for callers that build a whole scene in one shot and
/// don't need a worker pool: the headless bench, screenshot, and golden-image
/// test paths.
pub fn mesh_region(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    center: ChunkCoord,
    y_range: RangeInclusive<i32>,
    schedule: &RingSchedule,
    blocks: TerrainBlocks,
) -> Vec<BuiltNode> {
    mesh_nodes(
        world,
        registry,
        layer_of,
        desired_nodes(center, y_range, schedule),
        blocks,
    )
}

/// Mesh exactly `nodes`, synchronously, in ascending [`NodeKey`] order -- what
/// [`mesh_region`] does for its band, for a caller that chose the nodes some
/// other way (a 3D selection).
pub fn mesh_nodes(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    nodes: Vec<NodeKey>,
    blocks: TerrainBlocks,
) -> Vec<BuiltNode> {
    // In the light of the world, as the game draws it: one set of the land's
    // light facts for all of them.
    let land = FactsCache::new(blocks, registry);
    mesh_nodes_in(world, registry, layer_of, nodes, blocks, Some(&land))
}

/// [`mesh_nodes`] in the light `land` gives ([`build_node_lit`]), or with
/// `None` in none: every face as under the open sky, which is `--light off`
/// and what a test of the mesh's shape pins.
pub fn mesh_nodes_in(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    mut nodes: Vec<NodeKey>,
    blocks: TerrainBlocks,
    land: Option<&FactsCache>,
) -> Vec<BuiltNode> {
    nodes.sort();
    nodes
        .into_iter()
        .map(|node| build_node_lit(world, registry, layer_of, node, blocks, land))
        .collect()
}

/// [`mesh_nodes_in`] with nothing of the morph in them, as the game draws its
/// nodes at rest (issue #492; [`MeshPool::set_morph`]).
pub fn mesh_nodes_at_rest(
    world: &WorldSnapshot,
    registry: &BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    mut nodes: Vec<NodeKey>,
    blocks: TerrainBlocks,
    land: Option<&FactsCache>,
) -> Vec<BuiltNode> {
    nodes.sort();
    nodes
        .into_iter()
        .map(|node| build_node_with(world, registry, layer_of, node, blocks, None, land))
        .collect()
}

/// One meshing job: what to mesh, the world snapshot to mesh it from, and the
/// registry + texture-layer resolver to resolve solidity and texturing
/// against.
///
/// The snapshot travels *with* the job rather than the workers reaching for
/// shared state (`ARCHITECTURE.md` Rule 2), so a job always meshes a
/// consistent view and readers never block a writer. It is a
/// [`WorldSnapshot`] -- the terrain and the edit overlay, by reference -- and
/// **not** an `Arc<World>` (issue #387 decision 2): holding the whole world
/// made the tick's `Arc::make_mut` copy every edit ever made while a job was
/// in flight. `layer_of` is a callback rather than a concrete type (mirroring
/// `MeshContext`'s own convention) so this crate never has to name whatever
/// GPU-side type actually owns the texture array — that stays the caller's
/// business.
struct MeshJob {
    world: Arc<WorldSnapshot>,
    registry: Arc<BlockRegistry>,
    layer_of: Arc<dyn Fn(&str) -> u32 + Send + Sync>,
    node: NodeKey,
    /// Resolved once by the caller and carried with the job, rather than each
    /// worker re-deriving it from the registry per node -- which is what this
    /// used to do, and which also had no way to know about structures.
    blocks: TerrainBlocks,
    /// What the land is to light, shared by every job of the world; `None`
    /// meshes without light ([`MeshPool::light`]).
    land: Option<Arc<FactsCache>>,
    /// The drawn node that stays until this one is meshed, if there is one
    /// ([`job_order`]).
    waits: Option<NodeKey>,
    /// Whether the morph is baked in ([`MeshPool::set_morph`]).
    morph: bool,
    /// Which request this is -- see `MeshPool::in_flight`.
    ticket: u64,
}

/// **Where the mesh jobs are worked from**: the chunk the eye is in, and the
/// way it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub chunk: ChunkCoord,
    /// Of length 1; `None`: nobody said, and nothing is in view or out of it.
    pub look: Option<[f32; 3]>,
}

impl Eye {
    /// The half-angle of what counts as in view, as its cosine: 60 degrees.
    /// Chosen: past the corner of a wide window (50 degrees at 16:9 and the
    /// game's field of view), with room for a turn begun.
    const IN_VIEW: f32 = 0.5;

    pub const fn at(chunk: ChunkCoord) -> Self {
        Self { chunk, look: None }
    }

    /// Whether some of `node` may be in view: the ball round it reaches into
    /// the cone.
    pub fn may_see(&self, node: NodeKey) -> bool {
        let Some(look) = self.look else {
            return true;
        };
        let half = 8.0 * node.extent_chunks() as f32;
        let (o, c) = (node.world_origin(), self.chunk);
        let e = [c.x * 16, c.y * 16, c.z * 16];
        let to = [0, 1, 2].map(|a| (o[a] - e[a]) as f32 + half - 8.0);
        // The eye is anywhere in its chunk.
        let radius = 1.7321 * (half + 8.0);
        let far = to.iter().map(|v| v * v).sum::<f32>().sqrt();
        let along: f32 = (0..3).map(|a| to[a] * look[a]).sum();
        let aside = (far * far - along * along).max(0.0).sqrt();
        let sine = (1.0 - Self::IN_VIEW * Self::IN_VIEW).sqrt();
        // How far the ball's middle is outside the cone's side.
        far <= radius || aside * Self::IN_VIEW - along * sine <= radius
    }
}

/// **The order mesh jobs are worked in**, for an eye at `eye`: ground
/// nothing is drawn of first, nearest first; then what replaces a drawn node
/// -- its parent or its own place, drawn at another level (`waits`) -- one
/// such swap after another: finer ground before coarser, and of the finer what
/// is in view before what is not, each nearest first. The one place it is
/// decided (Rule 5): the pool takes its jobs by it ([`MeshPool`]), and a
/// measurement asks it what the game would do.
///
/// `waits` is the drawn node that cannot go before `node` is there: the one
/// it replaces, or one beside it, which stays until there is ground to see
/// past it. The latter is ground nothing is drawn of, as far off as the node
/// that waits for it.
///
/// **Why new ground comes first**: a swap that is late is a moment of coarser
/// or finer ground, and new ground that is late is a hole, or the far terrain
/// standing in for it. The swaps used to come first, as an answer's new
/// ground was mostly air to look through, and nearer than the swaps; the
/// search looks through air by itself now (`WorldSnapshot::is_known_sky`).
/// What is left is little -- in a flight at 125 blocks a second a fifth of
/// the work -- and behind the swaps it did not come at all: the row of nodes
/// ahead was still waiting when the eye flew over it (2026-12-16).
///
/// **Why finer ground comes before coarser** (issue #492): finer ground that
/// is late is a coarse block close to the eye; coarser ground that is late is
/// more detail than was asked for, which nobody sees and only costs memory.
/// In that same canyon flight a third of the queue was the latter, and it was
/// the dearer part.
///
/// **Why what is in view comes first among the finer, and among them only**
/// (issue #492): along a canyon at 73 blocks a second 116 nodes near the eye
/// were too coarse at a time and 27 of them in view, so three in four jobs
/// were for nobody to see. New ground out of view is not put back: there is
/// little of it, and a hole behind the eye is one turn of the head away,
/// where a coarse node is only coarse.
pub fn job_order(node: NodeKey, waits: Option<NodeKey>, eye: Eye) -> impl Ord {
    let swap = waits.unwrap_or(node);
    // Of what replaces a drawn node: finer ground, then coarser. A level-0
    // node in its own place replaces nothing finer: it is an edit's.
    let kind = match waits {
        Some(w) if w == node.parent() => 1,
        Some(w) if w == node && node.level > 0 => 2,
        _ => 0,
    };
    (
        kind,
        kind == 1 && !eye.may_see(swap),
        node_dist_sq(swap, eye.chunk),
        swap,
        node_dist_sq(node, eye.chunk),
        node,
    )
}

/// **The mesh jobs no worker has taken yet, and the help offered for when
/// there are none**, under one lock: a waiting worker is woken by either.
#[derive(Default)]
struct Waiting {
    state: Mutex<WaitingState>,
    wake: Condvar,
}

#[derive(Default)]
struct WaitingState {
    /// While `sorted`, the next one is the last: [`take`](Self::take).
    jobs: Vec<MeshJob>,
    /// Whether `jobs` is in order for where the eye is now.
    sorted: bool,
    /// Where the eye is, as [`MeshPool::set_eye`] last said.
    eye: Option<Eye>,
    /// The background work offered, kept in one place that all workers read:
    /// the hook worked before all others, and the others.
    hooks: (Option<HelpHook>, Vec<HelpHook>),
    /// Counts the offers: a worker looks again when it has changed.
    offers: u64,
    /// The pool is gone: the workers stop.
    closed: bool,
}

impl WaitingState {
    /// **The next job in [`job_order`], from where the eye is now** -- not
    /// from where it was when the job was asked for. The queue used to be
    /// worked in the order asked: a flight faster than the workers had a tail
    /// of nodes behind the eye in front of every node round it, and what was
    /// near came once the eye had passed it (2026-12-16).
    ///
    /// Put in order by the worker that takes the first one after a change:
    /// the frame only says where the eye is, and adds and takes away.
    fn take(&mut self) -> Option<MeshJob> {
        if !self.sorted {
            let eye = self.eye.unwrap_or(Eye::at(ChunkCoord::new(0, 0, 0)));
            self.jobs
                .sort_by_cached_key(|j| std::cmp::Reverse(job_order(j.node, j.waits, eye)));
            self.sorted = true;
        }
        self.jobs.pop()
    }

    /// The hooks in the order they are worked.
    fn list(&self) -> Vec<HelpHook> {
        self.hooks.0.iter().chain(&self.hooks.1).cloned().collect()
    }
}

impl Waiting {
    fn lock(&self) -> std::sync::MutexGuard<'_, WaitingState> {
        self.state.lock().expect("mesher jobs")
    }

    /// Change what waits, and wake the workers that wait for work.
    fn change(&self, change: impl FnOnce(&mut WaitingState)) {
        change(&mut self.lock());
        self.wake.notify_all();
    }
}

/// A piece of background work an idle mesh worker may do: it does one unit
/// (one region, one far patch) and says whether it did any. A worker loops on
/// it until it says no or a mesh job waits. Must be quick per call -- a mesh
/// job waits for at most one call.
pub type HelpHook = Arc<dyn Fn() -> bool + Send + Sync>;

/// A cloneable way to offer [`HelpHook`]s to a [`MeshPool`]'s workers from
/// elsewhere (the far terrain's pool).
#[derive(Clone)]
pub struct HelpOffers {
    waiting: Arc<Waiting>,
    workers: usize,
}

impl HelpOffers {
    /// Offer `hook` to every worker: each runs it while it has nothing to
    /// mesh, until it says it has nothing to do. Offering the same hook again
    /// (the same `Arc`) makes the workers that stopped try it again.
    pub fn offer(&self, hook: &HelpHook) {
        self.waiting.change(|w| {
            if !w.hooks.1.iter().any(|h| Arc::ptr_eq(h, hook)) {
                w.hooks.1.push(Arc::clone(hook));
            }
            w.offers += 1;
        });
    }

    /// [`offer`](Self::offer), and a worker works this one before all the
    /// others: what must not wait for more background work (the regions of
    /// the eye's list). There is one such hook; a new one replaces the last.
    pub fn offer_first(&self, hook: &HelpHook) {
        self.waiting.change(|w| {
            w.hooks.0 = Some(Arc::clone(hook));
            w.offers += 1;
        });
    }

    /// Take `hook` back: no worker is offered it again, and a worker that
    /// works it drops it at its next look, whatever the hook says. For whoever
    /// offered it and is gone, so that the hook does not keep what it holds
    /// alive.
    pub fn withdraw(&self, hook: &HelpHook) {
        let mut w = self.waiting.lock();
        w.hooks.1.retain(|h| !Arc::ptr_eq(h, hook));
        if w.hooks.0.as_ref().is_some_and(|h| Arc::ptr_eq(h, hook)) {
            w.hooks.0 = None;
        }
        // Nobody is woken: a worker that waits works no hook.
        w.offers += 1;
    }

    /// How many hooks are offered (what a test counts).
    pub fn hooks_on_bulletin(&self) -> usize {
        self.waiting.lock().list().len()
    }

    /// How many workers there are to help.
    pub fn workers(&self) -> usize {
        self.workers
    }
}

/// A pool of worker threads that mesh nodes off the main thread.
///
/// Tracks which nodes are currently in flight, so a node is never requested
/// twice while its job is outstanding, and a result for a node no longer
/// wanted (unloaded while it was being meshed) is dropped by
/// [`poll`](Self::poll) instead of surfaced. A `NodeKey` already names both a
/// node's position *and* its detail level, so a change in desired detail is a
/// different key entirely, not a re-request of the same one.
pub struct MeshPool {
    waiting: Arc<Waiting>,
    result_rx: Receiver<(u64, BuiltNode)>,
    /// Each wanted node, and the ticket of the one request whose result is
    /// wanted for it. **The ticket, not the node, is what a result is checked
    /// against:** a job cancelled after a worker took it still runs to the end
    /// and sends a result that names the same node, so after
    /// cancel-and-request-again the node alone cannot tell the stale mesh from
    /// its replacement.
    in_flight: HashMap<NodeKey, u64>,
    next_ticket: u64,
    morph: bool,
    workers: Vec<JoinHandle<()>>,
    /// What the land is to light, for the jobs asked for from now on
    /// ([`light`](Self::light)); `None` meshes without light.
    land: Option<Arc<FactsCache>>,
}

impl Drop for MeshPool {
    fn drop(&mut self) {
        // The workers stop after the node they are on; nobody waits for them.
        self.waiting.change(|w| w.closed = true);
    }
}

impl MeshPool {
    /// Spawn a pool of `workers` threads (at least one, or nothing would
    /// ever be meshed).
    ///
    /// **The caller decides how many**, and does not size it on its own:
    /// the game hands each of its background pools its share of one budget
    /// of the machine's threads (the app's `threads::ThreadBudget`, issue
    /// #454). This pool used to take every hardware thread but one, as
    /// though it were the only one, while the far terrain's pool and the
    /// visibility search took more -- and the main thread waited for a core
    /// behind them.
    ///
    /// Each job is worked out `slow` times (1 in the game): how a test makes
    /// a slow machine of a fast one, with the work itself rather than a
    /// clock this crate may not read (`ARCHITECTURE.md` Rule 1).
    pub fn new(workers: usize, slow: u32) -> Self {
        assert!(workers >= 1, "a mesh pool with no workers never meshes");
        let (result_tx, result_rx) = std::sync::mpsc::channel::<(u64, BuiltNode)>();
        let waiting = Arc::new(Waiting::default());

        let cache = Arc::new(JobCache::default());
        let workers = (0..workers)
            .map(|_| {
                let waiting = Arc::clone(&waiting);
                let cache = Arc::clone(&cache);
                let results = result_tx.clone();
                std::thread::Builder::new()
                    .name("cubara-mesher".into())
                    .spawn(move || {
                        // The background work this worker was offered (as of
                        // the `seen`th offer); each hook is kept until it says
                        // it has nothing to do.
                        let mut seen = 0;
                        let mut helping: Vec<HelpHook> = Vec::new();
                        loop {
                            let job = {
                                let mut w = waiting.lock();
                                loop {
                                    if w.closed {
                                        return;
                                    }
                                    if w.offers != seen {
                                        seen = w.offers;
                                        helping = w.list();
                                    }
                                    // A mesh job comes before the next piece
                                    // of help: it waits for one call.
                                    let job = w.take();
                                    if job.is_some() || !helping.is_empty() {
                                        break job;
                                    }
                                    w = waiting.wake.wait(w).expect("mesher jobs");
                                }
                            };
                            let Some(job) = job else {
                                // The first with work does one call; those
                                // before it had none and are done.
                                match (0..helping.len()).find(|&i| helping[i]()) {
                                    Some(at) => {
                                        helping.drain(..at);
                                    }
                                    None => helping.clear(),
                                }
                                continue;
                            };
                            let MeshJob {
                                world,
                                registry,
                                layer_of,
                                node,
                                blocks,
                                land,
                                morph,
                                ticket,
                                waits: _,
                            } = job;
                            // The regions this reads are made here, on a worker, from
                            // the node's own area (the eye's list goes on after).
                            world.prepare_node(node);
                            let land = land.as_deref();
                            let build = || {
                                build_node_shared(
                                    &world, &registry, &*layer_of, node, blocks, &cache, morph,
                                    land,
                                )
                            };
                            let mut built = build();
                            for _ in 1..slow {
                                built = build();
                            }
                            if results.send((ticket, built)).is_err() {
                                return; // caller gone
                            }
                        }
                    })
                    .expect("spawn mesher thread")
            })
            .collect();

        Self {
            waiting,
            result_rx,
            in_flight: HashMap::new(),
            next_ticket: 0,
            morph: true,
            workers,
            land: None,
        }
    }

    /// Mesh in the light of the world from the next request on
    /// (`docs/LIGHT.md`): `land` is what the world's land is to light, one
    /// for the world and shared by every job. `None` switches the light off:
    /// every face as under the open sky, and light no reason to keep two
    /// faces apart. A pool meshes without light until it is told otherwise.
    pub fn light(&mut self, land: Option<Arc<FactsCache>>) {
        self.land = land;
    }

    /// What the land is to light, if the pool meshes in the light of the
    /// world ([`light`](Self::light)): the one every job of it reads.
    pub fn land(&self) -> Option<&Arc<FactsCache>> {
        self.land.as_ref()
    }

    /// Whether the meshes asked for from now on carry the distance morph (the
    /// default). Off for a renderer that never morphs them: a mesh is then a
    /// good deal cheaper to make, and has fewer quads.
    pub fn set_morph(&mut self, morph: bool) {
        self.morph = morph;
    }

    /// How many worker threads the pool runs: what it was made with.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }

    /// Where the eye is and looks: the waiting jobs are worked from there
    /// ([`job_order`]). It wakes nobody.
    pub fn set_eye(&self, eye: Eye) {
        let mut w = self.waiting.lock();
        w.sorted &= w.eye == Some(eye);
        w.eye = Some(eye);
    }

    /// Queue `node` for meshing against the `world` snapshot, `registry` and
    /// `layer_of`, unless it's already in flight.
    ///
    /// The caller passes the world it wants meshed, so a job can never observe
    /// an edit that lands after it was queued. **One snapshot per batch**
    /// (issue #387 decision 2): a caller requesting several nodes takes
    /// `Arc::new(world.snapshot())` once and passes it to each -- the jobs
    /// share it, and nothing in here copies it.
    pub fn request(
        &mut self,
        world: &Arc<WorldSnapshot>,
        registry: &Arc<BlockRegistry>,
        layer_of: &Arc<dyn Fn(&str) -> u32 + Send + Sync>,
        node: NodeKey,
        blocks: TerrainBlocks,
    ) {
        self.request_all(world, registry, layer_of, [(node, None)], blocks);
    }

    /// [`request`](Self::request) several at once, each with the drawn node
    /// that stays until it is meshed, if there is one ([`job_order`]). One
    /// lock and one wake for all of them: a search asks for a thousand.
    pub fn request_all(
        &mut self,
        world: &Arc<WorldSnapshot>,
        registry: &Arc<BlockRegistry>,
        layer_of: &Arc<dyn Fn(&str) -> u32 + Send + Sync>,
        nodes: impl IntoIterator<Item = (NodeKey, Option<NodeKey>)>,
        blocks: TerrainBlocks,
    ) {
        let mut jobs = Vec::new();
        for (node, waits) in nodes {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.in_flight.entry(node) {
                let ticket = self.next_ticket;
                self.next_ticket += 1;
                slot.insert(ticket);
                jobs.push(MeshJob {
                    world: Arc::clone(world),
                    registry: Arc::clone(registry),
                    layer_of: Arc::clone(layer_of),
                    node,
                    blocks,
                    land: self.land.clone(),
                    waits,
                    morph: self.morph,
                    ticket,
                });
            }
        }
        if !jobs.is_empty() {
            self.waiting.change(|w| {
                w.jobs.append(&mut jobs);
                w.sorted = false;
            });
        }
    }

    /// **Make the regions of the eye's list on the idle workers**
    /// ([`Maps::follow`](crate::worldgen::map::maps::Maps::follow)): every
    /// worker is told once, makes regions nearest first while no mesh job
    /// waits, and goes back to waiting when the list is done. A mesh job is
    /// never behind it for longer than one region.
    pub fn pump_regions(&self, maps: &Arc<crate::worldgen::map::maps::Maps>) {
        let maps = Arc::clone(maps);
        self.help_offers()
            .offer_first(&(Arc::new(move || maps.pump()) as HelpHook));
    }

    /// A handle to offer [`HelpHook`]s with, for whoever has background work.
    pub fn help_offers(&self) -> HelpOffers {
        HelpOffers {
            waiting: Arc::clone(&self.waiting),
            workers: self.workers.len(),
        }
    }

    /// Forget in-flight nodes. A job no worker has taken yet is never worked
    /// (it used to be, and a fast flight's workers spent their time on ground
    /// the eye had left); one that is being worked is finished, and its result
    /// dropped by [`poll`](Self::poll) instead of surfaced.
    pub fn cancel(&mut self, nodes: impl IntoIterator<Item = NodeKey>) {
        let gone: std::collections::HashSet<u64> = nodes
            .into_iter()
            .filter_map(|n| self.in_flight.remove(&n))
            .collect();
        if !gone.is_empty() {
            self.waiting
                .lock()
                .jobs
                .retain(|j| !gone.contains(&j.ticket));
        }
    }

    /// Whether `node` is currently being meshed.
    pub fn is_in_flight(&self, node: NodeKey) -> bool {
        self.in_flight.contains_key(&node)
    }

    /// The nodes in flight that no worker has taken yet: what a measurement
    /// tells a full queue from a slow mesh by (issue #492).
    pub fn queued(&self) -> std::collections::HashSet<NodeKey> {
        self.waiting.lock().jobs.iter().map(|j| j.node).collect()
    }

    /// The nodes currently being meshed (so the caller can unload ones that
    /// fell out of range before their mesh was ready).
    pub fn in_flight(&self) -> impl ExactSizeIterator<Item = NodeKey> + '_ {
        self.in_flight.keys().copied()
    }

    /// Take all finished results that are still wanted, clearing them from the
    /// in-flight set. Non-blocking.
    pub fn poll(&mut self) -> Vec<BuiltNode> {
        let mut done = Vec::new();
        while let Ok((ticket, built)) = self.result_rx.try_recv() {
            if self.in_flight.get(&built.node) == Some(&ticket) {
                self.in_flight.remove(&built.node);
                done.push(built);
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;
    use cubara_voxel::{DropRule, Faces, Interact, Material, Shape};
    use std::collections::HashMap;

    /// A registry with the three real material *names* -- `mesh_node` resolves
    /// `TerrainBlocks::from_registry` by name (block 1.4c), so a fixture missing
    /// any of them panics inside the worker thread and the test hangs waiting
    /// for a result that never arrives, rather than failing loudly. These tests
    /// only care about solid-vs-air and worker-pool mechanics (registry
    /// mechanics are tested in `cubara_voxel::registry`), so all three are plain
    /// `All` materials, and there's no real texture layer mapping since these
    /// tests don't care about texturing either.
    fn test_registry() -> Arc<BlockRegistry> {
        registry_with_grass(Faces::All("cubara:grass".to_string()))
    }

    /// [`test_registry`] with other faces on its grass.
    fn registry_with_grass(faces: Faces) -> Arc<BlockRegistry> {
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
        Arc::new(
            BlockRegistry::from_materials(vec![
                {
                    let mut grass = material("cubara:grass");
                    grass.1.faces = faces;
                    grass
                },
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
            .expect("fixture registry is valid"),
        )
    }

    /// Whether `node`'s cell containing world point `p` is solid, as the node
    /// itself draws it. `chunks` caches generated nodes across calls.
    fn drawn_solid(
        world: &WorldSnapshot,
        blocks: TerrainBlocks,
        chunks: &mut HashMap<NodeKey, Option<NodeChunk>>,
        node: NodeKey,
        p: [i32; 3],
    ) -> bool {
        let chunk = chunks
            .entry(node)
            .or_insert_with(|| world.node_at(node, blocks));
        let o = node.world_origin();
        chunk.as_ref().is_some_and(|c| {
            // The lattice the node is drawn on: level 3's rows of four are
            // cut at exact tops and drawn on block rows.
            let scale = c.mesh_scale();
            let i = |k: usize| ((p[k] - o[k]) / scale[k]) as usize;
            blocks.is_solid(c.drawn(i(0), i(1), i(2)))
        })
    }

    /// Whether `node`'s mesh has a face on the plane `axis = at`, pointing
    /// `sign` along it, covering the unit square with min corner `p`.
    fn has_face(mesh: &Mesh, node: NodeKey, axis: usize, at: i32, sign: i8, p: [i32; 3]) -> bool {
        // R1b, decision 3: every node's mesh positions are already final
        // node-local *block* coordinates (a level-0 `Chunk`'s always were,
        // since its own cell is 1 block; a coarse node's now bakes its own
        // per-axis scale in) -- so placing a vertex in world space is just
        // adding the origin, never multiplying by `extent_chunks` again.
        let o = node.world_origin();
        let face = cubara_voxel::Face::from_axis_sign(axis, sign);
        let world = |v: cubara_voxel::Vertex| {
            [
                o[0] + v.x() as i32,
                o[1] + v.y() as i32,
                o[2] + v.z() as i32,
            ]
        };
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        mesh.quads().any(|q| {
            if q[0].face() != face || world(q[0])[axis] != at {
                return false;
            }
            let corners: Vec<[i32; 3]> = q.iter().map(|&v| world(v)).collect();
            let lo = |k: usize| corners.iter().map(|c| c[k]).min().unwrap();
            let hi = |k: usize| corners.iter().map(|c| c[k]).max().unwrap();
            (lo(a)..hi(a)).contains(&p[a]) && (lo(b)..hi(b)).contains(&p[b])
        })
    }

    /// **No holes where two nodes meet** -- the condition border covering must
    /// never break, at every level pairing the ring schedule produces.
    ///
    /// Walk the shared plane one block at a time. Wherever one side draws
    /// solid and the other air, a player in that air can look at the solid
    /// side, so the solid side must have a face there. If neither has one, the
    /// player sees through the terrain.
    #[test]
    fn where_two_nodes_meet_every_visible_solid_cell_has_a_face() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let mut meshes: HashMap<NodeKey, Option<Mesh>> = HashMap::new();
        let mut chunks = HashMap::new();
        let mut face_at = |n: NodeKey, axis: usize, at: i32, sign: i8, p: [i32; 3]| {
            meshes
                .entry(n)
                .or_insert_with(|| {
                    mesh_node(&world, &registry, &layer_of, n, blocks).map(|g| g.mesh)
                })
                .as_ref()
                .is_some_and(|m| has_face(m, n, axis, at, sign, p))
        };

        let mut checked = 0usize;
        let mut mismatched = 0usize;
        // Pairs (level of A, level of B), B beyond A along +axis. Level 0 has
        // caves and the coarser ones do not, so 0-1 is where the two sides
        // disagree the most.
        for (la, lb) in [
            (0u32, 0u32),
            (0, 1),
            (1, 0),
            (1, 1),
            (1, 2),
            (2, 1),
            (2, 3),
            (3, 2),
            (3, 3),
        ] {
            let big = 1i32 << la.max(lb);
            for axis in [0usize, 2] {
                for col in 0..6i32 {
                    for layer in [-1i32, 0, 1] {
                        // A plane both levels' node grids share.
                        let mut plane_chunk = [0i32; 3];
                        plane_chunk[axis] = (col * 7 + 3) * big;
                        let other = if axis == 0 { 2 } else { 0 };
                        plane_chunk[other] = (col * 5 - 9) * big;
                        plane_chunk[1] = layer * big;
                        let a_node = NodeKey::containing(
                            ChunkCoord::new(
                                plane_chunk[0] - (axis == 0) as i32,
                                plane_chunk[1],
                                plane_chunk[2] - (axis == 2) as i32,
                            ),
                            la,
                        );
                        let plane = plane_chunk[axis] * cubara_voxel::Chunk::SIZE as i32;
                        let (ao, asz) = (a_node.world_origin(), 16 * a_node.extent_chunks());
                        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                        for da in 0..asz {
                            for db in 0..asz {
                                let mut p = [0i32; 3];
                                p[a] = ao[a] + da;
                                p[b] = ao[b] + db;
                                // A's cell is just below the plane, B's at it.
                                p[axis] = plane - 1;
                                let a_solid = drawn_solid(&world, blocks, &mut chunks, a_node, p);
                                let mut pb = p;
                                pb[axis] = plane;
                                let b_node = NodeKey::containing(
                                    ChunkCoord::from_world_pos([
                                        pb[0] as f32,
                                        pb[1] as f32,
                                        pb[2] as f32,
                                    ]),
                                    lb,
                                );
                                let b_solid = drawn_solid(&world, blocks, &mut chunks, b_node, pb);
                                checked += 1;
                                if a_solid == b_solid {
                                    continue;
                                }
                                mismatched += 1;
                                let ok = if a_solid {
                                    face_at(a_node, axis, plane, 1, p)
                                } else {
                                    face_at(b_node, axis, plane, -1, pb)
                                };
                                assert!(
                                    ok,
                                    "a hole: levels {la}|{lb}, plane {axis}={plane}, block {p:?}, solid on the {} side has no face",
                                    if a_solid { "near" } else { "far" }
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(
            mismatched > 100,
            "only {mismatched} of {checked} cells differ: the test sees nothing"
        );
    }

    /// **A coarse node carries the world's envelope, and its cover rises to
    /// it** (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): the nodes of
    /// levels 1 to 3 holding the surface of #432's steep mountain. Each
    /// column's envelope row is the face row over the highest column of its
    /// cell (`WorldSnapshot::cell_envelope`), and the cover the game's
    /// mesher hands over holds every top face that rises -- to the highest
    /// row it covers, with its extent at every corner and each corner on
    /// the side of the quad it stands on -- and no other. Goes red if the
    /// generation hands over another rule's top or the cover takes a merged
    /// face's first cell instead of its highest.
    ///
    /// **Only a column's own top rises, and every one that must does** (the
    /// review of 2026-12-09): a top face under its columns' own tops -- a
    /// cave's floor -- has no cover (`under`, counted; the rule itself is
    /// pinned on a made fixture, `only_a_columns_own_top_rises`), and over
    /// every cell whose own top lies in the node and under its envelope a
    /// cover stands from that top to the envelope -- in the node holding
    /// the surface here and in the one under it, which holds the surface
    /// down the slope. Goes red with the tops' rows read a block off (the
    /// surface loses its cover).
    #[test]
    fn a_coarse_node_rises_to_the_worlds_envelope() {
        let world = World::new();
        let snapshot = world.snapshot();
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let (px, pz) = (336 * 16, 213 * 16);
        let (mut tops, mut rising, mut under, mut held) = (0, 0, 0, 0);
        for (level, below) in (1..=3u32).flat_map(|l| [(l, 0), (l, 1)]) {
            let extent = 16 << level;
            let y = snapshot.surface_height(px, pz);
            // The node holding the surface here, and the one under it.
            let node = NodeKey::new(
                level,
                [
                    px.div_euclid(extent),
                    y.div_euclid(extent) - below,
                    pz.div_euclid(extent),
                ],
            );
            if below == 1 && snapshot.node_at(node, blocks).is_none() {
                continue;
            }
            let chunk = snapshot
                .node_at(node, blocks)
                .expect("the node holding the surface has ground");
            let envelope = chunk
                .envelope()
                .expect("a coarse node carries its envelope");
            let [ox, oy, oz] = node.world_origin();
            let cell = node.extent_chunks();
            assert_eq!((envelope.n, envelope.cell), (16, cell));
            for z in 0..16 {
                for x in 0..16 {
                    let (cx, cz) = (ox + x * cell, oz + z * cell);
                    let want = snapshot.cell_envelope(cx, cz, cell) + 1 - oy;
                    assert_eq!(envelope.row(x, z), want, "level {level}, column ({x}, {z})");
                    assert_eq!(
                        envelope.top(x, z),
                        snapshot.cell_surface_height(cx, cz, cell) + 1 - oy,
                        "level {level}, column ({x}, {z}): its own top"
                    );
                    assert_eq!(
                        envelope.floor(x, z),
                        snapshot.cell_floor(cx, cz, cell) + 1 - oy,
                        "level {level}, column ({x}, {z}): its lowest column"
                    );
                }
            }
            let Some(geometry) = mesh_node(&snapshot, &registry, &|_| 0, node, blocks) else {
                assert_eq!(below, 1, "the node holding the surface is drawn");
                continue;
            };
            // What rises, from the mesher's whole quads: per top its four
            // corners as `(place, side)` in the cover's order, its extent
            // and its rise.
            let faces = mesh_node_faces(&snapshot, &registry, &|_| 0, node, blocks)
                .expect("a drawn node has faces");
            // Every cover as a box: its footprint, its row and its rise.
            let mut boxes = Vec::new();
            assert!(
                faces.late_cover.is_empty(),
                "the faces alone carry no cover"
            );
            let mut want = Vec::new();
            for quad in faces.mesh.quads() {
                if quad[0].face() != cubara_voxel::Face::PosY {
                    continue;
                }
                tops += 1;
                let span = |f: fn(&cubara_voxel::Vertex) -> u32| {
                    (
                        quad.iter().map(f).min().unwrap(),
                        quad.iter().map(f).max().unwrap(),
                    )
                };
                let ((x0, x1), (z0, z1)) = (span(|v| v.x()), span(|v| v.z()));
                let row = quad[0].y() as i32;
                let c = cell as u32;
                // Over the cells it is the top of; none, and it is a cave's
                // floor, which does not rise.
                let Some(highest) = (z0 / c..z1 / c)
                    .flat_map(|z| (x0 / c..x1 / c).map(move |x| (x, z)))
                    .filter(|&(x, z)| row >= envelope.top(x as i32, z as i32))
                    .map(|(x, z)| envelope.row(x as i32, z as i32))
                    .max()
                else {
                    under += 1;
                    continue;
                };
                let rise = (highest - row).max(0) as u32;
                if rise == 0 {
                    continue;
                }
                rising += 1;
                boxes.push(((x0, x1), (z0, z1), row, rise as i32));
                let y = quad[0].y();
                for (high_z, high_x) in [(false, false), (true, false), (true, true), (false, true)]
                {
                    let place = (
                        if high_x { x1 } else { x0 },
                        y,
                        if high_z { z1 } else { z0 },
                    );
                    want.push((place, (high_z, high_x), (z1 - z0, x1 - x0), rise));
                }
            }
            let got: Vec<_> = geometry
                .late_cover
                .vertices
                .iter()
                .map(|v| (v.position(), v.high(), v.extent(), v.rise()))
                .collect();
            assert_eq!(
                got, want,
                "level {level}: every top that rises, by its own corners"
            );
            assert_eq!(geometry.late_cover.indices.len(), want.len() / 4 * 6);
            // Every cell whose own top lies in this node and under its
            // envelope has a cover standing from that top to the envelope:
            // the ground the sky sees is raised, all of it.
            for z in 0..16 {
                for x in 0..16 {
                    let (top, high) = (envelope.top(x, z), envelope.row(x, z));
                    if !(1..=extent).contains(&top) || high <= top {
                        continue;
                    }
                    let (bx, bz) = ((x * cell) as u32, (z * cell) as u32);
                    assert!(
                        boxes.iter().any(|&((x0, x1), (z0, z1), row, rise)| {
                            (x0..x1).contains(&bx)
                                && (z0..z1).contains(&bz)
                                && row == top
                                && row + rise >= high
                        }),
                        "level {level}, column ({x}, {z}): its top at row {top} has no cover \
                         up to {high}"
                    );
                    held += 1;
                }
            }
        }
        assert!(
            tops > 100 && rising * 4 > tops,
            "{rising} of {tops} tops rise"
        );
        println!("{under} tops under their columns' own, {held} cells held");
        assert!(
            held > 100,
            "{held} cells whose own top is held to its envelope"
        );
    }

    /// **The cover is the whole quads', whatever the watertight pass split**
    /// (collision 3 of #484's parking note; §9.25): over the same mountain,
    /// with every T-junction split ([`Watertight::SplitAll`], the variant
    /// that splits most), tops that rise are among the quads the pass fans
    /// into more triangles and whose corner bits it turns into seal
    /// directions -- and the cover read off that drawn mesh is the one the
    /// game hands over, read off the whole quads, its walls in the sides of
    /// their blocks. Goes red if the cover is read six indices at a time or
    /// a corner's side off its corner bits, or if the game's walls wear
    /// their tops.
    #[test]
    fn the_cover_is_the_whole_quads_whatever_the_watertight_pass_split() {
        let world = World::over_test_land(crate::DEFAULT_SEED);
        let snapshot = world.snapshot();
        // Grass with a side of its own, and every texture a layer of its own:
        // a wall that wears its top's shows.
        let registry = registry_with_grass(Faces::Sided {
            top: "grass_top".to_string(),
            side: "grass_side".to_string(),
            bottom: "cubara:soil".to_string(),
        });
        let names = registry.texture_names();
        let layer_of = |name: &str| names.iter().position(|n| *n == name).unwrap() as u32;
        let walls = WallLayers::of(&registry, &layer_of);
        let mut sided = 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let (px, pz) = (336 * 16, 213 * 16);
        let (mut turned, mut split, mut covered) = (0, 0, 0);
        for level in 1..=3u32 {
            let extent = 16 << level;
            let ground = snapshot.surface_height(px, pz).div_euclid(extent);
            for (dx, dy, dz) in [(0, 0, 0), (1, 0, 0), (0, 0, 1), (-1, 0, 0), (0, -1, 0)] {
                let node = NodeKey::new(
                    level,
                    [
                        px.div_euclid(extent) + dx,
                        ground + dy,
                        pz.div_euclid(extent) + dz,
                    ],
                );
                let Some(chunk) = snapshot.node_at(node, blocks) else {
                    continue;
                };
                let (Some(envelope), Some(faces), Some(game)) = (
                    chunk.envelope(),
                    mesh_node_faces(&snapshot, &registry, &layer_of, node, blocks),
                    mesh_node(&snapshot, &registry, &layer_of, node, blocks),
                ) else {
                    continue;
                };
                let whole = LateCover::of(&faces.mesh, &envelope, &walls);
                assert_eq!(game.late_cover, whole, "{node:?}: the game's cover");
                let drawn = Watertight::SplitAll.drawn(level, faces.mesh);
                assert_eq!(
                    LateCover::of(&drawn, &envelope, &walls),
                    whole,
                    "{node:?}: read off the drawn mesh"
                );
                assert_eq!(
                    LateCover::of(&game.mesh, &envelope, &walls),
                    whole,
                    "{node:?}: read off the game's own drawn mesh"
                );
                covered += whole.tops();
                sided += whole
                    .vertices
                    .iter()
                    .filter(|v| v.wall_layer() != v.shading().2)
                    .count();
                // How much of the hazard this node shows: rising tops whose
                // corner bits the pass turned, and whose edges it split.
                let rises: std::collections::BTreeSet<(u32, u32, u32)> =
                    whole.vertices.chunks(4).map(|q| q[0].position()).collect();
                let before = mesh_node_faces(&snapshot, &registry, &layer_of, node, blocks)
                    .expect("meshed a moment ago")
                    .mesh;
                for (k, (a, b)) in before.quads().zip(drawn.quads()).enumerate() {
                    let low = a
                        .iter()
                        .map(|v| (v.x(), v.y(), v.z()))
                        .min_by_key(|&(x, _, z)| (z, x))
                        .unwrap();
                    if a[0].face() != cubara_voxel::Face::PosY || !rises.contains(&low) {
                        continue;
                    }
                    turned += a.iter().zip(b).any(|(a, b)| a.corner() != b.corner()) as u32;
                    let base = 4 * k as u32;
                    let triangles = drawn
                        .indices
                        .chunks(3)
                        .filter(|t| t.iter().any(|&i| (base..base + 4).contains(&i)))
                        .count();
                    split += (triangles > 2) as u32;
                }
            }
        }
        println!("{covered} rising tops, {turned} with a corner the pass turned, {split} split");
        assert!(sided > 0, "no top that rises here has a side of its own");
        assert!(
            covered > 100 && turned > 0 && split > 0,
            "of {covered} tops that rise, the pass turned the corner bits of {turned} and split {split}: \
             the fixture must show both"
        );
    }

    /// **A coarse node's tree sweeps up to its trunk's cell's envelope**
    /// (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): over the hills
    /// round spawn, every tree a node of levels 1 to 3 draws carries the
    /// face row over the highest column of the cell its trunk stands on,
    /// less its foot -- what the node's top face there rises to. Read off
    /// the node's own envelope as a mesh job does (`build_node`), and the
    /// same worked out from the world where none is given. Goes red if a
    /// tree reads another cell or another rule, or rises by nothing.
    #[test]
    fn a_coarse_nodes_trees_rise_to_their_cells_envelope() {
        let world = World::new();
        let snapshot = world.snapshot();
        let registry = test_registry();
        let ground = TerrainBlocks::from_registry(&registry);
        let blocks = TerrainBlocks {
            oak: Some(crate::worldgen::Oak {
                log: ground.stone,
                leaves: ground.stone,
                grows_on: ground.grass.into(),
                height: (4, 6),
                canopy_radius: 2,
                density: 2,
                leaf_reach: 6,
            }),
            ..ground
        };
        let (mut trees, mut rising, mut dropping, mut lower) = (0, 0, 0, 0);
        for (px, pz) in [(0i32, 0i32), (300, -200), (-250, 350), (640, 640)] {
            for level in 1..=3u32 {
                let extent = 16 << level;
                let node = NodeKey::new(
                    level,
                    [
                        px.div_euclid(extent),
                        snapshot.surface_height(px, pz).div_euclid(extent),
                        pz.div_euclid(extent),
                    ],
                );
                let built = build_node(&snapshot, &registry, &|_| 0, node, blocks);
                if built.geometry.is_none() {
                    continue;
                }
                let worked_out = node_trees(&snapshot, node, blocks, None, None);
                assert_eq!(
                    built
                        .trees
                        .iter()
                        .map(|t| (t.site, t.rise, t.drop))
                        .collect::<Vec<_>>(),
                    worked_out
                        .iter()
                        .map(|t| (t.site, t.rise, t.drop))
                        .collect::<Vec<_>>(),
                    "level {level} at ({px}, {pz}): its own envelope against the world's"
                );
                let w = node.extent_chunks();
                for t in &built.trees {
                    let (x0, z0) = (t.site.x.div_euclid(w) * w, t.site.z.div_euclid(w) * w);
                    let want = (snapshot.cell_envelope(x0, z0, w) + 1 - t.site.base).max(0);
                    assert_eq!(t.rise, want, "level {level}: {:?}", t.site);
                    // And down to its cell's lowest column: the same site
                    // at a finer level stands no lower.
                    let want = (t.site.base - (snapshot.cell_floor(x0, z0, w) + 1)).max(0);
                    assert_eq!(t.drop, want, "level {level}: {:?} sweeps down", t.site);
                    // Where every finer level stands this tree, by its own
                    // top for the trunk's cell: inside the sweep.
                    let mut finer = w / 2;
                    while finer >= 1 {
                        let foot = snapshot.cell_surface_height(
                            t.site.x.div_euclid(finer) * finer,
                            t.site.z.div_euclid(finer) * finer,
                            finer,
                        ) + 1;
                        assert!(
                            (t.site.base - t.drop..=t.site.base + t.rise).contains(&foot),
                            "level {level}: {:?} stands at {foot} in cells {finer} wide, \
                             outside its sweep of -{} to +{}",
                            t.site,
                            t.drop,
                            t.rise
                        );
                        lower += (foot < t.site.base) as u32;
                        finer /= 2;
                    }
                    trees += 1;
                    rising += (t.rise > 0) as u32;
                    dropping += (t.drop > 0) as u32;
                }
            }
        }
        assert!(
            trees > 20 && rising * 4 > trees,
            "{rising} of {trees} trees rise"
        );
        // The case the drop exists for is not a corner: trees that sweep
        // down, and finer levels standing a tree under the coarse one.
        assert!(
            dropping * 4 > trees && lower > 0,
            "{dropping} of {trees} trees sweep down; {lower} finer feet stand lower"
        );
    }

    /// **Flat ground is drawn at its surface at every level** (issue #423;
    /// found by the lead's audit of the 512-block ring, 2026-11-20). A field
    /// made by hand, flat at height `t`, as each coarse level generates and
    /// meshes it: the top faces stand at `t + 1`, where level 0's do -- for
    /// every `t` mod 4.
    ///
    /// Level 3 used to round its top to rows of four blocks: -1, +2, +1, 0
    /// blocks off for `t` mod 4 = 0, 1, 2, 3. On a plain at 1 mod 4 it stood
    /// two blocks above level 2, a wall ringing the player 512 blocks out.
    #[test]
    fn a_flat_field_is_drawn_at_its_surface_at_every_level() {
        use crate::worldgen::NodeGround;
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &layer_of,
        };
        let blocks = TerrainBlocks::from_registry(&registry);
        let gen = crate::WorldGen::new(World::new().seed());
        let mut failures = Vec::new();
        for t in 40..48i32 {
            for level in 1..=3u32 {
                let node = NodeKey::new(level, [0, 0, 0]);
                let (w, v) = (node.extent_chunks(), node.cell_height_blocks());
                let flat = NodeGround::over(
                    [0, 0],
                    w,
                    |_, _| crate::worldgen::Column::whole(t),
                    |_, _, _| None,
                );
                // The node that holds the surface.
                let oy = t.div_euclid(16 * w) * 16 * w;
                let chunk = gen.generate_aniso_over([0, oy, 0], w, v, blocks, &flat);
                let mesh = chunk.build_mesh(&ctx);
                // Each cell's highest top face, in blocks from the node's foot.
                let mut tops = std::collections::BTreeMap::<(u32, u32), u32>::new();
                for quad in mesh.vertices.chunks(4) {
                    if quad[0].face() != cubara_voxel::Face::PosY {
                        continue;
                    }
                    let lo =
                        |f: fn(&cubara_voxel::Vertex) -> u32| quad.iter().map(f).min().unwrap();
                    let hi =
                        |f: fn(&cubara_voxel::Vertex) -> u32| quad.iter().map(f).max().unwrap();
                    for z in (lo(|q| q.z())..hi(|q| q.z())).step_by(w as usize) {
                        for x in (lo(|q| q.x())..hi(|q| q.x())).step_by(w as usize) {
                            let top = tops.entry((x, z)).or_default();
                            *top = (*top).max(quad[0].y());
                        }
                    }
                }
                // The world's caves still carve this field (it is not where
                // the world's own ground is, so they are many) and open a
                // pit in some cells. Nothing stands above the surface, and
                // a good part of the field is at it: a quarter of the cells
                // at least (chosen, not derived; 105 to 185 of 256 are).
                let highest = oy + tops.values().copied().max().unwrap_or(0) as i32;
                let at_it = tops.values().filter(|&&y| oy + y as i32 == t + 1).count();
                if highest != t + 1 || at_it < 64 {
                    failures.push(format!(
                        "surface {t} (mod 4 = {}), level {level}: the highest top face is at {highest}, level 0's is at {}; {at_it} of 256 cells are there",
                        t % 4,
                        t + 1
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "\n  {}", failures.join("\n  "));
    }

    /// **A node's job reads no column on its own** (the cold start of the
    /// maps' world): one tile covers everything `build_node` reads -- the
    /// node, its morph ring, its borders, its parent -- so the single-column
    /// reads are none, at every level; and the node built over the tile is
    /// the node built column by column, to the byte.
    #[test]
    fn a_node_job_reads_no_single_column_and_builds_the_same_node() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let snap = world.snapshot();
        let surface = snap.surface_height(40, -25);
        let mut built = 0;
        for level in 0..=3u32 {
            let chunk = ChunkCoord::new(2, surface.div_euclid(16), -2);
            let node = NodeKey::containing(chunk, level);
            snap.prepare_node(node);
            let before = snap.maps().single_reads();
            let tiled_build = build_node(&snap, &registry, &layer_of, node, blocks);
            let singles = snap.maps().single_reads() - before;
            assert_eq!(
                singles, 0,
                "level {level}: single-column reads in a node job"
            );
            // The reference: the same job over the world as it is, read a column at a time.
            let parents = |p| parent_faces(&snap, &registry, &layer_of, p, blocks);
            let parents = Some(&parents as &Parents);
            let plain = build_node_in(&snap, &registry, &layer_of, node, blocks, parents, None);
            let (a, b) = (
                plain.geometry.as_ref().map(|g| &g.mesh),
                tiled_build.geometry.as_ref().map(|g| &g.mesh),
            );
            assert_eq!(a.is_some(), b.is_some(), "level {level}: drawn or not");
            if let (Some(a), Some(b)) = (a, b) {
                assert!(
                    a.vertices == b.vertices && a.indices == b.indices,
                    "level {level}: the tile changed the mesh"
                );
            }
            assert_eq!(plain.links, tiled_build.links, "level {level}: links");
            built += usize::from(plain.geometry.is_some());
        }
        assert!(built >= 2, "the nodes were drawn ground, not sky ({built})");
    }

    /// **A node's job works each column out once** ([`WorldGen::remembering`]):
    /// its own ground, its border and its morph are read from one memory,
    /// the job's. It holds at least the node's own columns and the ring of
    /// one around them -- the generator read them through it -- and what is
    /// meshed after that finds most of what it asks already there.
    ///
    /// [`WorldGen::remembering`]: crate::worldgen::WorldGen::remembering
    #[test]
    fn a_node_job_remembers_its_columns() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let snap = world.snapshot();
        let surface = snap.surface_height(40, -25);
        for level in 1..=3u32 {
            let node = NodeKey::containing(ChunkCoord::new(2, surface.div_euclid(16), -2), level);
            let job = snap.tiled_for(node);
            let remembered = || job.columns_worked_out().expect("a job remembers");
            assert_eq!(remembered(), 0);
            let chunk = job.node_at(node, blocks).expect("ground");
            let own = (16 * node.extent_chunks() as usize + 2).pow(2);
            let generated = remembered();
            // (Not each of the ring has to be asked for: on steep land three were not.)
            assert!(
                generated * 100 >= own * 99,
                "level {level}: the generator read {generated} of its {own} columns from the job"
            );
            mesh_chunk_with(&job, &registry, &layer_of, node, blocks, &chunk, None, None);
            let more = remembered() - generated;
            assert!(
                more < own,
                "level {level}: the border worked out {more} columns beside the node's {own}"
            );
        }
    }

    /// **A ground shared between jobs changes no node** (issue #492): meshed
    /// one after another from one [`JobCache`], every node of a column and of
    /// its neighbours is what it is by itself -- at every level, in the light
    /// of the world as the game's jobs are, with blocks broken after the
    /// ground was worked out, and after another world's nodes over the same
    /// places.
    #[test]
    fn a_shared_ground_builds_the_nodes_a_job_of_its_own_builds() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let same = |a: &BuiltNode, b: &BuiltNode, what: &str| {
            let at = format!("{:?}, {what}", a.node);
            let of = |b: &BuiltNode| {
                b.geometry
                    .as_ref()
                    .map(|g| (g.mesh.vertices.clone(), g.mesh.indices.clone()))
            };
            assert_eq!(of(a), of(b), "{at}: the mesh");
            let water = |b: &BuiltNode| b.water.as_ref().map(|w| w.indices.len());
            assert_eq!(water(a), water(b), "{at}: the water");
            assert_eq!(a.trees.len(), b.trees.len(), "{at}: the trees");
            assert!(a.links == b.links, "{at}: the links");
        };
        let cache = JobCache::default();
        let (mut drawn, mut shaded) = (0, 0);
        for seed in [3, 4] {
            let mut world = World::with_seed(seed);
            // Each side works out for itself what the land is to light.
            let [alone, together] = [(); 2].map(|()| FactsCache::new(blocks, &registry));
            let y = world.surface_height(40, -25);
            for round in 0..2 {
                let snap = Arc::new(world.snapshot());
                for level in 0..=3u32 {
                    let foot = NodeKey::containing(ChunkCoord::new(2, y.div_euclid(16), -2), level);
                    for [dx, dy, dz] in [[0, 0, 0], [0, -1, 0], [0, 1, 0], [1, 0, 0], [-3, 0, 1]] {
                        let [x, y, z] = foot.pos;
                        let node = NodeKey::new(level, [x + dx, y + dy, z + dz]);
                        let own = build_node_with(
                            &snap,
                            &registry,
                            &layer_of,
                            node,
                            blocks,
                            None,
                            Some(&alone),
                        );
                        let shared = build_node_shared(
                            &snap,
                            &registry,
                            &layer_of,
                            node,
                            blocks,
                            &cache,
                            false,
                            Some(&together),
                        );
                        same(&shared, &own, &format!("seed {seed}, round {round}"));
                        drawn += u32::from(own.geometry.is_some());
                        shaded += u32::from(own.geometry.is_some_and(|g| {
                            let mut corners = g.mesh.vertices.iter();
                            corners.any(|v| v.sky() < u32::from(cubara_voxel::MAX_LIGHT))
                        }));
                    }
                }
                for k in 0..6 {
                    world.set_block(40, y - k, -25, cubara_voxel::BlockId::AIR);
                }
            }
        }
        assert!(drawn > 40, "{drawn} nodes with something in them");
        assert!(
            shaded > 10,
            "{shaded} nodes with anything out of the daylight"
        );
    }

    /// **The ground under a column of nodes is worked out once**: the node over
    /// one that is meshed, and the one beside it, find it there; another level
    /// has its own, and what is kept stays within its budget.
    #[test]
    fn the_ground_under_a_column_of_nodes_is_worked_out_once() {
        let blocks = TerrainBlocks::from_registry(&test_registry());
        let snap = World::with_seed(3).snapshot();
        let cache = GroundCache::default();
        let node = NodeKey::new(1, [2, snap.surface_height(70, 70).div_euclid(32), 2]);
        let of = |n: NodeKey| cache.get(&snap, n);
        let count = |g: &crate::WorldGen| g.columns_worked_out().expect("it remembers");
        assert_eq!(count(&of(node)), 0);
        snap.over_ground(of(node), node)
            .node_at(node, blocks)
            .expect("ground");
        let worked_out = count(&of(node));
        assert!(worked_out >= 1024, "{worked_out} columns under a node");
        for beside in [[2, 9, 2], [3, 0, 2]] {
            assert_eq!(
                count(&of(NodeKey::new(1, beside))),
                worked_out,
                "{beside:?}"
            );
        }
        assert_eq!(count(&of(NodeKey::new(2, [1, 0, 1]))), 0, "a level's own");
        assert_eq!(count(&of(NodeKey::new(1, [4, 0, 2]))), 0, "further on");
        for k in 0..400 {
            of(NodeKey::new(0, [40 + 4 * k, 0, 0]));
        }
        let kept = cache.grounds.lock().unwrap();
        assert!(kept.columns <= GROUND_COLUMNS, "{} columns", kept.columns);
        let each: usize = kept
            .kept
            .iter()
            .map(|((l, ..), _)| ground_columns(*l))
            .sum();
        assert_eq!(kept.columns, each);
        assert!(kept.kept.len() > 100 && kept.kept.len() < 400);
    }

    /// **What a border is judged by, one cell at a time and nothing
    /// remembered**: the definition [`border_samples`] and
    /// [`NeighbourBlocks`] work out in whole columns.
    fn border_by_definition(
        world: &WorldSnapshot,
        node: NodeKey,
        blocks: TerrainBlocks,
        g: [i32; 3],
        want: Want,
    ) -> bool {
        let solid = |q: [i32; 3], at: u32| {
            if at > 0 {
                let w = 1 << at;
                let cell = world.cell_ground(q[0].div_euclid(w) * w, q[2].div_euclid(w) * w, w);
                return world.certainly_solid_at_v(q[1], at, &cell);
            }
            match want {
                Want::Any => world.is_solid_at(q[0], q[1], q[2], blocks),
                Want::All => {
                    let surface = world.surface_height(q[0], q[2]);
                    world.certainly_solid_at(q[0], q[1], q[2], surface, blocks)
                }
            }
        };
        let (level, w, o) = (node.level, node.extent_chunks(), node.world_origin());
        let p = [o[0] + g[0] * w, o[1] + g[1], o[2] + g[2] * w];
        let mut asked = vec![(p, level), (p, level + 1)];
        if level > 0 {
            // The finer cells of the outside cell that touch the node.
            let touches = |g: i32, upper: bool| match g {
                -1 => upper,
                16 => !upper,
                _ => true,
            };
            for (ux, uz) in [(false, false), (true, false), (false, true), (true, true)] {
                if touches(g[0], ux) && touches(g[2], uz) {
                    let half = |upper: bool| if upper { w / 2 } else { 0 };
                    asked.push(([p[0] + half(ux), p[1], p[2] + half(uz)], level - 1));
                }
            }
        }
        let mut answers = asked.into_iter().map(|(q, at)| solid(q, at));
        match want {
            Want::All => answers.all(|s| s),
            Want::Any => answers.any(|s| s),
        }
    }

    /// **A border worked out in whole columns says what it says one cell at a
    /// time** ([`border_by_definition`]): on every side of a node, at every
    /// level, for covering and for skirts, and what the neighbour of the
    /// node's own level holds there for shade and water. On steep ground, on
    /// ground a cave has opened, and across a shore, with blocks placed and
    /// broken along a border.
    #[test]
    fn a_border_is_what_its_cells_say_one_by_one() {
        use crate::worldgen::places;
        use cubara_voxel::BlockId;
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let mut world = World::new();
        let gen = crate::worldgen::WorldGen::with_maps(world.seed(), world.maps().clone());
        let (cx, cz) = places::coast(&gen, 96);
        let mut at = vec![places::mountain(&gen), (cx, cz)];
        at.extend(places::pits(&gen, 1));
        // Blocks broken and placed along two borders of the node of level 0 at
        // the first place, and of level 1's.
        let (x, z) = at[0];
        let (ox, oz) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
        for k in 0..16 {
            let y = world.surface_height(ox - 1, oz + k);
            world.set_block(ox - 1, y - k % 4, oz + k, BlockId::AIR);
            let y = world.surface_height(ox + k, oz + 16);
            world.set_block(ox + k, y + 1 + k % 3, oz + 16, BlockId::STONE);
        }
        let world = world.snapshot();
        let ring = |g: i32| g == -1 || g == 16;
        // Per level: how often each answer was given, beside the node and under
        // or over it, so that no case is one the test never saw.
        let mut seen = std::collections::BTreeMap::<(u32, bool, bool, bool), usize>::new();
        let mut water = 0;
        for (x, z) in at {
            let cy = world.surface_height(x, z).div_euclid(16);
            for level in 0..=3u32 {
                let home = NodeKey::containing(
                    ChunkCoord::new(x.div_euclid(16), cy, z.div_euclid(16)),
                    level,
                );
                for dy in -1..=1 {
                    let node = NodeKey::new(level, [home.pos[0], home.pos[1] + dy, home.pos[2]]);
                    let job = world.tiled_for(node);
                    let reads = NeighbourBlocks::new(&job, &registry, node, blocks);
                    let rows = border_rows(node);
                    // Every row at the fine levels; every fifth at the coarse
                    // ones, whose rows are many and alike.
                    let stride = if level < 2 { 1 } else { 5 };
                    let cells = (-1..=16).flat_map(|gz| (-1..=16).map(move |gx| (gx, gz)));
                    for (gx, gz) in cells {
                        let shade = shade_rows(node);
                        for gy in (-shade..rows + shade)
                            .filter(|r| !(0..rows).contains(r) || r % stride == 0)
                        {
                            let g = [gx, gy, gz];
                            let over = !(0..rows).contains(&gy);
                            let outside = [ring(gx), over, ring(gz)];
                            let axes = outside.iter().filter(|&&o| o).count();
                            if axes == 0 {
                                continue;
                            }
                            // A face is covered by a cell one step out on one
                            // axis.
                            for want in [Want::All, Want::Any] {
                                if axes > 1 || !(-1..=rows).contains(&gy) {
                                    continue;
                                }
                                let found =
                                    border_samples(&job, node, blocks, &reads.ground, g, want);
                                let is = border_by_definition(&world, node, blocks, g, want);
                                let any = want == Want::Any;
                                assert_eq!(found, is, "{node:?} at {g:?}, any: {any}");
                                *seen.entry((level, over, any, is)).or_default() += 1;
                            }
                            // Shade and water look diagonally as well, and
                            // shade as far up and down as a cell is wide.
                            let w = node.extent_chunks();
                            let o = node.world_origin();
                            let p = [o[0] + gx * w, o[1] + gy, o[2] + gz * w];
                            let is = if level == 0 {
                                let block = world.block_at(p[0], p[1], p[2], blocks);
                                if registry.is_solid(block) {
                                    Beside::Solid
                                } else if registry.is_water(block) {
                                    Beside::Water
                                } else {
                                    Beside::Open
                                }
                            } else {
                                let cell = world.cell_ground(
                                    p[0].div_euclid(w) * w,
                                    p[2].div_euclid(w) * w,
                                    w,
                                );
                                if world.certainly_solid_at_v(p[1], level, &cell) {
                                    Beside::Solid
                                } else if world.water_at_v(p[1], level, &cell) {
                                    Beside::Water
                                } else {
                                    Beside::Open
                                }
                            };
                            // Twice: worked out, and remembered.
                            assert_eq!(reads.beside(gx, gy, gz), is, "{node:?} beside {g:?}");
                            assert_eq!(reads.beside(gx, gy, gz), is, "{node:?} again {g:?}");
                            water += usize::from(is == Beside::Water);
                        }
                    }
                }
            }
        }
        for level in 0..=3u32 {
            for (over, any, is) in [false, true].into_iter().flat_map(|a| {
                [false, true]
                    .into_iter()
                    .flat_map(move |b| [(a, b, false), (a, b, true)])
            }) {
                assert!(
                    seen.contains_key(&(level, over, any, is)),
                    "level {level}: no case of over {over}, any {any}, answer {is}"
                );
            }
        }
        assert!(water > 100, "only {water} cells of water beside a node");
    }

    /// **Over the highest water there can be nobody looks for it**
    /// ([`NeighbourBlocks::beside_water`]). Round a chunk of open sea no cell over its
    /// surface is looked at; a player's water there is seen all the same; and along a river,
    /// which stands higher from chunk to chunk, the answer is what is there.
    #[test]
    fn over_the_highest_water_nobody_looks_for_it() {
        use crate::worldgen::{places, SEA_LEVEL};
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let mut world = World::new();
        let size = cubara_voxel::Chunk::SIZE as i32;
        let round: Vec<[i32; 2]> = (0..(size + 2) * (size + 2))
            .map(|k| [k % (size + 2) - 1, k / (size + 2) - 1])
            .filter(|at| at.iter().any(|v| [-1, size].contains(v)))
            .collect();

        // Open sea, with no river in reach.
        let at_the_surface =
            |(x, z): (i32, i32)| NodeKey::containing(ChunkCoord::from_block(x, SEA_LEVEL, z), 0);
        let sea = places::rings(1_024, 60)
            .filter(|&(x, z)| world.surface_height(x, z) < SEA_LEVEL - 8)
            .map(at_the_surface)
            .filter(|n| world.snapshot().tiled_for(*n).highest_water_beside(*n) == SEA_LEVEL)
            .take(4);
        let sea: Vec<NodeKey> = sea.collect();
        assert_eq!(sea.len(), 4);
        for &node in &sea {
            let job = world.snapshot().tiled_for(node);
            let reads = NeighbourBlocks::new(&job, &registry, node, blocks);
            let row = SEA_LEVEL - node.world_origin()[1];
            for &[x, z] in &round {
                assert_eq!(reads.beside_water(x, row, z), Beside::Water, "{node:?}");
                assert_eq!(reads.beside_water(x, row + 1, z), Beside::Open, "{node:?}");
                let slot = reads.slot([x, row + 1, z]).expect("a cell round the node");
                assert!(
                    reads.seen[slot].get().is_none(),
                    "{node:?}: {x} {z} was asked"
                );
            }
        }

        // A player's water one block over the sea, in the column beside the chunk.
        let node = sea[0];
        let [x, y, z] = node.world_origin();
        let row = SEA_LEVEL + 1 - y;
        world.set_block(x - 1, SEA_LEVEL + 1, z + 3, blocks.water);
        let job = world.snapshot().tiled_for(node);
        let reads = NeighbourBlocks::new(&job, &registry, node, blocks);
        assert_eq!(reads.beside_water(-1, row, 3), Beside::Water);
        assert_eq!(reads.beside_water(-1, row, 4), Beside::Open);

        // Along a river, from chunk to chunk at the height it has there: the same answer as to
        // who looks.
        let gen = crate::WorldGen::with_maps(world.seed(), world.maps().clone());
        let start = places::shore(&gen, places::Water::River).map(|v| v.div_euclid(size));
        let (mut known, mut next) = (BTreeSet::from([start]), vec![start]);
        let (mut chunks, mut wet) = (0, 0);
        while let Some([cx, cz]) = next.pop().filter(|_| chunks < 40) {
            let [x0, z0] = [cx * size, cz * size];
            let tile = gen.tiled([x0, z0], [x0 + size - 1, z0 + size - 1]);
            let columns = (0..size * size).map(|k| tile.column(x0 + k % size, z0 + k / size));
            let of_the_river = columns.filter(|c| c.flow != 0);
            let Some(top) = of_the_river.filter_map(|c| c.water_top).max() else {
                continue;
            };
            chunks += 1;
            let node = NodeKey::containing(ChunkCoord::from_block(x0, top, z0), 0);
            let job = world.snapshot().tiled_for(node);
            let reads = NeighbourBlocks::new(&job, &registry, node, blocks);
            for &[x, z] in &round {
                for y in 0..=size {
                    let is = reads.beside(x, y, z) == Beside::Water;
                    let said = reads.beside_water(x, y, z) == Beside::Water;
                    assert_eq!(said, is, "{node:?}: {x} {y} {z}");
                    wet += usize::from(is);
                }
            }
            let beside = [[1, 0], [-1, 0], [0, 1], [0, -1]].map(|[dx, dz]| [cx + dx, cz + dz]);
            next.extend(beside.into_iter().filter(|chunk| known.insert(*chunk)));
        }
        assert_eq!(chunks, 40, "the river is too short");
        assert!(
            wet > 100,
            "{wet} wet cells beside {chunks} chunks of a river"
        );
    }

    /// **A cell a face is shaded from is looked up once**, then read from the
    /// node's memory (`NeighbourBlocks::seen`): up to eight faces round it ask
    /// for the same cell. What is kept is what is answered, so a cell kept as
    /// something else is answered as that, at every level.
    #[test]
    fn a_shaded_cell_is_looked_up_once() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new().snapshot();
        let top = world.surface_height(5, 5);
        for level in 0..=3u32 {
            let node = NodeKey::containing(ChunkCoord::from_block(5, top, 5), level);
            let reads = NeighbourBlocks::new(&world, &registry, node, blocks);
            // Beside the node's west side, on one of its own rows.
            let g = [-1, 3, 7];
            let first = reads.beside(g[0], g[1], g[2]);
            let slot = reads.slot(g).expect("a face is shaded from it");
            let kept = reads.seen[slot].get().expect("kept");
            assert_eq!(kept.0, first, "level {level}");
            let other = if first == Beside::Solid {
                Beside::Open
            } else {
                Beside::Solid
            };
            // What it is to light is kept beside it, and read from there too.
            reads.seen[slot].set(Some((other, !kept.1)));
            assert_eq!(reads.beside(g[0], g[1], g[2]), other, "level {level}");
            assert_eq!(
                reads.passes_light(g[0], g[1], g[2]),
                !kept.1,
                "level {level}"
            );
        }
    }

    /// **Idle workers make the eye's regions** (decision 5, without a timer):
    /// told once, the pool's workers make every region of the list and go back to
    /// waiting, and none of them is made by a caller in place.
    #[test]
    fn idle_mesh_workers_make_the_regions_of_the_list() {
        let world = World::new();
        let maps = world.maps().clone();
        maps.follow([0.0, 0.0], [1.0, 0.0], 6_000.0);
        let list = maps.current_list().expect("a list");
        assert!(!list.keys().is_empty());
        let pool = MeshPool::new(2, 1);
        pool.pump_regions(&maps);
        let mut polls = 0u32;
        while list.done() < list.keys().len() {
            polls += 1;
            assert!(polls < 3000, "the workers did not finish the list");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(maps.made_by_others(), 0);
    }

    /// `NodeKey::drawn_row_blocks` is what a generated node says of itself:
    /// the lattice its mesh is built on, and `border_samples` is asked
    /// about, has rows that tall and fills the node -- at level 3 too, whose
    /// stored rows are four blocks.
    #[test]
    fn a_node_is_drawn_in_block_rows() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        for level in 0..=3u32 {
            let node = (-2..3)
                .map(|ny| NodeKey::new(level, [0, ny, 0]))
                .find_map(|node| world.node_at(node, blocks).map(|chunk| (node, chunk)));
            let (node, chunk) = node.expect("a node with ground in it");
            let rows = node.drawn_row_blocks();
            assert_eq!(chunk.mesh_scale()[1], rows, "level {level}");
            assert_eq!(
                chunk.mesh_dims()[1] as i32 * rows,
                16 * node.extent_chunks(),
                "level {level}: the rows fill the node"
            );
            assert_eq!(
                chunk.dims()[1] as i32 * node.cell_height_blocks(),
                16 * node.extent_chunks(),
                "level {level}: the stored rows fill it too"
            );
        }
    }

    #[test]
    fn an_edit_dirties_its_chunk_and_the_neighbours_it_borders() {
        let c = ChunkCoord::new;
        assert_eq!(
            chunks_affected_by_edit([5, 5, 5]),
            vec![c(0, 0, 0)],
            "interior"
        );
        assert_eq!(
            chunks_affected_by_edit([0, 5, 15]),
            vec![c(0, 0, 0), c(-1, 0, 0), c(0, 0, 1), c(-1, 0, 1)],
            "on two borders: and the chunk diagonal to both"
        );
        assert_eq!(
            chunks_affected_by_edit([0, 15, 0]),
            vec![
                c(0, 0, 0),
                c(-1, 0, 0),
                c(0, 1, 0),
                c(0, 0, -1),
                c(-1, 1, 0),
                c(-1, 0, -1),
                c(0, 1, -1),
                c(-1, 1, -1)
            ],
            "in a corner: all eight chunks that meet there"
        );
        // Negative coordinates: block -1 is local 15 of chunk -1.
        assert_eq!(
            chunks_affected_by_edit([-1, -16, 7]),
            vec![c(-1, -1, 0), c(0, -1, 0), c(-1, -2, 0), c(0, -2, 0)]
        );
    }

    /// **What a node reads of its neighbour is what the neighbour draws**
    /// (issue #430): for the same-level node beside it, across every border
    /// cell, [`NeighbourBlocks`] says solid exactly where that node's own
    /// drawn lattice is -- at every level, so a corner shaded across a node
    /// border sees the cell the player sees there.
    #[test]
    fn a_node_reads_the_cells_its_neighbour_draws() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let mut checked = 0usize;
        for level in 0..=3u32 {
            let size = 16 * (1i32 << level);
            for (k, (nx, nz)) in [(-3, 2), (1, -4), (5, 5)].into_iter().enumerate() {
                let h = world.surface_height(nx * size, nz * size);
                let ny = h.div_euclid(size) - (k as i32 % 2);
                let a = NodeKey::new(level, [nx, ny, nz]);
                // The neighbour along +x, and along +z.
                for (axis, b) in [
                    (0usize, NodeKey::new(level, [nx + 1, ny, nz])),
                    (2usize, NodeKey::new(level, [nx, ny, nz + 1])),
                ] {
                    let (Some(_), Some(beside)) =
                        (world.node_at(a, blocks), world.node_at(b, blocks))
                    else {
                        continue;
                    };
                    let reads = NeighbourBlocks::new(&world, &registry, a, blocks);
                    let dims = beside.mesh_dims().map(|n| n as i32);
                    for gy in 0..dims[1] {
                        for t in 0..dims[if axis == 0 { 2 } else { 0 }] {
                            let (outside, inside) = if axis == 0 {
                                ((dims[0], gy, t), (0, gy as usize, t as usize))
                            } else {
                                ((t, gy, dims[2]), (t as usize, gy as usize, 0))
                            };
                            let drawn =
                                registry.is_solid(beside.drawn(inside.0, inside.1, inside.2));
                            assert_eq!(
                                reads.solid(outside.0, outside.1, outside.2),
                                drawn,
                                "level {level}, {a:?} reads {outside:?}, its neighbour {b:?} draws {inside:?}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 5000, "only {checked} border cells compared");
    }

    /// What a node of `level` draws at world block `p`, for the water beside
    /// it: read off the node that holds the block, as the mesher reads it
    /// ([`NodeChunk::drawn`]). `chunks` caches generated nodes across calls.
    fn drawn_beside(
        world: &WorldSnapshot,
        registry: &BlockRegistry,
        blocks: TerrainBlocks,
        chunks: &mut HashMap<NodeKey, Option<NodeChunk>>,
        level: u32,
        p: [i32; 3],
    ) -> Beside {
        let size = 16 << level;
        let node = NodeKey::new(level, p.map(|c| c.div_euclid(size)));
        let chunk = chunks
            .entry(node)
            .or_insert_with(|| world.node_at(node, blocks));
        let Some(c) = chunk.as_ref() else {
            // A node of nothing: sky.
            return Beside::Open;
        };
        let (o, scale) = (node.world_origin(), c.mesh_scale());
        let i = |k: usize| ((p[k] - o[k]) / scale[k]) as usize;
        let block = c.drawn(i(0), i(1), i(2));
        if registry.is_solid(block) {
            Beside::Solid
        } else if registry.is_water(block) {
            Beside::Water
        } else {
            Beside::Open
        }
    }

    /// The nodes of `level` round a coast that the sea's surface runs
    /// through, and at level 0 the ones under them, where its bed is: the
    /// coast is the nearest to the origin on the default world, found by
    /// rule (`worldgen::places::coast`; where the sea is depends on the
    /// seed's maps, so no coordinate is written down).
    fn nodes_at_the_sea(level: u32) -> Vec<NodeKey> {
        let gen = crate::worldgen::WorldGen::new(World::new().seed());
        let (x, z) = crate::worldgen::places::coast(&gen, 96);
        let at = cubara_voxel::ChunkCoord::new(
            x.div_euclid(16),
            crate::worldgen::SEA_LEVEL.div_euclid(16),
            z.div_euclid(16),
        );
        let home = NodeKey::containing(at, level);
        let size = 16 << level;
        let ny = crate::worldgen::SEA_LEVEL.div_euclid(size);
        let mut nodes = Vec::new();
        // The nine round it: the sea lies on one side of a coast, and which
        // is the seed's.
        for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
            let (nx, nz) = (home.pos[0] + dx, home.pos[2] + dz);
            nodes.push(NodeKey::new(level, [nx, ny, nz]));
            if level == 0 {
                nodes.push(NodeKey::new(level, [nx, ny - 1, nz]));
            }
        }
        nodes
    }

    /// Water that runs over a chunk's border is one sheet there too: the
    /// chunks on both sides put the corners they share at one height with one
    /// foam, for each asks the world what stands across it
    /// (`cubara_voxel::stream`).
    #[test]
    fn a_running_sheet_crosses_a_chunks_border_unbroken() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        let registry = BlockRegistry::load(&dir).expect("the game's own blocks");
        let blocks = TerrainBlocks::from_registry(&registry);
        let named = |name: &str| registry.id_of(name).expect("a block of the game's");
        let mut world = World::new();
        // High over the land a floor, and over it water that runs toward +x,
        // thinner with every other block, from one chunk into the next.
        for x in 10..22 {
            for z in 3..9 {
                world.set_block(x, 400, z, named("cubara:stone"));
            }
            let water = named(&format!("cubara:water_flowing_{}", 1 + (x - 10) / 2));
            for z in 4..8 {
                world.set_block(x, 401, z, water);
            }
        }
        let on_border = |chunk: i32, x: u32| {
            let node = NodeKey::new(0, [chunk, 25, 0]);
            let built = build_node(&world, &registry, &|_| 0, node, blocks);
            let water = built.water.expect("water runs there");
            let corners = water.vertices.iter().filter(|v| v.x() == x);
            let mut corners: Vec<[u32; 3]> = corners
                .map(|v| [v.z(), v.y() * 16 - v.drop_16ths(), v.foam()])
                .collect();
            corners.sort_unstable();
            corners.dedup();
            corners
        };
        let (west, east) = (on_border(0, 16), on_border(1, 0));
        assert_eq!(west, east);
        // Five corners of the surface, and the foot of either rim.
        assert_eq!(west.len(), 5 + 2, "{west:?}");
    }

    /// **A spring is laid with its stream**, also where a chunk's border lies
    /// between the two and the spring's chunk has no water that runs: once, and
    /// not by the greedy pass as well. A pool the greedy pass keeps.
    #[test]
    fn a_spring_is_laid_with_its_stream_over_a_chunks_border() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        let registry = BlockRegistry::load(&dir).expect("the game's own blocks");
        let blocks = TerrainBlocks::from_registry(&registry);
        let named = |name: &str| registry.id_of(name).expect("a block of the game's");
        let mut world = World::new();
        for (x, z) in (12..20).flat_map(|x| (3..8).map(move |z| (x, z))) {
            world.set_block(x, 400, z, named("cubara:stone"));
        }
        for x in 16..20 {
            let water = named(&format!("cubara:water_flowing_{}", x - 15));
            world.set_block(x, 401, 5, water);
        }
        // The ways of the corners of every top in the chunk west of the border.
        let tops = |world: &World| {
            let node = NodeKey::new(0, [0, 25, 0]);
            let built = build_node(world, &registry, &|_| 0, node, blocks);
            let vertices = built.water.expect("water is there").vertices;
            let faces = vertices.as_chunks::<4>().0.iter();
            let tops = faces.filter(|q| q[0].face() == cubara_voxel::Face::PosY);
            tops.map(|q| q.map(|v| v.flow().0)).collect::<Vec<_>>()
        };
        world.set_block(15, 401, 5, named("cubara:water"));
        assert_eq!(tops(&world), [[1; 4]], "one top, and it runs east");
        // A change in its stream, two blocks past the border, is one of it too.
        let anew = chunks_whose_water_reads(&world, &registry, [[17, 401, 5]]);
        assert!(anew.contains(&ChunkCoord::new(0, 25, 0)), "{anew:?}");
        for (x, z) in [(14, 5), (14, 6), (15, 6)] {
            world.set_block(x, 401, z, named("cubara:water"));
        }
        let stands = cubara_voxel::water::STILL;
        assert_eq!(tops(&world), [[stands; 4]], "a pool, in one face");
    }

    /// **A change is seen by all the water that reads it** (`WATER_FLOW.md`
    /// T30): two and three blocks past the side of a sheet's chunk, and two
    /// under its floor, where no block's face looks.
    #[test]
    fn a_change_past_a_chunks_border_remeshes_the_water_that_reads_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        let registry = BlockRegistry::load(&dir).expect("the game's own blocks");
        let blocks = TerrainBlocks::from_registry(&registry);
        let named = |name: &str| registry.id_of(name).expect("a block of the game's");
        let (stone, thick) = (named("cubara:stone"), named("cubara:water_flowing_1"));
        let falls = named("cubara:water_falling");
        // High over the land. A floor with water on it, from one chunk into
        // the next, where a fall comes down two blocks past the border.
        let floor = || {
            let mut world = World::new();
            for x in 12..20 {
                world.set_block(x, 407, 8, stone);
                world.set_block(x, 408, 8, thick);
            }
            world
        };
        let (level, mut beside) = (floor(), floor());
        beside.set_block(17, 409, 8, falls);
        // A fall down through a chunk's floor, that will land beside it.
        let mut under = World::new();
        for y in 396..403 {
            under.set_block(8, y, 8, falls);
        }
        let reads = ChunkCoord::new(0, 25, 0);
        for (mut world, pos, now) in [
            (beside, [17, 410, 8], falls),
            (level, [18, 408, 8], falls),
            (under, [9, 398, 8], stone),
        ] {
            let sheet = |world: &World| {
                let node = NodeKey::new(0, [reads.x, reads.y, reads.z]);
                let water = build_node(world, &registry, &|_| 0, node, blocks).water;
                water.expect("water runs there").vertices
            };
            let before = sheet(&world);
            world.set_block(pos[0], pos[1], pos[2], now);
            assert_ne!(before, sheet(&world), "{pos:?} is read");
            assert!(!chunks_affected_by_edit(pos).contains(&reads), "{pos:?}");
            let anew = chunks_whose_water_reads(&world, &registry, [pos]);
            assert!(anew.contains(&reads), "{pos:?}: {anew:?}");
            let dry = |c: &ChunkCoord| !world.water_was_put_in(*c, &registry);
            assert!(!anew.iter().any(dry), "{pos:?}: {anew:?}");
        }
    }

    /// **What a node reads beside its water is what the neighbour holds**
    /// (issue #341): for the same-level node beside it, across every border
    /// cell, [`NeighbourBlocks::beside`] says water, solid or open exactly
    /// as that node's own drawn lattice has it -- at every level. Solid is
    /// the #430 test above again, at the sea; water is what this adds, and
    /// the rule a coarse node holds water by ([`World::water_at_v`]) is what
    /// it holds to the nodes the generator makes.
    #[test]
    fn a_node_reads_the_water_its_neighbour_holds() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let mut chunks = HashMap::new();
        for level in 0..=3u32 {
            let mut seen = [0usize; 3];
            for a in nodes_at_the_sea(level) {
                if world.node_at(a, blocks).is_none() {
                    continue;
                }
                let reads = NeighbourBlocks::new(&world, &registry, a, blocks);
                let (o, w) = (a.world_origin(), a.extent_chunks());
                let n = 16 * w;
                // Every cell one step outside the node on one axis.
                for axis in 0..3usize {
                    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                    let cells = |k: usize| if k == 1 { n } else { 16 };
                    let step = |k: usize| if k == 1 { 1 } else { w };
                    for out in [-1, cells(axis)] {
                        for i in 0..cells(b) {
                            for j in 0..cells(c) {
                                let mut g = [0i32; 3];
                                g[axis] = out;
                                g[b] = i;
                                g[c] = j;
                                let p = [
                                    o[0] + g[0] * step(0),
                                    o[1] + g[1] * step(1),
                                    o[2] + g[2] * step(2),
                                ];
                                let drawn =
                                    drawn_beside(&world, &registry, blocks, &mut chunks, level, p);
                                assert_eq!(
                                    reads.beside(g[0], g[1], g[2]),
                                    drawn,
                                    "level {level}, {a:?} reads {g:?} (block {p:?})"
                                );
                                seen[drawn as usize] += 1;
                            }
                        }
                    }
                }
            }
            let [open, water, solid] = seen;
            assert!(
                open > 100 && water > 100 && solid > 100,
                "level {level}: {open} open, {water} water and {solid} solid cells compared"
            );
        }
    }

    /// **A sea is drawn once** (issue #341, decision 1, across node
    /// borders): the water faces a node's mesh holds are exactly the faces
    /// between a cell of its water and a cell that is neither water nor
    /// solid, with the cell beside it read off the node that draws it --
    /// the neighbour, at a border. No face toward more water or toward the
    /// bank, so no sheet of water where two nodes of one sea meet; and no
    /// face left out, so no side of the water open at a border either.
    ///
    /// Counted against an oracle that knows nothing of the mesher: every
    /// cell of the node's lattice, and its six neighbours.
    #[test]
    fn a_sea_is_drawn_once_across_its_nodes() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::new();
        let layer_of = |_: &str| 0;
        let mut chunks = HashMap::new();
        let drop = cubara_voxel::WATER_SURFACE_DROP_16THS;
        for level in 0..=3u32 {
            let (mut tops, mut others) = (0usize, 0usize);
            for node in nodes_at_the_sea(level) {
                let built = build_node(&world, &registry, &layer_of, node, blocks);
                let (o, w) = (node.world_origin(), node.extent_chunks());
                let step = [w, 1, w];
                let cells = [16, 16 * w, 16];
                let at = |g: [i32; 3]| [o[0] + g[0] * w, o[1] + g[1], o[2] + g[2] * w];
                // The oracle: per direction, the cells of water that face
                // an open cell.
                let mut want: HashMap<(cubara_voxel::Face, [i32; 3]), bool> = HashMap::new();
                for gx in 0..cells[0] {
                    for gy in 0..cells[1] {
                        for gz in 0..cells[2] {
                            let g = [gx, gy, gz];
                            let mut kind = |g| {
                                drawn_beside(&world, &registry, blocks, &mut chunks, level, at(g))
                            };
                            if kind(g) != Beside::Water {
                                continue;
                            }
                            let surface = kind([gx, gy + 1, gz]) != Beside::Water;
                            for axis in 0..3usize {
                                for sign in [1i8, -1] {
                                    let mut to = g;
                                    to[axis] += sign as i32;
                                    if kind(to) == Beside::Open {
                                        let face = cubara_voxel::Face::from_axis_sign(axis, sign);
                                        want.insert((face, g), surface);
                                    }
                                }
                            }
                        }
                    }
                }
                // The mesh: every cell each quad covers.
                let mut drawn = 0usize;
                for q in built
                    .water
                    .as_ref()
                    .map_or(&[][..], |m| &m.vertices[..])
                    .chunks(4)
                {
                    let face = q[0].face();
                    let axis = face as usize / 2;
                    let sign = match face {
                        cubara_voxel::Face::PosX
                        | cubara_voxel::Face::PosY
                        | cubara_voxel::Face::PosZ => 1,
                        _ => -1,
                    };
                    let lo = |k: usize, f: fn(&cubara_voxel::Vertex) -> u32| {
                        q.iter().map(f).min().unwrap() as i32 / step[k]
                    };
                    let hi = |k: usize, f: fn(&cubara_voxel::Vertex) -> u32| {
                        q.iter().map(f).max().unwrap() as i32 / step[k]
                    };
                    let (lo, hi) = (
                        [lo(0, |v| v.x()), lo(1, |v| v.y()), lo(2, |v| v.z())],
                        [hi(0, |v| v.x()), hi(1, |v| v.y()), hi(2, |v| v.z())],
                    );
                    // The cells behind the face: on its own axis, the one
                    // the plane closes.
                    let range = |k: usize| {
                        if k != axis {
                            lo[k]..hi[k]
                        } else if sign == 1 {
                            lo[k] - 1..lo[k]
                        } else {
                            lo[k]..lo[k] + 1
                        }
                    };
                    let top_y = q.iter().map(|v| v.y()).max().unwrap();
                    for gx in range(0) {
                        for gy in range(1) {
                            for gz in range(2) {
                                let g = [gx, gy, gz];
                                let surface = want.remove(&(face, g)).unwrap_or_else(|| {
                                    panic!(
                                        "level {level}, {node:?}: a water face {face:?} at cell \
                                         {g:?} (block {:?}) that is not between water and open",
                                        at(g)
                                    )
                                });
                                // Lowered where the cell holds the surface, but at a
                                // corner that higher water stands round: there it
                                // comes up to that water's foot.
                                for v in q {
                                    let (x, y, z) = (v.x() as i32, v.y() as i32, v.z() as i32);
                                    let mut higher = |dx: i32, dz: i32| {
                                        let round = [x / step[0] - dx, y, z / step[2] - dz];
                                        let p = at(round);
                                        drawn_beside(
                                            &world,
                                            &registry,
                                            blocks,
                                            &mut chunks,
                                            level,
                                            p,
                                        ) == Beside::Water
                                    };
                                    let lowered = match face {
                                        cubara_voxel::Face::PosY => surface,
                                        cubara_voxel::Face::NegY => false,
                                        _ => surface && v.y() == top_y,
                                    } && ![(0, 0), (1, 0), (0, 1), (1, 1)]
                                        .into_iter()
                                        .any(|(dx, dz)| higher(dx, dz));
                                    assert_eq!(
                                        v.drop_16ths(),
                                        if lowered { drop } else { 0 },
                                        "level {level}, {node:?}, {face:?} at {g:?}"
                                    );
                                }
                                drawn += 1;
                                if face == cubara_voxel::Face::PosY {
                                    tops += 1;
                                } else {
                                    others += 1;
                                }
                            }
                        }
                    }
                }
                assert!(
                    want.is_empty(),
                    "level {level}, {node:?}: {} faces of water toward open cells are not \
                     drawn ({drawn} are), e.g. {:?}",
                    want.len(),
                    want.keys().next()
                );
                // Nothing of the water is in the opaque mesh, and a node
                // with water is not thrown away for having nothing else.
                assert_eq!(
                    built.water.is_some(),
                    drawn > 0,
                    "level {level}, {node:?}: an empty water mesh is no mesh"
                );
            }
            // The sea at the origin is a small one: a level-2 node is mostly its shore.
            assert!(
                tops > 100,
                "level {level}: only {tops} cells of surface among the nodes ({others} other faces)"
            );
        }
    }

    /// A block dug out right at a node's border opens a hole the neighbour
    /// must show its side of -- the edit is the only thing that says so.
    /// **A face is shaded the same wherever a chunk border runs** (issue
    /// #430), and the chunks an edit dirties are exactly the ones whose
    /// mesh it can change: a block placed at a chunk's corner changes the
    /// shade of a top face in the chunk diagonal to it, which must then be
    /// among [`chunks_affected_by_edit`] -- and no chunk outside that list
    /// changes at all.
    #[test]
    fn an_edit_at_a_corner_reshades_the_diagonal_chunk_and_only_the_chunks_it_names() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let mut world = World::new();
        // A corner where the ground diagonal to it stands higher than the
        // ground at it: the block that sits on the lower column, level with
        // the higher one's top, is a corner occluder of that top face.
        let (mut at, mut diagonal) = (None, [0; 3]);
        'search: for cz in (-64..=64).step_by(16) {
            for cx in (-64..=64).step_by(16) {
                let hd = world.surface_height(cx - 1, cz - 1);
                let pos = [cx, hd + 1, cz];
                diagonal = [cx - 1, hd, cz - 1];
                if world.is_solid_at(diagonal[0], diagonal[1], diagonal[2], blocks)
                    && !world.is_solid_at(diagonal[0], hd + 1, diagonal[2], blocks)
                    && !world.is_solid_at(pos[0], pos[1], pos[2], blocks)
                {
                    at = Some(pos);
                    break 'search;
                }
            }
        }
        let pos = at.expect("a corner with higher ground diagonal to it, in this seed's terrain");
        let affected = chunks_affected_by_edit(pos);
        let mesh_of = |world: &World, c: ChunkCoord| {
            mesh_node(
                world,
                &registry,
                &layer_of,
                NodeKey::containing(c, 0),
                blocks,
            )
            .map(|g| (g.mesh.vertices, g.mesh.indices))
        };
        let own = ChunkCoord::from_block(pos[0], pos[1], pos[2]);
        let around: Vec<ChunkCoord> = (-1..=1)
            .flat_map(|dz| {
                (-1..=1).flat_map(move |dy| {
                    (-1..=1).map(move |dx| ChunkCoord::new(own.x + dx, own.y + dy, own.z + dz))
                })
            })
            .collect();
        let before: Vec<_> = around.iter().map(|&c| mesh_of(&world, c)).collect();
        world.set_block(pos[0], pos[1], pos[2], cubara_voxel::BlockId(1));
        let mut changed = Vec::new();
        for (&c, was) in around.iter().zip(&before) {
            if *was != mesh_of(&world, c) {
                changed.push(c);
            }
        }
        for c in &changed {
            assert!(
                affected.contains(c),
                "{c:?} changed with an edit at {pos:?} and is not in {affected:?}"
            );
        }
        let across = ChunkCoord::from_block(diagonal[0], diagonal[1], diagonal[2]);
        // The shade itself, not just the mesh: a corner could also change a
        // chunk's skirts, which says nothing about its ambient occlusion.
        let shades = |m: &Option<(Vec<cubara_voxel::Vertex>, Vec<u32>)>| -> HashMap<_, _> {
            m.iter()
                .flat_map(|(vertices, _)| vertices)
                .map(|v| ((v.x(), v.y(), v.z(), format!("{:?}", v.face())), v.ao()))
                .collect()
        };
        let (was, now) = (
            shades(&before[around.iter().position(|c| *c == across).expect("around")]),
            shades(&mesh_of(&world, across)),
        );
        assert!(
            was.iter().any(|(k, ao)| now.get(k).is_some_and(|n| n != ao)),
            "the top face at {diagonal:?} kept its shade in chunk {across:?}, with a block set at {pos:?} on its corner"
        );
        assert_ne!(across, own);
        assert!(
            across.x != own.x && across.z != own.z,
            "the chunk is diagonal to the edit's"
        );
    }

    #[test]
    fn digging_at_a_border_shows_the_neighbours_side() {
        let registry = test_registry();
        let layer_of = |_: &str| 0;
        let blocks = TerrainBlocks::from_registry(&registry);
        let mut world = World::new();
        // Deep enough to be solid rock on both sides of the x = 0 plane.
        let (near, far) = ([-1, -40, 5], [0, -40, 5]);
        assert!(
            world.is_solid_at(near[0], near[1], near[2], blocks),
            "not rock"
        );
        assert!(
            world.is_solid_at(far[0], far[1], far[2], blocks),
            "not rock"
        );
        let far_node = NodeKey::containing(ChunkCoord::from_world_pos([0.0, -40.0, 5.0]), 0);
        let before = mesh_node(&world, &registry, &layer_of, far_node, blocks);
        assert!(
            !before
                .as_ref()
                .is_some_and(|g| has_face(&g.mesh, far_node, 0, 0, -1, far)),
            "a face against solid rock: covering is not on, so this proves nothing"
        );

        world.set_block(near[0], near[1], near[2], cubara_voxel::BlockId::AIR);
        let after = mesh_node(&world, &registry, &layer_of, far_node, blocks).expect("rock");
        assert!(
            has_face(&after.mesh, far_node, 0, 0, -1, far),
            "dug a hole beside the border and the neighbour shows no side there"
        );
    }

    fn zero_layer() -> Arc<dyn Fn(&str) -> u32 + Send + Sync> {
        Arc::new(|_: &str| 0)
    }

    #[test]
    fn pool_results_match_synchronous_meshing() {
        // Meshing on workers must produce exactly what the synchronous path does,
        // for every requested node (including empty ones, reported as None),
        // across a mix of levels.
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let layer_of = zero_layer();
        let nodes = [
            NodeKey::new(0, [0, 0, 0]),
            NodeKey::new(0, [1, 0, 0]),
            NodeKey::new(0, [0, 1, 0]),
            NodeKey::new(1, [0, 0, 0]),
            NodeKey::new(2, [-1, 0, 0]),
            NodeKey::new(3, [0, 5, 0]), // high enough to plausibly be empty
        ];
        let mut pool = MeshPool::new(3, 1);
        for &n in &nodes {
            pool.request(
                &world,
                &registry,
                &layer_of,
                n,
                TerrainBlocks::from_registry(&registry),
            );
        }

        let mut got: HashMap<NodeKey, Option<usize>> = HashMap::new();
        while pool.in_flight().next().is_some() {
            for built in pool.poll() {
                got.insert(built.node, built.geometry.map(|g| g.mesh.triangle_count()));
            }
            std::thread::yield_now();
        }

        assert_eq!(got.len(), nodes.len(), "every requested node returns once");
        for &n in &nodes {
            let expect = mesh_node(
                &world,
                &registry,
                &*layer_of,
                n,
                TerrainBlocks::from_registry(&registry),
            )
            .map(|g| g.mesh.triangle_count());
            assert_eq!(got.get(&n).copied().flatten(), expect, "mismatch at {n:?}");
        }
    }

    /// **A mesh job waits for at most one piece of help** (part A of the cold
    /// start): a worker that is helping with something endless looks for a
    /// waiting job after every call, takes it, and the node is meshed.
    #[test]
    fn a_mesh_job_waits_at_most_one_help_call() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hook: HelpHook = {
            let (calls, stop) = (Arc::clone(&calls), Arc::clone(&stop));
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(40));
                !stop.load(Ordering::SeqCst)
            })
        };
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let mut pool = MeshPool::new(1, 1);
        pool.help_offers().offer(&hook);
        let mut polls = 0u32;
        while calls.load(Ordering::SeqCst) < 2 {
            polls += 1;
            assert!(polls < 2000, "the worker never helped");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let before = calls.load(Ordering::SeqCst);
        pool.request(
            &world,
            &registry,
            &zero_layer(),
            NodeKey::new(0, [0, 0, 0]),
            TerrainBlocks::from_registry(&registry),
        );
        let mut done = false;
        polls = 0;
        while !done {
            polls += 1;
            assert!(polls < 5000, "the node waited for the endless help");
            done = !pool.poll().is_empty();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let after = calls.load(Ordering::SeqCst);
        stop.store(true, Ordering::SeqCst);
        assert!(
            after - before <= 1,
            "{} help calls started after the request",
            after - before
        );
    }

    /// **The regions of the eye's list come before the far patches**, whenever
    /// each was offered, and a list after a list leaves one hook on the
    /// bulletin, not one more each time.
    #[test]
    fn the_regions_are_worked_before_other_help_and_leave_one_hook() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let log = Arc::new(Mutex::new(String::new()));
        let stop = Arc::new(AtomicUsize::new(0));
        let far: HelpHook = {
            let (log, stop) = (Arc::clone(&log), Arc::clone(&stop));
            Arc::new(move || {
                log.lock().unwrap().push('F');
                std::thread::sleep(std::time::Duration::from_millis(3));
                stop.load(Ordering::SeqCst) == 0
            })
        };
        let pool = MeshPool::new(1, 1);
        let offers = pool.help_offers();
        offers.offer(&far);
        let mut polls = 0u32;
        while log.lock().unwrap().len() < 3 {
            polls += 1;
            assert!(polls < 5000, "no far help");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let left = Arc::new(AtomicUsize::new(3));
        let regions: HelpHook = {
            let (log, left) = (Arc::clone(&log), Arc::clone(&left));
            Arc::new(move || {
                let more = left
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok();
                if more {
                    log.lock().unwrap().push('R');
                }
                more
            })
        };
        offers.offer_first(&regions);
        polls = 0;
        while left.load(Ordering::SeqCst) > 0 {
            polls += 1;
            assert!(polls < 5000, "the regions were not made");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        stop.store(1, Ordering::SeqCst);
        let log = log.lock().unwrap().clone();
        let at = log.find('R').expect("regions were made");
        assert!(
            log[at..].starts_with("RRR"),
            "far help came between the regions: {log}"
        );
        // A list after a list: one hook, not a new one each time.
        let maps = World::new().maps().clone();
        for _ in 0..1000 {
            pool.pump_regions(&maps);
        }
        assert_eq!(
            offers.hooks_on_bulletin(),
            2,
            "the far hook and one for the regions"
        );
    }

    /// A worker goes on helping after other offers and jobs interrupted it.
    #[test]
    fn a_helper_goes_on_after_other_work_comes_in() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hook: HelpHook = {
            let (calls, stop) = (Arc::clone(&calls), Arc::clone(&stop));
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(2));
                !stop.load(Ordering::SeqCst)
            })
        };
        let pool = MeshPool::new(3, 1);
        let offers = pool.help_offers();
        offers.offer(&hook);
        for _ in 0..20 {
            offers.offer(&(Arc::new(|| false) as HelpHook));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let before = calls.load(Ordering::SeqCst);
        let mut polls = 0u32;
        while calls.load(Ordering::SeqCst) < before + 10 {
            polls += 1;
            assert!(polls < 5000, "the helpers stopped");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        stop.store(true, Ordering::SeqCst);
    }

    /// Help that always says there is more, and how often it was called.
    fn endless_help() -> (HelpHook, Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let hook: HelpHook = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(1));
            true
        });
        (hook, calls)
    }

    /// Wait until `met`, at most thirty seconds, in sleeps (Rule 1 keeps the
    /// clock out of this crate).
    fn wait_for(what: &str, met: impl Fn() -> bool) {
        let mut waited_ms = 0;
        while !met() {
            assert!(waited_ms < 30_000, "{what}: not in 30 s");
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited_ms += 1;
        }
    }

    /// **Help that was taken back is worked no more**, though it says there
    /// is more to do: every worker lets go of it, so what it holds is freed.
    /// Help offered beside it goes on.
    #[test]
    fn help_taken_back_is_worked_no_more() {
        use std::sync::atomic::Ordering;
        let pool = MeshPool::new(3, 1);
        let offers = pool.help_offers();
        let ((gone, gone_calls), (stays, stays_calls)) = (endless_help(), endless_help());
        for first in [false, true] {
            let before = gone_calls.load(Ordering::SeqCst);
            if first {
                offers.offer_first(&gone);
            } else {
                offers.offer(&gone);
            }
            offers.offer(&stays);
            wait_for("help", || gone_calls.load(Ordering::SeqCst) > before + 3);
            offers.withdraw(&gone);
            wait_for("a worker kept what was taken back", || {
                Arc::strong_count(&gone) == 1
            });
            let then = stays_calls.load(Ordering::SeqCst);
            wait_for("the other help", || {
                stays_calls.load(Ordering::SeqCst) > then + 3
            });
        }
        offers.withdraw(&stays);
        wait_for("a worker kept the last of it", || {
            Arc::strong_count(&stays) == 1
        });
    }

    /// **A pool that is gone leaves no worker at work**: those that wait,
    /// those that help with something endless, and those with jobs waiting
    /// all stop, and the jobs are not worked. Whoever offered the help keeps
    /// its handle, as the far terrain's pool does.
    #[test]
    fn a_pool_that_is_gone_leaves_no_worker_at_work() {
        let ended = |mut pool: MeshPool, what: &str| {
            let workers = std::mem::take(&mut pool.workers);
            drop(pool);
            wait_for(what, || workers.iter().all(|w| w.is_finished()));
            for w in workers {
                w.join().expect("no worker panicked");
            }
        };
        ended(MeshPool::new(3, 1), "workers that wait");

        let pool = MeshPool::new(3, 1);
        let offers = pool.help_offers();
        let (help, calls) = endless_help();
        offers.offer(&help);
        wait_for("help", || {
            calls.load(std::sync::atomic::Ordering::SeqCst) > 3
        });
        ended(pool, "workers that help");
        assert_eq!(offers.hooks_on_bulletin(), 1, "the offer itself stays");

        // Forty jobs behind a worker at rest: let go, it works none of them.
        let (mut pool, go) = pool_at_rest();
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let asked: Arc<dyn Fn(&str) -> u32 + Send + Sync> =
            Arc::new(|_: &str| panic!("a job was worked for a pool that is gone"));
        let blocks = TerrainBlocks::from_registry(&registry);
        let ground = world.surface_height(8, 8).div_euclid(16);
        let jobs = (0..40).map(|x| (NodeKey::new(0, [x, ground, 0]), None));
        pool.request_all(&world, &registry, &asked, jobs, blocks);
        let workers = std::mem::take(&mut pool.workers);
        drop(pool);
        go.store(true, std::sync::atomic::Ordering::SeqCst);
        wait_for("the worker with jobs waiting", || {
            workers.iter().all(|w| w.is_finished())
        });
        for w in workers {
            w.join().expect("it worked a job");
        }
    }

    /// The pool runs as many workers as its caller asked for, not a number
    /// of its own (issue #454: the game's pools share one budget of the
    /// machine's threads). Two sizes, so a pool that sized itself could not
    /// pass by matching the machine.
    #[test]
    fn the_pool_runs_the_workers_it_was_asked_for() {
        assert_eq!(MeshPool::new(1, 1).workers(), 1);
        assert_eq!(MeshPool::new(3, 1).workers(), 3);
    }

    #[test]
    fn cancelled_nodes_are_dropped_by_poll() {
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let layer_of = zero_layer();
        let mut pool = MeshPool::new(1, 1);
        let n = NodeKey::new(0, [0, 0, 0]);
        pool.request(
            &world,
            &registry,
            &layer_of,
            n,
            TerrainBlocks::from_registry(&registry),
        );
        taken(&pool);
        pool.cancel([n]);
        // Give the worker time to finish and enqueue its (now unwanted) result.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(pool.poll().is_empty(), "cancelled result must not surface");
    }

    /// Wait until no job waits: a worker has taken each. A bounded wait, in
    /// sleeps (Rule 1 keeps the clock out of this crate).
    fn taken(pool: &MeshPool) {
        let mut waited_ms = 0;
        while !pool.waiting.lock().jobs.is_empty() {
            assert!(waited_ms < 30_000, "no worker took the job in 30 s");
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited_ms += 1;
        }
    }

    /// A pool of one worker that works nothing until the flag is set: what is
    /// asked for meanwhile waits, all of it.
    fn pool_at_rest() -> (MeshPool, Arc<std::sync::atomic::AtomicBool>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (go, resting) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let hook: HelpHook = {
            let (go, resting) = (Arc::clone(&go), Arc::clone(&resting));
            Arc::new(move || {
                resting.store(true, Ordering::SeqCst);
                while !go.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                false
            })
        };
        let pool = MeshPool::new(1, 1);
        pool.help_offers().offer(&hook);
        let mut waited_ms = 0;
        while !resting.load(Ordering::SeqCst) {
            assert!(waited_ms < 30_000, "the worker never took the help");
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited_ms += 1;
        }
        (pool, go)
    }

    /// Every result still wanted, in the order the one worker sent them.
    fn all_of(pool: &mut MeshPool) -> Vec<NodeKey> {
        let mut got = Vec::new();
        let mut waited_ms = 0;
        while pool.in_flight().next().is_some() {
            assert!(waited_ms < 30_000, "no result in 30 s");
            got.extend(pool.poll().into_iter().map(|b| b.node));
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited_ms += 1;
        }
        got
    }

    /// **A cancelled job no worker has taken is never worked.** It used to be:
    /// at 125 blocks a second 25,000 of them stood in front of the ground
    /// round the eye, and nearly all the workers did was for nobody
    /// (2026-12-16). Seen by the one thing a job asks its caller: the layer
    /// of a texture.
    #[test]
    fn a_cancelled_job_no_worker_has_taken_is_never_worked() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let counted = || {
            let n = Arc::new(AtomicUsize::new(0));
            let asked = Arc::clone(&n);
            let layer_of: Arc<dyn Fn(&str) -> u32 + Send + Sync> = Arc::new(move |_: &str| {
                asked.fetch_add(1, Ordering::SeqCst);
                0
            });
            (n, layer_of)
        };
        let ((gone, gone_layer), (kept, kept_layer)) = (counted(), counted());
        // Two nodes of ground: each asks for a layer when it is meshed.
        let top = world.surface_height(5, 5);
        let node = NodeKey::containing(ChunkCoord::from_block(5, top, 5), 0);
        let coarse = NodeKey::containing(ChunkCoord::from_block(5, top, 5), 1);
        let (mut pool, go) = pool_at_rest();
        pool.request(&world, &registry, &gone_layer, node, blocks);
        pool.request(&world, &registry, &kept_layer, coarse, blocks);
        pool.cancel([node]);
        go.store(true, Ordering::SeqCst);
        assert_eq!(all_of(&mut pool), [coarse]);
        assert!(kept.load(Ordering::SeqCst) > 0, "a job asks for layers");
        assert_eq!(gone.load(Ordering::SeqCst), 0, "a cancelled job was worked");
    }

    /// **The waiting jobs are worked from where the eye is now**, not in the
    /// order they were asked for or from where it was then: the eye has flown
    /// to the far end of the row before a worker is free.
    #[test]
    fn the_waiting_job_nearest_the_eye_is_worked_next() {
        use std::sync::atomic::Ordering;
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let at = |x: i32| NodeKey::new(0, [x, 300, 0]);
        let (mut pool, go) = pool_at_rest();
        pool.set_eye(Eye::at(ChunkCoord::new(0, 300, 0)));
        let row = [at(0), at(20), at(5), at(15), at(10)];
        pool.request_all(
            &world,
            &registry,
            &zero_layer(),
            row.map(|n| (n, None)),
            blocks,
        );
        pool.set_eye(Eye::at(ChunkCoord::new(21, 300, 0)));
        go.store(true, Ordering::SeqCst);
        assert_eq!(all_of(&mut pool), [at(20), at(15), at(10), at(5), at(0)]);
    }

    /// **A moved eye puts the waiting jobs in order again**, after a worker
    /// has put them in order for where it was: what is left is worked from
    /// where the eye is now. (The test above moves the eye before any job is
    /// taken, so it holds even if a move left the old order standing.)
    #[test]
    fn a_moved_eye_puts_the_waiting_jobs_in_order_again() {
        use std::sync::atomic::Ordering;
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let at = |x: i32| NodeKey::new(0, [x, 300, 0]);
        let (mut pool, go) = pool_at_rest();
        pool.set_eye(Eye::at(ChunkCoord::new(0, 300, 0)));
        let row = [at(0), at(20), at(5), at(15), at(10)];
        pool.request_all(
            &world,
            &registry,
            &zero_layer(),
            row.map(|n| (n, None)),
            blocks,
        );
        // Taken as the worker takes one, with the eye still at the row's start:
        // the queue is in order for there now.
        let first = pool.waiting.lock().take().map(|job| job.node);
        assert_eq!(first, Some(at(0)));
        pool.cancel([at(0)]);
        pool.set_eye(Eye::at(ChunkCoord::new(21, 300, 0)));
        go.store(true, Ordering::SeqCst);
        assert_eq!(all_of(&mut pool), [at(20), at(15), at(10), at(5)]);
    }

    /// Ground nothing is drawn of comes before what replaces a drawn node,
    /// however near that is: the one order there is ([`job_order`]).
    #[test]
    fn new_ground_is_worked_before_what_replaces_a_drawn_node() {
        use std::sync::atomic::Ordering;
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let at = |x: i32| NodeKey::new(0, [x, 300, 0]);
        let merged = at(0).parent();
        let (mut pool, go) = pool_at_rest();
        pool.set_eye(Eye::at(ChunkCoord::new(0, 300, 0)));
        let asked = [
            (at(1), Some(at(1).parent())), // it split
            (at(12), None),
            (merged, Some(merged)), // its children merged
            (at(9), Some(at(8))),   // beside one that waits for it
            (at(11), None),
            (at(3), Some(at(3))), // edited
        ];
        pool.request_all(&world, &registry, &zero_layer(), asked, blocks);
        go.store(true, Ordering::SeqCst);
        // The coarser one last, although the eye is in it.
        assert_eq!(
            all_of(&mut pool),
            [at(3), at(9), at(11), at(12), at(1), merged]
        );
    }

    /// **Of the ground that gets finer, what is in view comes first**, however
    /// near the rest is (issue #492) -- and only of that: ground nothing is
    /// drawn of comes first behind the eye as well.
    #[test]
    fn finer_ground_in_view_is_worked_before_what_is_behind_the_eye() {
        let at = |x: i32| NodeKey::new(0, [x, 300, 0]);
        let eye = Eye {
            chunk: ChunkCoord::new(0, 300, 0),
            look: Some([1.0, 0.0, 0.0]),
        };
        let split = |x: i32| (at(x), Some(at(x).parent()));
        let mut order = [
            split(-20),
            (at(-30), None),
            split(8),
            split(-9),
            split(30),
            (at(40), None),
        ];
        order.sort_by_cached_key(|&(n, waits)| job_order(n, waits, eye));
        let order: Vec<i32> = order.iter().map(|(n, _)| n.pos[0]).collect();
        assert_eq!(order, [-30, 40, 8, 30, -9, -20]);
    }

    /// **What may be in view is never called out of it**: every node with a
    /// corner within the cone, seen from anywhere in the eye's chunk, at every
    /// level and in random directions -- and well behind the eye none is.
    #[test]
    fn nothing_in_the_cone_is_called_out_of_view() {
        let mut state = 1u32;
        let mut random = move |n: i32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as i32 % n
        };
        let (mut inside, mut outside) = (0, 0);
        for _ in 0..20_000 {
            let look = [0; 3].map(|_| (random(201) - 100) as f32);
            let len = look.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len < 1.0 {
                continue;
            }
            let look = look.map(|v| v / len);
            let chunk = ChunkCoord::new(random(9) - 4, random(9) - 4, random(9) - 4);
            let eye = Eye {
                chunk,
                look: Some(look),
            };
            let node = NodeKey::new(random(4) as u32, [0; 3].map(|_| random(21) - 10));
            let from = [chunk.x, chunk.y, chunk.z].map(|c| (c * 16 + random(17)) as f32);
            let size = 16 * node.extent_chunks();
            let along = |k: usize| {
                let to: Vec<f32> = (0..3)
                    .map(|a| {
                        (node.world_origin()[a] + ((k >> a & 1) as i32) * size) as f32 - from[a]
                    })
                    .collect();
                let far = to.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.01);
                (0..3).map(|a| to[a] * look[a]).sum::<f32>() / far
            };
            let corners: Vec<f32> = (0..8).map(along).collect();
            if corners.iter().any(|&c| c > Eye::IN_VIEW) {
                inside += 1;
                assert!(eye.may_see(node), "{node:?} from {from:?} along {look:?}");
            } else if !eye.may_see(node) {
                outside += 1;
            }
        }
        assert!(inside > 2_000 && outside > 2_000, "{inside}, {outside}");
    }

    /// Cancel a node, then ask for it again against a newer world: what comes
    /// back must be the newer mesh. The cancelled job still runs, and its result
    /// names the same node -- so "is this node wanted?" cannot tell the two
    /// apart, and taking the stale one also drops the right one when it lands.
    /// That is two blocks broken in one chunk before the first re-mesh returns,
    /// with the second hole never drawn, and it is every node of the old world
    /// when the whole world is replaced.
    #[test]
    fn a_cancelled_result_is_not_taken_for_its_replacement() {
        let registry = test_registry();
        let layer_of = zero_layer();
        let blocks = TerrainBlocks::from_registry(&registry);
        let rock = [5, -40, 5];
        let node = NodeKey::containing(ChunkCoord::from_block(rock[0], rock[1], rock[2]), 0);
        let old = Arc::new(World::new().snapshot());
        assert!(
            old.is_solid_at(rock[0], rock[1], rock[2], blocks),
            "not rock"
        );
        let mut dug = World::new();
        dug.set_block(rock[0], rock[1], rock[2], cubara_voxel::BlockId::AIR);
        let new = Arc::new(dug.snapshot());
        let tris = |w: &WorldSnapshot| {
            mesh_node(w, &registry, &*layer_of, node, blocks).map(|g| g.mesh.triangle_count())
        };
        assert_ne!(
            tris(&old),
            tris(&new),
            "the two worlds must mesh differently"
        );

        // One worker, and cancelled once it has the job: the stale one always
        // finishes first, which is the case that goes wrong.
        let mut pool = MeshPool::new(1, 1);
        pool.request(&old, &registry, &layer_of, node, blocks);
        taken(&pool);
        pool.cancel([node]);
        pool.request(&new, &registry, &layer_of, node, blocks);
        let mut got = Vec::new();
        // A bounded wait, so a pool that never answers fails here rather than
        // hanging the test run (and `check-tests-can-fail.sh` with it). Counted
        // in sleeps, not read off the clock: Rule 1's check keeps
        // the wall clock out of this crate, tests included.
        let mut waited_ms = 0;
        while pool.is_in_flight(node) {
            assert!(waited_ms < 30_000, "no result in 30 s");
            got.extend(pool.poll());
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited_ms += 1;
        }
        assert_eq!(got.len(), 1, "one result for one wanted node");
        assert_eq!(
            got[0].geometry.as_ref().map(|g| g.mesh.triangle_count()),
            tris(&new),
            "the cancelled job's mesh was taken for the one that replaced it"
        );
    }

    #[test]
    fn requesting_an_in_flight_node_again_surfaces_exactly_once() {
        // A `NodeKey` already names both position and detail level, so there is
        // no "different level supersedes" case -- a different level is simply a
        // different key. Re-requesting the same key while it's in flight must
        // stay a no-op.
        let world = Arc::new(World::new().snapshot());
        let registry = test_registry();
        let layer_of = zero_layer();
        let mut pool = MeshPool::new(1, 1);
        let n = NodeKey::new(0, [0, 0, 0]);
        pool.request(
            &world,
            &registry,
            &layer_of,
            n,
            TerrainBlocks::from_registry(&registry),
        );
        pool.request(
            &world,
            &registry,
            &layer_of,
            n,
            TerrainBlocks::from_registry(&registry),
        );
        let mut results = Vec::new();
        while pool.in_flight().next().is_some() {
            results.extend(pool.poll());
            std::thread::yield_now();
        }
        assert_eq!(results.len(), 1, "must surface exactly once");
    }

    #[test]
    fn mesh_region_returns_nodes_in_ascending_order() {
        let world = World::new();
        let registry = test_registry();
        let layer_of = zero_layer();
        let schedule = [(0u32, 2i32)];
        let built = mesh_region(
            &world,
            &registry,
            &*layer_of,
            ChunkCoord::new(0, 0, 0),
            0..=1,
            &schedule,
            TerrainBlocks::from_registry(&registry),
        );
        assert_eq!(built.len(), 5 * 5 * 2, "(2*2+1)^2 columns * 2 y layers");
        let mut sorted = built.iter().map(|b| b.node).collect::<Vec<_>>();
        sorted.sort();
        assert_eq!(
            built.iter().map(|b| b.node).collect::<Vec<_>>(),
            sorted,
            "already in ascending NodeKey order"
        );
    }

    /// **The parent cache is an accelerator only**: a node built with its
    /// siblings' shared parent is built exactly as alone, and a parent is
    /// made once for all the children that ask with the same snapshot --
    /// again for another snapshot, and again once it has aged out.
    #[test]
    fn a_parent_is_made_once_for_its_children_and_changes_nothing() {
        let registry = test_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = Arc::new(World::new().snapshot());
        let layer = |_: &str| 0u32;
        let jobs = JobCache::default();
        let cache = &jobs.parents;
        // The level-0 nodes under a level-1 node holding the surface.
        let y = world.surface_height(8, 8);
        let parent = NodeKey::new(1, [0, y.div_euclid(32), 0]);
        let mut built = 0;
        for k in 0..8 {
            let child = NodeKey::new(
                0,
                [
                    parent.pos[0] * 2 + (k & 1),
                    parent.pos[1] * 2 + ((k >> 1) & 1),
                    parent.pos[2] * 2 + (k >> 2),
                ],
            );
            assert_eq!(child.parent(), parent);
            let alone = build_node(&world, &registry, &layer, child, blocks);
            let shared =
                build_node_shared(&world, &registry, &layer, child, blocks, &jobs, true, None);
            let vertices = |b: &BuiltNode| b.geometry.as_ref().map(|g| g.mesh.vertices.clone());
            assert_eq!(vertices(&alone), vertices(&shared), "{child:?}");
            built += alone.geometry.is_some() as usize;
        }
        assert!(built > 0, "no child of {parent:?} draws anything");
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            None
        };
        // The cache holds the parent the children made: asking again makes
        // nothing.
        let _ = cache.get(&world, parent, make);
        assert_eq!(made.get(), 0, "made again for the same snapshot");
        let other = Arc::new(World::new().snapshot());
        let _ = cache.get(&other, parent, make);
        assert_eq!(made.get(), 1, "another snapshot is another world");
        for k in 0..PARENT_CACHE as i32 {
            let _ = cache.get(&other, NodeKey::new(1, [k, 100, 0]), || None);
        }
        let _ = cache.get(&world, parent, make);
        assert_eq!(made.get(), 2, "the oldest ages out");
    }
}
