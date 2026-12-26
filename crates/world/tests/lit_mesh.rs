//! The light a mesh carries is the light of the world (`docs/LIGHT.md` §6.1,
//! step 7): what the mesher writes on a corner is held to the rule, worked
//! out here from the world's own light and blocks and not from the node's.
//!
//! - a tunnel dug by hand dims a level a block from its mouth, through two
//!   chunk borders, and is black past fifteen;
//! - on the game's own land, at a pit and under a tree, every corner of
//!   every face of level 0 is the mean of the open cells that touch it;
//! - on a cliff a wall is in daylight where two levels of detail meet on it;
//! - the order nodes are meshed in, and what the cache of the land's facts
//!   already holds, change no vertex;
//! - without light every corner is in full daylight, and a node in the open
//!   is the same mesh with light and without.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use cubara_voxel::{
    BlockId, BlockRegistry, Channel, ChunkCoord, ChunkLight, Face, LightPass, OreRegistry,
    StructureRegistry, Vertex,
};
use cubara_world::light::{drawn_light, FactsCache, LightRoom};
use cubara_world::mesh::{build_node_lit, BuiltNode};
use cubara_world::node::NodeKey;
use cubara_world::{places, TerrainBlocks, World, WorldGen, DEFAULT_SEED};

/// A chunk's side, in blocks.
const SIZE: i32 = 16;

fn setup() -> (World, BlockRegistry, TerrainBlocks) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&root.join("assets/structures")).expect("assets/structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);
    (World::with_seed(DEFAULT_SEED), registry, blocks)
}

/// The level-0 nodes of the chunks from `low` to `high`, both counted.
fn nodes_of(low: [i32; 3], high: [i32; 3]) -> Vec<NodeKey> {
    let mut nodes = Vec::new();
    for y in low[1]..=high[1] {
        for z in low[2]..=high[2] {
            for x in low[0]..=high[0] {
                nodes.push(NodeKey::containing(ChunkCoord::new(x, y, z), 0));
            }
        }
    }
    nodes
}

/// `nodes` meshed in the light `land` gives, in the order given.
fn meshed(
    world: &World,
    registry: &BlockRegistry,
    blocks: TerrainBlocks,
    nodes: &[NodeKey],
    land: Option<&FactsCache>,
) -> Vec<BuiltNode> {
    let snapshot = world.snapshot();
    let layer_of = |_: &str| 0;
    nodes
        .iter()
        .map(|&node| build_node_lit(&snapshot, registry, &layer_of, node, blocks, land))
        .collect()
}

/// Where a vertex of `built` stands, in blocks of the world.
fn place(built: &BuiltNode, v: Vertex) -> [i32; 3] {
    let origin = built.geometry.as_ref().expect("a mesh").origin;
    [
        origin[0] + v.x() as i32,
        origin[1] + v.y() as i32,
        origin[2] + v.z() as i32,
    ]
}

/// The first block of the tunnel, and the row its floor's top is at.
const MOUTH: [i32; 3] = [104, 404, 40];
/// How many blocks long the tunnel is.
const LENGTH: i32 = 30;

/// A world with a block of stone in the open sky, 36 by 10 by 9, and a tunnel
/// into it from its west side: one block wide, two high, [`LENGTH`] long,
/// through the chunk borders at x = 112 and x = 128.
fn world_with_a_tunnel(blocks: TerrainBlocks) -> World {
    let mut world = World::with_seed(DEFAULT_SEED);
    let [x0, y0, z0] = MOUTH;
    for x in x0..x0 + 36 {
        for y in y0 - 4..y0 + 6 {
            for z in z0 - 4..z0 + 5 {
                world.set_block(x, y, z, blocks.stone);
            }
        }
    }
    for x in x0..x0 + LENGTH {
        for y in [y0, y0 + 1] {
            world.set_block(x, y, z0, BlockId::AIR);
        }
    }
    world
}

/// **A tunnel dims a level a block from its mouth** (§4.1, §6.1): the cell
/// outside is in daylight, the first inside has 14, and a corner of the floor
/// `k` blocks in, between two of them, has the brighter of the two, `15 - k`.
/// So it does across both chunk borders, where each node reads the cells of
/// its neighbour; and from fifteen in, floor, walls and ceiling are black.
#[test]
fn a_tunnel_dims_a_level_a_block_from_its_mouth() {
    let (_, registry, blocks) = setup();
    let world = world_with_a_tunnel(blocks);
    let land = FactsCache::new(blocks, &registry);
    let [x0, y0, z0] = MOUTH;
    let chunk = |x: i32| ChunkCoord::from_block(x, y0, z0);
    let (west, east) = (chunk(x0), chunk(x0 + LENGTH));
    let nodes = nodes_of([west.x, west.y, west.z], [east.x, east.y, east.z]);
    assert_eq!(nodes.len(), 3, "the tunnel runs through three chunks");

    let (mut floor, mut dark) = (0usize, 0usize);
    for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
        let mesh = &built.geometry.as_ref().expect("stone").mesh;
        for quad in mesh.quads() {
            let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(&built, v)).collect();
            let inside = |p: &[i32; 3]| {
                (x0..=x0 + LENGTH).contains(&p[0])
                    && (y0..=y0 + 2).contains(&p[1])
                    && (z0..=z0 + 1).contains(&p[2])
            };
            if !at.iter().all(inside) {
                continue;
            }
            for (&v, p) in quad.iter().zip(&at) {
                let k = p[0] - x0;
                if quad[0].face() == Face::PosY {
                    assert_eq!(
                        v.sky() as i32,
                        (15 - k).max(0),
                        "the floor {k} blocks in, at {p:?}"
                    );
                    floor += 1;
                }
                if at.iter().all(|p| p[0] - x0 >= 15) {
                    assert_eq!(v.sky(), 0, "{:?} at {p:?}", quad[0].face());
                    dark += 1;
                }
                // The stone hangs over the land: the level above draws none
                // of it, and shows daylight here.
                assert_eq!(v.parent_sky(), 15, "at {p:?}");
            }
        }
    }
    assert!(floor >= 64, "only {floor} corners of the floor");
    assert!(dark >= 16, "only {dark} corners in the dark");
}

/// **A brook is as dark as the cave it runs in** (§9.2): every corner of its
/// sheet has the light the tunnel's bare floor has there
/// (`a_tunnel_dims_a_level_a_block_from_its_mouth`), a level less a block, and
/// from fifteen in none; and where it comes out of the mouth and falls it is in
/// full daylight, down to its foot. The stone hangs over the land, so the level
/// above draws none of it: there the brook goes on into daylight, as the stone
/// does.
#[test]
fn a_brook_is_as_dark_as_the_cave_it_runs_in() {
    let (_, registry, blocks) = setup();
    let named = |name: &str| registry.id_of(name).expect("a block of the game's");
    let mut world = world_with_a_tunnel(blocks);
    let [x0, y0, z0] = MOUTH;
    for x in x0 - 1..x0 + LENGTH {
        world.set_block(x, y0, z0, named("cubara:water_flowing_1"));
    }
    for y in y0 - 4..y0 {
        world.set_block(x0 - 1, y, z0, named("cubara:water_falling"));
    }
    let land = FactsCache::new(blocks, &registry);
    let chunk = |x: i32| ChunkCoord::from_block(x, y0, z0);
    let (west, east) = (chunk(x0 - 1), chunk(x0 + LENGTH));
    let nodes = nodes_of([west.x, west.y, west.z], [east.x, east.y, east.z]);

    let mut corners = 0usize;
    for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
        let water = built.water.as_ref().expect("the brook is in all of them");
        for &v in &water.vertices {
            let at = place(&built, v);
            let has = (v.sky() as i32, v.parent_sky(), v.block_light());
            let level = (15 - (at[0] - x0)).clamp(0, 15);
            assert_eq!(has, (level, 15, 0), "{:?} at {at:?}", v.face());
            corners += 1;
        }
    }
    // A top a block; and outside a top, five rows of three walls, an underside.
    assert_eq!(corners, 4 * (LENGTH as usize + 1 + 5 * 3 + 1));
}

/// **A lamp lights the faces round it, across a chunk's border** (§4.3,
/// §6.4): a burning furnace in the wall at the tunnel's end gives 13, the
/// cell before it has 12 and each one on a level less, so a corner of the
/// floor has `13 - d` where the cell `d` blocks from the furnace is the
/// nearer of its two. The border at x = 128 is six blocks from the furnace:
/// the node west of it draws light it can only have read from its
/// neighbour's. The furnace's own face shows all of its 13 and says that it
/// glows; no face of the rock says so. And the lamp changes no daylight.
#[test]
fn a_lamp_lights_the_faces_round_it_across_a_chunks_border() {
    let (_, registry, blocks) = setup();
    let lamp = registry
        .id_of("cubara:furnace_lit")
        .expect("a burning furnace");
    assert_eq!(registry.light(lamp).1, 13, "what a burning furnace gives");
    let [x0, y0, z0] = MOUTH;
    let end = x0 + LENGTH;
    let nodes = {
        let (west, east) = (
            ChunkCoord::from_block(x0, y0, z0),
            ChunkCoord::from_block(end, y0, z0),
        );
        nodes_of([west.x, west.y, west.z], [east.x, east.y, east.z])
    };
    let land = FactsCache::new(blocks, &registry);
    let dark = world_with_a_tunnel(blocks);
    let mut world = world_with_a_tunnel(blocks);
    world.set_block(end, y0, z0, lamp);

    let before = meshed(&dark, &registry, blocks, &nodes, Some(&land));
    let after = meshed(&world, &registry, blocks, &nodes, Some(&land));
    // Lit corners of the floor west and east of the border, the corners of
    // the furnace's face, and the corners that had lamp light without one.
    let (mut west, mut east, mut glowing, mut unlit) = (0usize, 0usize, 0usize, 0usize);
    for built in &before {
        let mesh = &built.geometry.as_ref().expect("stone").mesh;
        unlit += mesh.vertices.iter().filter(|v| v.block_light() > 0).count();
    }
    assert_eq!(unlit, 0, "lamp light in a world with no lamp");
    for built in &after {
        let mesh = &built.geometry.as_ref().expect("stone").mesh;
        for quad in mesh.quads() {
            let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(built, v)).collect();
            let face = quad[0].face();
            let of_the_furnace = face == Face::NegX
                && at
                    .iter()
                    .all(|p| p[0] == end && (y0..=y0 + 1).contains(&p[1]));
            for (&v, p) in quad.iter().zip(&at) {
                if of_the_furnace {
                    assert_eq!((v.block_light(), v.glows()), (13, true), "at {p:?}");
                    glowing += 1;
                    continue;
                }
                assert!(!v.glows(), "rock that glows at {p:?}");
                let on_the_floor = face == Face::PosY
                    && p[1] == y0
                    && (z0..=z0 + 1).contains(&p[2])
                    && (x0..end).contains(&p[0]);
                if on_the_floor {
                    // The nearer cell of the corner's two is at `p[0]`.
                    let want = (13 - (end - p[0])).max(0) as u32;
                    assert_eq!(v.block_light(), want, "the floor at {p:?}");
                    // And the daylight is what it is without the furnace.
                    let sky = (15 - (p[0] - x0)).max(0) as u32;
                    assert_eq!(v.sky(), sky, "the daylight at {p:?}");
                    west += usize::from(want > 0 && p[0] < 128);
                    east += usize::from(want > 0 && p[0] > 128);
                }
            }
        }
    }
    assert_eq!(glowing, 4, "the furnace's face into the tunnel");
    assert!(east >= 8, "only {east} lit corners east of the border");
    assert!(west >= 8, "only {west} lit corners west of the border");
}

/// **A pond by a lamp shows no squares** (§9.2): a corner of its surface has one
/// level of the lamp's light, whichever of the faces round it asks, also on a
/// chunk's border, and from one corner to the next it falls by a level and no
/// more. With one level a face, as its daylight has, each of its blocks was a
/// square of its own beside a bank that grows dark evenly.
#[test]
fn a_pond_by_a_lamp_is_lit_from_corner_to_corner() {
    let (_, registry, blocks) = setup();
    let named = |name: &str| registry.id_of(name).expect("a block of the game's");
    let mut world = World::with_seed(DEFAULT_SEED);
    // A room in a block of stone in the open sky, over the border at x = 112:
    // water for a floor, and the lamp on the west wall just over it.
    let (low, high) = ([105, 404, 34], [120, 407, 46]);
    for x in low[0] - 2..=high[0] + 2 {
        for y in low[1] - 2..=high[1] + 2 {
            for z in low[2] - 2..=high[2] + 2 {
                let at = [x, y, z];
                let inside = (0..3).all(|k| (low[k]..=high[k]).contains(&at[k]));
                let block = match inside {
                    true if y == low[1] => named("cubara:water"),
                    true => BlockId::AIR,
                    false => blocks.stone,
                };
                world.set_block(x, y, z, block);
            }
        }
    }
    world.set_block(low[0] - 1, low[1] + 1, 40, named("cubara:furnace_lit"));

    let land = FactsCache::new(blocks, &registry);
    let chunk = |x: i32| ChunkCoord::from_block(x, low[1], low[2]);
    let (west, east) = (chunk(low[0]), chunk(high[0]));
    let nodes = nodes_of([west.x, west.y, west.z], [east.x, east.y, east.z]);
    let mut corners: HashMap<[i32; 2], Vec<u32>> = HashMap::new();
    for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
        let water = built.water.as_ref().expect("the pond is in both");
        for &v in water.vertices.iter().filter(|v| v.face() == Face::PosY) {
            let [x, _, z] = place(&built, v);
            corners.entry([x, z]).or_default().push(v.block_light());
            assert_eq!(v.sky(), 0, "daylight in a closed room at {x}, {z}");
        }
    }
    for (at, levels) in &corners {
        assert!(
            levels.iter().all(|level| level == &levels[0]),
            "the faces round {at:?} say {levels:?} of its light"
        );
        for beside in [[at[0] + 1, at[1]], [at[0], at[1] + 1]] {
            if let Some(next) = corners.get(&beside) {
                let step = next[0].abs_diff(levels[0]);
                assert!(step <= 1, "{step} levels from {at:?} to {beside:?}");
            }
        }
    }
    // By the lamp nearly all of its 13, and a level less a block from there.
    assert_eq!(corners[&[low[0], 40]][0], 12, "by the lamp");
    let far = corners[&[high[0] + 1, high[2] + 1]][0];
    assert!(far <= 1, "{far} in the corner furthest from it");
    assert!(corners.len() > 100, "only {} corners", corners.len());
}

/// The light of the world's chunks, each solved once.
struct WorldLight<'a> {
    world: &'a World,
    registry: &'a BlockRegistry,
    blocks: TerrainBlocks,
    land: &'a FactsCache,
    room: LightRoom,
    chunks: HashMap<ChunkCoord, ChunkLight>,
    /// The top of the bare land by column, each looked for once.
    bare: HashMap<[i32; 2], i32>,
}

impl WorldLight<'_> {
    /// Whether light passes the block at `p`.
    fn open(&self, p: [i32; 3]) -> bool {
        let block = self.world.block_at(p[0], p[1], p[2], self.blocks);
        self.registry.light(block).0 != LightPass::Opaque
    }

    /// Whether the block at `p` is solid: one that has faces.
    fn solid(&self, p: [i32; 3]) -> bool {
        let block = self.world.block_at(p[0], p[1], p[2], self.blocks);
        self.registry.is_solid(block)
    }

    /// The daylight of the cell `p`, read from its own chunk's light.
    fn sky(&mut self, p: [i32; 3]) -> u32 {
        let coord = ChunkCoord::from_block(p[0], p[1], p[2]);
        let (world, land, room) = (self.world, self.land, &mut self.room);
        let light = self
            .chunks
            .entry(coord)
            .or_insert_with(|| drawn_light(world, land, coord, room));
        u32::from(light.sky.at(p.map(|c| c.rem_euclid(SIZE))))
    }

    /// The top of the bare land in a column: its highest block that is not
    /// air, looked for from its surface down (so no tree is found, and a
    /// pit's floor is), or the top of its water. Read off the blocks, not
    /// asked of the light.
    fn bare_top(&mut self, x: i32, z: i32) -> i32 {
        if let Some(&top) = self.bare.get(&[x, z]) {
            return top;
        }
        let column = self.world.column(x, z);
        let mut ground = column.surface;
        while self
            .registry
            .light(self.world.block_at(x, ground, z, self.blocks))
            .0
            == LightPass::Clear
        {
            ground -= 1;
        }
        let top = column.water_top.map_or(ground, |water| water.max(ground));
        self.bare.insert([x, z], top);
        top
    }

    /// Whether the cell `p` is over the bare land.
    fn over_the_land(&mut self, p: [i32; 3]) -> bool {
        p[1] > self.bare_top(p[0], p[2])
    }

    /// The light of a face of the chunk `of` whose front cell `p` lets none
    /// through: daylight at the top of the bare land, a level less a block
    /// under it. The land as it is, or as the level above draws it where that
    /// is lower: only over that one's ground is such a face seen. A chunk with
    /// daylight in every open cell shows daylight.
    fn covered(&mut self, of: ChunkCoord, p: [i32; 3]) -> u32 {
        let (world, land, room) = (self.world, self.land, &mut self.room);
        let own = self
            .chunks
            .entry(of)
            .or_insert_with(|| drawn_light(world, land, of, room));
        if own.sky == Channel::Uniform(15) {
            return 15;
        }
        let above = self.world.snapshot().cell_ground(p[0] & !1, p[2] & !1, 2);
        let above = above
            .water_top
            .map_or(above.top, |water| water.max(above.top));
        let top = self.bare_top(p[0], p[2]).min(above);
        (15 + (p[1] - top).min(0)).max(0) as u32
    }

    /// The four cells that touch the corner of a face whose front cell is
    /// `front`, with the cells `u` and `v` beside it.
    fn round([front, u, v]: [[i32; 3]; 3]) -> [[i32; 3]; 4] {
        let add = |a: [i32; 3], b: [i32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let (a, b) = (add(front, u), add(front, v));
        [front, a, b, add(a, v)]
    }

    /// §6.1 for the corner of a face whose front cell is `front`, with the
    /// cells `u` and `v` beside it: the front cell always, a side that light
    /// passes, the cell between them if light passes it and at least one side;
    /// their mean, a half rounded up. A front cell light does not pass counts
    /// with the light such a face of the chunk `of` is given.
    fn corner(&mut self, of: ChunkCoord, front: [i32; 3], u: [i32; 3], v: [i32; 3]) -> u32 {
        let [_, a, b, between] = Self::round([front, u, v]);
        let first = if self.open(front) {
            self.sky(front)
        } else {
            self.covered(of, front)
        };
        let mut cells = Vec::new();
        cells.extend([a, b].into_iter().filter(|&p| self.open(p)));
        if self.open(between) && !cells.is_empty() {
            cells.push(between);
        }
        let n = cells.len() as u32 + 1;
        let sum: u32 = first + cells.into_iter().map(|p| self.sky(p)).sum::<u32>();
        (2 * sum + n) / (2 * n)
    }
}

/// How many corners of `built`'s faces were held to §6.1; how many of them
/// are not in full daylight; how many are of a face whose front cell is rock;
/// and how many were held to turning into daylight, all of the cells round
/// them being over the bare land. Every one of the first is asserted.
fn held_to_the_rule(built: &BuiltNode, light: &mut WorldLight) -> [usize; 4] {
    let Some(geometry) = &built.geometry else {
        return [0; 4];
    };
    let (mut held, mut shaded, mut covered, mut daylit) = (0, 0, 0, 0);
    for quad in geometry.mesh.quads() {
        // A latent riser has no height until the morph opens it, and takes the
        // light of the cell it looks into whole.
        if quad[0].is_latent() {
            continue;
        }
        let normal = quad[0].face().normal().map(|n| n as i32);
        let axis = (0..3)
            .find(|&k| normal[k] != 0)
            .expect("a face has a normal");
        let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(built, v)).collect();
        let sum = [0, 1, 2].map(|k| at.iter().map(|p| p[k]).sum::<i32>());
        for (&v, p) in quad.iter().zip(&at) {
            // The cell of the quad at this corner, a step out of the block it
            // is a face of; and the steps away from the quad's middle.
            let (mut front, mut steps) = (*p, Vec::new());
            for k in 0..3 {
                if k == axis {
                    front[k] -= i32::from(normal[k] < 0);
                    continue;
                }
                let outward = if 4 * p[k] > sum[k] { 1 } else { -1 };
                front[k] -= i32::from(outward > 0);
                let mut step = [0; 3];
                step[k] = outward;
                steps.push(step);
            }
            // A skirt goes into the rock under a wall, and none hangs in the
            // open: a slab under a cave's roof, in the light of no cell.
            let behind: [i32; 3] = std::array::from_fn(|k| front[k] - normal[k]);
            let node = built.node;
            assert!(
                light.solid(behind),
                "{node:?}: nothing behind a face at {p:?}"
            );
            // A face on a node's border is drawn wherever the mesher is not
            // sure its neighbour covers it: where rock does, it is held to
            // the light such a face is given.
            covered += usize::from(!light.open(front));
            let want = light.corner(built.node.chunk_origin(), front, steps[0], steps[1]);
            assert_eq!(
                v.sky(),
                want,
                "{:?}: the corner at {p:?} of a {:?} face",
                built.node,
                quad[0].face()
            );
            assert!(v.parent_sky() >= v.sky(), "{:?}: {p:?}", built.node);
            held += 1;
            shaded += usize::from(want < 15);
            // Over the bare land the level above shows daylight, shade of a
            // tree or not: a corner none of whose cells is under that land
            // turns into daylight, and a swap of levels changes no light.
            let round = WorldLight::round([front, steps[0], steps[1]]);
            if round.into_iter().all(|cell| light.over_the_land(cell)) {
                assert_eq!(
                    v.parent_sky(),
                    15,
                    "{:?}: over the land at {p:?}, a {:?} face with {} of its own",
                    built.node,
                    quad[0].face(),
                    v.sky()
                );
                daylit += 1;
            }
        }
    }
    [held, shaded, covered, daylit]
}

/// A column of dry land with a tree's leaves over it, near the origin.
fn under_a_tree(world: &World, registry: &BlockRegistry, blocks: TerrainBlocks) -> (i32, i32) {
    places::rings(3, 60)
        .find(|&(x, z)| {
            let column = world.column(x, z);
            let over = world.block_at(x, column.surface + 4, z, blocks);
            column.water_top.is_none() && registry.light(over).0 == LightPass::Dim
        })
        .expect("a tree within 180 blocks of the origin")
}

/// **Every corner is the mean of the open cells that touch it** (§6.1), on
/// the game's own land: round a pit, whose walls and floor are lit from its
/// mouth, and under a tree, whose leaves dim the light and whose trunk stops
/// it. The cells are read from the world's light chunk by chunk, so a corner
/// on a node's border is held to what its neighbour holds it to: a seam
/// between two nodes is a corner that fails here.
///
/// **And over the bare land every corner turns into daylight** (§6.2, as
/// built): what the level above shows there, so the shade under a tree fades
/// out over level 0's band and a swap changes nothing.
#[test]
fn every_corner_is_the_mean_of_the_open_cells_that_touch_it() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let land = FactsCache::new(blocks, &registry);
    let (pit_x, pit_z) = places::pits(&gen, 1)[0];
    let pit = gen.column(pit_x, pit_z);
    let (tree_x, tree_z) = under_a_tree(&world, &registry, blocks);
    let tree = world.column(tree_x, tree_z).surface + 3;
    let spots = [
        ("pit", [pit_x, (pit.top + pit.surface) / 2, pit_z]),
        ("tree", [tree_x, tree, tree_z]),
    ];
    for (name, [x, y, z]) in spots {
        let c = ChunkCoord::from_block(x, y, z);
        let nodes = nodes_of([c.x - 1, c.y - 1, c.z - 1], [c.x + 1, c.y + 1, c.z + 1]);
        let mut light = WorldLight {
            world: &world,
            registry: &registry,
            blocks,
            land: &land,
            room: LightRoom::default(),
            chunks: HashMap::new(),
            bare: HashMap::new(),
        };
        let mut sums = [0; 4];
        for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
            let counts = held_to_the_rule(&built, &mut light);
            sums = std::array::from_fn(|i| sums[i] + counts[i]);
        }
        let [held, shaded, covered, daylit] = sums;
        println!(
            "{name} at {x} {y} {z}: {held} corners, {shaded} not in full daylight, \
             {covered} of faces rock covers, {daylit} that turn into daylight"
        );
        assert!(held > 2_000, "{name}: only {held} corners");
        assert!(shaded > 100, "{name}: only {shaded} corners in any shade");
        assert!(
            covered > 40,
            "{name}: only {covered} corners of covered faces"
        );
        assert!(
            daylit > 1_000,
            "{name}: only {daylit} corners over the land"
        );
    }
}

/// **A cliff is in daylight where two levels of detail meet on it** (§6.1, as built). A wall
/// on a node's border that a neighbour of its own level covers is drawn for one at another
/// level, which draws its ground lower there, and is seen over that ground: in the open air.
/// With its own level's top alone it was dark from 15 blocks under that on, a black strip
/// down the whole cliff (#357).
///
/// Held round the three caves nearest a canyon's middle that come out of a wall of 40 blocks or
/// more, at every level, on the corners that rock of the node's own level covers and a neighbour
/// at another level leaves in the open. By caves, because a chunk with daylight in every open
/// cell shows daylight there too, whatever the rule says.
#[test]
fn a_cliff_is_in_daylight_where_two_levels_meet() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let land = FactsCache::new(blocks, &registry);
    let snapshot = world.snapshot();
    let middle = places::canyon(&gen).expect("a canyon round the origin");
    let mouths: Vec<[i32; 3]> = places::mouths(&gen, middle, 400, 40)
        .map(|(mouth, _)| mouth)
        .take(3)
        .collect();
    assert_eq!(mouths.len(), 3, "caves in its wall");
    // The top a level draws over the column: a block of level 0, or its cell's.
    let top = |[x, z]: [i32; 2], level: u32| {
        let (ground, water) = if level == 0 {
            let column = snapshot.column(x, z);
            (column.top, column.water_top)
        } else {
            let w = 1 << level;
            let cell = snapshot.cell_ground(x & -w, z & -w, w);
            (cell.top, cell.water_top)
        };
        water.map_or(ground, |water| water.max(ground))
    };
    for level in 0..=3 {
        // Corners held, and those of them that their own level's top alone would leave dark.
        let (mut held, mut deep) = (0, 0);
        for &[x, _, z] in &mouths {
            for built in meshed(
                &world,
                &registry,
                blocks,
                &nodes_of_a_wall([x, z], level, &top),
                Some(&land),
            ) {
                let counts = held_to_the_open_air(&built, &world, blocks, &top);
                held += counts[0];
                deep += counts[1];
            }
        }
        println!("level {level} by {mouths:?}: {held} corners, {deep} of them deep");
        assert!(
            deep > 20,
            "level {level}: only {deep} corners that would be dark"
        );
    }
}

/// The nodes of a level that hold the wall by the column, and those beside them.
fn nodes_of_a_wall(
    [x, z]: [i32; 2],
    level: u32,
    top: &impl Fn([i32; 2], u32) -> i32,
) -> Vec<NodeKey> {
    let w = 1 << level;
    let beside = || (-1..=1).flat_map(|j| (-1..=1).map(move |i| [i, j]));
    let tops: Vec<i32> = beside()
        .map(|[i, j]| top([x + 2 * i, z + 2 * j], 0))
        .collect();
    let (low, high) = (tops.iter().min().unwrap(), tops.iter().max().unwrap());
    let rows = low.div_euclid(SIZE)..=high.div_euclid(SIZE);
    let nodes: BTreeSet<NodeKey> = beside()
        .flat_map(|[i, j]| {
            rows.clone()
                .map(move |y| [x + i * SIZE * w, y * SIZE, z + j * SIZE * w])
        })
        .map(|[x, y, z]| NodeKey::containing(ChunkCoord::from_block(x, y, z), level))
        .collect();
    nodes.into_iter().collect()
}

/// Asserts full daylight on every corner of the walls on the borders of `built` that rock of its
/// own level covers and a neighbour at another level leaves in the open. How many corners that
/// were, and how many of them their own level's top alone would leave dark: 15 blocks and more
/// under it, and not in a chunk with daylight in every open cell, which shows that there too.
fn held_to_the_open_air(
    built: &BuiltNode,
    world: &World,
    blocks: TerrainBlocks,
    top: &impl Fn([i32; 2], u32) -> i32,
) -> [usize; 2] {
    let Some(geometry) = &built.geometry else {
        return [0, 0];
    };
    let (level, origin) = (built.node.level, built.node.world_origin());
    let w = 1 << level;
    let quads = || geometry.mesh.quads().filter(|q| !q[0].is_latent());
    let has_own_light = level > 0 || quads().any(|q| q.iter().any(|v| v.sky() < 15));
    let (mut held, mut deep) = (0, 0);
    for quad in quads() {
        let normal = quad[0].face().normal().map(|n| n as i32);
        let Some(k) = [0, 2].into_iter().find(|&k| normal[k] != 0) else {
            continue;
        };
        let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(built, v)).collect();
        let border = origin[k] + if normal[k] > 0 { SIZE * w } else { 0 };
        if at.iter().any(|p| p[k] != border) {
            continue;
        }
        let sum = [0, 1, 2].map(|k| at.iter().map(|p| p[k]).sum::<i32>());
        for (&v, p) in quad.iter().zip(&at) {
            // The cell the wall looks into at this corner.
            let front: [i32; 3] = std::array::from_fn(|j| match j {
                _ if j == k => p[j] - if normal[j] < 0 { w } else { 0 },
                1 => p[1] - i32::from(4 * p[1] > sum[1]),
                _ => p[j] - if 4 * p[j] > sum[j] { w } else { 0 },
            });
            let own = top([front[0], front[2]], level);
            // The corner shows the mean of the cells in front that touch it, so a cave that opens
            // beside it counts in it.
            let is_open = |[up, along]: [i32; 2]| {
                let mut cell = front;
                cell[1] = p[1] - up;
                cell[2 - k] = p[2 - k] - along;
                !world.is_solid_at(cell[0], cell[1], cell[2], blocks)
            };
            let round = [[0, 0], [0, 1], [1, 0], [1, 1]];
            let by_a_cave = level == 0 && round.into_iter().any(is_open);
            let [x, y, z] = front;
            if y > own || by_a_cave {
                continue;
            }
            // The ground of the neighbours at the levels beside: the cell that holds this one,
            // and the half cells that touch the wall.
            let mut lowest = top([x, z], level + 1);
            if level > 0 {
                let near = front[k] + if normal[k] < 0 { w / 2 } else { 0 };
                for along in [0, w / 2] {
                    let mut half = [x + along, z + along];
                    half[k / 2] = near;
                    lowest = lowest.min(top(half, level - 1));
                }
            }
            if y > lowest {
                held += 1;
                deep += usize::from(has_own_light && own - y >= 15);
                assert_eq!(
                    (v.sky(), v.parent_sky()),
                    (15, 15),
                    "{:?}: the corner at {p:?} of a {:?} face, {} blocks under the top of its own \
                     level and {} over the ground a neighbour draws",
                    built.node,
                    quad[0].face(),
                    own - y,
                    y - lowest
                );
            }
        }
    }
    [held, deep]
}

/// The blocks that `quad` of `built` is the face of. One that has no height until
/// two levels turn into each other is the face of none.
fn behind(built: &BuiltNode, quad: &[Vertex]) -> Vec<[i32; 3]> {
    let normal = quad[0].face().normal();
    let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(built, v)).collect();
    let along = |k: usize| {
        let low = at.iter().map(|p| p[k]).min().expect("four corners");
        let high = at.iter().map(|p| p[k]).max().expect("four corners");
        match normal[k] {
            n if n > 0.0 => low - 1..low,
            n if n < 0.0 => low..low + 1,
            _ => low..high,
        }
    };
    let mut blocks = Vec::new();
    for x in along(0) {
        for y in along(1) {
            blocks.extend(along(2).map(|z| [x, y, z]));
        }
    }
    blocks
}

/// **Nothing hangs in the open under a cave's roof**: behind every face a chunk
/// draws there is a block. In a gallery whose roof goes up and down the skirt of a
/// step that lies on a chunk's border is a slab in the air, which a torch shows.
#[test]
fn behind_every_face_of_a_gallery_there_is_a_block() {
    let (_, registry, blocks) = setup();
    let world = World::over_test_land(DEFAULT_SEED).with_cracks();
    let gen = WorldGen::over_test_land(DEFAULT_SEED).with_cracks();
    let mut faces = 0;
    for end in places::gallery(&gen).expect("a gallery by the origin") {
        let [x, y, z] = end.map(|v| v.floor() as i32);
        let c = ChunkCoord::from_block(x, y, z);
        let nodes = nodes_of([c.x - 1, c.y - 1, c.z - 1], [c.x + 1, c.y + 1, c.z + 1]);
        for built in meshed(&world, &registry, blocks, &nodes, None) {
            let mesh = built.geometry.as_ref().map(|geometry| &geometry.mesh);
            for quad in mesh.into_iter().flat_map(|mesh| mesh.quads()) {
                for [x, y, z] in behind(&built, quad) {
                    let (node, face) = (built.node, quad[0].face());
                    let solid = world.is_solid_at(x, y, z, blocks);
                    assert!(solid, "{node:?}: {face:?} of nothing at {x} {y} {z}");
                    faces += 1;
                }
            }
        }
    }
    assert!(faces > 2_000, "only {faces} faces of a block");
}

/// The level whose light is nearest what is drawn `t` of the way from a
/// corner of level `from` to one of level `to`: between two corners the
/// light is a straight line, by the shader's curve (§6.2, §6.3).
fn level_between(from: u32, to: u32, t: f64) -> u32 {
    let light = |level: u32| 2f64.powf(-0.70823 * (15.0 - f64::from(level)));
    let drawn = light(from) + (light(to) - light(from)) * t;
    let off = |level: &u32| (light(*level) - drawn).abs();
    (0..=15)
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .expect("sixteen levels")
}

/// What [`a_coarse_node_is_lit_by_the_tops_of_its_cells`] held of one node:
/// corners of its tops, those of them not in full daylight, the vertices put
/// on its quads' edges, and those of them on an edge that is not in full
/// daylight from end to end.
#[derive(Default, Clone, Copy, Debug)]
struct CoarseHeld {
    corners: usize,
    dim: usize,
    put: usize,
    put_dim: usize,
}

/// One coarse node held to its light (see the test under it).
fn coarse_held(
    world: &World,
    registry: &BlockRegistry,
    blocks: TerrainBlocks,
    built: &BuiltNode,
) -> CoarseHeld {
    use cubara_world::coarse_light::{coarse_sky, CellTop};
    let mut held = CoarseHeld::default();
    let Some(geometry) = &built.geometry else {
        return held;
    };
    let snapshot = world.snapshot();
    let w = built.node.extent_chunks();
    let origin = built.node.world_origin();
    let chunk = snapshot
        .node_at(built.node, blocks)
        .expect("a node with a mesh has blocks");
    let dims = chunk.mesh_dims().map(|n| n as i32);
    // Whether light passes the cell of the node's lattice that holds the
    // block `p`, read off what the node draws; not known outside the node.
    let passes = |p: [i32; 3]| -> Option<bool> {
        let cell = [
            (p[0] - origin[0]).div_euclid(w),
            p[1] - origin[1],
            (p[2] - origin[2]).div_euclid(w),
        ];
        (0..3).all(|k| (0..dims[k]).contains(&cell[k])).then(|| {
            let block = chunk.drawn(cell[0] as usize, cell[1] as usize, cell[2] as usize);
            registry.light(block).0 != LightPass::Opaque
        })
    };
    // The daylight of the open cell whose corner block is `p`, from the tops
    // of the cells of the world there; not known where it needs a row
    // outside the node.
    let sky = |p: [i32; 3]| -> Option<u32> {
        let outside = std::cell::Cell::new(false);
        let light = coarse_sky(
            w,
            p[1],
            |[dx, dz]| CellTop::from(&snapshot.cell_ground(p[0] + dx * w, p[2] + dz * w, w)),
            |row| {
                passes([p[0], row, p[2]]).unwrap_or_else(|| {
                    outside.set(true);
                    false
                })
            },
        );
        (!outside.get()).then_some(u32::from(light))
    };

    for quad in geometry.mesh.quads() {
        if quad[0].face() != Face::PosY || quad[0].is_latent() {
            continue;
        }
        let at: Vec<[i32; 3]> = quad.iter().map(|&v| place(built, v)).collect();
        let sum = [0, 2].map(|k| at.iter().map(|p| p[k]).sum::<i32>());
        for (&v, p) in quad.iter().zip(&at) {
            // The cell of the quad at this corner, over the block the face is
            // of, and the cells beside it away from the quad's middle.
            let out = [0, 1].map(|k| if 4 * p[2 * k] > sum[k] { 1 } else { -1 });
            let front = [
                p[0] - w * i32::from(out[0] > 0),
                p[1],
                p[2] - w * i32::from(out[1] > 0),
            ];
            let a = [front[0] + w * out[0], front[1], front[2]];
            let b = [front[0], front[1], front[2] + w * out[1]];
            let between = [a[0], front[1], b[2]];
            let (Some(true), Some(first)) = (passes(front), sky(front)) else {
                continue;
            };
            let (Some(open_a), Some(open_b), Some(open_between)) =
                (passes(a), passes(b), passes(between))
            else {
                continue;
            };
            // §6.1: the front cell, a side light passes, and the cell
            // between them if light passes it and at least one side.
            let mut cells = Vec::new();
            cells.extend([(a, open_a), (b, open_b)].into_iter().filter(|c| c.1));
            if open_between && !cells.is_empty() {
                cells.push((between, true));
            }
            let lights: Option<Vec<u32>> = cells.iter().map(|&(cell, _)| sky(cell)).collect();
            let Some(lights) = lights else {
                continue;
            };
            let n = lights.len() as u32 + 1;
            let want = (2 * (first + lights.iter().sum::<u32>()) + n) / (2 * n);
            assert_eq!(
                v.sky(),
                want,
                "{:?}: the corner at {p:?} of a top",
                built.node
            );
            // A coarse level turns into nothing brighter or darker: the
            // level above is asked the same question a cell wider.
            assert_eq!(v.parent_sky(), want, "{:?}: {p:?}", built.node);
            held.corners += 1;
            held.dim += usize::from(want < 15);
        }
    }

    // What the watertight pass put on an edge has the light drawn there:
    // of the edges it lies on, one gives exactly its two levels.
    for &v in geometry.mesh.vertices.iter().filter(|v| v.is_inserted()) {
        let p = place(built, v);
        let mut drawn = Vec::new();
        for quad in geometry.mesh.quads().filter(|q| q[0].face() == v.face()) {
            for i in 0..4 {
                let (from, to) = (quad[i], quad[(i + 1) % 4]);
                let (f, t) = (place(built, from), place(built, to));
                let along: Vec<usize> = (0..3).filter(|&k| f[k] != t[k]).collect();
                let &[k] = along.as_slice() else {
                    continue;
                };
                let on_it =
                    (0..3).all(|j| j == k || f[j] == p[j]) && (p[k] - f[k]) * (p[k] - t[k]) < 0;
                if on_it {
                    let part = f64::from(p[k] - f[k]) / f64::from(t[k] - f[k]);
                    drawn.push((
                        level_between(from.sky(), to.sky(), part),
                        level_between(from.parent_sky(), to.parent_sky(), part),
                        from.sky().min(to.sky()),
                    ));
                }
            }
        }
        assert!(
            drawn
                .iter()
                .any(|d| (d.0, d.1) == (v.sky(), v.parent_sky())),
            "{:?}: the vertex put at {p:?} has {} and {}; its edges draw {drawn:?}",
            built.node,
            v.sky(),
            v.parent_sky()
        );
        held.put += 1;
        held.put_dim += usize::from(drawn.iter().any(|d| d.2 < 15));
    }
    held
}

/// **A coarse node is lit by the tops of its cells** (§6.2, §9.4), at
/// levels 1 to 3, on a shore and on a mountain of the game's own land. A
/// corner of a top face is the mean of the open cells round it (§6.1), and
/// a cell's light is asked of the tops of the world's cells where it
/// stands: all of it over its own ground, a level less for each block of
/// water over it, so a bed darkens with its depth, step by step. Read from
/// the wrong cell, a cell or a row off, the bed's steps are in the wrong
/// places and this fails.
///
/// **And a vertex the watertight pass puts on an edge has the light drawn
/// there** (§6.2): not full daylight, which on a wall in the dark is a
/// bright fan at every place the wall is split.
#[test]
fn a_coarse_node_is_lit_by_the_tops_of_its_cells() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let land = FactsCache::new(blocks, &registry);
    let spots = [
        ("shore", places::coast(&gen, 32)),
        // The highest summit: `places::mountain` finds a flank so smooth that
        // its nodes at level 1 hold two vertices put on an edge.
        ("mountain", places::peaks(&gen, 1)[0]),
    ];
    for (name, (x, z)) in spots {
        let at = ChunkCoord::from_block(x, world.column(x, z).surface, z);
        for level in 1..=3u32 {
            let mid = NodeKey::containing(at, level);
            // The shore is where light varies at a coarse level: its bed
            // under water, and the walls of its steps. On the mountain next
            // to everything is in daylight.
            let enough = |held: &CoarseHeld| {
                held.corners > 2_000
                    && held.put > 25
                    && (name != "shore" || (held.dim > 1_000 && held.put_dim > 7))
            };
            // The nine nodes round the place, and then ring by ring until
            // there is enough to hold: a vertex is put on an edge where tops
            // of two sizes meet, and on land without pits few do. Each node is
            // the one its own ground is in: on the flank of a summit that is
            // soon another row than the summit's, which holds hardly a top.
            let mut sum = CoarseHeld::default();
            let mut ring = 0;
            while ring < 4 && !enough(&sum) {
                ring += 1;
                let nodes: Vec<NodeKey> = (-ring..=ring)
                    .flat_map(|dz| (-ring..=ring).map(move |dx| (dx, dz)))
                    .filter(|&(dx, dz): &(i32, i32)| ring == 1 || dx.abs().max(dz.abs()) == ring)
                    .map(|(dx, dz)| {
                        let w = SIZE << level;
                        let [x, z] = [mid.pos[0] + dx, mid.pos[2] + dz].map(|v| v * w + w / 2);
                        let ground = world.column(x, z).surface;
                        NodeKey::containing(ChunkCoord::from_block(x, ground, z), level)
                    })
                    .collect();
                for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
                    let held = coarse_held(&world, &registry, blocks, &built);
                    sum.corners += held.corners;
                    sum.dim += held.dim;
                    sum.put += held.put;
                    sum.put_dim += held.put_dim;
                }
            }
            println!("{name} at {x} {z}, level {level}, rings {ring}: {sum:?}");
            // Still too little that far out: the test no longer looks at a
            // place where it holds anything.
            assert!(
                enough(&sum),
                "{name}, level {level}, rings {ring}: too little to hold, {sum:?}"
            );
        }
    }
}

/// **The order of the jobs changes no vertex**, nor what the cache of the
/// land's facts holds when a job starts (§10.3): the nodes round a pit meshed
/// one after another with one cache, the other way round with another, and
/// each with a cache of its own, are the same vertices.
#[test]
fn the_order_of_the_jobs_changes_no_vertex() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let (x, z) = places::pits(&gen, 1)[0];
    let pit = gen.column(x, z);
    let c = ChunkCoord::from_block(x, (pit.top + pit.surface) / 2, z);
    let nodes = nodes_of([c.x - 1, c.y - 1, c.z], [c.x + 1, c.y + 1, c.z]);
    let vertices = |built: &BuiltNode| {
        let land = built.geometry.as_ref().map(|g| g.mesh.vertices.clone());
        let water = built.water.as_ref().map(|w| w.vertices.clone());
        (built.node, land, water)
    };

    let shared = FactsCache::new(blocks, &registry);
    let forward: Vec<_> = meshed(&world, &registry, blocks, &nodes, Some(&shared))
        .iter()
        .map(vertices)
        .collect();
    let reversed: Vec<NodeKey> = nodes.iter().rev().copied().collect();
    let other = FactsCache::new(blocks, &registry);
    let mut backward: Vec<_> = meshed(&world, &registry, blocks, &reversed, Some(&other))
        .iter()
        .map(vertices)
        .collect();
    backward.reverse();
    assert!(forward == backward, "the other way round");
    // Warm, a second time; and each node cold, alone.
    let again: Vec<_> = meshed(&world, &registry, blocks, &nodes, Some(&shared))
        .iter()
        .map(vertices)
        .collect();
    assert!(forward == again, "with the cache filled");
    for (node, was) in nodes.iter().zip(&forward) {
        let alone = FactsCache::new(blocks, &registry);
        let built = meshed(&world, &registry, blocks, &[*node], Some(&alone));
        assert!(vertices(&built[0]) == *was, "{node:?} alone");
    }
}

/// **Without light every corner is in full daylight** (`--light off`), in a
/// pit as anywhere; and a node of dry land that nothing shades is, in the
/// world's light, that same mesh bit for bit -- so light costs the open land
/// not one quad and turns no diagonal (§6.3: "with all levels 15 the sum is
/// what step 1 left").
#[test]
fn without_light_and_in_the_open_a_mesh_is_the_mesh_it_was() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let land = FactsCache::new(blocks, &registry);

    let (x, z) = places::pits(&gen, 1)[0];
    let pit = gen.column(x, z);
    let c = ChunkCoord::from_block(x, (pit.top + pit.surface) / 2, z);
    let nodes = nodes_of([c.x, c.y - 1, c.z], [c.x, c.y + 1, c.z]);
    let mut corners = 0;
    for built in meshed(&world, &registry, blocks, &nodes, None) {
        let faces = built.geometry.iter().flat_map(|g| &g.mesh.vertices);
        for v in faces.chain(built.water.iter().flat_map(|w| &w.vertices)) {
            assert_eq!((v.sky(), v.parent_sky()), (15, 15), "{:?}", built.node);
            assert_eq!(v.block_light(), 0, "{:?}", built.node);
            corners += 1;
        }
    }
    assert!(corners > 500, "only {corners} corners in the pit");

    // On dry land: every node all of whose corners stand in daylight.
    let (x, z) = places::dry_land(&gen);
    let c = ChunkCoord::from_block(x, world.column(x, z).surface, z);
    let nodes = nodes_of([c.x - 2, c.y, c.z - 2], [c.x + 2, c.y, c.z + 2]);
    let lit = meshed(&world, &registry, blocks, &nodes, Some(&land));
    let unlit = meshed(&world, &registry, blocks, &nodes, None);
    let mut open = 0;
    for (lit, unlit) in lit.iter().zip(&unlit) {
        let (Some(lit), Some(unlit)) = (&lit.geometry, &unlit.geometry) else {
            continue;
        };
        let (lit, unlit) = (&lit.mesh, &unlit.mesh);
        let daylight = |v: &Vertex| (v.sky(), v.parent_sky()) == (15, 15);
        if lit.vertices.len() < 100 || !lit.vertices.iter().all(daylight) {
            continue;
        }
        assert!(lit.vertices == unlit.vertices, "the vertices");
        assert!(lit.indices == unlit.indices, "the triangles");
        open += 1;
    }
    assert!(open >= 3, "only {open} nodes of dry land in the open");
}

/// The game's giant forest over the default seed's land, and what it grows.
fn a_wood() -> (World, BlockRegistry, TerrainBlocks) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let (world, registry, _) = setup();
    let structures = StructureRegistry::load(&assets.join("structures")).expect("structures");
    let biomes = cubara_voxel::BiomeRegistry::load(&assets.join("biomes"), &registry, &structures)
        .expect("assets/biomes");
    let structures = structures.in_a_wood();
    let wood =
        cubara_world::wood::Wood::giant_forest(&registry, &biomes, &structures).expect("oaks");
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let registry = registry.with_leaf_shades("cubara:oak_leaves");
    (world.with_wood(wood), registry, blocks)
}

/// **The ground under a wood lies in its shade, the same at every level** (`docs/BIOMES.md`
/// §8.3): under a roof of leaves no block of it is brighter than [`UNDER_LEAVES`], a coarse
/// cell has the level nearest to what its columns have in the mean, and each level turns
/// into what the one above has there, so that no edge shows where one takes over from the
/// other. Which columns stand under a roof is read off the world's blocks.
#[test]
fn under_a_wood_every_level_lies_in_the_same_shade() {
    use cubara_voxel::{sky_share, MAX_LIGHT, ROOF, UNDER_LEAVES};
    use cubara_world::coarse_light::CellTop;
    let (world, registry, blocks) = a_wood();
    let land = FactsCache::new(blocks, &registry);
    let snapshot = world.snapshot();
    let leaf =
        |[x, y, z]: [i32; 3]| registry.light(world.block_at(x, y, z, blocks)).0 == LightPass::Dim;
    let mut under = HashMap::new();
    let mut under_a_roof = |x: i32, z: i32| {
        *under.entry([x, z]).or_insert_with(|| {
            let ground = world.column(x, z).surface;
            let leaves = (ground + 1..ground + 40).filter(|&y| leaf([x, y, z]));
            leaves.count() >= ROOF as usize
        })
    };
    // The level nearest to the mean light of the columns, `w` by `w` from `(x, z)` on.
    let mut mean = |x: i32, z: i32, w: i32| -> u32 {
        let columns = (0..w * w).map(|k| (x + k % w, z + k / w));
        let dim = columns.filter(|&(x, z)| under_a_roof(x, z)).count();
        let part = dim as f32 / (w * w) as f32;
        let light = 1.0 - part * (1.0 - sky_share(UNDER_LEAVES));
        let off = |level: &u8| (sky_share(*level) - light).abs();
        let nearest = (0..=15).min_by(|a, b| off(a).total_cmp(&off(b)));
        u32::from(nearest.expect("a level"))
    };
    let (x, z) = places::rings(16, 60)
        .find(|&(x, z)| snapshot.worldgen().is_wooded(x, z))
        .expect("a wood within 960 blocks of the origin");
    let at = ChunkCoord::from_block(x, world.column(x, z).surface, z);
    for level in 0..=2u32 {
        let (w, mid) = (1 << level, NodeKey::containing(at, level).pos);
        let nodes: Vec<NodeKey> = (0..27)
            .map(|k| {
                [
                    mid[0] + k % 3 - 1,
                    mid[1] + k / 9 - 1,
                    mid[2] + k / 3 % 3 - 1,
                ]
            })
            .map(|pos| NodeKey::new(level, pos))
            .collect();
        let (mut held, mut off, mut shades, mut deeper) = (0, 0, [0; 16], [0; 16]);
        for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
            let Some(geometry) = &built.geometry else {
                continue;
            };
            let tops = geometry.mesh.quads().filter(|q| q[0].face() == Face::PosY);
            for &v in tops.flatten() {
                // The four cells round the corner, all on the land's top and open.
                let [px, py, pz] = place(&built, v);
                let cells = [[-w, -w], [0, -w], [-w, 0], [0, 0]].map(|[a, b]| [px + a, pz + b]);
                let on_the_ground = cells.iter().all(|&[x, z]| {
                    let top = CellTop::from(&snapshot.cell_ground(x, z, w));
                    let open = || {
                        let block = world.block_at(x, py, z, blocks);
                        registry.light(block).0 != LightPass::Opaque
                    };
                    top.water.is_none() && top.ground + 1 == py && (level > 0 || open())
                });
                if !on_the_ground {
                    continue;
                }
                let rounded = |levels: [u32; 4]| (levels.iter().sum::<u32>() + 2) / 4;
                let above = |v: i32| v.div_euclid(2 * w) * 2 * w;
                // (A corner is the mean of four, rounded: here and there a level off.)
                let mut is = |got: u32, want: u32, what: &str| {
                    let at = format!("level {level} at {px} {py} {pz}: {what}");
                    assert!(got.abs_diff(want) <= 1, "{at}: {got} for {want}");
                    off += usize::from(got != want);
                };
                let parent = rounded(cells.map(|[x, z]| mean(above(x), above(z), 2 * w)));
                is(v.parent_sky(), parent, "what the level above has");
                let own = rounded(cells.map(|[x, z]| mean(x, z, w)));
                if level > 0 {
                    is(v.sky(), own, "its own");
                } else {
                    // (In blocks a leaf or two over the ground dim it a little too, and
                    // the middle of a large crown's shade is deeper.)
                    assert!(v.sky() <= own, "a block at {px} {py} {pz}: {}", v.sky());
                    deeper[(own - v.sky()) as usize] += 1;
                }
                held += 1;
                shades[v.sky() as usize] += 1;
            }
        }
        println!("level {level}: {held} corners, per level of light {shades:?}, deeper {deeper:?}");
        assert!(held > 100, "level {level}: {held} corners");
        assert!(
            50 * off < held,
            "level {level}: {off} of {held} corners off"
        );
        let dim: usize = shades[..MAX_LIGHT as usize].iter().sum();
        assert!(
            3 * dim > held,
            "level {level}: {dim} of {held} in the shade"
        );
        assert!(level > 0 || shades[15] + shades[14] > held / 10, "no sun");
    }
}

/// **A wood that stands up is no black wall where a node ends** (`docs/BIOMES.md` §8.3):
/// beside a level that draws its trees one by one, one sees the side of what stands on the
/// next node's cells, as light as where nothing covers it. The land under it darkens from
/// the shade under the crowns on, a level a block. **Nor does it lay soot on the ground beside
/// it**, which is no darker there than under the crowns.
#[test]
fn a_wood_that_stands_up_is_no_black_wall() {
    use cubara_voxel::{MAX_LIGHT, UNDER_LEAVES};
    use cubara_world::coarse_light::CellTop;
    let (world, registry, blocks) = a_wood();
    let land = FactsCache::new(blocks, &registry);
    let snapshot = world.snapshot();
    let (x, z) = places::rings(16, 60)
        .find(|&(x, z)| snapshot.worldgen().is_wooded(x, z))
        .expect("a wood within 960 blocks of the origin");
    let mid = NodeKey::containing(ChunkCoord::from_block(x, world.column(x, z).surface, z), 3);
    let nodes = (0..27).map(|k| [k % 3, k / 9 - 1, k / 3 % 3]);
    let nodes: Vec<NodeKey> = nodes
        .map(|by| NodeKey::new(3, [0, 1, 2].map(|k| mid.pos[k] + by[k])))
        .collect();
    let w = mid.extent_chunks();
    // Each cell's top once: 64 columns, and eight corners ask for it.
    let known = std::cell::RefCell::new(HashMap::new());
    let top_at = |x: i32, z: i32, w: i32| -> CellTop {
        let of = || CellTop::from(&snapshot.cell_ground(x, z, w));
        *known.borrow_mut().entry([x, z, w]).or_insert_with(of)
    };
    let (mut deep_in_the_wood, mut in_the_land, mut beside_it) = (0, [0; 16], 0);
    for built in meshed(&world, &registry, blocks, &nodes, Some(&land)) {
        let Some(geometry) = &built.geometry else {
            continue;
        };
        for quad in geometry.mesh.quads().filter(|q| !q[0].is_latent()) {
            let (d, out) = match quad[0].face() {
                Face::PosX => (0, 0),
                Face::NegX => (0, -w),
                Face::PosZ => (2, 0),
                Face::NegZ => (2, -w),
                Face::PosY | Face::NegY => continue,
            };
            let at = [0, 1, 2, 3].map(|k| place(&built, quad[k]));
            let low = [0, 1, 2].map(|k| at.iter().map(|p| p[k]).min().expect("four"));
            // The cell before the face at its lowest row, and at each of its corners.
            for (v, p) in quad.iter().zip(at) {
                let mut front = p;
                front[d] += out;
                let along = 2 - d;
                front[along] -= if p[along] > low[along] { w } else { 0 };
                front[1] -= i32::from(p[1] > low[1]);
                let top_of = |[x, _, z]: [i32; 3]| top_at(x, z, w);
                let top = top_of(front);
                let mut own = front;
                own[d] += if out == 0 { -w } else { w };
                let own = top_of(own);
                // A corner is the mean of the cells that touch it: the front one and these.
                let beside = [(1, 0), (0, 1), (1, 1)].map(|(a, up)| {
                    let mut cell = front;
                    cell[along] += a * if p[along] > low[along] { w } else { -w };
                    cell[1] += up * if p[1] > low[1] { 1 } else { -1 };
                    (cell[1], top_of(cell))
                });
                let at = format!("{:?}: at {front:?}, the land {}", built.node, top.land);
                // The land in the open, beside a square that stands up.
                if front[1] > top.ground && front[1] <= own.land && top.water.is_none() {
                    if beside
                        .iter()
                        .any(|(y, c)| (c.land + 1..=c.ground).contains(y))
                    {
                        assert!(v.sky() >= u32::from(UNDER_LEAVES), "{at}: {}", v.sky());
                        beside_it += 1;
                    }
                    continue;
                }
                // (Without a wood on it, or where nothing covers the face, no matter. Nor
                // where leaves stand against the land: those have a light of their own.)
                let of_leaves = front[1] > own.land && front[1] <= top.land;
                if top.ground == top.land || front[1] > top.ground || of_leaves {
                    continue;
                }
                // From the lowest top that a level it is seen from draws there: this one, the
                // one above, or the finer cells that touch the face.
                let drawn = |[x, _, z]: [i32; 3], w: i32| {
                    let [x, z] = [x, z].map(|v| v.div_euclid(w) * w);
                    let cell = top_at(x, z, w);
                    cell.water.map_or(cell.land, |water| water.max(cell.land))
                };
                let finer = [0, w / 2].map(|a| {
                    let mut cell = front;
                    cell[d] += if out == 0 { 0 } else { w / 2 };
                    cell[along] += a;
                    drawn(cell, w / 2)
                });
                let lowest = finer
                    .into_iter()
                    .chain([drawn(front, w), drawn(front, 2 * w)]);
                let deep = (lowest.min().expect("four") - front[1]).max(0);
                let want = match front[1] <= top.land {
                    true => u32::from(UNDER_LEAVES).saturating_sub(deep as u32),
                    false => u32::from(MAX_LIGHT),
                };
                // Where one beside is over its own land, at a step, its light falls on this
                // corner too.
                if beside.iter().any(|(y, c)| *y > c.land) {
                    assert!(v.sky() >= want, "{at}: {} under {want}", v.sky());
                    continue;
                }
                assert_eq!(v.sky(), want, "{at}");
                if front[1] <= top.land {
                    in_the_land[want as usize] += 1;
                } else {
                    deep_in_the_wood += usize::from(top.ground - front[1] >= 8);
                }
            }
        }
    }
    println!("{deep_in_the_wood} corners deep in a wood; in the land by light {in_the_land:?}");
    println!("{beside_it} corners of open land beside one");
    // Between levels a face of the land stands one row deep here; the rows further down are
    // `the_land_under_a_wood_darkens_a_level_a_block`'s.
    assert!(deep_in_the_wood > 100 && in_the_land[usize::from(UNDER_LEAVES)] > 0);
    assert!(beside_it > 100, "{beside_it} corners beside a wood");
}

/// **On a coarse node a wood stands from the top of its ground**, to the block, though a
/// stored row of level 3 is four blocks tall (`AnisoChunk::with_stands`): no row of the
/// ground is drawn as wood, and the wood begins on the block over it.
#[test]
fn a_coarse_wood_stands_from_the_top_of_its_ground() {
    use cubara_world::coarse_light::CellTop;
    let (world, _, blocks) = a_wood();
    let snapshot = world.snapshot();
    let oak = blocks.oak.expect("an oak");
    let (x, z) = places::rings(16, 60)
        .find(|&(x, z)| snapshot.worldgen().is_wooded(x, z))
        .expect("a wood within 960 blocks of the origin");
    let node = NodeKey::containing(ChunkCoord::from_block(x, world.column(x, z).surface, z), 3);
    let chunk = snapshot
        .tiled_for(node)
        .node_at(node, blocks)
        .expect("a chunk");
    let ([x0, y0, z0], w) = (node.world_origin(), node.extent_chunks());
    let rows = chunk.mesh_dims()[1] as i32;
    let mut within_a_stored_row = 0;
    for (i, k) in (0..16).flat_map(|k| (0..16).map(move |i| (i, k))) {
        let top = CellTop::from(&snapshot.cell_ground(x0 + i * w, z0 + k * w, w));
        let land = top.land - y0;
        if top.ground == top.land || land < 0 || land + 1 >= rows {
            continue;
        }
        let wood = |row: i32| {
            let block = chunk.drawn(i as usize, row as usize, k as usize);
            block == oak.log || block == oak.leaves
        };
        assert!(!wood(land), "cell ({i}, {k}): the ground's top is wood");
        assert!(wood(land + 1), "cell ({i}, {k}): no wood on the ground");
        within_a_stored_row += usize::from((land + 1) % 4 != 0);
    }
    assert!(within_a_stored_row > 10, "{within_a_stored_row} cells");
}

#[test]
fn probe_the_light_of_a_spruce() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let (world, registry, _) = setup();
    let structures = StructureRegistry::load(&assets.join("structures")).expect("structures");
    let biomes = cubara_voxel::BiomeRegistry::load(&assets.join("biomes"), &registry, &structures)
        .expect("assets/biomes");
    let surfaces = cubara_world::biome::Surfaces::load(&assets, &registry).expect("surfaces");
    let structures = structures.in_a_wood();
    let registry = registry.with_the_leaves_of(&structures);
    let wood = cubara_world::wood::Wood::of_the_lands(&registry, &biomes, &structures).expect("w");
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let leaf = registry.id_of("cubara:spruce_leaves").expect("leaves");
    let world = world
        .with_biomes(std::sync::Arc::new(surfaces))
        .with_wood(wood);
    let land = FactsCache::new(blocks, &registry);
    let layer_of = |n: &str| u32::from(n.contains("spruce_leaves"));
    let snapshot = world.snapshot();
    let mut classes: std::collections::BTreeMap<(&str, u32, u32), (usize, f64)> = Default::default();
    let screen = |sky: u32, open: f32| {
        let level = f64::from(cubara_voxel::sky_share(sky as u8));
        (level * f64::from(0.4 + 0.6 * open)).powf(1.0 / 2.2)
    };
    for node in nodes_of([-2686, 62, 35], [-2681, 66, 40]) {
        let built = build_node_lit(&snapshot, &registry, &layer_of, node, blocks, Some(&land));
        let Some(geometry) = &built.geometry else {
            continue;
        };
        for quad in geometry.mesh.quads().filter(|q| q[0].tex_layer() == 1) {
            let (axis, out) = match quad[0].face() {
                Face::PosX => (0, 0),
                Face::NegX => (0, -1),
                Face::PosY => (1, 0),
                Face::PosZ => (2, 0),
                Face::NegZ => (2, -1),
                Face::NegY => continue,
            };
            let at = [0, 1, 2, 3].map(|k| place(&built, quad[k]));
            let lo = [0, 1, 2].map(|k| at.iter().map(|p| p[k]).min().unwrap());
            let hi = [0, 1, 2].map(|k| at.iter().map(|p| p[k]).max().unwrap());
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for a in lo[u]..hi[u] {
                for b in lo[v]..hi[v] {
                    let mut front = [0; 3];
                    front[axis] = lo[axis] + out;
                    (front[u], front[v]) = (a, b);
                    let [x, y, z] = front;
                    let is = |dy: i32| world.block_at(x, y + dy, z, blocks) == leaf;
                    let over = is(1) || is(2);
                    let under = is(-1) || is(-2);
                    let class = match (axis, over, under) {
                        (1, true, _) => "top, leaves over",
                        (1, false, _) => "top, open",
                        (_, true, true) => "side, in a slit",
                        (_, true, false) => "side, leaves over",
                        _ => "side, no leaves over",
                    };
                    for c in quad {
                        let open = c.openness();
                        let key = (class, c.sky(), (open * 6.0).round() as u32);
                        let e = classes.entry(key).or_default();
                        e.0 += 1;
                        e.1 += screen(c.sky(), open);
                    }
                }
            }
        }
    }
    for ((class, sky, open), (n, s)) in &classes {
        println!("PROBE {class:22} sky {sky:2} open {open}/6 corners {n:6} screen {:.2}", s / *n as f64);
    }
}
