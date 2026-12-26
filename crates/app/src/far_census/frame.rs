//! **What a frame of the gate is made of, with the lands off and on** (#365): at each of the
//! landscape eyes at Low, along the bench's camera path, the triangles a frame hands the GPU
//! -- of the voxels by level and by what they are, of the near trees' models, of the far
//! terrain and of the far trees -- and how many of them face away from the eye, lie off the
//! screen, or are smaller than two pixels.
//!
//! Counts, not milliseconds: they are the same on any machine. Everything is the game's own,
//! as in the census above it, and the totals are the bench's own lines.
//!
//! ```bash
//! FRAME_CENSUS=off,on cargo test -p cubara --bin cubara frame_census -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};

use cubara_render::far_trees::{self, Fade, FarTreeSet, TreesInReach, REACH_MARGIN};
use cubara_render::{
    face_slots, faces_facing, TreeModelMesh, TreePlacement, TreeShapes, TreeSlots,
};
use cubara_voxel::{Mesh, StructureRegistry};
use cubara_world::{far_wood, light::FactsCache, TerrainBlocks};
use glam::Mat4;

use super::*;
use crate::far_streaming::FAR_QUAD_SCALE;
use crate::ring_schedule::Rings;

/// Of one kind of triangle, a frame: those handed to the GPU, and of them those that face
/// away, that face the eye off the screen, and that are seen smaller than two pixels.
#[derive(Clone, Copy, Default)]
struct Kind([f64; 4]);

/// By the part of the frame and by what it is; and the lines of plain counts.
type Counts = BTreeMap<(&'static str, String), Kind>;

/// One triangle whose corners are at `at`, seen from `eye` through `view_proj`.
fn fate(at: [Vec3; 3], (eye, view_proj): (Vec3, Mat4)) -> [f64; 4] {
    let away = (at[1] - at[0]).cross(at[2] - at[0]).dot(eye - at[0]) <= 0.0;
    let clip = at.map(|p| view_proj * p.extend(1.0));
    let past = |side: &dyn Fn(&Vec4) -> f32| clip.iter().all(|c| side(c) > c.w);
    let off = past(&|c| c.x) || past(&|c| -c.x) || past(&|c| c.y) || past(&|c| -c.y);
    let across = |axis: usize, pixels: u32| {
        let on = clip.map(|c| c[axis] / c.w * pixels as f32 / 2.0);
        on.into_iter().fold(f32::MIN, f32::max) - on.into_iter().fold(f32::MAX, f32::min)
    };
    let in_front = clip.iter().all(|c| c.w > 0.0);
    let small = in_front && across(0, SIZE.0).max(across(1, SIZE.1)) < 2.0;
    let one = |yes: bool| f64::from(u8::from(yes));
    [
        1.0,
        one(away),
        one(!away && off),
        one(!away && !off && small),
    ]
}

fn add(counts: &mut Counts, key: (&'static str, String), more: [f64; 4]) {
    let own = &mut counts.entry(key).or_default().0;
    for (sum, more) in own.iter_mut().zip(more) {
        *sum += more;
    }
}

/// One node of the near voxels in sight.
struct Near {
    level: u32,
    origin: Vec3,
    scale: f32,
    mesh: Mesh,
    bounds: Aabb,
    trees: Vec<TreePlacement>,
    tree_model: cubara_render::TreeModel,
    /// The box with its trees in it.
    with_trees: Aabb,
}

/// The nodes the bench draws from `eye`, meshed and searched for sight as it does.
fn near_of(
    world: &cubara_world::World,
    registry: &cubara_voxel::BlockRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    structures: &StructureRegistry,
    (eye, rings): ([f32; 3], Rings),
) -> Vec<Near> {
    let blocks = TerrainBlocks::from_registry(registry)
        .with_oak(structures, registry)
        .with_ores(&crate::game::load_ore_registry(), registry);
    let schedule = node::schedule_within(rings.schedule(), rings.reach_chunks());
    let center = ChunkCoord::from_world_pos(eye);
    let squash = crate::streaming::VERTICAL_LOD_SQUASH;
    let nodes = node::desired_nodes_3d(center, squash, &schedule);
    let land = FactsCache::new(blocks, registry);
    let meshed = cubara_world::mesh::mesh_nodes_at_rest(
        world,
        registry,
        layer_of,
        nodes,
        blocks,
        Some(&land),
    );
    let desired: HashSet<_> = meshed.iter().map(|b| b.node).collect();
    let links: HashMap<_, _> = meshed.iter().map(|b| (b.node, b.links)).collect();
    let sight = cubara_world::visibility::search(
        &[center],
        &desired,
        |n| links.get(&n).copied(),
        |_| false,
    );
    let (low, high) = TreeShapes::of(structures).local_bounds();
    let of = |built: cubara_world::mesh::BuiltNode| {
        let n = crate::streaming::to_meshed_node(built)?;
        let origin = Vec3::from(n.origin.map(|v| v as f32));
        let bounds = n.local_aabb.translated(origin);
        let with_trees = n.trees.iter().fold(bounds, |b, t| {
            let foot = Vec3::from(t.base.map(|v| v as f32));
            Aabb::new(b.min.min(foot + low), b.max.max(foot + high))
        });
        Some(Near {
            level: n.id.level,
            origin,
            scale: n.scale,
            mesh: n.mesh,
            bounds,
            trees: n.trees,
            tree_model: n.tree_model,
            with_trees,
        })
    };
    let seen = meshed.into_iter().filter(|b| sight.nodes.contains(&b.node));
    seen.filter_map(of).collect()
}

/// A model's corner on the tree `t`, turned as the tree is (`trees.wgsl`'s `as_it_looks`).
fn on_tree(p: [f32; 3], foot: Vec3, turn: u8) -> Vec3 {
    let (x, z) = (p[0] - 0.5, p[2] - 0.5);
    let (x, z) = match turn % 4 {
        0 => (x, z),
        1 => (-z, x),
        2 => (-x, -z),
        _ => (z, -x),
    };
    foot + Vec3::new(x + 0.5, p[1], z + 0.5)
}

/// Everything a frame of `gate_eye` is made of, on average over the path.
fn frame_of(gate_eye: &GateEye, woods: bool) -> Counts {
    let eye = Vec3::from(gate_eye.eye);
    let world = crate::lands::world_of_the_bench(woods);
    let structures = crate::lands::structures(woods);
    let mut registry = cubara_render::load_registry();
    if woods {
        registry = registry.with_the_leaves_of(&structures);
    }
    let layers = cubara_render::materials::TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    const PARTS: [&str; 3] = ["ground", "leaves", "trunks"];
    let mut part_of: HashMap<u32, usize> = HashMap::new();
    for name in registry.texture_names() {
        let leaves = usize::from(name.contains("leaves"));
        part_of.insert(
            layer_of(name),
            leaves + 2 * usize::from(name.contains("_log_")),
        );
    }
    let rings = Rings::at(FarQuality::Low, None);
    let near = near_of(
        &world,
        &registry,
        &layer_of,
        &structures,
        (gate_eye.eye, rings),
    );
    let shapes = TreeShapes::of(&structures);
    let (oaks, silhouettes) = cubara_render::tree_model_meshes(&registry, &structures, &layer_of);
    // And as they are handed over: of two faces of a model the one on the eye's side.
    let slots_of = |models: &[TreeModelMesh]| -> Vec<TreeSlots> {
        models.iter().map(|m| face_slots(m, false)).collect()
    };
    let (oak_slots, silhouette_slots) = (slots_of(&oaks), slots_of(&silhouettes));

    let schedule = node::schedule_within(rings.schedule(), rings.reach_chunks());
    let (min, max) = node::covered_box_3d(ChunkCoord::from_world_pos(gate_eye.eye), &schedule);
    let hole = far::Hole {
        min: min.map(|c| f64::from(c * 16)),
        max: max.map(|c| f64::from(c * 16)),
    };
    let at = gate_eye.eye.map(f64::from);
    let view = far_view_scaled(at, SIZE.1, Some(hole), FarQuality::Low, FAR_QUAD_SCALE);
    let view = view.expect("a quality that draws the far terrain");
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    let with = crate::far_trees::with_trees(blocks, &view, SIZE.1);
    let patches = far::build_with(world.worldgen(), &view, with);
    let scene = Scene::of(eye, hole, &patches);
    let stand_ins = far_trees::stand_ins(&registry, &structures, &layer_of);
    let slots = stand_ins[0].slots().len() as f64;
    let mut set = FarTreeSet::new(&shapes, &stand_ins);
    for (id, p) in patches.iter().enumerate() {
        set.insert(id as u64, crate::far_trees::to_far_trees(p));
    }
    set.set_hole(Some((min.map(|c| c * 16), max.map(|c| c * 16))));
    // Which kind of tree a stand-in is, by name.
    let kinds: Vec<String> = structures.kinds().map(|def| def.name.clone()).collect();
    let kind_of: Vec<String> = match structures.woods() {
        Some(crowns) => crowns
            .forms()
            .map(|crown| kinds[crown.kind()].clone())
            .collect(),
        None => vec!["cubara:oak".to_string(); stand_ins.len()],
    };
    let name = |k: u32| {
        let own = kind_of[k as usize].trim_start_matches("cubara:");
        format!("{own}, {:.0} blocks", stand_ins[k as usize].tall)
    };

    let mut counts = Counts::new();
    let fades = (far_trees::px_per_block(SIZE.1), Fade::GAME);
    let mut in_reach = TreesInReach::default();
    set.in_reach((eye, [0; 3]), fades, REACH_MARGIN, &mut in_reach);
    let held = set.len() as f64 * YAWS as f64;
    add(
        &mut counts,
        ("far trees held", String::new()),
        [held, 0.0, 0.0, 0.0],
    );
    let (mut runs, mut shown) = (Vec::new(), Vec::new());
    let mut unused = Census::default();
    for s in 0..YAWS {
        let frame = 200.0 + (s as f32 + 0.5) * 2000.0 / YAWS as f32;
        let yaw = frame / 240.0 * 0.3;
        let dir = glam::vec3(yaw.cos(), -0.25, yaw.sin());
        let view_proj = CameraUniform::look_view_proj(SIZE.0 as f32 / SIZE.1 as f32, eye, dir);
        let frustum = Frustum::from_view_proj(view_proj);
        for n in &near {
            if frustum.intersects_aabb(&n.bounds) {
                let facing = faces_facing(&n.bounds, eye);
                let place = |v: &cubara_voxel::Vertex| {
                    let p = Vec3::new(v.x() as f32, v.y() as f32, v.z() as f32);
                    n.origin + p * n.scale
                };
                let mut of_parts = [[0.0; 4]; PARTS.len()];
                for t in n.mesh.indices.chunks(3) {
                    let corners = [t[0], t[1], t[2]].map(|i| &n.mesh.vertices[i as usize]);
                    if facing[corners[0].face() as usize] {
                        let own = &mut of_parts[part_of[&corners[0].tex_layer()]];
                        let more = fate(corners.map(place), (eye, view_proj));
                        own.iter_mut()
                            .zip(more)
                            .for_each(|(sum, more)| *sum += more);
                    }
                }
                for (part, own) in PARTS.iter().zip(of_parts) {
                    let key = format!("level {}, {part}", n.level);
                    add(&mut counts, ("voxels", key), own);
                }
            }
            if n.trees.is_empty() || !frustum.intersects_aabb(&n.with_trees) {
                continue;
            }
            let (models, slots) = match n.tree_model {
                cubara_render::TreeModel::Oak => (&oaks, &oak_slots),
                cubara_render::TreeModel::Silhouette => (&silhouettes, &silhouette_slots),
            };
            for t in &n.trees {
                let model = &models[shapes.form(t)];
                let [x, y, z] = t.base;
                let foot = [x, y - shapes.sunk(t.height, t.look), z];
                let foot = Vec3::from(foot.map(|v| v as f32));
                let key = ("near trees' models", format!("level {}", n.level));
                for t3 in model.indices.chunks(3) {
                    let at = [t3[0], t3[1], t3[2]]
                        .map(|i| on_tree(model.vertices[i as usize].position, foot, t.look.turn));
                    add(&mut counts, key.clone(), fate(at, (eye, view_proj)));
                }
                let key = (
                    "near trees' models, handed over",
                    format!("level {}", n.level),
                );
                for slot in slots[shapes.form(t)].corners.chunks(4) {
                    let own = |k: usize, side: usize| {
                        on_tree(slot[k].faces[side].position, foot, t.look.turn)
                    };
                    // Where the slot's one face goes over into the other, and which way the
                    // axis they lie across runs, on the tree as it is turned.
                    let [axis, at] = slot[0].slot;
                    let unit = |of: f32| {
                        let mut p = [0.5, 0.0, 0.5];
                        p[axis as usize] = of;
                        on_tree(p, foot, t.look.turn)
                    };
                    let way = unit(at + 1.0) - unit(at);
                    let side = usize::from((eye - unit(at)).dot(way) <= 0.0);
                    for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                        let at = [own(a, side), own(b, side), own(c, side)];
                        add(&mut counts, key.clone(), fate(at, (eye, view_proj)));
                    }
                }
                let key = ("near trees", format!("level {}", n.level));
                add(&mut counts, key, [1.0, 0.0, 0.0, 0.0]);
            }
        }
        let in_view = scene.in_view(&frustum);
        for (i, first, count) in scene.runs(&in_view, (&frustum, eye), FarCulling::default()) {
            for face in &scene.faces[i][first as usize..(first + count) as usize] {
                let part = match (face.rock, face.water) {
                    (_, true) => "water",
                    (far_wood::LEAVES, _) => "a standing wood",
                    _ => "ground",
                };
                let way = if face.dir == FarDir::Top {
                    "tops"
                } else {
                    "sides"
                };
                let key = ("far terrain", format!("{part}, {way}"));
                let patch = scene.placement[i];
                let seen = (eye, scene.hidden);
                triangles(face, patch, scene.hole, view_proj, seen, &mut unused, |t| {
                    let is = |fate| f64::from(u8::from(t.fate == fate));
                    let small = t.fate == Fate::Front && t.face_px.is_some_and(|px| px < 2.0);
                    let away = is(Fate::Back) + is(Fate::EdgeOn) + is(Fate::ZeroArea);
                    let small = f64::from(u8::from(small));
                    add(
                        &mut counts,
                        key.clone(),
                        [1.0, away, is(Fate::OffScreen), small],
                    );
                });
            }
        }
        set.visible(&frustum, (eye, [0; 3]), fades, &mut shown);
        in_reach.in_view(&frustum, &mut runs);
        let handed = |k: &std::ops::Range<u32>| k.start as usize..k.end as usize;
        let drawn = runs.iter().flat_map(|run| &in_reach.trees[handed(run)]);
        for (part, trees) in [
            (
                "far trees in reach",
                in_reach.trees.iter().collect::<Vec<_>>(),
            ),
            ("far trees handed over", drawn.collect()),
            ("far trees seen", shown.iter().collect()),
        ] {
            for t in trees {
                add(&mut counts, (part, name(t.height)), [1.0, 0.0, 0.0, 0.0]);
            }
        }
        let own = [runs.len() as f64, 0.0, 0.0, 0.0];
        add(&mut counts, ("far trees' draws", String::new()), own);
        let own = [shown.len() as f64 * slots * 2.0, 0.0, 0.0, 0.0];
        add(&mut counts, ("far trees' triangles", String::new()), own);
    }
    counts
}

/// The two lands' counts of one eye beside each other: a line a part, and its total.
fn print(eye: &GateEye, lands: &[(bool, Counts)]) {
    println!(
        "\n{} at Low, a frame: handed over (away / off screen / under 2 px)",
        eye.name
    );
    let keys: std::collections::BTreeSet<_> = lands.iter().flat_map(|(_, c)| c.keys()).collect();
    let parts: std::collections::BTreeSet<_> = keys.iter().map(|k| k.0).collect();
    let cell = |k: [f64; 4]| {
        let [all, away, off, small] = k.map(|n| per_frame(n, YAWS as f64));
        if k[1] + k[2] + k[3] > 0.0 {
            format!("{all} ({away} / {off} / {small})")
        } else {
            all
        }
    };
    let heads: Vec<String> = lands.iter().map(|(b, _)| format!("{b:?}")).collect();
    println!("| | {} |", heads.join(" | "));
    println!("|---{}|", "|--:".repeat(lands.len()));
    for part in parts {
        let sums: Vec<String> = lands
            .iter()
            .map(|(_, counts)| {
                let own = counts.iter().filter(|(k, _)| k.0 == part);
                let sum = own.fold([0.0; 4], |sum, (_, k)| {
                    std::array::from_fn(|i| sum[i] + k.0[i])
                });
                cell(sum)
            })
            .collect();
        println!("| **{part}** | {} |", sums.join(" | "));
        for key in keys.iter().filter(|k| k.0 == part && !k.1.is_empty()) {
            let of = |(_, counts): &(bool, Counts)| {
                counts.get(*key).map_or("-".to_string(), |k| cell(k.0))
            };
            let row: Vec<String> = lands.iter().map(of).collect();
            println!("| {} | {} |", key.1, row.join(" | "));
        }
    }
}

/// A thread an eye: each builds what the bench builds, on one.
#[test]
#[ignore]
fn frame_census() {
    let var = |name: &str, all: &str| std::env::var(name).unwrap_or(all.to_string());
    let lands: Vec<bool> = var("FRAME_CENSUS", "off,on")
        .split(',')
        .map(|word| match word {
            "off" => false,
            "on" => true,
            _ => panic!("FRAME_CENSUS: the woods off or on, not {word}"),
        })
        .collect();
    let named = var("FRAME_CENSUS_EYES", "valley,pass,peak,flight");
    let eyes = crate::bench::eyes_named(&crate::bench::landscape_eyes().0, Some(&named));
    let eyes = eyes.expect("the gate's eyes");
    let of_the_lands: Vec<Vec<Counts>> = lands
        .iter()
        .map(|&woods| {
            std::thread::scope(|scope| {
                let each = eyes
                    .iter()
                    .map(|eye| scope.spawn(move || frame_of(eye, woods)));
                let each: Vec<_> = each.collect();
                each.into_iter()
                    .map(|t| t.join().expect("counted"))
                    .collect()
            })
        })
        .collect();
    let mut of_the_lands: Vec<_> = of_the_lands.into_iter().map(Vec::into_iter).collect();
    for eye in &eyes {
        let counts = of_the_lands.iter_mut().map(|of| of.next().expect("an eye"));
        let counts: Vec<_> = lands.iter().copied().zip(counts).collect();
        print(eye, &counts);
    }
}
