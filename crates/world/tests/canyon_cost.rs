//! What a node job and a far patch over a giant canyon cost
//! (`docs/PHASE3_ARCHITECTURE.md` §12.21.7): measurements, so ignored in CI and
//! run in a release build.
//!
//! ```text
//! cargo test --release -p cubara-world --test canyon_cost -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use cubara_voxel::{BlockRegistry, DropRule, Faces, Interact, Material, Shape};
use cubara_world::canyon::{CellPlan, Kind};
use cubara_world::far::{self, PatchHeights, PatchKey};
use cubara_world::map::maps::Maps;
use cubara_world::mesh::build_node;
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, World, WorldGen, CONTINENT_SEED_MIX};

/// The maps' seed of the test canyons: cell (0, -2) holds a narrow canyon
/// across a range and a wide one on plain land (`canyon/tests_walls.rs`).
const SEED: u64 = 4000;
const CELL: (i64, i64) = (0, -2);

/// A registry with the blocks the terrain is made of, the canyons' rock among
/// them: a wall in bands of colour has a face a band, which is part of what a
/// node over it costs.
fn registry() -> BlockRegistry {
    let material = |name: &str, solid: bool| {
        (
            std::path::PathBuf::from("test-fixture.ron"),
            Material {
                pass: if solid {
                    Default::default()
                } else {
                    cubara_voxel::RenderPass::Water
                },
                name: name.to_string(),
                solid,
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
    let mut materials = vec![
        material("cubara:grass", true),
        material("cubara:soil", true),
        material("cubara:stone", true),
        material("cubara:water", false),
    ];
    materials.extend(cubara_voxel::rock::ROCKS.map(|rock| material(rock.block, true)));
    BlockRegistry::from_materials(materials).expect("fixture registry is valid")
}

/// `n` columns half way up the trunk's walls of canyon `k`, where the land is
/// lifted by at least half the lift.
fn wall_points(maps: &Maps, plan: &CellPlan, k: usize, n: usize) -> Vec<[i32; 2]> {
    let walls = maps.canyon_walls(plan, k);
    let c = &plan.canyons[k];
    let trunk: Vec<_> = walls
        .pieces()
        .iter()
        .filter(|p| {
            let q = walls.points_of(p)[0];
            p.trunk && c.lift_at(q.x as i32, q.z as i32) >= c.lift / 2
        })
        .collect();
    let mut out = Vec::new();
    for k in 0..trunk.len() {
        if out.len() == n {
            break;
        }
        let pts = walls.points_of(trunk[(k * 7919) % trunk.len()]);
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        if len < 1.0 {
            continue;
        }
        let side = if out.len() % 2 == 0 { 1.0 } else { -1.0 };
        let (nx, nz) = (-(b.z - a.z) / len * side, (b.x - a.x) / len * side);
        let m = pts[pts.len() / 2];
        for d in 1..2000 {
            let (x, z) = (
                (m.x + nx * f64::from(d)).floor() as i32,
                (m.z + nz * f64::from(d)).floor() as i32,
            );
            let g = maps.ground(x, z);
            let top = g + c.lift_at(x, z);
            if maps.canyon_ground(g, x, z) >= g + (top - g) / 2 {
                out.push([x, z]);
                break;
            }
        }
    }
    assert_eq!(out.len(), n, "too few walls in the test canyon");
    out
}

/// The budget: a node job over a canyon's walls costs at most a quarter more
/// than a node job over the same squares with the canyons off. A job is one
/// node the surface passes through, built whole (`build_node`: the ground, the
/// blocks, the mesh); a wall has more of them than flat land, and those count
/// as jobs, not as cost.
#[test]
#[ignore = "a measurement: release build"]
fn a_node_job_in_a_canyon_costs_at_most_a_quarter_more() {
    let registry = registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let layer_of = |_: &str| 0u32;
    let mut worst: f64 = 0.0;
    for (kind, ground) in [(Kind::Wide, "plain land"), (Kind::Narrow, "across a range")] {
        let maps = Maps::with_canyons(SEED);
        let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
        let k = plan
            .canyons
            .iter()
            .position(|c| c.kind == kind)
            .expect("a test canyon of each kind");
        // The record's own cost: the regions round the lifted land made first.
        let (lo, hi) = plan.canyons[k].lifted_area();
        maps.prepare(
            [lo[0] - 2048, lo[1] - 2048],
            [hi[0] + 2048, hi[1] + 2048],
            64,
        );
        let t = Instant::now();
        let walls = maps.canyon_walls(&plan, k);
        eprintln!(
            "{kind:?} ({ground}): part 3 in {:.0} ms, {} pieces, {} KB",
            t.elapsed().as_secs_f64() * 1e3,
            walls.pieces().len(),
            walls.bytes() / 1024
        );
        let points = wall_points(&maps, &plan, k, 12);
        let worlds = [
            World::with_maps(SEED ^ CONTINENT_SEED_MIX, maps.clone()),
            World::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::new(SEED)),
        ];
        for level in 0..=3u32 {
            // Each world's jobs over the squares of this level at the walls.
            let side = 16 << level;
            let mut jobs: [Vec<NodeKey>; 2] = [vec![], vec![]];
            for (w, world) in worlds.iter().enumerate() {
                for [x, z] in &points {
                    let (x0, z0) = (x.div_euclid(side) * side, z.div_euclid(side) * side);
                    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
                    for dz in (0..side).step_by(1 << level) {
                        for dx in (0..side).step_by(1 << level) {
                            let h = world.surface_height(x0 + dx, z0 + dz);
                            (lo, hi) = (lo.min(h), hi.max(h));
                        }
                    }
                    for y in lo.div_euclid(side)..=hi.div_euclid(side) {
                        let node = NodeKey::new(level, [x0 / side, y, z0 / side]);
                        world.prepare_node(node);
                        jobs[w].push(node);
                    }
                }
            }
            // Warm, then five rounds, the worlds in turn; each world's fastest
            // round, which the other work on the machine slowed the least.
            let mut took = [Duration::MAX; 2];
            let mut vertices = [0usize; 2];
            for round in 0..6 {
                for (w, world) in worlds.iter().enumerate() {
                    let snap = world.snapshot();
                    let t = Instant::now();
                    let mut n = 0;
                    for &node in &jobs[w] {
                        let built = build_node(&snap, &registry, &layer_of, node, blocks);
                        n += built.geometry.as_ref().map_or(0, |g| g.mesh.vertices.len());
                    }
                    if round > 0 {
                        took[w] = took[w].min(t.elapsed());
                    }
                    vertices[w] = n;
                }
            }
            let per = |w: usize| took[w].as_secs_f64() / jobs[w].len() as f64;
            let ratio = per(0) / per(1);
            worst = worst.max(ratio);
            let faces = |w: usize| vertices[w] as f64 / jobs[w].len() as f64;
            eprintln!(
                "{kind:?} ({ground}), level {level}: {} jobs at {:.2} ms against {} at {:.2} ms: {ratio:.2}x a job ({:.1}x the vertices a job), {:.2}x the squares",
                jobs[0].len(),
                per(0) * 1e3,
                jobs[1].len(),
                per(1) * 1e3,
                faces(0) / faces(1),
                took[0].as_secs_f64() / took[1].as_secs_f64(),
            );
        }
    }
    assert!(worst <= 1.25, "a node job in a canyon costs {worst:.3}x");
}

/// What the patches `keys` take in each world, and the patches: the fastest of three
/// rounds after a warm one, the worlds in turn.
fn patches(gens: &[WorldGen; 2], keys: &BTreeSet<PatchKey>) -> [(Duration, Vec<PatchHeights>); 2] {
    for gen in gens {
        for &key in keys {
            far::prepare(gen, key);
        }
    }
    let mut out = [(); 2].map(|()| (Duration::MAX, Vec::new()));
    for round in 0..4 {
        for (gen, out) in gens.iter().zip(&mut out) {
            let t = Instant::now();
            let made: Vec<_> = keys.iter().map(|&key| far::generate(gen, key)).collect();
            if round > 0 {
                out.0 = out.0.min(t.elapsed());
            }
            out.1 = made;
        }
    }
    out
}

/// What a far patch of map level 3 over a canyon costs against the same patch
/// with the canyons off (§12.21.5): its quads read the walls at their samples,
/// a line's term only where its canyon is half a quad across. A measurement:
/// §12.21.7's budget is the node job's, and a far patch has none of its own.
#[test]
#[ignore = "a measurement: release build"]
fn a_far_patch_over_a_canyon() {
    for (kind, ground) in [(Kind::Wide, "plain land"), (Kind::Narrow, "across a range")] {
        let maps = Maps::with_canyons(SEED);
        let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
        let k = plan
            .canyons
            .iter()
            .position(|c| c.kind == kind)
            .expect("a test canyon of each kind");
        let points = wall_points(&maps, &plan, k, 12);
        let gens = [
            WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps.clone()),
            WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, Maps::new(SEED)),
        ];
        // Quads of 32 to 256.
        for level in 5..=8u32 {
            let keys: BTreeSet<PatchKey> = points
                .iter()
                .map(|[x, z]| PatchKey::containing(level, i64::from(*x), i64::from(*z)))
                .collect();
            let made = patches(&gens, &keys);
            let took = [made[0].0, made[1].0];
            // What is measured is a canyon: the patches differ.
            let differ = (made[0].1.iter().zip(&made[1].1))
                .filter(|(a, b)| a.heights != b.heights)
                .count();
            assert_eq!(
                differ,
                keys.len(),
                "{kind:?}: a patch of quads of {}",
                1 << level
            );
            eprintln!(
                "{kind:?} ({ground}), quads of {}: {} patches at {:.1} ms against {:.1} ms: {:.2}x a patch",
                1 << level,
                keys.len(),
                took[0].as_secs_f64() * 1e3 / keys.len() as f64,
                took[1].as_secs_f64() * 1e3 / keys.len() as f64,
                took[0].as_secs_f64() / took[1].as_secs_f64(),
            );
        }
    }
}

/// What the rock layers cost a far patch (`docs/ROCK_LAYERS.md` §3) against the same
/// patch as the game makes it: over the walls of a canyon, where their beds lie straight,
/// some way from them, where they wind, and on the slopes under the highest summits, which
/// show rock where steep land is bare. A measurement.
#[test]
#[ignore = "a measurement: release build"]
fn a_far_patch_of_layers() {
    let maps = Maps::for_the_game(SEED);
    let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
    let gens = [Maps::with_layers(SEED), maps.clone()]
        .map(|maps| WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps));
    let mut places = Vec::new();
    for (k, canyon) in plan.canyons.iter().enumerate() {
        let walls = wall_points(&maps, &plan, k, 12);
        let aside = walls.iter().map(|&[x, z]| [x + 400, z]).collect();
        places.push((format!("{:?}, its walls", canyon.kind), walls));
        places.push((format!("{:?}, 400 blocks aside", canyon.kind), aside));
    }
    let slopes = cubara_world::places::peaks(&gens[1], 12);
    let slopes = slopes.iter().map(|&(x, z)| [x + 400, z]).collect();
    places.push(("mountains".to_string(), slopes));
    for (place, points) in &places {
        // Quads of 16 to 256.
        for level in 4..=8u32 {
            let keys: BTreeSet<PatchKey> = points
                .iter()
                .map(|&[x, z]| PatchKey::containing(level, i64::from(x), i64::from(z)))
                .collect();
            let made = patches(&gens, &keys);
            let n = keys.len() as f64;
            let ms = [0, 1].map(|w| made[w].0.as_secs_f64() * 1e3 / n);
            let faces = [0, 1].map(|w| made[w].1.iter().map(|p| p.faces.len()).sum::<usize>());
            let rock = made[0].1.iter().flat_map(|p| &p.faces);
            let rock = rock.filter(|f| f.rock != 0).count();
            eprintln!(
                "{place}, quads of {}: {:.2} ms a patch against {:.2} ms, {:.0} faces against {:.0}, {:.0} of them of rock",
                1 << level,
                ms[0],
                ms[1],
                faces[0] as f64 / n,
                faces[1] as f64 / n,
                rock as f64 / n,
            );
        }
    }
}

/// **What reading the lift costs a column**, for §12.21.7's lever "read the
/// lift once per row of a cell": every column a job reads mixes `P` from its
/// four lattice points, and a row of a cell could step that mix instead. What
/// this prints, times the columns a job reads, is the most the lever can
/// save. A measurement.
#[test]
#[ignore = "a measurement: release build"]
fn reading_the_lift_at_a_column() {
    let maps = Maps::with_canyons(SEED);
    let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
    for (k, canyon) in plan.canyons.iter().enumerate() {
        let points = wall_points(&maps, &plan, k, 12);
        let mut best = Duration::MAX;
        let (mut sum, mut read) = (0i64, 0u64);
        for _ in 0..4 {
            let t = Instant::now();
            (sum, read) = (0, 0);
            for [x, z] in &points {
                for dz in 0..128 {
                    for dx in 0..128 {
                        sum += i64::from(canyon.lift_at(x + dx, z + dz));
                        read += 1;
                    }
                }
            }
            best = best.min(t.elapsed());
        }
        assert!(sum > 0, "{:?}: lifted land round the walls", canyon.kind);
        eprintln!(
            "{:?}: the lift at a column in {:.1} ns ({read} columns)",
            canyon.kind,
            best.as_secs_f64() * 1e9 / read as f64,
        );
    }
}

/// **What a cell of the canyons' grid costs the first time it is asked for**
/// (§12.21.7), in maps that hold nothing yet: deciding where its canyons go
/// and `P` (parts 1 and 2), and the walls of each (part 3). The game's own
/// seed, the nine cells round the start. The regions of land each part reads
/// are made on the way, and counted: that is what a player's machine does. A
/// measurement.
#[test]
#[ignore = "a measurement: release build"]
fn a_cold_cell() {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let (mut cells, mut walls) = (Vec::new(), Vec::new());
    for (ci, cj) in (-1..=1).flat_map(|j| (-1..=1).map(move |i| (i, j))) {
        let gen = WorldGen::new(cubara_world::DEFAULT_SEED);
        let maps = gen.maps();
        let t = Instant::now();
        let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
        cells.push(ms(t));
        for (k, canyon) in plan.canyons.iter().enumerate() {
            let t = Instant::now();
            let made = maps.canyon_walls(&plan, k);
            walls.push(ms(t));
            eprintln!(
                "cell ({ci}, {cj}), {:?}: walls in {:.0} ms, {} KB",
                canyon.kind,
                walls[walls.len() - 1],
                made.bytes() / 1024
            );
        }
    }
    let line = |name: &str, took: &[f64]| {
        let mean = took.iter().sum::<f64>() / took.len().max(1) as f64;
        let most = took.iter().copied().fold(0.0, f64::max);
        eprintln!(
            "{} {name}: {mean:.0} ms each, at most {most:.0}",
            took.len()
        );
    };
    line("cold cells", &cells);
    line("canyons' walls", &walls);
    assert!(!walls.is_empty(), "no canyon in nine cells");
}

/// **What the rock's colours cost a chunk inside a wall** (§12.21.9): the
/// colour of each of its 4,096 blocks, against the whole chunk. A tile keeps
/// its columns' tilt, so each run has its own. A measurement.
#[test]
#[ignore = "a measurement: release build"]
fn the_rocks_colours_in_a_chunk() {
    let blocks = TerrainBlocks::from_registry(&registry());
    let maps = Maps::with_canyons(SEED);
    let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
    for (k, canyon) in plan.canyons.iter().enumerate() {
        let points = wall_points(&maps, &plan, k, 6);
        let gen = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps.clone());
        let (mut colours, mut chunk) = (Duration::MAX, Duration::MAX);
        for [px, pz] in points {
            let top = gen.surface_height(px, pz);
            let [x0, y0, z0] = [px, top - 100, pz].map(|v| v.div_euclid(16) * 16);
            for _ in 0..200 {
                let tile = gen.tiled([x0, z0], [x0 + 15, z0 + 15]);
                let t = Instant::now();
                for at in 0..16 * 16 * 16 {
                    let (x, y, z) = (x0 + at / 16 % 16, y0 + at % 16, z0 + at / 256);
                    std::hint::black_box(tile.rock_colour(x, y, z));
                }
                colours = colours.min(t.elapsed());
                let t = Instant::now();
                std::hint::black_box(gen.generate([x0, y0, z0], 1, blocks));
                chunk = chunk.min(t.elapsed());
            }
        }
        eprintln!(
            "{:?}: the colours of a chunk of rock in {:.0} us, the whole chunk in {:.0} us",
            canyon.kind,
            colours.as_secs_f64() * 1e6,
            chunk.as_secs_f64() * 1e6,
        );
    }
}

/// What the far terrain's plan asks of the maps with an eye between a
/// canyon's walls: the bound of every patch one walk of the selection meets
/// ([`far::maps_bound`]), on the thread that draws. The plan walks twice in a
/// frame at most (the selection and the prefetch).
#[test]
#[ignore = "a measurement: release build"]
fn the_bounds_a_plan_asks_between_the_walls() {
    let maps = Maps::with_canyons(SEED);
    let plan = maps.canyon_cell(CELL.0, CELL.1).expect("maps with canyons");
    let gen = WorldGen::with_maps(SEED ^ CONTINENT_SEED_MIX, maps.clone());
    for (k, c) in plan.canyons.iter().enumerate() {
        let [x, z] = wall_points(&maps, &plan, k, 1)[0];
        let eye = [
            f64::from(x),
            gen.surface_height(x, z) as f64 + 20.0,
            f64::from(z),
        ];
        let view = far::FarView {
            eye,
            split_ratio: far::split_ratio_for(16.0, 1080.0, std::f64::consts::FRAC_PI_3),
            max_error: 2.0 * std::f64::consts::FRAC_PI_3 / 1080.0,
            min_quad: 4.0 * std::f64::consts::FRAC_PI_3 / 1080.0,
            radius: 262_144.0,
            hole: None,
        };
        let asked = std::cell::RefCell::new(Vec::new());
        far::select_walk_bounded(
            &view,
            |_| None,
            |key| {
                asked.borrow_mut().push(key);
                None
            },
        );
        let asked = asked.into_inner();
        let bound = far::maps_bound(&gen);
        // Made just before it is timed: the cache forgets the regions of a
        // walk this wide before its end.
        let mut took: Vec<(Duration, PatchKey)> = asked
            .iter()
            .map(|&key| {
                let [ox, oz] = key.origin();
                let last = key.size() - 1;
                gen.surface_bound(
                    [ox as i32, oz as i32],
                    [(ox + last) as i32, (oz + last) as i32],
                );
                let mut least = Duration::MAX;
                for _ in 0..5 {
                    let t = Instant::now();
                    assert!(std::hint::black_box(bound(key)).is_some());
                    least = least.min(t.elapsed());
                }
                (least, key)
            })
            .collect();
        took.sort();
        let all: Duration = took.iter().map(|t| t.0).sum();
        let (slowest, key) = *took.last().expect("a patch");
        println!(
            "{:?}: {} patches asked, {all:?} in all, the slowest {slowest:?} ({key:?})",
            c.kind,
            took.len()
        );
    }
}
