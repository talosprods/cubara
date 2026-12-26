//! Trees: the oak and its placement (`docs/PHASE1_ARCHITECTURE.md` §8.4).

use cubara_voxel::MOST_GROUNDS;

use super::*;
use cubara_voxel::TreeLook;
use std::borrow::Cow;
use std::sync::Arc;

/// The oak, resolved: ids instead of names, and the shape numbers from
/// `assets/structures/oak.ron`.
///
/// Shape lives in data (`REQUIREMENTS.md` #3); *placement* does not, and is
/// the structure pass below (`PHASE1_ARCHITECTURE.md` §8.4) -- an algorithm
/// with a declared radius, not a number to tune.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Oak {
    pub log: BlockId,
    pub leaves: BlockId,
    /// Only grows on these blocks, which keeps trees off stone and out of caves.
    pub grows_on: GrowsOn,
    /// Inclusive trunk height range.
    pub height: (i32, i32),
    /// How far the canopy reaches from the trunk, in blocks.
    pub canopy_radius: i32,
    /// One in `density` chunk columns carries a tree. An integer so the
    /// decision is bit-identical across platforms (§8.5).
    pub density: u32,
    /// How many leaves from a trunk a leaf still holds (`SEASONS.md` §8.4).
    pub leaf_reach: u32,
}

/// **The blocks a kind of tree grows on.** By value: an [`Oak`] goes into every job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrowsOn([BlockId; MOST_GROUNDS]);

impl GrowsOn {
    /// `blocks`, no more than [`MOST_GROUNDS`]: a file with more does not load.
    pub fn of(blocks: impl IntoIterator<Item = BlockId>) -> Self {
        let mut all = [BlockId::AIR; MOST_GROUNDS];
        for (slot, block) in all.iter_mut().zip(blocks) {
            *slot = block;
        }
        Self(all)
    }

    pub fn holds(&self, block: BlockId) -> bool {
        block != BlockId::AIR && self.0.contains(&block)
    }
}

impl From<BlockId> for GrowsOn {
    fn from(block: BlockId) -> Self {
        Self::of([block])
    }
}

/// How many times as many trees stand on the lush floor of a canyon
/// ([`Cover::Lush`], `docs/PHASE3_ARCHITECTURE.md` §12.21.13) as on the land's own
/// grass. PROVISIONAL.
pub const LUSH_TREES: u32 = 4;

/// One placed tree: where its trunk stands, and how tall it is.
///
/// Resolved from a hash of `(seed, chunk column)` alone, so it is a pure
/// function of the seed and never depends on what has been generated (§8.1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedTree {
    pub(super) x: i32,
    pub(super) z: i32,
    pub(super) base: i32,
    pub(super) height: i32,
    /// How far its canopy reaches, in blocks.
    pub(super) canopy_radius: i32,
    pub(super) look: TreeLook,
}

impl PlacedTree {
    pub(super) fn site(&self) -> TreeSite {
        TreeSite {
            x: self.x,
            z: self.z,
            base: self.base,
            height: self.height,
            canopy_radius: self.canopy_radius,
            look: self.look,
        }
    }
}

/// Where one tree stands and how big it is: the public face of the placement
/// [`WorldGen::trees_near`] is built from, for a caller that wants the trees
/// themselves rather than the blocks they make -- the LOD-transition probe
/// (`docs/PROPOSAL_LOD_TRANSITIONS.md`, M6) counting trees per ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeSite {
    /// Trunk column, in blocks.
    pub x: i32,
    pub z: i32,
    /// The first trunk block's y (the surface block's y plus one).
    pub base: i32,
    /// Trunk height in blocks.
    pub height: i32,
    /// How far the canopy reaches from the trunk, in blocks.
    pub canopy_radius: i32,
    /// Which of a wood's trees it is; the lone oak's is the default.
    pub look: TreeLook,
}

/// The trees that can reach one chunk column: at most nine.
///
/// A fixed array rather than a `Vec`: this is built per chunk (and per voxel
/// on the single-block paths), and allocating there would put a heap call in
/// the middle of worldgen. Nine is a proven bound, not a guess -- see
/// [`WorldGen::trees_near`].
///
/// In a world of woods the trees are not listed but drawn into one map of the
/// columns asked for ([`wood::Canopy`]): there are up to 25, and a block asks one bit.
#[derive(Clone, Debug, Default)]
pub(crate) struct TreeSet {
    trees: [Option<PlacedTree>; 9],
    len: usize,
    canopy: Option<Arc<wood::Canopy>>,
}

impl TreeSet {
    pub(super) fn new() -> Self {
        Self {
            trees: [None; 9],
            len: 0,
            canopy: None,
        }
    }

    fn push(&mut self, t: PlacedTree) {
        if self.len < self.trees.len() {
            self.trees[self.len] = Some(t);
            self.len += 1;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0 && self.canopy.is_none()
    }

    pub(crate) fn canopy(&self) -> Option<&wood::Canopy> {
        self.canopy.as_deref()
    }

    /// What the wood fills of the columns asked for, if a tree of one reaches them.
    pub(crate) fn into_canopy(self) -> Option<Arc<wood::Canopy>> {
        self.canopy
    }

    #[cfg(test)]
    pub(super) fn count_for_test(&self) -> usize {
        self.len
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &PlacedTree> {
        self.trees[..self.len].iter().flatten()
    }

    /// The highest block these trees have in the column `(x, z)`, if they have
    /// any there: of the shape [`WorldGen::tree_block_at`] fills.
    pub(crate) fn top_at(&self, x: i32, z: i32) -> Option<i32> {
        if let Some(canopy) = &self.canopy {
            return canopy.top_at([x, z]);
        }
        self.iter()
            .filter_map(|t| {
                let (dx, dz) = ((x - t.x).abs(), (z - t.z).abs());
                let r = t.canopy_radius;
                let (_, [reach, highest, _]) = cubara_voxel::tree_bounds(t.height, r);
                if dx > reach || dz > reach {
                    return None;
                }
                (0..=highest)
                    .rev()
                    .find(|&dy| cubara_voxel::tree_part_at(dx, dz, dy, t.height, r).is_some())
                    .map(|dy| t.base + dy)
            })
            .max()
    }
}

impl TerrainBlocks {
    /// Add the oak, resolved from `structures` and `registry` by name.
    ///
    /// A builder rather than a parameter on [`from_registry`](Self::from_registry)
    /// so that the many callers who do not care about trees -- tests pinning
    /// terrain shape, save round-trips, the determinism fixture -- keep a
    /// one-argument constructor and a treeless world. The callers that render
    /// or play the real world opt in.
    ///
    /// Returns `self` unchanged if the structure or any of its blocks are
    /// missing: a world with no oaks is a worse world, not a broken one, and
    /// panicking here would make a missing data file fatal at startup for
    /// something the game can do without.
    pub fn with_oak(mut self, structures: &StructureRegistry, registry: &BlockRegistry) -> Self {
        let Some(def) = structures.get("cubara:oak") else {
            return self;
        };
        let (Some(log), Some(leaves), Some(grows_on)) = (
            registry.id_of(&def.trunk.block),
            registry.id_of(&def.canopy.block),
            def.grows_on
                .iter()
                .map(|name| registry.id_of(name))
                .collect::<Option<Vec<_>>>(),
        ) else {
            // No logging: this crate has no logger dependency, and a
            // missing block is caught by the registry tests long before here.
            return self;
        };
        // In a world of woods they bound every kind of tree there is (its own trees have
        // their heights from their crowns).
        let (mut height, mut canopy_radius) = (def.trunk.height, def.canopy.radius);
        if let Some(crowns) = structures.woods() {
            for kind in 0..structures.kinds().count() {
                let ((least, most), reach, over) = crowns.bounds_of(kind);
                height = (height.0.min(least), height.1.max(most + over - reach));
                canopy_radius = canopy_radius.max(reach);
            }
        }
        self.oak = Some(Oak {
            log,
            leaves,
            grows_on: GrowsOn::of(grows_on),
            height,
            canopy_radius,
            density: def.density,
            leaf_reach: def.leaf_reach,
        });
        self
    }
}

impl WorldGen {
    /// Every tree whose trunk chunk column `node` covers, standing on the
    /// top of the cell of this node that draws the ground under it
    /// ([`cell_top`](Self::cell_top); issue #332, R2 decision 1, and #423)
    /// rather than on its own column's surface -- the same sites
    /// [`tree_site`](Self::tree_site)
    /// places at level 0, so a tree never pops in or out crossing a ring
    /// edge. `None` at level 0: its real voxel trees are grown by
    /// [`block_at`](Self::block_at)/[`is_solid_with_trees`](Self::is_solid_with_trees)
    /// already (decision 1's "one source: no second placement rule" --
    /// this is not a second one, it is the same `tree_site` evaluated over a
    /// node's footprint instead of one chunk column at a time).
    ///
    /// Pure, like every other placement in this file (§8.1): `cubara-app`'s
    /// streaming glue calls this once per resident coarse node and hands the
    /// positions to `cubara-render`, which never calls into this crate
    /// (`ARCHITECTURE.md` Rule 3).
    pub fn node_trees(&self, node: crate::node::NodeKey, blocks: TerrainBlocks) -> Vec<TreeSite> {
        if node.level == 0 {
            return Vec::new();
        }
        let w = node.extent_chunks();
        let origin = node.chunk_origin();
        let extent = node.extent_chunks();
        // One tile for the node's columns, and a cell's width around them for
        // the cells that hold a summit: the ground is fitted once every few
        // blocks, not once a column (`WorldGen::tiled`).
        let size = Chunk::SIZE as i32;
        let this = &self.tiled(
            [origin.x * size - w * size, origin.z * size - w * size],
            [
                (origin.x + extent) * size + w * size,
                (origin.z + extent) * size + w * size,
            ],
        );
        let mut out = Vec::new();
        // From level 3 on a wood is the ground's own (`wood::Stand`): of its trees only
        // those outside it are drawn one by one.
        let squares = w >= wood::SQUARE;
        let mut stands = |site: TreeSite| {
            // The cell of this node that draws the ground under the trunk.
            let (cx, cz) = (site.x.div_euclid(w) * w, site.z.div_euclid(w) * w);
            let top = this.cell_top(cx, cz, w);
            out.push(TreeSite {
                base: top + 1,
                ..site
            });
        };
        for cz in origin.z..origin.z + extent {
            for cx in origin.x..origin.x + extent {
                if !squares && this.wood.is_some() && blocks.oak.is_some() {
                    let trees = this.trees_in_chunk([cx, cz]);
                    trees.iter().flatten().for_each(|tree| stands(tree.site()));
                    continue;
                }
                let wanted = |x: i32, z: i32| !squares || !this.stands_in_a_wood([x, z]);
                this.trees_of_column([cx, cz], blocks, wanted, &mut stands);
            }
        }
        out
    }
}

impl WorldGen {
    /// Every tree with its trunk in the chunk column: one at most, in a wood four.
    /// Of a world of woods only those whose trunk's column is `wanted`: it is asked
    /// before the ground is, which is what a tree costs.
    pub fn trees_of_column(
        &self,
        [chunk_x, chunk_z]: [i32; 2],
        blocks: TerrainBlocks,
        wanted: impl Fn(i32, i32) -> bool,
        each: impl FnMut(TreeSite),
    ) {
        if self.wood.is_none() || blocks.oak.is_none() {
            self.tree_site(chunk_x, chunk_z, blocks)
                .into_iter()
                .for_each(each);
            return;
        }
        let n = Chunk::SIZE as i32 / wood::SQUARE;
        let room = self.wood().map(wood::Wood::room).unwrap_or_default();
        self.trees_of_squares([chunk_x * n, chunk_z * n], n, room, wanted, each);
    }

    /// The same of `n` by `n` squares of a wood from `first` on, which have no `room` for
    /// more trees than that ([`room_over`](Self::room_over)).
    pub(crate) fn trees_of_squares(
        &self,
        first: [i32; 2],
        n: i32,
        room: wood::Stocked,
        wanted: impl Fn(i32, i32) -> bool,
        mut each: impl FnMut(TreeSite),
    ) {
        if room == wood::Stocked::default() {
            return;
        }
        for (i, j) in (0..n * n).map(|k| (first[0] + k % n, first[1] + k / n)) {
            let drawn = self.drawn_among([i, j], room);
            let drawn = drawn.filter(|tree| wanted(tree.x, tree.z));
            if let Some(tree) = drawn.and_then(|tree| self.stood(tree)) {
                each(tree.site());
            }
        }
    }

    /// Whether a tree with its trunk in the column is one of a wood's, which wide
    /// cells draw as squares.
    pub(crate) fn stands_in_a_wood(&self, trunk: [i32; 2]) -> bool {
        self.in_a_wood(trunk.map(|v| v.div_euclid(wood::SQUARE)))
    }

    /// [`trees_near`](Self::trees_near), in a job worked out once ([`columns::Columns::trees`]).
    pub(crate) fn trees_of_chunk(
        &self,
        chunk: [i32; 2],
        blocks: TerrainBlocks,
    ) -> Cow<'_, TreeSet> {
        let near = || self.trees_near(chunk[0], chunk[1], blocks);
        let kept = self.columns.as_ref().zip(blocks.oak);
        let kept = kept.and_then(|(kept, oak)| kept.trees(chunk, oak, near));
        kept.map_or_else(|| Cow::Owned(near()), Cow::Borrowed)
    }

    /// The trees with a block in the column `(x, z)`, for a query of one block: those of its
    /// chunk column, which in a world of woods the next query finds kept
    /// ([`wood::Grown`]).
    pub(crate) fn trees_over(&self, x: i32, z: i32, blocks: TerrainBlocks) -> Cow<'_, TreeSet> {
        self.trees_of_chunk(columns::chunk_of([x, z]), blocks)
    }
}

impl WorldGen {
    /// The trees whose volume can reach anything in this chunk column: at most
    /// one per neighbouring chunk column, so at most nine.
    ///
    /// **Why this takes a chunk column rather than a voxel.** Which trees can
    /// reach a voxel depends only on its chunk, not on the voxel, so this is
    /// computed *once per chunk* by `World::build_chunk` and once per query by
    /// the single-voxel paths. One rule, hoisted differently -- a naive
    /// per-voxel version would cost nine hashes 8,192 times per chunk and blow
    /// `radius_64_smoke`'s budget.
    ///
    /// Nine is the bound because a tree reaches at most `canopy_radius` blocks
    /// sideways, and one chunk is 16 -- so only immediately adjacent chunk
    /// columns can ever overlap this one, and each carries at most one tree.
    pub(crate) fn trees_near(&self, chunk_x: i32, chunk_z: i32, blocks: TerrainBlocks) -> TreeSet {
        let mut out = TreeSet::new();
        if blocks.oak.is_none() {
            return out;
        }
        if self.wood.is_some() {
            out.canopy = self.canopy_of_chunk([chunk_x, chunk_z]);
            return out;
        }
        for cz in chunk_z - 1..=chunk_z + 1 {
            for cx in chunk_x - 1..=chunk_x + 1 {
                if let Some(t) = self.tree_in_column(cx, cz, blocks) {
                    out.push(t);
                }
            }
        }
        out
    }
}

impl WorldGen {
    /// The tree that grows in chunk column `(chunk_x, chunk_z)`, if any: the
    /// same placement `trees_near` collects nine of, so what this reports is
    /// exactly what generation puts in the world.
    pub fn tree_site(&self, chunk_x: i32, chunk_z: i32, blocks: TerrainBlocks) -> Option<TreeSite> {
        Some(self.tree_in_column(chunk_x, chunk_z, blocks)?.site())
    }
}

impl WorldGen {
    /// The tree in one chunk column, if it has one.
    ///
    /// Integer arithmetic only: the placement decision has to produce the same
    /// bits on every platform (§8.5), and float comparisons are exactly what
    /// that rule exists to avoid.
    pub(super) fn tree_in_column(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        blocks: TerrainBlocks,
    ) -> Option<PlacedTree> {
        let oak = blocks.oak?;
        // A separate hash stream from the terrain's, so retuning one cannot
        // silently move the other.
        let h = crate::noise::hash(self.seed ^ 0x7EE5, chunk_x, 0, chunk_z);
        // The land's own trees, and those that stand on lush ground alone.
        let nth = h % oak.density as u64;
        if nth >= LUSH_TREES as u64 {
            return None;
        }
        // Where in the column, kept clear of the chunk edge by the canopy
        // radius so a tree never reaches further than the one chunk of slack
        // `trees_near` allows for.
        let size = Chunk::SIZE as i32;
        let margin = oak.canopy_radius;
        let span = (size - margin * 2).max(1) as u64;
        let x = chunk_x * size + margin + ((h >> 8) % span) as i32;
        let z = chunk_z * size + margin + ((h >> 24) % span) as i32;
        if nth > 0 && !(self.reads_a_floor(x, z) && self.ground_at(x, z).cover == Cover::Lush) {
            return None;
        }

        let surface = self.surface_height(x, z);
        // Only on the block it grows on, which keeps trees off stone and out
        // of caves -- and only where that surface block is actually there,
        // since a cave can carve the ground out from under it.
        // The real surface material, from the real palette.
        //
        // An earlier version compared against a *synthetic* palette whose
        // `grass` was already `grows_on` -- which made the check vacuous: it
        // could only ever pass. `trees_do_not_grow_on_stone_or_in_caves`
        // caught it, which is exactly what that test is for.
        //
        // The density check is the second half: a cave can carve the ground
        // out from under a surface height, and a tree must not grow on air.
        if !self.tree_may_grow(
            x,
            z,
            surface,
            !self.solid_on(x, surface, z, surface),
            blocks,
        ) {
            return None;
        }

        let (lo, hi) = oak.height;
        let height = lo + ((h >> 40) % (hi - lo + 1).max(1) as u64) as i32;
        Some(PlacedTree {
            x,
            z,
            base: surface + 1,
            height,
            canopy_radius: oak.canopy_radius,
            look: TreeLook::default(),
        })
    }
}

impl WorldGen {
    /// Whether a canyon with a floor of its own (§12.21.13) may be among what this
    /// reads at column `(x, z)`: everywhere else nothing more is asked for a tree.
    pub(super) fn reads_a_floor(&self, x: i32, z: i32) -> bool {
        match &self.canyon {
            Some(p) if p.covers(x, z) => p.has_floor(),
            _ => self.maps.has_a_floor_at(x, z),
        }
    }

    /// **Whether a tree may grow on the column `(x, z)`** whose surface
    /// block is at `surface`, `carved` whether a cave has carved that block
    /// away: on the block the oak grows on, and on ground that is there.
    /// The one rule: the placement asks it of the column a tree's hash
    /// picks ([`tree_in_column`](Self::tree_in_column)), and the far
    /// terrain of the columns a quad's top is judged on
    /// ([`top_cover`](Self::top_cover)). `false` in a world without trees.
    ///
    /// Under water the surface block is soil, not the block the oak grows
    /// on: the material is asked with the column's own water, the sea's or a
    /// river's. Asked as dry, every seabed was grass to this rule and a tree
    /// could stand under the sea (`nothing_grows_under_water`). On a giant
    /// canyon's wall it is asked with what the column wears ([`Cover`]): no
    /// tree grows on bare rock (§12.21.2).
    pub(super) fn tree_may_grow(
        &self,
        x: i32,
        z: i32,
        surface: i32,
        carved: bool,
        blocks: TerrainBlocks,
    ) -> bool {
        let wears = |own| self.wears_over(x, z, own);
        self.tree_may_grow_on([x, z], surface, carved, blocks, wears)
    }

    /// [`tree_may_grow`](Self::tree_may_grow), `wears` what a column's ground wears.
    pub(super) fn tree_may_grow_on(
        &self,
        [x, z]: [i32; 2],
        surface: i32,
        carved: bool,
        blocks: TerrainBlocks,
        wears: impl FnOnce(Ground) -> biome::SurfaceId,
    ) -> bool {
        blocks.oak.is_some_and(|oak| {
            let own = self.ground_at(x, z);
            if carved || own.sunk || own.in_a_river() {
                return false;
            }
            if self.wood.is_some() && !wood::grows_on(own.cover) {
                return false;
            }
            let wears = wears(own);
            // With biomes the trees stand where their biome says and on no
            // beach or rock; without, on the blocks the oak grows on.
            if let Some(surfaces) = self.surfaces() {
                return own.water.is_none() && surfaces.get(wears).grows;
            }
            oak.grows_on.holds(self.material_of(
                [x, surface, z],
                surface,
                own.cover,
                own.water.is_some(),
                wears,
                &Rocks::unnamed(self, blocks),
            ))
        })
    }
}

impl WorldGen {
    /// Whether one of `trees` occupies `(x, y, z)`, and with what.
    ///
    /// Trunk wins over canopy where they overlap, so the trunk reads as a
    /// continuous column rather than being swallowed by its own leaves.
    ///
    /// The single-tree shape test (trunk column, rounded canopy blob) is
    /// [`cubara_voxel::tree_part_at`], not duplicated here (issue #332) --
    /// this function's own job is only the part that needs trees' absolute
    /// positions: which of several overlapping trees wins where they
    /// disagree, and in a wood that a block at or under the ground of its
    /// column (`surface`) stays the ground's where a crown reaches into it:
    /// they are wide, and hang against banks. (The game's own small oaks cut
    /// into them, as they always have.)
    pub(crate) fn tree_block_at(
        &self,
        trees: &TreeSet,
        [x, y, z]: [i32; 3],
        surface: impl FnOnce() -> i32,
        oak: Oak,
    ) -> Option<BlockId> {
        if let Some(canopy) = &trees.canopy {
            let (part, kind) = canopy.part([x, y, z])?;
            let own = self.wood().filter(|_| kind > 0);
            let own = own.and_then(|wood| wood.blocks.get(kind as usize));
            let [log, bough, leaves] = own.map_or([oak.log, oak.log, oak.leaves], |tree| {
                [tree.log, tree.bough, tree.leaves]
            });
            let block = match part {
                cubara_voxel::TreePart::Trunk => log,
                cubara_voxel::TreePart::Bough => bough,
                cubara_voxel::TreePart::Canopy => leaves,
            };
            // (An oak's trunk begins on its ground.)
            let is_out = kind == 0 && part == cubara_voxel::TreePart::Trunk;
            return (is_out || y > surface()).then_some(block);
        }
        let mut leaves = false;
        for t in trees.iter() {
            let (dx, dz, dy) = ((x - t.x).abs(), (z - t.z).abs(), y - t.base);
            match cubara_voxel::tree_part_at(dx, dz, dy, t.height, t.canopy_radius) {
                Some(cubara_voxel::TreePart::Trunk | cubara_voxel::TreePart::Bough) => {
                    return Some(oak.log)
                }
                Some(cubara_voxel::TreePart::Canopy) => leaves = true,
                None => {}
            }
        }
        leaves.then_some(oak.leaves)
    }
}
