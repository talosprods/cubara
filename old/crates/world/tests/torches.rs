//! The torch in the land (`docs/LIGHT.md` §9.6): its light goes over the corner
//! where eight chunks meet and not through rock, and is gone with it; the ray
//! finds it where it is and not in the whole of its block; and the node it
//! stands in lists it, also a node that has nothing else.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use cubara_voxel::{
    BlockId, BlockRegistry, ChunkCoord, ChunkLight, Face, LightPass, Torch, TORCH_FACES,
};
use cubara_world::light::{chunk_light, chunks_lit_by_edit, edit_facts, light_at, FactsCache};
use cubara_world::light::{Light, LightRoom};
use cubara_world::mesh::{build_node_lit, BuiltNode};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, World, DEFAULT_SEED};

/// A corner of eight chunks, high over the land: every coordinate is a whole
/// number of chunks.
const CORNER: [i32; 3] = [112, 416, 48];

struct Rig {
    registry: BlockRegistry,
    blocks: TerrainBlocks,
    world: World,
    land: FactsCache,
}

impl Rig {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
        let blocks = TerrainBlocks::from_registry(&registry);
        Self {
            land: FactsCache::new(blocks, &registry),
            world: World::with_seed(DEFAULT_SEED),
            registry,
            blocks,
        }
    }

    /// A closed room in stone, round [`CORNER`]: `half` blocks each way.
    fn with_a_room(half: i32) -> Self {
        let mut rig = Self::new();
        for p in cells([-half - 1; 3], [half; 3]) {
            let inside = p.iter().all(|&d| (-half..half).contains(&d));
            let block = if inside {
                BlockId::AIR
            } else {
                rig.blocks.stone
            };
            rig.put(at(p), block);
        }
        rig
    }

    fn put(&mut self, [x, y, z]: [i32; 3], block: BlockId) {
        self.world.set_block(x, y, z, block);
    }

    /// The torch on `on` of the block that holds it.
    fn torch(&self, on: Face) -> BlockId {
        let floor = self.registry.id_of("cubara:torch").expect("a torch");
        self.registry.torch_on(floor, on).expect("a torch on it")
    }

    fn light(&self, p: [i32; 3]) -> Light {
        light_at(&self.world, &self.land, p, &mut LightRoom::default())
    }

    /// The light of every chunk within one of the eight round the corner.
    fn lights(&self) -> HashMap<ChunkCoord, ChunkLight> {
        let [x, y, z] = CORNER.map(|c| c / 16);
        let near = cells([-2; 3], [1; 3]).map(|d| ChunkCoord::new(x + d[0], y + d[1], z + d[2]));
        let light = |c| chunk_light(&self.world, &self.land, c, &mut LightRoom::default());
        near.map(|c| (c, light(c))).collect()
    }

    fn node(&self, chunk: ChunkCoord, level: u32) -> BuiltNode {
        let node = NodeKey::containing(chunk, level);
        let world = self.world.snapshot();
        let land = Some(&self.land);
        build_node_lit(&world, &self.registry, &|_| 0, node, self.blocks, land)
    }

    fn torches(&self, chunk: ChunkCoord, level: u32) -> Vec<Torch> {
        let geometry = self.node(chunk, level).geometry;
        geometry.map_or_else(Vec::new, |g| g.mesh.torches)
    }
}

/// Every cell from `low` to `high`, both counted.
fn cells(low: [i32; 3], high: [i32; 3]) -> impl Iterator<Item = [i32; 3]> {
    let [x, y, z] = [0, 1, 2].map(|k| low[k]..=high[k]);
    y.flat_map(move |y| {
        let x = x.clone();
        z.clone()
            .flat_map(move |z| x.clone().map(move |x| [x, y, z]))
    })
}

/// The block `d` from the corner.
fn at(d: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|k| CORNER[k] + d[k])
}

fn chunk_of([x, y, z]: [i32; 3]) -> ChunkCoord {
    ChunkCoord::from_block(x, y, z)
}

/// **A torch where eight chunks meet lights all eight**, a level less for each
/// block of the way: a chunk that is lit by its own lamps alone, or by those of
/// the chunks beside it and not of the ones across an edge or a corner, is dark
/// behind a line. And the floor under it, meshed chunk by chunk, has one light
/// at a corner whichever chunk's face asks, and no step from one to the next.
#[test]
fn a_torch_lights_all_eight_chunks_that_meet_by_it() {
    let mut rig = Rig::with_a_room(6);
    // On a pillar's top, so that it stands in the middle and its block is the
    // first of the last of the eight.
    for y in -6..0 {
        rig.put(at([0, y, 0]), rig.blocks.stone);
    }
    rig.put(at([0, 0, 0]), rig.torch(Face::PosY));

    let mut chunks = HashSet::new();
    for d in cells([-6; 3], [5; 3]) {
        // Straight down is behind the pillar, which light goes round.
        if d[0] == 0 && d[2] == 0 && d[1] < 0 {
            continue;
        }
        let far: i32 = d.iter().map(|v| v.abs()).sum();
        let expected = (14 - far).max(0) as u8;
        let light = rig.light(at(d));
        assert_eq!((light.block, light.sky), (expected, 0), "{d:?} from it");
        if expected > 0 {
            chunks.insert(chunk_of(at(d)));
        }
    }
    assert_eq!(chunks.len(), 8, "its light is in all eight");

    let mut corners: HashMap<[i32; 2], Vec<u32>> = HashMap::new();
    let low = chunk_of(at([-1; 3]));
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let built = rig.node(ChunkCoord::new(low.x + dx, low.y, low.z + dz), 0);
        let geometry = built.geometry.expect("the room's floor");
        for v in &geometry.mesh.vertices {
            let place = [v.x(), v.y(), v.z()].map(|v| v as i32);
            let [x, y, z] = std::array::from_fn(|k| geometry.origin[k] + place[k] - CORNER[k]);
            if v.face() == Face::PosY && y == -6 && x.abs().max(z.abs()) <= 6 {
                corners.entry([x, z]).or_default().push(v.block_light());
            }
        }
    }
    assert!(corners.len() > 100, "only {} corners", corners.len());
    for (p, levels) in &corners {
        let one = levels.iter().all(|level| level == &levels[0]);
        assert!(one, "the faces round {p:?} say {levels:?}");
        for beside in [[p[0] + 1, p[1]], [p[0], p[1] + 1]] {
            let next = corners.get(&beside).map_or(levels[0], |next| next[0]);
            let step = next.abs_diff(levels[0]);
            assert!(step <= 1, "{step} levels from {p:?} to {beside:?}");
        }
    }
}

/// **A torch that is taken away leaves no light**: every chunk is as it was
/// before there was one, and each whose light changed, both times, is among the
/// ones the edit names to be meshed anew. One not named keeps the torch's light
/// on the screen.
#[test]
fn a_torch_taken_away_leaves_no_light() {
    let mut rig = Rig::with_a_room(6);
    let spot = at([-1, -6, -1]);
    let before = rig.lights();
    let mut light = before.clone();
    for block in [rig.torch(Face::PosY), BlockId::AIR] {
        let [old, new] = [rig.world.snapshot(), {
            rig.put(spot, block);
            rig.world.snapshot()
        }]
        .map(|world| edit_facts(&world, &rig.land, spot));
        let named = chunks_lit_by_edit(old.0, new.0, spot, (old.1, new.1));
        let now = rig.lights();
        let changed: Vec<_> = now.iter().filter(|(c, l)| light[c] != **l).collect();
        assert!(changed.len() >= 8, "it changed {} chunks", changed.len());
        for (chunk, _) in changed {
            assert!(named.contains(chunk), "{chunk:?} is not made anew");
        }
        light = now;
    }
    assert_eq!(light, before, "a light with no lamp");
}

/// **A torch behind rock lights nothing**: with a wall between, one block thick,
/// the half of the room it is not in is black to the last cell; with one block
/// out of the wall it is not.
#[test]
fn a_torch_behind_rock_lights_nothing() {
    let mut rig = Rig::with_a_room(5);
    for p in cells([0, -5, -5], [0, 4, 4]) {
        rig.put(at(p), rig.blocks.stone);
    }
    // Against that wall, on its west side.
    rig.put(at([-1, 0, 0]), rig.torch(Face::NegX));
    let lit = |rig: &Rig| {
        let behind = cells([1, -5, -5], [4, 4, 4]);
        behind.filter(|&d| rig.light(at(d)).block > 0).count()
    };
    assert_eq!(rig.light(at([-2, 0, 0])).block, 13, "it burns");
    assert_eq!(lit(&rig), 0, "through a wall");
    rig.put(at([0, 0, 3]), BlockId::AIR);
    assert!(lit(&rig) > 50, "through a hole in it: {}", lit(&rig));
}

/// **One aims at a torch where it is and past it where it is not**: along a
/// passage one block wide the ray goes past a torch to the rock at the end, or
/// one would dig the torch off each time; and pointed at the torch it finds that.
#[test]
fn one_aims_past_a_torch_and_at_it() {
    let mut rig = Rig::new();
    // Along x, from the middle of its first block, with a torch on the floor and
    // against either side in turn, and rock at the end.
    for p in cells([4, -1, -1], [4, 1, 1]) {
        rig.put(at(p), rig.blocks.stone);
    }
    let eye = at([0; 3]).map(|v| v as f32 + 0.5);
    // How many blocks ahead is what it stops at.
    let ray = |rig: &Rig, dir: [f32; 3]| {
        let hit = rig.world.raycast(eye, dir, 6.0, rig.blocks);
        hit.map(|hit| hit.block[0] - CORNER[0])
    };
    for (on, ahead, at_it) in [
        (Face::PosY, [1.0, 0.0, 0.1], [2.0, -0.2, 0.0]),
        (Face::PosZ, [1.0, 0.0, 0.1], [2.0, 0.1, -0.3]),
        (Face::NegZ, [1.0, 0.0, -0.1], [2.0, 0.1, 0.3]),
    ] {
        let torch = at([2, 0, 0]);
        rig.put(torch, rig.torch(on));
        assert_eq!(ray(&rig, ahead), Some(4), "past the one on {on:?}");
        assert_eq!(ray(&rig, at_it), Some(2), "at the one on {on:?}");
        rig.put(torch, BlockId::AIR);
        assert_eq!(ray(&rig, at_it), Some(4), "where one was, on {on:?}");
    }
}

/// **The node a torch stands in lists it**, with the face it is on and the
/// daylight there, in the dark and in the open; also a chunk that has nothing
/// else in it, whose torch is against a block of the next; no coarser level
/// does, which shows no block a player put; and it is gone from the list when it
/// is dug.
#[test]
fn the_node_a_torch_stands_in_lists_it() {
    let mut rig = Rig::with_a_room(5);
    let spot = at([2, -5, 3]);
    for (on, _) in TORCH_FACES {
        rig.put(spot, rig.torch(on));
        let listed = rig.torches(chunk_of(spot), 0);
        let own = spot.map(|v| v.rem_euclid(16) as u8);
        assert_eq!(
            listed,
            [Torch {
                at: own,
                on,
                sky: 0
            }]
        );
    }
    rig.put(spot, BlockId::AIR);
    assert!(rig.torches(chunk_of(spot), 0).is_empty(), "dug");

    // Over the border from the only block for chunks around, in the open.
    let mut rig = Rig::new();
    rig.put(at([-1, 40, 0]), rig.blocks.stone);
    let spot = at([0, 40, 0]);
    let nothing = rig.node(chunk_of(spot), 0).geometry;
    assert!(nothing.is_none(), "a chunk of air");
    rig.put(spot, rig.torch(Face::PosX));
    let geometry = rig.node(chunk_of(spot), 0).geometry.expect("a torch");
    assert_eq!(geometry.mesh.indices.len(), 0, "and no faces");
    let sky: Vec<u8> = geometry.mesh.torches.iter().map(|t| t.sky).collect();
    assert_eq!(sky, [15], "under the open sky");

    // A level up, the node with the numbers of the torch's chunk lists none.
    let mut rig = Rig::new();
    let spot = [8, 8, 8];
    rig.put([8, 7, 8], rig.blocks.stone);
    rig.put(spot, rig.torch(Face::PosY));
    assert_eq!(rig.torches(chunk_of(spot), 0).len(), 1);
    assert!(rig.torches(chunk_of(spot), 1).is_empty(), "a level up");
}

/// How long `work` takes, in microseconds: half of 200 times took less.
fn half_under(mut work: impl FnMut()) -> f64 {
    let mut took: Vec<f64> = (0..200)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[took.len() / 2]
}

/// What torches cost the chunk they stand in (`docs/LIGHT.md` §9.6): its light
/// and the whole job that makes it, with 0, 1 and 200 of them, in a dark hall of
/// floors and pillars, where light has most to go round.
///
/// ```text
/// cargo test --release -p cubara-world --test torches -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement: release build"]
fn what_torches_cost_a_chunk() {
    let coord = chunk_of(at([8, 8, 8]));
    let low = coord.world_block();
    let there = |d: [i32; 3]| std::array::from_fn(|k| low[k] + d[k]);
    for torches in [0, 1, 200] {
        let mut rig = Rig::new();
        let mut floors = Vec::new();
        for d in cells([-1; 3], [16; 3]) {
            let [x, y, z] = d;
            let inside = d.iter().all(|v| (0..16).contains(v));
            let hole = (x + 2 * z) % 7 == 0;
            let pillar = x % 4 == 0 && z % 3 == 0;
            let solid = !inside || pillar || (y % 5 == 0 && !hole);
            let block = if solid {
                rig.blocks.stone
            } else {
                BlockId::AIR
            };
            rig.put(there(d), block);
            if !solid && y % 5 == 1 && !hole {
                floors.push(there(d));
            }
        }
        let every = floors.len() / torches.max(1);
        for &p in floors.iter().step_by(every).take(torches) {
            rig.put(p, rig.torch(Face::PosY));
        }
        let world = rig.world.snapshot();
        let mut room = LightRoom::default();
        let light = half_under(|| {
            std::hint::black_box(chunk_light(&world, &rig.land, coord, &mut room));
        });
        let node = NodeKey::containing(coord, 0);
        let land = Some(&rig.land);
        let make = || build_node_lit(&world, &rig.registry, &|_| 0, node, rig.blocks, land);
        let job = half_under(|| {
            std::hint::black_box(make());
        });
        let mesh = make().geometry.expect("a hall").mesh;
        assert_eq!(mesh.torches.len(), torches);
        println!(
            "{torches} torches: its light {light:.0} us, the whole job {job:.0} us; {} faces, {} bytes",
            mesh.vertices.len() / 4,
            std::mem::size_of_val(&mesh.vertices[..])
                + std::mem::size_of_val(&mesh.indices[..])
                + std::mem::size_of_val(&mesh.torches[..]),
        );
    }

    // And what is worked out anew when one is put down, wherever in its chunk.
    let (air, torch) = ((LightPass::Clear, 0), (LightPass::Clear, 14));
    let lit: Vec<usize> = cells([0; 3], [15; 3])
        .map(|d| chunks_lit_by_edit(air, torch, there(d), (0, 0)).len())
        .collect();
    println!(
        "one put down lights {:.1} chunks anew in the mean, {} at most",
        lit.iter().sum::<usize>() as f64 / lit.len() as f64,
        lit.iter().max().expect("a chunk has places"),
    );
}
