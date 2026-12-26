//! The light of the world held to the rule of `docs/LIGHT.md` §4.1 itself:
//! applied to every cell of a piece of the world, over and over, until nothing
//! changes ([`Plain`]). It takes its blocks and its tops from the finished
//! chunks, so it shares nothing with what it checks.

use std::collections::BTreeMap;
use std::path::PathBuf;

use cubara_voxel::{
    BiomeRegistry, DropRule, Faces, Interact, Material, RenderPass, Shape, StructureRegistry,
    UNDER_LEAVES,
};

use super::*;
use crate::coarse_light::CellTop;
use crate::node::NodeKey;
use crate::region::REGION_SIZE;
use crate::worldgen::{places, Oak};
use crate::World;

/// A deterministic stream of numbers (splitmix64), so what a failure names can
/// be made again from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `lo` to `hi`, without `hi`.
    fn within(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo) as u64) as i32
    }

    fn one_of<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.within(0, of.len() as i32) as usize]
    }
}

/// The blocks of these worlds: those the land is made of, as the game's are to
/// light, and lamps of every kind, which the game has none of yet.
struct Blocks {
    registry: BlockRegistry,
    terrain: TerrainBlocks,
}

/// What somebody builds with here: rock, what dims, and lamps that stand in the
/// open, are rock themselves, or dim.
const BUILT: [&str; 8] = [
    "stone",
    "stone",
    "oak_leaves",
    "water",
    "torch",
    "furnace_lit",
    "lava",
    "ember",
];

impl Blocks {
    fn new() -> Self {
        Self::whose_leaves_give(0)
    }

    /// A land with a tree in one of four chunks, whose leaves give `emits`.
    fn whose_leaves_give(emits: u8) -> Self {
        use LightPass::{Clear, Dim, Opaque};
        let material = |name: &str, light: LightPass, emits: u8| {
            let material = Material {
                name: format!("cubara:{name}"),
                solid: light == Opaque,
                faces: Faces::All(name.to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::Nothing,
                requires_tier: 0,
                hardness: None,
                tool: None,
                interact: Interact::None,
                pass: RenderPass::default(),
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: Some(light),
                emits,
            };
            (PathBuf::from(format!("{name}.ron")), material)
        };
        let registry = BlockRegistry::from_materials(vec![
            material("grass", Opaque, 0),
            material("soil", Opaque, 0),
            material("stone", Opaque, 0),
            material("oak_log", Opaque, 0),
            material("oak_leaves", Dim, emits),
            material("water", Dim, 0),
            material("torch", Clear, 14),
            material("furnace_lit", Opaque, 13),
            material("lava", Dim, 15),
            material("ember", Clear, 3),
        ])
        .expect("ten blocks");
        let id = |name: &str| registry.id_of(name).expect("one of them");
        let terrain = TerrainBlocks {
            oak: Some(Oak {
                log: id("cubara:oak_log"),
                leaves: id("cubara:oak_leaves"),
                grows_on: id("cubara:grass").into(),
                height: (4, 6),
                canopy_radius: 2,
                density: 4,
                leaf_reach: 6,
            }),
            ..TerrainBlocks::from_registry(&registry)
        };
        Self { registry, terrain }
    }

    fn id(&self, name: &str) -> BlockId {
        let name = format!("cubara:{name}");
        self.registry.id_of(&name).expect("a block of these worlds")
    }

    fn land(&self) -> FactsCache {
        FactsCache::new(self.terrain, &self.registry)
    }

    /// The finished chunk at `coord`, `None` for one of air.
    fn chunk(&self, world: &World, coord: ChunkCoord) -> Option<Chunk> {
        let node = NodeKey::new(0, [coord.x, coord.y, coord.z]);
        if world.is_certainly_sky(node, self.terrain) {
            return None;
        }
        world.chunk_at(coord, self.terrain)
    }
}

/// The top of every column of the chunk columns `lo..hi`, `[x, z]`: chunk after
/// chunk from above, the first block that is not clear. Those that have none
/// down to the block row `until` say one under it.
fn plain_tops(
    world: &World,
    blocks: &Blocks,
    lo: [i32; 2],
    hi: [i32; 2],
    until: i32,
) -> Vec<[i32; 256]> {
    let mut all = Vec::new();
    for cz in lo[1]..hi[1] {
        for cx in lo[0]..hi[0] {
            let inside = |at: i32, c: i32| at.div_euclid(SIZE) == c;
            let built = world
                .edits()
                .filter(|([x, _, z], _)| inside(*x, cx) && inside(*z, cz))
                .map(|([_, y, _], _)| y);
            let land = (0..256).map(|i| {
                // The tallest tree there can be, from beside the column too.
                world.surface_height(cx * SIZE + i % 16, cz * SIZE + i / 16) + 40
            });
            let highest = built.chain(land).max().expect("a surface");
            let mut tops = [None; 256];
            for cy in (until.div_euclid(SIZE)..=highest.div_euclid(SIZE)).rev() {
                let Some(chunk) = blocks.chunk(world, ChunkCoord::new(cx, cy, cz)) else {
                    continue;
                };
                for (i, top) in tops.iter_mut().enumerate().filter(|(_, top)| top.is_none()) {
                    *top = (0..Chunk::SIZE)
                        .rev()
                        .find(|&y| {
                            let block = chunk.get(i % 16, y, i / 16);
                            blocks.registry.light(block).0 != LightPass::Clear
                        })
                        .map(|y| cy * SIZE + y as i32)
                        .filter(|&y| y >= until);
                }
                if tops.iter().all(|top| top.is_some()) {
                    break;
                }
            }
            all.push(tops.map(|top| top.unwrap_or(until - 1)));
        }
    }
    all
}

/// The light of the chunks `lo..hi` by the rule alone. The chunks round them
/// are in it too, since light comes from there; what it says of those is wrong
/// at their far side, and nobody asks.
struct Plain {
    lo: [i32; 3],
    size: [usize; 3],
    cells: Vec<(LightPass, u8)>,
    /// Daylight, and what comes from lamps.
    light: [Vec<u8>; 2],
}

impl Plain {
    fn of(world: &World, blocks: &Blocks, lo: ChunkCoord, hi: ChunkCoord) -> Self {
        let lo = ChunkCoord::new(lo.x - 1, lo.y - 1, lo.z - 1);
        let hi = ChunkCoord::new(hi.x + 1, hi.y + 1, hi.z + 1);
        let size = [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z].map(|c| c as usize * Chunk::SIZE);
        let volume = size.iter().product();
        let mut plain = Self {
            lo: lo.world_block(),
            size,
            cells: vec![(LightPass::Clear, 0); volume],
            light: [vec![0; volume], vec![0; volume]],
        };
        for cx in lo.x..hi.x {
            for cy in lo.y..hi.y {
                for cz in lo.z..hi.z {
                    let coord = ChunkCoord::new(cx, cy, cz);
                    let Some(chunk) = blocks.chunk(world, coord) else {
                        continue;
                    };
                    let corner = coord.world_block();
                    for i in 0..Chunk::SIZE.pow(3) {
                        let [x, y, z] = [i % 16, i / 16 % 16, i / 256];
                        let at = [x, y, z].map(|c| c as i32);
                        let at = plain.index(std::array::from_fn(|i| corner[i] + at[i]));
                        plain.cells[at] = blocks.registry.light(chunk.get(x, y, z));
                    }
                }
            }
        }

        let tops = plain_tops(world, blocks, [lo.x, lo.z], [hi.x, hi.z], plain.lo[1]);
        let mut sources = [vec![0; volume], vec![0; volume]];
        for (at, &(_, emits)) in plain.cells.iter().enumerate() {
            let [x, y, z] = plain.place(at);
            let (cx, cz) = (x.div_euclid(SIZE) - lo.x, z.div_euclid(SIZE) - lo.z);
            let column = z.rem_euclid(SIZE) * SIZE + x.rem_euclid(SIZE);
            let top = tops[(cz * (hi.x - lo.x) + cx) as usize][column as usize];
            sources[0][at] = if y > top { 15 } else { 0 };
            sources[1][at] = emits;
        }
        for (light, source) in plain.light.iter_mut().zip(&sources) {
            settle(light, source, &plain.cells, size);
        }
        plain
    }

    fn index(&self, pos: [i32; 3]) -> usize {
        let [x, y, z]: [usize; 3] = std::array::from_fn(|i| (pos[i] - self.lo[i]) as usize);
        (y * self.size[2] + z) * self.size[0] + x
    }

    fn place(&self, at: usize) -> [i32; 3] {
        let [wide, _, deep] = self.size;
        let cell = [at % wide, at / wide / deep, at / wide % deep];
        std::array::from_fn(|i| self.lo[i] + cell[i] as i32)
    }
}

/// Give every cell what its line of the rule says, from the light there is, until
/// no cell changes. The outermost cells keep nothing: they are too far off to
/// be felt.
fn settle(light: &mut [u8], source: &[u8], cells: &[(LightPass, u8)], size: [usize; 3]) {
    let [wide, high, deep] = size;
    let layer = wide * deep;
    loop {
        let mut changed = false;
        for y in 1..high - 1 {
            for z in 1..deep - 1 {
                for at in (y * deep + z) * wide + 1..(y * deep + z + 1) * wide - 1 {
                    let mut line = source[at];
                    if cells[at].0 != LightPass::Opaque {
                        for beside in [
                            light[at - 1],
                            light[at + 1],
                            light[at - wide],
                            light[at + wide],
                            light[at - layer],
                            light[at + layer],
                        ] {
                            line = line.max(beside.saturating_sub(1));
                        }
                    }
                    changed |= light[at] != line;
                    light[at] = line;
                }
            }
        }
        if !changed {
            return;
        }
    }
}

/// Every chunk of `lo..hi`.
fn chunks(lo: ChunkCoord, hi: ChunkCoord) -> impl Iterator<Item = ChunkCoord> {
    (lo.x..hi.x).flat_map(move |x| {
        (lo.y..hi.y).flat_map(move |y| (lo.z..hi.z).map(move |z| ChunkCoord::new(x, y, z)))
    })
}

/// The cells of an answer.
fn shown() -> impl Iterator<Item = [i32; 3]> {
    (0..CELLS.pow(3)).map(|i| {
        let cell = [i % CELLS, i / CELLS / CELLS, i / CELLS % CELLS];
        cell.map(|c| c as i32 - 1)
    })
}

/// Hold the light of every chunk of `lo..hi` to the plain rule's, in all the
/// cells light passes through. Counts them in `levels`, by channel and level.
fn hold_to_the_rule(
    world: &World,
    blocks: &Blocks,
    land: &FactsCache,
    room: &mut LightRoom,
    [lo, hi]: [ChunkCoord; 2],
    levels: &mut [[usize; 16]; 2],
    what: &str,
) {
    let plain = Plain::of(world, blocks, lo, hi);
    for coord in chunks(lo, hi) {
        let light = chunk_light(world, land, coord, room);
        let corner = coord.world_block();
        for cell in shown() {
            let pos: [i32; 3] = std::array::from_fn(|i| corner[i] + cell[i]);
            let at = plain.index(pos);
            if plain.cells[at].0 == LightPass::Opaque {
                continue;
            }
            for (i, channel) in [&light.sky, &light.block].into_iter().enumerate() {
                let (found, rule) = (channel.at(cell), plain.light[i][at]);
                assert_eq!(
                    found, rule,
                    "{what}: light {i} at {pos:?}, shown by {coord:?}, against the rule"
                );
                levels[i][found as usize] += 1;
            }
        }
    }
}

/// Something built or dug at `at`: a block, a wall, a roof, a shaft, a tunnel or
/// a room, of air as often as not.
fn change(world: &mut World, blocks: &Blocks, rng: &mut Rng, at: [i32; 3]) {
    let size = rng.one_of(&[
        [1, 1, 1],
        [1, 1, 1],
        [30, 1, 30],
        [11, 1, 11],
        [1, 13, 1],
        [2, 20, 2],
        [14, 2, 1],
        [1, 2, 14],
        [6, 5, 1],
        [5, 3, 5],
    ]);
    let block = if rng.within(0, 2) == 0 {
        BlockId::AIR
    } else {
        blocks.id(rng.one_of(&BUILT))
    };
    for x in at[0]..at[0] + size[0] {
        for y in at[1]..at[1] + size[1] {
            for z in at[2]..at[2] + size[2] {
                world.set_block(x, y, z, block);
            }
        }
    }
}

/// Two chunks a side, high in the air where four regions of edits meet: what is
/// there is only what somebody put there.
fn in_the_air(world: &World, blocks: &Blocks) -> [ChunkCoord; 2] {
    let lo = ChunkCoord::new(-1, 4 * REGION_SIZE - 1, -1);
    let node = NodeKey::new(0, [-1, lo.y, -1]);
    assert!(
        world.is_certainly_sky(node, blocks.terrain),
        "the land reaches {lo:?}"
    );
    [lo, ChunkCoord::new(1, lo.y + 2, 1)]
}

/// Two chunks a side round the ground of `(x, z)`.
fn on_the_land(world: &World, (x, z): (i32, i32)) -> [ChunkCoord; 2] {
    let c = ChunkCoord::from_block(x, world.column(x, z).top, z);
    [c, ChunkCoord::new(c.x + 2, c.y + 2, c.z + 2)]
}

/// Ordinary ground, a shore, a pit and a steep flank of the game's own land.
fn land_places(world: &World) -> Vec<(&'static str, (i32, i32))> {
    let land = &world.worldgen;
    vec![
        ("ground", places::dry_land(land)),
        ("a shore", places::coast(land, 32)),
        ("a pit", places::pits(land, 1)[0]),
        (
            "a flank",
            places::steep_place(land, 128, 20).expect("a flank"),
        ),
    ]
}

/// The point of it all: whatever is dug and built, and in whatever order the
/// light is asked for, it is what the rule says of the blocks as they are now.
/// In the air, where four chunks and four regions of edits meet and every block
/// is somebody's, and on the land, with its caves, trees and water.
#[test]
fn light_is_the_rule_whatever_is_dug_and_built() {
    let blocks = Blocks::new();
    let mut room = LightRoom::default();
    let mut levels = [[0; 16]; 2];
    let world = World::new();
    let mut sites = vec![("the air", in_the_air(&world, &blocks)); 6];
    for (name, at) in land_places(&world) {
        sites.extend([(name, on_the_land(&world, at)); 2]);
    }
    for (seed, (name, [lo, hi])) in sites.into_iter().enumerate() {
        let mut rng = Rng(seed as u64);
        let mut world = world.clone();
        let land = blocks.land();
        let (from, to) = (lo.world_block(), hi.world_block());
        for round in 0..4 {
            for _ in 0..[0, 3, 12, 30][round] {
                let at = std::array::from_fn(|i| rng.within(from[i] - 12, to[i] + 12));
                change(&mut world, &blocks, &mut rng, at);
            }
            hold_to_the_rule(
                &world,
                &blocks,
                &land,
                &mut room,
                [lo, hi],
                &mut levels,
                &format!("{name}, seed {seed}, round {round}"),
            );
        }
    }
    // A test of dark cells only, or of lit ones only, would show nothing.
    assert!(
        levels.iter().flatten().all(|&cells| cells > 100),
        "levels that hardly came by: {levels:?}"
    );
}

/// What needs no solve gets none, and is right to the block: a chunk just over a
/// lake, one just deeper under it than daylight goes, one as far from a roof's
/// edge, and a lamp as far off as its light is seen.
#[test]
fn what_is_skipped_is_decided_to_the_block() {
    let blocks = Blocks::new();
    let base = World::new();
    let land = blocks.land();
    let [chunk, _] = in_the_air(&base, &blocks);
    let area = [
        chunk,
        ChunkCoord::new(chunk.x + 1, chunk.y + 1, chunk.z + 1),
    ];
    let [x, y, z] = chunk.world_block();
    let hold = |what: &str, solved: bool, fill: &dyn Fn(&mut World)| {
        let mut world = base.clone();
        fill(&mut world);
        let (mut room, mut levels) = (LightRoom::default(), [[0; 16]; 2]);
        let room = &mut room;
        hold_to_the_rule(&world, &blocks, &land, room, area, &mut levels, what);
        // The box is only filled for the solver.
        assert_eq!(room.input != LightInput::new(), solved, "{what}: solved");
    };
    let layer = |world: &mut World, wide: std::ops::Range<i32>, at: i32, block: &str| {
        for dx in wide {
            for dz in -32..48 {
                world.set_block(x + dx, y + at, z + dz, blocks.id(block));
            }
        }
    };
    for surface in [-3, -2, -1, 0, 16, 17, 28, 29, 30, 31] {
        let what = format!("water at {surface}");
        hold(&what, (-1..=29).contains(&surface), &|world| {
            layer(world, -32..48, surface, "water");
        });
    }
    for edge in [16, 17, 18, 29, 30, 31, 32] {
        hold(&format!("a roof up to {edge}"), edge <= 30, &|world| {
            layer(world, -32..edge, 40, "stone");
        });
    }
    for (name, level) in [("lava", 15), ("torch", 14), ("ember", 3)] {
        for far in level - 1..=level + 1 {
            // From the last cells that are shown, along two axes.
            let at = [x + 16 + far / 2, y + 16 + far - far / 2, z + 3];
            hold(&format!("{name}, {far} off"), far < level, &|world| {
                world.set_block(at[0], at[1], at[2], blocks.id(name));
            });
        }
    }
}

/// A pit deeper than a column is looked down in is lit to its floor.
#[test]
fn a_pit_deeper_than_the_search_has_its_floor() {
    let column = World::new().column(0, 0);
    let pit = |depth: i32, floor: i32| {
        let column = Column {
            surface: 100,
            top: 100 - depth,
            ..column
        };
        ground_top(&column, |y| y <= floor)
    };
    assert_eq!(pit(0, 100), 100, "no pit");
    assert_eq!(pit(30, 70), 70, "a pit with its floor found");
    assert_eq!(pit(256, -156), -156, "the last row looked at is the floor");
    assert_eq!(pit(256, -300), -300, "a pit of 400");
}

/// A block of the land that gives light does so, and is no lamp any more where
/// somebody dug it out: here the leaves of the trees.
#[test]
fn a_lamp_the_land_has_gives_light() {
    let blocks = Blocks::whose_leaves_give(9);
    let world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let mut levels = [[0; 16]; 2];
    let (x, z) = places::dry_land(&world.worldgen);
    let (cx, cz) = (0..400)
        .map(|i| (x.div_euclid(SIZE) + i % 20, z.div_euclid(SIZE) + i / 20))
        .find(|&(cx, cz)| world.worldgen.tree_site(cx, cz, blocks.terrain).is_some())
        .expect("a tree within 20 chunks");
    let tree = world.worldgen.tree_site(cx, cz, blocks.terrain).unwrap();
    let lo = ChunkCoord::from_block(tree.x, tree.base, tree.z);
    let area = [lo, ChunkCoord::new(lo.x + 1, lo.y + 2, lo.z + 1)];
    hold_to_the_rule(
        &world,
        &blocks,
        &land,
        &mut room,
        area,
        &mut levels,
        "a tree",
    );
    assert!(levels[1][9] > 20, "no leaves: {levels:?}");

    let mut world = world;
    for i in 0..5 * 12 * 5 {
        let [x, y, z] = [
            tree.x - 2 + i % 5,
            tree.base + i / 25,
            tree.z - 2 + i / 5 % 5,
        ];
        world.set_block(x, y, z, BlockId::AIR);
    }
    let mut levels = [[0; 16]; 2];
    hold_to_the_rule(
        &world,
        &blocks,
        &land,
        &mut room,
        area,
        &mut levels,
        "no tree",
    );
}

/// Where daylight falls to is the highest block that is not clear: over the
/// land as it is -- its pits, its water and its trees -- and as it has been
/// built on and dug away, down to the bottom of a shaft that goes on through
/// every cave it meets.
#[test]
fn tops_are_the_highest_blocks_that_are_not_clear() {
    let blocks = Blocks::new();
    let world = World::new();
    for (seed, (name, (x, z))) in land_places(&world).into_iter().enumerate() {
        let mut world = world.clone();
        let mut rng = Rng(100 + seed as u64);
        let land = blocks.land();
        let ground = world.column(x, z).top;
        let lo = [x.div_euclid(SIZE), z.div_euclid(SIZE)];
        let hi = lo.map(|c| c + 2);
        for round in 0..4 {
            for _ in 0..[0, 2, 10, 40][round] {
                let at = [
                    rng.within(lo[0] * SIZE - 3, hi[0] * SIZE),
                    ground + rng.within(-60, 40),
                    rng.within(lo[1] * SIZE - 3, hi[1] * SIZE),
                ];
                change(&mut world, &blocks, &mut rng, at);
            }
            // A shaft from over the ground to a depth, and what somebody left
            // standing in it.
            let (sx, sz) = (
                rng.within(lo[0] * SIZE, hi[0] * SIZE),
                rng.within(lo[1] * SIZE, hi[1] * SIZE),
            );
            for y in ground - 40 * round as i32..ground + 60 {
                if round > 0 {
                    world.set_block(sx, y, sz, BlockId::AIR);
                }
            }
            if round == 2 {
                world.set_block(sx, ground - 30, sz, blocks.id("water"));
            }

            let tops = plain_tops(&world, &blocks, lo, hi, ground - 400);
            for (i, tops) in tops.iter().enumerate() {
                let column = [lo[0] + i as i32 % 2, lo[1] + i as i32 / 2];
                let found = sky_tops(&world, &land, column);
                for (at, &top) in tops.iter().enumerate() {
                    let (lx, lz) = (at % 16, at / 16);
                    let (x, z) = (column[0] * SIZE + lx as i32, column[1] * SIZE + lz as i32);
                    assert_eq!(
                        found.at(lx, lz),
                        top,
                        "{name}, round {round}: the top of ({x}, {z})"
                    );
                    if at % 37 == 0 || (x, z) == (sx, sz) {
                        assert_eq!(sky_top(&world, &land, x, z), top, "({x}, {z}) alone");
                    }
                }
            }
        }
    }
}

/// The light after a thousand things built and dug one after the other is that
/// of a world that was told how it ended, and nothing of how it came to be.
#[test]
fn light_forgets_history() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let area = in_the_air(&world, &blocks);
    let (from, to) = (area[0].world_block(), area[1].world_block());
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let mut rng = Rng(7);
    for i in 0..1000 {
        let at: [i32; 3] = std::array::from_fn(|i| rng.within(from[i], to[i]));
        let block = match rng.within(0, 5) {
            0 | 1 => BlockId::AIR,
            _ => blocks.id(rng.one_of(&BUILT)),
        };
        world.set_block(at[0], at[1], at[2], block);
        // Asked for on the way, as somebody who looks on would.
        if i % 10 == 0 {
            let coord = ChunkCoord::from_block(at[0], at[1], at[2]);
            chunk_light(&world, &land, coord, &mut room);
        }
    }
    let mut told = World::new();
    let ended: Vec<_> = world.edits().collect();
    for &([x, y, z], block) in ended.iter().rev() {
        if block != BlockId::AIR {
            told.set_block(x, y, z, block);
        }
    }
    assert!(told.edit_count() > 400 && told.edit_count() < world.edit_count());
    let fresh = blocks.land();
    for coord in chunks(area[0], area[1]) {
        assert_eq!(
            chunk_light(&world, &land, coord, &mut room),
            chunk_light(&told, &fresh, coord, &mut LightRoom::default()),
            "{coord:?}"
        );
    }
}

/// What the cache holds changes no light: not when it is new, not when it was
/// filled before somebody dug, not when it is too small for one chunk's
/// neighbours, and not when eight threads fill it at once.
#[test]
fn a_cold_and_a_warm_cache_give_one_light() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let [lo, hi] = on_the_land(&world, places::pits(&world.worldgen, 1)[0]);
    let all: Vec<_> = chunks(lo, hi).collect();
    let lights = |world: &World, land: &FactsCache| -> Vec<ChunkLight> {
        let mut room = LightRoom::default();
        all.iter()
            .map(|&coord| chunk_light(world, land, coord, &mut room))
            .collect()
    };
    let warm = blocks.land();
    let before = lights(&world, &warm);
    let mut rng = Rng(3);
    let (from, to) = (lo.world_block(), hi.world_block());
    for _ in 0..30 {
        let at = std::array::from_fn(|i| rng.within(from[i], to[i]));
        change(&mut world, &blocks, &mut rng, at);
    }
    let cold = lights(&world, &blocks.land());
    assert_ne!(before, cold, "nothing that was done changed any light");
    assert_eq!(
        lights(&world, &warm),
        cold,
        "a cache filled before the edits"
    );
    let small = FactsCache::keeping(blocks.terrain, &blocks.registry, 4, 2);
    assert_eq!(
        lights(&world, &small),
        cold,
        "a cache that keeps next to nothing"
    );

    let shared = blocks.land();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (all, world, shared, cold) = (&all, &world, &shared, &cold);
            scope.spawn(move || {
                let mut room = LightRoom::default();
                for i in 0..all.len() {
                    let i = (i * 3 + thread) % all.len();
                    let light = chunk_light(world, shared, all[i], &mut room);
                    assert_eq!(light, cold[i], "thread {thread}, {:?}", all[i]);
                }
            });
        }
    });
}

/// A roof 500 blocks up shades the ground under it, and light comes in from the
/// sides, a level a block. A hole in it lights what is right under the hole.
#[test]
fn a_roof_far_above_shades_and_a_hole_in_it_lights() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let (x, z) = places::dry_land(&world.worldgen);
    let top = sky_top(&world, &land, x, z);
    // Over every tree of the row that is looked at.
    let over = (-21..=21).map(|dx| sky_top(&world, &land, x + dx, z));
    let y = over.max().expect("a row") + 1;
    let mut sky = |world: &World, dx| light_at(world, &land, [x + dx, y, z], &mut room).sky;
    assert_eq!(sky(&world, 0), 15, "the open sky");
    for dz in -20..=20 {
        for dx in -20..=20 {
            world.set_block(x + dx, y + 500, z + dz, blocks.id("stone"));
        }
    }
    assert_eq!(sky_top(&world, &land, x, z), y + 500);
    assert_eq!(sky(&world, 0), 0, "21 blocks from the edge");
    assert_eq!(sky(&world, 21), 15, "beside it");
    assert_eq!(sky(&world, 20), 14, "a block in");
    assert_eq!(sky(&world, 11), 5, "ten blocks in");
    world.set_block(x, y + 500, z, BlockId::AIR);
    assert_eq!(sky_top(&world, &land, x, z), top, "as if there was no roof");
    assert_eq!(sky(&world, 0), 15, "under the hole");
    assert_eq!(sky(&world, 3), 12, "three blocks beside it");
}

/// Saved and loaded, daylight falls to where it did: what a file keeps of a
/// chunk says as much of its columns as the edits did.
#[test]
fn tops_after_loading_are_the_tops_before() {
    let blocks = Blocks::new();
    let untouched = World::new();
    let mut world = untouched.clone();
    let (x, z) = places::dry_land(&world.worldgen);
    let ground = world.column(x, z).top;
    let mut rng = Rng(11);
    for _ in 0..40 {
        let at = [
            x + rng.within(-20, 20),
            ground + rng.within(-40, 60),
            z + rng.within(-20, 20),
        ];
        change(&mut world, &blocks, &mut rng, at);
    }
    let mut loaded = untouched.clone();
    for coord in world.dirty_chunks() {
        let saved = world.edited_chunk_at(coord, blocks.terrain);
        loaded.load_chunk_edits(coord, &saved, blocks.terrain);
    }
    let land = blocks.land();
    let mut moved = 0;
    let columns: BTreeSet<_> = world.dirty_chunks().iter().map(|c| [c.x, c.z]).collect();
    for column in columns {
        let tops = sky_tops(&world, &land, column);
        assert_eq!(sky_tops(&loaded, &land, column), tops, "{column:?}");
        moved += usize::from(sky_tops(&untouched, &land, column) != tops);
    }
    assert!(moved > 4, "only {moved} chunk columns with another top");
}

/// Put `block` at `pos`, and hold what [`chunks_lit_by_edit`] names to the light
/// before and after of every chunk light could come to from there. Says which
/// changed, and which it named.
fn edit_and_hold(
    world: &mut World,
    blocks: &Blocks,
    land: &FactsCache,
    room: &mut LightRoom,
    pos: [i32; 3],
    block: BlockId,
) -> (Vec<ChunkCoord>, Vec<ChunkCoord>) {
    let [x, y, z] = pos;
    let class = |world: &World| {
        blocks
            .registry
            .light(world.block_at(x, y, z, blocks.terrain))
    };
    let mut after = world.clone();
    after.set_block(x, y, z, block);
    let tops = (sky_top(world, land, x, z), sky_top(&after, land, x, z));
    let named = chunks_lit_by_edit(class(world), class(&after), pos, tops);

    // From the block, or from the column between the two tops, light goes a
    // chunk far and no further.
    let own = ChunkCoord::from_block(x, y, z);
    let low = tops.0.min(tops.1).min(y).div_euclid(SIZE) - 1;
    let high = tops.0.max(tops.1).max(y).div_euclid(SIZE) + 1;
    let lo = ChunkCoord::new(own.x - 1, low, own.z - 1);
    let hi = ChunkCoord::new(own.x + 2, high + 1, own.z + 2);
    let changed: Vec<ChunkCoord> = chunks(lo, hi)
        .filter(|&coord| {
            chunk_light(world, land, coord, room) != chunk_light(&after, land, coord, room)
        })
        .collect();
    for coord in &changed {
        assert!(
            named.contains(coord),
            "{block:?} at {pos:?}, tops {tops:?}: the light of {coord:?} changed, and only \
             {named:?} were named"
        );
    }
    assert!(
        named.windows(2).all(|two| two[0] < two[1]),
        "out of order, or twice: {named:?}"
    );
    *world = after;
    (changed, named)
}

/// A floor of stone under and round the chunks `lo..hi` of the air, so that
/// daylight ends there and not at the land far below.
fn with_a_floor(world: &mut World, blocks: &Blocks, [lo, hi]: [ChunkCoord; 2]) {
    let (from, to) = (lo.world_block(), hi.world_block());
    for x in from[0] - 16..to[0] + 16 {
        for z in from[2] - 16..to[2] + 16 {
            world.set_block(x, from[1] - 1, z, blocks.id("stone"));
        }
    }
}

/// Thirty edits at random places of `area`, each held to the light. Says how
/// many chunks changed beside the edits' own.
fn edits_and_hold(world: &mut World, blocks: &Blocks, area: [ChunkCoord; 2], seed: u64) -> usize {
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let mut rng = Rng(seed);
    let (from, to) = (area[0].world_block(), area[1].world_block());
    for _ in 0..12 {
        let at = std::array::from_fn(|i| rng.within(from[i] - [8, 0, 8][i], to[i]));
        change(world, blocks, &mut rng, at);
    }
    let mut beside = 0;
    for _ in 0..30 {
        let [x, mut y, z] = std::array::from_fn(|i| rng.within(from[i], to[i]));
        // As often as not at the top of a column, where an edit moves it.
        if rng.within(0, 2) == 0 {
            y = sky_top(world, &land, x, z).clamp(from[1], to[1]);
        }
        let block = match rng.within(0, 5) {
            0 | 1 => BlockId::AIR,
            _ => blocks.id(rng.one_of(&BUILT)),
        };
        let (changed, _) = edit_and_hold(world, blocks, &land, &mut room, [x, y, z], block);
        let own = ChunkCoord::from_block(x, y, z);
        beside += changed.iter().filter(|&&coord| coord != own).count();
    }
    beside
}

/// Every chunk whose light an edit changes is named: among random walls and
/// lamps in the air.
#[test]
fn an_edit_names_every_chunk_whose_light_changed() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let area = in_the_air(&world, &blocks);
    with_a_floor(&mut world, &blocks, area);
    let beside = edits_and_hold(&mut world, &blocks, area, 21);
    assert!(beside > 30, "only {beside} chunks beside the edits'");
}

/// The same on the land, over a pit and the caves under it.
#[test]
fn an_edit_of_the_land_names_every_chunk_whose_light_changed() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let area = on_the_land(&world, places::pits(&world.worldgen, 1)[0]);
    let beside = edits_and_hold(&mut world, &blocks, area, 22);
    // 8 on the first pit of the land of world version 9 (more than 10 on the
    // pit of the land before it): a count that shows the edits reach beyond
    // their own chunk, not a measure.
    assert!(beside > 5, "only {beside} chunks beside the edits'");
}

/// Down a whole column too: a lid over a lake twenty deep is opened, and the
/// chunks under the water's surface light up with it.
#[test]
fn a_hole_over_a_lake_names_the_chunks_under_its_water() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let [lo, _] = in_the_air(&world, &blocks);
    let [x, y, z] = lo.world_block();
    for (dx, dz) in (0..20).flat_map(|dx| (0..20).map(move |dz| (dx, dz))) {
        let wall = dx == 0 || dz == 0 || dx == 19 || dz == 19;
        for dy in 0..60 {
            let block = match dy {
                0 | 59 => "stone",
                _ if wall => "stone",
                1..=20 => "water",
                _ => continue,
            };
            world.set_block(x + dx, y + dy, z + dz, blocks.id(block));
        }
    }
    let lid = [x + 9, y + 59, z + 9];
    let (changed, named) = edit_and_hold(&mut world, &blocks, &land, &mut room, lid, BlockId::AIR);
    let rows = |of: &[ChunkCoord]| of.iter().map(|c| c.y).collect::<BTreeSet<_>>();
    let surface = (y + 20).div_euclid(SIZE);
    let lit = rows(&changed);
    assert!(
        lit.contains(&(surface - 1)) && lit.contains(&lid[1].div_euclid(SIZE)),
        "the light of rows {lit:?} changed, the water's surface is in {surface}"
    );
    assert!(named.len() <= 7 * rows(&named).len(), "{named:?}");
}

/// The size of what an edit asks for (`docs/LIGHT.md` §5.5): 15 of the 27 chunks
/// at most, wherever in its chunk a block is, 7 a layer along a column, and none
/// where light passes as it did.
#[test]
fn an_edit_names_no_more_than_its_light_can_reach() {
    let air = (LightPass::Clear, 0);
    let water = (LightPass::Dim, 0);
    let stone = (LightPass::Opaque, 0);
    let torch = (LightPass::Clear, 14);
    let mut most = (0, 0);
    for i in 0..SIZE.pow(3) {
        let pos = [i % 16 - 32, i / 16 % 16 + 48, i / 256];
        for (old, new) in [(stone, air), (air, stone), (air, torch), (torch, air)] {
            let named = chunks_lit_by_edit(old, new, pos, (0, 0));
            assert!(named.contains(&ChunkCoord::from_block(pos[0], pos[1], pos[2])));
            most.0 = most.0.max(named.len());
        }
        let named = chunks_lit_by_edit(air, water, pos, (pos[1], pos[1] - 100));
        for y in pos[1] / SIZE - 8..=pos[1] / SIZE + 1 {
            most.1 = most.1.max(named.iter().filter(|c| c.y == y).count());
        }
        for same in [(air, water), (stone, stone), (torch, (LightPass::Dim, 14))] {
            assert!(chunks_lit_by_edit(same.0, same.1, pos, (90, 90)).is_empty());
        }
    }
    assert_eq!(most, (15, 7), "at most in all, and in a layer of a column");
}

/// **A batch of edits names every chunk whose light changed** (§5.5), noted
/// and made one after another as the game applies a server's batch: random
/// walls, leaves, water and lamps in the air, forty at a time, and every
/// chunk whose light is another after the batch than before it is named. And
/// it works a chunk column's tops out twice at most, however many of its
/// blocks changed.
#[test]
fn a_batch_of_edits_names_every_chunk_whose_light_changed() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let area = in_the_air(&world, &blocks);
    with_a_floor(&mut world, &blocks, area);
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let mut rng = Rng(0x0BA7_C4ED);
    let (from, to) = (area[0].world_block(), area[1].world_block());
    let (mut changed, mut asked) = (0, 0);
    for _ in 0..8 {
        let before = world.clone();
        let walks = land.edit_walks();
        let mut relit = EditLight::default();
        let mut columns = BTreeSet::new();
        for _ in 0..40 {
            let [x, y, z] = std::array::from_fn(|i| rng.within(from[i], to[i]));
            let block = match rng.within(0, 5) {
                0 | 1 => BlockId::AIR,
                _ => blocks.id(rng.one_of(&BUILT)),
            };
            relit.note(&world, &land, [x, y, z], block);
            world.set_block(x, y, z, block);
            columns.insert([x, z].map(|c| c.div_euclid(SIZE)));
        }
        let named = relit.chunks(&world, &land);
        let walked = land.edit_walks() - walks;
        assert!(
            walked <= 2 * columns.len() as u64,
            "{walked} times the tops of {} chunk columns",
            columns.len()
        );
        asked += walked;
        assert!(
            named.windows(2).all(|two| two[0] < two[1]),
            "out of order, or twice: {named:?}"
        );
        // Light goes a chunk far from where it changed and no further.
        let lo = ChunkCoord::new(area[0].x - 1, area[0].y - 2, area[0].z - 1);
        let hi = ChunkCoord::new(area[1].x + 1, area[1].y + 2, area[1].z + 1);
        for coord in chunks(lo, hi) {
            let was = chunk_light(&before, &land, coord, &mut room);
            if was != chunk_light(&world, &land, coord, &mut room) {
                assert!(
                    named.contains(&coord),
                    "the light of {coord:?} changed, and only {named:?} were named"
                );
                changed += 1;
            }
        }
    }
    assert!(changed > 40, "only {changed} chunks changed their light");
    assert!(asked > 0, "no top was asked for, so nothing held the count");
}

/// **A batch asks where daylight falls to once before and once after, and
/// not at all for what stays** (§5.5). A server sends a chunk a layer at a
/// time: a layer put into the air asks its chunk column's tops twice, not
/// twice a block. The same layer sent again, which changes nothing, asks
/// none and names no chunk; nor does air for air. A lamp of rock for a stone
/// moves no top and asks none, and is named all the same; a layer broken out
/// again asks twice.
#[test]
fn a_batch_asks_for_tops_once_before_and_once_after() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let land = blocks.land();
    let [lo, _] = in_the_air(&world, &blocks);
    let [x, y, z] = lo.world_block();
    // A batch of `cells` blocks of the layer at `y`, all made `block`: the
    // chunks it names, and how often it asked for a column's tops.
    let mut batch = |y: i32, cells: i32, block: BlockId| {
        let walks = land.edit_walks();
        let mut relit = EditLight::default();
        for n in 0..cells {
            let pos = [x + n % 16, y, z + n / 16];
            relit.note(&world, &land, pos, block);
            world.set_block(pos[0], pos[1], pos[2], block);
        }
        let named = relit.chunks(&world, &land);
        (named.len(), land.edit_walks() - walks)
    };
    let (stone, lamp) = (blocks.id("stone"), blocks.id("furnace_lit"));

    let (named, walks) = batch(y + 4, 256, stone);
    assert_eq!(walks, 2, "a layer into the air: once before, once after");
    assert!(named > 0, "a layer in the air shades what is under it");
    assert_eq!(batch(y + 4, 256, stone), (0, 0), "the same layer again");
    assert_eq!(batch(y + 9, 256, BlockId::AIR), (0, 0), "air for air");

    let (named, walks) = batch(y + 4, 1, lamp);
    assert_eq!(walks, 0, "a lamp of rock for a stone moves no top");
    assert!(named > 0, "and its light is named");

    let (named, walks) = batch(y + 4, 256, BlockId::AIR);
    assert_eq!(walks, 2, "the layer broken out again");
    assert!(named > 0);
}

/// The game's own blocks: water that flows in under a roof, where no sky is, and
/// a cobble laid for a stone change no light and name no chunk.
#[test]
fn water_under_a_roof_and_stone_for_cobble_relight_nothing() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
    let blocks = Blocks {
        terrain: TerrainBlocks::from_registry(&registry),
        registry,
    };
    let mut world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let [lo, _] = in_the_air(&world, &blocks);
    let [x, y, z] = lo.world_block();
    // A floor, and a roof over most of it.
    for (dx, dz) in (0..16).flat_map(|dx| (0..16).map(move |dz| (dx, dz))) {
        world.set_block(x + dx, y, z + dz, blocks.id("stone"));
        if dx < 12 {
            world.set_block(x + dx, y + 8, z + dz, blocks.id("stone"));
        }
    }
    for (pos, block) in [
        ([x + 5, y + 1, z + 5], "water"),
        ([x + 6, y + 1, z + 5], "water"),
        ([x + 5, y, z + 5], "cobble"),
        ([x + 5, y + 8, z + 5], "cobble"),
    ] {
        let id = blocks.id(block);
        let (changed, named) = edit_and_hold(&mut world, &blocks, &land, &mut room, pos, id);
        assert!(changed.is_empty() && named.is_empty(), "{block}: {named:?}");
    }
    // The same water beside the roof, under the sky, moves its column's top.
    let open = [x + 14, y + 1, z + 5];
    let water = blocks.id("water");
    let (changed, _) = edit_and_hold(&mut world, &blocks, &land, &mut room, open, water);
    assert!(
        !changed.is_empty(),
        "water under the open sky ends its fall"
    );
}

/// One cell's light is what its chunk shows of it; a lamp of rock has the light
/// it gives and no other; and a rule reads the brighter of the two, once the
/// night has taken its share of the sky's.
#[test]
fn a_rule_reads_the_light_of_one_cell() {
    let blocks = Blocks::new();
    let mut world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    let [lo, _] = in_the_air(&world, &blocks);
    let [x, y, z] = lo.world_block();
    world.set_block(x + 2, y + 2, z + 2, blocks.id("furnace_lit"));
    world.set_block(x + 9, y + 2, z + 2, blocks.id("water"));
    let mut at = |pos| light_at(&world, &land, pos, &mut room);
    let light = |sky, block| Light { sky, block };
    assert_eq!(at([x + 2, y + 2, z + 2]), light(0, 13), "the furnace");
    assert_eq!(at([x + 3, y + 2, z + 2]), light(15, 12), "beside it");
    assert_eq!(at([x - 2, y + 2, z + 2]), light(15, 9), "over a border");
    assert_eq!(at([x + 9, y + 2, z + 2]), light(14, 6), "in the water");
    let stone = world.column(x, z).top;
    assert_eq!(at([x, stone, z]), light(0, 0), "in the ground");

    assert_eq!(light(15, 12).level(0), 15);
    assert_eq!(light(15, 12).level(11), 12);
    assert_eq!(light(15, 3).level(11), 4, "the open sky at midnight");
    assert_eq!(light(4, 0).level(11), 0);
}

/// Water takes as much light from afar as from near: what a coarse cell says of
/// a row of its water, and of its bed, is what the solver made of as deep a cell
/// at level 0.
#[test]
fn the_bed_is_one_brightness_near_and_far() {
    let blocks = Blocks::new();
    let world = World::new();
    let (land, mut room) = (blocks.land(), LightRoom::default());
    // Off the coast, over a bed too deep for daylight.
    let (x, z) = places::coast(&world.worldgen, 32);
    let mut out = places::rings(16, 200).map(|(dx, dz)| (x + dx, z + dz));
    let deep = out.find(|&(x, z)| {
        let column = world.column(x, z);
        column.water_top.is_some_and(|top| top - column.top > 15)
    });
    let (x, z) = deep.expect("deep water off the coast");
    let around = |w: i32| {
        let (x, z) = (x.div_euclid(w) * w, z.div_euclid(w) * w);
        let side = 96 / w;
        (0..side * side).map(move |i| (x - 48 + i % side * w, z - 48 + i / side * w))
    };
    // How bright a cell is by how many blocks it lies under the air.
    let mut near = BTreeMap::new();
    let mut lights = BTreeMap::new();
    for (x, z) in around(1) {
        let column = world.column(x, z);
        let Some(water) = column.water_top else {
            continue;
        };
        if sky_top(&world, &land, x, z) != water {
            // Under a tree, or a bank over the water's row.
            continue;
        }
        for y in (column.top + 1).max(water - 15)..=water + 1 {
            let coord = ChunkCoord::from_block(x, y, z);
            let light = lights
                .entry(coord)
                .or_insert_with(|| chunk_light(&world, &land, coord, &mut room));
            let found = light.sky.at([x, y, z].map(|c| c.rem_euclid(SIZE)));
            let known = *near.entry(water + 1 - y).or_insert(found);
            assert_eq!(found, known, "({x}, {y}, {z}), the water up to {water}");
        }
    }
    assert_eq!(
        near.len(),
        17,
        "as deep as daylight goes, and the air over it"
    );
    let mut beds = 0;
    for w in [2, 4, 8] {
        for (x, z) in around(w) {
            let cell = CellTop::from(&world.cell_ground(x, z, w));
            let Some(water) = cell.water.filter(|&water| water > cell.ground) else {
                continue;
            };
            for y in cell.ground + 1..=water + 1 {
                if let Some(&near) = near.get(&(water + 1 - y)) {
                    assert_eq!(cell.fall(y), near, "a cell {w} wide at ({x}, {z}), row {y}");
                    beds += usize::from(y == cell.ground + 1);
                }
            }
        }
    }
    assert!(beds > 100, "only {beds} beds");
}

/// The game's lands with the trees of their own.
fn the_lands() -> (World, FactsCache, BlockId) {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let grounds = crate::biome::Surfaces::load(&assets, &registry).expect("the grounds");
    let structures = StructureRegistry::load(&assets.join("structures")).expect("structures");
    let biomes = BiomeRegistry::load(&assets.join("biomes"), &registry, &structures);
    let structures = structures.in_a_wood();
    let wood = crate::wood::Wood::of_the_lands(&registry, &biomes.expect("biomes"), &structures);
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let world = World::new().with_biomes(Arc::new(grounds));
    let world = world.with_wood(wood.expect("the lands' trees"));
    let stone = registry.id_of("cubara:stone").expect("stone");
    (world, FactsCache::new(blocks, &registry), stone)
}

/// How high the leaves over a column are at least that stand on a tall tree: higher than
/// light goes down.
const TALL: i32 = MAX_LIGHT as i32 + 1;

/// A place in a rainforest and one in a giant forest.
const TALL_WOODS: [[i32; 2]; 2] = [[-9541, 37050], [5888, 28858]];

/// The 49 chunk columns round a place.
fn round(at: [i32; 2]) -> impl Iterator<Item = [i32; 2]> {
    let [cx, cz] = at.map(|c| c.div_euclid(SIZE));
    (0..49).map(move |i| [cx + i % 7 - 3, cz + i / 7 - 3])
}

/// The columns of a chunk column that stand under leaves at least so high: which, and the
/// rows of the land and of the leaf.
fn under_trees(tops: &LandTops, height: i32) -> impl Iterator<Item = ([usize; 2], [i32; 2])> + '_ {
    let cells = (0..Chunk::SIZE * Chunk::SIZE).map(|i| [i % Chunk::SIZE, i / Chunk::SIZE]);
    let rows = cells.filter_map(move |[x, z]| Some(([x, z], tops.under_leaves(x, z)?)));
    rows.filter(move |(_, [ground, leaf])| leaf - ground >= height)
}

/// **A chunk is worked out once**, for the job that draws it and for its neighbours', which
/// ask what it is to light: whichever comes first. And a mesh is the same as the one of a
/// job that finds nothing made.
#[test]
fn a_chunk_is_worked_out_once_for_all_that_ask() {
    let (world, land, _) = the_lands();
    let blocks = land.blocks;
    let registry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
    let registry = BlockRegistry::load(&registry).expect("assets/blocks");
    let snapshot = world.snapshot();
    let mesh = |nodes: Vec<NodeKey>, land: &FactsCache| {
        crate::mesh::mesh_nodes_at_rest(&snapshot, &registry, &|_| 0, nodes, blocks, Some(land))
    };
    let [x, z] = TALL_WOODS[1];
    let ground = world.surface_height(x, z).div_euclid(SIZE);
    let [cx, cz] = [x, z].map(|v| v.div_euclid(SIZE));
    let nodes: Vec<_> = (0..45)
        .map(|k| NodeKey::new(0, [cx + k % 3, ground - 1 + k / 9, cz + k / 3 % 3]))
        .collect();
    let together = mesh(nodes, &land);
    let mut made = land.worked_out.lock().expect("the list's lock").clone();
    let all = made.len();
    made.sort();
    made.dedup();
    assert_eq!(made.len(), all, "some were worked out again");
    let drawn = together.iter().filter(|node| node.geometry.is_some());
    assert!(drawn.clone().count() > 12, "a ground with crowns over it");
    for node in drawn.step_by(5) {
        let alone = mesh(vec![node.node], &FactsCache::new(blocks, &registry));
        let of = |node: &crate::mesh::BuiltNode| {
            let mesh = node
                .geometry
                .as_ref()
                .map(|g| (g.mesh.vertices.clone(), g.mesh.indices.clone()));
            (node.links, mesh)
        };
        assert!(
            of(&alone[0]) == of(node),
            "another mesh for {:?}",
            node.node
        );
    }
}

/// **Under tall trees it is as light as under low ones** (`docs/BIOMES.md` §8.3): the foot
/// of a giant is further from the sky than light goes, and its leaves let the daylight
/// through as far down as the land. What a rule of the world reads has the dark there.
#[test]
fn the_foot_of_a_tall_tree_is_no_cellar() {
    let (world, land, _) = the_lands();
    let mut room = LightRoom::default();
    for at in TALL_WOODS {
        let (mut held, mut dark) = (0, 0);
        for column @ [cx, cz] in round(at) {
            let tops = land.land_tops(&world, column);
            let mut lit = BTreeMap::new();
            for ([x, z], [ground, _]) in under_trees(&tops, TALL) {
                let foot = [x as i32, ground + 1, z as i32];
                let coord = ChunkCoord::new(cx, foot[1].div_euclid(SIZE), cz);
                let cell = foot.map(|c| c.rem_euclid(SIZE));
                let class = land.facts(&world, coord).class(cell.map(|c| c as usize));
                if class.0 == LightPass::Opaque {
                    continue;
                }
                let [drawn, read] = lit.entry(coord).or_insert_with(|| {
                    [drawn_light, chunk_light].map(|light| light(&world, &land, coord, &mut room))
                });
                let [drawn, read] = [drawn, read].map(|light| light.sky.at(cell));
                let shown = cubara_voxel::under_a_roof;
                assert_eq!(shown(drawn), UNDER_LEAVES, "{column:?}: {foot:?}");
                held += 1;
                dark += i32::from(shown(read) < UNDER_LEAVES);
            }
        }
        println!("{at:?}: {held} columns, {dark} of them darker without the leaves' light");
        assert!(held > 500 && dark > 20, "{at:?}: {held}, {dark}");
    }
}

/// **Under a closed roof of leaves a chunk is not dark**: the open sky is too far from each
/// of its columns there, and the daylight that falls through the leaves is not.
#[test]
fn a_closed_roof_of_leaves_is_not_one_of_stone() {
    type Falls<'a> = &'a dyn Fn(i32, i32) -> Option<[i32; 2]>;
    let far = |falls: Falls| daylight_is_too_far(|_, _| 60, falls);
    let beside = |x: i32, z: i32| ([x, z] == [20, 8]).then_some([3, 50]);
    assert!(far(&|_, _| None), "under stone");
    assert!(!far(&|_, _| Some([3, 50])), "down into the chunk");
    assert!(!far(&beside), "down in one column beside it");
    assert!(far(&|_, _| Some([40, 50])), "on land high over it");
}

/// **Who builds under tall trees sees the light change as far down as it did** (§5.5): what
/// is put in the way of the daylight that falls through the leaves, or taken out of it,
/// names every chunk that is drawn in another light.
#[test]
fn an_edit_under_tall_trees_names_every_chunk_drawn_in_another_light() {
    let (world, land, stone) = the_lands();
    let (mut rng, mut room) = (Rng(0x00F0_07ED), LightRoom::default());
    let (mut changed, mut deep) = (0, 0);
    for at in TALL_WOODS {
        // The columns with a row under their leaf that is over the box in which the light of
        // the land's chunk is worked out, and the lowest such row.
        let far_up = |column: &[i32; 2]| -> Vec<_> {
            let tops = land.land_tops(&world, *column);
            let rows = |(cell, [ground, leaf]): ([usize; 2], [i32; 2])| {
                let row = ((ground + 1).div_euclid(SIZE) + 2) * SIZE;
                (row <= leaf).then_some((cell, [ground, row, leaf]))
            };
            under_trees(&tops, TALL).filter_map(rows).collect()
        };
        let count = |column: &[i32; 2]| far_up(column).len();
        let at @ [cx, cz] = round(at).max_by_key(count).expect("columns");
        let columns = far_up(&at);
        let mut lit = BTreeMap::new();
        // One block at a time: what is not named for it, another beside it would name.
        for turn in 0..30 {
            let ([x, z], [ground, row, leaf]) = rng.one_of(&columns);
            // In the way of the daylight, or over the leaf it falls from.
            let y = rng.within([ground + 1, row][turn % 2], leaf + 5);
            let pos = [cx * SIZE + x as i32, y, cz * SIZE + z as i32];
            let block = rng.one_of(&[stone, stone, BlockId::AIR]);
            let (mut edited, mut relit) = (world.clone(), EditLight::default());
            relit.note(&world, &land, pos, block);
            edited.set_block(pos[0], pos[1], pos[2], block);
            let named = relit.chunks(&edited, &land);
            let lo = ChunkCoord::new(cx - 1, ground.div_euclid(SIZE) - 1, cz - 1);
            let hi = ChunkCoord::new(cx + 2, (leaf + 5).div_euclid(SIZE) + 2, cz + 2);
            for coord in chunks(lo, hi) {
                let was = lit
                    .entry(coord)
                    .or_insert_with(|| drawn_light(&world, &land, coord, &mut room));
                if *was != drawn_light(&edited, &land, coord, &mut room) {
                    assert!(named.contains(&coord), "{coord:?} is not in {named:?}");
                    // A floor over the chunk's box, and still under the leaf.
                    deep += i32::from(y >= (coord.y + 2) * SIZE && y <= leaf);
                    changed += 1;
                }
            }
        }
    }
    println!("{changed} chunks drawn in another light, {deep} under a floor over their box");
    assert!(changed > 40 && deep > 3, "{changed}, {deep}");
}

/// **A stone in the place of a bough changes no light**: it is the same to light, so that the
/// edit names no chunk, and none may look another way the next time it is lit.
#[test]
fn a_stone_in_the_place_of_a_bough_changes_no_light() {
    let (world, land, stone) = the_lands();
    let mut room = LightRoom::default();
    let mut tried = 0;
    for column @ [cx, cz] in TALL_WOODS.into_iter().flat_map(round) {
        let tops = land.land_tops(&world, column);
        // One over the box in which the light of the land's chunk is worked out.
        let bough = under_trees(&tops, TALL).find_map(|([x, z], [ground, leaf])| {
            let below = (ground + 1).div_euclid(SIZE);
            let opaque = |&y: &i32| {
                let chunk = ChunkCoord::new(cx, y.div_euclid(SIZE), cz);
                let class = land
                    .facts(&world, chunk)
                    .class([x, y.rem_euclid(SIZE) as usize, z]);
                class.0 == LightPass::Opaque
            };
            let y = ((below + 2) * SIZE..leaf + 5).find(opaque)?;
            Some(([cx * SIZE + x as i32, y, cz * SIZE + z as i32], below))
        });
        let Some(([x, y, z], below)) = bough else {
            continue;
        };
        let mut edited = world.clone();
        edited.set_block(x, y, z, stone);
        let coord = ChunkCoord::new(cx, below, cz);
        let [was, is] = [&world, &edited].map(|world| drawn_light(world, &land, coord, &mut room));
        assert!(was == is, "{x} {y} {z} is seen in {coord:?}");
        tried += 1;
    }
    println!("{tried} stones in the place of a bough");
    assert!(tried > 10, "only {tried}");
}

/// **A house where trees were felled is dark**: its roof is over the leaves that let the
/// daylight through, and they are gone. In a rainforest, and in a grove of low trees.
#[test]
fn a_house_where_trees_were_felled_is_dark() {
    let (mut world, land, stone) = the_lands();
    let mut room = LightRoom::default();
    for at in [TALL_WOODS[0], [16710, 4282]] {
        let count = |column: &[i32; 2]| under_trees(&land.land_tops(&world, *column), 1).count();
        let column @ [cx, cz] = round(at).max_by_key(count).expect("columns");
        let tops = land.land_tops(&world, column);
        let leaves: Vec<_> = under_trees(&tops, 1).map(|(_, rows)| rows[1]).collect();
        let roof = leaves.iter().max().expect("leaves") + 1;
        // As large as the chunk column, without a window, its walls deep in the ground.
        let cells = || (0..SIZE * SIZE).map(|i| [i % SIZE, i / SIZE]);
        let rim = |[x, z]: [i32; 2]| [x, z].iter().any(|&c| c == 0 || c == SIZE - 1);
        let ground = |[x, z]: [i32; 2]| tops.bare_at(x as usize, z as usize);
        let lowest = cells().map(ground).min().expect("columns");
        for cell @ [x, z] in cells() {
            let from = [ground(cell) + 1, lowest - 8][usize::from(rim(cell))];
            for y in from..=roof {
                let block = [BlockId::AIR, stone][usize::from(rim(cell) || y == roof)];
                world.set_block(cx * SIZE + x, y, cz * SIZE + z, block);
            }
        }
        for cy in lowest.div_euclid(SIZE)..=roof.div_euclid(SIZE) {
            let light = drawn_light(&world, &land, ChunkCoord::new(cx, cy, cz), &mut room);
            for cell @ [x, z] in cells().filter(|&cell| !rim(cell)) {
                let rows = (ground(cell) + 1).max(cy * SIZE)..roof.min((cy + 1) * SIZE);
                for y in rows {
                    let sky = light.sky.at([x, y - cy * SIZE, z]);
                    assert_eq!(sky, 0, "{column:?}: {x} {y} {z}, under a roof at {roof}");
                }
            }
        }
        let under = leaves.len();
        println!("{at:?}: a roof where leaves were over {under} columns");
        assert!(under > 60, "{at:?}: {under}");
    }
}
