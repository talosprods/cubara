//! What light costs (`docs/LIGHT.md` §5.2, §5.3, §5.5 and §10.2): measurements,
//! so ignored in CI and run in a release build, one at a time.
//!
//! ```text
//! cargo test --release -p cubara-world --test light_cost -- --ignored --nocapture --test-threads 1
//! ```

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Instant;

use cubara_voxel::light::Work;
use cubara_voxel::{
    BlockId, BlockRegistry, Channel, ChunkCoord, DropRule, Faces, Interact, LightInput, LightPass,
    Material, Shape, StructureRegistry,
};
use cubara_world::coarse_light::{coarse_sky, CellTop};
use cubara_world::light::{chunk_light, chunks_lit_by_edit, sky_top, FactsCache, LightRoom};
use cubara_world::mesh::build_node;
use cubara_world::node::NodeKey;
use cubara_world::{places, TerrainBlocks, World, WorldGen, DEFAULT_SEED};

/// The blocks the land is made of, and a torch as the solver sees one. What the
/// game's own costs is in `torches.rs` (`what_torches_cost_a_chunk`).
fn setup() -> (World, BlockRegistry, TerrainBlocks) {
    use LightPass::{Clear, Dim, Opaque};
    let material = |name: &str, light: LightPass, emits: u8| {
        let material = Material {
            name: name.to_string(),
            solid: light == Opaque || name == "cubara:oak_leaves",
            faces: Faces::All(name.to_string()),
            shapes: vec![Shape::Full],
            drops: DropRule::SameName,
            requires_tier: 0,
            hardness: Some(1),
            tool: None,
            interact: Interact::None,
            pass: Default::default(),
            wood: cubara_voxel::Wood::None,
            sapling_of: None,
            light: Some(light),
            emits,
        };
        (PathBuf::from("test-fixture.ron"), material)
    };
    let mut materials = vec![
        material("cubara:grass", Opaque, 0),
        material("cubara:soil", Opaque, 0),
        material("cubara:stone", Opaque, 0),
        material("cubara:water", Dim, 0),
        material("cubara:oak_log", Opaque, 0),
        material("cubara:oak_leaves", Dim, 0),
        material("cubara:torch", Clear, 14),
    ];
    materials.extend(cubara_voxel::rock::ROCKS.map(|rock| material(rock.block, Opaque, 0)));
    let registry = BlockRegistry::from_materials(materials).expect("fixture registry is valid");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
    let structures = StructureRegistry::load(&root).expect("assets/structures");
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    (World::new(), registry, blocks)
}

/// How long something took, time after time, in microseconds.
#[derive(Default)]
struct Times(Vec<f64>);

impl Times {
    fn add<T>(&mut self, work: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let made = work();
        self.0.push(start.elapsed().as_secs_f64() * 1e6);
        made
    }

    fn say(mut self, what: &str) {
        self.0.sort_by(f64::total_cmp);
        let n = self.0.len();
        let at = |share: f64| self.0[((n - 1) as f64 * share) as usize];
        println!(
            "{what}: {n} times, mean {:.1} us, half under {:.1}, 99% under {:.1}, the most {:.1}",
            self.0.iter().sum::<f64>() / n as f64,
            at(0.5),
            at(0.99),
            at(1.0),
        );
    }
}

/// The solver alone, on boxes it has most to do in.
#[test]
#[ignore = "a measurement: release build"]
fn the_solver_alone() {
    let mut work = Work::new();
    let mut open = LightInput::new();
    open.set_cell([8, 8, 8], (LightPass::Clear, 14));
    let mut cave = open.clone();
    // Pillars and floors with holes in them: light has to go round.
    for x in -16..32i32 {
        for y in -16..32i32 {
            for z in -16..32i32 {
                let floor = y.rem_euclid(5) == 0 && (x + 2 * z).rem_euclid(7) != 0;
                let pillar = x.rem_euclid(4) == 0 && z.rem_euclid(3) == 0;
                if (floor || pillar) && [x, y, z] != [8, 8, 8] {
                    cave.set_cell([x, y, z], (LightPass::Opaque, 0));
                }
            }
        }
    }
    // Daylight in every fifth column, down to the bottom.
    cave.set_tops(|x, z| if (x + z) % 5 == 0 { -17 } else { 40 });
    for (what, input, daylight) in [
        ("a torch in the open", &open, false),
        ("a torch in a cave", &cave, false),
        ("daylight in that cave", &cave, true),
    ] {
        let mut times = Times::default();
        for _ in 0..2000 {
            let channel = times.add(|| match daylight {
                true => input.sky(&mut work),
                false => input.block(&mut work),
            });
            assert!(matches!(channel, Channel::Cells(_)));
        }
        times.say(what);
    }
}

/// The light of the chunks round four places, beside the job that makes each of
/// them: with nothing known of the land, and with everything.
#[test]
#[ignore = "a measurement: release build"]
fn the_light_of_a_view() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    for (name, (x, z)) in [
        ("ground", places::dry_land(&gen)),
        ("a shore", places::coast(&gen, 32)),
        ("a pit", places::pits(&gen, 1)[0]),
        ("a flank", places::steep_place(&gen, 128, 40).expect("one")),
    ] {
        let land = FactsCache::new(blocks, &registry);
        let mut room = LightRoom::default();
        let own = ChunkCoord::from_block(x, world.column(x, z).top, z);
        let coords: Vec<ChunkCoord> = (0..12 * 12 * 7)
            .map(|i| ChunkCoord::new(own.x + i % 12, own.y - 3 + i / 144, own.z + i / 12 % 12))
            .collect();
        for pass in ["cold", "warm"] {
            let (mut jobs, mut lights) = (Times::default(), Times::default());
            let mut solved = 0;
            for &coord in &coords {
                let node = NodeKey::new(0, [coord.x, coord.y, coord.z]);
                let job = jobs.add(|| {
                    let job = world.tiled_for(node);
                    let chunk = job.node_at(node, blocks);
                    (job, chunk)
                });
                let light = lights.add(|| chunk_light(&job.0, &land, coord, &mut room));
                solved += usize::from(matches!(light.sky, Channel::Cells(_)));
            }
            println!(
                "{name}, {pass}: {solved} of {} chunks not of one light",
                coords.len()
            );
            jobs.say("  the chunk itself");
            lights.say("  its light");
        }
    }
}

/// One edit, from the look at its column to the light of the last chunk it
/// reaches.
#[test]
#[ignore = "a measurement: release build"]
fn the_light_of_an_edit() {
    let (untouched, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    let land = FactsCache::new(blocks, &registry);
    let mut room = LightRoom::default();
    let (x0, z0) = places::pits(&gen, 1)[0];
    let torch = registry.id_of("cubara:torch").expect("in the fixture");
    // What each does at the top of a column: the block, how far over it, and
    // whether it stays there for the next to find.
    for (name, block, over, stays) in [
        ("a block dug", BlockId::AIR, 0, false),
        ("a roof block 40 up", blocks.stone, 40, false),
        ("a torch put down", torch, 1, false),
        ("a torch put down among the ones before", torch, 1, true),
    ] {
        let mut built = untouched.clone();
        let (mut named, mut reach, mut relight) = (0, Times::default(), Times::default());
        for i in 0..200 {
            let mut world = built.clone();
            let (x, z) = (x0 + i % 15 * 3, z0 + i / 15 * 3);
            // Every chunk it could reach is known: somebody stands there.
            let top = sky_top(&world, &land, x, z);
            let pos = [x, top + over, z];
            let class = |world: &World| registry.light(world.block_at(x, pos[1], z, blocks));
            let old = class(&world);
            for coord in chunks_lit_by_edit((LightPass::Opaque, 0), old, pos, (top, top - 1)) {
                chunk_light(&world, &land, coord, &mut room);
            }
            let chunks = reach.add(|| {
                world.set_block(x, pos[1], z, block);
                let tops = (top, sky_top(&world, &land, x, z));
                chunks_lit_by_edit(old, registry.light(block), pos, tops)
            });
            named += chunks.len();
            let mut all = || {
                for &coord in &chunks {
                    chunk_light(&world, &land, coord, &mut room);
                }
            };
            all();
            relight.add(all);
            if stays {
                built = world;
            }
        }
        println!("{name}: {:.1} chunks in the mean", named as f64 / 200.0);
        reach.say("  which chunks");
        relight.say("  the light of all of them");
    }
}

/// Daylight on the coarse levels beside the jobs it becomes a part of: the nodes
/// round three places, all their open cells that show a face, and the tops that
/// asks for beyond those a job works out anyway (its own and three rings round
/// them, for the morph).
#[test]
#[ignore = "a measurement: release build"]
fn the_light_of_a_coarse_node() {
    let (world, registry, blocks) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    for (name, (x, z)) in [
        ("ground", places::dry_land(&gen)),
        ("a pit", places::pits(&gen, 1)[0]),
        ("a flank", places::steep_place(&gen, 128, 40).expect("one")),
    ] {
        for level in 1..=3 {
            let w = 1 << level;
            let own = [x, world.column(x, z).top, z].map(|c| c.div_euclid(16 * w));
            let (mut jobs, mut lights) = (Times::default(), Times::default());
            let (mut cells, mut under, mut more) = (0, 0, 0);
            for i in 0..27 {
                let step = [i % 3 - 1, i / 9 - 1, i / 3 % 3 - 1];
                let node = NodeKey::new(level, std::array::from_fn(|k| own[k] + step[k]));
                let job = jobs.add(|| build_node(&world, &registry, &|_| 0, node, blocks));
                if job.geometry.is_none() {
                    continue;
                }
                let world = world.tiled_for(node);
                let chunk = world.node_at(node, blocks).expect("it has a mesh");
                let dims = chunk.mesh_dims().map(|n| n as i32);
                let solid = |at: [i32; 3]| {
                    let inside = (0..3).all(|k| (0..dims[k]).contains(&at[k]));
                    let [x, y, z] = at.map(|c| c as usize);
                    inside && ![BlockId::AIR, blocks.water].contains(&chunk.drawn(x, y, z))
                };
                let shown: Vec<[i32; 3]> = (0..dims[0] * dims[1] * dims[2])
                    .map(|i| [i % 16, i / 256, i / 16 % 16])
                    .filter(|&[x, y, z]| {
                        let beside =
                            [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
                                .into_iter()
                                .any(|[i, j, k]| {
                                    solid([x + i, y + j, z + k]) || solid([x - i, y - j, z - k])
                                });
                        beside && !solid([x, y, z])
                    })
                    .collect();
                cells += shown.len();

                let corner = node.world_origin();
                let ask = |[x, z]: [i32; 2]| {
                    let cell = world.cell_ground(corner[0] + x * w, corner[2] + z * w, w);
                    Some(CellTop::from(&cell))
                };
                // Light goes seven cells sideways where they are the smallest.
                let at = |[x, z]: [i32; 2]| ((z + 7) * 30 + x + 7) as usize;
                let mut tops = vec![None; 30 * 30];
                for i in 0..22 * 22 {
                    let cell = [i % 22 - 3, i / 22 - 3];
                    tops[at(cell)] = ask(cell);
                }
                let (tops, asked) = (RefCell::new(tops), Cell::new(0));
                lights.add(|| {
                    for &[x, y, z] in &shown {
                        let top = |[dx, dz]: [i32; 2]| {
                            let cell = [x + dx, z + dz];
                            let top = &mut tops.borrow_mut()[at(cell)];
                            if top.is_none() {
                                asked.set(asked.get() + 1);
                                *top = ask(cell);
                            }
                            top.expect("just asked for")
                        };
                        let open = |row: i32| !solid([x, row - corner[1], z]);
                        std::hint::black_box(coarse_sky(w, corner[1] + y, top, open));
                    }
                });
                more += asked.get();
                let tops = tops.borrow();
                let ground = |x, z| tops[at([x, z])].map(|top| top.ground);
                let is_under = |&&[x, y, z]: &&[i32; 3]| ground(x, z) >= Some(corner[1] + y);
                under += shown.iter().filter(is_under).count();
            }
            println!(
                "{name}, level {level}: {cells} cells show a face, {under} of them under a top, \
                 {more} more tops asked"
            );
            jobs.say("  the job");
            lights.say("  its light");
        }
    }
}

/// The tops of the cells two blocks wide in reach of one chunk. A vertex of
/// level 0 is to know what level 1 shows there (`parent_sky`, §6.2), so step 7
/// needs them for every chunk with a cave in it: what that is when nobody keeps
/// them.
#[test]
#[ignore = "a measurement: release build"]
fn the_coarse_tops_round_a_chunk() {
    let (world, _, _) = setup();
    let gen = WorldGen::new(DEFAULT_SEED);
    for (name, (x, z)) in [
        ("ground", places::dry_land(&gen)),
        ("a pit", places::pits(&gen, 1)[0]),
        ("a flank", places::steep_place(&gen, 128, 40).expect("one")),
    ] {
        let mut times = Times::default();
        for i in 0..100 {
            let node = NodeKey::new(0, [x / 16 + i % 10, 0, z / 16 + i / 10]);
            let [x0, _, z0] = node.world_origin();
            let world = world.tiled_for(node);
            times.add(|| {
                for i in 0..22 * 22 {
                    let (x, z) = (x0 - 14 + i % 22 * 2, z0 - 14 + i / 22 * 2);
                    std::hint::black_box(CellTop::from(&world.cell_ground(x, z, 2)));
                }
            });
        }
        times.say(&format!("{name}, 484 tops"));
    }
}
