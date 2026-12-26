//! **A node drawn late stands over what replaces it** (issue #423;
//! `docs/PHASE3_ARCHITECTURE.md` §9.25), through the window's own renderer
//! with no window: the cover pass (`cover.wgsl`) and the swept trees
//! (`trees.wgsl`) on the GPU.
//!
//! The level-3 nodes holding the ground of #432's steep mountain, and of the
//! wooded hills round spawn, are drawn where their level-1 descendants
//! should already stand -- late, wholly (`late_rise` 1: the eye is well
//! inside the level-2 band's start) -- against those descendants drawn as
//! the finished frame, trees and all, with nothing (magenta) beyond either.
//! From above, looking out over the ground in four directions, every pixel
//! that shows land in the finished frame shows land late too: no sky where
//! it has land. With the morph off nothing stands late, the cover pass draws
//! nothing and no tree is swept, and the coarse mean's skyline lets the sky
//! through where the descendants stand higher -- so the views see the case
//! the cover exists for.

use std::path::Path;

use cubara_render::{
    ArenaCapacity, CameraPose, Hud, Leaving, MeshedNode, MorphParams, NodeId, Renderer, TreeModel,
    TreePlacement,
};
use cubara_voxel::{Aabb, AnisoChunk, BlockId, ColumnRows, LateCover, MeshContext, WallLayers};
use cubara_world::mesh::{build_node, BuiltNode};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, World};

/// The one GPU setup/teardown lock every GPU test binary in this crate
/// shares (issues #265 and #412); see its own doc comment.
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

const NOTHING: wgpu::Color = wgpu::Color {
    r: 1.0,
    g: 0.0,
    b: 1.0,
    a: 1.0,
};

const SIZE: (u32, u32) = (512, 384);

fn shows_nothing(p: &[u8]) -> bool {
    p[0] >= 250 && p[1] <= 5 && p[2] >= 250
}

/// The game's level-2 band at the default schedule (416 to 480 blocks,
/// `cubara_world::morph::morph_bands`) and no other: a level-3 node nearer
/// than 416 blocks stands wholly late, and the level-1 nodes of the
/// finished frame neither stand late (level 0 has no band) nor morph (level
/// 1 has none), so they draw their own tops. Chosen for the test: the game
/// draws level 1 morphed in its band, which only moves it toward level 2.
fn late_morph() -> MorphParams {
    MorphParams {
        bands: [None, None, Some((416.0, 480.0)), None],
        squash: 2.0,
        shift: 48.0,
    }
}

/// [`BuiltNode`] as the game hands it over (`cubara_app::streaming::
/// to_meshed_node`): the oak up to level 2, its silhouette at level 3.
fn meshed(built: BuiltNode) -> Option<MeshedNode> {
    let geometry = built.geometry?;
    Some(MeshedNode {
        id: NodeId {
            level: built.node.level,
            pos: built.node.pos,
        },
        origin: geometry.origin,
        scale: geometry.scale,
        mesh: geometry.mesh,
        late_cover: geometry.late_cover,
        water: None,
        local_aabb: geometry.local_aabb,
        trees: built
            .trees
            .iter()
            .map(|t| TreePlacement {
                base: [t.site.x, t.site.base, t.site.z],
                height: t.site.height,
                morph: t.morph,
                rise: t.rise,
                drop: t.drop,
                boxes: t.boxes,
                look: t.site.look,
            })
            .collect(),
        tree_model: if built.node.level <= 2 {
            TreeModel::Oak
        } else {
            TreeModel::Silhouette
        },
        rise: 0.0,
    })
}

fn draw(renderer: &mut Renderer, camera: CameraPose) -> Vec<u8> {
    renderer.render(
        camera,
        None,
        None,
        &[],
        Hud {
            hotbar: None,
            panel: None,
            health: None,
            breath: None,
            crosshair: false,
            menu: None,
        },
        0.0,
    );
    renderer
        .read_frame()
        .expect("an offscreen renderer reads its frame back")
        .pixels
}

/// Draw until every handed-over mesh is up and every leaver gone.
fn settle(renderer: &mut Renderer, camera: CameraPose) {
    for _ in 0..600 {
        draw(renderer, camera);
        if renderer.uploads_pending() == 0 {
            draw(renderer, camera);
            return;
        }
    }
    panic!("the uploads never finished");
}

/// Pixels of `late` that show nothing where `finished` shows land.
fn see_through(late: &[u8], finished: &[u8]) -> usize {
    late.as_chunks::<4>()
        .0
        .iter()
        .zip(finished.as_chunks::<4>().0)
        .filter(|(l, f)| shows_nothing(&l[..]) && !shows_nothing(&f[..]))
        .count()
}

/// The frame as a PNG in `CUBARA_COVER_FRAMES`, if set.
fn dump(name: &str, frame: &[u8]) {
    let Ok(dir) = std::env::var("CUBARA_COVER_FRAMES") else {
        return;
    };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("the frames' directory");
    image::save_buffer(
        dir.join(format!("{name}.png")),
        frame,
        SIZE.0,
        SIZE.1,
        image::ExtendedColorType::Rgba8,
    )
    .expect("a frame written");
}

/// The real terrain palette with its trees, as the game plays it.
fn blocks(registry: &cubara_voxel::BlockRegistry) -> TerrainBlocks {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let structures = cubara_voxel::StructureRegistry::load(&root.join("assets/structures"))
        .expect("assets/structures");
    TerrainBlocks::from_registry(registry).with_oak(&structures, registry)
}

/// What [`stand_late_at`] counted at one place: the pixels of nothing where
/// the finished frame has land -- late under the morph, late with no morph
/// drawn and the schedule's bands handed in (`--transition dither`,
/// `--no-morph`), and bare -- and how many trees the finished frame stands.
struct Through {
    late: usize,
    late_unmorphed: usize,
    bare: usize,
    trees: usize,
}

/// One place: the column of level-3 nodes over block `(px, pz)`, every slab
/// that holds some of its ground, late and bare, against their level-1
/// nodes.
fn stand_late_at(name: &str, (px, pz): (i32, i32)) -> Option<Through> {
    let world = World::over_test_land(cubara_world::DEFAULT_SEED);
    let snapshot = world.snapshot();
    let extent = 16 << 3;
    let (nx, nz) = (px.div_euclid(extent), pz.div_euclid(extent));
    let (x0, z0) = (nx * extent, nz * extent);
    let (mut low, mut high) = (i32::MAX, i32::MIN);
    for z in z0..z0 + extent {
        for x in x0..x0 + extent {
            let top = snapshot.column(x, z).top;
            low = low.min(top);
            high = high.max(top);
        }
    }
    let slabs: Vec<NodeKey> = (low.div_euclid(extent)..=high.div_euclid(extent))
        .map(|ny| NodeKey::new(3, [nx, ny, nz]))
        .collect();
    // Over the middle of the nodes, above their highest column and its
    // tallest tree, looking out and down.
    let eye = |look: [f32; 3]| CameraPose {
        eye: glam::DVec3::new(
            (x0 + extent / 2) as f64,
            (high + 24) as f64,
            (z0 + extent / 2) as f64,
        ),
        look_dir: glam::Vec3::from(look).normalize(),
    };
    let views = [
        ("east", [1.0, -0.3, 0.0]),
        ("west", [-1.0, -0.3, 0.0]),
        ("south", [0.0, -0.3, 1.0]),
        ("north", [0.0, -0.3, -1.0]),
    ];
    let (mut renderer, assets) =
        Renderer::offscreen(SIZE.0, SIZE.1, eye(views[0].1), ArenaCapacity::FLOOR)?;
    renderer.set_clear_color(NOTHING);
    let blocks = blocks(&assets.registry);
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let build = |node: NodeKey| {
        meshed(build_node(
            &snapshot,
            &assets.registry,
            &layer_of,
            node,
            blocks,
        ))
    };

    // The finished frame: every level-1 node of the slabs.
    let fine: Vec<MeshedNode> = slabs
        .iter()
        .flat_map(|s| {
            (0..64).map(move |i| {
                NodeKey::new(
                    1,
                    [
                        s.pos[0] * 4 + i % 4,
                        s.pos[1] * 4 + (i / 4) % 4,
                        s.pos[2] * 4 + i / 16,
                    ],
                )
            })
        })
        .filter_map(&build)
        .collect();
    let coarse: Vec<MeshedNode> = slabs.iter().copied().filter_map(&build).collect();
    let trees = fine.iter().map(|n| n.trees.len()).sum();
    assert!(
        fine.len() >= 16 && !coarse.is_empty(),
        "{name}: {} level-1 and {} level-3 nodes hold the ground",
        fine.len(),
        coarse.len()
    );
    let fine_ids: Vec<NodeId> = fine.iter().map(|n| n.id).collect();

    renderer.set_morph(late_morph());
    renderer.apply_node_updates([], fine);
    settle(&mut renderer, eye(views[0].1));
    let finished: Vec<Vec<u8>> = views
        .iter()
        .map(|&(view, look)| {
            let frame = draw(&mut renderer, eye(look));
            dump(&format!("{name}-{view}-finished"), &frame);
            frame
        })
        .collect();

    // The same ground, the level-3 nodes standing in for the level-1 ones.
    // Brought in with the morph off, so that nothing has stood late when
    // the first bare frames are drawn: they are what "at rest" looks like,
    // not what is left after a late frame. (Brought in under the late
    // morph, as this test first did it, the nodes stood late while they
    // settled, both bare passes came after a late one, and a slot never put
    // back to 0 looked the same in both: mutation M12 survived.)
    renderer.set_morph(MorphParams::OFF);
    renderer.apply_node_updates(fine_ids.into_iter().map(Leaving::from), coarse);
    settle(&mut renderer, eye(views[0].1));
    // Bare, late, and bare again: once nothing stands late any more, the
    // frame is the one drawn before anything did -- no tree left swept, no
    // cover left standing (the slots set late are put back).
    let mut through = Vec::new();
    let mut frames = Vec::new();
    // `schedule`: the bands handed in for lateness beside the drawn morph
    // (`Renderer::set_late_bands`). "late, no morph drawn" is the frame of
    // `--transition dither` and `--no-morph`: nothing morphs, and the node
    // stands late by the schedule's band all the same.
    for (morph, schedule, how) in [
        (MorphParams::OFF, MorphParams::OFF, "bare"),
        (late_morph(), MorphParams::OFF, "late"),
        (MorphParams::OFF, MorphParams::OFF, "bare again"),
        (MorphParams::OFF, late_morph(), "late, no morph drawn"),
        (MorphParams::OFF, MorphParams::OFF, "bare a third time"),
    ] {
        renderer.set_morph(morph);
        renderer.set_late_bands(schedule);
        let mut sum = 0;
        let mut these = Vec::new();
        for (&(view, look), finished) in views.iter().zip(&finished) {
            let frame = draw(&mut renderer, eye(look));
            dump(&format!("{name}-{view}-{how}"), &frame);
            let n = see_through(&frame, finished);
            println!("{name}, {how}, looking {view}: {n} pixels of nothing where the finished frame has land");
            sum += n;
            these.push(frame);
        }
        through.push(sum);
        frames.push(these);
    }
    for again in [2, 4] {
        for (v, (before, after)) in frames[0].iter().zip(&frames[again]).enumerate() {
            let changed = before
                .as_chunks::<4>()
                .0
                .iter()
                .zip(after.as_chunks::<4>().0)
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                changed, 0,
                "{name}, looking {}: back at rest after standing late, {changed} pixels differ",
                views[v].0
            );
        }
    }
    Some(Through {
        late: through[1],
        late_unmorphed: through[3],
        bare: through[0],
        trees,
    })
}

#[test]
fn a_late_node_shows_no_sky_where_what_replaces_it_shows_land() {
    let _gpu = gpu_lifecycle::lock();
    let (mut late, mut unmorphed, mut bare) = (0, 0, 0);
    for (name, at) in [("steep mountain", (336 * 16, 213 * 16)), ("hills", (0, 0))] {
        let Some(through) = stand_late_at(name, at) else {
            cubara_render::headless::skip_or_require_gpu(
                "a_late_node_shows_no_sky_where_what_replaces_it_shows_land",
            );
            return;
        };
        println!("{name}: {} trees in the finished frame", through.trees);
        late += through.late;
        unmorphed += through.late_unmorphed;
        bare += through.bare;
    }
    assert!(
        bare > 0,
        "with nothing standing late the coarse mean let no sky through: the views do not see the case"
    );
    assert_eq!(
        late, 0,
        "a late node let the sky through where what replaces it stands ({bare} without the cover)"
    );
    assert_eq!(
        unmorphed, 0,
        "with no morph drawn (--transition dither, --no-morph) a late node let the sky through \
         where what replaces it stands ({bare} without the cover)"
    );
}

/// The mean colour of a frame's land, `[r, g, b]` of 0 to 255, and how many
/// pixels it is the mean of.
fn mean_colour(frame: &[u8]) -> ([f64; 3], usize) {
    let land: Vec<&[u8; 4]> = frame
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| !shows_nothing(&p[..]))
        .collect();
    let mean = [0, 1, 2]
        .map(|c| land.iter().map(|p| f64::from(p[c])).sum::<f64>() / land.len().max(1) as f64);
    (mean, land.len())
}

/// **What a late node raises looks like the block standing there.** A block
/// of grass 10 high, drawn late under an envelope 40 high, against the same
/// block 40 high at rest, both seen square from the side: the raised top's
/// walls wear the block's side, soil under a rim of grass. While they wore
/// its top, a hillside whose finer nodes had not landed turned a flat bright
/// green until they did.
#[test]
fn what_a_late_node_raises_looks_like_the_block_standing_there() {
    let _gpu = gpu_lifecycle::lock();
    // Level with the wall and square to it: no top is in the frame.
    let camera = CameraPose {
        eye: glam::dvec3(-40.0, 25.0, 64.0),
        look_dir: glam::Vec3::X,
    };
    let Some((mut renderer, assets)) =
        Renderer::offscreen(SIZE.0, SIZE.1, camera, ArenaCapacity::FLOOR)
    else {
        cubara_render::headless::skip_or_require_gpu(
            "what_a_late_node_raises_looks_like_the_block_standing_there",
        );
        return;
    };
    renderer.set_clear_color(NOTHING);
    renderer.set_morph(late_morph());
    let grass = assets.registry.id_of("cubara:grass").expect("grass");
    let layer_of = |name: &str| assets.layers.layer_of(name);
    let id = NodeId {
        level: 3,
        pos: [0, 0, 0],
    };
    const HIGH: usize = 40;
    let mut stand = |rows: usize| {
        let chunk = AnisoChunk::from_fn([16, 64, 16], [8, 1, 8], |_, y, _| {
            if y < rows {
                grass
            } else {
                BlockId::AIR
            }
        })
        .with_envelope(vec![
            ColumnRows {
                top: rows as i16,
                high: HIGH as i16,
                low: rows as i16,
            };
            256
        ]);
        let mesh = chunk.build_mesh(&MeshContext {
            registry: &assets.registry,
            layer_of: &layer_of,
        });
        let envelope = chunk.envelope().expect("given above");
        let walls = WallLayers::of(&assets.registry, &layer_of);
        let late_cover = LateCover::of(&mesh, &envelope, &walls);
        assert_eq!(late_cover.max_rise() as usize, HIGH - rows);
        renderer.apply_node_updates([Leaving::from(id)], []);
        settle(&mut renderer, camera);
        renderer.apply_node_updates(
            [],
            [MeshedNode {
                id,
                origin: [0; 3],
                scale: 1.0,
                mesh,
                late_cover,
                water: None,
                local_aabb: Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(128.0)),
                trees: Vec::new(),
                tree_model: TreeModel::Silhouette,
                rise: 0.0,
            }],
        );
        settle(&mut renderer, camera);
        let frame = draw(&mut renderer, camera);
        dump(&format!("grass {rows} high under {HIGH}"), &frame);
        frame
    };
    let (raised, standing) = (stand(10), stand(HIGH));
    let ((a, n), (b, m)) = (mean_colour(&raised), mean_colour(&standing));
    println!("raised {a:.1?} over {n} pixels, standing {b:.1?} over {m}");
    assert!(m > 100_000, "the wall does not fill the frame: {m} pixels");
    assert!(n.abs_diff(m) <= SIZE.0 as usize, "{n} pixels against {m}");
    // Chosen, between what it measures (at most 1.3, in the blue) and what
    // the top's texture on the walls makes of it (25.6, in the green).
    for c in 0..3 {
        assert!(
            (a[c] - b[c]).abs() <= 3.0,
            "the raised walls' colour {a:.1?} is not the standing block's {b:.1?}"
        );
    }
}
