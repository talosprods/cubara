//! How big the chunk arena has to be (issue #434).
//!
//! It was a constant, tried once at the default settings. What it has to
//! hold is **the selection** -- every node [`node::desired_nodes_3d`] picks
//! for the active settings -- so the capacity is worked out from that same
//! selection (Rule 5: the streamer's own code, not a second opinion about
//! what is selected), when the settings are set, never per frame.
//!
//! Counting nodes is exact and cheap; what a node costs in vertices is not
//! known without meshing it. So the rule is the count of selected nodes per
//! level times [`COLUMN_COST`], what a node of that level costs on the steepest
//! ground found, times [`SWAP_OVERLAP`]; and what keeps the table honest is
//! a test that meshes the selection around seeded mountains at the extreme
//! settings and holds the answer against it
//! (`the_capacity_holds_the_worst_selection_at_every_setting`).

use cubara_render::ArenaCapacity;
use std::collections::HashSet;

use cubara_voxel::ChunkCoord;
use cubara_world::node::{self, NodeKey, RingSchedule};

#[cfg(test)]
use crate::streaming::VERTICAL_LOD_SQUASH;

/// How much more than the selection the arena holds, for the nodes that are
/// resident twice while levels swap: a node and what replaces it stay until
/// the replacement is up (`crate::uploads` in the renderer). **Chosen, not
/// derived**: a quarter more, the allowance #432 introduced and #423's test
/// held the arena to.
pub const SWAP_OVERLAP: f64 = 1.25;

/// Levels in the cost table: 0 to 3, the game's own. A level past it costs
/// what the last one does (a coarser node meshes the same lattice, not more).
const LEVELS: usize = 4;

/// What the terrain of one **column of nodes** of each level costs,
/// `(vertices, indices)`, at most, on the steepest ground found (the seeded
/// mountains of the capacity test). A column is one `(x, z)` position of
/// nodes of that level, however many of them stand above each other: the
/// ground is a surface, it crosses a column about once, and the nodes above
/// and below it mesh to nothing -- so what a column costs does not depend on
/// how many nodes the vertical squash stacks in it, and it is the quantity
/// that stays put when the squash changes (a node's own mean does not: it
/// doubles from squash 1 to 4). **Chosen, not derived**: the most any
/// column cost in the capacity test's measurement (per level, vertices
/// 6,448 / 4,440 / 5,947 / 3,722 over every setting and mountain; a mesh of
/// quads has 1.5 indices to a vertex), plus 6% and rounded up, so it is a
/// measurement with a margin and the test says when it stops being one.
/// It is the same at every squash, which is conservative for the coarse
/// ones: level 0 at squash 4 costs half of this, as the surface crosses
/// less of a flatter box.
///
/// Read off meshes of quads, before a coarse mesh was drawn watertight
/// (issue #469, `cubara_world::mesh::WATERTIGHT`): every point the pass puts
/// on an edge is one vertex and one triangle more. The game's variant,
/// `SplitWeakened`, adds at the gate's ground eye +0.24% vertices and
/// +0.49% triangles at level 1, +0.14% / +0.27% at level 2 and +1.87% /
/// +3.74% at level 3 -- inside the margin (level 3's indices come to 1.53 a
/// vertex, and its largest column, grown so, to 5,792 of 5,925). Every
/// T-junction split (`SplitAll`, +11.5% triangles at level 3) would not
/// be: measure again (`print_what_a_node_costs`) before drawing that one.
///
/// **Levels 1 to 3 measured again on 2026-12-08, with the late covers**
/// (issue #423, `docs/PHASE3_ARCHITECTURE.md` §9.25): a coarse node's
/// allocation now holds the cover pass's own copy of the corners of every
/// top that rises, four vertices and six indices each, behind its mesh.
/// `print_what_a_node_costs` over the same six settings and two mountains,
/// watertight mesh and cover together: at most 5,244 / 6,478 / 4,794
/// vertices and 7,875 / 9,729 / 7,327 indices a column at levels 1 / 2 / 3
/// (without the covers 4,637 / 5,719 / 4,028 vertices: the covers are 12%
/// to 19% more), plus 6% and rounded up as before. Level 3's indices are no
/// longer 1.5 to a vertex -- the watertight pass adds a triangle per vertex
/// it adds -- so they are read off on their own. Level 0 has no cover and
/// keeps its row; measured the same day it costs at most 6,564 vertices and
/// 9,845 indices a column, 4% under the row where 6% was meant.
const COLUMN_COST: [(u32, u32); LEVELS] = [
    (6_850, 10_275),
    (5_600, 8_400),
    (6_900, 10_350),
    (5_100, 7_800),
];

/// The chunk offsets the selection is counted around, to find the alignment
/// of the player against the octree that needs the most nodes: the count
/// differs by a few nodes with where the eye is in the coarsest node. Eight
/// corners and the middle of one node of the top level (8 chunks). **Chosen,
/// not derived**; the test counts every alignment of a smaller schedule and
/// holds this set to the true maximum.
const ALIGNMENTS: [(i32, i32, i32); 9] = [
    (0, 0, 0),
    (0, 0, 4),
    (0, 4, 0),
    (0, 4, 4),
    (4, 0, 0),
    (4, 0, 4),
    (4, 4, 0),
    (4, 4, 4),
    (2, 6, 3),
];

/// How many columns of nodes the selection has at each level: distinct
/// `(x, z)` positions among the nodes of the level (levels past the table's
/// last count with it).
pub fn selection_columns(nodes: &[NodeKey]) -> [u64; LEVELS] {
    let mut seen: HashSet<(usize, i32, i32)> = HashSet::new();
    let mut columns = [0u64; LEVELS];
    for n in nodes {
        let level = (n.level as usize).min(LEVELS - 1);
        if seen.insert((level, n.pos[0], n.pos[2])) {
            columns[level] += 1;
        }
    }
    columns
}

/// What the columns of one selection cost together: `(vertices, indices)`.
pub fn selection_cost(nodes: &[NodeKey]) -> (u64, u64) {
    selection_columns(nodes)
        .into_iter()
        .zip(COLUMN_COST)
        .fold((0, 0), |(v, i), (columns, (cv, ci))| {
            (v + columns * cv as u64, i + columns * ci as u64)
        })
}

/// What a selection by `schedule` and `squash` needs, before the floor and
/// the ceiling: `(vertices, indices)`, the worst of the selections around
/// the [`ALIGNMENTS`], times [`SWAP_OVERLAP`].
pub fn required_for(schedule: &RingSchedule, squash: i32) -> (u64, u64) {
    let (mut vertices, mut indices) = (0u64, 0u64);
    for (x, y, z) in ALIGNMENTS {
        let nodes = node::desired_nodes_3d(ChunkCoord::new(x, y, z), squash, schedule);
        let (v, i) = selection_cost(&nodes);
        (vertices, indices) = (vertices.max(v), indices.max(i));
    }
    let with_overlap = |n: u64| (n as f64 * SWAP_OVERLAP).ceil() as u64;
    (with_overlap(vertices), with_overlap(indices))
}

/// The arena for a selection by `schedule` and `squash`: [`required_for`],
/// from [`ArenaCapacity::FLOOR`] up to what one buffer can be.
pub fn capacity_for(schedule: &RingSchedule, squash: i32) -> ArenaCapacity {
    let (vertices, indices) = required_for(schedule, squash);
    ArenaCapacity::new(vertices, indices)
}

/// The arena for the narrow rings (`Rings::GAME`) and the game's vertical
/// squash: what Low streams by, and the tests that need some arena. The game
/// asks [`capacity_for`] with the rings of its quality, and again when that
/// changes (`NodeStreaming::set_rings`).
#[cfg(test)]
pub fn game_capacity() -> ArenaCapacity {
    capacity_for(node::DEFAULT_RING_SCHEDULE, VERTICAL_LOD_SQUASH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_render::ChunkArena;
    use cubara_voxel::BlockRegistry;
    use cubara_world::mesh::mesh_node_lit;
    use cubara_world::{TerrainBlocks, World};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// Which columns of nodes a measurement meshes.
    #[derive(Clone, Copy, PartialEq)]
    enum Columns {
        /// All of them: what [`COLUMN_COST`] is read off.
        All,
        /// One in five, spread evenly: of the columns `(x, z)` of a level those
        /// with `x + 2z` a multiple of five, one in every row and every five
        /// columns. The sums of a level are scaled up to all its columns.
        ///
        /// The check asks for the sum over some thousand columns, with a third
        /// of the arena to spare. The sample's sums lie 0.5 to 2.8 percent over
        /// the full ones, in each case of [`SETTINGS`] (2026-12-23). Over all of
        /// them, and with the rings that two settings share meshed twice, the
        /// check took 33 minutes of a CI run on a runner of its own, and every
        /// pull request waited for that; now it takes under six.
        OneInFive,
    }

    impl Columns {
        fn has(self, n: &NodeKey) -> bool {
            self == Columns::All || (n.pos[0] + 2 * n.pos[2]).rem_euclid(5) == 0
        }
    }

    /// What one node holds of the arena: its vertices and indices, and of
    /// those its late cover's.
    type NodeCost = ((u64, u64), (u64, u64));

    /// The settings the selection depends on, at their extremes, and how
    /// many of the steepest seeded mountains each is meshed around:
    /// `(render distance in chunks, vertical squash, mountains)`. The render
    /// distance is what `schedule_for_radius` turns into rings (64 is the
    /// schedule's own outer edge, a radius over it asks for no more; 10 is
    /// the first ring alone, with no coarser level). The squash is
    /// `--squash`, any whole number from 1: 1 is the most detail above and
    /// below the eye and so the most nodes, 2 is the game's
    /// (`VERTICAL_LOD_SQUASH`), 4 the coarsest its study measured.
    /// **Chosen, not derived**: there is no options screen for either yet
    /// (the far terrain's quality is the only choice there, and it does not
    /// change what the arena holds), so these are the extremes of what the
    /// code accepts, with the game's own setting between them; the largest
    /// gets the most mountains. (Squash 4 and radius 32 were measured too,
    /// and are what `COLUMN_COST` was read off; they are left out here for
    /// the time they add.)
    const SETTINGS: [(i32, i32, usize); 4] = [(64, 1, 2), (64, 2, 1), (18, 1, 1), (10, 1, 1)];

    /// The swap allowance the tests hold the capacity to: a quarter more than
    /// the selection (#432's value), written again here and not read from
    /// [`SWAP_OVERLAP`], so lowering the one the arena is built with is a
    /// change this test sees. **Chosen, not derived.**
    const SWAP_ALLOWANCE: f64 = 1.25;

    /// The arena before #434, to show what the largest setting needs
    /// against it.
    const OLD_VERTEX_CAPACITY: u64 = 8_000_000;
    const OLD_INDEX_CAPACITY: u64 = 12_000_000;

    /// What meshing a whole selection around one eye came to.
    #[derive(Default, Clone, Copy)]
    struct Measured {
        vertices: u64,
        indices: u64,
        /// Nodes that mesh to something, which are the ones that take an
        /// arena slot.
        non_empty: u64,
        /// Nodes the selection had, with or without geometry.
        selected: u64,
        /// Per level 0..=3: nodes selected, vertices, indices -- the mesh's
        /// and its late cover's together, as the arena holds them.
        levels: [(u64, u64, u64); 4],
        /// Per level 0..=3: of those, the late covers' own vertices and
        /// indices (issue #423: 4 and 6 per top that rises).
        covers: [(u64, u64); 4],
        /// [`selection_columns`] of what was meshed.
        columns: [u64; 4],
    }

    /// The steepest chunk columns of a seeded draw of the default world --
    /// where the selection is largest (the method of #423's test).
    struct Mountains {
        world: World,
        registry: BlockRegistry,
        blocks: TerrainBlocks,
        columns: Vec<(i32, i32)>,
        /// What the nodes meshed so far cost, `None` for one without geometry.
        /// The settings share their nodes around one mountain: the first ring
        /// is the same at every render distance.
        meshed: RefCell<BTreeMap<NodeKey, Option<NodeCost>>>,
    }

    impl Mountains {
        fn seeded(centres: usize) -> Self {
            const CANDIDATES: usize = 64;
            const SEED: u64 = 0x0423_A7E4_A000_0001;
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
            let structures = cubara_voxel::StructureRegistry::load(&root.join("assets/structures"))
                .expect("assets/structures");
            let ores =
                cubara_voxel::OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
            let blocks = TerrainBlocks::from_registry(&registry)
                .with_oak(&structures, &registry)
                .with_ores(&ores, &registry);
            let world = crate::biomes::the_games_world();
            // SplitMix64, so the columns are the seed's and not picked.
            let mut state = SEED;
            let mut next = || {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            };
            // How steep the ground is around a column: the mean step between
            // surface heights 16 blocks apart, over the 512 blocks either
            // side (the three finest rings, where the triangles are).
            let steepness = |cx: i32, cz: i32| -> i64 {
                let at =
                    |i: i32, j: i32| world.surface_height((cx + i) * 16 + 8, (cz + j) * 16 + 8);
                let mut sum = 0i64;
                for j in -32..32 {
                    for i in -32..32 {
                        sum += ((at(i + 1, j) - at(i, j)).abs() + (at(i, j + 1) - at(i, j)).abs())
                            as i64;
                    }
                }
                sum
            };
            let mut columns: Vec<(i64, i32, i32)> = (0..CANDIDATES)
                .map(|_| {
                    let (cx, cz) = ((next() % 750) as i32 - 375, (next() % 750) as i32 - 375);
                    (steepness(cx, cz), cx, cz)
                })
                .collect();
            columns.sort();
            columns.reverse();
            let columns = columns[..centres].iter().map(|&(_, x, z)| (x, z)).collect();
            Self {
                world,
                registry,
                blocks,
                columns,
                meshed: RefCell::new(BTreeMap::new()),
            }
        }

        /// Mesh the nodes the game selects for `squash` and `schedule` around
        /// the ground of `column` as a mesh job meshes them, those of the
        /// columns `which` names, and scale each level up to all its columns.
        fn measure(
            &self,
            column: (i32, i32),
            squash: i32,
            schedule: &RingSchedule,
            which: Columns,
        ) -> Measured {
            let ground = self
                .world
                .surface_height(column.0 * 16 + 8, column.1 * 16 + 8)
                + 2;
            let centre = ChunkCoord::new(column.0, ground.div_euclid(16), column.1);
            let nodes = node::desired_nodes_3d(centre, squash, schedule);
            let columns = selection_columns(&nodes);
            let sampled: Vec<NodeKey> = nodes.iter().copied().filter(|n| which.has(n)).collect();
            let sampled_columns = selection_columns(&sampled);
            let new: Vec<NodeKey> = {
                let meshed = self.meshed.borrow();
                sampled
                    .iter()
                    .copied()
                    .filter(|n| !meshed.contains_key(n))
                    .collect()
            };
            self.meshed.borrow_mut().extend(self.mesh(&new));

            let mut m = Measured {
                columns,
                selected: nodes.len() as u64,
                ..Measured::default()
            };
            let mut non_empty = [0u64; LEVELS];
            let meshed = self.meshed.borrow();
            for n in &sampled {
                let level = n.level as usize;
                m.levels[level].0 += 1;
                if let Some((node, cover)) = meshed[n] {
                    non_empty[level] += 1;
                    m.levels[level].1 += node.0;
                    m.levels[level].2 += node.1;
                    m.covers[level].0 += cover.0;
                    m.covers[level].1 += cover.1;
                }
            }
            for level in 0..LEVELS {
                let of = sampled_columns[level].max(1);
                let up = |n: u64| (n * columns[level]).div_ceil(of);
                let l = &mut m.levels[level];
                *l = (up(l.0), up(l.1), up(l.2));
                let c = &mut m.covers[level];
                *c = (up(c.0), up(c.1));
                m.vertices += l.1;
                m.indices += l.2;
                m.non_empty += up(non_empty[level]);
            }
            // The scale is right: scaled up, the sample has as many nodes as the
            // selection. A level is a few hundred columns of nodes stacked the
            // same way, so the two differ by the edges of its rings.
            let scaled: u64 = m.levels.iter().map(|l| l.0).sum();
            assert!(
                scaled.abs_diff(m.selected) * 20 <= m.selected,
                "the sample stands for {scaled} nodes, the selection has {}",
                m.selected
            );
            m
        }

        /// Mesh `nodes` on every thread there is.
        fn mesh(&self, nodes: &[NodeKey]) -> Vec<(NodeKey, Option<NodeCost>)> {
            let workers = crate::threads::hardware_threads();
            let (world, registry, blocks) = (&self.world, &self.registry, self.blocks);
            // In the light of the world, as the game meshes: light keeps
            // faces apart that would else be one quad.
            let land = cubara_world::light::FactsCache::new(blocks, registry);
            let land = &land;
            std::thread::scope(|scope| {
                // Every `workers`-th node each: the list is ordered by
                // level, so a contiguous split would hand one worker all of
                // the heavy ones.
                let handles: Vec<_> = (0..workers)
                    .map(|k| {
                        scope.spawn(move || {
                            let layer_of = |_: &str| 0;
                            nodes
                                .iter()
                                .skip(k)
                                .step_by(workers)
                                .map(|&n| {
                                    let lit = Some(land);
                                    let cost =
                                        mesh_node_lit(world, registry, &layer_of, n, blocks, lit)
                                            .map(|g| {
                                                // What the arena holds of it: its own
                                                // vertices and indices and its late
                                                // cover's behind them (issue #423).
                                                let cover = (
                                                    g.late_cover.vertices.len() as u64,
                                                    g.late_cover.indices.len() as u64,
                                                );
                                                let node = (
                                                    g.mesh.vertices.len() as u64 + cover.0,
                                                    g.mesh.indices.len() as u64 + cover.1,
                                                );
                                                (node, cover)
                                            });
                                    (n, cost)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().expect("a mesh worker"))
                    .collect()
            })
        }
    }

    /// **The capacity holds the selection around the steepest ground, at
    /// every setting** (issue #434): the nodes the game selects for the
    /// setting are meshed as a mesh job meshes them, around the seeded
    /// mountains, one column of nodes in five ([`Columns::OneInFive`]), and
    /// the capacity [`capacity_for`] gives -- the one the game
    /// builds its arena with -- must hold the vertices and indices of that,
    /// with the swap allowance over it, and the nodes that took a slot must
    /// fit the node slots. Every node is counted, seen or not: the game
    /// uploads only what its visibility search reaches, so this is more than
    /// is ever resident -- an upper bound for an eye on the ground, and not
    /// one by construction for an eye raised above the mountain, where
    /// nearly everything selected is in sight (#423's measurement: 3.46
    /// million resident against 4.28 million selected then).
    #[test]
    fn the_capacity_holds_the_worst_selection_at_every_setting() {
        let ground = Mountains::seeded(3);
        let mut largest = Measured::default();
        for (radius, squash, mountains) in SETTINGS {
            let schedule = node::schedule_for_radius(radius);
            let (need_v, need_i) = required_for(&schedule, squash);
            assert!(
                !ArenaCapacity::needs_more_than_a_buffer(need_v, need_i),
                "radius {radius}, squash {squash} needs {need_v} vertices and {need_i} indices: \
                 more than one buffer can be ({:?})",
                ArenaCapacity::CEILING
            );
            let capacity = capacity_for(&schedule, squash);
            for &column in &ground.columns[..mountains] {
                let m = ground.measure(column, squash, &schedule, Columns::OneInFive);
                println!(
                    "radius {radius} squash {squash} around {column:?}: {} vertices, {} indices, {} nodes with geometry \
                     of {} selected; capacity {} vertices, {} indices",
                    m.vertices, m.indices, m.non_empty, m.selected, capacity.vertices, capacity.indices
                );
                for (what, used, room) in [
                    ("vertices", m.vertices, capacity.vertices),
                    ("indices", m.indices, capacity.indices),
                ] {
                    assert!(
                        used as f64 * SWAP_ALLOWANCE <= room as f64,
                        "radius {radius}, squash {squash}, around {column:?}: the selection has \
                         {used} {what}; with {SWAP_ALLOWANCE} for a swap that is over the capacity {room}"
                    );
                }
                assert!(
                    m.non_empty as f64 * SWAP_ALLOWANCE <= ChunkArena::NODES_CAPACITY as f64,
                    "radius {radius}, squash {squash}, around {column:?}: {} nodes with geometry, \
                     with a swap more than the {} node slots",
                    m.non_empty,
                    ChunkArena::NODES_CAPACITY
                );
                if (radius, squash) == (64, 1) && m.vertices > largest.vertices {
                    largest = m;
                }
            }
        }
        // The largest setting is what the old constant had to hold: what it
        // takes there, against the 8 and 12 million the arena had.
        println!(
            "largest setting, 64 chunks at squash 1: {} vertices x {SWAP_ALLOWANCE} = {:.0} of the old {OLD_VERTEX_CAPACITY}; {} indices x {SWAP_ALLOWANCE} = {:.0} of the old {OLD_INDEX_CAPACITY}",
            largest.vertices,
            largest.vertices as f64 * SWAP_ALLOWANCE,
            largest.indices,
            largest.indices as f64 * SWAP_ALLOWANCE,
        );
    }

    /// The eye's place in the coarsest node changes how many nodes a
    /// selection has (a few percent); the capacity is for the alignment with
    /// the most, which [`ALIGNMENTS`] must find: every one of the 8 x 8 x 8
    /// the top level has costs no more than the worst of those counted.
    #[test]
    fn the_alignments_counted_include_the_one_with_the_most_nodes() {
        for (radius, squash) in [(64, 1), (64, 2), (64, 4), (32, 1), (18, 2)] {
            let schedule = node::schedule_for_radius(radius);
            let counted = required_for(&schedule, squash);
            let mut most = (0u64, 0u64);
            for x in 0..8 {
                for y in 0..8 {
                    for z in 0..8 {
                        let nodes =
                            node::desired_nodes_3d(ChunkCoord::new(x, y, z), squash, &schedule);
                        let (v, i) = selection_cost(&nodes);
                        most = (most.0.max(v), most.1.max(i));
                    }
                }
            }
            let allowed = |n: u64| (n as f64 * SWAP_ALLOWANCE).ceil() as u64;
            assert!(
                (allowed(most.0), allowed(most.1)) <= counted,
                "radius {radius}, squash {squash}: an alignment of the eye needs {most:?}, \
                 more than the {counted:?} counted"
            );
        }
    }

    /// A larger render distance never needs a smaller arena, and the game's
    /// own is between the floor and what one buffer can be.
    #[test]
    fn a_larger_selection_needs_no_smaller_an_arena() {
        let mut last = (0, 0);
        for radius in [4, 10, 14, 18, 24, 32, 48, 64] {
            let need = required_for(&node::schedule_for_radius(radius), 2);
            assert!(
                need >= last,
                "radius {radius} needs {need:?}, less than {last:?}"
            );
            last = need;
        }
        let game = game_capacity();
        assert!(game.vertices >= ArenaCapacity::FLOOR.vertices);
        assert!(game.vertices <= ArenaCapacity::CEILING.vertices);
        assert!(game.indices <= ArenaCapacity::CEILING.indices);
        // The wide rings (issue #492) fit one buffer too, with room: past it
        // the arena needs pages (#479).
        let wide = crate::ring_schedule::Rings::WIDE;
        let (vertices, indices) = required_for(wide.schedule(), VERTICAL_LOD_SQUASH);
        println!("wide rings: {vertices} vertices, {indices} indices");
        assert!(!ArenaCapacity::needs_more_than_a_buffer(vertices, indices));
        assert!(vertices > game.vertices as u64);
        // A tiny setting still gets the floor, never an arena a few edits fill.
        assert_eq!(
            capacity_for(&node::schedule_for_radius(1), 2),
            ArenaCapacity::FLOOR
        );
    }

    /// Prints what a node of each level costs where the ground is steepest:
    /// the measurement `COLUMN_COST` is read off. Not a check (the next test
    /// is), so it does not run unless asked.
    #[test]
    #[ignore = "prints the measurement COLUMN_COST is read off"]
    fn print_what_a_node_costs() {
        let ground = Mountains::seeded(2);
        // The settings the check runs, and the two it leaves out for the
        // minutes they add (`SETTINGS`): the table is read off all six.
        let settings = SETTINGS
            .iter()
            .map(|&(radius, squash, _)| (radius, squash))
            .chain([(64, 4), (32, 1)]);
        // Per level, the most one column cost: vertices and indices with the
        // late covers, and the vertices without them.
        let mut most = [(0u64, 0u64, 0u64); 4];
        for (radius, squash) in settings {
            let schedule = node::schedule_for_radius(radius);
            for &column in &ground.columns {
                let m = ground.measure(column, squash, &schedule, Columns::All);
                println!(
                    "radius {radius} squash {squash} column {column:?}: {} vertices {} indices {} non-empty; per level (nodes, vertices, indices): {:?}; of which the late covers' (vertices, indices): {:?}; columns {:?}",
                    m.vertices, m.indices, m.non_empty, m.levels, m.covers, m.columns
                );
                for (level, most) in most.iter_mut().enumerate() {
                    let columns = m.columns[level].max(1);
                    let per = |n: u64| n.div_ceil(columns);
                    let (_, v, i) = m.levels[level];
                    *most = (
                        most.0.max(per(v)),
                        most.1.max(per(i)),
                        most.2.max(per(v - m.covers[level].0)),
                    );
                }
            }
        }
        for (level, (v, i, bare)) in most.into_iter().enumerate() {
            println!(
                "level {level}: at most {v} vertices and {i} indices a column ({bare} vertices without the late covers); COLUMN_COST {:?}",
                COLUMN_COST[level]
            );
        }
    }
}
