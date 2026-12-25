//! Where the triangles go: a census of the benchmark scene's geometry.
//!
//! ```bash
//! cargo run --release -p cubara-world --example geometry_census -- [radius] [ymin] [ymax]
//! ```
//!
//! Every quad the meshers emit for the bench region is sorted into one of:
//!
//! - **buried** -- the cell on the outside of the face is solid. Nobody can ever
//!   see this face; it exists because each node is meshed without looking at its
//!   neighbours, so where two solid nodes meet, both emit a wall.
//! - **underground** -- facing air, but below the terrain surface at that
//!   column: cave walls, visible only through a cave mouth.
//! - **surface** -- facing air at or above the surface: what a player above
//!   ground actually looks at.
//!
//! It measures, it does not change anything, and it is what decides which
//! optimisation is worth building first.
//!
//! **`CENSUS_LIGHT=1` counts what light costs** (`docs/LIGHT.md` §6.1 and
//! §10.1) and nothing else: faces merge into one quad only where their light
//! is the same, so every place where light changes -- a cave's mouth, the
//! shade under a tree, a bank under water -- is cut into more quads. It
//! meshes the same nodes with and without light on six kinds of the game's
//! own land and prints the quads and the time of each. `[radius]` is then
//! how many chunks round each place, 4 if it is not given.
//!
//! **`CENSUS_GATE=1` counts the same round the gate's four eyes**: every
//! node the game holds there, with its own rings, without light and with it.
//!
//! **`CENSUS_WOOD=1` counts what a wood costs** (`docs/BIOMES.md` §8.3 and §11), with
//! the wood off and on: the triangles in view from the wood eye per level, and the
//! time of a chunk, of the nodes of each level and of a far patch.

use std::path::Path;

use cubara_voxel::{BlockRegistry, ChunkCoord, Face, MeshContext, OreRegistry, StructureRegistry};
use cubara_world::far::{generate_with, PatchKey, WithTrees};
use cubara_world::light::FactsCache;
use cubara_world::mesh::{build_node_lit, mesh_node, mesh_node_lit, mesh_nodes_at_rest};
use cubara_world::node::{
    desired_nodes, desired_nodes_3d, schedule_for_radius, NodeKey, DEFAULT_RING_SCHEDULE,
};
use cubara_world::wood::Wood;
use cubara_world::{places, TerrainBlocks, World, WorldGen};

#[derive(Default, Debug, Clone, Copy)]
struct Tally {
    buried: u64,
    underground: u64,
    surface: u64,
}

impl Tally {
    fn total(&self) -> u64 {
        self.buried + self.underground + self.surface
    }
}

fn main() {
    let args: Vec<i32> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let radius = args.first().copied().unwrap_or(64);
    let (ymin, ymax) = (
        args.get(1).copied().unwrap_or(-2),
        args.get(2).copied().unwrap_or(2),
    );

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&root.join("assets/structures")).expect("assets/structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);
    let world = World::new();
    let layer_of = |_: &str| 0;
    if std::env::var_os("CENSUS_GATE").is_some() {
        gate_census(&world, &registry, blocks);
        return;
    }
    if std::env::var_os("CENSUS_WOOD").is_some() {
        let dir = root.join("assets/biomes");
        let biomes =
            cubara_voxel::BiomeRegistry::load(&dir, &registry, &structures).expect("assets/biomes");
        let structures = structures.in_a_wood();
        let wood = Wood::giant_forest(&biomes, &structures).expect("a giant forest");
        let blocks = [blocks, blocks.with_oak(&structures, &registry)];
        wood_census([&world, &world.in_a_wood(wood)], &registry, blocks);
        return;
    }
    if std::env::var_os("CENSUS_LIGHT").is_some() {
        let radius = args.first().copied().unwrap_or(4);
        light_census(&world, &registry, blocks, radius);
        return;
    }
    let ctx = MeshContext {
        registry: &registry,
        layer_of: &layer_of,
    };

    let schedule = schedule_for_radius(radius);
    // `CENSUS_AT=cx,cz` centres the selection on that chunk column instead
    // of the origin's: a mountain, say, where the ground is steepest.
    let (cx, cz) = std::env::var("CENSUS_AT")
        .ok()
        .and_then(|at| {
            let mut parts = at.split(',').map(|p| p.trim().parse::<i32>());
            Some((parts.next()?.ok()?, parts.next()?.ok()?))
        })
        .unwrap_or((0, 0));
    println!(
        "centre chunk column ({cx}, {cz}), surface there at y {}",
        world.surface_height(cx * 16 + 8, cz * 16 + 8)
    );
    // `CENSUS_SQUASH=k` selects in 3D around chunk (0, ymin, 0) the way the
    // game does, instead of the band ymin..=ymax.
    let nodes = match std::env::var("CENSUS_SQUASH")
        .ok()
        .and_then(|k| k.parse().ok())
    {
        Some(k) => desired_nodes_3d(ChunkCoord::new(cx, ymin, cz), k, &schedule),
        None => desired_nodes(ChunkCoord::new(cx, 0, cz), ymin..=ymax, &schedule),
    };
    let mut per_level = [Tally::default(); 8];
    // What is drawn, per level: triangles and vertices of the meshes as the
    // GPU gets them -- a coarse node's watertight (`cubara_voxel::watertight`,
    // issue #469), so more than two triangles a quad where it splits an edge.
    let mut drawn = [(0u64, 0u64); 8];

    let covered = std::env::var_os("CENSUS_OPEN").is_none();
    // Meshing alone, timed before the census so the census's own world
    // lookups do not count against it.
    let started = std::time::Instant::now();
    for node in &nodes {
        if covered {
            let _ = mesh_node(&world, &registry, &layer_of, *node, blocks);
        } else if let Some(chunk) = world.node_at(*node, blocks) {
            let _ = chunk.build_mesh(&ctx);
        }
    }
    let elapsed = started.elapsed();
    for node in &nodes {
        // The real meshing path, or with `CENSUS_OPEN=1` every node meshed on
        // its own the way it was before border covering -- for a before/after.
        let mesh = if covered {
            match mesh_node(&world, &registry, &layer_of, *node, blocks) {
                Some(g) => g.mesh,
                None => continue,
            }
        } else {
            let Some(chunk) = world.node_at(*node, blocks) else {
                continue;
            };
            chunk.build_mesh(&ctx)
        };
        // Blocks per cell of the lattice this node's mesh is built on, per
        // axis (R1b: the vertical one, `cell_v`, no longer matches the
        // horizontal one, `cell_h`, above level 0 -- one block at every
        // level since issue #423).
        let cell_h = node.extent_chunks();
        let cell_v = node.drawn_row_blocks();
        let origin = node.world_origin();
        let tally = &mut per_level[node.level as usize];
        drawn[node.level as usize].0 += (mesh.indices.len() / 3) as u64;
        drawn[node.level as usize].1 += mesh.vertices.len() as u64;

        for quad in mesh.quads() {
            // The quad's centre, in world blocks. Positions are already
            // final node-local block coordinates (R1b, decision 3), so this
            // is an origin add, never a per-axis scale multiply.
            let mut c = [0f64; 3];
            for v in quad {
                c[0] += v.x() as f64 / 4.0;
                c[1] += v.y() as f64 / 4.0;
                c[2] += v.z() as f64 / 4.0;
            }
            let world_c = [
                origin[0] as f64 + c[0],
                origin[1] as f64 + c[1],
                origin[2] as f64 + c[2],
            ];
            let n = quad[0].face().normal();
            // Half a cell outside the face: the centre of the neighbouring
            // cell at this node's own resolution. At level 0 that is exactly
            // the neighbouring block; above, it samples the middle of the
            // coarse cell, which is what the downsample keys on.
            let half = [
                cell_h as f64 * 0.5,
                cell_v as f64 * 0.5,
                cell_h as f64 * 0.5,
            ];
            let out = [
                (world_c[0] + n[0] as f64 * half[0]).floor() as i32,
                (world_c[1] + n[1] as f64 * half[1]).floor() as i32,
                (world_c[2] + n[2] as f64 * half[2]).floor() as i32,
            ];
            let tris = 2u64;
            if registry.is_solid(world.block_at(out[0], out[1], out[2], blocks)) {
                tally.buried += tris;
            } else if (world_c[1].floor() as i32) < world.surface_height(out[0], out[2]) - 1 {
                tally.underground += tris;
            } else {
                tally.surface += tris;
            }
        }
    }

    let mut all = Tally::default();
    println!(
        "radius {radius}, chunk-layers {ymin}..={ymax}, {} nodes",
        nodes.len()
    );
    println!("level | triangles | buried | underground | surface");
    for (level, t) in per_level.iter().enumerate() {
        if t.total() == 0 {
            continue;
        }
        all.buried += t.buried;
        all.underground += t.underground;
        all.surface += t.surface;
        println!(
            "  {level}   | {:>9} | {:>5.1}% | {:>10.1}% | {:>6.1}%",
            t.total(),
            pct(t.buried, t.total()),
            pct(t.underground, t.total()),
            pct(t.surface, t.total())
        );
    }
    println!(
        "  all | {:>9} | {:>5.1}% | {:>10.1}% | {:>6.1}%",
        all.total(),
        pct(all.buried, all.total()),
        pct(all.underground, all.total()),
        pct(all.surface, all.total())
    );
    println!(
        "meshed{} in {:.2} s (single thread, meshing only)",
        if covered {
            " with border covering"
        } else {
            " without border covering"
        },
        elapsed.as_secs_f64()
    );
    println!("level | drawn triangles | drawn vertices (watertight)");
    let (mut tris, mut verts) = (0u64, 0u64);
    for (level, &(t, v)) in drawn.iter().enumerate() {
        if t == 0 {
            continue;
        }
        tris += t;
        verts += v;
        println!("  {level}   | {t:>15} | {v:>14}");
    }
    println!("  all | {tris:>15} | {verts:>14}");
    let _ = Face::PosX;
}

/// What light costs in quads and in time: the nodes round six kinds of the
/// game's own land, meshed without light and with it.
///
/// Level 0 is the chunks within `radius` of the place and from four under its
/// surface to two over it, which is where a player's eye is; level 1 the
/// nodes over the same ground. Each is meshed twice over, the second time
/// with the land's light facts warm, as a player who walks finds them.
fn light_census(world: &World, registry: &BlockRegistry, blocks: TerrainBlocks, radius: i32) {
    let gen = WorldGen::new(world.seed());
    let land = cubara_world::eyes::resolve(&gen);
    let spot = |s: cubara_world::eyes::Spot| (s.x, s.z);
    let places = [
        ("valley", spot(land.valley)),
        ("pass", spot(land.pass)),
        ("peak", spot(land.peak)),
        ("river", places::river(&gen, 24.0).expect("a river")),
        // The canyon of `canyon_from_the_rim` (`crates/render/tests/golden.rs`).
        ("canyon", (109_006, 29_699)),
        ("caves", places::pits(&gen, 1)[0]),
    ];
    let layer_of = |_: &str| 0;
    let snapshot = world.snapshot();
    println!(
        "place | level | nodes | quads | with light | more | job | with light (cold) | (warm)"
    );
    for (name, (x, z)) in places {
        let surface = world.surface_height(x, z);
        for level in 0..=1u32 {
            let side = 16 << level;
            let at = [x, surface, z].map(|c| c.div_euclid(side));
            let reach = (radius >> level).max(1);
            let mut nodes = Vec::new();
            for dy in -4..=2 {
                for dz in -reach..=reach {
                    for dx in -reach..=reach {
                        nodes.push(NodeKey::new(level, [at[0] + dx, at[1] + dy, at[2] + dz]));
                    }
                }
            }
            let facts = FactsCache::new(blocks, registry);
            let count = |land: Option<&FactsCache>| {
                let started = std::time::Instant::now();
                let quads: usize = nodes
                    .iter()
                    .filter_map(|&node| {
                        mesh_node_lit(&snapshot, registry, &layer_of, node, blocks, land)
                    })
                    .map(|geometry| geometry.mesh.quads().count())
                    .sum();
                (
                    quads,
                    started.elapsed().as_secs_f64() * 1e3 / nodes.len() as f64,
                )
            };
            // Without light twice as well: the first makes the land's regions.
            let _ = count(None);
            let (plain, plain_ms) = count(None);
            let (lit, cold_ms) = count(Some(&facts));
            let (again, warm_ms) = count(Some(&facts));
            assert_eq!(lit, again, "light is a function of the world");
            println!(
                "{name} | {level} | {} | {plain} | {lit} | {:+.1}% | {plain_ms:.3} ms | {cold_ms:.3} ms | {warm_ms:.3} ms",
                nodes.len(),
                100.0 * (lit as f64 - plain as f64) / plain.max(1) as f64,
            );
        }
    }
}

/// What light adds to what the game holds round each of the gate's four eyes
/// (`cubara_world::eyes`): every node of its own rings there
/// (`DEFAULT_RING_SCHEDULE`), built by the game's own job without light and
/// with it. A frame draws the part of these that is in view.
///
/// Corners and triangles as the GPU gets them, the water's with the land's.
/// `CENSUS_SQUASH` is how much flatter than wide the selection is, the game's
/// own 2 if it is not given.
fn gate_census(world: &World, registry: &BlockRegistry, blocks: TerrainBlocks) {
    use cubara_world::eyes::{flight_eye, ground_eye};
    let gen = WorldGen::new(world.seed());
    let land = cubara_world::eyes::resolve(&gen);
    let squash = std::env::var("CENSUS_SQUASH")
        .ok()
        .and_then(|k| k.parse().ok())
        .unwrap_or(2);
    // About as high over the ground as a player's eye: only the chunk it is
    // in counts here.
    let eyes = [
        ("valley", ground_eye(land.valley, 1.6)),
        ("pass", ground_eye(land.pass, 1.6)),
        ("peak", ground_eye(land.peak, 1.6)),
        ("flight", flight_eye(&land)),
    ];
    let layer_of = |_: &str| 0;
    let snapshot = world.snapshot();
    println!("eye | level | nodes | corners | with light | more | triangles | with light | more");
    for (name, eye) in eyes {
        let [x, y, z] = eye.map(|c| (c.floor() as i32).div_euclid(16));
        let nodes = desired_nodes_3d(
            ChunkCoord::new(x, y, z),
            squash,
            cubara_world::node::DEFAULT_RING_SCHEDULE,
        );
        let facts = FactsCache::new(blocks, registry);
        // Corners and triangles of a node, its water with its land.
        let drawn = |node: NodeKey, land: Option<&FactsCache>| {
            let built = build_node_lit(&snapshot, registry, &layer_of, node, blocks, land);
            let meshes = built.geometry.iter().map(|g| &g.mesh).chain(&built.water);
            meshes.fold([0usize; 2], |sum, mesh| {
                [
                    sum[0] + mesh.vertices.len(),
                    sum[1] + mesh.indices.len() / 3,
                ]
            })
        };
        // A level: its nodes, then corners and triangles without light, then
        // with it.
        let mut levels = [[0usize; 5]; 4];
        for &node in &nodes {
            let (plain, lit) = (drawn(node, None), drawn(node, Some(&facts)));
            let row = &mut levels[node.level as usize];
            let add = [1, plain[0], plain[1], lit[0], lit[1]];
            *row = std::array::from_fn(|i| row[i] + add[i]);
        }
        let all = levels.iter().fold([0usize; 5], |sum, row| {
            std::array::from_fn(|i| sum[i] + row[i])
        });
        let more = |plain: usize, lit: usize| {
            let more = lit as i64 - plain as i64;
            format!(
                "{more:+} ({:+.2}%)",
                100.0 * more as f64 / plain.max(1) as f64
            )
        };
        let line =
            |level: &str, [nodes, corners, triangles, lit_corners, lit_triangles]: [usize; 5]| {
                println!(
                "{name} | {level} | {nodes} | {corners} | {lit_corners} | {} | {triangles} | {lit_triangles} | {}",
                more(corners, lit_corners),
                more(triangles, lit_triangles),
            );
            };
        for (level, row) in levels.iter().enumerate() {
            line(&level.to_string(), *row);
        }
        line("all", all);
    }
}

/// The directions the wood eye looks in, as the bench turns: level by level round
/// a third of a circle, a quarter down.
const LOOKS: usize = 10;
/// The game's screen: 1920 x 1080 with 60 degrees from top to bottom.
const ASPECT: f64 = 1920.0 / 1080.0;

/// Whether the box is in the view from `eye` along the bench's look `n`: outside if it
/// lies wholly behind one of the view's four sides.
fn in_view(n: usize, eye: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let yaw = 0.25 + 2.5 * (n as f64 + 0.5) / LOOKS as f64;
    let long = (1.0f64 + 0.25 * 0.25).sqrt();
    let ahead = [yaw.cos() / long, -0.25 / long, yaw.sin() / long];
    let right = [-yaw.sin(), 0.0, yaw.cos()];
    let up = [
        right[1] * ahead[2] - right[2] * ahead[1],
        right[2] * ahead[0] - right[0] * ahead[2],
        right[0] * ahead[1] - right[1] * ahead[0],
    ];
    let tall = 30f64.to_radians().tan();
    let sides = [(right, tall * ASPECT), (up, tall)].map(|(across, half)| {
        [1.0, -1.0].map(|s| std::array::from_fn::<f64, 3, _>(|a| ahead[a] * half + s * across[a]))
    });
    sides.iter().flatten().all(|side| {
        // The corner furthest to the inside.
        let far = |a: usize| if side[a] > 0.0 { hi[a] } else { lo[a] };
        (0..3).map(|a| (far(a) - eye[a]) * side[a]).sum::<f64>() >= 0.0
    })
}

/// The triangles of the oak's model, a trunk `height` blocks tall: meshed as
/// `cubara-render`'s `build_oak_mesh` meshes it, on its own.
fn oak_triangles(ctx: &MeshContext, oak: [cubara_voxel::BlockId; 2], wood: Wood) -> u64 {
    let model = |height: i32| {
        let (min, max) = cubara_voxel::tree_bounds(height, wood.crown);
        let dims = std::array::from_fn(|a| (max[a] - min[a] + 1) as usize);
        let chunk = cubara_voxel::AnisoChunk::from_fn(dims, [1, 1, 1], |x, y, z| {
            let [x, y, z] = [x as i32 + min[0], y as i32, z as i32 + min[2]];
            match cubara_voxel::tree_part_at(x.abs(), z.abs(), y, height, wood.crown) {
                Some(cubara_voxel::TreePart::Trunk) => oak[0],
                Some(cubara_voxel::TreePart::Canopy) => oak[1],
                None => cubara_voxel::BlockId::AIR,
            }
        });
        let mesh = chunk.build_mesh_with_neighbours(ctx, |_, _, _| false, |_, _, _| false);
        mesh.indices.len() as u64 / 3
    };
    let (lo, hi) = wood.height;
    (lo..=hi).map(model).sum::<u64>() / (hi - lo + 1) as u64
}

/// What a wood costs (`docs/BIOMES.md` §8.3, §11): `worlds` without and with it.
fn wood_census(worlds: [&World; 2], registry: &BlockRegistry, blocks: [TerrainBlocks; 2]) {
    let gen = worlds[1].generator();
    let wood = gen.wood().expect("a wood");
    let eye = cubara_world::eyes::wood_eye(gen).expect("a wood eye");
    let at = eye.map(f64::from);
    println!("the wood eye: {eye:?}");
    let layer_of = |_: &str| 0;
    let ctx = MeshContext {
        registry,
        layer_of: &layer_of,
    };
    let oak = blocks[1].oak.expect("an oak");
    let model = oak_triangles(&ctx, [oak.log, oak.leaves], wood);
    // Two arms and a trunk; half of it faces the eye.
    let boxes = 32;
    println!("an oak's model has {model} triangles, three boxes {boxes}");
    let [x, y, z] = eye.map(|c| (c.floor() as i32).div_euclid(16));
    let centre = ChunkCoord::new(x, y, z);
    let nodes = desired_nodes_3d(centre, 2, DEFAULT_RING_SCHEDULE);
    let desired: std::collections::HashSet<_> = nodes.iter().copied().collect();

    // A node's level, its box, and what it draws: land, models, boxes.
    type Held = (usize, [f64; 3], [f64; 3], [u64; 3]);
    let mut held: [Vec<Held>; 2] = Default::default();
    // Milliseconds a node that draws something, per level; the best of three rounds.
    let mut best = [[f64::MAX; 4]; 2];
    for round in 0..3 {
        for (on, world) in worlds.iter().enumerate() {
            let snapshot = world.snapshot();
            let facts = FactsCache::new(blocks[on], registry);
            let mut built = Vec::new();
            for (level, best) in best[on].iter_mut().enumerate() {
                let of_level = nodes.iter().filter(|n| n.level as usize == level);
                let of_level = of_level.copied().collect();
                let started = std::time::Instant::now();
                let lit = Some(&facts);
                // As the game draws them at rest: without the morph.
                let new =
                    mesh_nodes_at_rest(&snapshot, registry, &layer_of, of_level, blocks[on], lit);
                let took = started.elapsed().as_secs_f64() * 1e3;
                let drawn = new.iter().filter(|b| b.geometry.is_some()).count();
                *best = best.min(took / drawn.max(1) as f64);
                built.extend(new);
            }
            if round == 0 {
                // What the game draws of these: the nodes the eye could see.
                let links: std::collections::HashMap<_, _> =
                    built.iter().map(|b| (b.node, b.links)).collect();
                let sight = cubara_world::visibility::search(
                    &[centre],
                    &desired,
                    |n| links.get(&n).copied(),
                    |_| false,
                );
                for node in built.iter().filter(|b| sight.nodes.contains(&b.node)) {
                    let Some(geometry) = node.geometry.as_ref() else {
                        continue;
                    };
                    let b = geometry.world_aabb();
                    let mut lo = [b.min.x, b.min.y, b.min.z].map(f64::from);
                    let mut hi = [b.max.x, b.max.y, b.max.z].map(f64::from);
                    if !node.trees.is_empty() {
                        let r = f64::from(wood.crown.radius);
                        (lo[0], lo[2]) = (lo[0] - r, lo[2] - r);
                        (hi[0], hi[2]) = (hi[0] + r, hi[2] + r);
                        hi[1] += f64::from(wood.height.1 + 2);
                    }
                    let boxed = node.trees.iter().filter(|t| t.boxes).count() as u64;
                    let models = node.trees.len() as u64 - boxed;
                    let land = geometry.mesh.indices.len() as u64 / 3;
                    held[on].push((node.node.level as usize, lo, hi, [land, models, boxed]));
                }
            }
        }
    }
    println!("in view, the mean of {LOOKS} directions as the bench turns:");
    println!("level | wood | nodes | land | trees as models | as boxes | their triangles | all");
    for (on, held) in held.iter().enumerate() {
        let mut sums = [0u64; 5];
        for level in 0..4 {
            let mut row = [0u64; 4];
            for n in 0..LOOKS {
                for (_, lo, hi, [land, models, boxed]) in held.iter().filter(|h| h.0 == level) {
                    if in_view(n, at, *lo, *hi) {
                        let add = [1, *land, *models, *boxed];
                        row = std::array::from_fn(|i| row[i] + add[i]);
                    }
                }
            }
            let [nodes, land, models, boxed] = row.map(|v| v / LOOKS as u64);
            let trees = models * model + boxed * boxes;
            let all = [nodes, land, models, boxed, trees];
            sums = std::array::from_fn(|i| sums[i] + all[i]);
            println!(
                "{level} | {on} | {nodes} | {land} | {models} | {boxed} | {trees} | {}",
                land + trees
            );
        }
        let [nodes, land, models, boxed, trees] = sums;
        println!(
            "all | {on} | {nodes} | {land} | {models} | {boxed} | {trees} | {}",
            land + trees
        );
    }
    println!("ms a node that draws something, one thread, the best of three:");
    for level in 0..4 {
        let [off, on] = [best[0][level], best[1][level]];
        println!(
            "level {level} | {off:.3} | {on:.3} | {:+.1}%",
            100.0 * (on - off) / off
        );
    }
    println!("a far patch over the eye: faces, trees one by one, ms (the best of three)");
    for level in 3..=8u32 {
        let size = 32i64 << level;
        let key = PatchKey::new(
            level,
            (at[0] as i64).div_euclid(size) as i32,
            (at[2] as i64).div_euclid(size) as i32,
        );
        let of = |on: usize| {
            let with = Some(WithTrees {
                blocks: blocks[on],
                up_to_level: 6,
            });
            let mut ms = f64::MAX;
            let mut last = None;
            for _ in 0..3 {
                let started = std::time::Instant::now();
                last = Some(generate_with(worlds[on].generator(), key, with));
                ms = ms.min(started.elapsed().as_secs_f64() * 1e3);
            }
            let patch = last.expect("three rounds");
            (patch.faces.len(), patch.trees.len(), ms)
        };
        let ((f0, t0, ms0), (f1, t1, ms1)) = (of(0), of(1));
        println!(
            "quads of {} | {f0} and {t0}, {ms0:.2} ms | {f1} and {t1}, {ms1:.2} ms",
            key.quad()
        );
    }
}

fn pct(part: u64, whole: u64) -> f64 {
    100.0 * part as f64 / whole.max(1) as f64
}
