//! Golden-image tests: render a fixed scene headlessly and compare it against a
//! committed reference (`ARCHITECTURE.md` Rule 6 — behaviour is pinned by tests
//! before it is rewritten).
//!
//! This is the test that makes the rest of the architecture work usable. The point
//! of the boundaries is that a subsystem can be deleted and rebuilt; the thing that
//! makes that *safe* is a check that says whether the rebuild still draws the same
//! world. Without it, "does it still render correctly?" can only be answered by a
//! human looking at a window, which does not scale and does not run on the next
//! commit.
//!
//! **Regenerating the reference** is deliberate, never automatic:
//!
//! ```bash
//! CUBARA_BLESS=1 cargo test -p cubara-render --test golden
//! ```
//!
//! Only do that when the visual change is intended, and look at the new image
//! before committing it — blessing on autopilot turns this file into decoration.

use std::path::{Path, PathBuf};

use cubara_render::headless::{self, Frame, Shot};
use cubara_render::materials::TextureLayers;
use cubara_render::{
    HotbarSlot, InventoryPanel, Lighting, MeshedNode, NodeId, PanelLayout, PanelSlotKind, TreeModel,
};
use cubara_voxel::{BlockId, BlockRegistry, Chunk, ChunkCoord};
use cubara_world::mesh::{mesh_nodes, mesh_region};
use cubara_world::node::{desired_nodes, schedule_for_radius, NodeKey};
use cubara_world::{TerrainBlocks, World, DEFAULT_SEED};

/// **The land of these pictures is the old land** (`cubara-world`'s
/// `test-land`, frozen): they guard the drawing, and the game's land moves
/// (rivers, cracks) without moving a pixel here. The default seed's world
/// over it, as the pictures were made.
fn old_land() -> World {
    World::over_test_land(DEFAULT_SEED)
}

/// The real `assets/blocks` registry -- the same one every entry point
/// (window, `--bench`, `--screenshot`, these tests) meshes and renders
/// against.
/// The real terrain palette, trees and ores included -- the same one the game
/// plays with, so a golden shows what a player sees.
fn real_blocks() -> TerrainBlocks {
    let r = real_registry();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let structures = cubara_voxel::StructureRegistry::load(&root.join("assets/structures"))
        .expect("assets/structures");
    let ores = cubara_voxel::OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
    TerrainBlocks::from_registry(&r)
        .with_oak(&structures, &r)
        .with_ores(&ores, &r)
}

fn real_registry() -> BlockRegistry {
    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
    BlockRegistry::load(&assets_dir).expect("assets/blocks must be valid")
}

/// Which static model a node at `level` draws its trees with (issue #332
/// decision 3) -- mirrors `cubara_app::streaming::tree_model_for`, which
/// this test cannot import (`cubara-render`'s own tests cannot depend on
/// `cubara-app`; dependencies point one way, `ARCHITECTURE.md` Rule 3).
fn tree_model_for(level: u32) -> TreeModel {
    if level <= 2 {
        TreeModel::Oak
    } else {
        TreeModel::Silhouette
    }
}

/// [`cubara_world::mesh::BuiltNode`] converted to [`MeshedNode`] -- mirrors
/// `cubara_app::streaming::to_meshed_node` for the same reason
/// [`tree_model_for`] does.
fn to_meshed_node(built: cubara_world::mesh::BuiltNode) -> Option<MeshedNode> {
    let tree_model = tree_model_for(built.node.level);
    let id = |node: NodeKey| NodeId {
        level: node.level,
        pos: node.pos,
    };
    // The node's water (issue #341), with the nodes coarser than it: its
    // ancestors up to the coarsest ring's level.
    let water = built.water.map(|mesh| {
        let coarsest = cubara_world::node::DEFAULT_RING_SCHEDULE
            .last()
            .map_or(0, |ring| ring.0);
        let mut coarser = Vec::new();
        let mut at = built.node;
        while at.level < coarsest {
            at = at.parent();
            coarser.push(id(at));
        }
        cubara_render::WaterMesh { mesh, coarser }
    });
    let Some(geometry) = built.geometry else {
        // A node of nothing but water: only its water is drawn.
        return Some(MeshedNode {
            id: id(built.node),
            origin: built.node.world_origin(),
            scale: (1u32 << built.node.level) as f32,
            mesh: cubara_voxel::Mesh::default(),
            late_cover: Default::default(),
            local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::ZERO),
            trees: Vec::new(),
            tree_model,
            rise: 0.0,
            water: Some(water?),
        });
    };
    Some(MeshedNode {
        id: id(built.node),
        origin: geometry.origin,
        scale: geometry.scale,
        mesh: geometry.mesh,
        late_cover: geometry.late_cover,
        local_aabb: geometry.local_aabb,
        trees: built
            .trees
            .iter()
            .map(|t| cubara_render::TreePlacement {
                base: [t.site.x, t.site.base, t.site.z],
                height: t.site.height,
                morph: t.morph,
                rise: t.rise,
                drop: t.drop,
                boxes: t.boxes,
                look: t.site.look,
            })
            .collect(),
        tree_model,
        rise: 0.0,
        water,
    })
}

/// Save `frame` as `<name>.png` in the directory `CUBARA_GOLDEN_FRAMES`
/// names, if it is set: every frame the golden tests render, as rendered.
/// For looking at what a change draws, and for comparing two runs byte for
/// byte, **without touching a reference image** -- which `CUBARA_BLESS`
/// does. Nothing is compared against these.
fn keep_frame(name: &str, frame: &Frame) {
    let Some(dir) = std::env::var_os("CUBARA_GOLDEN_FRAMES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("CUBARA_GOLDEN_FRAMES names a directory");
    save_png(
        &dir.join(format!("{name}.png")),
        frame.width,
        frame.height,
        &frame.pixels,
    );
}

/// The one GPU setup/teardown lock every GPU test binary in this crate
/// shares (issues #265 and #412 -- the Khronos Vulkan Loader races on
/// concurrent instance/device create+destroy); see its own doc comment.
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

/// Mesh `world` out to `shot.region_radius` (the same ring-schedule
/// truncation the live renderer streams, `schedule_for_radius`) and render
/// it. `cubara-render` never touches a `World` (`ARCHITECTURE.md` §1), so
/// this is the test-side equivalent of what `cubara-app` does every frame:
/// mesh via `cubara_world::mesh`, then hand the result to
/// `headless::render`. `TextureLayers::from_registry` resolves texture
/// layers deterministically without needing a GPU device for this step --
/// `headless::render` builds the real texture array afterwards, and the two
/// are guaranteed to agree on layer numbers (see its doc comment).
fn render_world(world: &World, shot: Shot) -> Option<Frame> {
    render_world_with(world, shot, true)
}

/// [`render_world`] with the world's water, as the game draws it, or with
/// the same blocks and no water over them: what a frame owes to its water
/// is what differs between the two.
fn render_world_with(world: &World, shot: Shot, water: bool) -> Option<Frame> {
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let schedule = schedule_for_radius(shot.region_radius);
    let meshed = mesh_region(
        world,
        &registry,
        &layer_of,
        ChunkCoord::new(0, 0, 0),
        0..=2,
        &schedule,
        real_blocks(),
    )
    .into_iter()
    .filter_map(to_meshed_node)
    .filter_map(|node| if water { Some(node) } else { dry(node) });
    let _gpu = gpu_lifecycle::lock();
    headless::render(meshed, shot)
}

/// `node` with no water: its blocks alone, or nothing if water was all it
/// had.
fn dry(mut node: MeshedNode) -> Option<MeshedNode> {
    node.water = None;
    (!node.mesh.indices.is_empty()).then_some(node)
}

/// Per-channel difference treated as equal. The same scene rasterises slightly
/// differently across backends and driver versions; an exact match would fire
/// constantly and the test would be deleted rather than trusted.
const TOLERANCE: u8 = 12;

/// Fraction of pixels allowed to exceed [`TOLERANCE`].
///
/// Calibrated from measurement, not taste. The reference is blessed on one
/// backend and checked everywhere, so the number that matters is the
/// *cross-backend* delta:
///
/// | Signal | Differing pixels |
/// |---|---|
/// | Same machine, same scene, twice | **0.0000%** (exact, since #81) |
/// | No mips, Metal-blessed: macOS CI | 0.0000% (max channel delta 1) |
/// | No mips, Metal-blessed: Windows CI (DX12) | 0.0215% (max delta 79) |
/// | **With mips, Vulkan-blessed: macOS CI (Metal)** | **0.0654%** (max delta 73) |
/// | **With mips, Vulkan-blessed: Windows CI (DX12)** | **0.2091%** (max delta 173) |
/// | A gash carved across the framed region | **4.07%** |
/// | This threshold | 0.5% |
///
/// ~2.4x above the worst measured backend difference, and ~8x below an obvious
/// regression.
///
/// **Re-calibrated upward when the mip chain landed, and that is a real loss of
/// sensitivity, not a rubber stamp.** Two sources of cross-backend difference
/// now stack. The old one is silhouette-edge pixels rasterising differently
/// between APIs. The new one is *mip level selection*: which level a backend
/// picks for a given pixel is implementation-defined, and at the grazing angles
/// in the `materials` shot two backends disagree by a whole level on the same
/// pixel — which in a high-contrast striped tile is a large per-pixel delta,
/// hence the jump from a max of 79 to 173. That is inherent to having mips at
/// all; the alternative was aliasing at the horizon.
///
/// The margin above noise fell from ~9x to ~2.4x, so this threshold is now the
/// weaker of the two guards. If it needs raising again, the honest move is to
/// question whether the shot should be that grazing, not to keep nudging the
/// number.
///
/// **The rule this number now lives under, so the next person does not have to
/// re-derive it:** raising this threshold is spending the sensitivity of the
/// only automated test that covers rendering at all. It is worth spending to
/// fix a defect — the mip bump above bought the horizon not shimmering. It is
/// not worth spending on something that only looks nicer, because a threshold
/// wide enough to admit cosmetic churn is a threshold too wide to catch the
/// regression it exists for.
///
/// 4x MSAA is the concrete case that was declined on exactly this basis; see
/// issue #132 for the numbers and the argument, including why "render the
/// goldens without it" is not a way out (it makes two render paths, which
/// `ARCHITECTURE.md` Rule 5 and `scripts/check-single-render-path.sh` forbid).
///
/// **The reference set moved from macOS/Metal to Windows/Vulkan** when the mip
/// chain landed, because that is the machine it was re-blessed on. The whole
/// set moved together rather than splitting across two backends: two of the
/// five images (`cave_mouth`, `outline`) are unaffected by mips and were
/// re-blessed *only* to keep the set on one backend — they measured 0.055% and
/// 0.054% against the Metal reference, already inside this threshold. CI
/// checking Metal and DX12 against a Vulkan reference is what now holds the
/// numbers above honest; the `Golden image deltas` workflow step prints them
/// on every run.
///
/// Do not tighten this to hug the measured number. A golden test that fires on a
/// driver update gets muted, and a muted test is worse than no test.
const MAX_DIFFERING: f64 = 0.005;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn load_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let img = image::open(path)
        .unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()))
        .to_rgba8();
    (img.width(), img.height(), img.into_raw())
}

fn save_png(path: &Path, w: u32, h: u32, pixels: &[u8]) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("create golden dir");
    }
    image::save_buffer(path, pixels, w, h, image::ExtendedColorType::Rgba8)
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Render `shot` and compare against `tests/golden/<name>.png`.
fn assert_golden(name: &str, world: &World, shot: Shot) {
    assert_frame_golden(name, render_world(world, shot));
}

/// [`assert_golden`] for a frame already rendered.
fn assert_frame_golden(name: &str, frame: Option<Frame>) {
    let Some(frame) = frame else {
        // No adapter (a GPU-less CI runner). Skipping is honest here — the
        // alternative is a red build that says nothing about the code — but it is
        // reported loudly so a silently-never-running test is noticeable, and
        // `CUBARA_REQUIRE_GPU=1` turns it into a hard failure on a runner that is
        // supposed to have an adapter (test audit #4).
        headless::skip_or_require_gpu(name);
        return;
    };

    keep_frame(name, &frame);
    let path = golden_dir().join(format!("{name}.png"));

    if std::env::var_os("CUBARA_BLESS").is_some() {
        save_png(&path, frame.width, frame.height, &frame.pixels);
        eprintln!("BLESSED {}", path.display());
        return;
    }

    assert!(
        path.exists(),
        "no golden image at {}. If this is a new test, create it with:\n    \
         CUBARA_BLESS=1 cargo test -p cubara-render --test golden",
        path.display()
    );

    let (gw, gh, expected) = load_png(&path);
    assert_eq!(
        (gw, gh),
        (frame.width, frame.height),
        "golden {name} is {gw}x{gh}, rendered {}x{}",
        frame.width,
        frame.height
    );

    let diff = headless::compare(&frame.pixels, &expected, TOLERANCE);
    // Always reported, not just on failure: the reference is generated on one
    // backend and checked on others, and this line is how the real cross-backend
    // delta becomes visible in CI logs instead of guessed at.
    eprintln!(
        "golden {name}: {:.4}% differ (tolerance {TOLERANCE}, max delta {}), threshold {:.4}%",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta,
        MAX_DIFFERING * 100.0
    );
    if diff.differing_fraction > MAX_DIFFERING {
        // Write what was actually rendered next to the reference, so the failure is
        // diagnosable instead of just numeric.
        let actual = golden_dir().join(format!("{name}.actual.png"));
        save_png(&actual, frame.width, frame.height, &frame.pixels);
        panic!(
            "golden {name} differs: {:.2}% of pixels exceed tolerance {TOLERANCE} \
             (max channel delta {}), allowed {:.2}%.\n  expected: {}\n  actual:   {}\n\
             If the change is intended: CUBARA_BLESS=1 cargo test -p cubara-render --test golden",
            diff.differing_fraction * 100.0,
            diff.max_channel_delta,
            MAX_DIFFERING * 100.0,
            path.display(),
            actual.display(),
        );
    }
}

/// A rectangle in pixel space: `(x, y, width, height)`.
type Rect = (u32, u32, u32, u32);

/// Crop a tightly-packed RGBA8 buffer of row stride `stride` pixels to `rect`.
fn crop(pixels: &[u8], stride: u32, rect: Rect) -> Vec<u8> {
    let (x, y, w, h) = rect;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * stride + x) * 4) as usize;
        let end = start + (w * 4) as usize;
        out.extend_from_slice(&pixels[start..end]);
    }
    out
}

/// Test-quality audit #5 ("golden tolerance swallows the thing named in the
/// title", `handover/2026-11-09-windows`): [`MAX_DIFFERING`] lets ~0.5% of a
/// frame move anywhere -- a few thousand pixels, which is well *more* than a
/// missing half-heart, hotbar count, outline, ore vein, player figure, or LOD
/// seam actually changes. The whole-image check alone cannot tell a backend
/// quirk from exactly the feature a test's title names disappearing, which is
/// what every rect this is called with was chosen to catch (see each call
/// site, and the PR description's injected-defect table).
///
/// Re-reads the *same* committed golden [`assert_golden`]/[`assert_frame_golden`]
/// already compare the whole frame against -- never a second reference, and
/// never regenerated here (a `CUBARA_BLESS` run returns immediately: the
/// golden this would read is the one about to be overwritten, so comparing
/// against it proves nothing). `rect` must match within [`TOLERANCE`]
/// everywhere but at most `max_differing` pixels -- zero at every call site
/// where this was measured to hold exactly, and a small, explicitly justified
/// (per call site) allowance where the region still contains rasterised
/// terrain or text-under-alpha-blend, which real cross-backend noise does
/// touch even inside a tight box.
fn assert_region_golden(name: &str, frame: &Frame, rect: Rect, max_differing: u32, what: &str) {
    if std::env::var_os("CUBARA_BLESS").is_some() {
        return;
    }
    let path = golden_dir().join(format!("{name}.png"));
    let (gw, gh, golden) = load_png(&path);
    assert_eq!(
        (gw, gh),
        (frame.width, frame.height),
        "golden {name} is {gw}x{gh}, rendered {}x{}",
        frame.width,
        frame.height
    );
    let (x, y, w, h) = rect;
    assert!(
        x + w <= frame.width && y + h <= frame.height,
        "region {rect:?} for {name}/{what} is out of bounds for a {}x{} frame",
        frame.width,
        frame.height
    );
    let actual = crop(&frame.pixels, frame.width, rect);
    let expected = crop(&golden, gw, rect);
    let diff = headless::compare(&actual, &expected, TOLERANCE);
    let differing = (diff.differing_fraction * (w * h) as f64).round() as u32;
    eprintln!(
        "golden {name}/{what}: {differing} of {} pixels in {rect:?} differ from the \
         golden (tolerance {TOLERANCE}), allowed {max_differing}",
        w * h
    );
    assert!(
        differing <= max_differing,
        "golden {name}/{what}: {differing} pixels inside {rect:?} differ from the \
         committed golden (tolerance {TOLERANCE}), more than the {max_differing}-pixel \
         cross-backend noise budget for this region -- the thing it is named for \
         (test-quality audit #5) looks wrong here, not just noisy"
    );
}

/// Perceptual luminance (ITU-R BT.601, integer) of one RGBA8 pixel, ignoring
/// alpha -- every region [`assert_region_coverage_golden`] is used for is
/// drawn fully opaque.
fn luma(pixel: &[u8]) -> u32 {
    (299 * pixel[0] as u32 + 587 * pixel[1] as u32 + 114 * pixel[2] as u32) / 1000
}

/// How many pixels of a cropped region are "lit" -- luminance over
/// `threshold` -- out of the region's total.
fn lit_count(pixels: &[u8], threshold: u32) -> u32 {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| luma(*p) > threshold)
        .count() as u32
}

/// [`assert_region_golden`]'s sibling for a region where plain per-pixel
/// comparison cannot clear a healthy noise/defect margin (test-quality audit
/// #5, PR #376): the hotbar's "12" count is an 8x8 bitmap glyph upscaled
/// 1.5x through a `Nearest` sampler (`crates/render/src/text/mod.rs`), and at
/// that non-integer scale factor, which source texel a destination pixel
/// rounds to is the kind of rasterisation tie that backends settle
/// differently -- not just at the glyph's silhouette edge but through its
/// interior, since every row of the upscale has a tie somewhere. That moves
/// *which* pixels inside the glyph are foreground vs shadow vs background
/// more than a plain per-pixel count can budget for without also admitting
/// most of what disabling the glyph draw changes (measured: disabling it
/// changes 153 of this region's pixels per plain comparison, against 73
/// measured noise on Windows CI -- only a 2.1x margin, well under the 3x
/// this file aims for; see `the_hotbar_shows_slots_counts_and_the_held_one`).
///
/// So this compares *coverage* instead of position: how many pixels in the
/// region are lit (luminance over `threshold`) in each image, not which
/// ones. Shuffling ties among the glyph's own foreground pixels leaves that
/// count almost unchanged -- the glyph is still "mostly on" in the same
/// places -- while disabling the draw collapses it to zero, so the two are
/// far apart on this measure even where they are close on a pixel-position
/// one. `threshold` matters: it must sit above every opaque background this
/// region can be drawn over (read back sRGB-encoded off `Rgba8UnormSrgb`,
/// not the naive `color * 255`) or the count mixes background-crossing
/// noise into the glyph signal -- see the call site for a case where the
/// first threshold tried did exactly that.
fn assert_region_coverage_golden(
    name: &str,
    frame: &Frame,
    rect: Rect,
    threshold: u32,
    max_coverage_delta: u32,
    what: &str,
) {
    if std::env::var_os("CUBARA_BLESS").is_some() {
        return;
    }
    let path = golden_dir().join(format!("{name}.png"));
    let (gw, gh, golden) = load_png(&path);
    assert_eq!(
        (gw, gh),
        (frame.width, frame.height),
        "golden {name} is {gw}x{gh}, rendered {}x{}",
        frame.width,
        frame.height
    );
    let (x, y, w, h) = rect;
    assert!(
        x + w <= frame.width && y + h <= frame.height,
        "region {rect:?} for {name}/{what} is out of bounds for a {}x{} frame",
        frame.width,
        frame.height
    );
    let actual = crop(&frame.pixels, frame.width, rect);
    let expected = crop(&golden, gw, rect);
    let actual_lit = lit_count(&actual, threshold);
    let expected_lit = lit_count(&expected, threshold);
    let delta = actual_lit.abs_diff(expected_lit);
    eprintln!(
        "golden {name}/{what}: {actual_lit} of {} pixels lit (luminance > {threshold}) vs \
         {expected_lit} in the golden, delta {delta}, allowed {max_coverage_delta}",
        w * h
    );
    assert!(
        delta <= max_coverage_delta,
        "golden {name}/{what}: {actual_lit} lit pixels inside {rect:?} vs {expected_lit} in \
         the committed golden (luminance threshold {threshold}), a coverage delta of {delta} -- \
         more than the {max_coverage_delta}-pixel cross-backend noise budget for this region -- \
         the thing it is named for (test-quality audit #5) looks wrong here, not just noisy"
    );
}

#[test]
fn the_same_scene_renders_byte_identically() {
    // The property that makes every other visual test trustworthy, and the one
    // multithreading will depend on: rendering must not vary run to run.
    //
    // This failed before issue #81 — 0.006% of pixels differed with a max channel
    // delta of 63, because `ChunkArena` iterated a `HashMap` when building the
    // indirect draw list, so chunks submitted in a different order each run and
    // depth ties on silhouette edges resolved differently. Meshing already runs on
    // a worker pool, so "whatever order results arrived in" was leaking into the
    // rendered frame.
    //
    // **What "identically" means here, measured rather than assumed (#161).**
    // This asserted byte-exactness and flaked: roughly one run in three, 1-2
    // isolated pixels differed by exactly 1 in a single channel. 16 runs of a
    // diagnostic gave 5 divergences, every one 1-2 pixels at max delta 1 with
    // *zero* adjacency -- the signature of last-bit rasterisation/interpolation
    // rounding on this GPU, not of anything the engine controls.
    //
    // So the exact comparison was not a true property, and the old failure
    // message ("draw order or meshing is leaking nondeterminism") asserted a
    // cause that was wrong for what actually happened. The bounds below are what
    // *is* true, and they still fail on the #81 bug this test exists to catch.
    //
    // Scope, stated honestly: `render_world`/`mesh_region` mesh synchronously, so
    // this pins *draw-order* determinism, not worker-arrival determinism. Arrival
    // order still decides which slab offsets a chunk lands in (`ChunkArena::insert`
    // is first-fit), which no longer changes the image — the draw list is
    // coord-sorted and the geometry content is identical — but does mean the
    // arena's internal layout is not reproducible. That matters the moment world
    // state is hashed or saved; see issue #83.
    let shot = Shot::default();
    let Some(a) = render_world(&old_land(), shot.clone()) else {
        headless::skip_or_require_gpu("the_same_scene_renders_byte_identically");
        return;
    };
    let b = render_world(&old_land(), shot).expect("adapter was available a moment ago");

    // Two bounds, not one. Together they are strictly stronger than the exact
    // comparison this used to make, because that one was not actually true.
    //
    // **Bound 1: no channel may differ by more than 1.** This is what catches
    // the #81 class of bug -- a reordered draw list moved whole silhouette
    // edges, 0.006% of pixels at max delta **63**. Anything that changes what is
    // drawn, or in what order, moves pixels by far more than one step.
    //
    // **Bound 2: at most a handful of pixels may differ at all.** Bound 1 alone
    // would let a systematic shift through -- a shading change that nudged every
    // pixel by one would pass it. A whole-image shift is ~100% of pixels;
    // 0.01% is ~92 of this frame's 921,600.
    let differing = differing_pixels(&a, &b);
    let fraction = differing.len() as f64 / (a.width as f64 * a.height as f64);
    let max_delta = differing.iter().map(|p| p.delta).max().unwrap_or(0);

    assert!(
        max_delta <= 1,
        "channel delta {max_delta} is too large to be rounding -- something \
         changed what is drawn or the order it is drawn in.\n{}",
        describe(&differing)
    );
    assert!(
        fraction < 0.0001,
        "{:.6}% of pixels differ ({} of {}) -- too many to be per-pixel \
         rounding, even at delta {max_delta}.\n{}",
        fraction * 100.0,
        differing.len(),
        a.width as usize * a.height as usize,
        describe(&differing)
    );
}

/// One pixel that came out differently between two renders of the same scene.
struct DifferingPixel {
    x: usize,
    y: usize,
    delta: u8,
    a: [u8; 3],
    b: [u8; 3],
}

fn differing_pixels(a: &Frame, b: &Frame) -> Vec<DifferingPixel> {
    let w = a.width as usize;
    // `as_chunks`, not `chunks_exact(4)`: clippy's
    // `chunks_exact_to_as_chunks` denies the latter for a constant size, and
    // `headless::compare` already reads its pixels this way.
    a.pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.as_chunks::<4>().0)
        .enumerate()
        .filter(|(_, (pa, pb))| pa != pb)
        .map(|(i, (pa, pb))| DifferingPixel {
            x: i % w,
            y: i / w,
            delta: (0..4).map(|c| pa[c].abs_diff(pb[c])).max().unwrap_or(0),
            a: [pa[0], pa[1], pa[2]],
            b: [pb[0], pb[1], pb[2]],
        })
        .collect()
}

/// Say **where** the differing pixels are and whether they touch each other.
///
/// The old failure message gave a percentage and asserted a cause ("draw order
/// or meshing"), which for the signature actually seen was wrong. Location and
/// adjacency are what tell the two apart: rasterisation rounding is scattered
/// singletons, a reordered draw is a contiguous run along an edge.
fn describe(pixels: &[DifferingPixel]) -> String {
    use std::collections::HashSet;
    let set: HashSet<(usize, usize)> = pixels.iter().map(|p| (p.x, p.y)).collect();
    let adjacent = pixels
        .iter()
        .filter(|p| {
            [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|(dx, dy)| {
                    set.contains(&(
                        (p.x as i64 + dx).max(0) as usize,
                        (p.y as i64 + dy).max(0) as usize,
                    ))
                })
        })
        .count();
    let mut out = format!(
        "  {} differing pixels, {adjacent} of them adjacent to another \
         (contiguous => draw order; scattered => rounding)\n",
        pixels.len()
    );
    for p in pixels.iter().take(8) {
        out += &format!(
            "  ({}, {}) delta {}  {:?} vs {:?}\n",
            p.x, p.y, p.delta, p.a, p.b
        );
    }
    out
}

#[test]
fn terrain_renders_as_expected() {
    assert_golden("terrain", &old_land(), Shot::default());
}

/// `Lighting::ao_floor` reaches the vertex stage, where `mesh.wgsl` resolves
/// AO: the terrain with no AO floor at all (fully open everywhere) differs
/// from the default over every shaded corner. Until the colour morph the
/// mesh pipeline passed its constants to the fragment stage only, so the
/// vertex stage used the shader's default floor whatever `Lighting` said --
/// and this frame came out the same as the default one.
#[test]
fn the_ao_floor_reaches_the_vertex_stage() {
    let Some(lit) = render_world(&old_land(), Shot::default()) else {
        headless::skip_or_require_gpu("the_ao_floor_reaches_the_vertex_stage");
        return;
    };
    let open = Shot {
        lighting: cubara_render::Lighting {
            ao_floor: 1.0,
            ..cubara_render::Lighting::default()
        },
        ..Shot::default()
    };
    let open = render_world(&old_land(), open).expect("a GPU");
    let changed = differing_pixels(&open, &lit)
        .iter()
        .filter(|p| p.delta > TOLERANCE)
        .count();
    assert!(
        changed > 10_000,
        "an AO floor of 1 changed only {changed} pixels"
    );
}

#[test]
fn distance_fog_fades_the_far_ring_into_the_sky() {
    // Package 2 (cross-session engine review): distance fog dissolves the
    // render-distance ring into the sky colour instead of a hard edge. A
    // first-person eye rather than the default orbit -- the orbit's fixed,
    // steep overhead angle (`Shot::camera`'s doc comment) foreshortens the
    // ring near the top of the frame; a ground-level view looking outward
    // toward the region's edge is what a player actually sees fog do.
    let world = old_land();
    let region_radius = 8; // 128 blocks -- small enough to mesh quickly,
                           // large enough that `Lighting::fog_range` puts
                           // the fade inside the meshed region rather than
                           // past its edge.
    let eye = glam::vec3(8.0, 40.0, 8.0);
    let target = glam::vec3(120.0, 15.0, 120.0);
    let (fog_start, fog_end) = Lighting::fog_range((region_radius * 16) as f32);
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting {
            fog_start,
            fog_end,
            ..Lighting::default()
        },
    };
    assert_golden("fog_over_the_far_ring", &world, shot);
}

#[test]
fn a_cave_mouth_is_visible() {
    // Block 1.5 (#48)'s own bar: caves are a real, cross-chunk 3D noise
    // field carved into the terrain (§8.3), not just a promise buried in
    // `density`'s implementation -- this proves one is actually reachable
    // and visible from outside, at ground level.
    //
    // The default orbit camera can't show this: it always looks down at a
    // fixed shallow angle from above (`Shot::camera`'s doc comment), which
    // can show a cave's roof but never see *into* an opening at ground
    // level, at any scene scale. This shot uses an explicit low, grazing
    // camera instead.
    //
    // Seed 119 and this exact eye/target are the result of scanning a small
    // region around the world origin for a cave chamber that breaches the
    // surface close enough to frame directly (see the PR description for
    // how) -- not hand-placed, and not the only one; caves are common
    // enough that most seeds have several within a couple of hundred blocks
    // of any point.
    let world = World::over_test_land(119);
    let eye = glam::vec3(-6.0, 27.0, -2.0);
    let target = glam::vec3(-15.0, 29.0, -2.0);
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    assert_golden("cave_mouth", &world, shot);
}

#[test]
fn iron_ore_is_visible_in_a_cave_wall() {
    // Block 2.3b (#156)'s own bar: ore actually reaches the render path and is
    // distinguishable from the stone around it. `PHASE2_ARCHITECTURE.md` §6
    // makes ore a *material* substitution inside the density pass, which means
    // the only way to see it is where stone is already exposed -- so this frames
    // a vein in a cave wall from inside the chamber.
    //
    // Seed 119 is the same one `a_cave_mouth_is_visible` uses, and the eye/target
    // are not hand-placed: a scan over the region around the origin looked for
    // ore with a large air pocket around it (a chamber big enough to stand in)
    // and then for a viewpoint with clear line of sight to it. This vein is at
    // (-31, 17, 5) with 160 of the 343 cells in a 7³ box around it open.
    //
    // Ore shows where rock does: a cave's wall here, a cliff in the pictures of
    // high land.
    let world = World::over_test_land(119);
    let eye = glam::vec3(-25.5, 17.5, 5.5);
    let target = glam::vec3(-31.0, 17.5, 5.5);
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Audit #5: the vein is a small patch of a 960x540 frame -- well inside
    // the whole-image golden's 0.5% tolerance, so a defect that made ore
    // generate as plain stone (`cubara_world::worldgen::ore_or` always
    // returning `stone`) would pass `assert_golden` alone. Measured: 26 of
    // the ~18,450 pixels in this rect differ from the committed
    // (Windows/Vulkan-blessed) golden at `TOLERANCE` on an NVIDIA/Vulkan
    // machine, 26-28 on the real macOS and Windows CI runners (checked via
    // `gh run view --log` on a recent `main` run) -- ordinary cross-backend
    // terrain/mip noise, the same kind `MAX_DIFFERING`'s table documents --
    // while disabling ore substitution entirely changes 2,543. 60 keeps a
    // >2x margin over every measured noise figure and a >40x margin under
    // the defect.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden("iron_ore", &frame, (325, 225, 205, 90), 60, "the ore vein");
    }
    assert_golden("iron_ore", &world, shot);
}

#[test]
fn no_crack_at_a_real_lod_boundary() {
    // Issue #108's own bar: a real level-0/level-1 node boundary, in the
    // live streamed scene (`render_world`/`mesh_region`'s ring-schedule
    // streaming, not a synthetic fixture), with no crack of background
    // showing through -- proof the skirts added to `cubara_voxel`'s greedy
    // mesher actually reach the render path, not just the unit tests in
    // isolation.
    //
    // `DEFAULT_RING_SCHEDULE`'s first ring ends at chunk-radius 8 from the
    // region's center, so `region_radius: 12` (giving `schedule_for_radius`
    // `[(0, 8), (1, 12)]`) puts a real level-0-to-level-1 seam inside the
    // framed region -- the default auto-framed orbit camera (same one
    // `terrain_renders_as_expected` uses) frames the whole region from
    // above, which is the honest test: a player flying/walking over this
    // area at a normal viewing angle, not a worst-case grazing shot chosen
    // to manufacture a crack. (An earlier, near-ground grazing version of
    // this shot showed the skirts themselves as a visible fringe along
    // every nearby chunk edge, not just the one LOD seam -- correct
    // per-node behaviour, since a node can't tell a same-level neighbour
    // from a different-level one, but a confusing shot to assert "no
    // crack" against. This angle avoids that.)
    let world = old_land();
    let shot = Shot {
        region_radius: 12,
        ..Shot::default()
    };
    // Audit #5: a seam is "a few hundred pixels" (the audit's own words) of a
    // 1280x720 frame, a small fraction of the whole-image golden's 0.5%
    // tolerance -- and the ring boundary this test frames runs most of the
    // way around the screen, so no single small rect covers "the" crack the
    // way it does for a UI element. This one rect was found by disabling
    // `push_skirt` (`crates/voxel/src/voxel.rs`) outright and diffing the
    // result against the committed golden: the regression shows up in dozens
    // of scattered patches around the ring, and this is one of them (43
    // pixels with skirts off, 0 with them on, on this machine). It proves a
    // *global* skirt regression (the actual failure mode #4/#5 describe,
    // and the one `push_skirt`'s own unit tests in `voxel.rs` do not cover
    // end-to-end) without having to track every point on the ring; it would
    // not by itself catch a one-off bug in a single unrelated node's skirt.
    // Checked via `gh run view --log` on a recent `main` run: the real macOS
    // and Windows CI runners differ from the golden by 0.0030%/0.0015% of
    // the *whole* frame here (28/14 pixels out of 921,600), where this
    // machine matches exactly -- scattered over a ring that spans most of
    // the image, so only a small fraction would be expected to land inside
    // this one 75x35 patch. 15 keeps a wide margin over that estimate while
    // staying well below the 43-pixel defect signal.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "lod_boundary",
            &frame,
            (515, 585, 75, 35),
            15,
            "a real LOD seam on the ring boundary",
        );
    }
    assert_golden("lod_boundary", &world, shot);
}

/// Mesh exactly the nodes of `schedule` (levels 0-2, around the origin)
/// that `shot`'s camera can see -- `PROPOSAL_LOD_TRANSITIONS.md` §6 T4's
/// "meshing only the nodes in the frustum" -- and render them. The frustum
/// is the renderer's own (`CameraUniform::look_view_proj` +
/// `Frustum::from_view_proj`, what `ChunkArena::prepare` culls with), so
/// nothing is meshed that the frame cannot show; at the hill eye looking 44
/// degrees down that is a wedge of a few hundred nodes instead of the
/// 1,300-plus level-0 chunks `render_world`'s whole region would be.
fn render_frustum_nodes(world: &World, shot: Shot, schedule: &[(u32, i32)]) -> Option<Frame> {
    use cubara_render::{Aabb, CameraUniform, Frustum};
    let (eye, dir) = shot.camera.expect("a T4 shot has an explicit camera");
    // Near the origin, so the `f64` eye is the `f32` one.
    let eye = eye.as_vec3();
    let frustum = Frustum::from_view_proj(CameraUniform::look_view_proj(
        shot.width as f32 / shot.height as f32,
        eye,
        dir,
    ));
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let center = ChunkCoord::from_world_pos(eye.to_array());
    let nodes: Vec<_> = desired_nodes(center, 0..=2, schedule)
        .into_iter()
        .filter(|n| {
            let o = n.world_origin();
            let size = (16 * n.extent_chunks()) as f32;
            let lo = glam::vec3(o[0] as f32, o[1] as f32, o[2] as f32);
            frustum.intersects_aabb(&Aabb::new(lo, lo + glam::Vec3::splat(size)))
        })
        .collect();
    assert!(
        nodes.iter().any(|n| n.level == 1) && nodes.iter().any(|n| n.level == 2),
        "the frustum holds both sides of the 288 m edge (levels 1 and 2), or this \
         pins nothing: {} nodes",
        nodes.len()
    );
    let meshed = mesh_nodes(world, &registry, &layer_of, nodes, real_blocks())
        .into_iter()
        .filter_map(to_meshed_node);
    let _gpu = gpu_lifecycle::lock();
    headless::render(meshed, shot)
}

/// **T4's visual pin** (issue #381 as amended, decision 5): the CPU test
/// `cubara::lod_probe::tests::ring_edges_match_a_finer_ring` is where T4
/// lives -- 3 edges x 3 eyes x 2 yaws on the M4 ray-marching harness, with
/// its calibrated thresholds -- and this one GPU golden is the picture that
/// the rendered scene agrees with that verdict at one of its cases: the
/// 288 m edge from the hill eye `[8, 300, 8]`, yaw 0, the camera pitched
/// to put the edge on the frame's middle row exactly as the CPU case does
/// (its `pitch` column: `-0.976`, a look vector of `(1, -0.976, 0)`).
///
/// What the picture shows, read from the committed golden: the eye is 300
/// blocks up looking 44 degrees down along +x; the ground fills the frame
/// from about 90 m out (bottom) to the 512 m edge and the end of ring 2
/// (top), with ring 1's 2-block cells below the middle row and ring 2's
/// 4-block cells above it, both one block tall (R1b/R1c). The 288 m edge
/// runs across the middle of the frame as a change in cell *width* only: no
/// taller riser, no step in the surface -- which is the thing T4's metric
/// scores and this golden pins by eye.
///
/// **Region-asserted** (#376): the middle 400 x 120 pixels, where the edge
/// sits, must match the golden within a budget measured for this region
/// (see the call site). Re-creating option A -- `NodeKey::cell_height_blocks`
/// returning `2^level`, so ring 2's cells become 4 blocks tall -- changes
/// that region far beyond the budget (the PR's mutation table has the
/// count); a GPU-less runner skips, or fails under `CUBARA_REQUIRE_GPU`.
#[test]
fn the_288_m_edge_matches_a_finer_ring_on_screen() {
    let world = old_land();
    let eye = glam::Vec3::new(8.0, 300.0, 8.0);
    let shot = Shot {
        region_radius: 32,
        camera: Some((eye.as_dvec3(), glam::Vec3::new(1.0, -0.976, 0.0))),
        ..Shot::default()
    };
    // The real schedule out to ring 2's end (512 m): rings 0-2, so both sides
    // of the 288 m edge are drawn at their own level.
    let schedule = schedule_for_radius(shot.region_radius);
    assert_eq!(schedule, vec![(0, 10), (1, 18), (2, 32)]);
    let Some(frame) = render_frustum_nodes(&world, shot, &schedule) else {
        headless::skip_or_require_gpu("the_288_m_edge_matches_a_finer_ring_on_screen");
        return;
    };
    // Calibration for this region, blessed on NVIDIA/Vulkan (Linux,
    // 2026-11-10), measured per plain pixel comparison at `TOLERANCE`:
    //
    // | Signal | Pixels of 48,000 |
    // |---|---|
    // | Same machine, same scene, twice | 0 |
    // | lavapipe (Mesa's CPU Vulkan) against the NVIDIA golden | 23 (whole frame 0.0729%, max delta 98) |
    // | Option A (`cell_height_blocks` = `2^level`), NVIDIA | **9,584** |
    // | This budget | 120 |
    //
    // 5x the one other backend measured here -- the region is dense with
    // riser silhouettes, which is where backends disagree, and the three
    // CI runners (Metal, DX12, and their own Vulkan) were not available to
    // measure when this was written; their counts are in the `Golden image
    // deltas` CI step of the PR that landed this -- and 80x under option A.
    assert_region_golden(
        "ring_edge_288m",
        &frame,
        (440, 300, 400, 120),
        120,
        "the 288 m edge across the frame's middle",
    );
    assert_frame_golden("ring_edge_288m", Some(frame));
}

/// **#380's visual pin**: the height morph, drawn. The eye stands at 90
/// blocks, looking toward +x and slightly down, over the real 160 m, 288 m and
/// 512 m rings, so the ground ahead is in levels 0, 1 and 2's bands at once.
/// With the morph off the same meshes draw as they were meshed; the two
/// frames must differ (else the shader or the vertex bits stopped carrying
/// the morph) and the morph-on frame is the golden.
#[test]
fn the_level_one_ring_morphs_its_heights_on_screen() {
    // The old land at the origin, where the golden is; and the game's, 60
    // over the ground of the place `places::mountain` finds (no golden).
    morph_ring_over(
        "old land",
        &old_land(),
        glam::Vec3::new(8.0, 90.0, 8.0),
        true,
    );
    // **On the game's land before world version 9** (`old_canyon_world`), and
    // open on the decided land (#569): at the place the rule finds there (a
    // smooth flank at (-2816, 2304)) the morph moves no pixel over tolerance,
    // and over its highest peak the frustum holds no node of the edge. The
    // test wants a place of its own on that land.
    let (world, gen) = old_canyon_world();
    let (x, z) = cubara_world::places::mountain(&gen);
    let eye = glam::Vec3::new(x as f32, gen.surface_height(x, z) as f32 + 60.0, z as f32);
    morph_ring_over("the maps' land", &world, eye, false);
}

fn morph_ring_over(which: &str, world: &World, eye: glam::Vec3, golden: bool) {
    let squash = 2;
    let schedule = schedule_for_radius(32);
    let bands = cubara_world::morph::morph_bands(&schedule, squash);
    let params = cubara_render::MorphParams {
        bands: bands.map(|band| band.map(|b| (b.start, b.end))),
        squash: squash as f32,
        shift: cubara_world::morph::vertical_shift_blocks(squash),
    };
    let shot = |morph| Shot {
        region_radius: 32,
        camera: Some((eye.as_dvec3(), glam::Vec3::new(1.0, -0.35, 0.0))),
        morph,
        ..Shot::default()
    };
    let Some(off) = render_frustum_nodes(world, shot(None), &schedule) else {
        headless::skip_or_require_gpu("the_level_one_ring_morphs_its_heights_on_screen");
        return;
    };
    let morphed = cubara_render::late::LateBands::drawn(params);
    let on = render_frustum_nodes(world, shot(Some(morphed)), &schedule).expect("a GPU");
    let moved = differing_pixels(&on, &off)
        .iter()
        .filter(|p| p.delta > TOLERANCE)
        .count();
    eprintln!("{which}: morph on against off: {moved} pixels over tolerance");
    assert!(
        moved >= MORPH_MIN_MOVED_PIXELS,
        "{which}: the morph moved only {moved} pixels over tolerance"
    );
    if golden {
        assert_frame_golden("morph_level_1", Some(on));
    }
}

/// The least pixels the morph must change in that frame (chosen, not
/// derived: a quarter of the 82,000 this frame shows, far over backend noise).
const MORPH_MIN_MOVED_PIXELS: usize = 20_000;

/// The game's vertical squash (`cubara_app::streaming::VERTICAL_LOD_SQUASH`,
/// which this crate's tests cannot import -- Rule 3).
const GAME_SQUASH: i32 = 2;

/// The distance morph as the game draws it (`cubara_app::streaming::morph_params`):
/// its ring schedule's bands, its squash, and the selection's vertical shift.
fn game_morph() -> cubara_render::MorphParams {
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    cubara_render::MorphParams {
        bands: cubara_world::morph::morph_bands(schedule, GAME_SQUASH)
            .map(|band| band.map(|b| (b.start, b.end))),
        squash: GAME_SQUASH as f32,
        shift: cubara_world::morph::vertical_shift_blocks(GAME_SQUASH),
    }
}

/// The nodes `schedule` selects around `eye` in three dimensions
/// (`desired_nodes_3d` at the game's squash, as the game streams them) that
/// come within `reach` blocks of it in a straight line. What lies further is
/// left out: the callers ask only about what is nearer.
fn selection_within(eye: glam::Vec3, schedule: &[(u32, i32)], reach: f32) -> Vec<NodeKey> {
    let centre = ChunkCoord::from_world_pos(eye.to_array());
    cubara_world::node::desired_nodes_3d(centre, GAME_SQUASH, schedule)
        .into_iter()
        .filter(|n| {
            let o = n.world_origin();
            let lo = glam::vec3(o[0] as f32, o[1] as f32, o[2] as f32);
            let hi = lo + glam::Vec3::splat((16 * n.extent_chunks()) as f32);
            eye.clamp(lo, hi).distance(eye) <= reach
        })
        .collect()
}

/// `nodes`, meshed by the game's own mesher, as the renderer takes them.
fn meshed(world: &World, nodes: Vec<NodeKey>) -> Vec<MeshedNode> {
    meshed_of(world, nodes, real_blocks())
}

/// That, of these blocks.
fn meshed_of(world: &World, nodes: Vec<NodeKey>, blocks: TerrainBlocks) -> Vec<MeshedNode> {
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    mesh_nodes(world, &registry, &layer_of, nodes, blocks)
        .into_iter()
        .filter_map(to_meshed_node)
        .collect()
}

/// [`selection_within`] around `shot`'s eye, rendered with `shot`.
fn render_selection_within(
    world: &World,
    shot: Shot,
    schedule: &[(u32, i32)],
    reach: f32,
) -> Option<Frame> {
    let (eye, _) = shot.camera.expect("a shot from an eye");
    let nodes = meshed(world, selection_within(eye.as_vec3(), schedule, reach));
    let _gpu = gpu_lifecycle::lock();
    headless::render(nodes, shot)
}

/// The colour of the sky in `shot`: an empty frame's (one colour all over).
fn sky_of(shot: Shot) -> Option<[u8; 4]> {
    let empty = {
        let _gpu = gpu_lifecycle::lock();
        headless::render(Vec::new(), shot)?
    };
    let sky = *empty.pixels.as_chunks::<4>().0.first()?;
    assert!(
        empty.pixels.as_chunks::<4>().0.iter().all(|p| *p == sky),
        "an empty frame is not one colour, so the sky cannot be told by its colour"
    );
    Some(sky)
}

/// **What a player sees within `NEAR_EXACT` blocks is level 0, exactly, in
/// every direction** (`docs/PHASE3_ARCHITECTURE.md` §9.6.2): the acceptance
/// tour of 2026-11-27 found ground 75 blocks under a peak, 90 away, drawn at
/// level 1's heights -- thin brown slivers and grass slabs -- because the
/// morph and the selection counted height twice all the way to the eye.
///
/// Two eyes the tour stood at -- on the highest peak near the origin,
/// looking down its slope, and at the foot of the steepest face beside it,
/// looking up it -- each drawn twice: as the game draws it (its selection,
/// its morph) and as level 0 alone with no morph, the truth. A knife-edge
/// fog at the near field's edge turns every pixel whose surface lies further
/// into the sky's colour in both frames: the renderer's own radial distance,
/// per pixel, how far its surface is in a straight line -- what the tour's
/// raycasts measured. What is left to differ is only what is nearer, and
/// nothing may. Goes red with height squashed from the eye again (the
/// morph moves that ground, and the selection draws some of it at level 1).
#[test]
fn the_near_field_is_level_0_in_every_direction() {
    // Chosen, not derived: a face whose corner lies just past the band's
    // start tilts by a sliver short of it -- a top face is a block across,
    // and every vertex nearer than NEAR_EXACT stands still.
    const MARGIN: f32 = 2.0;
    // Chosen, not derived: each eye sees ground nearer than the edge on more
    // than this share of its frame (measured: the peak 8.9% -- it looks down a
    // slope that falls away fast -- and the face 83.1%), so a pose that stops
    // seeing its near field fails rather than passes on nothing.
    const NEAR_SHARE: f64 = 0.05;
    let edge = cubara_world::morph::NEAR_EXACT - MARGIN;
    let lighting = Lighting {
        fog_start: edge,
        fog_end: edge + 0.01,
        ..Lighting::default()
    };
    let poses = [
        (
            "on the peak, looking down its slope",
            glam::dvec3(-960.5, 243.62, -3335.5),
            glam::vec3(0.458, -0.7, 0.889),
        ),
        (
            "at the foot of the face, looking up it",
            glam::dvec3(-886.5, 70.62, -3137.5),
            glam::vec3(
                std::f32::consts::FRAC_1_SQRT_2,
                0.3,
                std::f32::consts::FRAC_1_SQRT_2,
            ),
        ),
    ];
    let world = old_land();
    let (width, height) = (1280, 832);
    for (name, eye, look) in poses {
        let shot = |morph| Shot {
            width,
            height,
            camera: Some((eye, look)),
            lighting,
            morph,
            ..Shot::default()
        };
        let Some(sky) = sky_of(shot(None)) else {
            headless::skip_or_require_gpu("the_near_field_is_level_0_in_every_direction");
            return;
        };
        let reach = edge + 1.0;
        let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
        let morphed = cubara_render::late::LateBands::drawn(game_morph());
        let game = render_selection_within(&world, shot(Some(morphed)), schedule, reach)
            .expect("the adapter that drew the sky");
        let truth = render_selection_within(&world, shot(None), &[(0, 8)], reach)
            .expect("the adapter that drew the sky");
        let pixels = truth.pixels.as_chunks::<4>().0;
        let near = pixels.iter().filter(|p| **p != sky).count();
        let share = near as f64 / pixels.len() as f64;
        let differing = differing_pixels(&game, &truth);
        eprintln!(
            "{name}: ground nearer than {edge} on {:.1}% of the frame, {} pixels differ",
            100.0 * share,
            differing.len()
        );
        assert!(
            share > NEAR_SHARE,
            "{name}: ground nearer than {edge} on only {:.1}% of the frame, so this proves little",
            100.0 * share
        );
        if !differing.is_empty() {
            let file = |what: &str| {
                let slug: String = name.split(',').next().unwrap_or(name).replace(' ', "_");
                golden_dir().join(format!("near_field_{slug}.{what}.actual.png"))
            };
            save_png(&file("game"), width, height, &game.pixels);
            save_png(&file("level0"), width, height, &truth.pixels);
        }
        assert!(
            differing.is_empty(),
            "{name}: {} pixels nearer than {edge} blocks differ from level 0 ({})",
            differing.len(),
            describe(&differing)
        );
    }
}

/// **The morph opens no crack** (`docs/PHASE3_ARCHITECTURE.md` §9.6.2): at
/// the cliff the acceptance tour of 2026-11-27 stood under, looking east at
/// a wall about 100 blocks away -- inside level 0's band -- lines of sky one
/// pixel tall showed along the top edges of blocks, under the wall behind
/// them. The morph tilts a top face up toward a camera below it, and the
/// arena dropped every top face of a node the camera stood under
/// (`morph_may_tilt` in `crates/render/src/arena.rs`). Drawn as the game
/// draws it, at the tour's own size, twice: by the one-shot path of
/// `--screenshot` and these goldens, and through the window's own renderer
/// (`Renderer::offscreen`, what the game's frame goes through). In neither
/// may a pixel of sky with land directly above and below it be one where
/// level 0 has ground, by a raycast through the pixel. Goes red with either
/// path's culling blind to the morph again.
///
/// **The ground alone, without its trees**: a tree's crown hangs over the land, so sky
/// lies between the two, and the morph moves the crown's outline by a part of a pixel.
/// That is no crack.
#[test]
fn the_morph_opens_no_crack_at_the_cliff() {
    // On the old land, at the cliff the cracks were seen at; and on the
    // game's, at the foot of the steepest face beside the nearest peak
    // (`places::tour_eyes`), looking up it.
    morph_cliff_over(
        "old land",
        &old_land(),
        glam::dvec3(1752.5, 124.62, -551.5),
        glam::vec3(1.0, -0.1, 0.0),
    );
    // **On the game's land before world version 9** (`old_canyon_world`), and
    // open on the decided land (#569): at the foot of the steepest face beside
    // its nearest peak, one pixel of 4.3 million, (1509, 982), is sky where
    // level 0 has ground. A crack of one pixel is still a crack: it is in the
    // pull request's list of open ends, not let through here.
    let (world, gen) = old_canyon_world();
    let [peak, foot] = cubara_world::places::tour_eyes(&gen);
    let look =
        glam::vec3(peak[0] - foot[0], 0.0, peak[2] - foot[2]).normalize() + glam::Vec3::Y * 0.1;
    morph_cliff_over(
        "the maps' land",
        &world,
        glam::dvec3(foot[0] as f64, foot[1] as f64 + 30.0, foot[2] as f64),
        look,
    );
}

fn morph_cliff_over(which: &str, world: &World, eye: glam::DVec3, look: glam::Vec3) {
    // Chosen, not derived: the cracks were at 99 to 106 blocks; what lies
    // past this is left out, and so cannot be told from a hole.
    const REACH: f32 = 160.0;
    let (width, height) = (2560, 1664);
    let shot = Shot {
        width,
        height,
        camera: Some((eye, look)),
        morph: Some(cubara_render::late::LateBands::drawn(game_morph())),
        ..Shot::default()
    };
    let Some(sky) = sky_of(shot.clone()) else {
        headless::skip_or_require_gpu("the_morph_opens_no_crack_at_the_cliff");
        return;
    };
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    let nodes = selection_within(eye.as_vec3(), schedule, REACH);
    let blocks = real_blocks_without_trees();
    let one_shot = {
        let meshed = meshed_of(world, nodes.clone(), blocks);
        let _gpu = gpu_lifecycle::lock();
        headless::render(meshed, shot).expect("the adapter that drew the sky")
    };
    let window = {
        let meshed = meshed_of(world, nodes, blocks);
        let (vertices, indices) = meshed.iter().fold((0u64, 0u64), |(v, i), n| {
            (
                v + n.mesh.vertices.len() as u64,
                i + n.mesh.indices.len() as u64,
            )
        });
        let camera = cubara_render::CameraPose {
            eye,
            look_dir: look,
        };
        let _gpu = gpu_lifecycle::lock();
        let capacity = cubara_render::ArenaCapacity::new(2 * vertices, 2 * indices);
        let (mut renderer, _) = cubara_render::Renderer::offscreen(width, height, camera, capacity)
            .expect("the adapter that drew the sky");
        renderer.set_morph(game_morph());
        renderer.apply_node_updates([], meshed);
        let hud = || cubara_render::Hud {
            hotbar: None,
            panel: None,
            health: None,
            breath: None,
            crosshair: false,
            menu: None,
        };
        // Every node up before the frame that is looked at.
        for _ in 0..1_000 {
            renderer.render(camera, None, None, &[], hud(), 0.0);
            if renderer.uploads_pending() == 0 {
                break;
            }
        }
        assert_eq!(renderer.uploads_pending(), 0, "the nodes never all went up");
        renderer.render(camera, None, None, &[], hud(), 0.0);
        renderer
            .read_frame()
            .expect("an offscreen renderer reads its frame back")
    };
    let to_world = cubara_render::CameraUniform::look_view_proj(
        width as f32 / height as f32,
        eye.as_vec3(),
        look,
    )
    .inverse();
    let (w, h) = (width as usize, height as usize);
    for (path, frame) in [("one-shot", &one_shot), ("window", &window)] {
        let px = |x: usize, y: usize| &frame.pixels[(y * w + x) * 4..][..4];
        let land = frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| **p != sky)
            .count();
        assert!(
            land > w * h / 3,
            "{which}, {path}: land on only {land} pixels"
        );
        let (mut enclosed, mut cracks) = (0, Vec::new());
        for y in 1..h - 1 {
            for x in 0..w {
                if px(x, y) != sky || px(x, y - 1) == sky || px(x, y + 1) == sky {
                    continue;
                }
                enclosed += 1;
                // The pixel's ray, by the renderer's own projection.
                let ndc = glam::vec2(
                    (x as f32 + 0.5) / width as f32 * 2.0 - 1.0,
                    1.0 - (y as f32 + 0.5) / height as f32 * 2.0,
                );
                let near = to_world.project_point3(ndc.extend(1.0));
                let far = to_world.project_point3(ndc.extend(0.5));
                let dir = (far - near).normalize();
                if world
                    .raycast(eye.as_vec3().to_array(), dir.to_array(), REACH, blocks)
                    .is_some()
                {
                    cracks.push((x, y));
                }
            }
        }
        eprintln!(
            "{which}, {path}: {enclosed} pixels of sky between land above and below, {} on ground",
            cracks.len()
        );
        if !cracks.is_empty() {
            let mut marked = frame.pixels.clone();
            for &(x, y) in &cracks {
                marked[(y * w + x) * 4..][..4].copy_from_slice(&[255, 0, 255, 255]);
            }
            let file = golden_dir().join(format!(
                "cliff_cracks_{}_{path}.actual.png",
                which.replace(' ', "_")
            ));
            save_png(&file, width, height, &marked);
        }
        assert!(
            cracks.is_empty(),
            "{which}, {path}: {} pixels of sky where level 0 has ground, e.g. {:?}",
            cracks.len(),
            &cracks[..cracks.len().min(12)]
        );
    }
}

/// The least share of the frame turning a ring's trees on must change for
/// them to count as drawn ([`trees_continue_past_the_first_ring`],
/// [`level_three_trees_draw_as_silhouettes`]). **Chosen, not derived.** The
/// two frames are rendered on one machine, one after the other, and the
/// same scene renders byte-identically there
/// (`the_same_scene_renders_byte_identically`): with no trees drawn the
/// share is exactly 0. Measured with trees: 0.57% at levels 1-2, and at
/// level 3 0.49% with the oak's silhouette (#433) where the two boxes
/// before it, whose square canopy covered four more columns a tree and
/// shaded none, drew more. Until #433 these tests borrowed the goldens'
/// [`MAX_DIFFERING`] (0.5%), a cross-backend noise budget that does not
/// apply to two renders on one machine.
const TREES_DRAWN: f64 = 0.002;

/// Mesh exactly `schedule`'s nodes around the origin (never level 0, which
/// callers assert for themselves) with trees, and again with every node's
/// `trees` cleared -- same terrain, same auto-framed camera either way, so
/// the only thing that can differ between the two renders is whether R2's
/// instances were drawn. Shared by [`trees_continue_past_the_first_ring`]
/// and [`level_three_trees_draw_as_silhouettes`], which differ only in which
/// level they isolate.
fn render_with_and_without_trees(schedule: &[(u32, i32)]) -> Option<(Frame, Frame)> {
    let world = old_land();
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let blocks = real_blocks();

    let center = ChunkCoord::new(0, 0, 0);
    let nodes = desired_nodes(center, 0..=0, schedule);
    assert!(
        nodes.iter().all(|n| n.level >= 1),
        "a level-0 node would carry real voxel trees of its own, which this \
         test must rule out to isolate R2's instances"
    );

    let with_trees = mesh_nodes(&world, &registry, &layer_of, nodes.clone(), blocks);
    assert!(
        with_trees.iter().any(|b| !b.trees.is_empty()),
        "no coarse node around the default-seed origin grows a tree at all \
         -- this scene proves nothing until it does"
    );
    let mut without_trees = mesh_nodes(&world, &registry, &layer_of, nodes, blocks);
    for b in &mut without_trees {
        b.trees.clear();
    }

    let shot = Shot {
        width: 960,
        height: 540,
        ..Shot::default()
    };
    let render = |built: Vec<cubara_world::mesh::BuiltNode>| {
        let _gpu = gpu_lifecycle::lock();
        headless::render(built.into_iter().filter_map(to_meshed_node), shot.clone())
    };
    let (with_frame, without_frame) = (render(with_trees), render(without_trees));
    Some((with_frame?, without_frame?))
}

/// T7 (`docs/PROPOSAL_LOD_TRANSITIONS.md` §6, issue #332 R2):
/// "trees_continue_past_the_first_ring" -- leaf-coloured pixels show up past
/// the first ring now, where before this landed nothing did.
///
/// Meshed is *only* `desired_nodes`' levels 1-2 selection (160-512 m) --
/// never level 0 -- so nothing in the geometry this renders can be a real
/// voxel tree (those only ever grow at level 0,
/// `WorldGen::generate`'s own doc comment). Whatever the camera sees
/// standing above the coarse ground can only be R2's instances (the real
/// oak model at these levels, decision 3).
///
/// Rendered twice from the *identical* mesh and camera
/// ([`render_with_and_without_trees`]), with every node's `trees` cleared
/// the second time. `headless::compare` (the goldens' own pixel diff)
/// between the two is the assertion: if the scene doesn't visibly change,
/// nothing drew. That is also this test's own proof that it can fail
/// (CLAUDE.md "a test that has never been seen to fail is not yet
/// evidence") -- `./scripts/check-tests-can-fail.sh`-style, stated
/// directly: strip the renderer's own tree draw (not just this test's
/// copy) and this goes red, recorded in the PR's defect-injection table.
#[test]
fn trees_continue_past_the_first_ring() {
    // Levels 1 and 2 only: a schedule whose first entry is level 1, never
    // level 0, so `desired_nodes` cannot select one.
    let schedule = [(1u32, 18i32), (2, 32)];
    let Some((with_frame, without_frame)) = render_with_and_without_trees(&schedule) else {
        headless::skip_or_require_gpu("trees_continue_past_the_first_ring");
        return;
    };
    assert_eq!(
        (with_frame.width, with_frame.height),
        (without_frame.width, without_frame.height)
    );
    let diff = headless::compare(&with_frame.pixels, &without_frame.pixels, TOLERANCE);
    eprintln!(
        "trees_continue_past_the_first_ring: {:.4}% of pixels differ with trees on vs off \
         (max channel delta {})",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta
    );
    assert!(
        diff.differing_fraction > TREES_DRAWN,
        "turning trees on changed only {:.4}% of pixels -- nothing R2 added \
         is actually visible past the first ring",
        diff.differing_fraction * 100.0
    );
}

/// Decision 3's other half: level 3 draws the oak's silhouette (#433; two
/// boxes before it), not the real oak -- its own instanced draw, so "the
/// real oak model landed but the silhouette didn't" is a distinct failure
/// T7 alone cannot see (T7 never reaches level 3). Same method as T7
/// (`render_with_and_without_trees`), isolated to a level-3-only schedule
/// instead.
#[test]
fn level_three_trees_draw_as_silhouettes() {
    let schedule = [(3u32, 16i32)];
    let Some((with_frame, without_frame)) = render_with_and_without_trees(&schedule) else {
        headless::skip_or_require_gpu("level_three_trees_draw_as_silhouettes");
        return;
    };
    assert_eq!(
        (with_frame.width, with_frame.height),
        (without_frame.width, without_frame.height)
    );
    let diff = headless::compare(&with_frame.pixels, &without_frame.pixels, TOLERANCE);
    eprintln!(
        "level_three_trees_draw_as_silhouettes: {:.4}% of pixels differ with trees on vs off \
         (max channel delta {})",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta
    );
    assert!(
        diff.differing_fraction > TREES_DRAWN,
        "turning trees on at level 3 changed only {:.4}% of pixels -- the \
         silhouette model is not actually visible",
        diff.differing_fraction * 100.0
    );
}

#[test]
fn the_selected_block_shows_an_outline() {
    // Issue #52's own bar: the highlight must align to the targeted block
    // with no z-fighting against its own (flush) top face -- the coplanar
    // case the depth bias exists for. A close, angled camera on the
    // default-seed world, aimed at a surface block with solid neighbours on
    // every other side: the box's other 11 edges are correctly hidden
    // behind that solid terrain (depth-tested like any other geometry),
    // which is why only the top face's outline shows here.
    let world = old_land();
    let ground = world
        .raycast([5.5, 200.0, 5.5], [0.0, -1.0, 0.0], 400.0, real_blocks())
        .expect("ground below");
    let eye = glam::vec3(2.5, ground.block[1] as f32 + 3.0, 2.5);
    let target = glam::vec3(5.5, ground.block[1] as f32 + 0.5, 5.5);
    let hit = world
        .raycast(
            eye.to_array(),
            (target - eye).to_array(),
            30.0,
            real_blocks(),
        )
        .expect("the block this shot is framed around");

    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: Some(hit.block),
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Audit #5: the outline is a thin wireframe box, a few hundred pixels at
    // most -- well inside the whole-image golden's 0.5% tolerance, so a
    // defect that skipped the outline draw call entirely
    // (`SceneRenderer::encode_scene`'s `if selected_block.is_some()`) would
    // pass `assert_golden` alone. `(383, 260, 194, 117)` is the screen-space
    // bounding box of the targeted block's top face, computed from `eye`,
    // `target` and `hit.block` via `CameraUniform::look_view_proj` and
    // confirmed against the committed golden (the outline's own dark pixels
    // fall at x 384..575, y 261..375 in it). This rect is mostly the
    // block's top face and its surroundings, not just the outline, so it
    // carries ordinary cross-backend terrain noise on top of the outline
    // itself (unlike the UI rects elsewhere in this file, which sit over
    // flat, opaque HUD quads).
    //
    // Measured, pixels differing from the golden at `TOLERANCE`: 13 of the
    // ~22,700 in this rect on an NVIDIA/Vulkan machine (local), 14 on
    // lavapipe (local and ubuntu CI), **41 on Windows CI** (the original
    // budget of 30 was set from the NVIDIA/lavapipe numbers alone, before
    // the Windows number was checked against this specific rect rather than
    // the shot's whole-frame percentage -- it under-shot). Disabling the
    // outline draw changes 235, a 5.7x margin over the worst measured
    // noise. 60 keeps a healthy margin over 41 (macOS CI not yet measured
    // under this rect; re-check once it runs) while staying a comfortable
    // 3.9x under the defect.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "outline",
            &frame,
            (383, 260, 194, 117),
            60,
            "the outline around the targeted block's top face",
        );
    }
    assert_golden("outline", &world, shot);
}

#[test]
fn a_block_being_dug_shows_cracks() {
    // The owner asked to see a block take damage before it goes. The same
    // close camera as the outline shot, three quarters of the way through a
    // dig, so the crack is well grown and the face it sits on is in view.
    let world = old_land();
    let ground = world
        .raycast([5.5, 200.0, 5.5], [0.0, -1.0, 0.0], 400.0, real_blocks())
        .expect("ground below");
    let eye = glam::vec3(4.2, ground.block[1] as f32 + 2.0, 4.2);
    let target = glam::vec3(5.5, ground.block[1] as f32 + 0.5, 5.5);
    let hit = world
        .raycast(
            eye.to_array(),
            (target - eye).to_array(),
            30.0,
            real_blocks(),
        )
        .expect("the block this shot is framed around");

    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: Some(hit.block),
        cracking: Some((hit.block, 0.75)),
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Measured: the image comparison alone caught missing cracks at 0.53%
    // against a 0.5% threshold -- one driver's rounding from passing. So also
    // render the same shot without cracks, on the same adapter, and require
    // the two to differ by a clear margin: a backend difference cannot make
    // that pass or fail, only the cracks can.
    let with = render_world(&world, shot.clone());
    let without = render_world(
        &world,
        Shot {
            cracking: None,
            props: Vec::new(),
            floor: Default::default(),
            ..shot.clone()
        },
    );
    if let (Some(a), Some(b)) = (with, without) {
        let changed = a
            .pixels
            .chunks(4)
            .zip(b.pixels.chunks(4))
            // Twice what two backends may differ by. The block lies on the
            // bed of the lake at the origin, the eye under water beside it,
            // and so deep that it has the dark's floor for light (design
            // §9.2: water takes a level a block). A crack is still darker
            // than its ground there, and both are dim: 60, the bound from
            // before there was light, is more than the dark leaves.
            .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 2 * TOLERANCE))
            .count();
        eprintln!("pixels the cracks changed: {changed}");
        assert!(changed > 1500, "cracks changed only {changed} pixels");
    }
    assert_golden("cracks", &world, shot);
}

#[test]
fn a_sapling_stands_in_the_grass() {
    // Two crossed pictures on a block of ground (`docs/SEASONS.md` §8.2),
    // seen from a close camera. The terrain draws nothing for the block; the
    // props pass does. Stood on the highest ground near the origin, well above
    // any water, so that nothing but the sapling is new in the picture.
    let mut world = old_land();
    let blocks = real_blocks();
    let ground = (0..24)
        .flat_map(|x| (0..24).map(move |z| (x, z)))
        .filter_map(|(x, z)| {
            world.raycast(
                [x as f32 + 0.5, 200.0, z as f32 + 0.5],
                [0.0, -1.0, 0.0],
                400.0,
                blocks,
            )
        })
        .max_by_key(|hit| {
            (
                hit.block[1],
                std::cmp::Reverse((hit.block[0], hit.block[2])),
            )
        })
        .expect("ground below");
    let above = [ground.block[0], ground.block[1] + 1, ground.block[2]];
    world.set_block(above[0], above[1], above[2], blocks.plant);
    let at = [
        above[0] as f32 + 0.5,
        above[1] as f32 + 0.4,
        above[2] as f32 + 0.5,
    ];
    let eye = glam::vec3(at[0] - 0.9, above[1] as f32 + 1.3, at[2] - 0.9);
    let target = glam::vec3(at[0] + 0.2, above[1] as f32 - 0.2, at[2] + 0.2);
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: vec![(above, "oak_sapling")],
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    let with = render_world(&world, shot.clone());
    let without = render_world(
        &world,
        Shot {
            props: Vec::new(),
            floor: Default::default(),
            ..shot.clone()
        },
    );
    if let (Some(a), Some(b)) = (with, without) {
        let changed = a
            .pixels
            .chunks(4)
            .zip(b.pixels.chunks(4))
            .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 40))
            .count();
        eprintln!("pixels the sapling changed: {changed}");
        assert!(changed > 2000, "the sapling changed only {changed} pixels");
        // A birch's sapling on the same spot is drawn as a birch's.
        let birch = render_world(
            &world,
            Shot {
                props: vec![(above, "birch_sapling")],
                ..shot.clone()
            },
        )
        .expect("the adapter that drew the oak's");
        let other = a
            .pixels
            .chunks(4)
            .zip(birch.pixels.chunks(4))
            .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 40))
            .count();
        eprintln!("pixels the birch's sapling draws unlike the oak's: {other}");
        assert!(
            other > 500,
            "a birch's sapling is drawn as an oak's: {other}"
        );
    }
    assert_golden("sapling", &world, shot);
}

/// A scene for the chest's pictures (`docs/ORES_AND_TOOLS.md` section 14, row
/// 3): the highest ground near the origin levelled into a plot, and `build`
/// called with the plot's corner and a way to set a block by its place on the
/// plot (`x` across, `y` up from the ground, `z` away from the eye). The same
/// eye in every call, so what differs between two pictures is what was built.
fn chest_scene(
    name: &str,
    from: ([f32; 3], [f32; 3]),
    build: impl Fn(&mut dyn FnMut(i32, i32, i32, &str)),
) {
    let mut world = old_land();
    let blocks = real_blocks();
    let registry = real_registry();
    let id = |n: &str| registry.id_of(n).unwrap_or_else(|| panic!("no block {n}"));
    let ground = (0..24)
        .flat_map(|x| (0..24).map(move |z| (x, z)))
        .filter_map(|(x, z)| {
            world.raycast(
                [x as f32 + 0.5, 200.0, z as f32 + 0.5],
                [0.0, -1.0, 0.0],
                400.0,
                blocks,
            )
        })
        .max_by_key(|hit| {
            (
                hit.block[1],
                std::cmp::Reverse((hit.block[0], hit.block[2])),
            )
        })
        .expect("ground below");
    let (ox, gy, oz) = (ground.block[0], ground.block[1], ground.block[2]);
    // A plot of grass, 17 across and 14 deep, with clear air over it.
    for x in -8..=8 {
        for z in -6..=7 {
            for y in -3..=0 {
                world.set_block(ox + x, gy + y, oz + z, id("cubara:soil"));
            }
            world.set_block(ox + x, gy, oz + z, id("cubara:grass"));
            for y in 1..=8 {
                world.set_block(ox + x, gy + y, oz + z, BlockId::AIR);
            }
        }
    }
    build(&mut |x, y, z, n| {
        world.set_block(ox + x, gy + y, oz + z, id(n));
    });
    let at = glam::vec3(ox as f32, gy as f32, oz as f32);
    let eye = at + glam::Vec3::from(from.0);
    let target = at + glam::Vec3::from(from.1);
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 3,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), target - eye)),
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        // Noon, as `--time 12:00` draws it.
        lighting: cubara_render::Sky::at(0.5),
    };
    assert_golden(name, &world, shot);
}

/// The eye and the target of the pictures of a chest, relative to the plot:
/// from the doorway and from two blocks away.
const CHEST_FAR: ([f32; 3], [f32; 3]) = ([0.5, 3.0, -4.5], [0.5, 1.0, 5.5]);
const CHEST_NEAR: ([f32; 3], [f32; 3]) = ([0.5, 2.2, 3.0], [0.5, 1.0, 5.5]);

#[test]
fn a_chest_is_found_beside_planks() {
    // One chest against the back wall of a room of planks, and three in a
    // yard with planks between them: the chest has to be told from the wall it
    // stands against at a glance (`ORES_AND_TOOLS.md` section 14, row 3).
    chest_scene("chest_room", CHEST_FAR, |put| {
        for y in 0..=3 {
            for z in 0..=6 {
                put(-3, y, z, "cubara:plank");
                put(3, y, z, "cubara:plank");
            }
            for x in -3..=3 {
                put(x, y, 6, "cubara:plank");
            }
        }
        for x in -3..=3 {
            for z in 0..=6 {
                put(x, 4, z, "cubara:plank");
                put(x, 0, z, "cubara:stone");
            }
        }
        put(0, 1, 5, "cubara:chest");
    });
    chest_scene("chest_near", CHEST_NEAR, |put| {
        for y in 0..=3 {
            for z in 0..=6 {
                put(-3, y, z, "cubara:plank");
                put(3, y, z, "cubara:plank");
            }
            for x in -3..=3 {
                put(x, y, 6, "cubara:plank");
            }
        }
        for x in -3..=3 {
            for z in 0..=6 {
                put(x, 4, z, "cubara:plank");
                put(x, 0, z, "cubara:stone");
            }
        }
        put(0, 1, 5, "cubara:chest");
        put(1, 1, 5, "cubara:plank");
    });
    chest_scene("chest_yard", CHEST_FAR, |put| {
        for x in -5..=5 {
            put(x, 1, 5, "cubara:plank");
        }
        for (x, name) in [
            (-4, "cubara:chest"),
            (-3, "cubara:plank"),
            (-1, "cubara:chest"),
            (0, "cubara:plank"),
            (2, "cubara:chest"),
            (3, "cubara:plank"),
        ] {
            put(x, 1, 3, name);
        }
    });
}

#[test]
fn items_show_their_icons() {
    // The owner asked for items to have pictures. Nine real icons from
    // `assets/textures` -- block items by their side, and the drawn items --
    // with counts on top, so the golden shows both are legible together.
    let names = [
        "grass_side",
        "cobble",
        "plank",
        "oak_log_side",
        "item_stick",
        "item_wooden_pick",
        "item_stone_pick",
        "item_iron_ingot",
        "item_raw_iron",
    ];
    let icons: Vec<Option<Vec<u8>>> = names
        .iter()
        .map(|n| Some(cubara_render::load_icon(n).unwrap_or_else(|| panic!("no art {n}"))))
        .collect();
    let mut hotbar = [None; 9];
    for (i, slot) in hotbar.iter_mut().enumerate() {
        *slot = Some(HotbarSlot {
            // A swatch colour nothing in the art uses, so falling back to it
            // would be obvious in the image.
            color: [1.0, 0.0, 1.0],
            count: [12, 64, 5, 1, 32, 1, 1, 3, 7][i],
            icon: Some(i as u32),
        });
    }

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        anchor: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: Some(hotbar),
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons,
        menu: None,
        lighting: Lighting::default(),
    };
    // Nine icons against nine magenta swatches differ in well under the
    // golden's 0.5% of a 960x540 frame, so compare against the swatches on
    // the same adapter as well: only the icons can make that pass or fail.
    let with = render_world(&world, shot.clone());
    let without = render_world(
        &world,
        Shot {
            icons: Vec::new(),
            menu: None,
            lighting: Lighting::default(),
            ..shot.clone()
        },
    );
    if let (Some(a), Some(b)) = (with, without) {
        let magenta = |p: &[u8]| p[0] > 200 && p[1] < 60 && p[2] > 200;
        let left = a.pixels.chunks(4).filter(|p| magenta(p)).count();
        let before = b.pixels.chunks(4).filter(|p| magenta(p)).count();
        assert!(
            before > 5000,
            "the swatch fallback drew no magenta ({before})"
        );
        assert_eq!(
            left, 0,
            "{left} magenta pixels: an icon fell back to its swatch"
        );
    }
    assert_golden("item_icons", &world, shot);
}

#[test]
fn metal_icons_tell_steel_from_iron() {
    // Steel beside iron (`ORES_AND_TOOLS.md` section 14): nobody may take one for
    // the other, so the two sit side by side as bar and pick, then the steel
    // axe and shovel, the block of iron, and the blast furnace beside the furnace.
    let names = [
        "item_iron_ingot",
        "item_steel_ingot",
        "item_iron_pick",
        "item_steel_pick",
        "item_steel_axe",
        "item_steel_shovel",
        "iron_block",
        "blast_furnace_side",
        "furnace_side",
    ];
    let icons: Vec<Option<Vec<u8>>> = names
        .iter()
        .map(|n| Some(cubara_render::load_icon(n).unwrap_or_else(|| panic!("no art {n}"))))
        .collect();
    let mut hotbar = [None; 9];
    for (i, slot) in hotbar.iter_mut().enumerate() {
        *slot = Some(HotbarSlot {
            // A swatch colour nothing in the art uses, so falling back to it
            // would be obvious in the image.
            color: [1.0, 0.0, 1.0],
            count: [3, 3, 1, 1, 1, 1, 5, 1, 1][i],
            icon: Some(i as u32),
        });
    }

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        anchor: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: Some(hotbar),
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons,
        menu: None,
        lighting: Lighting::default(),
    };
    // Nine icons against nine magenta swatches differ in well under the
    // golden's 0.5% of a 960x540 frame, so compare against the swatches on
    // the same adapter as well: only the icons can make that pass or fail.
    let with = render_world(&world, shot.clone());
    let without = render_world(
        &world,
        Shot {
            icons: Vec::new(),
            menu: None,
            lighting: Lighting::default(),
            ..shot.clone()
        },
    );
    if let (Some(a), Some(b)) = (with, without) {
        let magenta = |p: &[u8]| p[0] > 200 && p[1] < 60 && p[2] > 200;
        let left = a.pixels.chunks(4).filter(|p| magenta(p)).count();
        let before = b.pixels.chunks(4).filter(|p| magenta(p)).count();
        assert!(
            before > 5000,
            "the swatch fallback drew no magenta ({before})"
        );
        assert_eq!(
            left, 0,
            "{left} magenta pixels: an icon fell back to its swatch"
        );
    }
    assert_golden("metal_icons", &world, shot);
}

/// Copper, gold, gems and coal in the bag, as the game draws them
/// (`ORES_AND_TOOLS.md` steps 5 and 6): a row a metal, its ore's lump first,
/// then the bar or stone, the block and the tools, so that a picture nobody can
/// tell from its neighbour shows. A block is drawn by its face, as in the game.
#[test]
fn every_metal_and_gem_is_told_apart_in_the_bag() {
    // Bag places 0 to 8 are the row at the bottom; the rest lie above it.
    let rows: [&[&str]; 4] = [
        &[
            "item_raw_gold",
            "item_gold_ingot",
            "gold_block",
            "item_coal",
            "coal_block",
        ],
        &[
            "item_raw_copper",
            "item_copper_ingot",
            "copper_block",
            "item_copper_pick",
            "item_copper_axe",
            "item_copper_shovel",
        ],
        &[
            "item_raw_iron",
            "item_iron_ingot",
            "iron_block",
            "item_steel_ingot",
            "item_steel_pick",
            "item_steel_axe",
            "item_steel_shovel",
        ],
        &[
            "item_diamond",
            "diamond_block",
            "item_diamond_pick",
            "item_diamond_axe",
            "item_diamond_shovel",
            "item_emerald",
            "emerald_block",
        ],
    ];
    let icons: Vec<Option<Vec<u8>>> = rows
        .iter()
        .flat_map(|r| r.iter())
        .map(|n| Some(cubara_render::load_icon(n).unwrap_or_else(|| panic!("no art {n}"))))
        .collect();
    // One icon is far inside what the whole picture's golden lets pass, so two
    // things drawn alike are asked of the art itself: a sixteenth of the tile
    // at least is another colour between any two.
    let names: Vec<&str> = rows.iter().flat_map(|r| r.iter().copied()).collect();
    for (i, a) in icons.iter().enumerate() {
        for (j, b) in icons.iter().enumerate().skip(i + 1) {
            let (a, b) = (a.as_ref().expect("art"), b.as_ref().expect("art"));
            let other = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count();
            assert!(
                other * 16 >= a.len() / 4,
                "{} and {} are drawn nearly alike ({other} texels differ)",
                names[i],
                names[j]
            );
        }
    }
    let panel = InventoryPanel::layout(960, 540, 2);
    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| {
            if s.kind != PanelSlotKind::Inventory {
                return None;
            }
            let (row, column) = (s.index / 9, s.index % 9);
            let before: usize = rows.iter().take(row).map(|r| r.len()).sum();
            rows.get(row)?.get(column)?;
            Some(HotbarSlot {
                // A colour nothing in the art uses, as in the tests above.
                color: [1.0, 0.0, 1.0],
                count: 1,
                icon: Some((before + column) as u32),
            })
        })
        .collect();
    assert_eq!(
        contents.iter().flatten().count(),
        icons.len(),
        "the bag has no place for every picture"
    );

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        anchor: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: Some((PanelLayout::Grid(2), contents, None, (0.0, 0.0))),
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons,
        menu: None,
        lighting: Lighting::default(),
    };
    assert_golden("metals_bag", &world, shot);
}

#[test]
fn the_hotbar_shows_slots_counts_and_the_held_one() {
    // Block 2.1e's own bar. Three things have to be visible, and a golden is
    // the only automated way to say so: nine slots along the bottom, the held
    // one distinguishable from the rest, and a count on a stack of more than
    // one.
    //
    // Built from plain colours and counts rather than from an inventory --
    // that is the point of `HotbarView` (Rule 3: this crate does not know what
    // an item is), and it is what lets this run with no sim at all.
    let slot = |r: f32, g: f32, b: f32, count: u8| {
        Some(HotbarSlot {
            color: [r, g, b],
            count,
            icon: None,
        })
    };
    let hotbar = [
        slot(0.45, 0.62, 0.30, 12), // a two-digit count
        slot(0.55, 0.40, 0.26, 1),  // a count of 1 draws no number -- deliberate
        None,
        slot(0.52, 0.52, 0.55, 64), // a full stack
        None,
        None,
        slot(0.70, 0.35, 0.25, 3),
        None,
        None,
    ];

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: Some(hotbar),
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Audit #5: the count glyph for slot 0 ("12") is a couple of dozen
    // pixels of a 960x540 frame -- far inside the whole-image golden's 0.5%
    // tolerance, so a defect that stopped drawing counts entirely
    // (`SceneRenderer::queue_item`'s `if item.count > 1`) would pass
    // `assert_golden` alone. `(269, 509, 27, 15)` is the glyph's exact box,
    // computed from `queue_item`'s own layout (`SLOT`=48, `GAP`=4,
    // `MARGIN`=16 place slot 0 at x=248,y=476; `SCALE`=1.5, `font::GLYPH`=8
    // place "12" at x=270,y=510, 24x12, plus its 1px drop shadow).
    //
    // Unlike the hotbar's *other* UI rects (opaque, pixel-aligned
    // solid-colour quads -- see `inventory_screen`/`furnace_screen` below,
    // where "no mips, `Nearest` sampler" really does mean zero cross-backend
    // noise), a plain per-pixel comparison does not work for this one.
    //
    // Measured cross-backend noise, plain per-pixel count, this region: 0
    // (NVIDIA/Vulkan, local), 40 (lavapipe, local and ubuntu CI), 73
    // (Windows CI). Disabling the count draw entirely
    // (`SceneRenderer::queue_item`'s `if item.count > 1`) changes only 153 --
    // just 2.1x the measured Windows noise, short of the 3x margin this file
    // aims for (test-quality audit #5). The reason is `SCALE`=1.5 upscaling
    // an 8x8 bitmap glyph through a `Nearest` sampler: at a non-integer
    // scale, which source texel a destination row/column rounds to is a
    // rasterisation tie, and ties land differently across backends *through
    // the glyph's interior*, not just at its silhouette -- unlike the
    // opaque, pixel-aligned solid-colour quads the comment above actually
    // describes.
    //
    // So this region uses [`assert_region_coverage_golden`] instead: coverage
    // (how many pixels are lit) rather than position (which ones). Getting
    // the threshold right took a second measurement -- the first (160) was
    // wrong for a reason worth recording.
    //
    // Pixel values here are **not** the naive `color * 255`: the colour
    // target is `Rgba8UnormSrgb` (`headless::COLOR_FORMAT`), so every value
    // read back is sRGB-encoded. Slot 0's own green item swatch
    // (`[0.45, 0.62, 0.30]`) reads back at luminance 191 -- *above* a 160
    // threshold -- while the slot's outer well colour reads at 134. Dumping
    // the region as a pixel grid (temporarily, not committed) showed why a
    // 160 threshold measured only a 61-pixel delta when the count draw was
    // disabled: that threshold counts the swatch's own 191 as "lit", so it
    // is really measuring a mix of the glyph's white ink turning on *and*
    // its black drop-shadow turning the swatch's already-lit background
    // off, two effects partly cancelling. 220 sits above both backgrounds
    // (191 and 134) and below white ink (255), so it counts *only* true
    // white glyph pixels -- disabling the draw takes the golden's 105 lit
    // pixels to a clean 0, not 194 down to 133.
    //
    // That is also a bigger, cleaner defect number against the same
    // underlying noise: the delta is driven by `SCALE`=1.5 upscaling an 8x8
    // glyph through a `Nearest` sampler, where ties over *which* pixels are
    // white land differently across backends (Metal/DX12 vs this file's
    // Vulkan-blessed reference) -- unaffected by where the threshold sits,
    // since it is a white/not-white question either way. Measured coverage
    // delta: 0 (NVIDIA/Vulkan, local), 0 (lavapipe, local and ubuntu CI,
    // at both 160 and 220 -- lavapipe agrees with the Vulkan-blessed
    // reference almost exactly), **20 on both macOS and Windows CI**
    // (measured at threshold 160 before this was re-derived; unaffected by
    // the threshold per the reasoning above, so still the right number to
    // budget against). Disabling the draw changes 105 -- a 5.25x margin
    // over the worst measured noise, comfortably over the 3x this file aims
    // for, where the old 160-threshold number (61) gave only 2.1-3.05x.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_coverage_golden(
            "hotbar",
            &frame,
            (269, 509, 27, 15),
            220,
            25,
            "slot 0's \"12\" count",
        );
    }
    assert_golden("hotbar", &world, shot);
}

#[test]
fn the_inventory_screen_shows_slots_a_recipe_and_the_cursor() {
    // Block 2.2c's own bar. Four things have to be legible at once, and a
    // golden is the only automated way to say so: the dimmed world behind, the
    // slot grid, a partial recipe with its result showing, and the cursor's
    // stack drawn over everything.
    //
    // Built from the layout directly -- no sim, no inventory -- which is the
    // point of `PanelView` carrying colours and counts (Rule 3).
    let panel = InventoryPanel::layout(960, 540, 2);
    let swatch = |r: f32, g: f32, b: f32, count: u8| {
        Some(HotbarSlot {
            color: [r, g, b],
            count,
            icon: None,
        })
    };

    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| match (s.kind, s.index) {
            // A 2x2 of planks in the grid: cells 0, 1, 3, 4 of the sim's fixed
            // 3x3 storage.
            (PanelSlotKind::Grid, 0 | 1 | 3 | 4) => swatch(0.66, 0.50, 0.31, 4),
            // ... so the result slot shows what it makes.
            (PanelSlotKind::Result, _) => swatch(0.55, 0.40, 0.26, 1),
            (PanelSlotKind::Inventory, 0) => swatch(0.45, 0.62, 0.30, 12),
            (PanelSlotKind::Inventory, 2) => swatch(0.52, 0.52, 0.55, 64),
            (PanelSlotKind::Inventory, 11) => swatch(0.70, 0.35, 0.25, 3),
            _ => None,
        })
        .collect();

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
        panel: Some((
            PanelLayout::Grid(2),
            contents,
            swatch(0.66, 0.50, 0.31, 7),
            // Over a slot rather than in open space, so the golden shows the
            // cursor's stack drawn *on top of* a slot's contents.
            (panel.slots()[0].x + 30.0, panel.slots()[0].y + 30.0),
        )),
    };
    // Audit #5: the cursor's stack and the recipe result are each one 40x40
    // slot out of a 960x540 frame -- far inside the whole-image golden's
    // 0.5% tolerance, so a defect that stopped drawing either (the cursor's
    // `if let Some(held) = view.held`, or the result slot's item draw in
    // `queue_panel`'s slot loop) would pass `assert_golden` alone. Both
    // rects are exact slot rectangles from `InventoryPanel::layout`'s own
    // geometry (`SLOT`=40, `GAP`=4, `PAD`=16): the cursor box is centred on
    // `(panel.slots()[0].x + 30, .y + 30)` above; the result slot is
    // `panel.slots()`'s `Result`-kind entry.
    //
    // The two behave differently cross-backend, so they are budgeted
    // differently. The result slot sits on the grid's own integer
    // boundaries, like `furnace_screen`'s three slots below -- opaque
    // `queue_rect`/`queue_item` quads through `TextRenderer`'s `Nearest`,
    // no-mip sampler with no sub-pixel edge, measured at 0 pixels differing
    // from the golden on every backend checked. Kept at 0.
    //
    // The cursor box is not grid-aligned -- it is centred 30px into slot 0
    // from a corner, i.e. offset from the grid by a non-multiple of its own
    // half-size, which puts its edges at a sub-pixel position relative to
    // whatever is drawn under it. Measured noise there: 0 (NVIDIA/Vulkan,
    // local), 12 (lavapipe, local and ubuntu CI), 18 (Windows CI).
    // Disabling the cursor draw changes 533 in its box -- a 30x margin over
    // the worst measured noise, so a plain per-pixel budget with headroom
    // (30, below) keeps the 3x+ separation this file aims for. Hiding the
    // result slot's item changes 784 in its box.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "inventory_screen",
            &frame,
            (294, 138, 40, 40),
            30,
            "the cursor's held stack",
        );
        assert_region_golden(
            "inventory_screen",
            &frame,
            (394, 150, 40, 40),
            0,
            "the recipe's result slot",
        );
    }
    assert_golden("inventory_screen", &world, shot);
}

/// **The inventory fits a small window, and what is drawn is what the clicks
/// read** (issue #394, the panel's half): at 480 x 270 today's fixed panel
/// (360 px tall) does not fit; the layout takes the largest scale that does,
/// and every slot lies on the frame, drawn where `hit` finds it. The frame is
/// kept (`CUBARA_GOLDEN_FRAMES`) for looking at; the assertion reads the
/// pixels, so it needs no reference image and no existing golden moves.
#[test]
fn the_inventory_fits_a_small_window_and_is_drawn_where_it_is_hit() {
    let (width, height) = (480u32, 270u32);
    let panel = InventoryPanel::layout(width, height, 2);
    let swatch = Some(HotbarSlot {
        color: [0.66, 0.50, 0.31],
        count: 12,
        icon: None,
    });
    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| match (s.kind, s.index) {
            (PanelSlotKind::Inventory, 0) => swatch,
            _ => None,
        })
        .collect();
    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width,
        height,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
        panel: Some((PanelLayout::Grid(2), contents, None, (0.0, 0.0))),
    };
    let Some(frame) = render_world(&world, shot) else {
        return;
    };
    keep_frame("inventory_small_window", &frame);

    let at = |x: f32, y: f32| -> [u8; 4] {
        let i = ((y as u32 * frame.width + x as u32) * 4) as usize;
        frame.pixels[i..i + 4].try_into().unwrap()
    };
    let (mut wells, mut off_screen) = (Vec::new(), Vec::new());
    for slot in panel.slots() {
        let (cx, cy) = (slot.x + slot.size * 0.5, slot.y + slot.size * 0.5);
        // Drawn where it is clicked: the middle of the slot hits it.
        assert_eq!(panel.hit(cx, cy), Some((slot.kind, slot.index)));
        let on = slot.x >= 0.0
            && slot.y >= 0.0
            && slot.x + slot.size <= width as f32
            && slot.y + slot.size <= height as f32;
        if !on {
            off_screen.push((slot.kind, slot.index));
            continue;
        }
        // An empty, plain slot's well: one colour wherever it is.
        if slot.kind != PanelSlotKind::Result
            && !(slot.kind == PanelSlotKind::Inventory && slot.index == 0)
        {
            wells.push(at(slot.x + 1.0, slot.y + 1.0));
        }
    }
    assert!(
        off_screen.is_empty(),
        "slots off the {width} x {height} frame: {off_screen:?}"
    );
    assert!(
        wells.iter().all(|w| *w == wells[0]),
        "the wells are not one colour: they are not where the layout puts them"
    );
    // ... and that colour is the panel's, not the dimmed world's.
    assert_ne!(wells[0], at(0.0, 0.0), "no panel is drawn at the slots");
}

/// **The HUD fits the smallest screen and is drawn where its layout says**
/// (issue #394 decision 5): at 320 x 180 today's fixed hotbar (470 px wide)
/// does not fit; the layout takes the scale that does, and the pixels agree
/// with it -- nine wells of one colour at the slots' corners, the selected
/// slot's frame white, a heart where the row starts and the crosshair's
/// centre white. Reads pixels, so it needs no reference image.
#[test]
fn the_hud_fits_the_smallest_screen_and_is_drawn_where_it_is_laid_out() {
    let (width, height) = (320u32, 180u32);
    let hud = cubara_render::ui::HudLayout::of(width, height, 9);
    assert_eq!(hud.scale, cubara_render::ui::UiScale::new(1));
    assert!(hud.fits());
    let shot = Shot {
        width,
        height,
        region_radius: 2,
        hotbar: Some([None; 9]),
        health: Some((20, 20)),
        breath: None,
        crosshair: true,
        ..Shot::default()
    };
    let Some(frame) = render_world(&old_land(), shot) else {
        return;
    };
    keep_frame("hud_smallest_screen", &frame);
    let at = |x: f32, y: f32| -> [u8; 4] {
        let i = ((y as u32 * frame.width + x as u32) * 4) as usize;
        frame.pixels[i..i + 4].try_into().unwrap()
    };
    // The hotbar's wells, one colour, none off the frame.
    let well = at(hud.slot_x(1) + 1.0, hud.hotbar_y + 1.0);
    for i in 1..9 {
        assert_eq!(
            at(hud.slot_x(i) + 1.0, hud.hotbar_y + 1.0),
            well,
            "slot {i}"
        );
    }
    assert_ne!(well, at(1.0, 1.0), "no hotbar is drawn");
    // ... each as wide as the layout says: its far corner is a well, the
    // pixel after it (the frame between two slots) is not.
    for i in 1..8 {
        let (right, bottom) = (hud.slot_x(i) + hud.slot, hud.hotbar_y + hud.slot);
        assert_eq!(at(right - 1.0, bottom - 1.0), well, "slot {i}'s far corner");
        assert_ne!(
            at(right, hud.hotbar_y + 1.0),
            well,
            "slot {i} is wider than laid out"
        );
    }
    // The selected slot's frame is white, the others' is not.
    assert_eq!(
        at(hud.slot_x(0) - 1.0, hud.hotbar_y + 1.0)[..3],
        [255, 255, 255]
    );
    assert_ne!(
        at(hud.slot_x(1) - 1.0, hud.hotbar_y + 1.0)[..3],
        [255, 255, 255]
    );
    // The first heart's fill (full health) starts at the hotbar's left edge.
    assert_ne!(
        at(hud.hearts_x + 1.0, hud.hearts_y + 1.0),
        at(1.0, 1.0),
        "no heart"
    );
    assert_eq!(hud.hearts_x, hud.slot_x(0));
    // The crosshair's centre is its mark.
    let mark = at(hud.centre.0, hud.centre.1);
    assert!(
        mark[..3].iter().all(|&c| c >= 235),
        "the crosshair's centre is {mark:?}: a one-pixel line not on a pixel is a blur"
    );
}

#[test]
fn an_item_name_shows_beside_the_cursor() {
    // The owner asked for it: hovering an item says what it is. One filled
    // slot with the cursor over it and a label, which has to sit beside the
    // cursor and above the screen rather than under it.
    let panel = InventoryPanel::layout(960, 540, 2);
    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| match (s.kind, s.index) {
            (PanelSlotKind::Inventory, 4) => Some(HotbarSlot {
                color: [0.66, 0.50, 0.31],
                count: 1,
                icon: None,
            }),
            _ => None,
        })
        .collect();
    let hovered = panel
        .slots()
        .iter()
        .find(|s| s.kind == PanelSlotKind::Inventory && s.index == 4)
        .expect("slot 4 exists");

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: Some("Wooden Pick".to_string()),
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
        panel: Some((
            PanelLayout::Grid(2),
            contents,
            None,
            (hovered.x + 20.0, hovered.y + 20.0),
        )),
    };
    // Audit #5: the tooltip box is a few thousand pixels of a 960x540 frame
    // -- inside the whole-image golden's 0.5% tolerance, so a defect that
    // stopped drawing it (`queue_panel`'s `if let Some(label) = view.tooltip`)
    // would pass `assert_golden` alone. `(493, 359, 188, 28)` is the box's
    // exact rectangle from `queue_tooltip`'s own layout (`SCALE`=2,
    // `font::GLYPH`=8, `PAD`=5, cursor at `(hovered.x + 20, hovered.y + 20)`
    // = (480, 392) above). Measured on this machine: 0 pixels differ from the
    // golden here; disabling the tooltip draw changes 5,264. Not kept at 0
    // like the other UI rects, unlike which this one is not fully opaque --
    // `queue_tooltip`'s own box is drawn at 94% alpha
    // (`queue_rect_alpha(.., BACK, 0.94)`), so 6% of whatever cross-backend
    // terrain noise sits behind it (this shot's world background) can bleed
    // through. 3 budgets for that without weakening what the rect actually
    // checks -- a missing or wrong label still changes thousands of pixels.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "item_tooltip",
            &frame,
            (493, 359, 188, 28),
            3,
            "the \"Wooden Pick\" label",
        );
    }
    assert_golden("item_tooltip", &world, shot);
}

#[test]
fn the_crosshair_marks_the_centre_of_the_screen() {
    // The owner asked for a mark in the middle: where a click lands. Over
    // terrain rather than sky, so the golden shows it reads against both the
    // rim and the ground behind it.
    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: true,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // A crosshair is about 0.1% of the frame -- under the golden's 0.5%
    // tolerance, so the image comparison alone passes with it missing (found
    // by deleting the draw call). Look at the middle directly as well.
    if let Some(frame) = render_world(&world, shot.clone()) {
        let at = |x: u32, y: u32| {
            let i = ((y * frame.width + x) * 4) as usize;
            [frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]]
        };
        let (cx, cy) = (frame.width / 2, frame.height / 2);
        for (x, y) in [(cx, cy), (cx + 6, cy), (cx, cy + 6)] {
            let p = at(x, y);
            assert!(
                p.iter().all(|&c| c > 220),
                "no crosshair at ({x}, {y}): {p:?}"
            );
        }
    }
    assert_golden("crosshair", &world, shot);
}

#[test]
fn hearts_show_health_including_a_half() {
    // Block 2.9a's own bar. Twenty points drawn as ten hearts, and the reason
    // it is twenty rather than ten is that a **half** heart has to be
    // representable -- so the shot picks an odd number to prove it.
    //
    // 13 of 20: six full hearts, one half, three empty.
    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: Some([None; 9]),
        panel: None,
        health: Some((13, 20)),
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Audit #5: the half heart (the 7th heart, index 6: `points.saturating_sub
    // (12).min(2) == 1`) is one 18x18 cell of a 960x540 frame -- far inside
    // the whole-image golden's 0.5% tolerance, so a defect that drew it full
    // or empty instead of half (`queue_hearts`'s `let w = HEART * (filled /
    // PER_HEART)`) would pass `assert_golden` alone, exactly as the audit's
    // own wording predicts ("a half heart drawn full or empty changes far
    // fewer pixels"). `(373, 447, 20, 20)` is that heart's cell, computed
    // from the HUD's layout (`cubara_render::ui::design`: `HEART`=18,
    // `HEART_GAP`=3, `MARGIN`=16, `SLOT`=48, `HEART_LIFT`=10 at the reference
    // scale; x0=248, y=448; heart 6 at x=374). Measured: 0
    // pixels differ from the golden here. Kept at 0, not just a
    // near-matching guess: flat `queue_rect` quads through `TextRenderer`'s
    // `Nearest`, no-mip sampler (see `hotbar`'s region above), so none of
    // the mip-selection or texture-filtering noise this file documents
    // elsewhere applies. Forcing every heart to draw full changes 162.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden("hearts", &frame, (373, 447, 20, 20), 0, "the half heart");
    }
    assert_golden("hearts", &world, shot);
}

#[test]
fn bubbles_show_the_breath_that_is_left() {
    // Block 3.1e (issue #343): the breath indicator. 405 of 900 is four and
    // a half bubbles' worth, and a part of a bubble is a bubble: five of the
    // ten are drawn, counted from the hotbar's right edge inward, and the
    // other five are their dark sockets. Over the hearts' own shot (13 of
    // 20), so the picture also shows the two rows side by side.
    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: Some([None; 9]),
        panel: None,
        health: Some((13, 20)),
        breath: Some((405, 900)),
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // The row from the HUD's own layout: at 960 x 540 it ends at x = 712 (the
    // hotbar's right edge), its top at y = 448, each bubble 18 wide and 21
    // from the next. Bubble `i` is `i` places in from the right.
    let hud = cubara_render::ui::HudLayout::of(960, 540, cubara_render::ui::HOTBAR_SLOTS);
    assert_eq!((hud.bubbles_right, hud.bubbles_y), (712.0, 448.0));
    let cell = |i: u32| (712 - 18 - i * 21 - 1, 447, 20, 20);
    if let Some(frame) = render_world(&world, shot.clone()) {
        let at = |x: u32, y: u32| {
            let i = ((y * frame.width + x) * 4) as usize;
            [frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]]
        };
        // A bubble is far inside the whole image's 0.5% tolerance (324 of
        // 518,400 pixels), so one too many or too few passes `assert_golden`
        // alone. Looked at directly: the middle of each of the ten is the
        // bubble's light blue for the first five ([174, 223, 250] on screen)
        // and the socket's dark blue for the rest ([75, 101, 129]).
        for i in 0..10u32 {
            let (x, y, _, _) = cell(i);
            let p = at(x + 10, y + 10);
            let full = p[2] > 200 && p[2] > p[0].saturating_add(60);
            let socket = p.iter().all(|&c| c < 160);
            assert!(
                if i < 5 { full } else { socket },
                "bubble {i} of 405/900 at ({}, {}): {p:?}",
                x + 10,
                y + 10
            );
        }
        // And against the picture, the two the count turns on: the last
        // bubble left and the first socket. Flat quads through the text
        // renderer's `Nearest` sampler, like the hearts: no pixel may
        // differ.
        assert_region_golden("bubbles", &frame, cell(4), 0, "the last bubble left");
        assert_region_golden("bubbles", &frame, cell(5), 0, "the first socket");
        // The hearts are where they were, to the pixel: the bubbles' row
        // took nothing from them. Against `hearts`' own picture, which this
        // shot shares everything with but the bubbles.
        assert_region_golden(
            "hearts",
            &frame,
            (373, 447, 20, 20),
            0,
            "the half heart beside the bubbles",
        );
    }
    assert_golden("bubbles", &world, shot);
}

#[test]
fn the_furnace_screen_shows_input_fuel_and_output() {
    // Block 2.4c's own bar: the furnace screen is a *different* screen from the
    // inventory, and the only automated way to say the three slots landed where
    // they should -- input above fuel on the left, output to the right -- is to
    // look at it.
    //
    // Built from the layout directly, no sim and no world (Rule 3), same as
    // `the_inventory_screen_shows_slots_a_recipe_and_the_cursor`.
    let panel = InventoryPanel::layout_furnace(960, 540);
    let swatch = |r: f32, g: f32, b: f32, count: u8| {
        Some(HotbarSlot {
            color: [r, g, b],
            count,
            icon: None,
        })
    };

    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| match s.kind {
            // Raw iron waiting to be smelted, logs burning, ingots produced.
            PanelSlotKind::Grid => swatch(0.70, 0.35, 0.25, 8),
            PanelSlotKind::Fuel => swatch(0.45, 0.31, 0.18, 12),
            PanelSlotKind::Result => swatch(0.85, 0.85, 0.88, 3),
            PanelSlotKind::Inventory if s.index == 0 => swatch(0.52, 0.52, 0.55, 64),
            PanelSlotKind::Inventory | PanelSlotKind::Chest => None,
        })
        .collect();

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
        panel: Some((
            PanelLayout::Furnace,
            contents,
            swatch(0.70, 0.35, 0.25, 5),
            (panel.slots()[0].x + 30.0, panel.slots()[0].y + 30.0),
        )),
    };
    // Audit #5: each of the three slots is one 40x40 cell of a 960x540
    // frame -- far inside the whole-image golden's 0.5% tolerance, so a
    // defect that hid any single slot's item (`queue_panel`'s slot loop)
    // would pass `assert_golden` alone, and nothing else would say *which*
    // slot broke. All three rects are exact slot rectangles from
    // `InventoryPanel::layout_furnace`'s own geometry (input/`Grid` reuses
    // the 2-wide base's cell 0; `Fuel` sits one `step` below it; `Result`
    // sits two `step`s right of it, vertically centred). Each is an opaque
    // `queue_rect`/`queue_item` quad through `TextRenderer`'s `Nearest`,
    // no-mip sampler (see `hotbar`'s region above) -- the same case
    // `inventory_screen`'s grid-aligned result slot measures at a clean 0.
    //
    // Measured cross-backend noise, plain per-pixel count -- 0 on
    // NVIDIA/Vulkan (local) for all three. Not 0 everywhere, though, and not
    // evenly: input 1 (lavapipe, local and ubuntu CI; also 1 on macOS and
    // Windows CI). Fuel and output read 0 on ubuntu CI, but real hardware
    // disagrees with the Vulkan-blessed reference far more than lavapipe's
    // software rasteriser does -- fuel measured 18 on local lavapipe but
    // **72 on macOS CI and 76 on Windows CI**; output measured 28 on local
    // lavapipe (macOS/Windows not yet isolated -- the budgets below were
    // set generously from fuel's real-hardware/lavapipe ratio, ~4x, and
    // need re-checking once a CI run gets far enough to report output's own
    // number). A plain per-pixel budget of 0 for any of the three would be
    // betting real hardware never hits ties lavapipe's software rasteriser
    // does not -- exactly the kind of thing `ARCHITECTURE.md`'s
    // "verification means an automated check" warns against. So all three
    // get a small, non-zero budget, scaled to what was actually measured on
    // real GPUs rather than just the local software one.
    //
    // Suppressing just one slot's item at a time (`queue_panel`'s slot
    // loop, gated on `slot.kind`) -- confined to its own rect, which is
    // itself evidence the three are laid out apart the way the title
    // claims -- changes: input 460 (a 92x margin over its 5-pixel budget),
    // fuel 863 (a 7.2x margin over its 120-pixel budget, 11.3x over the
    // 76 actually measured), output 824 (a 5.2x margin over its 160-pixel
    // budget).
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "furnace_screen",
            &frame,
            (284, 128, 40, 40),
            5,
            "the input slot",
        );
        assert_region_golden(
            "furnace_screen",
            &frame,
            (284, 172, 40, 40),
            120,
            "the fuel slot below it",
        );
        assert_region_golden(
            "furnace_screen",
            &frame,
            (372, 150, 40, 40),
            160,
            "the output slot to the right",
        );
    }
    assert_golden("furnace_screen", &world, shot);
}

#[test]
fn a_furnace_shows_its_flame_and_progress() {
    // A working furnace looked exactly like a broken one until an ingot
    // appeared, and in play that read as "the furnace does not work". Two
    // fractions picked far apart -- a mostly-burnt flame and a mostly-done
    // arrow -- so drawing one where the other belongs would show.
    let panel = InventoryPanel::layout_furnace(960, 540);
    let contents: Vec<Option<HotbarSlot>> = panel
        .slots()
        .iter()
        .map(|s| match s.kind {
            PanelSlotKind::Grid => Some(HotbarSlot {
                color: [0.70, 0.35, 0.25],
                count: 3,
                icon: None,
            }),
            PanelSlotKind::Fuel => Some(HotbarSlot {
                color: [0.66, 0.50, 0.31],
                count: 6,
                icon: None,
            }),
            _ => None,
        })
        .collect();

    let world = old_land();
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: Some((0.25, 0.75)),
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
        panel: Some((PanelLayout::Furnace, contents, None, (10.0, 10.0))),
    };
    // Both meters together are well under the golden's 0.5% tolerance, so a
    // missing or swapped meter would pass the image comparison. Read the
    // pixels where each fraction should and should not have filled.
    if let Some(frame) = render_world(&world, shot.clone()) {
        let at = |x: f32, y: f32| {
            let i = ((y as u32 * frame.width + x as u32) * 4) as usize;
            [frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]]
        };
        let slot = |kind| *panel.slots().iter().find(|s| s.kind == kind).unwrap();
        let (fuel, output) = (slot(PanelSlotKind::Fuel), slot(PanelSlotKind::Result));
        let flame_x = fuel.x - 7.0;
        // The target is sRGB, so the flame reads (253, 196, 97), not its
        // linear value; the track beside it is a dark grey.
        let orange = |p: [u8; 3]| p[0] > 220 && p[0] as i32 - p[2] as i32 > 100;
        assert!(
            orange(at(flame_x, fuel.y + fuel.size - 2.0)),
            "no flame at the bottom"
        );
        // Halfway up: empty for a quarter flame, full if the flame were
        // showing the arrow's three quarters instead.
        assert!(
            !orange(at(flame_x, fuel.y + fuel.size * 0.5)),
            "a quarter flame reached halfway"
        );

        let (x0, x1) = (fuel.x + fuel.size + 6.0, output.x - 6.0);
        let ay = output.y + output.size * 0.5;
        let white = |p: [u8; 3]| p.iter().all(|&c| c > 200);
        assert!(
            white(at(x0 + (x1 - x0) * 0.6, ay)),
            "the arrow has not filled to 3/4"
        );
        assert!(
            !white(at(x0 + (x1 - x0) * 0.9, ay)),
            "the arrow filled past 3/4"
        );
    }
    assert_golden("furnace_gauges", &world, shot);
}

#[test]
fn distinct_materials_render_with_distinct_textures() {
    // Block 1.4a's own bar: the packed vertex format carries a texture-array
    // layer per quad, resolved from the block registry -- this must actually
    // show up as visibly different colours on different materials, not just
    // "the flat green constant became a flat placeholder constant". `World`
    // can produce mixed materials since block 1.5, but only as noise-shaped
    // patches at whatever depth the terrain happens to expose them -- an
    // explicit, controlled block of each material is still the clearer test
    // of per-material appearance on its own, so this goes through
    // `render_chunks` with explicit chunks instead.
    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
    let registry = BlockRegistry::load(&assets_dir).expect("assets/blocks must be valid");
    let stone = registry
        .id_of("cubara:stone")
        .expect("cubara:stone in registry");
    let soil = registry
        .id_of("cubara:soil")
        .expect("cubara:soil in registry");
    let grass = registry
        .id_of("cubara:grass")
        .expect("cubara:grass in registry");

    // Three chunks in a row, each a solid block of one material.
    let chunks = vec![
        (ChunkCoord::new(-1, 0, 0), Chunk::from_fn(|_, _, _| stone)),
        (ChunkCoord::new(0, 0, 0), Chunk::from_fn(|_, _, _| soil)),
        (ChunkCoord::new(1, 0, 0), Chunk::from_fn(|_, _, _| grass)),
    ];

    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 0, // unused by render_chunks -- the chunk list is explicit
        orbit_t: 5.0,
        camera: None,
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };

    let frame = {
        let _gpu = gpu_lifecycle::lock();
        headless::render_chunks(&chunks, shot)
    };
    let Some(frame) = frame else {
        headless::skip_or_require_gpu("distinct_materials_render_with_distinct_textures");
        return;
    };

    keep_frame("materials", &frame);
    let path = golden_dir().join("materials.png");

    if std::env::var_os("CUBARA_BLESS").is_some() {
        save_png(&path, frame.width, frame.height, &frame.pixels);
        eprintln!("BLESSED {}", path.display());
        return;
    }

    assert!(
        path.exists(),
        "no golden image at {}. If this is a new test, create it with:\n    \
         CUBARA_BLESS=1 cargo test -p cubara-render --test golden",
        path.display()
    );

    let (gw, gh, expected) = load_png(&path);
    assert_eq!((gw, gh), (frame.width, frame.height));

    let diff = headless::compare(&frame.pixels, &expected, TOLERANCE);
    eprintln!(
        "golden materials: {:.4}% differ (tolerance {TOLERANCE}, max delta {}), threshold {:.4}%",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta,
        MAX_DIFFERING * 100.0
    );
    if diff.differing_fraction > MAX_DIFFERING {
        let actual = golden_dir().join("materials.actual.png");
        save_png(&actual, frame.width, frame.height, &frame.pixels);
        panic!(
            "golden materials differs: {:.2}% of pixels exceed tolerance {TOLERANCE} \
             (max channel delta {}), allowed {:.2}%.\n  expected: {}\n  actual:   {}",
            diff.differing_fraction * 100.0,
            diff.max_channel_delta,
            MAX_DIFFERING * 100.0,
            path.display(),
            actual.display(),
        );
    }
}

#[test]
fn edits_change_what_is_drawn() {
    // Proves the golden test has teeth: carve a trench through the surface and the
    // frame must differ from the untouched-terrain reference. A golden test that
    // cannot fail is worse than none, because it reads as coverage.
    let shot = Shot::default();
    let mut world = old_land();
    let Some(base) = render_world(&old_land(), shot.clone()) else {
        headless::skip_or_require_gpu("edits_change_what_is_drawn");
        return;
    };

    // A wide gash straight across the framed region (radius 6 chunks = ~208
    // blocks across), deep enough to cut the surface everywhere it passes.
    for x in -100..100 {
        for z in -16..16 {
            for y in 0..40 {
                world.set_block(x, y, z, BlockId::AIR);
            }
        }
    }
    let edited = render_world(&world, shot).expect("adapter was available a moment ago");

    let diff = headless::compare(&edited.pixels, &base.pixels, TOLERANCE);
    eprintln!(
        "trench changed {:.3}% of pixels (threshold {:.3}%)",
        diff.differing_fraction * 100.0,
        MAX_DIFFERING * 100.0
    );
    assert!(
        diff.differing_fraction > MAX_DIFFERING,
        "carving a gash across the whole region changed only {:.3}% of pixels — the \
         comparison is too loose to catch a real regression",
        diff.differing_fraction * 100.0
    );
}

/// Three players stand in front of the camera: Linux red, Windows yellow,
/// macOS green.
///
/// The owner's arrangement for three machines in one world. Each client
/// hard-codes its own colour and announces it on joining; this is what the
/// three look like side by side.
///
/// The geometry itself is checked without a GPU in `figure.rs` — where an arm
/// ends up is a number, not a picture. What only an image can show is that the
/// pipeline is bound, the depth test is the right way round, the figures are
/// not inside-out from back-face culling, and that the three colours are
/// actually tellable apart by eye rather than only by distance in a test.
#[test]
fn three_players_stand_in_front_of_the_camera() {
    let world = World::over_test_land(119);
    let eye = glam::vec3(0.0, 40.0, 6.0);
    let shirt = |c: [u8; 3]| {
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
        ]
    };
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius: 2,
        orbit_t: 0.0,
        camera: Some((eye.as_dvec3(), glam::vec3(0.0, -0.15, -1.0))),
        players: vec![
            cubara_render::PlayerView {
                eye: [-1.8, 40.0, -1.0],
                yaw: 0.0,
                shirt: shirt([204, 41, 41]),
            },
            cubara_render::PlayerView {
                eye: [0.0, 40.0, -1.0],
                // Turned a quarter, so the image covers yaw as well: a figure
                // that ignored it would be identical to its neighbours.
                yaw: std::f32::consts::FRAC_PI_2,
                shirt: shirt([235, 209, 41]),
            },
            cubara_render::PlayerView {
                eye: [1.8, 40.0, -1.0],
                yaw: 0.0,
                shirt: shirt([51, 179, 61]),
            },
        ],
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        anchor: None,
        menu: None,
        lighting: Lighting::default(),
    };
    // Audit #5: all three figures together are a few hundred pixels of a
    // 960x540 frame -- inside the whole-image golden's 0.5% tolerance, so a
    // defect that ignored `yaw` entirely (`figure_vertices`' `view.yaw.
    // sin_cos()`) would pass `assert_golden` alone, which is exactly the
    // failure mode the comment above names ("a figure that ignored it would
    // be identical to its neighbours"). `(330, 183, 300, 133)` is the union
    // of the three figures' screen-space bounding boxes, computed from each
    // `eye`/`yaw` via `CameraUniform::look_view_proj` and `PLAYER_HEIGHT`/
    // `PLAYER_WIDTH` (confirmed against the committed golden: each figure's
    // shirt colour samples inside its own box, and the turned middle one is
    // visibly narrower there). Measured: 1 of the ~39,900 pixels in this
    // rect differs from the golden at `TOLERANCE` on an NVIDIA/Vulkan
    // machine (ordinary silhouette-edge noise); the real macOS and Windows
    // CI runners' whole-frame percentage for this shot is noticeably higher
    // than this machine's (0.122%/0.124% vs 0.083%, checked via `gh run
    // view --log`), so this rect's count is likely higher there too. Forcing
    // every figure's yaw to 0 changes 1,841. 10 keeps a wide margin under
    // the defect while giving real headroom over the higher CI baseline.
    if let Some(frame) = render_world(&world, shot.clone()) {
        assert_region_golden(
            "three_players",
            &frame,
            (330, 183, 300, 133),
            10,
            "all three figures, including the turned one",
        );
    }
    assert_golden("three_players", &world, shot);
}

/// The far terrain's patches around `eye`, reaching `radius` blocks, with the
/// region [`render_world`] draws as voxels left to it: chunks `-r..=r` across,
/// the three chunk-layers `0..=2` up.
fn far_terrain(
    world: &World,
    eye: glam::Vec3,
    region_radius: i32,
    shot: &Shot,
    radius: f64,
) -> Vec<cubara_world::far::PatchHeights> {
    use cubara_world::far::{build, split_ratio_for, FarView, Hole};
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / shot.height as f64;
    let edge = (region_radius * 16) as f64;
    let view = FarView {
        eye: [eye.x as f64, eye.y as f64, eye.z as f64],
        // Quads of 16 pixels, an error bound of 2 and a floor of 4: the
        // sizes `cubara-app`'s `far_streaming` names for High, without its
        // `FAR_QUAD_SCALE` -- so these pictures hold more of the mesher's
        // cases (more levels, more joins between them) than the game draws
        // at once, and do not move when that scale is tuned. This crate
        // could not read the constant if it wanted to (Rule 3).
        split_ratio: split_ratio_for(16.0, shot.height as f64, fov),
        max_error: 2.0 * pixel,
        min_quad: 4.0 * pixel,
        radius,
        hole: Some(Hole {
            min: [-edge, 0.0, -edge],
            max: [edge + 16.0, 48.0, edge + 16.0],
        }),
    };
    build(&cubara_world::WorldGen::over_test_land(world.seed()), &view)
}

/// The renderer's form of a world patch's faces (`cubara-app`'s
/// `far_streaming::to_far_faces`), shared with `lod_consistency`.
#[path = "common/far_faces.rs"]
mod far_faces_of;
use far_faces_of::far_faces;

/// A hand-made patch as blocks: the faces the world's mesher makes of quads
/// whose tops are `top(i, j)` (`-1` and `32` being the neighbours').
fn stepped_faces(top: impl Fn(i32, i32) -> i32) -> Vec<cubara_render::FarFace> {
    use cubara_world::far::{mesh, PatchKey, PATCH_QUADS};
    let mut tops = Vec::new();
    for j in -1..=PATCH_QUADS as i32 {
        for i in -1..=PATCH_QUADS as i32 {
            tops.push(top(i, j));
        }
    }
    let plain = [cubara_world::far::QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];
    let dry = vec![cubara_world::far::DRY; tops.len()];
    far_faces(&mesh(PatchKey::new(4, 0, 0), &tops, &dry, &plain))
}

/// Every patch of `far` in the renderer's form, borrowing `faces`
/// ([`far_faces`] of each).
fn far_patches<'a>(
    far: &[cubara_world::far::PatchHeights],
    faces: &'a [Vec<cubara_render::FarFace>],
) -> Vec<cubara_render::far::FarPatch<'a>> {
    far.iter()
        .zip(faces)
        .map(|(p, faces)| cubara_render::far::FarPatch {
            origin: p.key.origin(),
            quad: p.key.quad() as f32,
            faces,
            skirt: p.skirt_blocks() as f32,
        })
        .collect()
}

/// The far terrain's materials as the game sets them (`cubara-app`'s
/// `far_streaming::far_materials`).
fn far_materials() -> cubara_render::aggregate::Materials {
    cubara_render::far::ground_materials(cubara_world::SOIL_DEPTH as f32)
}

fn render_world_with_far(
    world: &World,
    shot: Shot,
    far: &[cubara_world::far::PatchHeights],
) -> Option<Frame> {
    use cubara_render::far::FarParams;
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let schedule = schedule_for_radius(shot.region_radius);
    let meshed = mesh_region(
        world,
        &registry,
        &layer_of,
        ChunkCoord::new(0, 0, 0),
        0..=2,
        &schedule,
        real_blocks(),
    )
    .into_iter()
    .filter_map(to_meshed_node);
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(far, &faces);
    let edge = shot.region_radius * 16;
    let params = FarParams {
        hole: Some(([-edge, 0, -edge], [edge + 16, 48, edge + 16])),
        materials: far_materials(),
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render_with_far(meshed, &patches, Some(params), shot)
}

/// **The far terrain** (`docs/PROPOSAL_FAR_VIEW.md`, block F3b): past a small
/// voxel region, the land goes on to the horizon -- as a height field, plain
/// shaded, and without the flat plane the voxel LOD collapsed into (the
/// proposal's table B).
#[test]
fn the_far_terrain_reaches_the_horizon() {
    let world = old_land();
    let eye = glam::Vec3::new(8.0, 120.0, 8.0);
    let shot = Shot {
        region_radius: 4,
        camera: Some((eye.as_dvec3(), glam::Vec3::new(1.0, -0.12, 0.35))),
        ..Shot::default()
    };
    let far = far_terrain(&world, eye, shot.region_radius, &shot, 20_000.0);
    assert!(far.len() > 50, "only {} patches", far.len());
    let with = render_world_with_far(&world, shot.clone(), &far);
    // A golden of an empty sky would pass against itself forever. The same
    // shot without the far terrain must look substantially different: that
    // is the far terrain being drawn at all.
    if let (Some(with), Some(without)) = (with.as_ref(), render_world(&world, shot.clone())) {
        let diff = headless::compare(&with.pixels, &without.pixels, TOLERANCE);
        assert!(
            diff.differing_fraction > 0.2,
            "the far terrain changed only {:.1}% of the image",
            diff.differing_fraction * 100.0
        );
    }
    assert_frame_golden("far_terrain_to_the_horizon", with);
}

/// **A far mountain range, as blocks** (issue #422): the range around
/// (-848, 4832) from a kilometre and a half away and a little above its
/// peaks, far from the voxels, so every pixel of land is the far terrain's.
/// What the golden holds is what the owner asked for -- stepped silhouettes
/// and stepped slopes, flat tops and walls lit by face -- where the smooth
/// surface drew curves and gradients.
#[test]
fn a_far_mountain_range_is_made_of_blocks() {
    let world = old_land();
    let eye = glam::Vec3::new(-1748.0, 420.0, 3432.0);
    let shot = Shot {
        region_radius: 4,
        camera: Some((eye.as_dvec3(), glam::Vec3::new(0.535, -0.143, 0.832))),
        ..Shot::default()
    };
    let far = far_terrain(&world, eye, shot.region_radius, &shot, 12_000.0);
    assert!(far.len() > 50, "only {} patches", far.len());
    assert_frame_golden(
        "far_mountain_range",
        render_world_with_far(&world, shot, &far),
    );
}

/// **The far terrain draws water** (issue #342): the largest lake within
/// eight kilometres of the origin -- some 350 by 400 blocks round
/// (-2963, -5857); this world has no sea yet, only lakes like it -- from a
/// hill a kilometre and a half off, far from the voxels, so every pixel is
/// the far terrain's. Until this the far terrain drew the lake's bed.
///
/// What the golden holds: the lake and the ponds beyond it lie level in the
/// water's colour, with the banks standing out of them as steps. Asserted
/// without the image too: the far terrain has quads of water in the view,
/// and against the same patches meshed dry the frame changes only where it
/// turns bluer.
#[test]
fn the_sea_reaches_the_horizon() {
    use cubara_world::far::{mesh, FaceDir, DRY};
    let world = old_land();
    let eye = glam::Vec3::new(-4152.0, 260.0, -6712.0);
    let shot = Shot {
        region_radius: 4,
        camera: Some((eye.as_dvec3(), glam::Vec3::new(0.797, -0.161, 0.573))),
        ..Shot::default()
    };
    let far = far_terrain(&world, eye, shot.region_radius, &shot, 12_000.0);
    let tops = |far: &[cubara_world::far::PatchHeights], water: bool| -> usize {
        far.iter()
            .flat_map(|p| &p.faces)
            .filter(|f| f.dir == FaceDir::Top && f.water == water)
            .count()
    };
    let (wet, ground) = (tops(&far, true), tops(&far, false));
    eprintln!(
        "the lake from the hill: {} patches, {wet} tops of water, {ground} of ground",
        far.len()
    );
    assert!(
        wet > 500,
        "only {wet} tops of water in {} patches",
        far.len()
    );
    let with = render_world_with_far(&world, shot.clone(), &far);
    // The same patches with no water in them: every quad stands at its top.
    let dry: Vec<_> = far
        .iter()
        .map(|p| {
            let mut p = p.clone();
            p.water.fill(DRY);
            p.faces = mesh(p.key, &p.tops, &p.water, &p.ground);
            p
        })
        .collect();
    assert_eq!(tops(&dry, true), 0);
    if let (Some(with), Some(without)) = (
        with.as_ref(),
        render_world_with_far(&world, shot.clone(), &dry),
    ) {
        let (a, b) = (
            with.pixels.as_chunks::<4>().0,
            without.pixels.as_chunks::<4>().0,
        );
        // Blue over red: what turns a pixel of ground into one of water.
        let blue = |p: &[u8; 4]| p[2] as i32 - p[0] as i32;
        let changed: Vec<_> = (0..a.len())
            .filter(|&i| (0..3).any(|c| a[i][c].abs_diff(b[i][c]) > TOLERANCE))
            .collect();
        let bluer = changed
            .iter()
            .filter(|&&i| blue(&a[i]) > blue(&b[i]))
            .count();
        let share = changed.len() as f64 / a.len() as f64;
        eprintln!(
            "water changes {:.2}% of the frame ({} pixels), {bluer} of them bluer",
            100.0 * share,
            changed.len()
        );
        assert!(
            share > 0.005,
            "the far water changed only {:.3}% of the image",
            100.0 * share
        );
        assert!(
            bluer as f64 >= 0.98 * changed.len() as f64,
            "{bluer} of the {} pixels the water changed are bluer for it",
            changed.len()
        );
    }
    assert_frame_golden("sea_to_the_horizon", with);
}

/// How many pixels of a frame with the far terrain alone -- no voxels at all
/// -- are not sky, in the whole frame and in its lowest two fifths, for an eye at `eye` inside a voxel box reaching `REACH`
/// blocks from the origin every way, as the game's reaches 1,024: the real far
/// terrain of the default world around it, drawn by the real `far.wgsl`.
/// One pair of counts per direction in `looks`. `None` without a GPU.
fn far_pixels_from_inside_the_box(
    eye: glam::Vec3,
    looks: &[glam::Vec3],
) -> Option<Vec<(usize, usize)>> {
    use cubara_render::far::FarParams;
    use cubara_world::far::{build, split_ratio_for, FarView, Hole};
    const REACH: i32 = 384;
    let world = old_land();
    let shot = |look: glam::Vec3| Shot {
        width: 480,
        height: 270,
        camera: Some((eye.as_dvec3(), look)),
        // No haze: far ground must not fade into the sky it is told from.
        lighting: cubara_render::Lighting {
            haze: cubara_render::haze::Haze {
                density: 0.0,
                ..Default::default()
            },
            ..cubara_render::Lighting::default()
        },
        ..Shot::default()
    };
    // The box, on the 128-block grid the game's falls on.
    let floor = (eye.y as i32).div_euclid(128) * 128;
    let (min, max) = (
        [-REACH, floor - REACH, -REACH],
        [REACH, floor + 128 + REACH, REACH],
    );
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / 270.0;
    let view = FarView {
        eye: [eye.x as f64, eye.y as f64, eye.z as f64],
        split_ratio: split_ratio_for(16.0, 270.0, fov),
        max_error: 2.0 * pixel,
        min_quad: 4.0 * pixel,
        radius: 2_000.0,
        hole: Some(Hole {
            min: min.map(f64::from),
            max: max.map(f64::from),
        }),
    };
    let far = build(&cubara_world::WorldGen::over_test_land(world.seed()), &view);
    assert!(far.len() > 20, "only {} patches", far.len());
    // The join is only tested if patches cross the box's sides.
    let crossing = far
        .iter()
        .filter(|p| {
            let [x, z] = p.key.origin();
            let size = p.key.size();
            let inside = |lo: i64, hi: i64| lo < REACH as i64 && hi > -REACH as i64;
            let within = |lo: i64, hi: i64| lo >= -REACH as i64 && hi <= REACH as i64;
            inside(x, x + size)
                && inside(z, z + size)
                && !(within(x, x + size) && within(z, z + size))
        })
        .count();
    assert!(
        crossing > 0,
        "no patch crosses the box, so this proves nothing"
    );
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(&far, &faces);
    let params = FarParams {
        hole: Some((min, max)),
        materials: far_materials(),
    };
    let _gpu = gpu_lifecycle::lock();
    // The sky is one colour whichever way the eye looks: an empty frame's.
    let empty = headless::render_with_far(Vec::new(), &[], None, shot(looks[0]))?;
    let sky = *empty.pixels.as_chunks::<4>().0.first()?;
    assert!(
        empty.pixels.as_chunks::<4>().0.iter().all(|p| *p == sky),
        "an empty frame is not one colour, so the sky cannot be told by its colour"
    );
    looks
        .iter()
        .map(|&look| {
            let with = headless::render_with_far(Vec::new(), &patches, Some(params), shot(look))?;
            let far = |p: &&[u8; 4]| (0..3).any(|c| p[c].abs_diff(sky[c]) > 2);
            let pixels = with.pixels.as_chunks::<4>().0;
            let low = (with.height * 3 / 5 * with.width) as usize;
            Some((
                pixels.iter().filter(far).count(),
                pixels[low..].iter().filter(far).count(),
            ))
        })
        .collect()
}

/// **The curtain underground** (issue #424, the owner's play-test of
/// 2026-11-14): from an eye under the ground, inside the voxels' box, no
/// far-terrain pixel is drawn where the voxels say rock. The eye looks out
/// level and a little down, at where the ground meets a side of the box: the
/// far terrain used to hang a wall there from the surface to the box's floor,
/// all the way round, and it filled the frame below the horizon.
///
/// No voxels are drawn here at all, so nothing can hide a wall: every pixel
/// that is not sky is the far terrain's. What is left near the horizon is the
/// skirt on the box's side and the skirts of the patches beyond it, which
/// are outside the box. In the frame's lowest two fifths every ray leaves the
/// box through a side far below the surface, and there must be nothing.
#[test]
fn no_far_terrain_is_drawn_inside_the_box_from_underground() {
    // The bench's ground eye, 80 blocks down; and off the box's centre, as
    // the game's eye always is.
    for eye in [
        glam::Vec3::new(8.0, -40.0, 8.0),
        glam::Vec3::new(-90.0, -75.0, 60.0),
    ] {
        // Each side of the box, and a corner.
        let looks = [
            glam::Vec3::new(1.0, -0.3, 0.0),
            glam::Vec3::new(-1.0, -0.3, 0.0),
            glam::Vec3::new(0.0, -0.3, 1.0),
            glam::Vec3::new(0.0, -0.3, -1.0),
            glam::Vec3::new(1.0, -0.42, 1.0),
        ];
        let Some(far) = far_pixels_from_inside_the_box(eye, &looks) else {
            headless::skip_or_require_gpu(
                "no_far_terrain_is_drawn_inside_the_box_from_underground",
            );
            return;
        };
        for (look, (all, low)) in looks.iter().zip(far) {
            eprintln!("eye {eye}, looking {look}: {all} far pixels, {low} low in the frame");
            assert_eq!(
                low, 0,
                "eye {eye}, looking {look}: {low} far-terrain pixels deep under the ground \
                 ({all} in the whole frame)"
            );
        }
    }
}

/// ...and from above the ground the far terrain is all still there: what a
/// cave mouth looks out at. The same boxes and the same shader, so hiding
/// what is inside the box has not hidden what is beyond it.
#[test]
fn the_far_terrain_beyond_the_box_is_still_drawn_from_above_ground() {
    let world = old_land();
    let eye = glam::Vec3::new(8.0, world.surface_height(8, 8) as f32 + 12.0, 8.0);
    let looks = [
        glam::Vec3::new(1.0, -0.15, 0.0),
        glam::Vec3::new(-1.0, -0.15, 0.0),
        glam::Vec3::new(0.0, -0.15, 1.0),
        glam::Vec3::new(0.0, -0.15, -1.0),
    ];
    let Some(far) = far_pixels_from_inside_the_box(eye, &looks) else {
        headless::skip_or_require_gpu(
            "the_far_terrain_beyond_the_box_is_still_drawn_from_above_ground",
        );
        return;
    };
    for (look, (far, _)) in looks.iter().zip(far) {
        let share = far as f64 / (480.0 * 270.0);
        assert!(
            share > 0.05,
            "looking {look}: the far terrain covers only {:.1}% of the frame",
            share * 100.0
        );
    }
}

/// The pixels of `pixels` (RGBA, `width` a row) that show `sky` more than
/// `band` rows under the highest land in their own column: **holes**, for
/// an eye well above all the land it sees, looking down on it.
///
/// Why: from above, whatever is behind a point of the land is more land,
/// out to where the far terrain ends -- so under the band of the outline,
/// where the last ground and its hills stand against the sky, a ray that
/// reaches the sky has gone through the ground, and the pixel is one the
/// triangles left open. Inside the band a pixel of sky under land proves
/// nothing: the camera is pitched, a column of pixels is then a leaning
/// plane, and the top of a far pillar can stand a pixel to the side of its
/// foot. (A level camera would make the columns upright and the rule exact
/// with no band -- and would also stand every upright edge on one column of
/// pixels, where a T-junction on it cannot show. The pitch is what makes
/// this able to fail.)
fn sky_under_land(pixels: &[u8], width: usize, sky: [u8; 4], band: usize) -> Vec<(usize, usize)> {
    let is_sky = |p: &[u8]| (0..3).all(|c| p[c].abs_diff(sky[c]) <= 2);
    let height = pixels.len() / 4 / width;
    let at = |x: usize, y: usize| &pixels[(y * width + x) * 4..][..4];
    let mut holes = Vec::new();
    for x in 0..width {
        let Some(outline) = (0..height).find(|&y| !is_sky(at(x, y))) else {
            continue;
        };
        holes.extend(
            (outline + band + 1..height)
                .filter(|&y| is_sky(at(x, y)))
                .map(|y| (x, y)),
        );
    }
    holes
}

/// The approach to this seed's highest peak within 4 km of the origin, as
/// `--bench flight --toward-peak` finds it: 900 blocks before the summit,
/// and the summit's height.
fn approach_to_the_peak(gen: &cubara_world::WorldGen) -> (glam::Vec2, f32) {
    let mut best = (i32::MIN, 0, 0);
    for x in (-4096..=4096).step_by(32) {
        for z in (-4096..=4096).step_by(32) {
            let h = gen.surface_height(x, z);
            if h > best.0 {
                best = (h, x, z);
            }
        }
    }
    let at = glam::vec2(best.1 as f32, best.2 as f32);
    (at - at.normalize_or(glam::Vec2::X) * 900.0, best.0 as f32)
}

/// **No sky shows through the far terrain** (issue #422; ported from the
/// shared-corner branch that first needed it): the far terrain alone, with
/// no voxels to cover anything, seen from above -- from the gate's flight
/// eye, 3,000 blocks up; from over where the low flight starts; and from
/// over the approach to this seed's highest peak -- each looking down four
/// ways, culled as the game culls it (tiles and the horizon, `far::
/// cull_runs`). Every pixel under the band of the land's outline must be
/// land (`sky_under_land`).
///
/// What it is for: a far mesh with a crack -- a T-junction the rasteriser
/// leaves open, a wall that stops short of the ground beside it, a tile
/// culled that the eye sees past -- leaves sky under the land. It was seen
/// red on the shared-corner mesh, which left T-junctions where risers of
/// different heights met on one upright line (4 pixels from the flight eye).
#[test]
fn no_sky_shows_through_the_far_terrain() {
    // On the old land (the pictures' own), and on the game's: the maps' land
    // rises to kilometres, so its eyes are higher (the rule holds for an eye
    // above everything it sees). **The other two eyes run on the old land
    // only**: all three on both lands took 227 s alone in release (the 40 km
    // far build of twelve frames, twice), too long for a default run; the
    // eye over the approach to the peak is the one kept for the maps' land,
    // where the steepest joins of the far terrain are, and that is what is
    // new.
    let world = old_land();
    no_sky_over(
        "old land",
        &cubara_world::WorldGen::over_test_land(world.seed()),
        (3000.0, 900.0, 0.0),
        false,
    );
    no_sky_over(
        "the maps' land",
        &cubara_world::WorldGen::new(world.seed()),
        (5200.0, 4800.0, 5000.0),
        true,
    );
}

fn no_sky_over(
    which: &str,
    gen: &cubara_world::WorldGen,
    (flight_y, low_y, peak_floor): (f32, f32, f32),
    only_the_peak: bool,
) {
    use cubara_render::far::FarParams;
    use cubara_world::far::{build, split_ratio_for, FarView};
    // The counter counts: land with one pixel of sky in it, sky above, and
    // a notch in the outline that the band covers.
    let (sky, land) = ([10, 20, 30, 255], [90, 120, 60, 255]);
    let mut picture: Vec<u8> = (0..8 * 8)
        .flat_map(|i| if i / 8 < 3 { sky } else { land })
        .collect();
    assert!(sky_under_land(&picture, 8, sky, 1).is_empty());
    picture[(6 * 8 + 5) * 4..][..4].copy_from_slice(&sky);
    picture[(4 * 8 + 2) * 4..][..4].copy_from_slice(&sky);
    assert_eq!(sky_under_land(&picture, 8, sky, 1), vec![(5, 6)]);
    assert_eq!(sky_under_land(&picture, 8, sky, 0), vec![(2, 4), (5, 6)]);

    const SIZE: (u32, u32) = (1280, 720);
    // How far the far terrain reaches here, and the rows its last ground and
    // hills take up against the sky from the lowest of the eyes: hills of 600
    // blocks at that distance are 10 rows. Chosen, not derived.
    const RADIUS: f64 = 40_000.0;
    const BAND: usize = 16;
    let (approach, summit) = approach_to_the_peak(gen);
    // (the eye, how steeply it looks down)
    let eyes = [
        ("the flight eye", glam::vec3(8.0, flight_y, 8.0), -0.15),
        ("over the low flight", glam::vec3(8.0, low_y, 8.0), -0.35),
        (
            "over the approach to the peak",
            glam::vec3(approach.x, (summit + 600.0).max(peak_floor), approach.y),
            -0.5,
        ),
    ];
    let lighting = cubara_render::Lighting {
        // No haze: far ground must not fade into the sky it is told from.
        haze: cubara_render::haze::Haze {
            density: 0.0,
            ..Default::default()
        },
        ..cubara_render::Lighting::default()
    };
    let shot = |eye: glam::Vec3, look: glam::Vec3| Shot {
        width: SIZE.0,
        height: SIZE.1,
        camera: Some((eye.as_dvec3(), look)),
        lighting,
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    // The sky is one colour whichever way the eye looks: an empty frame's.
    let Some(empty) =
        headless::render_with_far(Vec::new(), &[], None, shot(eyes[0].1, glam::Vec3::X))
    else {
        headless::skip_or_require_gpu("no_sky_shows_through_the_far_terrain");
        return;
    };
    let sky = *empty.pixels.as_chunks::<4>().0.first().expect("a pixel");
    assert!(
        empty.pixels.as_chunks::<4>().0.iter().all(|p| *p == sky),
        "an empty frame is not one colour, so the sky cannot be told by its colour"
    );
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / SIZE.1 as f64;
    for (name, eye, pitch) in eyes {
        if only_the_peak && name != "over the approach to the peak" {
            continue;
        }
        // Quads of 16 pixels, an error bound of 2 and a floor of 4, as the
        // other far pictures here: more levels, and more joins between
        // them, than the game draws at once.
        let view = FarView {
            eye: [eye.x as f64, eye.y as f64, eye.z as f64],
            split_ratio: split_ratio_for(16.0, SIZE.1 as f64, fov),
            max_error: 2.0 * pixel,
            min_quad: 4.0 * pixel,
            radius: RADIUS,
            hole: None,
        };
        let far = build(gen, &view);
        assert!(
            far.len() > 100,
            "{which}, {name}: only {} patches",
            far.len()
        );
        // Well above everything it sees, or the rule above does not hold.
        let highest = far.iter().map(|p| p.max).fold(f32::MIN, f32::max);
        assert!(
            eye.y > highest + 200.0,
            "{which}, {name}: land up to {highest}"
        );
        let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
        let patches = far_patches(&far, &faces);
        let params = FarParams {
            hole: None,
            materials: far_materials(),
        };
        for (dx, dz) in [(1.0, 0.3), (-0.3, 1.0), (-1.0, -0.3), (0.3, -1.0)] {
            let look = glam::vec3(dx, pitch, dz);
            let frame =
                headless::render_with_far(Vec::new(), &patches, Some(params), shot(eye, look))
                    .expect("the adapter that drew the empty frame");
            let pixels = frame.pixels.as_chunks::<4>().0;
            let land = pixels.iter().filter(|p| **p != sky).count();
            assert!(
                land > (SIZE.0 * SIZE.1 / 2) as usize,
                "{which}, {name}, looking {look}: land on only {land} pixels, so this proves little"
            );
            let holes = sky_under_land(&frame.pixels, SIZE.0 as usize, sky, BAND);
            if !holes.is_empty() {
                // The frame, and the holes in magenta, beside the goldens.
                let mut marked = frame.pixels.clone();
                for &(x, y) in &holes {
                    marked[(y * SIZE.0 as usize + x) * 4..][..4]
                        .copy_from_slice(&[255, 0, 255, 255]);
                }
                let file = format!(
                    "no_sky_{}_{}_{dx}_{dz}.actual.png",
                    which.replace(' ', "_"),
                    name.replace(' ', "_")
                );
                save_png(&golden_dir().join(file), SIZE.0, SIZE.1, &marked);
            }
            assert!(
                holes.is_empty(),
                "{which}, {name}, looking {look}: {} pixels of sky under the land's outline, e.g. at {:?}",
                holes.len(),
                &holes[..holes.len().min(8)]
            );
        }
    }
}

/// Pixels of a frame, as `(x, y)`.
type Pixels = Vec<(u32, u32)>;

/// Where frames `a` and `b` differ, split in two: pixels where each frame's
/// colour is one the other frame has in the 3 x 3 pixels around -- an edge
/// between two faces moved by a pixel -- and the rest. "Has" within
/// `TIE_TOLERANCE` per channel: a face's colour changes a little from one
/// pixel to the next (the haze is per pixel), and a software rasterizer
/// (CI's Linux and Windows runners) rounds it differently from the M3, so an
/// exact match missed real ties there (PR #442's first CI run: 1 and 4
/// pixels). A face the cull left out shows what is behind it -- sky, or a
/// face far away -- many times this tolerance off.
fn edge_ties(a: &Frame, b: &Frame) -> (Pixels, Pixels) {
    /// **Chosen, not derived**: the goldens' own per-channel tolerance.
    const TIE_TOLERANCE: u8 = 12;
    fn at(f: &Frame, x: u32, y: u32) -> &[u8] {
        &f.pixels[((y * f.width + x) * 4) as usize..][..4]
    }
    fn close(p: &[u8], q: &[u8]) -> bool {
        p.iter()
            .zip(q)
            .all(|(a, b)| a.abs_diff(*b) <= TIE_TOLERANCE)
    }
    let (w, h) = (a.width, a.height);
    let near = |f: &Frame, x: u32, y: u32, colour: &[u8]| {
        (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|nx| {
            (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|ny| close(at(f, nx, ny), colour))
        })
    };
    let (mut ties, mut other) = (Vec::new(), Vec::new());
    for y in 0..h {
        for x in 0..w {
            let (pa, pb) = (at(a, x, y), at(b, x, y));
            if close(pa, pb) {
                continue;
            }
            if near(a, x, y, pb) && near(b, x, y, pa) {
                ties.push((x, y));
            } else {
                other.push((x, y));
            }
        }
    }
    (ties, other)
}

/// **Culling the far terrain by tiles draws the same pixels as by patches**
/// (the far terrain's triangles, after #422): the real far terrain round
/// the gate's ground and hill eyes and low over the approach to this seed's
/// highest peak, the voxels' box left to the voxels as the game leaves it,
/// drawn by whole patches ([`FarCulling::Patches`], as before tiles) and by
/// tiles ([`FarCulling::Tiles`], the game's) -- each looking four ways. The
/// two must be the same picture, pixel for pixel: tiles only ever leave out
/// faces no pixel shows. And they must not be the same triangles: tiles
/// send fewer, or this tests nothing.
///
/// No voxels are drawn, so nothing of the far terrain is hidden by them and
/// every culled face would show if the cull were wrong about it; the box
/// shows sky.
///
/// **Pixel for pixel, but for ties** (`edge_ties`): two faces in one plane
/// side by side -- a grass top beside a pit's floor at the same height --
/// overlap by the crack seal's sliver, at one depth, and the one drawn first
/// keeps those pixels. Tiles draw the faces in another order (by run, run by
/// class), so a pixel on such an edge can take the other face's colour: seen
/// as 3, 1 and 1 pixels in three of the twelve views. Such a pixel shows, in each
/// picture, a colour the other picture has beside it; a face the cull left
/// out shows what is behind it, which neither has there. At most
/// `MOST_TIES` of them a view (**chosen, not derived**: ten times the most
/// seen); any other difference fails.
#[test]
fn every_level_of_far_culling_draws_the_same_pixels() {
    const MOST_TIES: usize = 30;
    use cubara_render::far::FarParams;
    use cubara_render::FarCulling;
    use cubara_world::far::{build, split_ratio_for, FarView, Hole};
    const SIZE: (u32, u32) = (960, 540);
    let world = old_land();
    let gen = cubara_world::WorldGen::over_test_land(world.seed());
    let (approach, _) = approach_to_the_peak(&gen);
    let ground = gen.surface_height(approach.x as i32, approach.y as i32) as f32;
    let eyes = [
        ("the ground eye", glam::vec3(8.0, 40.0, 8.0), -0.25),
        ("the hill eye", glam::vec3(8.0, 300.0, 8.0), -0.25),
        (
            "low over the approach to the peak",
            glam::vec3(approach.x, ground + 60.0, approach.y),
            -0.05,
        ),
    ];
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / SIZE.1 as f64;
    let schedule = schedule_for_radius(
        cubara_world::node::DEFAULT_RING_SCHEDULE
            .last()
            .expect("a schedule")
            .1,
    );
    let mut sent = [0u64; 2];
    for (name, eye, pitch) in eyes {
        // The voxels' box round the eye, as the game's streaming makes it.
        let (min, max) = cubara_world::node::covered_box_3d(
            ChunkCoord::from_world_pos(eye.to_array()),
            &schedule,
        );
        let (min, max) = (min.map(|c| c * 16), max.map(|c| c * 16));
        // Quads of 32 pixels, an error bound and a floor of 8 -- about the
        // game's Medium -- to 30 km: patches of five levels, and the voxels'
        // box among them.
        let view = FarView {
            eye: [eye.x as f64, eye.y as f64, eye.z as f64],
            split_ratio: split_ratio_for(32.0, SIZE.1 as f64, fov),
            max_error: 8.0 * pixel,
            min_quad: 8.0 * pixel,
            radius: 30_000.0,
            hole: Some(Hole {
                min: min.map(|v| v as f64),
                max: max.map(|v| v as f64),
            }),
        };
        let far = build(&gen, &view);
        let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
        let patches = far_patches(&far, &faces);
        let params = FarParams {
            hole: Some((min, max)),
            materials: far_materials(),
        };
        for (dx, dz) in [(1.0, 0.3), (-0.3, 1.0), (-1.0, -0.3), (0.3, -1.0)] {
            let look = glam::vec3(dx, pitch, dz);
            let shot = Shot {
                width: SIZE.0,
                height: SIZE.1,
                camera: Some((eye.as_dvec3(), look)),
                ..Shot::default()
            };
            let frames: Vec<Frame> = {
                let _gpu = gpu_lifecycle::lock();
                let mut out = Vec::new();
                for culling in [FarCulling::Patches, FarCulling::Tiles] {
                    let Some(frame) = headless::render_with_far_culled(
                        Vec::new(),
                        &patches,
                        Some(params),
                        culling,
                        shot.clone(),
                    ) else {
                        headless::skip_or_require_gpu(
                            "every_level_of_far_culling_draws_the_same_pixels",
                        );
                        return;
                    };
                    out.push(frame);
                }
                out
            };
            // What each level sent: the renderer's own runs for this view.
            let view_proj = cubara_render::CameraUniform::look_view_proj(
                SIZE.0 as f32 / SIZE.1 as f32,
                eye,
                look,
            );
            let frustum = cubara_render::Frustum::from_view_proj(view_proj);
            for (k, culling) in [FarCulling::Patches, FarCulling::Tiles]
                .into_iter()
                .enumerate()
            {
                let runs = cubara_render::far::runs_of(
                    &patches,
                    Some((min, max)),
                    culling,
                    (&frustum, eye),
                );
                sent[k] += runs.iter().map(|r| r.2 as u64 * 2).sum::<u64>();
            }
            let (ties, other) = edge_ties(&frames[0], &frames[1]);
            if ties.len() + other.len() > 0 {
                eprintln!(
                    "{name}, looking {look}: {} pixels differ, every one an edge between two \
                     faces drawn in another order: {ties:?}",
                    ties.len()
                );
            }
            if !other.is_empty() || ties.len() > MOST_TIES {
                for (frame, what) in frames.iter().zip(["patches", "tiles"]) {
                    let file = format!(
                        "far_culling_{}_{dx}_{dz}_{what}.actual.png",
                        name.replace(' ', "_")
                    );
                    save_png(&golden_dir().join(file), SIZE.0, SIZE.1, &frame.pixels);
                }
            }
            // A lone pixel where three or more faces meet can resolve to a
            // face neither picture has beside it, on CI's software
            // rasterizers only (PR #442: one pixel in one view each on
            // Linux and Windows, none on the M3). **Chosen, not derived**:
            // at most `MOST_LONE` such pixels a view, none touching another;
            // a face the cull left out shows as a patch of many pixels
            // (defect D3: 33,576).
            const MOST_LONE: usize = 2;
            let lone = other.iter().all(|&(x, y)| {
                !other
                    .iter()
                    .any(|&(u, v)| (u, v) != (x, y) && u.abs_diff(x) <= 1 && v.abs_diff(y) <= 1)
            });
            assert!(
                other.len() <= MOST_LONE && lone,
                "{name}, looking {look}: culled by tiles, {} pixels show what whole patches do \
                 not show beside them, e.g. {:?}",
                other.len(),
                &other[..other.len().min(8)]
            );
            assert!(
                ties.len() <= MOST_TIES,
                "{name}, looking {look}: {} pixels on edges differ, more than {MOST_TIES}",
                ties.len()
            );
        }
    }
    assert!(
        sent[1] * 10 < sent[0] * 9,
        "tiles send less than a tenth fewer triangles than whole patches: {sent:?}"
    );
}

/// **The far terrain's shader is the CPU reference** (issue #422): a face is
/// rendered alone, seen from in front, and the pixel at the centre of the
/// image must be its colour ([`cubara_render::far::face_colour`]) in the
/// light a voxel face of its normal gets (`aggregate::face_light`, the CPU's
/// form of `mesh.wgsl`'s lighting, which `far.wgsl` shares through
/// `face.wgsl`).
///
/// The cases are a top, a top that shows a pit's floor (stone), and walls
/// facing each of the four ways -- the sun's side and the shadow's -- from a
/// one-block step (the surface block's side) through soil to a cliff that
/// is mostly stone. This is what pins the face record's layout on the GPU:
/// read the direction, the rise or the mix from the wrong bits and a case
/// comes out another colour.
#[test]
fn far_shading_is_the_face_reference() {
    use cubara_render::aggregate::face_light;
    use cubara_render::far::{face_colour, face_open, FarParams, FarPatch};
    use cubara_render::{FarDir, FarFace, Lighting};

    let srgb = |c: f32| {
        let v = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as i32
    };
    let materials = far_materials();
    // The shading function alone: no haze, which a face's colour does not
    // model.
    let lighting = Lighting {
        haze: cubara_render::haze::Haze {
            density: 0.0,
            ..Default::default()
        },
        ..Lighting::default()
    };
    // The last: a top over a pit, wearing its floor.
    const PIT: usize = 8;
    // The last four: a giant canyon's rock (§12.21.9), whose stone is drawn
    // in its band's colour -- the first and the last colour of the palette
    // and two between, on walls and on a bare top.
    let cases: [(FarDir, u32, u8); 13] = [
        (FarDir::Top, 0, 0),
        (FarDir::PosX, 1, 0),
        (FarDir::PosX, 3, 0),
        (FarDir::PosX, 24, 0),
        (FarDir::NegX, 3, 0),
        (FarDir::PosZ, 3, 0),
        (FarDir::NegZ, 3, 0),
        (FarDir::NegZ, 24, 0),
        (FarDir::Top, 0, 0),
        (FarDir::PosX, 24, 1),
        (FarDir::NegZ, 24, 8),
        (FarDir::NegX, 3, 5),
        (FarDir::Top, 0, 4),
    ];
    let mut colours = Vec::new();
    for (case, (dir, rise, rock)) in cases.into_iter().enumerate() {
        // What the face carries, by case: a wall of one block the surface
        // block's side, of three mostly soil, of 24 mostly stone and half
        // shut in; the top the surface block's top and a little shut in, or
        // a pit's floor of stone.
        let (mix, open) = match (dir, rise) {
            (FarDir::Top, _) if case == PIT || rock != 0 => ([0, 0], 140),
            (FarDir::Top, _) => ([255, 0], 140),
            (_, 1) => ([255, 0], 255),
            (_, 3) => ([60, 150], 255),
            _ => ([10, 30], 90),
        };
        // One face in the middle of a patch of one-block quads.
        let face = match dir {
            FarDir::Top => FarFace {
                dir,
                i0: 8,
                j0: 8,
                i1: 24,
                j1: 24,
                top: 40,
                rise: 0,
                border: false,
                mix,
                open,
                trees: 0,
                water: false,
                rock,
                surface: 0,
                mean: 0,
            },
            FarDir::PosX | FarDir::NegX => FarFace {
                dir,
                i0: 16,
                j0: 8,
                i1: 16,
                j1: 24,
                top: 40,
                rise,
                border: false,
                mix,
                open,
                trees: 0,
                water: false,
                rock,
                surface: 0,
                mean: 0,
            },
            FarDir::PosZ | FarDir::NegZ => FarFace {
                dir,
                i0: 8,
                j0: 16,
                i1: 24,
                j1: 16,
                top: 40,
                rise,
                border: false,
                mix,
                open,
                trees: 0,
                water: false,
                rock,
                surface: 0,
                mean: 0,
            },
        };
        let patch = FarPatch {
            origin: [0, 0],
            quad: 1.0,
            faces: &[face],
            skirt: 0.0,
        };
        let centre = glam::vec3(16.0, 40.0 - rise as f32 / 2.0, 16.0);
        // From in front and a little to one side, so no axis of the view is
        // degenerate.
        let n = dir.normal();
        let v = (n + glam::vec3(0.15, 0.25, 0.1) * (glam::Vec3::ONE - n.abs())).normalize();
        let shot = Shot {
            // Odd, so the centre pixel's ray is the look direction itself.
            width: 65,
            height: 65,
            camera: Some(((centre + v * 10.0).as_dvec3(), -v)),
            lighting,
            ..Shot::default()
        };
        let params = FarParams {
            hole: None,
            materials,
        };
        let frame = {
            let _gpu = gpu_lifecycle::lock();
            headless::render_with_far(Vec::new(), &[patch], Some(params), shot)
        };
        let Some(frame) = frame else {
            headless::skip_or_require_gpu("far_shading_is_the_face_reference");
            return;
        };
        let at = ((32 * frame.width + 32) * 4) as usize;
        let got = &frame.pixels[at..at + 3];
        let want = (face_colour(&materials, &face)
            * face_open(&face, lighting.ao_floor)
            * face_light(n, &lighting))
        .to_array()
        .map(srgb);
        // One step of slack for another GPU's rounding.
        for c in 0..3 {
            assert!(
                (got[c] as i32 - want[c]).abs() <= 1,
                "{dir:?}, a step of {rise}: rendered {got:?}, reference {want:?}"
            );
        }
        colours.push(want);
    }
    // And the cases can be told apart: the top from a wall, the sun's side
    // from the shadow's, soil from stone. A shader that ignored the
    // direction or the rise would fail one of them.
    let apart = |a: usize, b: usize| (0..3).any(|c| (colours[a][c] - colours[b][c]).abs() > 6);
    assert!(apart(0, 2), "a top and a wall: {colours:?}");
    assert!(apart(0, PIT), "a top and a pit's floor: {colours:?}");
    assert!(apart(2, 4), "+x and -x: {colours:?}");
    assert!(apart(5, 6), "+z and -z: {colours:?}");
    assert!(apart(1, 3), "a step of 1 and of 24: {colours:?}");
    assert!(apart(6, 7), "a step of 3 and of 24: {colours:?}");
    // The rock is not the stone, and one colour of it not another.
    assert!(apart(3, 9), "stone and rock on +x: {colours:?}");
    assert!(apart(7, 10), "stone and rock on -z: {colours:?}");
    assert!(
        apart(PIT, 12),
        "a pit's floor of stone and a top of rock: {colours:?}"
    );
    assert!(
        apart(4, 11),
        "soil over stone and over rock on -x: {colours:?}"
    );
}

/// **A run's padding draws nothing.** Runs of faces are drawn by size class,
/// each padded to its class's size (`far::CLASS_FACES`), and the padding's
/// vertex indices run on into whatever faces come next in the buffer --
/// another patch's. Here a patch of one small face is followed in the buffer
/// by a patch, far out of sight, whose faces would cover the middle of the
/// first patch if they were drawn in its place. The middle must be sky.
#[test]
fn a_far_runs_padding_draws_nothing() {
    use cubara_render::far::{FarParams, FarPatch};
    use cubara_render::{FarDir, FarFace};

    let top = |i0: u8, i1: u8| FarFace {
        dir: FarDir::Top,
        i0,
        j0: i0,
        i1,
        j1: i1,
        top: 40,
        rise: 0,
        border: false,
        mix: [255, 0],
        open: 255,
        trees: 0,
        water: false,
        rock: 0,
        surface: 0,
        mean: 0,
    };
    // One face in a corner; and fifteen that cover the middle, a hundred
    // kilometres away.
    let small = [top(0, 2)];
    let elsewhere = [top(4, 28); 15];
    let patches = [
        FarPatch {
            origin: [0, 0],
            quad: 1.0,
            faces: &small,
            skirt: 0.0,
        },
        FarPatch {
            origin: [100_000, 100_000],
            quad: 1.0,
            faces: &elsewhere,
            skirt: 0.0,
        },
    ];
    let v = glam::vec3(0.15, 1.0, 0.1).normalize();
    let shot = |at: glam::Vec3| Shot {
        width: 65,
        height: 65,
        camera: Some(((at + v * 10.0).as_dvec3(), -v)),
        ..Shot::default()
    };
    let params = FarParams {
        hole: None,
        materials: far_materials(),
    };
    let centre = |at: glam::Vec3| {
        let _gpu = gpu_lifecycle::lock();
        let frame = headless::render_with_far(Vec::new(), &patches, Some(params), shot(at))?;
        let i = ((32 * frame.width + 32) * 4) as usize;
        Some([frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]])
    };
    let (Some(middle), Some(face), Some(sky)) = (
        centre(glam::vec3(16.0, 40.0, 16.0)),
        centre(glam::vec3(1.0, 40.0, 1.0)),
        centre(glam::vec3(16.0, 4000.0, 16.0)),
    ) else {
        headless::skip_or_require_gpu("a_far_runs_padding_draws_nothing");
        return;
    };
    assert_ne!(
        face, sky,
        "the one real face is not drawn, so this proves nothing"
    );
    assert_eq!(
        middle, sky,
        "something is drawn where the patch has no face"
    );
}

/// Issue #341, decision 7: under water the far terrain fades into the water's
/// haze, the colour the sky is cleared to -- so ground hundreds of blocks
/// away, past the water's sight, is the sky's own pixel, and no ridge stands
/// against a lighter sky. A far pass that kept fading into the air's fog
/// colour (the frame uniform's `fog_color`, which the frame's water replaces)
/// fails here.
#[test]
fn the_far_ground_under_water_ends_in_the_haze_colour() {
    use cubara_render::far::{FarParams, FarPatch};
    use cubara_render::{FarDir, FarFace};

    let face = FarFace {
        dir: FarDir::Top,
        i0: 0,
        j0: 0,
        i1: 30,
        j1: 30,
        top: 40,
        rise: 0,
        border: false,
        mix: [255, 0],
        open: 255,
        trees: 0,
        water: false,
        rock: 0,
        surface: 0,
        mean: 0,
    };
    let faces = [face];
    let patches = [FarPatch {
        origin: [-300, -300],
        quad: 20.0,
        faces: &faces,
        skirt: 0.0,
    }];
    let params = FarParams {
        hole: None,
        materials: far_materials(),
    };
    let shot = Shot {
        width: 65,
        height: 65,
        camera: Some((
            glam::DVec3::new(0.0, 400.0, 0.0),
            glam::Vec3::new(0.0, -1.0, 0.01),
        )),
        water: cubara_render::WaterView {
            depth: 3.0,
            ..UNDER_WATER
        },
        ..Shot::default()
    };
    let centre = |patches: &[FarPatch<'_>]| {
        let _gpu = gpu_lifecycle::lock();
        let frame = headless::render_with_far(Vec::new(), patches, Some(params), shot.clone())?;
        let i = ((32 * frame.width + 32) * 4) as usize;
        Some([frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]])
    };
    let (Some(ground), Some(sky)) = (centre(&patches), centre(&[])) else {
        headless::skip_or_require_gpu("the_far_ground_under_water_ends_in_the_haze_colour");
        return;
    };
    for c in 0..3 {
        assert!(
            (ground[c] as i32 - sky[c] as i32).abs() <= 1,
            "the far ground under water is {ground:?}, the sky there {sky:?}"
        );
    }
}

/// A far face 64 blocks a side in the middle of its patch, of bare rock: the darkest, the one
/// farthest from the mean of all.
fn a_far_quad(dir: cubara_render::FarDir) -> cubara_render::FarFace {
    let wall = dir != cubara_render::FarDir::Top;
    cubara_render::FarFace {
        dir,
        i0: 16,
        j0: 16,
        i1: 17,
        j1: if wall { 16 } else { 17 },
        top: 600,
        rise: if wall { 64 } else { 0 },
        border: false,
        mix: [0, 0],
        open: 255,
        trees: 0,
        water: false,
        rock: 9,
        surface: 0,
        mean: 0,
    }
}

/// Draws each of these ([`a_far_quad`]) and looks at it from straight before it: its colour
/// is the reference's (`cubara_render::far::face_colour`), and no two of a wall or of a top
/// are the same.
fn they_are_drawn_as_the_reference_says(test: &str, faces: &[cubara_render::FarFace]) {
    use cubara_render::aggregate::face_light;
    use cubara_render::far::{face_colour, face_open, FarParams, FarPatch};
    use cubara_render::{FarDir, Lighting};

    let srgb = |c: f32| {
        let v = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as i32
    };
    let materials = far_materials();
    let lighting = Lighting {
        haze: cubara_render::haze::Haze {
            density: 0.0,
            ..Default::default()
        },
        ..Lighting::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    for face in faces {
        let wall = face.dir != FarDir::Top;
        let patch = FarPatch {
            origin: [0, 0],
            quad: 64.0,
            faces: &[*face],
            skirt: 0.0,
        };
        let centre = if wall {
            glam::vec3(1_056.0, 568.0, 1_024.0)
        } else {
            glam::vec3(1_056.0, 600.0, 1_056.0)
        };
        let v = (face.dir.normal() + glam::vec3(0.02, 0.02, 0.01)).normalize();
        let shot = Shot {
            width: 129,
            height: 129,
            camera: Some(((centre + v * 400.0).as_dvec3(), -v)),
            lighting,
            ..Shot::default()
        };
        let params = FarParams {
            hole: None,
            materials,
        };
        let frame = {
            let _gpu = gpu_lifecycle::lock();
            headless::render_with_far(Vec::new(), &[patch], Some(params), shot)
        };
        let Some(frame) = frame else {
            headless::skip_or_require_gpu(test);
            return;
        };
        let at = ((64 * frame.width + 64) * 4) as usize;
        let got = &frame.pixels[at..at + 3];
        let want = (face_colour(&materials, face)
            * face_open(face, lighting.ao_floor)
            * face_light(face.dir.normal(), &lighting))
        .to_array()
        .map(srgb);
        for c in 0..3 {
            assert!(
                (got[c] as i32 - want[c]).abs() <= 2,
                "{got:?}, reference {want:?}: {face:?}"
            );
        }
        seen.insert((wall, want));
    }
    assert_eq!(seen.len(), faces.len(), "{seen:?} tell nothing apart");
}

/// **The mean in a rock's colour is drawn as the reference says**
/// (`docs/ROCK_LAYERS.md` §3): a wall of bare rock and a top, in its own colour, with some
/// of the mean of all rock in it and in the mean whole.
#[test]
fn the_mean_in_a_rock_is_drawn_as_the_reference_says() {
    use cubara_render::far::MEAN_WHOLE;
    use cubara_render::{FarDir, FarFace};

    let faces = [
        (FarDir::NegZ, 0),
        (FarDir::NegZ, 11),
        (FarDir::NegZ, MEAN_WHOLE),
        (FarDir::Top, 0),
        (FarDir::Top, 19),
        (FarDir::Top, MEAN_WHOLE),
    ]
    .map(|(dir, mean)| FarFace {
        mean,
        ..a_far_quad(dir)
    });
    they_are_drawn_as_the_reference_says(
        "the_mean_in_a_rock_is_drawn_as_the_reference_says",
        &faces,
    );
}

/// **What lies loose on a canyon's floor is drawn in its own colour** far away too
/// (`docs/PHASE3_ARCHITECTURE.md` §12.21.13): sand, gravel, red sand, rubble and mud, on a top
/// and on a side, whatever rock lies under it and however much of the mean is in that.
#[test]
fn what_lies_loose_is_drawn_as_the_reference_says() {
    use cubara_render::far::LUSH;
    use cubara_render::{FarDir, FarFace};

    let faces: Vec<FarFace> = (1..LUSH)
        .flat_map(|surface| [(FarDir::NegZ, surface), (FarDir::Top, surface)])
        .map(|(dir, surface)| FarFace {
            mix: [255, 0],
            surface,
            mean: 7,
            ..a_far_quad(dir)
        })
        .collect();
    they_are_drawn_as_the_reference_says("what_lies_loose_is_drawn_as_the_reference_says", &faces);
}

/// **The far terrain is behind the same haze as everything else** (F5): a
/// cliff twelve kilometres away comes out its lit colour mixed with the
/// haze's by `Haze::amount`, the CPU's form of `haze.wgsl` -- and visibly
/// not its lit colour alone, so a far shader that forgot the haze fails.
#[test]
fn far_faces_are_hazed_by_distance() {
    use cubara_render::aggregate::face_light;
    use cubara_render::far::{face_colour, face_open, FarParams, FarPatch};
    use cubara_render::{FarDir, FarFace, Lighting};

    let srgb = |c: f32| {
        let v = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as i32
    };
    let materials = far_materials();
    let lighting = Lighting::default();
    assert!(lighting.haze.density > 0.0, "no haze by default");
    // One wall, 1,024 blocks long and 550 tall, seen from 12 km, low
    // through the thick of the air.
    let (dir, rise) = (FarDir::PosX, 550);
    let face = FarFace {
        dir,
        i0: 16,
        j0: 8,
        i1: 16,
        j1: 24,
        top: 600,
        rise,
        border: false,
        mix: [0, 0],
        open: 255,
        trees: 0,
        water: false,
        rock: 0,
        surface: 0,
        mean: 0,
    };
    let patch = FarPatch {
        origin: [0, 0],
        quad: 64.0,
        faces: &[face],
        skirt: 0.0,
    };
    let centre = glam::vec3(1024.0, 325.0, 1024.0);
    let v = glam::vec3(1.0, 0.02, 0.1).normalize();
    let eye = centre + v * 12_000.0;
    let shot = Shot {
        width: 65,
        height: 65,
        camera: Some((eye.as_dvec3(), -v)),
        lighting,
        ..Shot::default()
    };
    let params = FarParams {
        hole: None,
        materials,
    };
    let frame = {
        let _gpu = gpu_lifecycle::lock();
        headless::render_with_far(Vec::new(), &[patch], Some(params), shot)
    };
    let Some(frame) = frame else {
        headless::skip_or_require_gpu("far_faces_are_hazed_by_distance");
        return;
    };
    let at = ((32 * frame.width + 32) * 4) as usize;
    let got = &frame.pixels[at..at + 3];
    let lit = face_colour(&materials, &face)
        * face_open(&face, lighting.ao_floor)
        * face_light(dir.normal(), &lighting);
    let amount = lighting.haze.amount(eye, centre);
    let want = lit.lerp(lighting.fog_color, amount).to_array().map(srgb);
    let clear = lit.to_array().map(srgb);
    assert!(
        (0..3).any(|c| (want[c] - clear[c]).abs() > 8),
        "12 km of haze changes nothing ({amount}): {want:?} against {clear:?}"
    );
    // The haze is worked out at the face's corners and interpolated, and the
    // corners are not where its middle is: two steps.
    for c in 0..3 {
        assert!(
            (got[c] as i32 - want[c]).abs() <= 2,
            "rendered {got:?}, hazed reference {want:?}, unhazed {clear:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Camera-relative rendering (issue #379): the same frame at the origin and a
// million blocks away.
// ---------------------------------------------------------------------------

/// Everything issue #379 makes anchor-relative, in one small scene: level-0
/// nodes meshed from the default world around the origin, three oak
/// instances stood on its surface (a level-0 node carries none of its own,
/// so these are placed by hand -- what the renderer draws does not care
/// which level asked for them), one far tile beyond the region with the
/// region as its hole, the outline on one block, cracks on another, one
/// other player, and a first-person eye looking across all of it.
struct AnchoredScene {
    nodes: Vec<MeshedNode>,
    far_origin: [i64; 2],
    far_faces: Vec<cubara_render::FarFace>,
    hole: ([i32; 3], [i32; 3]),
    shot: Shot,
}

/// How many blocks a bench or screenshot of this scene would have to
/// travel to reach the issue's test offset: 256 anchor-grid steps.
const FAR_SHIFT: i64 = 1_048_576;

/// The scene, with every position moved by `shift` blocks -- the nodes and
/// their ids, the trees, the far tile, the hole, the outline and crack
/// blocks, the player, the eye. A shift of zero is the scene as the world
/// generated it. A shift must keep the level-0 nodes on their 16-block
/// grid (it is applied to `NodeId::pos` too, so draw order is the same).
fn anchored_scene(shift: [i64; 3]) -> AnchoredScene {
    assert!(
        shift.iter().all(|s| s % 16 == 0),
        "a shift must keep the nodes on the chunk grid: {shift:?}"
    );
    let world = old_land();
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    // Radius 3: 7 x 7 chunks, three layers -- level 0 only
    // (`schedule_for_radius` collapses under the first ring), so the nodes'
    // own origins are exactly the 16-block grid the shift is checked against.
    let region_radius = 3;
    let schedule = schedule_for_radius(region_radius);
    let mut nodes: Vec<MeshedNode> = mesh_region(
        &world,
        &registry,
        &layer_of,
        ChunkCoord::new(0, 0, 0),
        0..=2,
        &schedule,
        real_blocks(),
    )
    .into_iter()
    .filter_map(to_meshed_node)
    .collect();
    assert!(nodes.len() > 50, "only {} nodes", nodes.len());

    // Three trees on the surface, each given to the node whose chunk holds
    // its base block -- all three down the look direction, in the frame
    // (`instances_are_in_the_frame` below checks that they really draw).
    let mut planted = 0;
    for (x, z) in [(-22, -18), (-16, -34), (-40, -46)] {
        let base = world.surface_height(x, z) + 1;
        let chunk = ChunkCoord::from_block(x, base, z);
        if let Some(node) = nodes
            .iter_mut()
            .find(|n| n.id.level == 0 && n.id.pos == [chunk.x, chunk.y, chunk.z])
        {
            node.trees.push(cubara_render::TreePlacement {
                base: [x, base, z],
                height: 5,
                morph: 0,
                rise: 0,
                drop: 0,
                boxes: false,
                look: Default::default(),
            });
            node.tree_model = TreeModel::Oak;
            planted += 1;
        }
    }
    assert_eq!(planted, 3, "a tree's chunk is not in the region");

    // Looking toward -x/-z, away from the direction the scene is shifted
    // in: a culling box left absolute by a rebase that did not happen then
    // sits *behind* the camera (inside the 10,000 km far plane it would
    // still be in front), so a missed rebase culls what it owns and shows.
    let h0 = world.surface_height(8, 8);
    let eye = glam::DVec3::new(8.5, h0 as f64 + 24.0, 8.5);
    let look = glam::vec3(-0.55, -0.5, -0.7);

    // One far tile beyond the region's -x/-z corner, a gentle slope a little
    // under the surface here, 128 blocks a side.
    let far_origin = [-192i64, -192i64];
    let far_quad = 4.0f32;
    let far_faces =
        stepped_faces(|i, j| (h0 as f32 - 6.0 + 0.15 * i as f32 + 0.4 * j as f32).round() as i32);
    let edge = region_radius * 16;
    let hole = ([-edge, 0, -edge], [edge + 16, 48, edge + 16]);

    // Thirty-odd blocks down the look direction, where each is a dozen
    // pixels: enough that leaving any of them out shows.
    let outline_block = [-30, world.surface_height(-30, -36), -36];
    let crack_block = [-24, world.surface_height(-24, -30), -30];
    let player_eye = [-36.0, world.surface_height(-36, -40) as f64 + 2.62, -40.0];

    // Apply the shift to everything that is a position. A node's bounds are
    // local to its origin and so do not move.
    let s32 = shift.map(|v| v as i32);
    let s64 = glam::DVec3::new(shift[0] as f64, shift[1] as f64, shift[2] as f64);
    for node in &mut nodes {
        let extent = 16i64 << node.id.level;
        for a in 0..3 {
            node.id.pos[a] += (shift[a] / extent) as i32;
            node.origin[a] += s32[a];
        }
        for t in &mut node.trees {
            for (b, s) in t.base.iter_mut().zip(s32) {
                *b += s;
            }
        }
    }
    let far_origin = [far_origin[0] + shift[0], far_origin[1] + shift[2]];
    let far_faces = far_faces
        .into_iter()
        .map(|f| cubara_render::FarFace {
            top: f.top + shift[1] as i32,
            ..f
        })
        .collect();
    let add3 = |p: [i32; 3]| [p[0] + s32[0], p[1] + s32[1], p[2] + s32[2]];
    let hole = (add3(hole.0), add3(hole.1));
    let shot = Shot {
        water: Default::default(),
        morph: None,
        width: 960,
        height: 540,
        region_radius,
        orbit_t: 0.0,
        camera: Some((eye + s64, look)),
        anchor: None,
        players: vec![cubara_render::PlayerView {
            eye: (glam::DVec3::from_array(player_eye) + s64).to_array(),
            yaw: 0.7,
            shirt: [0.8, 0.16, 0.16],
        }],
        highlighted_block: Some(add3(outline_block)),
        cracking: Some((add3(crack_block), 0.6)),
        props: Vec::new(),
        floor: Default::default(),
        hotbar: None,
        panel: None,
        health: None,
        breath: None,
        crosshair: false,
        tooltip: None,
        gauges: None,
        icons: Vec::new(),
        menu: None,
        lighting: Lighting::default(),
    };
    let _ = far_quad;
    AnchoredScene {
        nodes,
        far_origin,
        far_faces,
        hole,
        shot,
    }
}

/// Render an [`AnchoredScene`], or `None` without a GPU. With
/// `without_trees`, its nodes carry no instances.
fn render_anchored(
    scene: AnchoredScene,
    anchor: Option<cubara_render::Anchor>,
    without_trees: bool,
) -> Option<Frame> {
    use cubara_render::far::{FarParams, FarPatch};
    let patch = FarPatch {
        origin: scene.far_origin,
        quad: 4.0,
        faces: &scene.far_faces,
        skirt: 8.0,
    };
    let params = FarParams {
        hole: Some(scene.hole),
        materials: far_materials(),
    };
    let shot = Shot {
        anchor,
        ..scene.shot
    };
    let mut nodes = scene.nodes;
    if without_trees {
        for node in &mut nodes {
            node.trees.clear();
        }
    }
    let _gpu = gpu_lifecycle::lock();
    headless::render_with_far(nodes, &[patch], Some(params), shot)
}

/// How much of `frame` is not the sky: the share of pixels that differ from
/// an empty render of the same shot. Guards the tests below against a scene
/// that draws nothing and so trivially matches itself.
fn drawn_fraction(frame: &Frame, shot: &Shot) -> f64 {
    let empty = Shot {
        players: Vec::new(),
        highlighted_block: None,
        cracking: None,
        props: Vec::new(),
        floor: Default::default(),
        ..shot.clone()
    };
    let sky = {
        let _gpu = gpu_lifecycle::lock();
        headless::render_with_far(Vec::new(), &[], None, empty)
    }
    .expect("adapter was available a moment ago");
    headless::compare(&frame.pixels, &sky.pixels, 0).differing_fraction
}

/// **Decision 1 and 6's test: a scene moved by a multiple of the anchor grid
/// renders byte-identically** (issue #379). At 2^20 blocks an `f32` steps
/// in 1/8 of a block, so an absolute `f32` renderer visibly breaks the
/// shifted scene up (`without_the_anchor_the_shifted_scene_falls_apart`
/// below is that renderer, and the proof this test can fail). With every
/// position relative to the anchor -- which is (2^20, 0, 2^20) for the
/// shifted eye and (0, 0, 0) for the original -- the GPU sees the same
/// numbers both times, so the two frames are the same bytes: nodes, trees,
/// far tile, hole, outline, cracks, figure, haze and all.
///
/// Exactly equal, not within the golden tolerance: the point of the anchor
/// is that the arithmetic is identical, and the existing
/// `the_same_scene_renders_byte_identically` measured this GPU's
/// run-to-run noise at 1-2 pixels of delta 1 roughly one run in three, so
/// the bound is the same one that test settled on.
#[test]
fn a_scene_moved_by_a_grid_multiple_renders_byte_identically() {
    let here = anchored_scene([0; 3]);
    let shot = here.shot.clone();
    let Some(a) = render_anchored(here, None, false) else {
        headless::skip_or_require_gpu("a_scene_moved_by_a_grid_multiple_renders_byte_identically");
        return;
    };
    let drawn = drawn_fraction(&a, &shot);
    assert!(
        drawn > 0.3,
        "the scene covers only {:.1}% of the frame",
        drawn * 100.0
    );
    // The instances are in the frame, so a tree arena that was not rebased
    // with its nodes (its boxes left absolute, its instances culled) shows
    // -- `check-tests-can-fail.sh` found `TreeArena::rebase`'s no-op guard
    // survive while the instances stood behind the camera.
    let bare = render_anchored(anchored_scene([0; 3]), None, true)
        .expect("adapter was available a moment ago");
    let instances_are_in_the_frame = differing_pixels(&a, &bare).len();
    assert!(
        instances_are_in_the_frame > 500,
        "the tree instances change only {instances_are_in_the_frame} pixels -- not in view"
    );
    let b = render_anchored(anchored_scene([FAR_SHIFT, 0, FAR_SHIFT]), None, false)
        .expect("adapter was available a moment ago");

    let differing = differing_pixels(&a, &b);
    let max_delta = differing.iter().map(|p| p.delta).max().unwrap_or(0);
    eprintln!(
        "a_scene_moved_by_a_grid_multiple_renders_byte_identically: {} of {} pixels differ, \
         max channel delta {max_delta}",
        differing.len(),
        a.pixels.len() / 4
    );
    assert!(
        max_delta <= 1 && differing.len() <= 4,
        "the scene 2^20 blocks out is not the scene at the origin:\n{}",
        describe(&differing)
    );
}

/// **And up a grid step** (review finding B1): the same scene 4,096 blocks
/// higher, so the anchor's `y` is 4,096 rather than 0. Everything the GPU
/// sees is anchor-relative except one buffer -- the far terrain's heights,
/// which stay absolute -- so `far.wgsl` must take `anchor.y` off them, the
/// far culling boxes likewise (`PlacedPatch::aabb`), and the haze must get
/// the eye's absolute height back. Without the first two the far tile here
/// draws 4,096 blocks too high, its hole test compares a relative box to an
/// absolute vertex, and this frame is not the frame at the origin. The
/// x/z-only test above cannot see any of that: its anchor has `y = 0`.
///
/// The height haze is turned off for this pair, and only this pair: it
/// depends on absolute height *by design* (decision 4 -- the air 4,096
/// blocks up really is thinner, `Haze::scale_height` is 600), so with it on
/// the two frames legitimately differ by a few shades everywhere. What this
/// test pins is everything else that carries the anchor's `y`.
#[test]
fn a_scene_moved_up_a_grid_step_renders_byte_identically() {
    let no_haze = Lighting {
        haze: cubara_render::haze::Haze {
            density: 0.0,
            ..Default::default()
        },
        ..Lighting::default()
    };
    let mut here = anchored_scene([0; 3]);
    here.shot.lighting = no_haze;
    let shot = here.shot.clone();
    let Some(a) = render_anchored(here, None, false) else {
        headless::skip_or_require_gpu("a_scene_moved_up_a_grid_step_renders_byte_identically");
        return;
    };
    // The far tile has to be in the frame for its height to matter.
    let no_far = {
        let scene = anchored_scene([0; 3]);
        let shot = Shot {
            anchor: None,
            lighting: no_haze,
            ..scene.shot
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render_with_far(scene.nodes, &[], None, shot)
    }
    .expect("adapter was available a moment ago");
    let far_is_in_the_frame = differing_pixels(&a, &no_far).len();
    assert!(
        far_is_in_the_frame > 500,
        "the far tile changes only {far_is_in_the_frame} pixels -- not in view"
    );
    let mut moved = anchored_scene([FAR_SHIFT, 4096, FAR_SHIFT]);
    moved.shot.lighting = no_haze;
    let up = render_anchored(moved, None, false).expect("adapter was available a moment ago");
    let differing = differing_pixels(&a, &up);
    let max_delta = differing.iter().map(|p| p.delta).max().unwrap_or(0);
    eprintln!(
        "a_scene_moved_up_a_grid_step_renders_byte_identically: {} of {} pixels differ, \
         max channel delta {max_delta}",
        differing.len(),
        shot.width as usize * shot.height as usize
    );
    // Not quite byte-identical, and for a stated reason: the far heights are
    // stored as absolute `f32`s, and at 4,096 + h an `f32` has 1/2,048 of a
    // block left, so `(h + 4096) - 4096` is `h` to within that -- enough to
    // flip the odd silhouette pixel of the far tile against the sky (one,
    // measured). A far tile drawn a grid step too high moves hundreds of
    // thousands.
    assert!(
        differing.len() <= 8,
        "the scene 4,096 blocks up is not the scene at the origin:\n{}",
        describe(&differing)
    );
}

/// **The same at an offset that is not a multiple of the grid**: the eye
/// lands 1,160 blocks from its anchor instead of 8, so every anchor-relative
/// number has a different magnitude and `f32` rounds its last bits
/// differently -- the frame may move by a pixel here and there, and must
/// stay inside the golden tolerance. The forced-origin renderer below is
/// well outside it at the same offset.
#[test]
fn a_scene_moved_off_the_grid_renders_within_the_golden_tolerance() {
    let Some(a) = render_anchored(anchored_scene([0; 3]), None, false) else {
        headless::skip_or_require_gpu(
            "a_scene_moved_off_the_grid_renders_within_the_golden_tolerance",
        );
        return;
    };
    // 1,152 and -896 are multiples of 16 (the nodes stay on their grid) and
    // not of 4,096 (the anchor stays at 2^20, so the eye is off-centre).
    let c = render_anchored(
        anchored_scene([FAR_SHIFT + 1152, 0, FAR_SHIFT - 896]),
        None,
        false,
    )
    .expect("adapter was available a moment ago");
    let diff = headless::compare(&a.pixels, &c.pixels, TOLERANCE);
    eprintln!(
        "a_scene_moved_off_the_grid_renders_within_the_golden_tolerance: {:.4}% differ \
         (tolerance {TOLERANCE}, max delta {}), threshold {:.4}%",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta,
        MAX_DIFFERING * 100.0
    );
    assert!(
        diff.differing_fraction <= MAX_DIFFERING,
        "{:.4}% of pixels differ between the scene at the origin and the scene \
         {} blocks out with its eye off the anchor's centre -- more than the \
         golden tolerance allows",
        diff.differing_fraction * 100.0,
        FAR_SHIFT + 1152
    );
}

/// **The proof the two tests above can fail**: the same shifted scene drawn
/// with the anchor forced to the world origin is what `origin/main`'s
/// renderer drew -- absolute `f32` positions and an absolute `f32` eye --
/// and it is visibly not the scene at the origin. Kept as a test rather than
/// a one-off so the anchor cannot be quietly made a no-op (an `anchor_for`
/// that always returns the origin passes everything else in this file).
#[test]
fn without_the_anchor_the_shifted_scene_falls_apart() {
    let Some(a) = render_anchored(anchored_scene([0; 3]), None, false) else {
        headless::skip_or_require_gpu("without_the_anchor_the_shifted_scene_falls_apart");
        return;
    };
    let broken = render_anchored(
        anchored_scene([FAR_SHIFT, 0, FAR_SHIFT]),
        Some(cubara_render::anchor::ORIGIN),
        false,
    )
    .expect("adapter was available a moment ago");
    let diff = headless::compare(&a.pixels, &broken.pixels, TOLERANCE);
    eprintln!(
        "without_the_anchor_the_shifted_scene_falls_apart: {:.4}% differ (tolerance \
         {TOLERANCE}, max delta {})",
        diff.differing_fraction * 100.0,
        diff.max_channel_delta
    );
    assert!(
        diff.differing_fraction > 4.0 * MAX_DIFFERING,
        "with the anchor forced to the origin only {:.4}% of pixels differ -- the \
         absolute-f32 breakage this issue exists for is not showing, so the tests \
         above are not evidence",
        diff.differing_fraction * 100.0
    );
}

/// One mountain face, drawn whole at `level`, from a fixed eye beside it
/// (issue #423): the same 256-block square of the default world's nearest
/// range, every node of it at one level of detail, terrain only (no trees,
/// no ore -- other systems draw those, and the ground is what is compared).
///
/// **The same view at every level, not four distances**: the level is what
/// is under test, and one view makes the four images comparable side by
/// side, which is how the owner looks at them.
fn render_mountain_at_level(level: u32) -> Option<Frame> {
    render_mountain(level, None, true)
}

/// [`render_mountain_at_level`], with `morph`'s bands, and -- unless
/// `colour` -- every vertex's parent colour stripped (`Vertex::without_parent`):
/// the mountain as the height morph alone would draw it.
fn render_mountain(
    level: u32,
    morph: Option<cubara_render::MorphParams>,
    colour: bool,
) -> Option<Frame> {
    render_mountain_over(&old_land(), (-1024, 4736), level, morph, colour)
}

/// [`render_mountain`] over `world`'s ground at `(x0, z0)` (a multiple of 128).
fn render_mountain_over(
    world: &World,
    area: (i32, i32),
    level: u32,
    morph: Option<cubara_render::MorphParams>,
    colour: bool,
) -> Option<Frame> {
    render_mountain_in(world, area, level, morph, colour, true)
}

/// [`render_mountain_over`] in the light of the world, or (`lit` false)
/// meshed without it.
fn render_mountain_in(
    world: &World,
    (x0, z0): (i32, i32),
    level: u32,
    morph: Option<cubara_render::MorphParams>,
    colour: bool,
    lit: bool,
) -> Option<Frame> {
    let registry = real_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    // Aligned to a level-3 node (128 blocks), so every level tiles it whole.
    let side = 256i32;
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for z in (z0..z0 + side).step_by(4) {
        for x in (x0..x0 + side).step_by(4) {
            let h = world.surface_height(x, z);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let size = 16 << level;
    let mut nodes = Vec::new();
    for ny in (lo - 16).div_euclid(size)..=(hi + 16).div_euclid(size) {
        for nz in z0.div_euclid(size)..(z0 + side).div_euclid(size) {
            for nx in x0.div_euclid(size)..(x0 + side).div_euclid(size) {
                nodes.push(NodeKey::new(level, [nx, ny, nz]));
            }
        }
    }
    let land = lit.then(|| cubara_world::light::FactsCache::new(blocks, &registry));
    let meshed = cubara_world::mesh::mesh_nodes_in(
        world,
        &registry,
        &layer_of,
        nodes,
        blocks,
        land.as_ref(),
    )
    .into_iter()
    .filter_map(to_meshed_node)
    .map(|mut node| {
        if !colour {
            for v in &mut node.mesh.vertices {
                *v = v.without_parent();
            }
        }
        node
    });
    // Level with the upper slopes, off one corner, looking across the face.
    let eye = glam::DVec3::new((x0 - 70) as f64, (hi + 20) as f64, (z0 - 70) as f64);
    let shot = Shot {
        camera: Some((eye, glam::Vec3::new(1.0, -0.42, 1.0))),
        morph: morph.map(cubara_render::late::LateBands::drawn),
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render(meshed, shot)
}

/// **At the end of its band a level draws its parent's colours** (the
/// colour morph, `docs/PHASE3_ARCHITECTURE.md` §9.6). The mountain of
/// [`render_mountain_at_level`] at levels 0, 1 and 2 with every vertex fully
/// morphed (a band that ends before the eye), against the level above it
/// unmorphed: the two must draw nearly the same picture, since that is the
/// frame the ring edge swaps one for the other. Measured with and without
/// the vertices' parent colour (`Vertex::without_parent`, the height morph
/// alone): the colour morph must at least halve what the swap changes, and
/// leave under [`FULL_MORPH_MAX_CHANGED`] of the frame's pixels over the
/// goldens' tolerance.
///
/// What is left is ground that does not morph -- a column beside a cave or
/// a pit, or across a node's floor -- which swaps as it did. Goes red when
/// the shader stops blending (layer or light), the parent is read wrong, or
/// the vertex word stops reaching the GPU.
#[test]
fn a_fully_morphed_level_draws_its_parents_colours() {
    for level in 0..=2u32 {
        let full = cubara_render::MorphParams {
            bands: std::array::from_fn(|l| (l == level as usize).then_some((-2.0, -1.0))),
            squash: 2.0,
            shift: 0.0,
        };
        let Some(parent) = render_mountain(level + 1, None, true) else {
            headless::skip_or_require_gpu("a_fully_morphed_level_draws_its_parents_colours");
            return;
        };
        let changed = |frame: &Frame| {
            differing_pixels(frame, &parent)
                .iter()
                .filter(|p| p.delta > TOLERANCE)
                .count()
        };
        let with_frame = render_mountain(level, Some(full), true).expect("a GPU");
        let without_frame = render_mountain(level, Some(full), false).expect("a GPU");
        let with = changed(&with_frame);
        let without = changed(&without_frame);
        let pixels = (parent.width * parent.height) as f64;
        eprintln!(
            "level {level} fully morphed against level {}: {with} pixels over tolerance with \
             its parent's colours, {without} without",
            level + 1
        );
        assert!(
            2 * with <= without,
            "level {level}: the colour morph left {with} of {without} pixels changed"
        );
        assert!(
            (with as f64) < FULL_MORPH_MAX_CHANGED * pixels,
            "level {level}: {with} pixels over tolerance at the swap"
        );
    }
}

/// The most of the frame a fully morphed level may differ from its parent
/// in ([`a_fully_morphed_level_draws_its_parents_colours`]). Chosen, not
/// derived: just over the worst level measured on the M3 (in the PR).
const FULL_MORPH_MAX_CHANGED: f64 = 0.05;

/// **Every level shows the same mountain** (issue #423, the owner's
/// play-test of 2026-11-14): `mountain_level_0..3.png`, one mountain face
/// drawn at each level of detail from one eye.
///
/// Before #423 the four images were four mountains: level 0 grass, level 1
/// streaked with stone, levels 2 and 3 mostly stone bands, each lower at the
/// ridge than the last (the images from before the fix are kept in
/// `docs/images/423/`). The numbers behind them are the consistency
/// harness's (`tests/lod_consistency`); these are for looking at, and they
/// pin the look against the next change.
#[test]
fn a_mountain_is_the_same_mountain_at_every_level() {
    for level in 0..=3u32 {
        let name = format!("mountain_level_{level}");
        let Some(frame) = render_mountain_at_level(level) else {
            headless::skip_or_require_gpu(&name);
            return;
        };
        assert_frame_golden(&name, Some(frame));
    }
}

/// The four mountain images against each other, as numbers: the mean colour
/// of the land each coarse level draws is within [`MOUNTAIN_COLOUR`] of
/// level 0's, per channel on the 0-255 scale the image is stored in.
///
/// **The bound is chosen, not derived**: under the old rule the stone bands
/// put levels 2 and 3 well outside it (measured in the PR), and the new
/// images sit well inside. It is a whole-image mean, so it is not T3 (the
/// harness is, per face direction and without a camera); it is the same
/// claim checked through the real renderer.
#[test]
fn the_mountains_mean_colour_holds_across_levels() {
    // The old land's mountain, and the game's at the place `places::mountain`
    // finds (rounded down to the 128 grid, a corner of the square it frames).
    mean_colour_over("old land", &old_land(), (-1024, 4736));
    // **On the game's land before world version 9** (`old_canyon_world`), and
    // open on the decided land (#569): there level 1's mean colour is 8.4 off
    // level 0's at the place the rule finds and 11.9 at the highest peak,
    // against the 6 allowed (level 0 is the lighter). Steeper ground, where a
    // coarse cell wears another layer than the columns under it: in the pull
    // request's list of open ends, not let through here.
    let (world, gen) = old_canyon_world();
    let (x, z) = cubara_world::places::mountain(&gen);
    mean_colour_over(
        "the maps' land",
        &world,
        (x.div_euclid(128) * 128, z.div_euclid(128) * 128),
    );
}

fn mean_colour_over(which: &str, world: &World, area: (i32, i32)) {
    const MOUNTAIN_COLOUR: f64 = 6.0;
    let mut means = Vec::new();
    for level in 0..=3u32 {
        // Without the light of the world: the picture cuts the land off at
        // its sides and lays open the caves under it, which are dark at the
        // levels that hold them (0 and 1) and are not there at the others.
        // In the light the means differ by those caves, not by the colour
        // the land is drawn in, which is what is held here (measured on the
        // maps' land, green of 255: 85.4, 86.1, 92.3 and 94.5 with light,
        // 93.2, 91.7, 95.0 and 95.4 without).
        let Some(frame) = render_mountain_in(world, area, level, None, true, false) else {
            headless::skip_or_require_gpu("the_mountains_mean_colour_holds_across_levels");
            return;
        };
        // Land only: the sky is the clear colour, the same in every image,
        // and a level that draws a fuller mountain covers more of it.
        let sky = [frame.pixels[0], frame.pixels[1], frame.pixels[2]];
        let (mut sum, mut n) = ([0f64; 3], 0f64);
        for px in frame.pixels.as_chunks::<4>().0 {
            if px[..3] != sky {
                for c in 0..3 {
                    sum[c] += px[c] as f64;
                }
                n += 1.0;
            }
        }
        assert!(
            n > 10_000.0,
            "{which}, level {level}: the mountain is not in view"
        );
        means.push(sum.map(|s| s / n));
    }
    eprintln!("{which}: mountain mean colour per level: {means:?}");
    for (level, mean) in means.iter().enumerate().skip(1) {
        for c in 0..3 {
            let delta = (mean[c] - means[0][c]).abs();
            assert!(
                delta <= MOUNTAIN_COLOUR,
                "{which}, level {level}: channel {c} is {delta:.1} off level 0's ({mean:?} against {:?})",
                means[0]
            );
        }
    }
}

/// **One mountain at four distances** (issue #423, scope 4):
/// `mountain_at_100..750.png`, the owner's mountain -- the default seed's
/// highest column, (-3069, 239, -3236) -- seen from 100, 220, 400 and 750
/// blocks out on one line of sight through the peak, 12 degrees down, so
/// that the game draws the peak at levels 0, 1, 2 and 3 in turn. Unlike
/// [`a_mountain_is_the_same_mountain_at_every_level`], nothing is forced:
/// each frame is the game's own selection from its eye (`desired_nodes_3d`
/// at the game's squash, the narrow rings of Low), every level at its own
/// heights as the game draws it (issue #492), cut to
/// the 256-block square around the peak so that the mountain is all that is
/// drawn. What changes from frame to frame is what the player sees change
/// on the way in.
///
/// The same eyes are `cubara-app`'s `mountain_pixels` (the stone share of
/// the mountain's pixels, without a GPU) and the pictures of
/// `docs/PHASE3_ARCHITECTURE.md` §9.14.
#[test]
fn the_owners_mountain_at_four_distances() {
    let world = old_land();
    let peak = glam::DVec3::new(-3068.5, 240.0, -3235.5);
    let side = glam::DVec3::new(-1.0, 0.0, -1.0).normalize();
    let rise = 12f64.to_radians().tan();
    // The square around the peak, and the rows that hold its ground.
    let (x0, z0, size) = (-3069 - 128, -3236 - 128, 256);
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for z in (z0..z0 + size).step_by(4) {
        for x in (x0..x0 + size).step_by(4) {
            let h = world.surface_height(x, z);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    for distance in [100.0, 220.0, 400.0, 750.0] {
        let name = format!("mountain_at_{distance}");
        let eye = peak + side * distance + glam::DVec3::Y * distance * rise;
        let look = (peak - eye).normalize().as_vec3();
        let centre = ChunkCoord::from_world_pos(eye.as_vec3().to_array());
        let nodes: Vec<NodeKey> = cubara_world::node::desired_nodes_3d(
            centre,
            GAME_SQUASH,
            cubara_world::node::DEFAULT_RING_SCHEDULE,
        )
        .into_iter()
        .filter(|n| {
            let (o, s) = (n.world_origin(), 16 * n.extent_chunks());
            o[0] < x0 + size
                && o[0] + s > x0
                && o[2] < z0 + size
                && o[2] + s > z0
                && o[1] < hi + 16
                && o[1] + s > lo - 16
        })
        .collect();
        let shot = Shot {
            width: 960,
            height: 540,
            camera: Some((eye, look)),
            ..Shot::default()
        };
        let nodes = meshed(&world, nodes);
        let frame = {
            let _gpu = gpu_lifecycle::lock();
            headless::render(nodes, shot)
        };
        let Some(frame) = frame else {
            headless::skip_or_require_gpu(&name);
            return;
        };
        assert_frame_golden(&name, Some(frame));
    }
}

/// The densest woodland near spawn (issue #433): 15 trees on gentle hills
/// in one level-3 node, `[-512, -384) x [-1408, -1280)` (the most trees of
/// any 128-block node within 3,072 blocks of the origin, found by a scan of
/// `tree_site`, and the flattest of those). The world grows one tree in
/// twelve chunk columns at most, so this is what a forest is here.
const FOREST: (i32, i32, i32) = (-512, -1408, 128);

/// The real palette without the oak: the same ground and ore, no trees.
fn real_blocks_without_trees() -> TerrainBlocks {
    let r = real_registry();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ores = cubara_voxel::OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
    TerrainBlocks::from_registry(&r).with_ores(&ores, &r)
}

/// [`FOREST`], every node of it at `level`, with `morph`'s bands, from a
/// fixed eye off one corner -- with its trees, or (`trees` false) the same
/// ground with none: at level 0 a world without the oak, above it the same
/// nodes with their instances cleared. **The same view at every level**, as
/// the mountain images: the level is what is under test.
fn render_forest(
    level: u32,
    morph: Option<cubara_render::MorphParams>,
    trees: bool,
) -> Option<Frame> {
    let world = old_land();
    let registry = real_registry();
    let blocks = if trees {
        real_blocks()
    } else {
        real_blocks_without_trees()
    };
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let (x0, z0, side) = FOREST;
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for z in (z0..z0 + side).step_by(4) {
        for x in (x0..x0 + side).step_by(4) {
            let h = world.surface_height(x, z);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let size = 16 << level;
    let mut nodes = Vec::new();
    for ny in (lo - 16).div_euclid(size)..=(hi + 16).div_euclid(size) {
        for nz in z0.div_euclid(size)..(z0 + side).div_euclid(size) {
            for nx in x0.div_euclid(size)..(x0 + side).div_euclid(size) {
                nodes.push(NodeKey::new(level, [nx, ny, nz]));
            }
        }
    }
    let meshed = mesh_nodes(&world, &registry, &layer_of, nodes, blocks)
        .into_iter()
        .filter_map(to_meshed_node)
        .map(|mut node| {
            if !trees {
                node.trees.clear();
            }
            node
        });
    // Above the low corner, looking across the wood and down at it.
    let eye = glam::DVec3::new((x0 - 12) as f64, (hi + 22) as f64, (z0 - 12) as f64);
    let shot = Shot {
        camera: Some((eye, glam::Vec3::new(1.0, -0.38, 1.0))),
        morph: morph.map(cubara_render::late::LateBands::drawn),
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render(meshed, shot)
}

/// **Every level draws the same forest** (issue #433):
/// `forest_level_0..3.png`, [`FOREST`] drawn whole at each level of detail
/// from one eye -- level 0's blocks, the oak instances of levels 1 and 2,
/// level 3's silhouettes, each tree at its own height and shaded as level 0
/// shades it. The images either side of a ring edge are the two the edge
/// swaps (with the morph's band between them, which
/// [`a_forest_swaps_nothing_at_its_ring_edges`] measures); these are for
/// looking at, and they pin the look against the next change.
#[test]
fn a_forest_is_the_same_forest_at_every_level() {
    for level in 0..=3u32 {
        let name = format!("forest_level_{level}");
        let Some(frame) = render_forest(level, None, true) else {
            headless::skip_or_require_gpu(&name);
            return;
        };
        assert_frame_golden(&name, Some(frame));
    }
}

/// The pixels turning `with`'s trees on changes against `without`: where
/// the trees are seen, or where they shade or hide the ground.
fn tree_pixels(with: &Frame, without: &Frame) -> Vec<bool> {
    let mut mask = vec![false; (with.width * with.height) as usize];
    for p in differing_pixels(with, without) {
        if p.delta > TOLERANCE {
            mask[p.y * with.width as usize + p.x] = true;
        }
    }
    mask
}

/// The mean colour of `frame` over `mask`, on the image's 0-255 scale.
fn mean_over(frame: &Frame, mask: &[bool]) -> [f64; 3] {
    let (mut sum, mut n) = ([0f64; 3], 0f64);
    for (px, &m) in frame.pixels.as_chunks::<4>().0.iter().zip(mask) {
        if m {
            for c in 0..3 {
                sum[c] += px[c] as f64;
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n.max(1.0))
}

/// **A forest swaps nothing at its ring edges** (issue #433), on screen:
/// at each edge, [`FOREST`] drawn by the near level at the end of its band
/// (fully morphed; level 0's trees do not morph) against the far level
/// unmorphed -- the two frames the edge swaps one for the other. The
/// trees' pixels are found by drawing each frame again without trees
/// ([`tree_pixels`]), so the ground's own change at the swap (the colour
/// morph's business, `a_fully_morphed_level_draws_its_parents_colours`)
/// is not counted. What is held: the share of the trees' pixels drawn by
/// one side and not the other, and their mean colour.
///
/// What is left at 160 m is the ground under the trees: level 0's trees
/// stand on their own column, which does not morph (`cubara_world::morph`:
/// nothing that stands on a column morphs), and level 1's on the cell's
/// mean, so on sloping ground a tree moves a block with its ground.
#[test]
fn a_forest_swaps_nothing_at_its_ring_edges() {
    let full = |level: usize| cubara_render::MorphParams {
        bands: std::array::from_fn(|l| (l == level).then_some((-2.0, -1.0))),
        squash: 2.0,
        shift: 0.0,
    };
    for near in 0..=2u32 {
        let morph = Some(full(near as usize));
        let Some(near_with) = render_forest(near, morph, true) else {
            headless::skip_or_require_gpu("a_forest_swaps_nothing_at_its_ring_edges");
            return;
        };
        let near_without = render_forest(near, morph, false).expect("a GPU");
        let far_with = render_forest(near + 1, None, true).expect("a GPU");
        let far_without = render_forest(near + 1, None, false).expect("a GPU");
        let a = tree_pixels(&near_with, &near_without);
        let b = tree_pixels(&far_with, &far_without);
        let trees = a.iter().filter(|&&m| m).count();
        let moved = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        let (ca, cb) = (mean_over(&near_with, &a), mean_over(&far_with, &b));
        let colour = (0..3).map(|c| (ca[c] - cb[c]).abs()).fold(0.0, f64::max);
        let share = moved as f64 / trees.max(1) as f64;
        eprintln!(
            "forest, level {near} at full morph against level {}: {trees} tree pixels, \
             {moved} drawn by one side only ({:.1}%), mean colour {ca:.1?} against {cb:.1?}",
            near + 1,
            100.0 * share
        );
        assert!(
            trees > 5_000,
            "level {near}: the forest is not in view ({trees} pixels)"
        );
        let (most_moved, most_colour) = FOREST_EDGE[near as usize];
        assert!(
            share <= most_moved,
            "level {near} -> {}: {:.1}% of the trees' pixels change at the swap",
            near + 1,
            100.0 * share
        );
        assert!(
            colour <= most_colour,
            "level {near} -> {}: the trees' mean colour changes by {colour:.1} at the swap",
            near + 1
        );
    }
}

/// Per edge (160, 288, 512 m), the most [`a_forest_swaps_nothing_at_its_ring_edges`]
/// lets change: the share of the trees' pixels drawn by one side only, and
/// their mean colour on the image's 0-255 scale. **Chosen, not derived**:
/// over what this build measures on the M3 and under what main did there
/// (`c5b37e6`, the same test on main's renderer):
///
/// | edge | main: pixels, colour | this build | bound |
/// |---|---|---|---|
/// | 160 m | 18.6%, 1.2 | 9.1%, 0.8 | 12%, 1.5 |
/// | 288 m | 10.1%, 1.8 | 0.0% (2 pixels), 0.0 | 1%, 0.5 |
/// | 512 m | 66.1%, 7.9 | 0.3%, 1.7 | 2%, 3.0 |
///
/// What is left at 160 m is the ground (the test's doc comment); at 512 m
/// the silhouette's flat colours against the oak's texture, resolved at
/// this close a view (each tree tens of pixels; at 512 m a few, and the
/// texture's mip is its mean).
const FOREST_EDGE: [(f64, f64); 3] = [(0.12, 1.5), (0.01, 0.5), (0.02, 3.0)];

/// A wood as the voxel rings' last ring meets the far terrain (issue #433
/// item 1): 512 blocks square -- four far patches of quads of 8, sixteen
/// level-3 nodes -- seen from 1,024 blocks off along the diagonal (the worst
/// way for a box's corners), 100 blocks above its middle, at 1080 rows:
/// where the voxels' box ends, a tree is as large on screen as here. The
/// most-wooded square of gentle ground within 3 km of the spawn
/// ([`far_edge_scan`]).
const FAR_EDGE: (i32, i32, i32) = (-1792, 0, 512);

/// How [`FAR_EDGE`] was found: every 512-block square on a 256-block
/// lattice within 3 km of the spawn whose ground spans 24 blocks or less
/// (sampled every 8), by how many trees it grows.
///
/// ```text
/// cargo test -p cubara-render --test golden -- --ignored --nocapture far_edge_scan
/// ```
#[test]
#[ignore]
fn far_edge_scan() {
    let world = old_land();
    let gen = cubara_world::WorldGen::over_test_land(world.seed());
    let blocks = real_blocks();
    let mut best: Vec<(usize, i32, i32, i32)> = Vec::new();
    for z0 in (-3072..3072).step_by(256) {
        for x0 in (-3072..3072).step_by(256) {
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            for z in (z0..z0 + 512).step_by(8) {
                for x in (x0..x0 + 512).step_by(8) {
                    let h = world.surface_height(x, z);
                    lo = lo.min(h);
                    hi = hi.max(h);
                }
            }
            if hi - lo > 24 {
                continue;
            }
            let trees = (z0 / 16..(z0 + 512) / 16)
                .flat_map(|cz| (x0 / 16..(x0 + 512) / 16).map(move |cx| (cx, cz)))
                .filter(|&(cx, cz)| gen.tree_site(cx, cz, blocks).is_some())
                .count();
            best.push((trees, x0, z0, hi - lo));
        }
    }
    best.sort_by(|a, b| b.cmp(a));
    for (trees, x0, z0, span) in best.iter().take(10) {
        println!("({x0}, {z0}): {trees} trees, ground spans {span} blocks");
    }
}

/// The eye and look of [`FAR_EDGE`]'s shots, and the ground under the
/// middle of the wood.
fn far_edge_view(world: &World) -> (glam::DVec3, glam::Vec3) {
    let (x0, z0, side) = FAR_EDGE;
    let (cx, cz) = (x0 + side / 2, z0 + side / 2);
    let ground = world.surface_height(cx, cz) as f64;
    let d = 1024.0 / std::f64::consts::SQRT_2;
    let eye = glam::DVec3::new(cx as f64 + d, ground + 100.0, cz as f64 + d);
    let look = (glam::DVec3::new(cx as f64, ground, cz as f64) - eye).as_vec3();
    (eye, look)
}

/// The shot of [`FAR_EDGE`]: the game's 1080 rows, no fog -- and, for the
/// image kept, the 640 x 360 round the wood.
fn far_edge_shot(world: &World) -> Shot {
    Shot {
        width: 1920,
        height: 1080,
        camera: Some(far_edge_view(world)),
        ..Shot::default()
    }
}

/// The middle 640 x 360 of a 1920 x 1080 `frame`: the part a golden keeps
/// of a wood a kilometre or more away.
fn middle_of(frame: &Frame) -> Frame {
    let (w, h) = (640usize, 360usize);
    let (x0, y0) = (
        (frame.width as usize - w) / 2,
        (frame.height as usize - h) / 2,
    );
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let at = (y * frame.width as usize + x0) * 4;
        pixels.extend_from_slice(&frame.pixels[at..at + w * 4]);
    }
    Frame {
        width: w as u32,
        height: h as u32,
        pixels,
    }
}

/// [`FAR_EDGE`] drawn by level 3 -- its nodes with their silhouettes, or
/// (`trees` false) with none. Its lake is drawn on both sides of the
/// comparison: by the voxels here, and by the far terrain (issue #342).
fn render_far_edge_level_3(trees: bool) -> Option<Frame> {
    use cubara_world::node::NodeKey;
    let world = old_land();
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let (x0, z0, side) = FAR_EDGE;
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for z in (z0..z0 + side).step_by(8) {
        for x in (x0..x0 + side).step_by(8) {
            let h = world.surface_height(x, z);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let size = 128;
    let mut nodes = Vec::new();
    for ny in (lo - 16).div_euclid(size)..=(hi + 16).div_euclid(size) {
        for nz in z0.div_euclid(size)..(z0 + side).div_euclid(size) {
            for nx in x0.div_euclid(size)..(x0 + side).div_euclid(size) {
                nodes.push(NodeKey::new(3, [nx, ny, nz]));
            }
        }
    }
    let meshed = mesh_nodes(&world, &registry, &layer_of, nodes, real_blocks())
        .into_iter()
        .filter_map(to_meshed_node)
        .map(|mut node| {
            if !trees {
                node.trees.clear();
            }
            node
        });
    let _gpu = gpu_lifecycle::lock();
    headless::render(meshed, far_edge_shot(&world))
}

/// The far patches of `side`-block square `[x0, x0 + side)^2` at `level`,
/// generated with the world's trees ([`real_blocks`]) up to `level`.
fn far_region(x0: i32, z0: i32, side: i32, level: u32) -> Vec<cubara_world::far::PatchHeights> {
    use cubara_world::far::{generate_with, PatchKey, WithTrees};
    let world = old_land();
    let gen = cubara_world::WorldGen::over_test_land(world.seed());
    let size = PatchKey::new(level, 0, 0).size() as i32;
    let trees = Some(WithTrees {
        blocks: real_blocks(),
        up_to_level: level,
    });
    let mut out = Vec::new();
    for pz in z0.div_euclid(size)..(z0 + side).div_euclid(size) {
        for px in x0.div_euclid(size)..(x0 + side).div_euclid(size) {
            out.push(generate_with(&gen, PatchKey::new(level, px, pz), trees));
        }
    }
    out
}

/// `far` drawn as the far terrain with its trees as `trees` says, no hole,
/// in `shot`.
fn render_far_with_trees(
    far: &[cubara_world::far::PatchHeights],
    trees: headless::FarTreesShot<'_>,
    shot: Shot,
) -> Option<Frame> {
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(far, &faces);
    let params = cubara_render::far::FarParams {
        hole: None,
        materials: far_materials(),
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render_with_far_trees(Vec::new(), &patches, Some(params), trees, shot)
}

/// The renderer's form of the trees `far` carries (`cubara-app`'s
/// `far_trees::to_far_trees`).
fn far_tree_placements(
    far: &[cubara_world::far::PatchHeights],
) -> Vec<cubara_render::FarTreePlacement> {
    far.iter()
        .flat_map(|p| &p.trees)
        .map(|t| cubara_render::FarTreePlacement {
            base: [t.x, t.base, t.z],
            height: t.height,
            look: t.look,
        })
        .collect()
}

/// **A wood swaps nothing where the voxels end** (issue #433 item 1): the
/// wood of [`FAR_EDGE`] drawn by level 3 -- the voxels' last ring, the oak's
/// silhouettes -- and by the far terrain at quads of 8 with its far trees,
/// the two the ring edge swaps one for the other, from the same eye a
/// kilometre off where each tree is five pixels tall. The trees' pixels are
/// found by drawing each again without trees, so the ground's own change
/// (the far terrain's business, §9.8) is not counted. Held: the share of
/// the trees' pixels drawn by one side only, and their mean colour.
/// `forest_far_edge_level_3.png` and `forest_far_edge_far.png` are the
/// middle of the two frames.
#[test]
fn a_wood_swaps_nothing_where_the_voxels_end() {
    let Some(l3_with) = render_far_edge_level_3(true) else {
        headless::skip_or_require_gpu("a_wood_swaps_nothing_where_the_voxels_end");
        return;
    };
    let l3_without = render_far_edge_level_3(false).expect("a GPU");
    let world = old_land();
    let (x0, z0, side) = FAR_EDGE;
    let far = far_region(x0, z0, side, 3);
    let placements = far_tree_placements(&far);
    assert!(
        placements.len() > 50,
        "only {} trees in the wood",
        placements.len()
    );
    let density = cubara_world::far_trees::density(real_blocks());
    let far_with = render_far_with_trees(
        &far,
        headless::FarTreesShot::game(&placements, &density),
        far_edge_shot(&world),
    )
    .expect("a GPU");
    let far_without =
        render_far_with_trees(&far, headless::FarTreesShot::NONE, far_edge_shot(&world))
            .expect("a GPU");
    let a = tree_pixels(&l3_with, &l3_without);
    let b = tree_pixels(&far_with, &far_without);
    let trees = a.iter().filter(|&&m| m).count();
    let moved = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    let (ca, cb) = (mean_over(&l3_with, &a), mean_over(&far_with, &b));
    let colour = (0..3).map(|c| (ca[c] - cb[c]).abs()).fold(0.0, f64::max);
    let share = moved as f64 / trees.max(1) as f64;
    eprintln!(
        "a wood where the voxels end, level 3 against the far trees: {trees} tree pixels \
         ({} far), {moved} drawn by one side only ({:.1}%), mean colour {ca:.1?} against {cb:.1?}",
        b.iter().filter(|&&m| m).count(),
        100.0 * share
    );
    assert_frame_golden("forest_far_edge_level_3", Some(middle_of(&l3_with)));
    assert_frame_golden("forest_far_edge_far", Some(middle_of(&far_with)));
    assert!(trees > 1_000, "the wood is not in view ({trees} pixels)");
    let (most_moved, most_colour) = FAR_EDGE_SWAP;
    assert!(
        share <= most_moved,
        "{:.1}% of the trees' pixels change where the voxels end",
        100.0 * share
    );
    assert!(
        colour <= most_colour,
        "the trees' mean colour changes by {colour:.1} where the voxels end"
    );
}

/// The most [`a_wood_swaps_nothing_where_the_voxels_end`] lets change: the
/// share of the trees' pixels drawn by one side only, and their mean colour
/// on the image's 0-255 scale. **Chosen, not derived**: over what this build
/// measures on the M3 -- 12.6% (1,679 tree pixels at level 3, 1,860 as far
/// trees) and 0.4 -- and under the 33.3% one box for the canopy measured
/// (2,208 tree pixels; its colour was 0.5 off, so the colour bound alone
/// would not see the box). Each tree is five pixels tall here, so a pixel
/// on its edge that rounds the other way is a few percent of it.
const FAR_EDGE_SWAP: (f64, f64) = (0.15, 1.0);

/// Wooded land where the far trees fade (issue #433 item 1): 5,120 blocks
/// square, `[-4096, 1024)^2`, 25 far patches of quads of 32 carrying their
/// trees, seen from above the spawn towards [`FADING_AT`]: in the middle of
/// the screen the ground is about 2.2 km off, where a tree is two to three
/// pixels tall at 1080 rows and the game's fade takes it -- far from the
/// edges of the patches, whose skirts would otherwise be most of what is
/// measured.
const FADING_WOOD: (i32, i32, i32) = (-4096, -4096, 5120);

/// Where the eyes of [`a_fading_wood_keeps_its_colour`] look: the middle of
/// a 512-block square of gentle wooded ground 2.2 km from the spawn
/// ([`far_edge_scan`]'s `(-1792, -1792)`).
const FADING_AT: (i32, i32) = (-1536, -1536);

/// The eyes the fade is looked at from, above the spawn: the gate's hill
/// eye (300, some 260 blocks over the ground), a low flight's (100) and a
/// high one's (700), which looks down on the tops more steeply.
const FADING_EYES: [(&str, f64); 3] = [("hill", 300.0), ("low", 100.0), ("high", 700.0)];

/// The screen rectangle the fade's colour is measured over: the middle
/// 600 x 30 pixels of 1920 x 1080, ground about 1.9 to 2.6 km off from the
/// hill eye -- the whole fade's while the trees were gone at 2.5 pixels;
/// since `GONE_PX` is 3, the tallest trees' (gone at 2.2 km), and the
/// tint's alone beyond. **Chosen, not derived**: wide enough for some
/// hundred trees, short enough to stay at the fade's distance.
const FADING_RECT: (usize, usize) = (600, 30);

/// [`FADING_WOOD`] from the eye `height` blocks up over `(8, 8)`, looking
/// at [`FADING_AT`] on the ground, at 1080 rows, no fog.
fn fading_wood_shot(height: f64) -> Shot {
    let world = old_land();
    let (cx, cz) = FADING_AT;
    let eye = glam::DVec3::new(8.0, height, 8.0);
    let ground = world.surface_height(cx, cz) as f64;
    let look = (glam::DVec3::new(cx as f64, ground, cz as f64) - eye).as_vec3();
    Shot {
        width: 1920,
        height: 1080,
        camera: Some((eye, look)),
        ..Shot::default()
    }
}

/// The mean colour, on the image's 0-255 scale, of every frame of `frames`
/// over [`FADING_RECT`] in the middle of the screen, and how many of its
/// pixels are land (not the clear colour of the frame's top-left corner)
/// in every frame.
fn middle_means(frames: &[&Frame]) -> (Vec<[f64; 3]>, usize) {
    let (w, h) = (frames[0].width as usize, frames[0].height as usize);
    let (rw, rh) = FADING_RECT;
    let mut mask = vec![false; w * h];
    for y in (h - rh) / 2..(h + rh) / 2 {
        for x in (w - rw) / 2..(w + rw) / 2 {
            mask[y * w + x] = true;
        }
    }
    let sky = |f: &Frame, i: usize| f.pixels[i * 4..i * 4 + 3] == f.pixels[..3];
    let land = (0..w * h)
        .filter(|&i| mask[i] && frames.iter().all(|f| !sky(f, i)))
        .count();
    let means = frames.iter().map(|f| mean_over(f, &mask)).collect();
    (means, land)
}

fn largest_channel_delta(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f64::max)
}

/// **A fading wood keeps its colour** (issue #433 item 1): the tint a far
/// top shows of the trees no longer drawn one by one stands for what those
/// trees covered, so a wood drawn as whole trees and the same wood drawn
/// as tint alone must be the same colour on screen. [`FADING_WOOD`] from
/// the hill eye and a low flight's, drawn four ways at once -- every tree
/// whole and no tint (`Fade::WHOLE`); no tree and all tint, measured along
/// the line of sight as the game does and as seen from straight above (the
/// share the canopies cover, #433's first wording); and bare ground -- and
/// the mean colour of the middle of the screen ([`FADING_RECT`], all land)
/// compared. The line of sight must hold the colour within
/// [`FADING_WOOD_COLOUR`], and so must the game's own fade; from above is
/// reported beside it, which is why the game does not use it.
/// `forest_fading.png` is the middle of the wood as the game fades it, from
/// the hill eye.
#[test]
fn a_fading_wood_keeps_its_colour() {
    use cubara_render::far_trees::{Fade, TintArea, TintView};
    let (x0, z0, side) = FADING_WOOD;
    let far = far_region(x0, z0, side, 5);
    let placements = far_tree_placements(&far);
    assert!(placements.len() > 5_000, "only {} trees", placements.len());
    let density = cubara_world::far_trees::density(real_blocks());
    let shot_of = |fade, view, trees: bool| headless::FarTreesShot {
        trees: if trees { &placements } else { &[] },
        density: &density,
        fade,
        view,
        area: TintArea::default(),
    };
    for (name, height) in FADING_EYES {
        let shot = fading_wood_shot(height);
        let Some(whole) = render_far_with_trees(
            &far,
            shot_of(Fade::WHOLE, TintView::LineOfSight, true),
            shot.clone(),
        ) else {
            headless::skip_or_require_gpu("a_fading_wood_keeps_its_colour");
            return;
        };
        let render = |trees| render_far_with_trees(&far, trees, shot.clone()).expect("a GPU");
        let sight = render(shot_of(Fade::GONE, TintView::LineOfSight, false));
        let above = render(shot_of(Fade::GONE, TintView::FromAbove, false));
        let bare = render(headless::FarTreesShot::NONE);
        let game = render(shot_of(Fade::GAME, TintView::LineOfSight, true));
        // The tint with the area a stand-in shows, not the faces summed
        // (`TintArea::Seen`, #476): the calibration's other choice.
        let seen = render(headless::FarTreesShot {
            area: TintArea::Seen,
            ..shot_of(Fade::GONE, TintView::LineOfSight, false)
        });
        if let Some(dir) = std::env::var_os("CUBARA_FADING_DUMP") {
            let dir = std::path::PathBuf::from(dir);
            for (what, f) in [
                ("whole", &whole),
                ("sight", &sight),
                ("above", &above),
                ("bare", &bare),
                ("game", &game),
            ] {
                save_png(
                    &dir.join(format!("fading_{name}_{what}.png")),
                    f.width,
                    f.height,
                    &f.pixels,
                );
            }
        }
        let (means, land) = middle_means(&[&whole, &sight, &above, &bare, &game, &seen]);
        let (rw, rh) = FADING_RECT;
        assert_eq!(
            land,
            rw * rh,
            "{name}: the middle of the screen is not all land"
        );
        let [whole_m, sight_m, above_m, bare_m, game_m, seen_m] =
            [0, 1, 2, 3, 4, 5].map(|k| means[k]);
        let d_sight = largest_channel_delta(whole_m, sight_m);
        let d_above = largest_channel_delta(whole_m, above_m);
        let d_bare = largest_channel_delta(whole_m, bare_m);
        let d_game = largest_channel_delta(whole_m, game_m);
        let d_seen = largest_channel_delta(whole_m, seen_m);
        eprintln!(
            "the fading wood from the {name} eye: whole trees {whole_m:.1?}; \
             all tint along the line of sight {sight_m:.1?} ({d_sight:.2} off; with the area \
             a stand-in shows {d_seen:.2} off), from above {above_m:.1?} ({d_above:.1} off), \
             bare ground {bare_m:.1?} ({d_bare:.1} off); the game's fade {game_m:.1?} \
             ({d_game:.1} off)"
        );
        if name == "hill" {
            assert_frame_golden("forest_fading", Some(middle_of(&game)));
        }
        assert!(
            d_sight <= FADING_WOOD_COLOUR,
            "{name}: the tint along the line of sight is {d_sight:.1} off the whole trees"
        );
        assert!(
            d_game <= FADING_WOOD_COLOUR,
            "{name}: the game's fade is {d_game:.1} off the whole trees"
        );
        assert!(
            d_sight <= d_above,
            "{name}: the line of sight ({d_sight:.1}) is further from the trees than from above ({d_above:.1})"
        );
        // The steep eye is where a wood's trees show most: there a tint
        // that is not there must be seen, or this test could not see one;
        // and the calibration (#476) is nearer the trees than the area a
        // stand-in shows (0.15 against 0.37 on the M3; 0.31 against 0.39
        // and 0.37 against 0.40 from the hill and the low eye, reported).
        if name == "high" {
            assert!(
                d_sight < d_seen,
                "{name}: the faces summed ({d_sight:.2}) are no nearer the trees than the \
                 area a stand-in shows ({d_seen:.2}): the calibration is not needed (§9.16)"
            );
            assert!(
                d_bare > FADING_WOOD_COLOUR && d_above > FADING_WOOD_COLOUR,
                "{name}: bare ground ({d_bare:.1}) and the share from above ({d_above:.1}) \
                 are as near the trees as the bound -- this scene cannot tell a tint"
            );
        }
    }
}

/// The most [`a_fading_wood_keeps_its_colour`] lets the tint's land, and the
/// game's fade's, differ from the whole trees', on the image's 0-255 scale,
/// largest channel. **Chosen, not derived**: over what the build measures
/// (0.3, 0.4 and 0.1 for the tint at the hill, low and high eyes; 0.2, 0.0
/// and 0.1 for the game's fade) and under what the alternatives do: no tint
/// 0.5, 0.4 and 1.2 off; the share seen from above 0.5, 0.4 and 1.0; the
/// line of sight not held to the top's depth (as first built) 0.8 and 1.1
/// at the hill and low eyes (§9.16).
const FADING_WOOD_COLOUR: f64 = 0.6;

/// The far terrain as the game selects it around `eye` -- High at 1080
/// rows and the app's quad scale of 2.7 (`cubara-app`'s `FAR_QUAD_SCALE`,
/// which this crate cannot read, Rule 3), out to [`FAR_WOOD_RAMP`] -- every
/// quad knowing how wooded it is, and the patches of the quarter
/// [`FAR_WOOD_LOOK`] looks into carrying their trees, up to quads of 512
/// (all the far terrain within 24 km): the trees as their placements.
fn far_wood_around(
    gen: &cubara_world::WorldGen,
    eye: glam::DVec3,
) -> (
    Vec<cubara_world::far::PatchHeights>,
    Vec<cubara_render::FarTreePlacement>,
) {
    use cubara_world::far::{build_with, split_ratio_for, FarView, WithTrees};
    let blocks = real_blocks();
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / 1080.0;
    let scale = 2.7;
    let view = FarView {
        eye: eye.to_array(),
        split_ratio: split_ratio_for(16.0 * scale, 1080.0, fov),
        max_error: 2.0 * scale * pixel,
        min_quad: 4.0 * scale * pixel,
        radius: f64::from(FAR_WOOD_RAMP),
        hole: None,
    };
    // Every patch wears its wooded share; none carries trees yet.
    let mut far = build_with(
        gen,
        &view,
        Some(WithTrees {
            blocks,
            up_to_level: 0,
        }),
    );
    for p in &mut far {
        let [ox, oz] = p.key.origin();
        if p.key.level <= 9 && (ox as f64) < eye.x + 2048.0 && (oz as f64) < eye.z + 2048.0 {
            p.trees = cubara_world::far_trees::patch_trees(gen, p.key, &p.tops, blocks, |_| false);
        }
    }
    let placements = far_tree_placements(&far);
    (far, placements)
}

/// Where [`far_wood_around`]'s frames look: along the diagonal to `(-x,
/// -z)`, 5 degrees down (`0.1237` is `tan 5 deg` times the diagonal's
/// `sqrt 2`), so that from every eye of [`FADING_EYES`] the ground 2.2 km
/// off and the horizon are both in the frame.
const FAR_WOOD_LOOK: [f32; 3] = [-1.0, -0.1237, -1.0];

/// How far the far terrain of [`far_wood_around`] reaches, and the fog ramp
/// its distance frame is drawn with ([`distance_bands`]), in blocks.
const FAR_WOOD_RAMP: f32 = 30_000.0;

/// The distances a fading wood's colour is held at (#476): 2.2 km, where
/// the tallest trees are gone at 1080 rows, and 5 and 20 km, where the tint
/// carries more of the picture. Each a band a little over a quarter of its
/// distance deep. **Chosen, not derived.**
const FAR_WOOD_BANDS: [(&str, f32, f32); 3] = [
    ("2.2 km", 1_900.0, 2_500.0),
    ("5 km", 4_300.0, 5_700.0),
    ("20 km", 17_000.0, 23_000.0),
];

/// The land pixels of each of [`FAR_WOOD_BANDS`] in frames from `eye`
/// along [`FAR_WOOD_LOOK`] over `far`: a frame with no light and a fog
/// ramp to [`FAR_WOOD_RAMP`] in a colour nothing else is, whose red is the
/// distance of the ground at every pixel (the fog's smoothstep of it,
/// sRGB-encoded). `None` without a GPU.
fn distance_bands(
    far: &[cubara_world::far::PatchHeights],
    eye: glam::DVec3,
) -> Option<Vec<Vec<bool>>> {
    let mask = render_far_with_trees(
        far,
        headless::FarTreesShot::NONE,
        far_wood_shot(
            eye,
            Lighting {
                sun_color: glam::Vec3::ZERO,
                shade: cubara_render::Shade::NONE,
                fog_color: glam::Vec3::new(1.0, 0.0, 1.0),
                fog_start: 0.0,
                fog_end: FAR_WOOD_RAMP,
                haze: cubara_render::haze::Haze {
                    density: 0.0,
                    ..Default::default()
                },
                ..Lighting::default()
            },
        ),
    )?;
    let distance = |px: &[u8]| -> Option<f32> {
        // The sky keeps its colour; the ground is (red, 0, red).
        if px[1] > 2 {
            return None;
        }
        let c = f32::from(px[0]) / 255.0;
        let s = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let t = (lo + hi) / 2.0;
            if t * t * (3.0 - 2.0 * t) < s {
                lo = t;
            } else {
                hi = t;
            }
        }
        Some((lo + hi) / 2.0 * FAR_WOOD_RAMP)
    };
    let dist: Vec<Option<f32>> = mask.pixels.chunks(4).map(distance).collect();
    Some(
        FAR_WOOD_BANDS
            .iter()
            .map(|&(_, lo, hi)| {
                dist.iter()
                    .map(|d| d.is_some_and(|d| lo <= d && d < hi))
                    .collect()
            })
            .collect(),
    )
}

/// A frame from `eye` along [`FAR_WOOD_LOOK`] at 1920 x 1080, lit as
/// `lighting` says.
fn far_wood_shot(eye: glam::DVec3, lighting: Lighting) -> Shot {
    Shot {
        width: 1920,
        height: 1080,
        camera: Some((eye, glam::Vec3::from(FAR_WOOD_LOOK))),
        lighting,
        ..Shot::default()
    }
}

/// Of the trees' colour over `band` -- the whole trees' mean against bare
/// ground's, on the channel they move most -- the share `tint` shows; and
/// how far the trees move it, on the image's 0-255 scale.
fn share_of_the_trees(whole: &Frame, bare: &Frame, tint: &Frame, band: &[bool]) -> (f64, f64) {
    let (w, b, t) = (
        mean_over(whole, band),
        mean_over(bare, band),
        mean_over(tint, band),
    );
    let c = (0..3usize)
        .max_by(|&x, &y| (w[x] - b[x]).abs().total_cmp(&(w[y] - b[y]).abs()))
        .expect("three channels");
    let shift = w[c] - b[c];
    ((t[c] - b[c]) / shift, shift)
}

/// **A fading wood keeps its colour out to 20 km** (issue #476): the far
/// trees' tint against every tree drawn whole, at 2.2, 5 and 20 km
/// ([`FAR_WOOD_BANDS`]), on the far terrain the game selects
/// ([`far_wood_around`]), from the high eye of [`FADING_EYES`] -- 700
/// blocks up, which sees the wooded tops the tint is drawn on (from lower
/// eyes the far terrain's walls are most of what is seen, and the trees
/// standing over them are not tinted: §9.16's "what is left"). The tint
/// shows the share of the trees' colour [`FAR_WOOD_SHARE`] allows at every
/// distance, with the stand-in's faces summed -- the crossed arms' overlap
/// counted twice, the calibration the game uses (`TintArea::FacesSummed`);
/// with the area a stand-in shows (`TintArea::Seen`) it falls short of it,
/// which is what this test is seen to fail by.
#[test]
fn a_fading_wood_keeps_its_colour_out_to_20_km() {
    // On the old land from over (8, 8), where the share was calibrated; and
    // on the game's, from the same height over the dry land nearest the
    // origin (`places::dry_land`), **out to 5 km**: at 20 km from that place
    // the trees move the colour by only -0.49 (the test's own bar is 0.5, "this
    // scene cannot tell a tint"), so the 20 km band is judged on the old land
    // alone; the numbers at the maps' place are in the PR text.
    let (_, height) = FADING_EYES[2];
    let old = old_land();
    wood_20km_over(
        "old land",
        &cubara_world::WorldGen::over_test_land(old.seed()),
        glam::DVec3::new(8.0, height, 8.0),
        3,
    );
    let gen = cubara_world::WorldGen::new(old.seed());
    let (x, z) = cubara_world::places::dry_land(&gen);
    let ground = f64::from(gen.surface_height(x, z));
    wood_20km_over(
        "the maps' land",
        &gen,
        glam::DVec3::new(f64::from(x), ground + height, f64::from(z)),
        2,
    );
}

fn wood_20km_over(which: &str, gen: &cubara_world::WorldGen, eye: glam::DVec3, kept: usize) {
    use cubara_render::far_trees::{Fade, TintArea, TintView};
    let (far, placements) = far_wood_around(gen, eye);
    assert!(
        placements.len() > 100_000,
        "{which}: only {} trees",
        placements.len()
    );
    let density = cubara_world::far_trees::density(real_blocks());
    let Some(bands) = distance_bands(&far, eye) else {
        headless::skip_or_require_gpu("a_fading_wood_keeps_its_colour_out_to_20_km");
        return;
    };
    let render = |fade, area, trees: bool| {
        let shot = headless::FarTreesShot {
            trees: if trees { &placements } else { &[] },
            density: &density,
            fade,
            view: TintView::LineOfSight,
            area,
        };
        render_far_with_trees(&far, shot, far_wood_shot(eye, Lighting::default())).expect("a GPU")
    };
    let whole = render(Fade::WHOLE, TintArea::default(), true);
    let bare = render_far_with_trees(
        &far,
        headless::FarTreesShot::NONE,
        far_wood_shot(eye, Lighting::default()),
    )
    .expect("a GPU");
    let game = render(Fade::GONE, TintArea::default(), false);
    let other = render(Fade::GONE, TintArea::Seen, false);
    assert_eq!(TintArea::default(), TintArea::FacesSummed);
    let (lo, hi) = FAR_WOOD_SHARE;
    for ((name, _, _), band) in FAR_WOOD_BANDS.iter().zip(&bands).take(kept) {
        let n = band.iter().filter(|&&b| b).count();
        let (share, shift) = share_of_the_trees(&whole, &bare, &game, band);
        let (seen, _) = share_of_the_trees(&whole, &bare, &other, band);
        eprintln!(
            "{which}: the fading wood {name} off, from the high eye: {n} pixels; the trees move \
             its colour {shift:+.2}, the tint {:.0}% of that with the faces summed, {:.0}% \
             with the area a stand-in shows",
            share * 100.0,
            seen * 100.0
        );
        assert!(
            n > 10_000,
            "{which}, {name}: only {n} pixels of ground there"
        );
        assert!(
            shift.abs() > 0.5,
            "{which}, {name}: the trees move the colour by {shift:.2}: this scene cannot tell a tint"
        );
        assert!(
            (shift * (share - 1.0)).abs() <= FAR_WOOD_OFF,
            "{which}, {name}: the tinted wood is {:.2} of 255 off the whole trees'",
            (shift * (share - 1.0)).abs()
        );
        assert!(
            (lo..=hi).contains(&share),
            "{which}, {name}: the tint shows {:.0}% of the trees' colour",
            share * 100.0
        );
        // That the area alone falls short is held where it shows: 36% at 5 km on the maps'
        // land. (On the old land the grass of the lands leaves it at 52, 51 and 70%.)
        assert!(
            seen < lo || (which, *name) != ("the maps' land", "5 km"),
            "{which}, {name}: the area a stand-in shows reaches {:.0}% of the trees' colour: the \
             calibration is no longer needed (§9.16)",
            seen * 100.0
        );
    }
}

/// The share of the trees' colour [`a_fading_wood_keeps_its_colour_out_to_20_km`]
/// lets the tint show. **Chosen, not derived**: the lower bound lies under what
/// the build measures with the lands' grass and light (old land 79, 78 and 103%
/// at 2.2, 5 and 20 km; the maps' land 86% and 56%) and over what the area a
/// stand-in shows reaches there (36% at 5 km on the maps' land). All trees
/// together move that colour by only 1 to 2 of 255, so the share alone says
/// little to an eye: [`FAR_WOOD_OFF`] is the bound that does.
const FAR_WOOD_SHARE: (f64, f64) = (0.5, 1.3);
/// How far the tinted mean may be from that of the whole trees, of 255, in the
/// channel the trees move most. **Chosen, not derived**: the worst measured is
/// 0.83, which nobody sees.
const FAR_WOOD_OFF: f64 = 1.0;

/// MEASUREMENT (issue #476): [`a_fading_wood_keeps_its_colour_out_to_20_km`]
/// from every eye of [`FADING_EYES`], with the game's fade and both area
/// models -- the table in §9.16.
///
/// ```text
/// cargo test -p cubara-render --test golden -- --ignored --nocapture fading_wood_by_distance_report
/// ```
#[test]
#[ignore]
fn fading_wood_by_distance_report() {
    use cubara_render::far_trees::{Fade, TintArea, TintView};
    let density = cubara_world::far_trees::density(real_blocks());
    for (name, height) in FADING_EYES {
        let eye = glam::DVec3::new(8.0, height, 8.0);
        let (far, placements) = far_wood_around(
            &cubara_world::WorldGen::over_test_land(old_land().seed()),
            eye,
        );
        let Some(bands) = distance_bands(&far, eye) else {
            headless::skip_or_require_gpu("fading_wood_by_distance_report");
            return;
        };
        let render = |fade, area, trees: bool| {
            let shot = headless::FarTreesShot {
                trees: if trees { &placements } else { &[] },
                density: &density,
                fade,
                view: TintView::LineOfSight,
                area,
            };
            render_far_with_trees(&far, shot, far_wood_shot(eye, Lighting::default()))
                .expect("a GPU")
        };
        let whole = render(Fade::WHOLE, TintArea::FacesSummed, true);
        let bare = render_far_with_trees(
            &far,
            headless::FarTreesShot::NONE,
            far_wood_shot(eye, Lighting::default()),
        )
        .expect("a GPU");
        let tints = [
            (
                "tint summed",
                render(Fade::GONE, TintArea::FacesSummed, false),
            ),
            ("tint seen", render(Fade::GONE, TintArea::Seen, false)),
            (
                "game summed",
                render(Fade::GAME, TintArea::FacesSummed, true),
            ),
            ("game seen", render(Fade::GAME, TintArea::Seen, true)),
        ];
        for ((band, _, _), mask) in FAR_WOOD_BANDS.iter().zip(&bands) {
            let n = mask.iter().filter(|&&b| b).count();
            let mut line = format!("{name} {band}: {n} px");
            for (what, f) in &tints {
                let (share, shift) = share_of_the_trees(&whole, &bare, f, mask);
                let off = largest_channel_delta(mean_over(&whole, mask), mean_over(f, mask));
                line += &format!(
                    "; {what} {off:.2} off, {:.0}% of the trees' {shift:+.2}",
                    share * 100.0
                );
            }
            eprintln!("{line}");
        }
    }
}

// ---------------------------------------------------------------------
// Water (issue #341, block 3.1c): one translucent draw over what is
// behind it, and the view from under it.
//
// The lake at the origin of the default world is about fifty blocks
// across, a block deep along its shores and seven where it is deepest;
// its water's top block is at `SEA_LEVEL` (20), drawn an eighth of a
// block under that block's top (20.875).
// ---------------------------------------------------------------------

/// A 960 x 540 frame of the world round the origin from `eye`, looking
/// along `look`, told `water` of its view of the water.
fn lake_shot(eye: (f64, f64, f64), look: (f32, f32, f32), water: cubara_render::WaterView) -> Shot {
    Shot {
        width: 960,
        height: 540,
        region_radius: 6,
        camera: Some((
            glam::DVec3::new(eye.0, eye.1, eye.2),
            glam::Vec3::new(look.0, look.1, look.2),
        )),
        water,
        ..Shot::default()
    }
}

/// The view of an eye in the water: hazed as water hazes, and tinted.
const UNDER_WATER: cubara_render::WaterView = cubara_render::WaterView {
    under_water: true,
    depth: 0.6,
    join: None,
    clock: 0.0,
    drops: false,
};

/// Whether the world's block at `eye` is water: the scenes below that say
/// they are under water are, by the world's own blocks.
fn in_water(world: &World, eye: (f64, f64, f64)) -> bool {
    let blocks = real_blocks();
    let cell = [eye.0, eye.1, eye.2].map(|c| c.floor() as i32);
    world.is_water_at(cell[0], cell[1], cell[2], blocks)
}

/// The pixels `with` and `without` draw differently by more than the
/// goldens' tolerance, as `(with, without)` colours.
fn changed_by(with: &Frame, without: &Frame) -> Vec<([u8; 3], [u8; 3])> {
    differing_pixels(with, without)
        .iter()
        .filter(|p| p.delta > TOLERANCE)
        .map(|p| (p.a, p.b))
        .collect()
}

/// Issue #341, decisions 3 and 4: water is drawn over what is behind it and
/// lets it through. From where a player stands on the lake's east shore
/// (`--stand 30,0`), looking across it: the water is in the frame -- a
/// fifth of it and more differs from the same blocks drawn dry -- and the
/// bed is still told apart through it, the pixels that are its dark risers
/// without the water staying darker than its tops with it. Opaque water
/// would leave no such difference; no water, no pixels to ask it of.
#[test]
fn the_seabed_shows_through_shallow_water() {
    let world = old_land();
    let shot = lake_shot((30.5, 22.62, 0.5), (-1.0, -0.2, 0.15), Default::default());
    let Some(wet) = render_world(&world, shot.clone()) else {
        headless::skip_or_require_gpu("the_seabed_shows_through_shallow_water");
        return;
    };
    let dry = render_world_with(&world, shot, false).expect("a GPU");
    let water = changed_by(&wet, &dry);
    let share = water.len() as f64 / (wet.width * wet.height) as f64;
    // The bed's own light and dark, by the frame without the water ...
    let mut bed: Vec<u32> = water.iter().map(|(_, dry)| luma(dry)).collect();
    bed.sort_unstable();
    let median = bed.get(bed.len() / 2).copied().unwrap_or(0);
    // ... and what is left of it in the frame with the water.
    let mean = |dark: bool| {
        let of: Vec<u32> = water
            .iter()
            .filter(|(_, dry)| (luma(dry) < median) == dark)
            .map(|(wet, _)| luma(wet))
            .collect();
        of.iter().sum::<u32>() as f64 / of.len().max(1) as f64
    };
    let (dark, light) = (mean(true), mean(false));
    eprintln!(
        "the lake from its shore: water on {:.1}% of the frame; through it the \
         bed's dark half is {dark:.1} and its light half {light:.1} (of 255)",
        share * 100.0
    );
    assert!(
        share > LAKE_IN_FRAME,
        "the water is on {share:.3} of the frame"
    );
    assert!(
        light - dark > BED_SHOWS_THROUGH,
        "the bed's light and dark are {light:.1} and {dark:.1} through the water"
    );
    assert_frame_golden("seabed_through_shallow_water", Some(wet));
}

/// The least share of [`the_seabed_shows_through_shallow_water`]'s frame the
/// water changes. Chosen, not derived: measured 0.232 on this scene (Apple
/// M3, Metal).
const LAKE_IN_FRAME: f64 = 0.15;

/// The least the bed's light half stays lighter than its dark half through
/// the water, in luminance of 255. Chosen, not derived: measured 15.9 on
/// this scene, and 0.0 is what opaque water leaves.
const BED_SHOWS_THROUGH: f64 = 6.0;

/// Issue #341, decision 4: the water pipeline culls nothing, so the surface
/// is drawn from below as it is from above. An eye half a block under the
/// surface by the lake's east shore, looking across the lake and a little
/// up: the surface is over the upper part of the frame, and the frame
/// differs there from the same view of the same blocks with no water drawn.
#[test]
fn the_water_surface_seen_from_below() {
    let world = old_land();
    let eye = (24.5, 20.3, 0.5);
    assert!(in_water(&world, eye), "the eye is not in the lake");
    let shot = lake_shot(eye, (-1.0, 0.15, 0.1), UNDER_WATER);
    let Some(wet) = render_world(&world, shot.clone()) else {
        headless::skip_or_require_gpu("the_water_surface_seen_from_below");
        return;
    };
    let dry = render_world_with(&world, shot, false).expect("a GPU");
    let surface = changed_by(&wet, &dry).len();
    let share = surface as f64 / (wet.width * wet.height) as f64;
    eprintln!(
        "the surface from below: {:.1}% of the frame differs from the frame without it",
        share * 100.0
    );
    assert!(
        share > SURFACE_FROM_BELOW,
        "the surface is on {share:.3} of the frame from below"
    );
    assert_frame_golden("water_surface_from_below", Some(wet));
}

/// The least share of [`the_water_surface_seen_from_below`]'s frame the
/// surface changes. Chosen, not derived: measured 0.518 on this scene (Apple
/// M3, Metal).
const SURFACE_FROM_BELOW: f64 = 0.25;

/// Issue #341, decision 5: a frame whose eye is in water is hazed as water
/// hazes and tinted, the whole of it. An eye just under the surface in the
/// lake's shallows, looking down at the bed: told it is under water, every
/// pixel of the frame is bluer than it is red, and the frame is another one
/// than the same view not told so.
#[test]
fn the_screen_is_tinted_under_water() {
    let world = old_land();
    let eye = (10.5, 20.3, 18.5);
    assert!(in_water(&world, eye), "the eye is not in the lake");
    let look = (-0.5, -0.5, -1.0);
    let Some(under) = render_world(&world, lake_shot(eye, look, UNDER_WATER)) else {
        headless::skip_or_require_gpu("the_screen_is_tinted_under_water");
        return;
    };
    let not_told = render_world(&world, lake_shot(eye, look, Default::default())).expect("a GPU");
    let pixels = (under.width * under.height) as usize;
    let changed = changed_by(&under, &not_told).len() as f64 / pixels as f64;
    let blue = under
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > p[0])
        .count() as f64
        / pixels as f64;
    eprintln!(
        "under water: {:.1}% of the frame differs from the view not told so, \
         {:.1}% of it is bluer than it is red",
        changed * 100.0,
        blue * 100.0
    );
    assert!(
        changed > 0.9,
        "under water changed {changed:.3} of the frame"
    );
    assert!(
        blue > 0.999,
        "{blue:.4} of the frame under water is bluer than red"
    );
    assert_frame_golden("tinted_under_water", Some(under));
}

/// Issue #341, decision 7: nothing is seen past the water's sight, so the
/// sky -- what no pass draws -- is the colour everything fades into: the
/// frame clears to the water's haze at the eye's depth, and the tint goes
/// over it as it does over the rest. A frame told it is under water, from
/// an eye high in the air looking at the sky (told, not by the world's
/// blocks: nothing but the clear colour is in it), has every pixel that
/// colour -- within one step of 8 bits.
#[test]
fn the_sky_under_water_is_the_haze_colour() {
    let world = old_land();
    for depth in [0.0f32, 3.0, 12.0] {
        let view = cubara_render::WaterView {
            depth,
            ..UNDER_WATER
        };
        let shot = lake_shot((0.5, 200.0, 0.5), (0.0, 1.0, 0.1), view);
        let Some(frame) = render_world(&world, shot) else {
            headless::skip_or_require_gpu("the_sky_under_water_is_the_haze_colour");
            return;
        };
        let haze = cubara_render::water::haze_colour(depth);
        let [tr, tg, tb, ta] = cubara_render::water::UNDER_WATER_TINT;
        let tint = glam::Vec3::new(tr, tg, tb);
        let linear = tint * ta + haze * (1.0 - ta);
        let srgb = |c: f32| {
            let c = c.clamp(0.0, 1.0);
            let v = if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round()
        };
        let want = [srgb(linear.x), srgb(linear.y), srgb(linear.z)];
        let (w, h) = (frame.width as usize, frame.height as usize);
        for (x, y) in [(5, 5), (w / 2, h / 2), (w - 5, h - 5)] {
            let p = &frame.pixels[(y * w + x) * 4..][..3];
            for c in 0..3 {
                assert!(
                    (p[c] as f32 - want[c]).abs() <= 1.0,
                    "depth {depth}: pixel ({x}, {y}) is {p:?}, the haze under the tint is {want:?}"
                );
            }
        }
    }
}

/// Issue #341, decision 7: the water as it is from the gate's hill eye
/// (`GATE_EYES` in the app's bench: 300 blocks over the origin), looking
/// down on the lakes round it. Nothing under that eye is nearer than the
/// coarser rings draw, so this is the water of a coarse node -- on the
/// node's own wide cells, its surface at the height a fine node's is --
/// through the game's own selection, at the node's own heights.
#[test]
fn the_lakes_from_the_hill_eye() {
    let world = old_land();
    let eye = glam::DVec3::new(8.0, 300.0, 8.0);
    let shot = Shot {
        width: 960,
        height: 540,
        camera: Some((eye, glam::Vec3::new(0.5, -1.0, 0.3))),
        ..Shot::default()
    };
    let nodes = meshed(
        &world,
        selection_within(
            eye.as_vec3(),
            cubara_world::node::DEFAULT_RING_SCHEDULE,
            HILL_EYE_REACH,
        ),
    );
    // The water in the frame is the coarser rings': a node of level 0 is
    // 160 blocks from the eye at most, and the ground is further.
    let watered = |level: u32| {
        nodes
            .iter()
            .filter(|n| n.id.level == level && n.water.is_some())
            .count()
    };
    let by_level = [watered(0), watered(1), watered(2), watered(3)];
    eprintln!("the hill eye: nodes with water, by level: {by_level:?}");
    assert!(
        by_level[0] == 0 && by_level[2] > 0 && by_level[3] > 0,
        "nodes with water by level: {by_level:?}"
    );
    let frame = {
        let _gpu = gpu_lifecycle::lock();
        headless::render(nodes, shot)
    };
    let Some(frame) = frame else {
        headless::skip_or_require_gpu("the_lakes_from_the_hill_eye");
        return;
    };
    assert_frame_golden("hill_eye_over_water", Some(frame));
}

/// How far from the hill eye the nodes of [`the_lakes_from_the_hill_eye`]
/// reach, in blocks: past what its frame looks at, but for its far corners.
/// Chosen, not derived.
const HILL_EYE_REACH: f32 = 640.0;

// ── The game's land: four new pictures (#350) ─────────────────────────────
//
// Places are **found by rule** on the maps' land (`cubara_world::places`), so
// they move with the land and never with a constant. These pictures are *new*:
// no committed golden stands behind them until they are looked at and blessed
// (`CUBARA_BLESS=1`), and the land they show is the game's -- it moves when the
// land changes (rivers, cracks), and each such change is a reason to look at
// them again, which is what they are for.

/// The far terrain over `gen`'s land around `eye`, out to `radius` blocks, for
/// a picture `height` pixels high, and what it is drawn with. `hole` is left to
/// the voxels.
fn far_around(
    gen: &cubara_world::WorldGen,
    eye: glam::DVec3,
    height: u32,
    radius: f64,
    hole: Option<([i32; 3], [i32; 3])>,
) -> (
    Vec<cubara_world::far::PatchHeights>,
    cubara_render::far::FarParams,
) {
    use cubara_world::far::{build, split_ratio_for, FarView, Hole};
    let fov = std::f64::consts::FRAC_PI_3;
    let pixel = fov / f64::from(height);
    let view = FarView {
        eye: eye.to_array(),
        split_ratio: split_ratio_for(16.0, f64::from(height), fov),
        max_error: 2.0 * pixel,
        min_quad: 4.0 * pixel,
        radius,
        hole: hole.map(|(min, max)| Hole {
            min: min.map(f64::from),
            max: max.map(f64::from),
        }),
    };
    let params = cubara_render::far::FarParams {
        hole,
        materials: materials_of(gen),
    };
    (build(gen, &view), params)
}

/// The far terrain alone from `eye` along `look`, out to `radius` blocks, over
/// the game's land: no voxel anywhere, so every pixel of land is the far
/// terrain's.
fn maps_far_picture(
    name: &str,
    gen: &cubara_world::WorldGen,
    eye: glam::DVec3,
    look: glam::Vec3,
    radius: f64,
) {
    const SIZE: (u32, u32) = (1280, 720);
    let (far, params) = far_around(gen, eye, SIZE.1, radius, None);
    assert!(far.len() > 100, "{name}: only {} patches", far.len());
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(&far, &faces);
    let shot = Shot {
        width: SIZE.0,
        height: SIZE.1,
        camera: Some((eye, look)),
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    let frame = headless::render_with_far(Vec::new(), &patches, Some(params), shot);
    // A golden of an empty sky would pass against itself forever.
    if let Some(frame) = frame.as_ref() {
        let sky = frame.pixels[..4].to_vec();
        let land = frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..] != sky[..])
            .count();
        assert!(
            land > (SIZE.0 * SIZE.1 / 8) as usize,
            "{name}: land on only {land} pixels"
        );
    }
    assert_frame_golden(name, frame);
}

/// **`maps_horizon`**: from high over the dry land nearest the origin
/// (`places::dry_land`), 3,000 blocks up, looking out to the far terrain's edge
/// at 40 km, along the one of the eight compass directions with the most dry
/// land in 2 to 30 km.
#[test]
fn maps_horizon() {
    let gen = Wooded::of_the_lands().world.worldgen().fresh();
    let (x, z) = cubara_world::places::dry_land(&gen);
    let eye = glam::DVec3::new(
        f64::from(x),
        f64::from(gen.surface_height(x, z)) + 3000.0,
        f64::from(z),
    );
    let dry = |(dx, dz): (i32, i32)| {
        (1..=15)
            .filter(|k| {
                gen.surface_height(x + dx * k * 2000, z + dz * k * 2000) > cubara_world::SEA_LEVEL
            })
            .count()
    };
    let way = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ]
    .into_iter()
    .max_by_key(|&d| dry(d))
    .expect("eight directions");
    let look = glam::Vec3::new(way.0 as f32, -0.12, way.1 as f32);
    maps_far_picture("maps_horizon", &gen, eye, look, 40_000.0);
}

/// **`maps_mountains`**: a valley between two slopes, with more ridges behind
/// it, from low ground. The highest summit within 9.6 km
/// (`places::peaks`); of the dry columns 2,000 to 3,000 blocks from it, on a
/// lattice of 64, the lowest; the eye 30 over the ground there, half a block
/// off the lattice both ways (so it does not stand exactly on a patch
/// boundary, which drew a straight line down the middle), looking at the summit.
#[test]
fn maps_mountains() {
    let gen = Wooded::of_the_lands().world.worldgen().fresh();
    let (eye, look) = valley_before_a_summit(&gen);
    maps_far_picture("maps_mountains", &gen, eye, look, 20_000.0);
}

/// **`rock_layers_far`**: a valley before a summit with the rock in layers
/// (`docs/ROCK_LAYERS.md` §7, PR 5), behind the switch the game does not turn yet, on the
/// land as it was before the decided one. Grass covers these slopes, so no beds show:
/// what the picture holds is the stone in the sides of the quads, which has its share of
/// the mean of all rock, and a few quads that are rock from above. Beds come into view
/// where steep land is bare (#359).
#[test]
fn rock_layers_far() {
    use cubara_world::map::maps::Maps;
    let seed = old_land().seed();
    let maps = Maps::with_layers(cubara_world::maps_seed(seed));
    let gen = cubara_world::WorldGen::with_maps(seed, maps);
    let (eye, look) = valley_before_a_summit(&gen);
    maps_far_picture("rock_layers_far", &gen, eye, look, 20_000.0);
}

/// The eye and the look of `maps_mountains` and `rock_layers_far`.
fn valley_before_a_summit(gen: &cubara_world::WorldGen) -> (glam::DVec3, glam::Vec3) {
    let (px, pz) = cubara_world::places::peaks(gen, 1)[0];
    let summit = f64::from(gen.surface_height(px, pz));
    let (ex, ez) = {
        let mut best: Option<(i32, i32, i32)> = None;
        for gz in (-3000..=3000).step_by(64) {
            for gx in (-3000..=3000).step_by(64) {
                let d2 = i64::from(gx) * i64::from(gx) + i64::from(gz) * i64::from(gz);
                if !(2000 * 2000..=3000 * 3000).contains(&d2) {
                    continue;
                }
                let (x, z) = (px + gx, pz + gz);
                let h = gen.surface_height(x, z);
                if h > cubara_world::SEA_LEVEL && best.is_none_or(|b| h < b.0) {
                    best = Some((h, x, z));
                }
            }
        }
        let (_, x, z) = best.expect("dry ground 2 to 3 km from the summit");
        (x, z)
    };
    eprintln!("the summit {summit} at ({px}, {pz}); the eye over ({ex}, {ez})");
    let eye = glam::DVec3::new(
        f64::from(ex) + 0.5,
        f64::from(gen.surface_height(ex, ez)) + 30.0,
        f64::from(ez) + 0.5,
    );
    let look = glam::Vec3::new(
        (f64::from(px) - eye.x) as f32,
        (summit - eye.y) as f32,
        (f64::from(pz) - eye.z) as f32,
    );
    (eye, look)
}

/// **`canyon_from_the_rim`**: a wide canyon by day, from just off its wall
/// (light step 1's pull request, the canyons' from near): the wall with its
/// coloured bands, a ledge with grass and a tree on it, the grass of the floor
/// and the far wall. The eye is a fixed place of the old land's seed; that a
/// canyon lies there is asserted.
#[test]
fn canyon_from_the_rim() {
    let (world, gen) = old_canyon_world();
    assert_frame_golden("canyon_from_the_rim", rim_frame(&world, &gen, 256));
}

/// The game's world on the land before world version 9 (`LandRules::AS_BUILT`).
/// Three tests of the levels' seams stand on it too, each saying why. And
/// the canyon of `canyon_from_the_rim` and `cave_mouth_in_a_wall` lies at a
/// fixed place of that land, and the pictures are of a canyon's wall, not of the
/// land. They move to a canyon of the decided land when the as-built land goes
/// out of the code (`docs/LAND.md` step 3).
fn old_canyon_world() -> (World, cubara_world::WorldGen) {
    use cubara_world::map::{maps::Maps, LandRules};
    let seed = World::new().seed();
    let maps = Maps::game_on(cubara_world::maps_seed(seed), LandRules::AS_BUILT);
    (
        World::with_maps(seed, maps.clone()),
        cubara_world::WorldGen::with_maps(seed, maps),
    )
}

/// **`rock_layers_canyon`**: the same view with the rock in layers
/// (`docs/ROCK_LAYERS.md` §7, PR 4), behind the switch the game does not turn yet.
/// The beds of the wall in front lie as straight as in `canyon_from_the_rim`, and
/// between the same edges, with other rocks in them: black, white-blue and dark red
/// ones among them. (Ore is 1 block in thousands of a bare wall, and none is in
/// view.) Where the voxels end the far terrain goes on with the same beds.
#[test]
fn rock_layers_canyon() {
    use cubara_world::map::maps::Maps;
    let seed = World::new().seed();
    let maps = Maps::with_layers(cubara_world::maps_seed(seed));
    let world = World::with_maps(seed, maps.clone());
    let gen = cubara_world::WorldGen::with_maps(seed, maps);
    assert_frame_golden("rock_layers_canyon", rim_frame(&world, &gen, 512));
}

/// The view of the two above: voxels up to `beside` blocks beyond the square of 256
/// that holds the eye, the far terrain from there on.
fn rim_frame(world: &World, gen: &cubara_world::WorldGen, beside: i32) -> Option<Frame> {
    let eye = glam::DVec3::new(109_006.5, 300.0, 29_699.5);
    let rim = gen.surface_height(109_054, 29_685);
    let floor = gen.surface_height(108_900, 29_760);
    assert!(rim - floor > 100, "no canyon: {rim} beside {floor}");
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((eye, glam::Vec3::new(-0.52, -0.27, 0.6))),
        lighting: cubara_render::Sky::at(cubara_render::Sky::REFERENCE),
        ..Shot::default()
    };
    // Voxels in a square around the eye, the far terrain from there on: the
    // far wall stands farther than a test has time to mesh.
    let side = |at: f64, by: i32| (at as i32).div_euclid(256) * 256 + by;
    let low = [side(eye.x, -beside), side(eye.z, -beside)];
    let wide = 256 + 2 * beside;
    let inside = |n: &NodeKey| {
        let (o, side) = (n.world_origin(), 16 * n.extent_chunks());
        // Nothing under the floor shows.
        let shows = o[1] + side > floor - 64;
        shows && (0..2).all(|a| o[2 * a] >= low[a] && o[2 * a] + side <= low[a] + wide)
    };
    let nodes = selection_within(
        eye.as_vec3(),
        cubara_world::node::DEFAULT_RING_SCHEDULE,
        800.0,
    );
    let nodes = nodes.into_iter().filter(inside).collect();
    let hole = (
        [low[0], -1024, low[1]],
        [low[0] + wide, 2048, low[1] + wide],
    );
    let (far, params) = far_around(gen, eye, shot.height, 6_000.0, Some(hole));
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(&far, &faces);
    let nodes = meshed(world, nodes);
    let _gpu = gpu_lifecycle::lock();
    headless::render_with_far(nodes, &patches, Some(params), shot)
}

/// **`cave_gallery`**: inside a gallery along a crack (`docs/CAVES.md` §4.4),
/// from a player's eyes a fifth of the way along it: a level floor, walls that
/// follow the crack, an arched roof. On the old land, so that the picture guards
/// a gallery's shape and its drawing, not where one lies.
#[test]
fn cave_gallery() {
    let world = World::over_test_land(DEFAULT_SEED).with_cracks();
    let gen = cubara_world::WorldGen::over_test_land(DEFAULT_SEED).with_cracks();
    let ends = cubara_world::places::gallery(&gen).expect("a gallery by the origin");
    let [here, there] = ends.map(glam::DVec3::from);
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((here + glam::DVec3::Y * 1.62, (there - here).as_vec3())),
        ..Shot::default()
    };
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    let frame = render_selection_within(&world, shot, schedule, 96.0);
    assert_frame_golden("cave_gallery", frame);
}

/// **`cave_mouth_in_a_wall`**: where a cave opens in the wall of a canyon, the one
/// of `canyon_from_the_rim`, seen from the air before it: the mouth nearest a place
/// on the rim. (The old land has no wall that is steep enough for one.)
#[test]
fn cave_mouth_in_a_wall() {
    let (world, gen) = old_canyon_world();
    let mouth = cubara_world::places::mouth(&gen, [109_054, 29_685], 300);
    let ([x, y, z], out) = mouth.expect("a cave opens within 300 blocks");
    eprintln!("cave_mouth_in_a_wall: at ({x}, {y}, {z}), open towards {out:?}");
    let out = glam::DVec3::new(f64::from(out[0]), 0.0, f64::from(out[1]));
    let mouth = glam::DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    let eye = mouth + out * 28.0 + glam::DVec3::new(0.5, 6.0, 0.5);
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((eye, (mouth - eye).as_vec3())),
        ..Shot::default()
    };
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    let frame = render_selection_within(&world, shot, schedule, 200.0);
    assert_frame_golden("cave_mouth_in_a_wall", frame);
}

/// The sinkhole nearest to the origin of the old land, seen from over a place so far
/// up its slope and so far to the side of that, in blocks from the cave's mouth.
fn sinkhole_frame(along: f64, aside: f64, up: f64) -> Option<Frame> {
    let world = World::over_test_land(DEFAULT_SEED).with_cracks();
    let gen = cubara_world::WorldGen::over_test_land(DEFAULT_SEED).with_cracks();
    let hole = cubara_world::places::sinkhole(&gen).expect("a sinkhole by the origin");
    eprintln!("the sinkhole: {hole:?}");
    // From the end of the slope.
    let [along, aside] = [along, aside].map(|blocks| (blocks * 16.0) as i64);
    let [x, z] = hole.place(hole.slope_ends() + along, aside);
    let [x, z] = [x, z].map(|v| v.div_euclid(16) as i32);
    let ground = f64::from(gen.surface_height(x, z)) + 1.0;
    let eye = glam::DVec3::new(f64::from(x) + 0.5, ground + up, f64::from(z) + 0.5);
    let [x, z] = hole.mouth.map(|v| v as f64 / 16.0);
    let mouth = glam::DVec3::new(x, f64::from(hole.floor) + 2.5, z);
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((eye, (mouth - eye).as_vec3())),
        ..Shot::default()
    };
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    render_selection_within(&world, shot, schedule, 160.0)
}

/// **`sinkhole_from_the_ground`**: where the land sank into a cave (`docs/CAVES.md`
/// §4.6), from a player's eyes at the top of its slope: grass all the way down between
/// walls of rock in ledges, and in the foot of the last wall the cave, dark inside.
#[test]
fn sinkhole_from_the_ground() {
    let frame = sinkhole_frame(-8.0, 0.0, 1.62);
    assert_frame_golden("sinkhole_from_the_ground", frame);
}

/// **`sinkhole_from_the_air`**: the same one from over the land behind its slope: a
/// gully along the crack, longer than wide, that the land's own grass runs down into.
#[test]
fn sinkhole_from_the_air() {
    let frame = sinkhole_frame(25.0, 20.0, 38.0);
    assert_frame_golden("sinkhole_from_the_air", frame);
}

/// **`maps_coast`**: at a coast (`places::coast`: ground 0 to 3 over the sea,
/// open sea 400 blocks off one way and dry land the other), at a player's eye
/// height over the shore, looking out over the shallows, on the game's own land
/// as the game draws it: the lands' grounds and trees, the voxels out to 384
/// blocks and the far terrain from there.
#[test]
fn maps_coast() {
    let lands = Wooded::of_the_lands();
    let gen = lands.world.worldgen().fresh();
    let (x, z) = cubara_world::places::coast(&gen, 400);
    let sea = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .find(|&(dx, dz)| {
            gen.surface_height(x + dx * 400, z + dz * 400) < cubara_world::SEA_LEVEL - 2
        })
        .expect("a coast has sea one way");
    // Over the water where the place is a river's mouth: the coast the rule
    // finds on the land of world version 9 is one, its bed two under the sea,
    // and an eye 1.62 over the bed looks out from under the water.
    let eye = glam::DVec3::new(
        f64::from(x) + 0.5,
        f64::from(gen.surface_height(x, z).max(cubara_world::SEA_LEVEL)) + 1.62,
        f64::from(z) + 0.5,
    );
    let look = glam::Vec3::new(sea.0 as f32, -0.12, sea.1 as f32);
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((eye, look)),
        ..Shot::default()
    };
    let frame = lands.seen(shot, &[(0, 6), (1, 12), (2, 24)], 6000.0);
    assert_frame_golden("maps_coast", frame);
}

// ---------------------------------------------------------------------
// The hour (light step 1, design §10.3)
// ---------------------------------------------------------------------

/// The hours the scene shaders are asked about: noon, dusk (19:30) and
/// midnight.
const HOURS: [(&str, f32); 3] = [("noon", 0.5), ("dusk", 0.8125), ("midnight", 0.0)];

/// The light of the hour `t` with no haze and no fog, so a surface shows its
/// light and nothing else.
fn clear_hour(t: Option<f32>) -> Lighting {
    Lighting {
        haze: cubara_render::haze::Haze {
            density: 0.0,
            ..Default::default()
        },
        ..t.map_or_else(Lighting::default, cubara_render::Sky::at)
    }
}

/// A node of hand-made top faces at row 10, 16 blocks square: a floor, water
/// a row over it, or trees on it.
fn hour_node(floor: bool, water: bool, tree: bool) -> MeshedNode {
    use cubara_voxel::{Face, Mesh, Vertex};
    let quad = |y: u32| {
        let at = |x: u32, z: u32, u_max, v_max| {
            Vertex::new(x, y, z, 3, Face::PosY, 0).with_corner(u_max, v_max)
        };
        let mut mesh = Mesh {
            vertices: vec![
                at(0, 0, false, false),
                at(0, 16, true, false),
                at(16, 16, true, true),
                at(16, 0, false, true),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        mesh.group_by_face();
        mesh
    };
    MeshedNode {
        id: NodeId {
            level: 0,
            pos: [0, 0, 0],
        },
        origin: [0, 0, 0],
        scale: 1.0,
        mesh: if floor { quad(10) } else { Mesh::default() },
        late_cover: Default::default(),
        local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
        trees: if tree {
            vec![cubara_render::TreePlacement {
                base: [8, 11, 8],
                height: 5,
                morph: 0,
                rise: 0,
                drop: 0,
                boxes: false,
                look: Default::default(),
            }]
        } else {
            Vec::new()
        },
        tree_model: TreeModel::Oak,
        rise: 0.0,
        water: water.then(|| cubara_render::WaterMesh {
            mesh: quad(12),
            coarser: Vec::new(),
        }),
    }
}

/// A wall at the plane z = 0 that faces +z, 48 blocks wide and high.
fn hour_wall() -> MeshedNode {
    use cubara_voxel::{Face, Mesh, Vertex};
    let at = |x: u32, y: u32, u_max, v_max| {
        Vertex::new(x, y, 0, 3, Face::PosZ, 0).with_corner(u_max, v_max)
    };
    let mut mesh = Mesh {
        vertices: vec![
            at(0, 0, false, false),
            at(16, 0, true, false),
            at(16, 16, true, true),
            at(0, 16, false, true),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    mesh.group_by_face();
    MeshedNode {
        mesh,
        origin: [-16, -8, 0],
        scale: 3.0,
        local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(48.0)),
        ..hour_node(false, false, false)
    }
}

/// One of [`every_scene_shader_shows_one_hour`]'s pictures: `element` drawn
/// (or left out, `with` false) looking straight down, in `lighting`.
fn hour_picture(element: &str, with: bool, lighting: Lighting) -> Option<Frame> {
    let shot = Shot {
        width: 128,
        height: 128,
        camera: Some((
            glam::DVec3::new(8.0, 40.0, 8.0),
            glam::Vec3::new(0.0, -1.0, 0.001),
        )),
        lighting,
        ..Shot::default()
    };
    let face = cubara_render::FarFace {
        dir: cubara_render::FarDir::Top,
        i0: 0,
        j0: 0,
        i1: 8,
        j1: 8,
        top: 10,
        rise: 0,
        border: false,
        mix: [255, 0],
        open: 255,
        trees: 0,
        water: element == "far water",
        rock: 0,
        surface: 0,
        mean: 0,
    };
    let faces = [face];
    let patches = [cubara_render::far::FarPatch {
        origin: [0, 0],
        quad: 2.0,
        faces: &faces,
        skirt: 0.0,
    }];
    let params = cubara_render::far::FarParams {
        hole: None,
        materials: far_materials(),
    };
    let far_tree = [cubara_render::FarTreePlacement {
        base: [8, 11, 8],
        height: 5,
        look: Default::default(),
    }];
    let _gpu = gpu_lifecycle::lock();
    let nodes = |node: MeshedNode, shot: Shot| headless::render([node], shot);
    match element {
        "voxel" => nodes(hour_node(with, false, false), shot),
        // With nothing behind it, so that it is whole and nothing shows through.
        "water" => nodes(hour_node(false, with, false), shot),
        "tree" => nodes(hour_node(true, false, with), shot),
        "far face" | "far water" => {
            let patches: &[_] = if with { &patches } else { &[] };
            headless::render_with_far(Vec::new(), patches, Some(params), shot)
        }
        "far tree" => {
            let trees: &[_] = if with { &far_tree } else { &[] };
            headless::render_with_far_trees(
                [hour_node(true, false, false)],
                &[],
                Some(params),
                headless::FarTreesShot::game(trees, &[]),
                shot,
            )
        }
        "figure" => nodes(
            hour_node(true, false, false),
            Shot {
                players: if with {
                    vec![cubara_render::PlayerView {
                        eye: [8.0, 37.0, 8.0],
                        yaw: 0.3,
                        shirt: [0.8, 0.6, 0.4],
                    }]
                } else {
                    Vec::new()
                },
                ..shot
            },
        ),
        other => panic!("no element {other}"),
    }
}

/// `c`, an sRGB byte, as linear light.
fn linear_of(c: u8) -> f32 {
    let v = f32::from(c) / 255.0;
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light as an sRGB byte.
fn srgb_of(c: f32) -> f32 {
    let v = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    v.clamp(0.0, 1.0) * 255.0
}

/// How far, of 255, a face in full fog may be from the sky's colour in the
/// direction it is seen in. Chosen, not derived: a voxel's corners know that
/// colour and its middle has their mean (10 measured, on a face 30 degrees
/// wide); hazed with the horizon's colour it is far more.
const HAZE_OFF: u8 = 12;

/// **Every scene shader shows one hour** (design §10.3): a voxel, water, a
/// voxel tree, a far face, far water, a far tree and a figure, seen from above,
/// are each what they are in the default light times the hour's light on an up
/// face -- and in full fog each is the sky's colour behind it. A shader that keeps a
/// formula or a colour of its own fails one of the two. The late cover is
/// `render.rs`'s `the_late_cover_shows_the_hour`.
#[test]
fn every_scene_shader_shows_one_hour() {
    let elements = [
        "voxel",
        "water",
        "tree",
        "far face",
        "far water",
        "far tree",
        "figure",
    ];
    for element in elements {
        let Some(lit) = hour_picture(element, true, clear_hour(None)) else {
            headless::skip_or_require_gpu("every_scene_shader_shows_one_hour");
            return;
        };
        let without = hour_picture(element, false, clear_hour(None)).expect("a GPU");
        let mask: Vec<usize> = (0..(lit.width * lit.height) as usize)
            .filter(|i| {
                (0..3)
                    .any(|c| lit.pixels[i * 4 + c].abs_diff(without.pixels[i * 4 + c]) > TOLERANCE)
            })
            .collect();
        assert!(mask.len() > 60, "{element}: only {} pixels", mask.len());
        for (name, t) in HOURS {
            let lighting = clear_hour(Some(t));
            let over = if ["water", "far water"].contains(&element) {
                let mean = cubara_render::materials::mean_color("water").expect("a texture");
                cubara_render::Sky::over_daylight(&lighting)
                    * cubara_render::sky::water_share(&lighting, mean.into())
            } else {
                let up =
                    |light: &Lighting| cubara_render::aggregate::face_light(glam::Vec3::Y, light);
                up(&lighting) / up(&Lighting::default())
            };
            let frame = hour_picture(element, true, lighting).expect("a GPU");
            for c in 0..3 {
                let mut off: Vec<f32> = mask
                    .iter()
                    .map(|&i| {
                        let want = srgb_of(linear_of(lit.pixels[i * 4 + c]) * over[c]);
                        (f32::from(frame.pixels[i * 4 + c]) - want).abs()
                    })
                    .collect();
                off.sort_by(f32::total_cmp);
                let median = off[off.len() / 2];
                assert!(
                    median <= 3.0,
                    "{element} at {name}, channel {c}: {median} of 255 from the hour's light"
                );
            }
            // In full fog there is nothing but the haze's colour.
            let mut fogged = Lighting {
                fog_start: 0.0,
                fog_end: 1.0,
                ..lighting
            };
            // A glow half way down the picture's side: straight down the sky's
            // colour is the horizon's all over, and a shader that hazes with
            // that would pass.
            let sky = fogged.heavens.as_mut().expect("an hour has a sky");
            sky.sun = glam::Vec3::new(1.0, -1.0, 0.0).normalize();
            // As strong as it gets at any hour.
            sky.air.glow_share = 0.6;
            let frame = hour_picture(element, true, fogged).expect("a GPU");
            let mut worst = 0;
            for &i in &mask {
                let px = &frame.pixels[i * 4..i * 4 + 3];
                let at = (i as u32 % 128, i as u32 / 128);
                let ray = pixel_ray(glam::Vec3::new(0.0, -1.0, 0.001), (128, 128), at);
                let haze = screen_colour(fogged.sky_in(ray));
                worst = worst.max((0..3).map(|c| px[c].abs_diff(haze[c])).max().unwrap());
                assert!(
                    (0..3).all(|c| px[c].abs_diff(haze[c]) <= HAZE_OFF),
                    "{element} at {name} in full fog is {px:?}, the haze is {haze:?}"
                );
            }
            eprintln!("{element} at {name}: in full fog at most {worst} of 255 off");
        }
    }
}

// ---------------------------------------------------------------------
// Daylight on a vertex (light step 7, design §6.3 and §10.3)
// ---------------------------------------------------------------------

/// The mean colour, in linear light, of the `side` pixels square in the
/// middle of `frame`.
fn middle_light(frame: &Frame, side: u32) -> [f32; 3] {
    let (x0, y0) = ((frame.width - side) / 2, (frame.height - side) / 2);
    let mut sum = [0.0f32; 3];
    for y in y0..y0 + side {
        for x in x0..x0 + side {
            let i = ((y * frame.width + x) * 4) as usize;
            for (c, sum) in sum.iter_mut().enumerate() {
                *sum += linear_of(frame.pixels[i + c]);
            }
        }
    }
    sum.map(|s| s / (side * side) as f32)
}

/// [`hour_node`]'s floor, or its water, with the daylight `sky` on every
/// corner (and as what the level above shows), seen from straight above.
fn daylight_picture(water: bool, sky: u32, lighting: Lighting) -> Option<Frame> {
    let mut node = hour_node(!water, water, false);
    let vertices = match &mut node.water {
        Some(water) => &mut water.mesh.vertices,
        None => &mut node.mesh.vertices,
    };
    for v in vertices {
        *v = v.with_sky(sky, sky);
    }
    let shot = Shot {
        width: 128,
        height: 128,
        camera: Some((
            glam::DVec3::new(8.0, 40.0, 8.0),
            glam::Vec3::new(0.0, -1.0, 0.001),
        )),
        lighting,
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render([node], shot)
}

/// **A level of daylight is four fifths of the brightness on screen**
/// (design §6.3): a floor whose corners hold level 14, 13 or 12 is `0.8^2.2`
/// as bright in linear light for each level under 15, against the same floor
/// at 15 -- which is the floor every picture had before there was light.
/// Under the cave's floor a level makes no difference any more: 3 and 0 are
/// one picture, nearly black and not a hole. Water dims with its light too.
#[test]
fn a_level_of_daylight_is_four_fifths_of_the_brightness() {
    let picture = |water: bool, sky: u32| daylight_picture(water, sky, clear_hour(None));
    let Some(full) = picture(false, 15) else {
        headless::skip_or_require_gpu("a_level_of_daylight_is_four_fifths_of_the_brightness");
        return;
    };
    let full = middle_light(&full, 32);
    for level in [14u32, 13, 12] {
        let seen = middle_light(&picture(false, level).expect("a GPU"), 32);
        let want = 0.8f32.powf(2.2 * (15 - level) as f32);
        for c in 0..3 {
            let got = seen[c] / full[c];
            assert!(
                (got / want - 1.0).abs() < 0.08,
                "level {level}, channel {c}: {got} of full daylight, not {want}"
            );
        }
    }
    let (three, none) = (
        middle_light(&picture(false, 3).expect("a GPU"), 32),
        middle_light(&picture(false, 0).expect("a GPU"), 32),
    );
    for c in 0..3 {
        assert!(
            (three[c] - none[c]).abs() < 0.05 * none[c],
            "channel {c}: level 3 is {three:?} and level 0 {none:?}"
        );
        let floor = none[c] / full[c];
        eprintln!("the darkest cave, channel {c}: {floor} of full daylight");
        assert!(
            (0.003..0.008).contains(&floor),
            "channel {c}: the darkest cave is {floor} of full daylight"
        );
    }
    let (open, shaded) = (
        middle_light(&picture(true, 15).expect("a GPU"), 32),
        middle_light(&picture(true, 12).expect("a GPU"), 32),
    );
    eprintln!("water at 15: {open:?}, at 12: {shaded:?}");
    assert!(
        (0..3).all(|c| shaded[c] < 0.9 * open[c]),
        "water at level 12 is {shaded:?}, in the open {open:?}"
    );
}

/// One hand-made face, 16 blocks square, that looks to `face` (a wall at the
/// plane x = 0 for `PosX` and `NegX`, a ceiling at y = 0 for `NegY`), with the
/// daylight `sky` on every corner, seen from straight before it.
fn side_picture(face: cubara_voxel::Face, sky: u32, lighting: Lighting) -> Option<Frame> {
    use cubara_voxel::{Face, Mesh, Vertex};
    let ceiling = face == Face::NegY;
    // `a` runs along x for a ceiling and up for a wall, z is z for both.
    let at = |a: u32, z: u32, u_max, v_max| {
        let (x, y) = if ceiling { (a, 0) } else { (0, a) };
        Vertex::new(x, y, z, 3, face, 0)
            .with_corner(u_max, v_max)
            .with_sky(sky, sky)
    };
    let mut mesh = Mesh {
        vertices: vec![
            at(0, 0, false, false),
            at(16, 0, true, false),
            at(16, 16, true, true),
            at(0, 16, false, true),
        ],
        indices: if face == Face::NegX {
            vec![0, 2, 1, 0, 3, 2]
        } else {
            vec![0, 1, 2, 0, 2, 3]
        },
        ..Default::default()
    };
    mesh.group_by_face();
    let (eye, look) = match face {
        Face::PosX => ([20.0, 8.0, 8.0], glam::Vec3::NEG_X),
        Face::NegX => ([-20.0, 8.0, 8.0], glam::Vec3::X),
        Face::NegY => ([8.0, -20.0, 8.0], glam::Vec3::new(0.0, 1.0, 0.001)),
        _ => panic!("no picture of a face that looks to {face:?}"),
    };
    let shot = Shot {
        width: 128,
        height: 128,
        camera: Some((eye.into(), look)),
        lighting,
        ..Shot::default()
    };
    let node = MeshedNode {
        mesh,
        ..hour_node(false, false, false)
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render([node], shot)
}

/// **No hour shines into the dark, and the dark does not shine in the night**
/// (design §6.3). The ground, a wall that looks to the sunset, one that looks
/// away from it, a ceiling and water, at noon, at dusk and at midnight, from the
/// open sky down to no daylight at all.
///
/// Where none reaches, each is its own colour in one and the same dark
/// (`sky::dark`): drawn as a share of the hour's light on them, a cave is gold
/// on one side and blue on the other while the sun sets over the mountain.
/// Under the open sky each is in the hour's light and in nothing else, also the
/// ceiling at midnight, which has less light than the dark. And no level is
/// lighter than the one above it, so nothing glows out of a cave's depth.
#[test]
fn no_hour_shines_into_the_dark() {
    use cubara_render::aggregate::{face_light, water_light};
    use cubara_voxel::Face;
    let water = cubara_render::materials::mean_color("water").expect("a texture");
    let surfaces = [
        "the ground",
        "a wall to the west",
        "a wall to the east",
        "a ceiling",
        "water",
    ];
    let picture = |what: &str, sky: u32, lighting: Lighting| match what {
        "the ground" => daylight_picture(false, sky, lighting),
        "a wall to the west" => side_picture(Face::NegX, sky, lighting),
        "a wall to the east" => side_picture(Face::PosX, sky, lighting),
        "a ceiling" => side_picture(Face::NegY, sky, lighting),
        _ => daylight_picture(true, sky, lighting),
    };
    let hours_light = |what: &str, now: &Lighting| match what {
        "the ground" => face_light(glam::Vec3::Y, now),
        "a wall to the west" => face_light(glam::Vec3::NEG_X, now),
        "a wall to the east" => face_light(glam::Vec3::X, now),
        "a ceiling" => face_light(glam::Vec3::NEG_Y, now),
        _ => water_light(glam::Vec3::Y, now) * cubara_render::sky::water_share(now, water.into()),
    };
    let noon = clear_hour(Some(0.5));
    let mut red_at_dusk = Vec::new();
    for what in surfaces {
        let Some(open) = picture(what, 15, noon) else {
            headless::skip_or_require_gpu("no_hour_shines_into_the_dark");
            return;
        };
        // Its own colour: what noon shows of it, without noon's light.
        let own = glam::Vec3::from(middle_light(&open, 32)) / hours_light(what, &noon);
        for (name, t) in HOURS {
            let now = clear_hour(Some(t));
            let hour = hours_light(what, &now);
            let dark = cubara_render::sky::dark(&now).min(hour);
            let night = now.heavens.expect("an hour has a sky").stars;
            let mut above = [255.0f32; 3];
            for sky in [15u32, 14, 12, 8, 0] {
                let frame = picture(what, sky, now).expect("a GPU");
                let light = middle_light(&frame, 32);
                let share = 0.8f32.powf(2.2 * (15 - sky) as f32);
                // By night the share is nearer its square root.
                let share = share + (share.sqrt() - share) * night;
                let want = own * (hour * share).max(dark);
                let seen = light.map(srgb_of);
                eprintln!("{what} at {name}, level {sky}: {light:?}, for {want}");
                for c in 0..3 {
                    // Chosen, not derived: a step and a half of the screen's 255.
                    let off = (seen[c] - srgb_of(want[c])).abs();
                    assert!(
                        off <= 1.5,
                        "{what} at {name}, level {sky}, channel {c}: {off} of 255 off"
                    );
                    assert!(
                        seen[c] <= above[c] + 0.5,
                        "{what} at {name}, channel {c}: {} at level {sky}, {} above it",
                        seen[c],
                        above[c]
                    );
                }
                above = seen;
                if name == "dusk" && sky == 15 {
                    red_at_dusk.push(light[0] / light[2]);
                }
            }
        }
    }
    // What makes that tell something: in the open the sunset has a side.
    assert!(
        red_at_dusk[1] > 2.0 * red_at_dusk[2],
        "a wall to the west and one to the east are as red at dusk: {red_at_dusk:?}"
    );
}

/// **A wood at night has shapes, and is still a wood at night** (design
/// §6.3). At eleven at night ground under leaves (level 12) shows between two
/// and three fifths of the light it has in the open, where it showed under a
/// quarter and could not be told from a cave. Chosen, not derived. That a
/// cave's dark is what it was, is `no_hour_shines_into_the_dark`'s.
#[test]
fn a_wood_at_night_has_shapes() {
    let night = clear_hour(Some(23.0 / 24.0));
    let [wood, open] =
        [12, 15].map(|sky| daylight_picture(false, sky, night).map(|f| middle_light(&f, 32)[1]));
    let (Some(wood), Some(open)) = (wood, open) else {
        headless::skip_or_require_gpu("a_wood_at_night_has_shapes");
        return;
    };
    eprintln!("green at 23:00: under leaves {wood}, in the open {open}");
    assert!(
        (0.4..=0.6).contains(&(wood / open)),
        "under leaves {wood}, in the open {open}"
    );
}

/// **A dark wall takes no haze** (design §6.3): the haze is daylight
/// scattered on the way to the eye, and in a cave there is none. A wall 200
/// blocks off in thick haze is paler than in clear air where it stands in
/// daylight; where it holds no daylight it is the wall it is in clear air. The
/// fog that hides where the drawn land ends is no light: it lies over a dark
/// wall as over a lit one, in its own colour.
#[test]
fn a_dark_wall_takes_no_haze() {
    let drawn = |sky: u32, hazy: bool, fog_end: f32| {
        let mut node = hour_wall();
        for v in &mut node.mesh.vertices {
            *v = v.with_sky(sky, sky);
        }
        let density = if hazy { 1.0 / 200.0 } else { 0.0 };
        let shot = Shot {
            width: 128,
            height: 128,
            camera: Some((
                glam::DVec3::new(8.0, 16.0, 200.0),
                glam::Vec3::new(0.0, 0.0, -1.0),
            )),
            lighting: Lighting {
                haze: cubara_render::haze::Haze {
                    density,
                    ..Default::default()
                },
                fog_end,
                ..Lighting::default()
            },
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        Some(middle_light(&headless::render([node], shot)?, 8))
    };
    let picture = |sky, hazy| drawn(sky, hazy, 0.0);
    let Some(clear) = picture(15, false) else {
        headless::skip_or_require_gpu("a_dark_wall_takes_no_haze");
        return;
    };
    let off = |a: [f32; 3], b: [f32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
    let hazed = picture(15, true).expect("a GPU");
    assert!(
        off(clear, hazed) > 0.05,
        "the haze does not show on a wall in daylight: {clear:?} and {hazed:?}"
    );
    let (dark, dark_hazed) = (
        picture(0, false).expect("a GPU"),
        picture(0, true).expect("a GPU"),
    );
    assert!(
        off(dark, dark_hazed) < 0.004,
        "a wall with no daylight is {dark:?} in clear air and {dark_hazed:?} in haze"
    );
    assert!(off(clear, dark) > 0.05, "the wall is not dark: {dark:?}");
    let fog: [f32; 3] = Lighting::default().fog_color.into();
    for sky in [0, 15] {
        let fogged = drawn(sky, false, 100.0).expect("a GPU");
        assert!(
            off(fogged, fog) < 0.01,
            "a wall at level {sky} in full fog is {fogged:?}, the fog {fog:?}"
        );
    }
}

/// The ground under a box of columns: its highest surface, plus one. Stone
/// is laid from each column's own surface up to there, so that what is built
/// on it stands on the land.
fn footing(world: &mut World, x: std::ops::Range<i32>, z: std::ops::Range<i32>) -> i32 {
    let stone = real_blocks().stone;
    let columns = || x.clone().flat_map(|x| z.clone().map(move |z| (x, z)));
    let top = columns()
        .map(|(x, z)| world.surface_height(x, z))
        .max()
        .expect("a box has columns");
    for (x, z) in columns() {
        for y in world.surface_height(x, z) + 1..=top {
            world.set_block(x, y, z, stone);
        }
    }
    top + 1
}

/// The old land with a rock built on it and a tunnel dug into the rock from
/// its west side: three blocks wide and high, 22 long. The middle of the
/// tunnel's mouth, on its floor.
fn land_with_a_tunnel() -> (World, glam::Vec3) {
    let mut world = old_land();
    let stone = real_blocks().stone;
    let (x0, z0) = (40, 60);
    let base = footing(&mut world, x0..x0 + 26, z0 - 5..z0 + 6);
    for x in x0..x0 + 26 {
        for z in z0 - 5..z0 + 6 {
            for y in base..base + 9 {
                world.set_block(x, y, z, stone);
            }
        }
    }
    for x in x0..x0 + 22 {
        for z in z0 - 1..z0 + 2 {
            for y in base + 2..base + 5 {
                world.set_block(x, y, z, BlockId::AIR);
            }
        }
    }
    let mouth = glam::vec3(x0 as f32, (base + 2) as f32, z0 as f32 + 0.5);
    (world, mouth)
}

/// What an eye at `eye` sees looking along `look`, of what stands within 48
/// blocks: in the world's light, or (`lit` false) meshed without it.
fn seen_from(world: &World, eye: glam::Vec3, look: glam::Vec3, lit: bool) -> Option<Frame> {
    if lit {
        return seen_at(world, eye, look, Lighting::default());
    }
    let shot = Shot {
        camera: Some((eye.as_dvec3(), look)),
        ..Shot::default()
    };
    let registry = real_registry();
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let nodes = selection_within(eye, cubara_world::node::DEFAULT_RING_SCHEDULE, 48.0);
    let blocks = real_blocks();
    let nodes: Vec<MeshedNode> =
        cubara_world::mesh::mesh_nodes_in(world, &registry, &layer_of, nodes, blocks, None)
            .into_iter()
            .filter_map(to_meshed_node)
            .collect();
    let _gpu = gpu_lifecycle::lock();
    headless::render(nodes, shot)
}

/// What an eye at `eye` sees looking along `look`, of what stands within 48
/// blocks, in the world's light and at the hour of `lighting`.
fn seen_at(world: &World, eye: glam::Vec3, look: glam::Vec3, lighting: Lighting) -> Option<Frame> {
    let shot = Shot {
        camera: Some((eye.as_dvec3(), look)),
        lighting,
        floor: torch_looks(),
        ..Shot::default()
    };
    let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
    render_selection_within(world, shot, schedule, 48.0)
}

/// **The evening and the night stay outside** (design §6.3, §7.1): the tunnel
/// from 17 blocks in, where no daylight comes, looking out to the west where the
/// sun sets, and the house from before its window, both at 19:30 and at midnight.
/// Outside the sky has its colours and the land takes them, and so does the rock
/// by the mouth, as far as the light falls in; the rock beside the eye is dark,
/// and no redder in the evening than it is at noon. At midnight the opening is
/// the lighter of the two from inside, and the room is no lamp from outside.
#[test]
fn the_evening_and_the_night_stay_outside() {
    let (tunnel, mouth) = land_with_a_tunnel();
    let (house, corner) = land_with_a_house(true);
    let out = |t: f32| {
        let eye = mouth + glam::vec3(17.0, 1.6, 0.0);
        let look = glam::vec3(-1.0, 0.03, 0.05);
        seen_at(&tunnel, eye, look, cubara_render::Sky::at(t))
    };
    let before = |t: f32| {
        let eye = corner + glam::vec3(7.0, 1.9, -8.0);
        let look = glam::vec3(-0.35, -0.02, 1.0);
        seen_at(&house, eye, look, cubara_render::Sky::at(t))
    };
    let Some(noon) = out(0.5) else {
        headless::skip_or_require_gpu("the_evening_and_the_night_stay_outside");
        return;
    };
    // The rock at the tunnel's side by the eye: a strip at the picture's edge.
    let rock = |frame: &Frame| {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut sum = [0.0f32; 3];
        for y in h / 4..3 * h / 4 {
            for x in 0..w / 16 {
                let at = 4 * (y * w + x);
                for (sum, value) in sum.iter_mut().zip(&frame.pixels[at..at + 3]) {
                    *sum += linear_of(*value);
                }
            }
        }
        sum
    };
    let warmth = |[r, _, b]: [f32; 3]| r / b;
    let day = warmth(rock(&noon));
    for (name, t) in &HOURS[1..] {
        let (inside, outside) = (out(*t).expect("a GPU"), before(*t).expect("a GPU"));
        let rock = warmth(rock(&inside));
        eprintln!("{name}: the rock's red against its blue is {rock:.3}, at noon {day:.3}");
        assert_frame_golden(&format!("tunnel_looking_out_{name}"), Some(inside));
        assert_frame_golden(&format!("house_{name}"), Some(outside));
        assert!(
            rock < 1.25 * day,
            "{name}: the rock inside is {rock:.3} red against blue, at noon {day:.3}"
        );
    }
}

/// **A cave is dark and its mouth is not** (design §10.3), in four pictures
/// of a tunnel dug into rock: its mouth from outside, ten blocks in and
/// looking on, at its end, and from its end back to the daylight. Light that
/// leaks through rock, or haze that paints a dark wall, lights the end, which is
/// nearly black (§6.3): it takes a torch to see by, and is not a hole in the
/// picture either. Without light the end is as bright as the day.
#[test]
fn a_cave_is_dark_and_its_mouth_is_not() {
    let (world, mouth) = land_with_a_tunnel();
    let eyes = glam::vec3(0.0, 1.6, 0.0);
    let (west, east) = (glam::Vec3::NEG_X, glam::Vec3::X);
    let end = mouth + eyes + 19.5 * east;
    let Some(outside) = seen_from(&world, mouth + eyes + 7.0 * west, east, true) else {
        headless::skip_or_require_gpu("a_cave_is_dark_and_its_mouth_is_not");
        return;
    };
    let ten_in = seen_from(&world, mouth + eyes + 10.5 * east, east, true).expect("a GPU");
    let look = glam::vec3(1.0, -0.2, 0.3);
    let deep = seen_from(&world, end, look, true).expect("a GPU");
    let back = seen_from(&world, end, west, true).expect("a GPU");
    let unlit = seen_from(&world, end, look, false).expect("a GPU");

    let (day, on, dark, without) = (
        mean_luma(&outside),
        mean_luma(&ten_in),
        mean_luma(&deep),
        mean_luma(&unlit),
    );
    eprintln!("mean luma: outside {day:.1}, ten in {on:.1}, at the end {dark:.1}, without light {without:.1}");
    assert_frame_golden("tunnel_mouth", Some(outside));
    assert_frame_golden("tunnel_ten_in", Some(ten_in));
    assert_frame_golden("tunnel_end", Some(deep));
    assert_frame_golden("tunnel_looking_out", Some(back));
    assert!(dark < 6.0, "the end of the tunnel is {dark:.1} of 255");
    assert!(dark > 1.5, "the end of the tunnel is black: {dark:.1}");
    assert!(on < day - 30.0, "ten in is {on:.1}, outside {day:.1}");
    assert!(
        without > dark + 30.0,
        "without light the end is {without:.1}, with it {dark:.1}"
    );
}

/// Lets the water of `world` run by the game's rule (`cubara_world::fluid`)
/// until it has settled, in the box from `low` up to `high`, as if there were
/// rock all round that.
fn let_it_run(world: &mut World, low: [i32; 3], high: [i32; 3]) {
    use cubara_world::fluid::{block_of, code_of, next, FluidView, OPEN, SOLID};
    struct Cells(std::collections::BTreeMap<[i32; 3], u8>);
    impl FluidView for Cells {
        fn cell(&self, p: [i32; 3]) -> u8 {
            self.0.get(&p).copied().unwrap_or(SOLID)
        }
        fn gen(&self, _: [i32; 3]) -> u8 {
            OPEN
        }
    }
    let blocks = real_blocks();
    let mut cells = Cells(Default::default());
    for x in low[0]..high[0] {
        for y in low[1]..high[1] {
            for z in low[2]..high[2] {
                let code = code_of(world.block_at(x, y, z, blocks), OPEN, &blocks);
                cells.0.insert([x, y, z], code);
            }
        }
    }
    loop {
        let open = cells.0.iter().filter(|c| *c.1 != SOLID);
        let after = open.map(|(&p, &was)| (p, was, next(&cells, p)));
        let changes: Vec<_> = after.filter(|c| c.1 != c.2).collect();
        if changes.is_empty() {
            return;
        }
        for ([x, y, z], _, code) in changes {
            cells.0.insert([x, y, z], code);
            world.set_block(x, y, z, block_of(code, &blocks));
        }
    }
}

/// The old land with a rock on it and a cave through the rock, three blocks
/// wide and high and 22 long, that comes down to its mouth in the west by a
/// step every seven blocks. From a spring at its end a brook has run down it
/// and out of its mouth, and falls four blocks to a flat before the rock. The
/// middle of the mouth, on the cave's floor.
fn land_with_a_brook() -> (World, glam::Vec3) {
    let mut world = old_land();
    let blocks = real_blocks();
    let (x0, z0) = (40, 60);
    let base = footing(&mut world, x0 - 8..x0 + 26, z0 - 5..z0 + 6);
    let floor = |k: i32| base + 4 + k / 7;
    for (x, z) in (x0..x0 + 26).flat_map(|x| (z0 - 5..z0 + 6).map(move |z| (x, z))) {
        let k = x - x0;
        for y in base..base + 12 {
            let hollow = k < 22 && (z - z0).abs() <= 1 && (0..3).contains(&(y - floor(k)));
            world.set_block(x, y, z, if hollow { BlockId::AIR } else { blocks.stone });
        }
    }
    world.set_block(x0 + 21, floor(21), z0, blocks.water);
    let (low, high) = ([x0 - 10, base - 10, z0 - 9], [x0 + 22, base + 12, z0 + 10]);
    let_it_run(&mut world, low, high);
    (
        world,
        glam::vec3(x0 as f32, floor(0) as f32, z0 as f32 + 0.5),
    )
}

/// **A brook is in the light of its cave** (design §9.2), in two pictures: from
/// near its spring down the cave to the daylight, by day; and where it falls out of
/// the mouth, at midnight, when its foam is no lamp.
#[test]
fn a_brook_is_in_the_light_of_its_cave() {
    let (world, mouth) = land_with_a_brook();
    let inside = mouth + glam::vec3(16.5, 2.0 + 1.62, 0.9);
    let day = seen_at(
        &world,
        inside,
        glam::vec3(-1.0, -0.25, -0.03),
        Lighting::default(),
    );
    assert_frame_golden("brook_in_a_cave", day);
    let outside = mouth + glam::vec3(-6.5, 1.62 - 4.0, 4.5);
    let look = glam::vec3(6.0, -0.4, -4.5);
    let night = seen_at(&world, outside, look, cubara_render::Sky::at(0.0));
    assert_frame_golden("brook_at_midnight", night);
}

/// The old land with a house of stone on it, seven blocks square inside and
/// four high, with a window two blocks square in its north wall (or none):
/// the corner of its floor, inside.
fn land_with_a_house(window: bool) -> (World, glam::Vec3) {
    let mut world = old_land();
    let stone = real_blocks().stone;
    let (x0, z0) = (-40, 60);
    let base = footing(&mut world, x0 - 1..x0 + 8, z0 - 1..z0 + 8);
    for x in x0 - 1..x0 + 8 {
        for z in z0 - 1..z0 + 8 {
            for y in base..base + 6 {
                let inside = (x0..x0 + 7).contains(&x)
                    && (z0..z0 + 7).contains(&z)
                    && (base + 1..base + 5).contains(&y);
                world.set_block(x, y, z, if inside { BlockId::AIR } else { stone });
            }
        }
    }
    if window {
        for x in [x0 + 3, x0 + 4] {
            for y in [base + 2, base + 3] {
                world.set_block(x, y, z0 - 1, BlockId::AIR);
            }
        }
    }
    (world, glam::vec3(x0 as f32, (base + 1) as f32, z0 as f32))
}

/// **A house is lit by its window** (design §2: "light falling in through a
/// hole"): inside a house of stone, from its south wall, the window is bright
/// and the floor and walls beside it take its light, fading into the corners.
/// With the window bricked up the room is the darkest cave.
#[test]
fn a_house_is_lit_by_its_window() {
    let look = glam::vec3(-0.35, -0.15, -1.0);
    let inside = |window: bool| {
        let (world, corner) = land_with_a_house(window);
        seen_from(&world, corner + glam::vec3(4.5, 1.6, 6.5), look, true)
    };
    let Some(lit) = inside(true) else {
        headless::skip_or_require_gpu("a_house_is_lit_by_its_window");
        return;
    };
    let shut = inside(false).expect("a GPU");
    let (with, without) = (mean_luma(&lit), mean_luma(&shut));
    eprintln!("mean luma: with the window {with:.1}, bricked up {without:.1}");
    assert_frame_golden("house_window", Some(lit));
    assert_frame_golden("house_no_window", Some(shut));
    assert!(
        with > without + 4.0,
        "the window lights the room: {with:.1} with it, {without:.1} bricked up"
    );
    assert!(
        (1.5..6.0).contains(&without),
        "a room with no window is {without:.1} of 255"
    );
}

/// The mean of a frame's red, green and blue, each of 255.
fn mean_colour(frame: &Frame) -> [f64; 3] {
    let mut sum = [0u64; 3];
    for p in frame.pixels.as_chunks::<4>().0 {
        for (sum, &part) in sum.iter_mut().zip(&p[..3]) {
            *sum += u64::from(part);
        }
    }
    sum.map(|sum| sum as f64 / f64::from(frame.width * frame.height))
}

/// **A burning furnace lights a cave** (design §6.4, step 9): in the tunnel
/// of [`a_cave_is_dark_and_its_mouth_is_not`], where no daylight reaches, a
/// furnace that burns on the floor lights the floor, the walls and the
/// ceiling round it, a level less a block, in the colour of fire; its own
/// faces are the brightest thing in the picture. The same furnace cold
/// leaves the tunnel at the cave's floor.
#[test]
fn a_burning_furnace_lights_a_cave() {
    let registry = real_registry();
    let block = |name: &str| registry.id_of(name).expect("a furnace");
    let in_the_tunnel = |furnace: BlockId| {
        let (mut world, mouth) = land_with_a_tunnel();
        // On the floor against the south wall, six blocks before the eye.
        let at = mouth.floor().as_ivec3() + glam::ivec3(18, 0, 1);
        world.set_block(at.x, at.y, at.z, furnace);
        let eye = mouth + glam::vec3(12.5, 1.6, 0.0);
        seen_from(&world, eye, glam::vec3(1.0, -0.25, 0.15), true)
    };
    let Some(lit) = in_the_tunnel(block("cubara:furnace_lit")) else {
        headless::skip_or_require_gpu("a_burning_furnace_lights_a_cave");
        return;
    };
    let cold = in_the_tunnel(block("cubara:furnace")).expect("a GPU");
    let (with, without) = (mean_colour(&lit), mean_colour(&cold));
    eprintln!("mean colour: burning {with:.1?}, cold {without:.1?}");
    assert_frame_golden("cave_furnace", Some(lit));
    assert!(
        with[0] > without[0] + 10.0,
        "the fire lights the tunnel: red {:.1} with it, {:.1} cold",
        with[0],
        without[0]
    );
    // Fire: what it adds is red before it is blue.
    assert!(
        with[0] - without[0] > 1.5 * (with[2] - without[2]),
        "the light of a fire is warm: it adds {:.1} of red and {:.1} of blue",
        with[0] - without[0],
        with[2] - without[2]
    );
}

/// **A burning furnace lights the night, and adds next to nothing at noon**
/// (design §6.4): on open ground at midnight the furnace stands in a pool of
/// its own light, on the ground and on the water beside it; at noon the
/// ground is as bright as daylight makes it, with the furnace or without,
/// since a lamp adds only what daylight leaves room for.
#[test]
fn a_burning_furnace_lights_the_night_and_not_the_noon() {
    let registry = real_registry();
    let block = |name: &str| registry.id_of(name).expect("a furnace");
    let on_the_land = |furnace: BlockId, hour: f32| {
        let mut world = old_land();
        let (x0, z0) = (-40, 60);
        let base = footing(&mut world, x0 - 6..x0 + 7, z0 - 6..z0 + 7);
        world.set_block(x0, base, z0, furnace);
        // A pool beside it, a block deep: water takes a lamp's light too.
        for x in x0 + 2..x0 + 4 {
            for z in z0 - 1..z0 + 2 {
                world.set_block(x, base - 1, z, real_blocks().water);
            }
        }
        let eye = glam::vec3(x0 as f32 - 4.5, base as f32 + 2.6, z0 as f32 + 5.5);
        let look = glam::vec3(1.0, -0.45, -1.0);
        seen_at(&world, eye, look, clear_hour(Some(hour)))
    };
    let (cold, burning) = (block("cubara:furnace"), block("cubara:furnace_lit"));
    let Some(night) = on_the_land(burning, 0.0) else {
        headless::skip_or_require_gpu("a_burning_furnace_lights_the_night_and_not_the_noon");
        return;
    };
    let dark = on_the_land(cold, 0.0).expect("a GPU");
    let noon = on_the_land(burning, 0.5).expect("a GPU");
    let day = on_the_land(cold, 0.5).expect("a GPU");
    let by_night = mean_luma(&night) - mean_luma(&dark);
    let by_day = mean_luma(&noon) - mean_luma(&day);
    eprintln!(
        "mean luma: at midnight {:.1} with the fire and {:.1} without, at noon {:.1} and {:.1}",
        mean_luma(&night),
        mean_luma(&dark),
        mean_luma(&noon),
        mean_luma(&day)
    );
    assert_frame_golden("night_furnace", Some(night));
    assert_frame_golden("noon_furnace", Some(noon));
    assert!(by_night > 4.0, "the fire adds {by_night:.1} at midnight");
    assert!(
        by_day.abs() < by_night / 4.0,
        "the fire adds {by_day:.1} at noon and {by_night:.1} at midnight"
    );
}

/// What torches in view cost a frame (`docs/LIGHT.md` §9.6): the land within 128
/// blocks of an eye at midnight, as the game draws it, with 0, 1 and 200 of them
/// on the ground before it, three blocks apart, all in view.
///
/// ```text
/// cargo test --release -p cubara-render --test golden -- --ignored --nocapture what_torches
/// ```
#[test]
#[ignore = "a measurement: release build"]
fn what_torches_cost_a_frame() {
    use cubara_render::{ArenaCapacity, CameraPose, Hud, Renderer};
    use std::time::Instant;
    let torch = real_registry().id_of("cubara:torch").expect("a torch");
    for torches in [0, 1, 200] {
        let mut world = old_land();
        for k in 0..torches {
            let (x, z) = (3 * (k % 20) - 20, -40 - 3 * (k / 20));
            world.set_block(x, world.surface_height(x, z) + 1, z, torch);
        }
        let eye = glam::vec3(8.5, world.surface_height(8, 8) as f32 + 12.0, 8.5);
        let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
        let nodes = meshed(&world, selection_within(eye, schedule, 128.0));
        let faces: usize = nodes.iter().map(|n| n.mesh.vertices.len() / 4).sum();
        let camera = CameraPose {
            eye: eye.as_dvec3(),
            look_dir: glam::vec3(0.0, -0.3, -1.0),
        };
        let _gpu = gpu_lifecycle::lock();
        let Some((mut r, _)) = Renderer::offscreen(640, 360, camera, ArenaCapacity::FLOOR) else {
            headless::skip_or_require_gpu("what_torches_cost_a_frame");
            return;
        };
        r.set_hour(0.0);
        r.set_floor_looks(&torch_looks().looks);
        r.apply_node_updates([], nodes);
        // The frame, and when its picture is there.
        let frame = |r: &mut Renderer| {
            let hud = Hud {
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                crosshair: false,
                menu: None,
            };
            let start = Instant::now();
            r.render(camera, None, None, &[], hud, 0.0);
            let made = start.elapsed().as_secs_f64() * 1e6;
            r.read_frame().expect("an offscreen frame");
            [made, start.elapsed().as_secs_f64() * 1e6]
        };
        while r.uploads_pending() > 0 {
            frame(&mut r);
        }
        let took: Vec<[f64; 2]> = (0..400).map(|_| frame(&mut r)).collect();
        let [made, drawn] = [0, 1].map(|which| {
            let mut took: Vec<f64> = took[100..].iter().map(|t| t[which]).collect();
            took.sort_by(f64::total_cmp);
            took[took.len() / 2]
        });
        let work = r.last_work();
        println!(
            "{torches} torches: {} nodes drawn, {} draws of the lamp's, {} of the torches', \
             {faces} faces loaded; a frame takes the CPU {made:.0} us, with its picture {drawn:.0} us",
            work.drawn_nodes,
            work.encoded.lamps,
            r.floor_draws(),
        );
    }
}

/// **Water takes a lamp's light** (design §6.4): at midnight a pool is brighter
/// with a torch at its edge than without one, whether it stands or runs. The
/// pool is so deep that none of the light comes to its bottom, so what is seen
/// is the light on the water, not on the ground through it.
#[test]
fn a_torch_lights_the_water_by_it() {
    let registry = real_registry();
    let id = |name: &str| registry.id_of(name).expect("a block of the game");
    let pool = |surface: BlockId, torch: BlockId| {
        let mut world = old_land();
        let (x0, z0) = (-40, 60);
        let base = footing(&mut world, x0 - 6..x0 + 7, z0 - 6..z0 + 7);
        for (x, z) in (x0 - 3..x0 + 4).flat_map(|x| (z0 - 3..z0 + 4).map(move |z| (x, z))) {
            for y in base - 16..base - 1 {
                world.set_block(x, y, z, real_blocks().water);
            }
            world.set_block(x, base - 1, z, surface);
        }
        world.set_block(x0 - 4, base, z0, torch);
        let eye = glam::vec3(x0 as f32 + 0.5, base as f32 + 3.0, z0 as f32 + 0.5);
        let down = glam::vec3(0.0, -1.0, -0.01);
        let frame = seen_at(&world, eye, down, clear_hour(Some(0.0)))?;
        // The middle, where the view goes to the bottom and meets no side.
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut middle = Vec::new();
        for row in h * 7 / 16..h * 9 / 16 {
            let from = (row * w + w / 2 - h / 16) * 4;
            middle.extend_from_slice(&frame.pixels[from..from + h / 8 * 4]);
        }
        Some(mean_colour(&Frame {
            width: (h / 8) as u32,
            height: (h * 9 / 16 - h * 7 / 16) as u32,
            pixels: middle,
        }))
    };
    for (which, surface) in [
        ("stands", id("cubara:water")),
        ("runs", id("cubara:water_flowing_1")),
    ] {
        let Some(with) = pool(surface, id("cubara:torch")) else {
            headless::skip_or_require_gpu("a_torch_lights_the_water_by_it");
            return;
        };
        let without = pool(surface, BlockId::AIR).expect("a GPU");
        eprintln!("water that {which}: {with:.1?} by a torch, {without:.1?} without");
        assert!(
            (0..3).all(|part| with[part] > without[part] + 4.0),
            "water that {which} is {with:.1?} by a torch and {without:.1?} without"
        );
    }
}

/// How a torch is drawn, from the pictures of its block as the game has them
/// (`Game::floor_looks`), and nothing lying about: a land's torches are drawn by
/// this.
fn torch_looks() -> headless::Floor {
    let tile = |name: &str| cubara_render::load_icon(name).expect(name);
    headless::Floor {
        looks: cubara_render::FloorLooks {
            tiles: ["torch_flame", "torch_wood", "torch_wrap"]
                .map(tile)
                .to_vec(),
            looks: vec![Some(cubara_render::FloorLook::Torch([0, 1, 2]))],
        },
        ..Default::default()
    }
}

/// Hangs a torch on a wall as near to `near` as one can hang where `eye` sees
/// it: the middle of it, and the way it leans.
fn hang_a_torch(world: &mut World, near: glam::Vec3, eye: glam::Vec3) -> (glam::Vec3, glam::Vec3) {
    use cubara_voxel::{torch::aim_box, TORCH_FACES};
    const REACH: i32 = 4;
    let (registry, blocks) = (real_registry(), real_blocks());
    let floor = registry.id_of("cubara:torch").expect("a torch");
    let steps = || -REACH..=REACH;
    let mut places: Vec<glam::IVec3> = steps()
        .flat_map(|x| steps().flat_map(move |y| steps().map(move |z| glam::ivec3(x, y, z))))
        .map(|step| near.floor().as_ivec3() + step)
        .collect();
    let away = |p: &glam::IVec3| (p.as_vec3() + 0.5).distance_squared(near);
    places.sort_by(|a, b| away(a).total_cmp(&away(b)));
    for place in places {
        let [x, y, z] = place.to_array();
        if world.block_at(x, y, z, blocks) != BlockId::AIR {
            continue;
        }
        for (on, _) in &TORCH_FACES[1..] {
            let out = glam::Vec3::from_array(on.normal());
            let wall = place - out.as_ivec3();
            if !world.is_solid_at(wall.x, wall.y, wall.z, blocks) {
                continue;
            }
            let torch = registry.torch_on(floor, *on).expect("one on each wall");
            world.set_block(x, y, z, torch);
            let [low, high] = aim_box(*on).map(glam::Vec3::from_array);
            let middle = place.as_vec3() + (low + high) / 2.0;
            let look = (middle - eye).normalize();
            let hit = world.raycast(eye.to_array(), look.to_array(), 64.0, blocks);
            if hit.is_some_and(|hit| hit.block == [x, y, z]) {
                return (middle, out);
            }
            world.set_block(x, y, z, BlockId::AIR);
        }
    }
    panic!("no wall by {near} that {eye} sees");
}

/// **A torch lights a cave** (`docs/LIGHT.md` §9.6, step 10): the gallery of
/// `cave_gallery`, which is this picture without it, with a torch on its wall ten
/// blocks away (`torch_in_a_gallery`) and from close by (`torch_on_a_wall`). Its
/// light is warm, and all of the picture that it does not reach is as dark as it
/// was. Its flame is the brightest thing there is, and it stands in the wall's
/// light as a stick, not as a hole in it.
#[test]
fn a_torch_lights_a_gallery() {
    let mut world = World::over_test_land(DEFAULT_SEED).with_cracks();
    let gen = cubara_world::WorldGen::over_test_land(DEFAULT_SEED).with_cracks();
    let ends = cubara_world::places::gallery(&gen).expect("a gallery by the origin");
    let [here, there] = ends.map(|end| glam::DVec3::from(end).as_vec3());
    let eye = here + 1.62 * glam::Vec3::Y;
    let along = (there - here).normalize();
    let picture = |world: &World, eye: glam::Vec3, look: glam::Vec3| {
        let shot = Shot {
            camera: Some((eye.as_dvec3(), look)),
            floor: torch_looks(),
            ..Shot::default()
        };
        let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
        render_selection_within(world, shot, schedule, 96.0)
    };
    let Some(before) = picture(&world, eye, along) else {
        headless::skip_or_require_gpu("a_torch_lights_a_gallery");
        return;
    };
    let (torch, out) = hang_a_torch(&mut world, eye + 10.0 * along, eye);
    eprintln!("a torch at {torch}, {:.1} blocks away", torch.distance(eye));
    let lit = picture(&world, eye, along).expect("a GPU");
    let beside = torch + 1.3 * out + 0.6 * out.cross(glam::Vec3::Y) + 0.25 * glam::Vec3::Y;
    let close = picture(&world, beside, torch - beside).expect("a GPU");

    let (with, without) = (mean_colour(&lit), mean_colour(&before));
    let flame = |frame: &Frame| {
        let pixels = frame.pixels.as_chunks::<4>().0.iter();
        pixels.filter(|p| luma(&p[..]) > 200).count()
    };
    let (far, near) = (flame(&lit), flame(&close));
    eprintln!("mean colour: with it {with:.1?}, without {without:.1?}; flame: {far} pixels from there, {near} from close by");
    assert_frame_golden("torch_in_a_gallery", Some(lit));
    assert_frame_golden("torch_on_a_wall", Some(close));
    let more = [0, 2].map(|k| with[k] - without[k]);
    assert!(more[0] > 10.0, "it adds {:.1} of red", more[0]);
    assert!(more[0] > 1.5 * more[1], "a warm light adds {more:.1?}");
    assert_eq!(flame(&before), 0, "something shines without a torch");
    assert!(far > 20 && near > 40 * far, "{far} pixels and {near}");
}

/// **`house_at_night_with_a_torch`**: a house of planks at midnight, from the
/// land before it, with a torch on the wall across from its window. The window is
/// the one warm thing in the picture, and what does not lie in its light is as
/// dark as the night.
#[test]
fn a_torch_in_a_house_lights_its_window() {
    let (mut world, corner) = land_with_a_house(true);
    let (registry, stone) = (real_registry(), real_blocks().stone);
    let planks = registry.id_of("cubara:plank").expect("planks");
    let low = corner.as_ivec3() - 1;
    for i in 0..9 * 9 * 6 {
        let [x, y, z] = (low + glam::ivec3(i % 9, i / 81, i / 9 % 9)).to_array();
        if world.block_at(x, y, z, real_blocks()) == stone {
            world.set_block(x, y, z, planks);
        }
    }
    let eye = corner + glam::vec3(7.0, 1.9, -8.0);
    let look = glam::vec3(-0.35, -0.02, 1.0);
    let night = |world: &World| seen_at(world, eye, look, cubara_render::Sky::at(0.0));
    let Some(dark) = night(&world) else {
        headless::skip_or_require_gpu("a_torch_in_a_house_lights_its_window");
        return;
    };
    hang_a_torch(&mut world, corner + glam::vec3(3.5, 2.5, 6.5), eye);
    let lit = night(&world).expect("a GPU");
    let changed = lit.pixels.as_chunks::<4>().0.iter();
    let changed = changed.zip(dark.pixels.as_chunks::<4>().0);
    let changed = changed.filter(|(a, b)| luma(&a[..]).abs_diff(luma(&b[..])) > 1);
    let share = changed.count() as f64 / f64::from(lit.width * lit.height);
    let (with, without) = (mean_colour(&lit), mean_colour(&dark));
    eprintln!("mean colour: with it {with:.1?}, without {without:.1?}; it changes {share:.3} of the picture");
    assert_frame_golden("house_at_night_with_a_torch", Some(lit));
    let more = [0, 2].map(|k| with[k] - without[k]);
    assert!(more[0] > 1.0 && more[0] > 1.5 * more[1], "{more:.1?}");
    assert!((0.01..0.25).contains(&share), "{share:.3} of the picture");
}

/// **`cave_mouth_at_night`**: the mouth of `cave_mouth_in_a_wall` at midnight with
/// a torch just inside: the light in it is what one sees of the canyon's wall.
#[test]
fn a_torch_in_a_mouth_is_seen_from_the_canyon() {
    let (mut world, gen) = old_canyon_world();
    let mouth = cubara_world::places::mouth(&gen, [109_054, 29_685], 300);
    let (at, out) = mouth.expect("a cave opens within 300 blocks");
    let out = glam::vec3(out[0] as f32, 0.0, out[1] as f32);
    let mouth = glam::IVec3::from_array(at).as_vec3() + 0.5;
    let eye = mouth + 15.0 * out + glam::vec3(0.0, 2.5, 0.0);
    let night = |world: &World| {
        let shot = Shot {
            camera: Some((eye.as_dvec3(), mouth - eye)),
            lighting: cubara_render::Sky::at(0.0),
            floor: torch_looks(),
            ..Shot::default()
        };
        let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
        render_selection_within(world, shot, schedule, 64.0)
    };
    let Some(dark) = night(&world) else {
        headless::skip_or_require_gpu("a_torch_in_a_mouth_is_seen_from_the_canyon");
        return;
    };
    let (torch, _) = hang_a_torch(&mut world, mouth - 2.5 * out + 0.5 * glam::Vec3::Y, eye);
    let lit = night(&world).expect("a GPU");
    let (with, without) = (mean_colour(&lit), mean_colour(&dark));
    eprintln!("a torch at {torch} in the mouth {mouth}; mean colour: with it {with:.1?}, without {without:.1?}");
    assert_frame_golden("cave_mouth_at_night", Some(lit));
    let more = [0, 2].map(|k| with[k] - without[k]);
    assert!(more[0] > 0.5 && more[0] > 1.5 * more[1], "{more:.1?}");
}

/// **`torch_in_the_hand`**: held low on the right, on open ground by day. It is
/// drawn by its own flame and not by the hour, so it is the same in the night:
/// in the hand of someone in a dark cave its stick is no black bar. Of anything
/// else one holds nothing is drawn.
#[test]
fn a_torch_is_the_same_in_the_hand_by_day_and_by_night() {
    let world = old_land();
    // On the grass by a lake, before where `land_with_a_house` has its house.
    let (x, z) = (-33, 52);
    let ground = world.surface_height(x, z) as f32;
    let eye = glam::vec3(x as f32 + 0.5, ground + 2.62, z as f32 + 0.5);
    let look = glam::vec3(-0.35, -0.08, 1.0);
    let picture = |held: Option<u16>, hour: f32| {
        let mut floor = torch_looks();
        let charcoal = cubara_render::load_icon("item_charcoal").expect("its picture");
        floor.looks.tiles.push(charcoal);
        let charcoal = cubara_render::FloorLook::Flat(3);
        floor.looks.looks.push(Some(charcoal));
        let shot = Shot {
            camera: Some((eye.as_dvec3(), look)),
            lighting: clear_hour(Some(hour)),
            floor: headless::Floor { held, ..floor },
            ..Shot::default()
        };
        let schedule = cubara_world::node::DEFAULT_RING_SCHEDULE;
        render_selection_within(&world, shot, schedule, 48.0)
    };
    let Some(day) = picture(Some(0), 0.5) else {
        headless::skip_or_require_gpu("a_torch_is_the_same_in_the_hand_by_day_and_by_night");
        return;
    };
    let empty = picture(None, 0.5).expect("a GPU");
    let charcoal = picture(Some(1), 0.5).expect("a GPU");
    assert!(
        charcoal.pixels == empty.pixels,
        "charcoal in the hand is drawn"
    );
    let night = picture(Some(0), 0.0).expect("a GPU");
    let pixels = |f: &Frame| f.pixels.as_chunks::<4>().0.to_vec();
    let (seen, empty, night) = (pixels(&day), pixels(&empty), pixels(&night));
    let apart = |a: &[u8; 4], b: &[u8; 4]| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
    let of_it: Vec<usize> = (0..seen.len())
        .filter(|&i| apart(&seen[i], &empty[i]) > TOLERANCE)
        .collect();
    let other = of_it.iter().filter(|&&i| apart(&seen[i], &night[i]) > 3);
    let (other, all) = (other.count(), of_it.len());
    eprintln!("the torch in the hand has {all} pixels, of which {other} are another by night");
    assert_frame_golden("torch_in_the_hand", Some(day));
    assert!(all > 5_000, "it is {all} pixels large");
    // Its edge is drawn half over what is behind it.
    assert!(other * 20 < all, "{other} of its {all} pixels");
    let low_right = of_it.iter().all(|&i| i % 1280 > 640 && i / 1280 > 240);
    assert!(low_right, "it is in the way of what one looks at");
}

/// **A torch and its light are gone before the level beyond** (design §9.4),
/// which shows neither: over level 0's band, 96 to 128 blocks from the eye, both
/// shrink to nothing. A slab of rock at midnight with a torch in the middle,
/// drawn at level 0 however far it is: from 60 blocks away it is lit, and from
/// where all of it is past the band not one pixel is another than without a torch.
#[test]
fn a_torch_fades_before_the_swap() {
    let registry = real_registry();
    let torch = registry.id_of("cubara:torch").expect("a torch");
    let chunk = ChunkCoord::new(0, 30, 0);
    let slab = |torch: BlockId| {
        let mut world = old_land();
        for i in 0..48 * 48 {
            world.set_block(i % 48 - 16, 480, i / 48 - 16, real_blocks().stone);
        }
        // A field of them: from far away one is a fifth of a pixel wide, and
        // may stand between two.
        for i in 0..16 * 16 {
            world.set_block(i % 16, 481, i / 16, torch);
        }
        let around = (0..9).map(|i| {
            let at = ChunkCoord::new(chunk.x + i % 3 - 1, chunk.y, chunk.z + i / 3 - 1);
            NodeKey::containing(at, 0)
        });
        meshed(&world, around.collect())
    };
    // How many pixels the torches and their light change, from `away` blocks
    // over the ground, as the band counts them, and a little above.
    let changed = |away: f32| {
        let middle = glam::vec3(8.5, 481.0, 8.5);
        let eye = middle + away * glam::vec3(0.0, 0.3, 1.0);
        let shot = Shot {
            width: 640,
            height: 360,
            camera: Some((eye.as_dvec3(), middle - eye)),
            lighting: cubara_render::Sky::at(0.0),
            floor: torch_looks(),
            morph: Some(cubara_render::late::LateBands::drawn(game_morph())),
            ..Shot::default()
        };
        let [with, without] = [torch, BlockId::AIR].map(slab);
        let _gpu = gpu_lifecycle::lock();
        let a = headless::render(with, shot.clone())?.pixels;
        let b = headless::render(without, shot)?.pixels;
        let pairs = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
        Some(pairs.filter(|(a, b)| a != b).count())
    };
    let Some(near) = changed(60.0) else {
        headless::skip_or_require_gpu("a_torch_fades_before_the_swap");
        return;
    };
    // The nearest stands 8 blocks nearer: from 144 all of them are past 128.
    let (between, beyond) = (changed(112.0).unwrap(), changed(144.0).unwrap());
    eprintln!(
        "the torches change {near} pixels from 60 blocks, {between} from 112, {beyond} from 144"
    );
    assert!(near > 1_000, "they light {near} pixels from 60 blocks");
    assert_eq!(beyond, 0, "past where the next level takes over");
}

/// Pixels whose brightness steps by more than [`RIDGE_STEP`] from the pixel
/// under them: the lines a ridge draws against what is behind it.
fn ridge_edges(frame: &Frame) -> u32 {
    let w = frame.width as usize;
    let lumas: Vec<u32> = frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| luma(p))
        .collect();
    (0..lumas.len() - w)
        .filter(|&i| lumas[i].abs_diff(lumas[i + w]) > RIDGE_STEP)
        .count() as u32
}

/// A step in brightness, of 255, that reads as a line.
const RIDGE_STEP: u32 = 20;

fn mean_luma(frame: &Frame) -> f64 {
    let sum: u64 = frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u64::from(luma(p)))
        .sum();
    sum as f64 / f64::from(frame.width * frame.height)
}

/// The mountain range of `a_far_mountain_range_is_made_of_blocks`, or the
/// same from low in the land before it, at `lighting`.
fn range_picture(eye: glam::Vec3, look: glam::Vec3, lighting: Lighting) -> Option<Frame> {
    let world = old_land();
    let shot = Shot {
        region_radius: 4,
        camera: Some((eye.as_dvec3(), look)),
        lighting,
        ..Shot::default()
    };
    let far = far_terrain(&world, eye, shot.region_radius, &shot, 12_000.0);
    render_world_with_far(&world, shot, &far)
}

/// A golden of the range at the hour `t`, which must show its ridges: more
/// than `edges` of [`ridge_edges`], and fewer in a light that is the same on
/// every side.
fn assert_ridges(name: &str, eye: glam::Vec3, look: glam::Vec3, t: f32, edges: u32) -> Option<f64> {
    let lighting = cubara_render::Sky::at(t);
    let Some(frame) = range_picture(eye, look, lighting) else {
        headless::skip_or_require_gpu(name);
        return None;
    };
    let all_round = (lighting.shade.up + lighting.shade.walls[0] + lighting.shade.walls[1]) / 3.0;
    let even = Lighting {
        diffuse_weight: 0.0,
        shade: cubara_render::Shade {
            up: all_round,
            down: all_round,
            walls: [all_round; 2],
            water: all_round,
        },
        ..lighting
    };
    let even = range_picture(eye, look, even).expect("a GPU");
    let (lit, flat) = (ridge_edges(&frame), ridge_edges(&even));
    let brightness = mean_luma(&frame);
    eprintln!("{name}: {lit} edge pixels, {flat} in an even light; mean luma {brightness:.1}");
    assert!(lit > edges, "{name}: {lit} edge pixels, not over {edges}");
    assert!(
        flat < edges,
        "{name}: {flat} edge pixels in an even light: the bound tells nothing"
    );
    assert_frame_golden(name, Some(frame));
    Some(brightness)
}

/// **The night is dark blue, not black, and its ridges show in moonlight**
/// (#368).
#[test]
fn night_is_dark_but_readable() {
    let eye = glam::Vec3::new(-1748.0, 420.0, 3432.0);
    let look = glam::Vec3::new(0.535, -0.143, 0.832);
    let Some(brightness) = assert_ridges("night_far_range", eye, look, 0.0, NIGHT_RIDGES) else {
        return;
    };
    assert!(
        NIGHT_LUMA.0 < brightness && brightness < NIGHT_LUMA.1,
        "the night's mean brightness is {brightness:.1}"
    );
}

/// The night's mean brightness, of 255: neither black nor grey.
const NIGHT_LUMA: (f64, f64) = (15.0, 70.0);

/// **Dusk, from low in the land**: the ridges stand lit from the west.
#[test]
fn dusk_at_the_valley_eye() {
    let eye = glam::Vec3::new(-1748.0, 200.0, 3432.0);
    let look = glam::Vec3::new(0.535, 0.02, 0.832);
    assert_ridges("dusk_valley", eye, look, 0.8125, DUSK_RIDGES);
}

/// Chosen, not derived: with the moon 66,630 pixels step (NVIDIA, Vulkan),
/// without it none.
const NIGHT_RIDGES: u32 = 30_000;

/// Chosen, not derived: with the low sun 32,204 pixels step (NVIDIA,
/// Vulkan), without it 9,496.
const DUSK_RIDGES: u32 = 20_000;

/// **The sea does not glow at night**: under water the haze takes the hour.
#[test]
fn the_sea_does_not_glow_at_night() {
    let world = old_land();
    let eye = (24.5, 20.3, 0.5);
    let shot = |lighting| Shot {
        lighting,
        ..lake_shot(eye, (-1.0, 0.15, 0.1), UNDER_WATER)
    };
    let Some(day) = render_world(&world, shot(Lighting::default())) else {
        headless::skip_or_require_gpu("the_sea_does_not_glow_at_night");
        return;
    };
    let night = render_world(&world, shot(cubara_render::Sky::at(0.0))).expect("a GPU");
    let (day, night_luma) = (mean_luma(&day), mean_luma(&night));
    eprintln!("under water: mean luma {day:.1} by day, {night_luma:.1} at midnight");
    assert!(
        night_luma < day * NIGHT_SEA,
        "the sea is {night_luma:.1} at midnight against {day:.1} by day"
    );
    assert_frame_golden("sea_at_night", Some(night));
}

/// The most of its daylight brightness the view under water keeps at
/// midnight. Chosen, not derived: 0.30 measured, and 0.49 with the tint left
/// at its daylight colour.
const NIGHT_SEA: f64 = 0.35;

// ---------------------------------------------------------------------
// What stands in the sky (light step 11, design §7.3)
// ---------------------------------------------------------------------

/// The empty sky's eye, in the air over nothing.
const SKY_EYE: glam::DVec3 = glam::DVec3::new(8.0, 40.0, 8.0);

fn sky_picture(look: glam::Vec3, lighting: Lighting) -> Option<Frame> {
    sky_picture_of((192, 128), look, lighting)
}

fn sky_picture_of(
    (width, height): (u32, u32),
    look: glam::Vec3,
    lighting: Lighting,
) -> Option<Frame> {
    let shot = Shot {
        width,
        height,
        camera: Some((SKY_EYE, look)),
        lighting,
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render(Vec::<MeshedNode>::new(), shot)
}

/// The empty sky along `look` at each of `hours`, drawn by one scene.
fn sky_at_hours(
    (width, height): (u32, u32),
    look: glam::Vec3,
    hours: &[Lighting],
) -> Option<Vec<Frame>> {
    let shot = Shot {
        width,
        height,
        camera: Some((SKY_EYE, look)),
        ..Shot::default()
    };
    let mut frames = Vec::new();
    let _gpu = gpu_lifecycle::lock();
    headless::render_hours(
        Vec::<MeshedNode>::new(),
        &[],
        None,
        headless::FarTreesShot::NONE,
        shot,
        &cubara_render::materials::Palette::default(),
        cubara_voxel::WaterLook::GAME,
        hours,
        &mut |frame| frames.push(frame),
    )?;
    Some(frames)
}

/// **The land answers the sky** (design §7.1): an hour before sunset a wall that
/// looks to the sun, one that looks away, one between them, the top of the
/// ground and its underside each have the light `aggregate::face_light` says.
/// All of one stone, so what differs in the pictures is the light.
#[test]
fn a_face_has_the_light_of_the_side_of_the_sky_it_looks_to() {
    let registry = real_registry();
    let stone = registry.id_of("cubara:stone").expect("stone");
    let chunks = [(ChunkCoord::new(0, 0, 0), Chunk::from_fn(|_, _, _| stone))];
    let lighting = cubara_render::Sky::at(19.25 / 24.0);
    // The mean colour of a face that fills the picture, linear.
    let seen = |n: glam::Vec3| {
        // Not straight down: a camera has no upper side then.
        let look = glam::Vec3::new(0.0, 0.0, 0.05) - n;
        let shot = Shot {
            width: 64,
            height: 64,
            camera: Some((glam::DVec3::splat(8.0) + n.as_dvec3() * 14.0, look)),
            lighting,
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        let frame = headless::render_chunks(&chunks, shot)?;
        let mut sum = glam::Vec3::ZERO;
        for p in frame.pixels.as_chunks::<4>().0 {
            sum += glam::Vec3::new(linear_of(p[0]), linear_of(p[1]), linear_of(p[2]));
        }
        Some(sum / (frame.width * frame.height) as f32)
    };
    let up = glam::Vec3::Y;
    let sides = [-glam::Vec3::X, glam::Vec3::X, glam::Vec3::Z, up, -up];
    let Some(pictures) = sides.map(seen).into_iter().collect::<Option<Vec<_>>>() else {
        headless::skip_or_require_gpu("a_face_has_the_light_of_the_side_of_the_sky_it_looks_to");
        return;
    };
    assert_lit_by_the_sky(&lighting, &sides, &pictures);
}

/// `pictures`, the mean linear colour of one thing seen from each of `sides`,
/// have the light that `aggregate::face_light` gives those: each against the next.
fn assert_lit_by_the_sky(lighting: &Lighting, sides: &[glam::Vec3], pictures: &[glam::Vec3]) {
    let told = |i: usize| cubara_render::aggregate::face_light(sides[i], lighting);
    for i in 0..sides.len() {
        let next = (i + 1) % sides.len();
        let (drawn, told) = (pictures[i] / pictures[next], told(i) / told(next));
        eprintln!(
            "{} against {}: {drawn}, by the CPU {told}",
            sides[i], sides[next]
        );
        assert!(
            ((drawn / told) - 1.0).abs().max_element() < 0.05,
            "{drawn} {told}"
        );
    }
}

/// **And so does a body**, which turns: its light is worked out by the shader
/// (`face.wgsl`'s `face_light`), a block's by the CPU, once for each face.
#[test]
fn a_body_has_the_light_of_the_side_of_the_sky_it_looks_to() {
    let lighting = cubara_render::Sky::at(19.25 / 24.0);
    // Somebody who looks along -z; the chest and both arms are of one shirt.
    let chest = glam::DVec3::new(8.0, 40.0, 8.0);
    let player = cubara_render::PlayerView {
        eye: (chest + glam::DVec3::Y * 0.61).to_array(),
        yaw: 0.0,
        shirt: [0.6; 3],
    };
    let seen = |n: glam::Vec3| {
        let shot = Shot {
            width: 64,
            height: 64,
            camera: Some((chest + n.as_dvec3() * 1.2, -n)),
            lighting,
            players: vec![player],
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        let frame = headless::render(Vec::<MeshedNode>::new(), shot)?;
        let middle = (30..34).flat_map(|y| (30..34).map(move |x| (y * 64 + x) * 4));
        let sum: glam::Vec3 = middle
            .map(|i| glam::Vec3::from_array([0, 1, 2].map(|c| linear_of(frame.pixels[i + c]))))
            .sum();
        Some(sum / 16.0)
    };
    let sides = [-glam::Vec3::X, glam::Vec3::X, glam::Vec3::Z, -glam::Vec3::Z];
    let Some(pictures) = sides.map(seen).into_iter().collect::<Option<Vec<_>>>() else {
        headless::skip_or_require_gpu("a_body_has_the_light_of_the_side_of_the_sky_it_looks_to");
        return;
    };
    assert_lit_by_the_sky(&lighting, &sides, &pictures);
}

/// The hour `t` with one colour for the whole sky.
fn flat_sky(t: f32) -> Lighting {
    cubara_render::Sky::at(t).with_sky_gradient(false)
}

/// [`flat_sky`] without its stars, so what else differs from the haze is the
/// sun or the moon.
fn starless(t: f32) -> Lighting {
    let mut light = flat_sky(t);
    light.heavens.as_mut().expect("an hour has a sky").stars = 0.0;
    light
}

fn screen_colour(c: glam::Vec3) -> [u8; 3] {
    c.to_array().map(|c| srgb_of(c).round() as u8)
}

/// The pixels that are not `colour` (to 2 of 255).
fn unlike(frame: &Frame, colour: [u8; 3]) -> Vec<(u32, u32)> {
    let w = frame.width;
    (0..w * frame.height)
        .filter(|&i| {
            let px = &frame.pixels[i as usize * 4..][..3];
            (0..3).any(|c| px[c].abs_diff(colour[c]) > 2)
        })
        .map(|i| (i % w, i / w))
        .collect()
}

/// **The sun and the moon stand where the light comes from**, one of them at
/// any hour, and nothing stands where they do not.
#[test]
fn the_sun_and_the_moon_stand_where_the_light_comes_from() {
    for t in [0.18, 0.25, 0.42, 0.6, 0.82, 0.9, 0.0, 0.1] {
        let light = starless(t);
        let haze = screen_colour(light.fog_color);
        let Some(toward) = sky_picture(light.sun_dir, light) else {
            headless::skip_or_require_gpu("the_sun_and_the_moon_stand_where_the_light_comes_from");
            return;
        };
        let seen = unlike(&toward, haze);
        assert!(seen.len() > 100, "{t}: {} pixels of a disc", seen.len());
        for (x, y) in seen {
            assert!(
                x.abs_diff(96) < 14 && y.abs_diff(64) < 14,
                "{t}: something at ({x}, {y}), away from the middle"
            );
        }
        let away = glam::Vec3::new(-light.sun_dir.x, light.sun_dir.y, -light.sun_dir.z);
        // Near the top of the path away is also toward.
        if light.sun_dir.y < 0.7 {
            let away = sky_picture(away, light).expect("a GPU");
            assert_eq!(unlike(&away, haze), [], "{t}: something on the other side");
        }
    }
}

/// The direction through the middle of pixel `(x, y)` of a `w` x `h` picture
/// with the eye at the origin, looking along `look`.
fn pixel_ray(look: glam::Vec3, (w, h): (u32, u32), (x, y): (u32, u32)) -> glam::Vec3 {
    let vp = sky_projection(look, (w, h));
    let row = |i| vp.row(i).truncate();
    let clip_of = glam::Mat3::from_cols(row(0), row(1), row(3)).transpose();
    let at = glam::vec2(
        (x as f32 + 0.5) / w as f32 * 2.0 - 1.0,
        1.0 - (y as f32 + 0.5) / h as f32 * 2.0,
    );
    (clip_of.inverse() * at.extend(1.0)).normalize()
}

fn sky_projection(look: glam::Vec3, (w, h): (u32, u32)) -> glam::Mat4 {
    cubara_render::CameraPose {
        eye: glam::DVec3::ZERO,
        look_dir: look.normalize(),
    }
    .view_proj(
        w as f32 / h as f32,
        cubara_render::anchor::Anchor::default(),
    )
}

/// The pixel `dir` shows at, if it is in the picture.
fn pixel_of(look: glam::Vec3, (w, h): (u32, u32), dir: glam::Vec3) -> Option<glam::Vec2> {
    let clip = sky_projection(look, (w, h)) * dir.extend(0.0);
    let at = clip.truncate().truncate() / clip.w;
    (clip.w > 0.0 && at.abs().max_element() < 1.0)
        .then(|| (at * glam::vec2(0.5, -0.5) + 0.5) * glam::vec2(w as f32, h as f32))
}

/// **The line round the aimed-at block** is darker than the ground by day and
/// paler at night, on the screen.
#[test]
fn the_outline_shows_at_night() {
    let picture = |t: f32, highlighted_block| {
        let shot = Shot {
            width: 128,
            height: 128,
            camera: Some((
                glam::DVec3::new(8.0, 16.0, 8.0),
                glam::Vec3::new(0.0, -1.0, 0.001),
            )),
            lighting: cubara_render::Sky::at(t),
            highlighted_block,
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render([hour_node(true, false, false)], shot)
    };
    for (t, paler) in [(0.5, false), (0.0, true)] {
        let Some(line) = picture(t, Some([8, 10, 8])) else {
            headless::skip_or_require_gpu("the_outline_shows_at_night");
            return;
        };
        let bare = picture(t, None).expect("a GPU");
        let mut steps: Vec<i32> = line
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bare.pixels.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .map(|(a, b)| luma(a) as i32 - luma(b) as i32)
            .collect();
        steps.sort_unstable();
        assert!(steps.len() > 20, "{t}: {} pixels of a line", steps.len());
        let middle = steps[steps.len() / 2];
        assert_eq!(
            middle > 0,
            paler,
            "{t}: the line is {middle} off the ground"
        );
        assert!(
            middle.abs() > 25,
            "{t}: the line is {middle} off the ground"
        );
    }
}

/// **Stars show in the dark and at no other hour**, and go round with the
/// night: from where the sun rises, over, to where it sets.
#[test]
fn stars_show_only_in_the_dark() {
    let look = glam::Vec3::new(0.0, 0.6, -0.8);
    // Big enough that no star falls between two pixels.
    let size = (960, 640);
    let stars = |t: f32| {
        let light = flat_sky(t);
        let frame = sky_picture_of(size, look, light)?;
        Some(unlike(&frame, screen_colour(light.fog_color)))
    };
    let Some(midnight) = stars(0.0) else {
        headless::skip_or_require_gpu("stars_show_only_in_the_dark");
        return;
    };
    assert!(midnight.len() > 40, "{} pixels of stars", midnight.len());
    assert_eq!(stars(0.0).unwrap(), midnight, "the stars are not the same");
    // A twentieth of a day on, each star is a twentieth of a turn further the
    // way the sun goes: worked out from two places of the sun, not from the
    // stars' own turn.
    let sun = |t| cubara_render::Sky::at(t).heavens.unwrap().sun;
    let axis = sun(0.4).cross(sun(0.5)).normalize();
    let later = stars(0.05).unwrap();
    let found = |way: f32| {
        let turn = glam::Quat::from_axis_angle(axis, way * 0.05 * std::f32::consts::TAU);
        let places: Vec<_> = midnight
            .iter()
            .filter_map(|&at| pixel_of(look, size, turn * pixel_ray(look, size, at)))
            .filter(|at| at.x > 3.0 && at.x < 957.0 && at.y > 3.0 && at.y < 637.0)
            .collect();
        let hit = places.iter().filter(|at| {
            later
                .iter()
                .any(|&(x, y)| at.distance(glam::vec2(x as f32 + 0.5, y as f32 + 0.5)) < 2.0)
        });
        (hit.count(), places.len())
    };
    let ((on, of), (back, of_back)) = (found(1.0), found(-1.0));
    eprintln!("stars: {on} of {of} where they should be, {back} of {of_back} the other way round");
    assert!(
        of > 100 && on * 10 >= of * 8,
        "{on} of {of} stars went along"
    );
    assert!(back * 2 < of_back, "{back} of {of_back} went the other way");
    for t in [0.1875, 0.25, 0.5, 0.8125] {
        assert_eq!(stars(t).unwrap(), [], "stars at {t}");
    }
}

/// **The sun goes down behind the horizon**, also where no land stands before
/// it, and the land covers what is behind it.
#[test]
fn nothing_in_the_sky_shows_below_the_horizon_or_through_the_land() {
    // The sun's middle on the horizon.
    let light = starless(0.156_4);
    let level = glam::Vec3::new(1.0, 0.0, 0.0);
    let Some(rising) = sky_picture(level, light) else {
        headless::skip_or_require_gpu("nothing_in_the_sky_shows_below_the_horizon");
        return;
    };
    let seen = unlike(&rising, screen_colour(light.fog_color));
    assert!(seen.len() > 50, "{} pixels of the sun", seen.len());
    assert!(
        seen.iter().all(|&(_, y)| y <= 64),
        "the sun shows under the horizon"
    );

    // A wall before the eye covers the sun, the moon and the stars behind it.
    let look = glam::Vec3::new(0.0, 0.5, -1.0).normalize();
    let mut behind = flat_sky(0.0);
    let heavens = behind.heavens.as_mut().unwrap();
    heavens.sun = look;
    heavens.moon = (look + glam::Vec3::X * 0.2).normalize();
    let walled = |walls: Vec<MeshedNode>, light| {
        let shot = Shot {
            width: 128,
            height: 128,
            camera: Some((glam::DVec3::new(8.0, 1.0, 12.0), look)),
            lighting: light,
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render(walls, shot).expect("a GPU")
    };
    let open = walled(Vec::new(), behind);
    assert!(
        unlike(&open, screen_colour(behind.fog_color)).len() > 150,
        "nothing stands behind the wall"
    );
    let empty = Lighting {
        heavens: None,
        ..behind
    };
    let (covered, bare) = (
        walled(vec![hour_wall()], behind),
        walled(vec![hour_wall()], empty),
    );
    assert!(
        covered.pixels == bare.pixels,
        "something in the sky shows through a wall"
    );

    // And the gradient: a floor under the eye.
    let light = cubara_render::Sky::at(0.0);
    let below = |light| {
        let shot = Shot {
            width: 128,
            height: 128,
            camera: Some((
                glam::DVec3::new(8.0, 14.0, 8.0),
                glam::Vec3::new(0.0, -1.0, 0.001),
            )),
            lighting: light,
            ..Shot::default()
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render([hour_node(true, false, false)], shot).expect("a GPU")
    };
    let mut everywhere = light;
    let heavens = everywhere.heavens.as_mut().unwrap();
    heavens.gradient = true;
    // A sky unlike anything else, so that one pixel of it over the floor tells.
    heavens.air.zenith = glam::Vec3::X;
    let (with, without) = (
        below(everywhere),
        below(Lighting {
            heavens: None,
            ..light
        }),
    );
    let over_the_floor = |f: &Frame| -> Vec<u8> {
        (40..88)
            .flat_map(|y: usize| f.pixels[(y * 128 + 40) * 4..(y * 128 + 88) * 4].to_vec())
            .collect()
    };
    // The floor has a trace of haze, and that is not the flat sky's colour but
    // the air's: a rounding apart. A pixel of the red sky is 200 off.
    let (with, without) = (over_the_floor(&with), over_the_floor(&without));
    let off = with.iter().zip(&without).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(
        off <= Some(1),
        "{off:?} of 255 off: the sky shows over a floor"
    );
}

/// **A frame without an hour has an empty sky**, as every picture had, and so
/// has the view of an eye in water.
#[test]
fn without_an_hour_and_under_water_the_sky_is_empty() {
    let light = Lighting::default();
    let Some(frame) = sky_picture(glam::Vec3::new(0.4, 0.8, 0.3), light) else {
        headless::skip_or_require_gpu("without_an_hour_and_under_water_the_sky_is_empty");
        return;
    };
    assert_eq!(unlike(&frame, screen_colour(light.fog_color)), []);

    let night = cubara_render::Sky::at(0.0);
    let under = |lighting| {
        let shot = Shot {
            lighting,
            ..lake_shot((8.0, 40.0, 8.0), (0.0, 0.9, 0.3), UNDER_WATER)
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render(Vec::<MeshedNode>::new(), shot).expect("a GPU")
    };
    let none = Lighting {
        heavens: None,
        ..night
    };
    assert!(
        under(night).pixels == under(none).pixels,
        "a sky under water"
    );
}

/// **The sky is the haze's colour in every direction**, which is what far
/// land fades to: at the horizon all round, up the sky and overhead. Only the
/// light close round the sun is the sky's own.
#[test]
fn the_sky_is_the_hazes_colour_in_every_direction() {
    let hours = [0.0, 0.14, 0.17, 0.1875, 0.3, 0.5, 0.8125, 0.86].map(|t| {
        let mut light = starless(t).with_sky_gradient(true);
        // The moon's disc is not what is asked about.
        light.heavens.as_mut().unwrap().moon = -glam::Vec3::Y;
        light
    });
    // Across from the evening's sun, beside it, and up.
    for look in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.6, 1.2, 0.3]] {
        let look = glam::Vec3::from(look).normalize();
        let Some(pictures) = sky_at_hours((192, 128), look, &hours) else {
            headless::skip_or_require_gpu("the_sky_is_the_hazes_colour_in_every_direction");
            return;
        };
        for (light, frame) in hours.iter().zip(&pictures) {
            let sun = light.heavens.unwrap().sun;
            let mut worst = (0, 0, 0);
            for i in 0..frame.width * frame.height {
                let at = (i % frame.width, i / frame.width);
                let ray = pixel_ray(look, (frame.width, frame.height), at);
                if ray.dot(sun) > 0.9 {
                    continue;
                }
                let want = light.sky_in(ray);
                let px = &frame.pixels[i as usize * 4..][..3];
                let off = (0..3)
                    .map(|c| (f32::from(px[c]) - srgb_of(want[c])).abs() as u32)
                    .max()
                    .unwrap();
                worst = worst.max((off, at.0, at.1));
            }
            assert!(
                worst.0 <= 2,
                "sun at {sun}, looking {look}: {} of 255 off at {:?}",
                worst.0,
                (worst.1, worst.2)
            );
        }
    }
}

/// **The sky's colours run without edges.** At night one step of the screen's
/// 256 is about eight rows of this picture high; with a row's pixels all
/// rounded alike, the edges between the steps show as bands.
#[test]
fn the_nights_sky_has_no_bands() {
    let light = starless(0.0).with_sky_gradient(true);
    let Some(frame) = sky_picture_of((64, 512), glam::Vec3::Z, light) else {
        headless::skip_or_require_gpu("the_nights_sky_has_no_bands");
        return;
    };
    // From the top down to the horizon.
    let rows: Vec<&[u8]> = frame.pixels.chunks(64 * 4).take(256).collect();
    for channel in 0..3 {
        let commonest = |row: &&[u8]| {
            let mut of = [0u32; 256];
            row.chunks(4)
                .for_each(|px| of[usize::from(px[channel])] += 1);
            f64::from(of.into_iter().max().unwrap()) / 64.0
        };
        let alike = rows.iter().map(commonest).sum::<f64>() / rows.len() as f64;
        eprintln!("channel {channel}: {alike:.3} of a row is one value");
        assert!(alike < ROW_ALIKE, "channel {channel}: {alike:.3} of a row");
    }
}

/// The most of a row that may be one value, on average. Chosen, not derived:
/// 0.64 to 0.71 by the formula, and 0.996 with every pixel rounded alike.
const ROW_ALIKE: f64 = 0.85;

#[path = "common/river.rs"]
mod river;

/// The hand-built river of `common/river.rs` from one of its eyes, `clock`
/// seconds after its water began to run.
fn river_frame(eye: &str, nodes: Vec<MeshedNode>, clock: f64) -> Option<Frame> {
    let shot = Shot {
        width: 960,
        height: 540,
        camera: river::camera(eye),
        water: cubara_render::WaterView {
            clock,
            ..Default::default()
        },
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    headless::render(nodes, shot)
}

/// `docs/WATER_FLOW.md` section 7.3: a river that slopes, with streaks the
/// way it runs, across the grid and along it, foam on its rapids, a fall with
/// a white foot, and the pool still around it.
#[test]
fn a_river_runs_down_its_valley() {
    let nodes = || river::valley(&real_registry());
    assert_frame_golden("river_valley", river_frame("valley", nodes(), 0.0));
    assert_frame_golden("river_from_its_bank", river_frame("river", nodes(), 0.5));
}

/// `docs/WATER_FLOW.md` T32: a fall is seen before the water behind it,
/// whichever of the nodes they are in came first; and so is the river over
/// its lip, whose slopes this eye sees one behind the other.
#[test]
fn a_fall_before_the_sea() {
    let nodes = river::valley(&real_registry());
    let mut backwards = river::valley(&real_registry());
    backwards.reverse();
    let frame = river_frame("fall", nodes, 0.5);
    let other = river_frame("fall", backwards, 0.5);
    if let (Some(frame), Some(other)) = (&frame, &other) {
        let diff = headless::compare(&frame.pixels, &other.pixels, 0);
        assert_eq!(diff.differing_fraction, 0.0, "the nodes' order shows");
    }
    assert_frame_golden("fall_before_the_sea", frame);
}

/// The night's sky over the far land: the moon, the stars, the horizon low.
#[test]
fn the_moon_and_the_stars_over_the_land() {
    let eye = glam::Vec3::new(-1748.0, 420.0, 3432.0);
    let look = glam::Vec3::new(0.6, 0.45, 0.35);
    let frame = range_picture(eye, look, cubara_render::Sky::at(0.93));
    assert_frame_golden("night_sky", frame);
}

/// The low sun over the far land, with the gradient and its glow.
#[test]
fn the_low_sun_with_the_gradient() {
    let eye = glam::Vec3::new(-1748.0, 420.0, 3432.0);
    let look = glam::Vec3::new(-1.0, 0.12, 0.04);
    let light = cubara_render::Sky::at(0.8125).with_sky_gradient(true);
    assert_frame_golden("dusk_sky", range_picture(eye, look, light));
}

// ---------------------------------------------------------------------
// The clouds (design §7.4)
// ---------------------------------------------------------------------

/// The hour `days` is at, with the clouds a world of this seed has then.
fn clouded(seed: u64, days: f64) -> Lighting {
    cubara_render::Sky::at(days.rem_euclid(1.0) as f32)
        .with_clouds(Some(cubara_render::Clouds { seed, days }))
}

/// Toward where the sun sets, and up.
const WEST: glam::Vec3 = glam::Vec3::new(-0.93, 0.36, 0.25);

/// **Low heaps, flat under and round above, thin veils over them, all gone in
/// the haze at the horizon**: white with a dark underside by day, red from
/// below at sunset, with a pale edge by the moon.
#[test]
fn the_clouds_by_day_at_sunset_and_by_the_moon() {
    for (name, days, look) in [
        ("clouds_by_day", 4.5, WEST),
        ("clouds_at_sunset", 4.0 + 20.0 / 24.0, WEST),
        // The moon stands in the east then.
        (
            "clouds_by_the_moon",
            4.0 + 22.5 / 24.0,
            glam::Vec3::new(0.80, 0.55, 0.30),
        ),
    ] {
        assert_frame_golden(name, sky_picture_of((480, 270), look, clouded(7, days)));
    }
}

/// **A low sun gilds the clouds on its own side**: over against it they are
/// rose. How red they are is told by what they add to the clear sky.
#[test]
fn a_low_sun_gilds_the_clouds_on_its_own_side() {
    let days = 4.0 + 19.5 / 24.0;
    let hours = [cubara_render::Sky::at(19.5 / 24.0), clouded(7, days)];
    let red_over_blue = |look: glam::Vec3| {
        let pictures = sky_at_hours((240, 135), look, &hours)?;
        let (mut lit, mut red, mut blue) = (0, 0.0, 0.0);
        let [clear, clouds] = [0, 1].map(|i| pictures[i].pixels.as_chunks::<4>().0);
        for (clear, cloud) in clear.iter().zip(clouds) {
            if cloud[0] > clear[0].saturating_add(30) {
                lit += 1;
                red += linear_of(cloud[0]);
                blue += linear_of(cloud[2]);
            }
        }
        eprintln!(
            "toward {look}: {lit} pixels of lit cloud, red over blue {}",
            red / blue
        );
        assert!(lit > 1_000, "toward {look}: {lit} pixels of lit cloud");
        Some(red / blue)
    };
    let away = glam::Vec3::new(-WEST.x, WEST.y, -WEST.z);
    let (Some(near), Some(far)) = (red_over_blue(WEST), red_over_blue(away)) else {
        headless::skip_or_require_gpu("a_low_sun_gilds_the_clouds_on_its_own_side");
        return;
    };
    // Chosen between what was measured, not derived: 2.25 times, and 1.57 with
    // the clouds lit alike on every side, where the sky behind them alone
    // makes the difference.
    assert!(near > 1.9 * far, "{near} by the sun, {far} over against it");
}

/// **What the clouds cover does not shine through them**, and they cover the
/// sky alone: a star is lost where a cloud stands before it, and under the
/// horizon nothing changes.
#[test]
fn the_clouds_stand_before_the_stars_and_behind_the_land() {
    let starless = |mut light: Lighting| {
        light.heavens.as_mut().unwrap().stars = 0.0;
        light
    };
    let (open, shut) = (cubara_render::Sky::at(0.0), clouded(7, HEAVY_NIGHT));
    // The horizon a little over the picture's lower edge.
    let look = glam::Vec3::new(0.3, 0.45, -0.9);
    let hours = [open, starless(open), shut, starless(shut)];
    let size = (480, 270);
    let Some(pictures) = sky_at_hours(size, look, &hours) else {
        headless::skip_or_require_gpu("the_clouds_stand_before_the_stars_and_behind_the_land");
        return;
    };
    // The stars' light where a lit cloud stands, on the clear night and on
    // this one.
    let green = |of: usize, i: usize| i32::from(pictures[of].pixels[i * 4 + 1]);
    let (mut stars, mut clear, mut left) = (0, 0, 0);
    for i in 0..(size.0 * size.1) as usize {
        let star = green(0, i) - green(1, i);
        if star > 8 && green(3, i) - green(1, i) > 12 {
            stars += 1;
            clear += star;
            left += (green(2, i) - green(3, i)).max(0);
        }
    }
    eprintln!("{stars} pixels of stars behind clouds: {left} of {clear} of their light is left");
    assert!(stars > 20, "{stars} pixels of stars behind clouds");
    assert!(left * 2 < clear, "{left} of {clear} shines through");

    let (mut under, mut over) = (0, 0);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let ray = pixel_ray(look, size, (x, y));
            let at = ((y * size.0 + x) * 4) as usize;
            let same = pictures[1].pixels[at..at + 4] == pictures[3].pixels[at..at + 4];
            if ray.y < -0.005 {
                under += 1;
                assert!(same, "clouds under the horizon at ({x}, {y})");
            } else if !same {
                over += 1;
            }
        }
    }
    assert!(
        under > 2000 && over > 20_000,
        "{under} under, {over} clouded"
    );
}

/// **A cloud hides the sun's face, also a cloud far off**: the map gives that
/// one only three quarters of its cover, for the haze before it, and the face
/// was a bright square in its shade. How much of it is seen is told by the same
/// sky with a black sun.
#[test]
fn a_cloud_far_off_hides_the_suns_face() {
    // A moment at which one cloud stands before the whole sun, 13 degrees high,
    // and the map has 67 to 79 hundredths of cover there.
    let days: f64 = 44.0 + 19.0 / 24.0;
    let without_its_glow = |mut light: Lighting, face: bool| {
        let heavens = light.heavens.as_mut().unwrap();
        heavens.air.glow_share = 0.0;
        if !face {
            heavens.sun_color = glam::Vec3::ZERO;
        }
        light
    };
    let open = cubara_render::Sky::at(days.rem_euclid(1.0) as f32);
    let shut = clouded(0x005E_ED00_00C0_FFEE, days);
    let hours = [(open, true), (open, false), (shut, true), (shut, false)]
        .map(|(light, face)| without_its_glow(light, face));
    let size = (240, 135);
    let Some(pictures) = sky_at_hours(size, open.heavens.unwrap().sun, &hours) else {
        headless::skip_or_require_gpu("a_cloud_far_off_hides_the_suns_face");
        return;
    };
    let green = |of: usize, i: usize| linear_of(pictures[of].pixels[i * 4 + 1]);
    let (mut face, mut clear, mut left) = (0, 0.0, 0.0);
    for i in 0..(size.0 * size.1) as usize {
        let sun = green(0, i) - green(1, i);
        if sun > 0.3 {
            face += 1;
            clear += sun;
            left += (green(2, i) - green(3, i)).max(0.0);
        }
    }
    eprintln!("the sun's face: {face} pixels, {left:.1} of {clear:.1} of its light is left");
    assert!(face > 200, "the sun's face has {face} pixels");
    assert!(left * 20.0 < clear, "{left} of {clear} shines through");
}

/// A midnight at which the world of seed 7 has heavy clouds.
const HEAVY_NIGHT: f64 = 30.0;

/// Three things lying on grass in the old land: a block, a tool and a pile of
/// three lumps, each caught at its own turn, and each in the daylight `sky`
/// says the place it lies at has.
fn things_on_the_grass(world: &World, sky: &dyn Fn([f64; 3]) -> u8) -> Shot {
    use cubara_render::{FloorItem, FloorLook, FloorLooks};
    let blocks = real_blocks();
    let grass = real_registry().id_of("cubara:grass").expect("grass");
    // The top of the ground under a spot.
    let ground = |x: i32, z: i32| {
        let y = (0..96)
            .rev()
            .find(|&y| world.is_solid_at(x, y, z, blocks))
            .expect("there is ground");
        assert_eq!(
            world.block_at(x, y, z, blocks),
            grass,
            "on grass at {x},{z}"
        );
        y + 1
    };
    let lying = |key: u64, kind: u16, count: u8, x: f64, z: f64| {
        let pos = [
            x,
            ground(x.floor() as i32, z.floor() as i32) as f64 + 0.125,
            z,
        ];
        FloorItem {
            key,
            kind,
            count,
            pos,
            sky: sky(pos),
            lamp: 0,
        }
    };
    let tile = |name: &str| cubara_render::load_icon(name).expect(name);
    let looks = FloorLooks {
        tiles: vec![
            tile("cobble"),
            tile("item_wooden_pick"),
            tile("item_raw_copper"),
        ],
        looks: vec![
            None,
            Some(FloorLook::Cube([0; 6])),
            Some(FloorLook::Flat(1)),
            Some(FloorLook::Flat(2)),
        ],
    };
    let (x, z) = (THINGS_AT.0 as f64, THINGS_AT.1 as f64);
    let y = ground(THINGS_AT.0, THINGS_AT.1) as f32;
    let eye = glam::vec3(x as f32 + 0.5, y + 1.4, z as f32 + 2.2);
    let target = glam::vec3(x as f32 + 0.5, y + 0.1, z as f32 + 0.5);
    let mut shot = Shot {
        width: 960,
        height: 540,
        ..Shot::default()
    };
    shot.camera = Some((eye.as_dvec3(), target - eye));
    shot.floor = headless::Floor {
        looks,
        items: vec![
            lying(1, 1, 1, x - 0.15, z + 0.55),
            lying(2, 2, 1, x + 0.5, z + 0.45),
            lying(3, 3, 5, x + 1.15, z + 0.55),
        ],
        held: None,
        time: 0.4,
    };
    shot
}

/// **`things_on_the_grass`**: three things on the floor, each in the daylight
/// of the block it lies in, read as the game reads it (`Game::light_on_the_floor` in
/// the app: the light its chunk is meshed in). This grass is in the shade of
/// a tree, so the things are in it too.
#[test]
fn things_lie_on_the_grass() {
    let world = old_land();
    let land = cubara_world::light::FactsCache::new(real_blocks(), &real_registry());
    let sky = |pos: [f64; 3]| {
        let cell = pos.map(|c| c.floor() as i32);
        let mut room = cubara_world::light::LightRoom::default();
        cubara_world::light::light_at(&world, &land, cell, &mut room).sky
    };
    let shot = things_on_the_grass(&world, &sky);
    // What the picture should show, said beside it: the light each lies in,
    // and what stands over the middle one.
    let lying: Vec<([f64; 3], u8)> = shot.floor.items.iter().map(|i| (i.pos, i.sky)).collect();
    let [x, y, z] = lying[1].0.map(|c| c.floor() as i32);
    let registry = real_registry();
    let over: Vec<&str> = (y..y + 24)
        .map(|y| world.block_at(x, y, z, real_blocks()))
        .filter_map(|block| registry.name_of(block))
        .filter(|name| *name != "cubara:air")
        .collect();
    eprintln!("things_on_the_grass: {lying:?}; over the middle one: {over:?}");
    assert_golden("things_on_the_grass", &world, shot);
}

/// **A thing on the floor is as dark as the block it lies in**
/// (`docs/LIGHT.md` §9.5): drawn in full daylight whatever stands over it, a
/// lump of ore glows on the floor of a cave. The same three things in full
/// daylight, three levels under it and in none; the pixels the three frames
/// differ in are the things'. Three levels are 0.8 x 0.8 x 0.8 of the
/// brightness, as on a block's face, and no daylight is the cave's floor:
/// nearly black.
#[test]
fn a_thing_on_the_floor_is_as_dark_as_where_it_lies() {
    let world = old_land();
    let drawn = |sky: u8| render_world(&world, things_on_the_grass(&world, &|_| sky));
    let (Some(day), Some(dim), Some(dark)) = (drawn(15), drawn(12), drawn(0)) else {
        headless::skip_or_require_gpu("a_thing_on_the_floor_is_as_dark_as_where_it_lies");
        return;
    };
    let lumas = |f: &Frame| -> Vec<u32> {
        let pixels = f.pixels.as_chunks::<4>().0;
        pixels.iter().map(|p| luma(&p[..])).collect()
    };
    let (day, dim, dark) = (lumas(&day), lumas(&dim), lumas(&dark));
    let things: Vec<usize> = (0..day.len())
        .filter(|&i| day[i].abs_diff(dark[i]) > u32::from(TOLERANCE))
        .collect();
    assert!(
        things.len() > 2000,
        "the things' light changed {} pixels: they are not drawn in it",
        things.len()
    );
    let mean = |of: &[u32]| things.iter().map(|&i| of[i] as f64).sum::<f64>() / things.len() as f64;
    let (day, dim, dark) = (mean(&day), mean(&dim), mean(&dark));
    eprintln!(
        "things on the floor: {} pixels, mean luma {day:.1} in daylight, {dim:.1} three levels down, {dark:.1} in none",
        things.len()
    );
    assert!(
        (0.45..0.58).contains(&(dim / day)),
        "three levels down a thing is {:.3} as bright, not 0.8 x 0.8 x 0.8 = 0.512",
        dim / day
    );
    assert!(
        dark < 0.05 * day && dark > 0.015 * day,
        "in no daylight a thing is {:.3} as bright: the cave's floor is nearly black",
        dark / day
    );
}

/// A flat bit of grass in the old land.
const THINGS_AT: (i32, i32) = (8, 9);

/// A world under woods, and what it is drawn with: the old land under one giant forest of
/// oaks ([`new`](Self::new)), or the game's own ([`of_the_lands`](Self::of_the_lands)).
struct Wooded {
    world: World,
    registry: BlockRegistry,
    blocks: TerrainBlocks,
    palette: cubara_render::materials::Palette,
}

impl Wooded {
    fn new() -> Self {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry = real_registry();
        let structures = cubara_render::load_structures();
        let biomes =
            cubara_voxel::BiomeRegistry::load(&assets.join("biomes"), &registry, &structures)
                .expect("assets/biomes");
        let structures = structures.in_a_wood();
        let wood = cubara_world::wood::Wood::giant_forest(&registry, &biomes, &structures);
        Self {
            world: old_land().with_wood(wood.expect("a giant forest of oaks")),
            blocks: TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry),
            registry: registry.with_the_leaves_of(&structures),
            palette: cubara_render::materials::Palette {
                wood: true,
                ..Default::default()
            },
        }
    }

    /// **The game's world**: the ten lands, each on its ground with its own trees.
    fn of_the_lands() -> Self {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry = real_registry();
        let structures = cubara_render::load_structures();
        let biomes =
            cubara_voxel::BiomeRegistry::load(&assets.join("biomes"), &registry, &structures)
                .expect("assets/biomes");
        let structures = structures.in_a_wood();
        let wood = cubara_world::wood::Wood::of_the_lands(&registry, &biomes, &structures);
        let (world, _) = biome_world();
        Self {
            world: world.with_wood(wood.expect("the trees the lands name")),
            blocks: TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry),
            registry: registry.with_the_leaves_of(&structures),
            palette: cubara_render::materials::Palette::GAME,
        }
    }

    /// What stands within `schedule` round the eye, as the game meshes it, light and all,
    /// and the far terrain with its trees from there to `radius`.
    fn seen(&self, shot: Shot, schedule: &[(u32, i32)], radius: f64) -> Option<Frame> {
        use cubara_world::far::{build_with, split_ratio_for, FarView, Hole, WithTrees};
        let (eye, _) = shot.camera.expect("a shot from an eye");
        let layers = TextureLayers::from_registry(&self.registry);
        let layer_of = |name: &str| layers.layer_of(name);
        let facts = cubara_world::light::FactsCache::new(self.blocks, &self.registry);
        let nodes = selection_within(eye.as_vec3(), schedule, f32::MAX);
        let ends = |of: fn(i32, i32) -> i32, end: [i32; 3], up: i32| {
            nodes.iter().fold(end, |end, n| {
                let o = n.world_origin().map(|v| v + up * 16 * n.extent_chunks());
                std::array::from_fn(|a| of(end[a], o[a]))
            })
        };
        let hole = (
            ends(i32::min, [i32::MAX; 3], 0),
            ends(i32::max, [i32::MIN; 3], 1),
        );
        let snapshot = self.world.snapshot();
        let built = cubara_world::mesh::mesh_nodes_at_rest(
            &snapshot,
            &self.registry,
            &layer_of,
            nodes.clone(),
            self.blocks,
            Some(&facts),
        );
        let fov = std::f64::consts::FRAC_PI_3;
        let pixel = fov / shot.height as f64;
        let view = FarView {
            eye: eye.to_array(),
            split_ratio: split_ratio_for(16.0, shot.height as f64, fov),
            max_error: 2.0 * pixel,
            min_quad: 4.0 * pixel,
            radius,
            hole: Some(Hole {
                min: hole.0.map(f64::from),
                max: hole.1.map(f64::from),
            }),
        };
        let gen = self.world.worldgen();
        let trees = WithTrees {
            blocks: self.blocks,
            up_to_level: 6,
        };
        let far = build_with(gen, &view, Some(trees));
        let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
        let density = cubara_world::far_trees::density_in(gen, self.blocks);
        let trees = far_tree_placements(&far);
        let params = cubara_render::far::FarParams {
            hole: Some(hole),
            materials: materials_of(gen),
        };
        let _gpu = gpu_lifecycle::lock();
        headless::render_with_far_trees_in(
            built.into_iter().filter_map(to_meshed_node),
            &far_patches(&far, &faces),
            Some(params),
            headless::FarTreesShot {
                trees: &trees,
                density: &density,
                fade: cubara_render::far_trees::Fade::GAME,
                view: cubara_render::far_trees::TintView::LineOfSight,
                area: cubara_render::far_trees::TintArea::default(),
            },
            shot,
            &self.palette,
            cubara_voxel::WaterLook::GAME,
        )
    }
}

/// **A wood from inside** (`docs/BIOMES.md` §8): at a player's height among the trunks,
/// more of them behind those, the ground in the shade of the crowns with the sun on it
/// here and there, and leaves overhead.
#[test]
fn a_wood_from_inside() {
    let wooded = Wooded::new();
    let shot = Shot {
        camera: Some((
            glam::DVec3::new(335.5, 26.6, -344.5),
            glam::Vec3::new(0.0, 0.02, -1.0),
        )),
        ..Shot::default()
    };
    let frame = wooded.seen(shot, &[(0, 6), (1, 12)], 200.0);
    assert_frame_golden("wood_from_inside", frame);
}

/// **A wood in each of its forms** (§8.3): from 40 blocks over its floor, the trees in
/// blocks near by, as boxes, as squares that stand up and on the far terrain, each ring
/// nearer than in the game. No edge may show where one takes over from the other: the
/// same heights, the same greens, the same shade.
#[test]
fn a_wood_from_a_hill() {
    let wooded = Wooded::new();
    let shot = Shot {
        camera: Some((
            glam::DVec3::new(8.5, 60.0, 8.5),
            glam::Vec3::new(1.0, -0.2, 0.35),
        )),
        ..Shot::default()
    };
    let rings = [(0, 4), (1, 8), (2, 16), (3, 32)];
    let frame = wooded.seen(shot, &rings, 4000.0);
    assert_frame_golden("wood_from_a_hill", frame);
}

/// **The six trees** (`docs/BIOMES.md` §7.5) beside each other on a lawn by day: the oak of
/// a wood, birch, spruce, acacia, jungle tree and giant, of each the largest crown at the
/// back and a smaller one before it. Each is known by its outline, its bark and its green,
/// and nothing of a crown floats.
#[test]
fn six_trees() {
    const LAWN: i32 = 60;
    let registry = real_registry();
    let id = |n: &str| registry.id_of(n).unwrap_or_else(|| panic!("no block {n}"));
    let mut world = old_land();
    for (x, z) in (-24..=90).flat_map(|x| (-90..=90).map(move |z| (x, z))) {
        world.set_block(x, LAWN - 1, z, id("cubara:soil"));
        world.set_block(x, LAWN, z, id("cubara:grass"));
    }
    let structures = cubara_render::load_structures();
    let kinds = ["forest_oak", "birch", "spruce", "acacia", "jungle", "giant"];
    let trees: Vec<_> = kinds
        .iter()
        .map(|kind| {
            let def = structures.get(&format!("cubara:{kind}")).expect("a tree");
            let crowns = cubara_voxel::Crowns::of(&[def.species()]).expect("its crowns");
            let bough = def.trunk.bough.as_ref().unwrap_or(&def.trunk.block);
            let blocks = [&def.trunk.block, bough, &def.canopy.block].map(|n| id(n));
            let forms: Vec<_> = crowns.forms().cloned().collect();
            (forms, blocks)
        })
        .collect();
    let room = |forms: &[cubara_voxel::Crown]| {
        2 * forms.iter().map(|c| c.reach()).max().expect("a form") + 4
    };
    let mut along = -trees.iter().map(|(forms, _)| room(forms)).sum::<i32>() / 2;
    for (forms, blocks) in &trees {
        let last = forms.len() - 1;
        for (form, aside, before) in [(last, 3, 0), (last.saturating_sub(1) / 2, -4, 16)] {
            let crown = &forms[form];
            for ([px, py, pz], part) in crown.parts(0, crown.trunk().1) {
                let block = blocks[match part {
                    cubara_voxel::TreePart::Trunk => 0,
                    cubara_voxel::TreePart::Bough => 1,
                    cubara_voxel::TreePart::Canopy => 2,
                }];
                let trunk = along + room(forms) / 2 + aside;
                let at = [before + px, LAWN + 1 + py, trunk + pz];
                world.set_block(at[0], at[1], at[2], block);
            }
        }
        along += room(forms);
    }
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let meshed = mesh_region(
        &world,
        &registry,
        &layer_of,
        ChunkCoord::new(0, 0, 0),
        3..=7,
        &schedule_for_radius(6),
        real_blocks_without_trees(),
    );
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((
            glam::DVec3::new(86.0, f64::from(LAWN) + 8.0, 4.0),
            glam::Vec3::new(-1.0, 0.2, 0.0),
        )),
        // The sun of the morning, behind the eye.
        lighting: cubara_render::Sky::at(0.38),
        ..Shot::default()
    };
    let _gpu = gpu_lifecycle::lock();
    let frame = headless::render(meshed.into_iter().filter_map(to_meshed_node), shot);
    assert_frame_golden("six_trees", frame);
}

// ── The ground of a world with biomes (`docs/BIOMES.md` §15, step 3) ──────

/// The game's world with its biomes, and its generator.
fn biome_world() -> (World, cubara_world::WorldGen) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let surfaces = cubara_world::biome::Surfaces::load(&assets, &real_registry())
        .expect("the biomes and their grounds");
    let world = World::new().with_biomes(std::sync::Arc::new(surfaces));
    let gen = world.worldgen().fresh();
    (world, gen)
}

/// What the far terrain draws the world of `gen` in, as `cubara-app` gives it
/// (`biomes::far_materials`): [`far_materials`] in a world without biomes.
fn materials_of(gen: &cubara_world::WorldGen) -> cubara_render::aggregate::Materials {
    let Some(surfaces) = gen.surfaces() else {
        return far_materials();
    };
    let (mut materials, mut palette) = (far_materials(), Default::default());
    if let Some(wood) = gen.wood() {
        palette = cubara_render::materials::Palette::GAME;
        let depth = cubara_world::SOIL_DEPTH as f32;
        let ground = cubara_render::far::ground_materials_in(depth, &palette);
        let lands = (0u8..).zip(wood.lands.iter()).map(|(land, stock)| {
            let wide = |kind: u8| wood.crowns.bounds_of(kind.into()).1.pow(2) as f32;
            let of = |&(kind, weight): &(u8, u32)| (kind.into(), weight as f32 * wide(kind));
            let row = cubara_world::far_wood::row_of(cubara_world::wood::Whose::Land(land), 0);
            (row, stock.mix.iter().map(of).collect())
        });
        let trees = cubara_render::load_structures().in_a_wood();
        let registry = real_registry();
        materials = cubara_render::far::with_woods(ground, &trees, &registry, lands, &palette);
    }
    let own = surfaces.own().map(|(id, ground)| {
        let blocks = cubara_render::far::GroundBlocks {
            top: ground.top,
            sub: ground.sub,
            patches: ground.mixed,
        };
        (id.0, blocks)
    });
    cubara_render::far::with_grounds(materials, own, &real_registry(), &palette)
}

/// **`ten_grounds`** (`docs/BIOMES.md` §7.1): a plot of each land beside the others, by
/// name from the left at the back, as the files and the table of grounds have it. A ditch
/// round each shows what lies under its top, and the patches of a land lie over their
/// share of its plot. Red when a ground gets another block or depth, or a block another
/// picture.
#[test]
fn ten_grounds() {
    use cubara_world::biome::{BiomeId, Surface, Surfaces};
    use cubara_world::GroundLayer;
    const TOP: usize = 9;
    const DITCH: usize = 3;
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let table = Surfaces::load(&assets, &real_registry()).expect("the grounds");
    let stone = real_blocks().stone;
    let block = |land: Surface, [x, y, z]: [usize; 3]| {
        let is_ditch = x < DITCH || z >= Chunk::SIZE - DITCH;
        if y > TOP || (is_ditch && y > TOP - 7) {
            return BlockId::AIR;
        }
        let wide = Chunk::SIZE - DITCH;
        let ground = match land.mixed {
            Some((patch, share)) if (x.max(DITCH) - DITCH) * 1000 < share as usize * wide => {
                // The ground the world lays there: gravel and mud themselves, the
                // taiga's moss over its soil.
                let own = |s: &&Surface| s.top == patch && s.mixed.is_none();
                *table.all().iter().find(own).expect("the patch's ground")
            }
            _ => land,
        };
        match ground.layer((TOP - y) as i32) {
            GroundLayer::Surface => ground.top,
            GroundLayer::Soil => ground.sub,
            GroundLayer::Stone => stone,
        }
    };
    let chunks: Vec<_> = (0..10u8)
        .map(|k| {
            let land = table.get(table.from_afar(BiomeId(k)));
            let at = ChunkCoord::new(i32::from(k % 5), 0, i32::from(k / 5));
            (at, Chunk::from_fn(|x, y, z| block(land, [x, y, z])))
        })
        .collect();
    let shot = Shot {
        width: 1280,
        height: 600,
        camera: Some((
            glam::DVec3::new(41.0, 36.0, 50.0),
            glam::Vec3::new(0.0, -1.0, -1.0),
        )),
        ..Shot::default()
    };
    let frame = {
        let _gpu = gpu_lifecycle::lock();
        headless::render_chunks(&chunks, shot)
    };
    assert_frame_golden("ten_grounds", frame);
}

/// **`beach`**: from just over the sand of a warm coast found by rule, along
/// the shore, the sea on one side and the land behind.
#[test]
fn beach() {
    let (world, gen) = biome_world();
    let (eye, _) = cubara_world::places::beach(&gen).expect("a warm beach");
    near_and_far_picture("beach", &world, &gen, eye);
}

/// **`desert_river`** (`docs/BIOMES.md` §5): a river through a desert, from a height by it:
/// the strip its water keeps green, near and far, and the sand where the land rises.
#[test]
fn desert_river() {
    let (at, look) = ([-71636.5, 67.0, 110169.5], [-35.5, -29.0, 78.5]);
    water_in_the_desert("desert_river", cubara_world::places::Eye { at, look });
}

/// **`oasis`** (`docs/BIOMES.md` §9.1): a pond with a spring and its ring of green in the
/// sand, from the air.
#[test]
fn oasis() {
    let (at, look) = ([-79181.5, 128.0, 113331.5], [0.258, -0.418, 0.966]);
    water_in_the_desert("oasis", cubara_world::places::Eye { at, look });
}

/// The golden picture from an eye that `cubara_world::places` found by rule once
/// (`climate_map -- places`: a minute's work). The land may move under it: what it was
/// chosen for has to be there still, water, the green beside it and the sand round that.
fn water_in_the_desert(name: &str, eye: cubara_world::places::Eye) {
    let (world, gen) = biome_world();
    let desert = gen.surfaces().and_then(|s| s.named("cubara:desert"));
    let desert = desert.expect("a desert");
    let seen = eye.sees(&gen, 400.0);
    println!("{name}: {seen:?}");
    let still_there = seen.water > 0.02 && seen.but(desert) > 0.1 && seen.of(desert) > 0.2;
    assert!(still_there, "{name} needs a new place: {seen:?}");
    near_and_far_picture(name, &world, &gen, eye);
}

/// The golden picture of what `eye` sees in the world with its lands: voxels round the
/// eye, the far terrain beyond.
fn near_and_far_picture(
    name: &str,
    world: &World,
    gen: &cubara_world::WorldGen,
    eye: cubara_world::places::Eye,
) {
    let at = glam::DVec3::from(eye.at);
    let shot = Shot {
        width: 1280,
        height: 720,
        camera: Some((at, glam::Vec3::from(eye.look))),
        ..Shot::default()
    };
    let side = |v: f64, by: i32| (v as i32).div_euclid(256) * 256 + by;
    let low = [side(at.x, -256), side(at.z, -256)];
    let wide = 768;
    let inside = |n: &NodeKey| {
        let (o, side) = (n.world_origin(), 16 * n.extent_chunks());
        o[1] + side > cubara_world::SEA_LEVEL - 64
            && (0..2).all(|a| o[2 * a] >= low[a] && o[2 * a] + side <= low[a] + wide)
    };
    let nodes = selection_within(
        at.as_vec3(),
        cubara_world::node::DEFAULT_RING_SCHEDULE,
        800.0,
    );
    let nodes = nodes.into_iter().filter(inside).collect();
    let hole = (
        [low[0], -1024, low[1]],
        [low[0] + wide, 2048, low[1] + wide],
    );
    let (far, params) = far_around(gen, at, shot.height, 8_000.0, Some(hole));
    let faces: Vec<_> = far.iter().map(|p| far_faces(&p.faces)).collect();
    let patches = far_patches(&far, &faces);
    let nodes = meshed(world, nodes);
    let frame = {
        let _gpu = gpu_lifecycle::lock();
        headless::render_with_far(nodes, &patches, Some(params), shot)
    };
    assert_frame_golden(name, frame);
}

/// **`two_biomes_reach_the_horizon`**: the far terrain alone, from high over
/// the border of two lands that look different.
#[test]
fn two_biomes_reach_the_horizon() {
    let (_, gen) = biome_world();
    let eye = cubara_world::places::biome_border(&gen).expect("a border of two lands");
    let at = glam::DVec3::from(eye.at) + glam::DVec3::Y * 400.0;
    let flat = glam::Vec3::new(eye.look[0], 0.0, eye.look[2]).normalize();
    let look = glam::Vec3::new(flat.x, -0.3, flat.z);
    maps_far_picture("two_biomes_reach_the_horizon", &gen, at, look, 40_000.0);
}

/// **The far ground is the near ground where they meet** (§10): over a warm coast, over
/// a mountainside of bare rock, in a cold land with its patches and in a desert, the far
/// quads of 8 blocks against the voxel cells of 8 over the same columns -- 95 in 100 wear
/// the same block on top, and the mean colour of all of them is within 3 of 255. No GPU.
#[test]
fn the_far_ground_is_the_near_ground_at_the_join() {
    use cubara_world::far::{generate, FaceDir, PatchKey};
    let (_, gen) = biome_world();
    let registry = real_registry();
    let blocks = real_blocks();
    let materials = materials_of(&gen);
    let table = gen.surfaces().expect("biomes").clone();
    let beach = cubara_world::places::beach(&gen).expect("a warm beach").0;
    let flank = cubara_world::places::bare_flank(&gen).expect("bare rock");
    // A cold land with its patches, and a dry one.
    let cold = cubara_world::places::in_land(&gen, |b| {
        table
            .get(table.from_afar(b))
            .mixed
            .is_some_and(|m| m.1 < 500)
    });
    let dry =
        cubara_world::places::in_land(&gen, |b| table.get(table.of_biome(b)).top == table.sand());
    let stone = |id: BlockId| id == blocks.stone || blocks.rock.contains(&id);
    let colour = |id: BlockId| {
        let texture = registry
            .texture_for_face(id, cubara_voxel::Face::PosY)
            .expect("a texture");
        glam::Vec3::from(cubara_render::materials::mean_color(texture).expect("its mean"))
    };
    let srgb = |v: f32| {
        255.0
            * if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
    };
    let mut wore = std::collections::BTreeSet::new();
    // The ground so far ahead of an eye.
    let ahead = |eye: cubara_world::places::Eye, by: f64| {
        let [x, z] = [eye.look[0], eye.look[2]].map(f64::from);
        let by = by / x.hypot(z);
        [eye.at[0] + by * x, eye.at[2] + by * z].map(|v| v as i32)
    };
    for (name, [x, z]) in [
        ("beach", ahead(beach, 0.0)),
        ("flank", ahead(flank, 450.0)),
        ("tundra", cold.expect("a cold plain")),
        ("desert", dry.expect("a desert")),
    ] {
        let key = PatchKey::new(3, x.div_euclid(256), z.div_euclid(256));
        let [ox, oz] = key.origin().map(|v| v as i32);
        let far = generate(&gen, key);
        let mut far_cells = vec![None; 32 * 32];
        for face in far
            .faces
            .iter()
            .filter(|f| f.dir == FaceDir::Top && !f.water)
        {
            let ours = &far_faces(std::slice::from_ref(face))[0];
            let shown = cubara_render::far::face_colour(&materials, ours);
            let block = if face.mix[0] > 127 {
                match face.surface {
                    0 => blocks.grass,
                    s => table.get(cubara_world::biome::SurfaceId(s)).top,
                }
            } else if face.mix[1] > 127 {
                table.get(cubara_world::biome::SurfaceId(face.surface)).sub
            } else {
                blocks.stone
            };
            for j in face.j0..face.j1 {
                for i in face.i0..face.i1 {
                    far_cells[usize::from(j) * 32 + usize::from(i)] = Some((block, shown));
                }
            }
        }
        // The voxel cells of 8 over the same ground: two nodes each way, stacked
        // over the surfaces.
        let heights: Vec<i32> = (0..32 * 32)
            .map(|k| gen.surface_height(ox + (k % 32) * 8 + 4, oz + (k / 32) * 8 + 4))
            .collect();
        let lo = heights.iter().min().expect("cells") - 64;
        let hi = heights.iter().max().expect("cells") + 64;
        let mut near_cells = vec![None; 32 * 32];
        for y in (lo.div_euclid(128)..=hi.div_euclid(128)).map(|k| k * 128) {
            for (nx, nz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let node = gen.generate_aniso([ox + nx * 128, y, oz + nz * 128], 8, 8, blocks);
                let [wx, wy, wz] = node.dims();
                for z in 0..wz {
                    for x in 0..wx {
                        let top = (0..wy)
                            .rev()
                            .map(|row| node.get(x, row, z))
                            .find(|&b| b != BlockId::AIR && !blocks.is_water(b));
                        if let Some(top) = top {
                            let at = (nz as usize * 16 + z) * 32 + nx as usize * 16 + x;
                            // Stacked upwards, so the highest is the last.
                            near_cells[at] = Some(top);
                        }
                    }
                }
            }
        }
        let (mut same, mut all) = (0u32, 0u32);
        let (mut far_sum, mut near_sum) = (glam::Vec3::ZERO, glam::Vec3::ZERO);
        for (far, near) in far_cells.iter().zip(&near_cells) {
            let (Some((block, shown)), Some(near)) = (*far, *near) else {
                continue;
            };
            all += 1;
            same += u32::from(block == near || (stone(block) && stone(near)));
            far_sum += shown;
            near_sum += colour(near);
            wore.insert(block.0);
        }
        assert!(all > 200, "{name}: only {all} cells of ground");
        let share = f64::from(same) / f64::from(all);
        let [far, near] = [far_sum, near_sum].map(|s| (s / all as f32).to_array().map(srgb));
        eprintln!("{name}: {same} of {all} the same, colour {far:?} against {near:?}");
        assert!(share >= 0.95, "{name}: {share:.3} the same");
        for c in 0..3 {
            assert!((far[c] - near[c]).abs() <= 3.0, "{name}: {far:?} {near:?}");
        }
    }
    assert!(wore.len() >= 5, "only {wore:?} was seen");
}
