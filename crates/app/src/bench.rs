//! Headless FPS benchmark.
//!
//! Renders the multi-chunk world to an offscreen target with no window and no
//! vsync, submitting frames pipelined (not waited on per-frame) so we measure real
//! sustained throughput against the 1000-FPS goal. A fixed virtual time step keeps
//! the camera orbit identical regardless of how fast the machine runs.
//!
//! Run with:
//! `cargo run --release -- --bench [radius] [--size WIDTHxHEIGHT] [--overlay] [--gpu-timing off|auto|on]`
//!
//! **Resolution matters, and 1920x1080 is only the default.** Frame cost has a
//! part that grows with pixels -- every covered pixel is shaded -- and a bench
//! pinned to one size cannot see it. The owner noticed FPS dropping as the
//! window grew; `--size` is how that is measured rather than guessed. The
//! history in `BENCHMARKS.md` is all at the default, so rows stay comparable.
//!
//! `--overlay` draws through the same debug-text path the window's F3 overlay
//! does (off by default in both places, `render.rs`'s `show_debug`), so its
//! cost shows up in the numbers rather than being silently excluded.
//!
//! `--gpu-timing` controls the GPU/frame reading ([`GpuTimingMode`]) --
//! `auto` (the default) turns it off before the measured frames unless
//! warmup was entirely clean (every classified sample valid), since a
//! backend whose pass-scoped timer doesn't work can still charge real time
//! for trying, and can still produce an occasional "valid"-looking sample
//! that is really garbage (see [`should_disable_gpu_timing`]).

use std::time::{Duration, Instant};

use cubara_render::{
    gpu_driven_features, load_tree_models, CameraPose, CameraUniform, ChunkArena, Frustum,
    GpuSample, GpuTimer, SceneFrame, SceneRenderer, TreeArena, TreeDraw,
};
use cubara_voxel::ChunkCoord;
use cubara_world::mesh::mesh_nodes_at_rest;
use cubara_world::node::{desired_nodes, desired_nodes_3d, schedule_within};

use crate::biomes::Biomes;
use crate::streaming::to_meshed_node;
use crate::tries::{LeftOut, Tries};

/// The resolution every row in `BENCHMARKS.md` was measured at.
pub const DEFAULT_SIZE: (u32, u32) = (1920, 1080);
/// The warm-up runs until *both* of these hold ([`warmed_up`]). At least this
/// many frames, which is also the stretch of camera path the warm-up covers --
/// longer warm-ups go round it again, so the measured frames always start at
/// the same place and see the same scene.
const WARMUP_FRAMES: u32 = 200;
/// ... and at least this long. 200 frames alone pass in ~50 ms on a fast
/// machine, and measured a CPU and GPU still clocking up: CPU/frame ~40% high,
/// FPS 12-15% low, and a burst of slow GPU frames at the start of the timed
/// window (`BENCHMARKS.md` ⁶⁹). Play runs the GPU continuously, so steady
/// clocks are what a player gets, and what the gate and `--bench tune` should
/// judge. Wall time rather than more frames, so a slow machine is not held
/// for tens of seconds.
const WARMUP_MIN: Duration = Duration::from_secs(1);
const MEASURE_FRAMES: u32 = 2000;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Fixed camera advance per frame, so the path is framerate-independent.
const VIRTUAL_DT: f32 = 1.0 / 240.0;

/// How many frames of slack the GPU-timestamp readback keeps in flight
/// (`cubara_render::TimestampRing`). Started at 3 -- enough that a slot's map
/// isn't needed again the instant it's written -- but measured on this
/// machine at only 27 of 2000 measured frames actually producing a GPU
/// sample: the CPU submits far faster than the GPU retires work (the whole
/// point of "sustained pipelined throughput"), so a shallow ring runs out of
/// free slots almost immediately and spends most frames skipping. 1024
/// brings that to ~975/2000 (~49%) on this machine -- plenty for a stable
/// avg/p99 -- at a cost that's still just small buffers (a `depth`-sized
/// query set and `depth` 16-byte readback buffers, created once).
const GPU_TIMER_DEPTH: usize = 1024;

/// Run the benchmark over a streamed square region of the given chunk `radius`
/// (default 12 = a realistically heavy world). The region streams as LOD nodes
/// at their distance-based level (`cubara_world::mesh::mesh_region`,
/// `schedule_for_radius`), so a larger radius shows how far render distance
/// can grow without the draw/triangle cost exploding.
/// Where the camera is, for [`run`].
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// This many piles of three lying in front of the camera (`--floor N`):
    /// what things on the floor cost. 0 for every other row.
    pub floor: usize,
    /// A first-person camera at this eye position, turning slowly on the spot
    /// and looking a little down. `None` is the orbit above the whole region
    /// every earlier row was measured with.
    pub eye: Option<[f32; 3]>,
    /// Select nodes in three dimensions with this vertical squash
    /// (`cubara_world::node::desired_nodes_3d`) -- by default the one the game
    /// streams with. `None` is the old ±2-layer band, kept so the rows measured
    /// with it can still be compared against (`--band`).
    pub squash: Option<i32>,
    /// Draw the far terrain beyond the voxels too, at this quality, as the
    /// game does (`docs/PROPOSAL_FAR_VIEW.md`). Only with an `eye`: the orbit
    /// frames the voxel region from outside, which no player's view does.
    pub far: Option<crate::far_streaming::FarQuality>,
    /// The far terrain's quads, error bound and floor this many times as
    /// wide on screen as `far`'s quality names them: the game's
    /// ([`FAR_QUAD_SCALE`](crate::far_streaming::FAR_QUAD_SCALE)) unless
    /// `--far-quad-scale` asks for another.
    pub far_quad_scale: f64,
    /// Whether the far terrain draws the world's trees (issue #433 item 1):
    /// yes, unless `--far-trees off` asks for the same commit's bare ground.
    pub far_trees: bool,
    /// `--biomes`: the game's land, under one giant forest, or the ten lands (`biomes.rs`).
    pub biomes: Biomes,
    /// The voxel rings the region is selected by: the game's, or
    /// `--ring-schedule`'s (issue #492), cut off at the radius measured
    /// (`cubara_world::node::schedule_within`).
    pub rings: crate::ring_schedule::Rings,
    /// `--time`: the hour measured, or `None` for `Lighting::default()`.
    pub hour: Option<crate::day::Moment>,
    /// How water that runs looks: the game's, or `--water-look`'s, to measure
    /// what another costs.
    pub water_look: cubara_voxel::WaterLook,
    /// Whether the region is meshed in the light of the world
    /// (`docs/LIGHT.md` step 7): yes, unless `--light off` asks for the same
    /// build's world as it was before there was light, to measure what light
    /// costs against it.
    pub light: bool,
}

impl View {
    /// The light of the hour measured, with the sky the game would show at this
    /// quality.
    fn at_hour(&self) -> cubara_render::Lighting {
        let far = self.far.unwrap_or(crate::far_streaming::FarQuality::Off);
        self.hour
            .map_or_else(Default::default, |hour| hour.light(far))
    }
}

/// `--gpu-timing off|auto|on`. Found necessary on Metal: attaching
/// `timestamp_writes` to the main pass there resolved every sample as
/// invalid (`end <= begin`) *and* cost real time doing it -- 20% fewer FPS,
/// CPU/frame up ~30% on the M3, for a number that was never going to be
/// usable. A pass with no working per-pass timer still pays for the
/// sample-buffer machinery around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuTimingMode {
    /// Never attach GPU timing -- no query set, no per-pass cost.
    Off,
    /// Try it; if every warmup-frame sample comes back invalid, drop it
    /// before the measured frames so the FPS/CPU numbers aren't paying for
    /// a reading that was never going to be usable. The default: makes
    /// `--bench` safe to run unattended on a backend this hasn't been
    /// tried on yet.
    #[default]
    Auto,
    /// Keep it on regardless of what warmup found -- for diagnosing *why*
    /// a backend's samples are invalid (paired with `RUST_LOG=debug` for
    /// the raw begin/end values `GpuTimer::take_ms` logs).
    On,
}

/// What `--bench <x>` measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// `--bench gate`: the three [`GATE_EYES`] at the game's own view
    /// distance, at the best far-terrain quality that holds 1,000 FPS.
    Gate,
    /// `--bench tune`: the best quality that holds this PC's target frame
    /// rate, written to its settings (`crate::settings`).
    Tune,
    /// `--bench flight`: how much of the screen is still loading while
    /// flying (`crate::flight`).
    Flight,
    /// `--bench reload`: in what order the picture comes back after a jump
    /// away and back (`crate::reload`).
    Reload,
    /// `--bench walk`: the whole frame's time -- the game's tick, streaming,
    /// drawing and the GPU -- while a scripted player walks (`crate::flight::walk`).
    Walk,
    /// `--bench worldgen`: what generation costs (`crate::worldgen_cost`,
    /// issue #349). No GPU.
    Worldgen,
    /// `--bench edits`: the tick's CPU cost against how many blocks the world
    /// has ever had edited, with a mesh job's snapshot held across every
    /// tick (`crate::tick_cost`, issue #387). No GPU.
    Edits,
    /// `--bench wood`: what a wood costs a frame ([`wood_runs`]).
    Wood,
    /// `--bench <radius>`: one scene of this chunk radius -- 12, a
    /// realistically heavy world, when none is given.
    Radius(i32),
}

/// Parse the word after `--bench`.
pub fn parse_target(word: Option<&str>) -> Target {
    match word {
        Some("gate") => Target::Gate,
        Some("tune") => Target::Tune,
        Some("flight") => Target::Flight,
        Some("reload") => Target::Reload,
        Some("walk") => Target::Walk,
        Some("edits") => Target::Edits,
        Some("worldgen") => Target::Worldgen,
        Some("wood") => Target::Wood,
        other => Target::Radius(other.and_then(|w| w.parse().ok()).unwrap_or(12)),
    }
}

/// Parse a `--gpu-timing` value: `off`, `auto`, or `on` (case-insensitive).
pub fn parse_gpu_timing_mode(text: &str) -> Option<GpuTimingMode> {
    match text.to_ascii_lowercase().as_str() {
        "off" => Some(GpuTimingMode::Off),
        "auto" => Some(GpuTimingMode::Auto),
        "on" => Some(GpuTimingMode::On),
        _ => None,
    }
}

/// Whether the warmup's samples say GPU timing should be dropped before the
/// measured frames -- only in `Auto` mode (`On`/`Off` both ignore warmup
/// entirely: `Off` never has a timer to disable, `On` is the explicit "keep
/// it regardless" override for diagnosis). Kept enabled only when warmup was
/// *entirely* clean: at least one valid sample and zero invalid ones -- not
/// "at least one valid", which sounds safer but isn't: on the M3, a broken
/// backend still produces an occasional non-zero `end` that classifies as
/// "valid" (traced to a stale/shifted read landing on a neighbouring slot's
/// `begin` value, not a real end-of-pass sample -- see the linked Metal
/// issue), so requiring only one good-looking reading let the costly,
/// unusable measurement through 5 of 6 real runs. A working backend
/// produces zero invalid samples; anything else -- some invalid, all
/// invalid, or nothing classified at all -- is treated the same: not proven
/// to work, so don't pay for it. Pulled out of `run` as plain arithmetic --
/// no device, no `GpuTimer` -- so it is unit-tested directly rather than
/// only reachable through a full, ~20s world-meshing run.
fn should_disable_gpu_timing(mode: GpuTimingMode, warmup_valid: u64, warmup_invalid: u64) -> bool {
    mode == GpuTimingMode::Auto && !cubara_render::timing_proven(warmup_valid, warmup_invalid)
}

/// What `run` should do about constructing a [`GpuTimer`] at all, given the
/// requested mode and whether the device actually supports it.
enum GpuTimerDecision {
    /// Don't build one; log this as the reason.
    Skip(&'static str),
    Create,
}

/// Pure version of the `mode`/`supported` decision -- pulled out of `run` so
/// all four combinations (`Off`/`Auto`/`On` x supported/not) are unit-tested
/// directly rather than only reachable by getting a real adapter into each
/// state.
fn decide_gpu_timer(mode: GpuTimingMode, supported: bool) -> GpuTimerDecision {
    match mode {
        GpuTimingMode::Off => GpuTimerDecision::Skip("disabled (--gpu-timing off)"),
        _ if !supported => GpuTimerDecision::Skip("n/a (no TIMESTAMP_QUERY)"),
        GpuTimingMode::Auto | GpuTimingMode::On => GpuTimerDecision::Create,
    }
}

/// Whether the measured run's GPU samples are worth averaging at all: at
/// least one valid sample, and not outnumbered by invalid ones. A backend
/// that resolves most passes as garbage can still produce a few
/// coincidentally non-zero, non-monotonic-looking readings (observed on
/// Metal -- 2 "valid" samples out of 1024 that were themselves garbage, not
/// real pass durations); averaging those in would print a confident-looking
/// number built almost entirely from noise. Pulled out as plain arithmetic
/// for the same reason as `should_disable_gpu_timing`.
fn gpu_stats_are_trustworthy(valid: usize, invalid: u64) -> bool {
    valid > 0 && valid as u64 >= invalid
}

/// What one [`run`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// It drew something, at this sustained frame rate.
    Measured { fps: f64 },
    /// There was nothing in view to draw -- no `SUMMARY` line, because the
    /// frame rate of an empty scene would pass any gate and mean nothing.
    NothingInView,
}

/// `n` piles of three, cubes and tools by turns, in rows of twenty ahead of
/// the camera and a little under its eye: all of them in view.
fn floor_heap(n: usize, pose: &CameraPose, items: &[u16]) -> Vec<cubara_render::FloorItem> {
    let ahead = glam::Vec3::new(pose.look_dir.x, 0.0, pose.look_dir.z).normalize_or_zero();
    let right = ahead.cross(glam::Vec3::Y);
    (0..n)
        .map(|i| {
            let (row, col) = ((i / 20) as f32, (i % 20) as f32);
            let out = ahead * (6.0 + row * 1.6) + right * ((col - 9.5) * 0.6);
            let at = pose.eye + (out - glam::Vec3::Y * (2.0 + row * 0.3)).as_dvec3();
            cubara_render::FloorItem {
                key: i as u64,
                kind: items[i % items.len()],
                count: 3,
                pos: at.to_array(),
                // A heap to time the drawing of, wherever it hangs.
                sky: cubara_voxel::MAX_LIGHT,
                lamp: 0,
            }
        })
        .collect()
}

pub fn run(
    radius: i32,
    (width, height): (u32, u32),
    view: View,
    overlay: bool,
    gpu_timing_mode: GpuTimingMode,
    fog: bool,
    tries: &Tries,
) -> Outcome {
    let instance = cubara_render::new_instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .expect("no suitable GPU adapter");
    log::info!("GPU: {:?}", adapter.get_info());

    let (features, multi_draw) = gpu_driven_features(&adapter);
    log::info!("multi_draw_indirect: {multi_draw}");
    let gpu_timing_supported = features.contains(wgpu::Features::TIMESTAMP_QUERY);

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cubara-bench-device"),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .expect("request device");

    let mut gpu_timer = match decide_gpu_timer(gpu_timing_mode, gpu_timing_supported) {
        GpuTimerDecision::Skip(reason) => {
            log::info!("GPU/frame: {reason}");
            None
        }
        GpuTimerDecision::Create => Some(GpuTimer::new(&device, &queue, GPU_TIMER_DEPTH)),
    };

    // Held for the duration of the benchmark when built with `--features profile`.
    let _profiler = cubara_render::Profiler::init();

    // Scene: a streamed square region (the same path the live renderer uses), so
    // we measure a realistically heavy world instead of the tiny fixed grid. All
    // geometry goes into one shared arena, drawn with a single indirect submit.
    // Meshing happens through `cubara_world::mesh` (this crate is the one place
    // allowed to depend on both `cubara-render` and `cubara-world`,
    // `ARCHITECTURE.md` §1) and hands the renderer already-built geometry.
    let world = crate::biomes::world_of_the_bench(view.biomes);
    let palette = view.biomes.palette();
    let (mesh_assets, tex_view, tex_sampler) =
        cubara_render::load_mesh_assets_in(&device, &queue, &palette);
    let layer_of = |name: &str| mesh_assets.layers.layer_of(name);
    let schedule = schedule_within(view.rings.schedule(), radius);
    let center = match view.eye {
        Some(eye) => ChunkCoord::from_world_pos(eye),
        None => ChunkCoord::new(0, 0, 0),
    };
    let nodes = match view.squash {
        Some(k) => desired_nodes_3d(center, k, &schedule),
        // The same player-relative band the live game streamed, centred on the
        // bench origin. Measuring the old fixed 0..=2 slab would measure a
        // world the game no longer builds.
        None => desired_nodes(center, (center.y - 2)..=(center.y + 2), &schedule),
    };
    let meshing = Instant::now();
    let blocks = cubara_world::TerrainBlocks::from_registry(&mesh_assets.registry)
        .with_oak(&mesh_assets.structures, &mesh_assets.registry)
        .with_ores(&crate::game::load_ore_registry(), &mesh_assets.registry);
    let land = view
        .light
        .then(|| cubara_world::light::FactsCache::new(blocks, &mesh_assets.registry));
    let meshed = mesh_nodes_at_rest(
        &world,
        &mesh_assets.registry,
        &layer_of,
        nodes,
        blocks,
        land.as_ref(),
    );
    log::info!(
        "meshed in {:.2} s (single thread)",
        meshing.elapsed().as_secs_f64()
    );
    // Every camera draws only what it could see, the way the game does
    // (`cubara_world::visibility`). The orbit's path is fixed by the whole
    // region's bounds -- worked out before culling, so what is culled cannot
    // move the camera -- and it moves, so it draws the union of what is visible
    // from points along the arc it covers.
    let built_nodes = meshed.len();
    let mut lo = glam::Vec3::splat(f32::MAX);
    let mut hi = glam::Vec3::splat(f32::MIN);
    for g in meshed.iter().filter_map(|b| b.geometry.as_ref()) {
        let aabb = g.world_aabb();
        lo = lo.min(aabb.min);
        hi = hi.max(aabb.max);
    }
    let look_target = ((lo + hi) * 0.5).to_array();
    let view_radius = (hi.x - lo.x).max(hi.z - lo.z) * 0.75;
    let eyes: Vec<[f32; 3]> = match view.eye {
        Some(eye) => vec![eye],
        None => {
            let frames = (WARMUP_FRAMES + MEASURE_FRAMES) as f32;
            let samples = 64;
            (0..=samples)
                .map(|i| {
                    let t = frames * VIRTUAL_DT * i as f32 / samples as f32;
                    orbit_eye(t, look_target, view_radius)
                })
                .collect()
        }
    };
    let desired: std::collections::HashSet<_> = meshed.iter().map(|b| b.node).collect();
    let links: std::collections::HashMap<_, _> = meshed.iter().map(|b| (b.node, b.links)).collect();
    let searching = Instant::now();
    let mut visible = std::collections::HashSet::new();
    // Whether any eye could see out to the sky: what the far terrain is
    // drawn for, as in the game (issue #424).
    let mut open_to_sky = false;
    for eye in &eyes {
        let sight = cubara_world::visibility::search(
            &[ChunkCoord::from_world_pos(*eye)],
            &desired,
            |n| links.get(&n).copied(),
            // Every node is meshed already: none is unknown.
            |_| false,
        );
        visible.extend(sight.nodes);
        open_to_sky |= sight.open_to_sky;
    }
    log::info!(
        "visible: {} of {} nodes from {} camera position(s), searched in {:.1} ms; {}",
        visible.len(),
        built_nodes,
        eyes.len(),
        searching.elapsed().as_secs_f64() * 1000.0,
        if open_to_sky {
            "open to the sky"
        } else {
            "shut in: the far terrain is out of sight"
        }
    );
    // Collected rather than piped straight into `from_meshed`: trees (issue
    // #332, R2) go into a *second* GPU-side arena (`TreeArena`), built from
    // the same visible nodes before they are moved into the chunk one.
    let visible_meshed: Vec<_> = meshed
        .into_iter()
        .filter(|b| visible.contains(&b.node))
        .filter_map(to_meshed_node)
        .collect();
    let tree_data: Vec<_> = visible_meshed
        .iter()
        .map(cubara_render::headless::NodeTrees::of)
        .collect();
    // The render anchor (issue #379) for the first eye; `submit_frame`
    // moves it exactly as the window does if the camera strays far enough
    // (an orbit around a region near a grid line can).
    let mut anchor = cubara_render::anchor::anchor_for(glam::Vec3::from(eyes[0]).as_dvec3());
    // The water of the same nodes (issue #341), in its own arena, before the
    // chunk arena takes them.
    let mut water = cubara_render::WaterArena::from_meshed(
        &device,
        &queue,
        anchor,
        visible_meshed
            .iter()
            .filter_map(|n| n.water.as_ref().map(|w| (n.id, n.origin, w))),
    );
    let mut arena = ChunkArena::from_meshed(&device, &queue, multi_draw, anchor, visible_meshed);
    let mut trees = TreeArena::new(
        cubara_render::TreeShapes::of(&mesh_assets.structures),
        anchor,
    );
    for node in tree_data {
        node.insert_into(&mut trees, &arena);
    }
    let total_nodes = arena.len();
    // The far terrain beyond the voxels, for the eye the game would draw it
    // for: every patch its selection settles on, built up front like the
    // voxel region is.
    let (hole, far_view) = match (view.far, view.eye) {
        (Some(quality), Some(eye)) => {
            let (min, max) = cubara_world::node::covered_box_3d(center, &schedule);
            let hole = cubara_world::far::Hole {
                min: min.map(|c| (c * 16) as f64),
                max: max.map(|c| (c * 16) as f64),
            };
            let far_view = crate::far_streaming::far_view_scaled(
                eye.map(|v| v as f64),
                height,
                Some(hole),
                quality,
                view.far_quad_scale,
            );
            (Some(hole), far_view)
        }
        _ => (None, None),
    };
    // The frame's view of the water (issue #341): opaque by the voxels' edge
    // where a far terrain takes over there, as in the game. The eye is taken
    // to be in the air: the bench does not ask the world, and none of its
    // eyes is in the sea.
    let water_view = cubara_render::WaterView {
        under_water: false,
        depth: 0.0,
        join: hole.is_some().then(|| (radius * 16) as f32),
        clock: 0.0,
        drops: view.far.is_some_and(|far| far.shows_drops()),
    };
    // The trees on it (issue #433 item 1), as the game draws them -- or none,
    // for `--far-trees off`.
    let far_trees_on = view.far_trees;
    let mut far_trees = None;
    let mut far_terrain = match (hole, far_view) {
        (Some(hole), Some(view)) => {
            let building = Instant::now();
            let tree_blocks = cubara_world::TerrainBlocks::from_registry(&mesh_assets.registry)
                .with_oak(&mesh_assets.structures, &mesh_assets.registry);
            let with_trees =
                crate::far_trees::with_trees(tree_blocks, &view, height).filter(|_| far_trees_on);
            let patches = cubara_world::far::build_with(world.worldgen(), &view, with_trees);
            log::info!(
                "far terrain: {} patches, built in {:.2} s (single thread)",
                patches.len(),
                building.elapsed().as_secs_f64()
            );
            let faces: Vec<_> = patches
                .iter()
                .map(crate::far_streaming::to_far_faces)
                .collect();
            let far_patches: Vec<_> = patches
                .iter()
                .zip(&faces)
                .map(|(p, f)| crate::far_streaming::to_far_patch(p, f))
                .collect();
            let mut terrain =
                cubara_render::FarTerrain::holding(&device, &queue, &far_patches, anchor);
            // As with the arena below: a far terrain with patches missing is
            // not the view that was asked for, and its frame rate means nothing.
            assert_eq!(
                terrain.len(),
                patches.len(),
                "the far terrain did not fit -- the bench would measure a view with parts missing"
            );
            let materials = crate::biomes::far_materials(world.worldgen(), &palette);
            let params = crate::far_streaming::to_far_params(hole, materials);
            terrain.set_params(&queue, params);
            let mut on_it = cubara_render::load_far_trees(&device, &queue, &mesh_assets, anchor);
            for (id, p) in patches.iter().enumerate() {
                on_it.insert(id as u64, crate::far_trees::to_far_trees(p));
            }
            on_it.set_hole(params.hole);
            let tint = far_trees_on.then(|| {
                cubara_render::FarTreeTint::new(
                    &cubara_world::far_trees::density_in(world.worldgen(), tree_blocks),
                    on_it.stand_ins(),
                )
            });
            terrain.set_tree_tint(
                &queue,
                tint.as_ref(),
                cubara_render::far_trees::px_per_block(height),
            );
            log::info!("far trees: {} on the far terrain", on_it.len());
            far_trees = Some(on_it);
            // The game's own rule (`NodeStreaming::far_in_sight`), for a
            // search that is always about this eye and never pending.
            terrain.set_shown(crate::streaming::far_in_sight(
                crate::streaming::SearchState {
                    here: true,
                    pending: false,
                    open_to_sky,
                },
            ));
            Some(terrain)
        }
        _ => None,
    };
    // A scene with nothing in it renders very fast, and would pass the gate --
    // so it is reported as what it is, and never gets a SUMMARY line.
    if total_nodes == 0 && far_terrain.as_ref().is_none_or(|f| f.is_empty()) {
        log::warn!("the bench scene drew nothing -- nothing in view, no measurement");
        return Outcome::NothingInView;
    }
    // Nor would a scene the arena could not hold: it skips what does not fit,
    // and the frame rate of a world with holes in it is not the one asked for.
    let full = arena.usage().exhausted();
    assert!(
        full.is_empty(),
        "the arena ran out of {full:?} -- the bench would measure a world with parts missing"
    );
    log::info!(
        "rendering {width}x{height}, {total_nodes} nodes via {}",
        if multi_draw {
            "1 multi_draw_indirect"
        } else {
            "draw_indexed loop"
        }
    );

    let tree_models = load_tree_models(&device, &queue, &mesh_assets);
    // The same scene renderer the window uses — ARCHITECTURE.md Rule 5.
    let mut scene = SceneRenderer::new(
        &device,
        &queue,
        COLOR_FORMAT,
        width,
        height,
        &tex_view,
        &tex_sampler,
        tree_models,
        mesh_assets.water_paint(view.water_look),
    );
    // `--floor N`: the items the piles are made of, and their pictures.
    let floor_kinds: Vec<u16> = if view.floor > 0 {
        let items = crate::game::load_item_registry();
        let looks = crate::game::floor_looks(&items, &cubara_render::load_registry());
        scene.set_floor_looks(&device, &queue, &looks);
        ["cobble", "wooden_pick", "soil", "coal"]
            .iter()
            .filter_map(|name| items.id_of(&format!("cubara:{name}")))
            .map(|id| id.0)
            .collect()
    } else {
        Vec::new()
    };

    // Offscreen colour target (the window's equivalent is the surface texture).
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bench-color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());

    let aspect = width as f32 / height as f32;
    let mut virtual_t = 0.0f32;
    // The parts of the frame a way that is tried leaves out: none, for the game.
    let left_out = std::cell::Cell::new(LeftOut::default());
    // How many triangles of the near trees' models the last frame handed over.
    let tree_triangles = std::cell::Cell::new(0);

    // Records one frame (camera upload + frustum cull + indirect-list upload +
    // render-pass encode + submit) and returns the CPU time spent plus how many
    // draws/chunks were drawn. Frames are not individually waited on, so the GPU
    // pipelines them — this measures sustained throughput.
    // `scene` is borrowed mutably here, so this is a closure over it rather than a
    // plain fn: same shared encode_scene the window calls, no bench-local copy.
    //
    // The timed window starts before the camera upload and frustum build, not
    // after: both are real per-frame CPU cost (a `queue.write_buffer` plus six
    // plane extractions), and excluding them understated what "CPU/frame" claims
    // to measure.
    let mut submit_frame = |arena: &mut ChunkArena,
                            trees: &mut TreeArena,
                            far: &mut Option<cubara_render::FarTerrain>,
                            far_trees: &mut Option<cubara_render::FarTrees>,
                            scene: &mut SceneRenderer,
                            vt: f32,
                            gpu_timer: Option<&GpuTimer>,
                            frame_index: u64|
     -> (f64, u32, usize) {
        puffin::profile_scope!("frame");
        let cpu_start = Instant::now();
        let pose = match view.eye {
            Some(eye) => {
                // A full turn every ~20 virtual seconds, pitched down a
                // little: what a player looking around sees.
                let yaw = vt * 0.3;
                let dir = glam::vec3(yaw.cos(), -0.25, yaw.sin());
                CameraPose {
                    eye: glam::Vec3::from(eye).as_dvec3(),
                    look_dir: dir,
                }
            }
            None => {
                let eye = glam::Vec3::from(CameraUniform::orbit_eye(vt, look_target, view_radius));
                CameraPose {
                    eye: eye.as_dvec3(),
                    look_dir: glam::Vec3::from(look_target) - eye,
                }
            }
        };
        // The same rebase the window does (issue #379), through the same
        // function, so the bench measures the frame the game draws.
        cubara_render::anchor::rebase_if_needed(
            &mut anchor,
            pose.eye,
            &queue,
            arena,
            &mut water,
            trees,
            far.as_mut(),
        );
        let eye = pose.relative_eye(anchor);
        let vp = pose.view_proj(aspect, anchor);
        // Fog end tied to the region's own radius, so it moves with
        // `--bench <radius>` rather than a number picked for radius 64.
        // `--fog off` (via the `fog` parameter) gives a same-commit,
        // same-run A/B for exactly this: package 2's real cost on Metal
        // (~0.3ms/frame) went unnoticed until measured against a
        // *different* commit, by which point run-to-run and cold-boost
        // noise (15-40% swings, already documented for this scene) buried
        // it. A same-commit flag flip has none of that noise.
        let at_hour = view.at_hour();
        let lighting = if fog {
            // With the far terrain, fog belongs at its edge, as in the game.
            let fog_radius = if far.is_some() {
                crate::far_streaming::FAR_VIEW_RADIUS as f32
            } else {
                view_radius
            };
            let (fog_start, fog_end) = cubara_render::Lighting::fog_range(fog_radius);
            cubara_render::Lighting {
                fog_start,
                fog_end,
                ..at_hour
            }
        } else {
            at_hour
        };
        scene.set_camera(&device, &queue, vp, eye, anchor, lighting, None);
        // `lighting` is the same value every frame in one bench run, so
        // after the first frame's rebuild lands this is a free no-op; on
        // the first frame it keeps a cold pipeline-specialization compile
        // (up to ~39 ms, see SceneRenderer::set_lighting) out of the
        // measured window rather than reading a stale default pipeline for
        // however many warmup frames it takes to land on its own.
        scene.wait_for_lighting_rebuild();
        let frustum = Frustum::from_view_proj(vp);

        if !floor_kinds.is_empty() {
            let heap = floor_heap(view.floor, &pose, &floor_kinds);
            scene.set_floor(heap, vt as f64);
        }
        // CPU cull + indirect-list upload — the per-frame work we're measuring.
        let draw_count = arena.prepare(&queue, &frustum);
        trees.prepare(&device, &queue, &frustum, arena.late());
        if let Some(f) = far.as_mut() {
            f.prepare(&queue, &frustum, eye);
        }
        if let Some(t) = far_trees.as_mut() {
            t.prepare(&device, &queue, (&frustum, eye), anchor, height);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bench-encoder"),
        });
        let overlay_text = overlay.then(|| {
            format!(
                "cubara --bench  ({width}x{height})\n\
                 draws {draws}  nodes {visible}/{total_nodes}\n\
                 fog  {fog_start:.0}-{fog_end:.0}",
                draws = draw_count,
                visible = arena.visible_nodes(),
                fog_start = lighting.fog_start,
                fog_end = lighting.fog_end,
            )
        });
        let gpu_slot = gpu_timer.and_then(|t| t.write_slot(frame_index));
        // No selected block, no players/hotbar/panel/health/crosshair: the
        // bench measures the world, not a UI the game overlays on top of it.
        // `--overlay` draws the same debug-text path the F3 overlay does
        // (through the one shared `encode_scene`, ARCHITECTURE.md Rule 5),
        // with bench-specific content rather than the live HUD's, since the
        // bench has no smoothed frame time or player position to show.
        let encoded = scene.encode_scene(
            &device,
            &queue,
            &mut encoder,
            &color_view,
            SceneFrame {
                arena,
                draw_count: if left_out.get().near { 0 } else { draw_count },
                anchor,
                selected_block: None,
                cracking: None,
                players: &[],
                far: far.as_ref().filter(|_| !left_out.get().far),
                far_trees: far_trees.as_ref().filter(|_| !left_out.get().far_trees),
                trees: (!left_out.get().near_trees).then_some(TreeDraw {
                    oak: trees.oak_instances(),
                    silhouette: trees.silhouette_instances(),
                    standin: trees.standin_draw(),
                    anchor: trees.anchor(),
                }),
                overlay: overlay_text.as_deref(),
                health: None,
                breath: None,
                hotbar: None,
                panel: None,
                water: Some(cubara_render::WaterFrame {
                    arena: &water,
                    view: water_view,
                }),
                crosshair: false,
                gpu_timestamps: gpu_slot.map(|slot| gpu_timer.unwrap().timestamps(slot)),
            },
        );
        tree_triangles.set(encoded.tree_triangles);
        if let (Some(timer), Some(slot)) = (gpu_timer, gpu_slot) {
            timer.resolve(&mut encoder, slot);
        }
        queue.submit(std::iter::once(encoder.finish()));
        if let (Some(timer), Some(slot)) = (gpu_timer, gpu_slot) {
            timer.begin_read(slot);
        }
        (
            cpu_start.elapsed().as_secs_f64() * 1000.0,
            draw_count,
            arena.visible_nodes() as usize,
        )
    };

    // `CUBARA_TRY`: the ways asked for, by turns, on this scene and the path of any other run.
    if !tries.each.is_empty() {
        let mut rates = vec![Vec::new(); tries.each.len()];
        let warming = Instant::now();
        for turn in 0..tries.turns {
            for (way, rates) in tries.each.iter().zip(&mut rates) {
                left_out.set(way.left_out);
                if let Some(trees) = far_trees.as_mut() {
                    trees.draw_as(way.far_trees);
                }
                scene.draw_trees_as(&device, way.near_trees, || {
                    cubara_render::load_whole_tree_models(&device, &queue, &mesh_assets)
                });
                let mut frame = |k: u32| {
                    submit_frame(
                        &mut arena,
                        &mut trees,
                        &mut far_terrain,
                        &mut far_trees,
                        &mut scene,
                        k as f32 * VIRTUAL_DT,
                        None,
                        0,
                    );
                    let _ = device.poll(wgpu::PollType::Poll);
                };
                // (Under way the machine is warm: every way starts with the same frames.)
                while !warmed_up(WARMUP_FRAMES, warming.elapsed()) {
                    (0..WARMUP_FRAMES).for_each(&mut frame);
                }
                (0..WARMUP_FRAMES).for_each(&mut frame);
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                let started = Instant::now();
                (WARMUP_FRAMES..WARMUP_FRAMES + MEASURE_FRAMES).for_each(&mut frame);
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                rates.push(f64::from(MEASURE_FRAMES) / started.elapsed().as_secs_f64());
                if let Some(trees) = far_trees.as_ref().filter(|_| turn == 0) {
                    let (draws, runs) = trees.handed_cost();
                    log::info!(
                        "{}: {} of {} far trees in reach in its last frame, {draws} draws, {runs} vertex runs; \
                         {} triangles of near trees",
                        way.name,
                        trees.handed(),
                        trees.in_reach(),
                        tree_triangles.get()
                    );
                }
            }
        }
        for line in tries.lines(&rates) {
            log::info!("WAY {line}");
        }
        let mut last = rates.pop().expect("a way");
        last.sort_by(f64::total_cmp);
        return Outcome::Measured {
            fps: last[last.len() / 2],
        };
    }

    log::info!(
        "warming up (at least {WARMUP_FRAMES} frames and {:.1} s), then measuring {MEASURE_FRAMES}...",
        WARMUP_MIN.as_secs_f64()
    );

    let mut frame_index = 0u64;
    let warmup_start = Instant::now();
    let warmup_t0 = virtual_t;
    let mut warmup_frames = 0u32;
    while !warmed_up(warmup_frames, warmup_start.elapsed()) {
        submit_frame(
            &mut arena,
            &mut trees,
            &mut far_terrain,
            &mut far_trees,
            &mut scene,
            warmup_t0 + warmup_path_step(warmup_frames) as f32 * VIRTUAL_DT,
            gpu_timer.as_ref(),
            frame_index,
        );
        let _ = device.poll(wgpu::PollType::Poll);
        warmup_frames += 1;
        frame_index += 1;
    }
    // Where 200 warm-up frames always left the camera, summed the same way
    // they summed it, so the measured frames see bit-for-bit the same path.
    for _ in 0..WARMUP_FRAMES {
        virtual_t += VIRTUAL_DT;
    }
    log::info!(
        "warmed up: {warmup_frames} frames in {:.2} s",
        warmup_start.elapsed().as_secs_f64()
    );
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    // Warmup's own readings are never counted in the reported stats -- only
    // measurement frames count -- but the drain still classifies them,
    // because that classification decides whether GPU timing runs at all
    // for the frames that *are* counted: `--gpu-timing auto` (the default)
    // turns it off here unless warmup produced at least one genuinely valid
    // sample, rather than pay its cost through the whole measured run for a
    // number that has not been shown to work (found on Metal: every sample
    // invalid, and the pass-scoped machinery itself cost ~20% FPS and +30%
    // CPU/frame there). `drain_after_wait` polls further than the `Wait`
    // above by itself, because a single `Wait` was observed to not reliably
    // fire every pending callback on Metal within warmup's short window.
    let mut gpu_timing_disabled_reason: Option<String> = None;
    if let Some(timer) = &gpu_timer {
        let (warmup_valid, warmup_invalid) = timer.drain_after_wait(&device);
        if should_disable_gpu_timing(gpu_timing_mode, warmup_valid, warmup_invalid) {
            let reason = match (warmup_valid, warmup_invalid) {
                (0, 0) => "disabled after warmup: no warmup samples classified".to_string(),
                (0, invalid) => {
                    format!("disabled after warmup: {invalid} of {invalid} warmup samples invalid")
                }
                (valid, invalid) => format!(
                    "disabled after warmup: {valid} valid but {invalid} invalid warmup samples \
                     (a working backend produces zero invalid)"
                ),
            };
            log::info!(
                "GPU/frame: {reason} -- this backend's pass-scoped timing has not been shown to \
                 work here (RUST_LOG=debug shows any raw begin/end values that were seen). Use \
                 --gpu-timing on to force it anyway."
            );
            gpu_timing_disabled_reason = Some(reason);
            gpu_timer = None;
        }
    }

    // Measure sustained throughput over wall-clock time, plus per-frame CPU cost.
    let mut cpu_ms: Vec<f64> = Vec::with_capacity(MEASURE_FRAMES as usize);
    let mut gpu_ms: Vec<f64> = Vec::new();
    let mut gpu_invalid = 0u64;
    let mut draws_sum = 0u64;
    let mut visible_sum = 0u64;
    let mut triangles_sum = 0u64;
    let mut far_patches_sum = 0u64;
    let mut far_triangles_sum = 0u64;
    let mut far_vertices_sum = 0u64;
    let (mut far_trees_sum, mut far_tree_draws_sum, mut far_tree_runs_sum) = (0u64, 0u64, 0u64);
    let mut tree_work = cubara_render::TreeWork::default();
    let mut tree_rebuild_frames = 0u32;
    let mut tree_triangles_sum = 0u64;
    let wall_start = Instant::now();
    for _ in 0..MEASURE_FRAMES {
        cubara_render::Profiler::new_frame();
        let (ms, draws, visible) = submit_frame(
            &mut arena,
            &mut trees,
            &mut far_terrain,
            &mut far_trees,
            &mut scene,
            virtual_t,
            gpu_timer.as_ref(),
            frame_index,
        );
        cpu_ms.push(ms);
        draws_sum += draws as u64;
        visible_sum += visible as u64;
        triangles_sum += arena.visible_triangles();
        let work = trees.last_work();
        tree_work += work;
        tree_rebuild_frames += u32::from(work.rebuilt > 0);
        tree_triangles_sum += u64::from(tree_triangles.get());
        if let Some(f) = far_terrain.as_ref() {
            far_patches_sum += f.drawn() as u64;
            far_triangles_sum += f.drawn_triangles();
            far_vertices_sum += f.drawn_cost().1;
        }
        if let Some(t) = far_trees.as_ref() {
            let (draws, runs) = t.handed_cost();
            far_trees_sum += t.handed() as u64;
            far_tree_draws_sum += u64::from(draws);
            far_tree_runs_sum += runs;
        }
        let _ = device.poll(wgpu::PollType::Poll);
        // One slot per frame, round-robin, not all `GPU_TIMER_DEPTH` of them:
        // scanning every slot every frame was measured to slow down
        // *subsequent* frames' CPU submit time even though the scan itself
        // sits outside `submit_frame`'s timed window -- `take_ms`'s
        // `get_mapped_range`/`unmap` contend with wgpu's internal device
        // locking that `arena.prepare`/`create_command_encoder` also use, so
        // a big scan leaks into the next frame's numbers. One check per frame
        // still visits every slot once every `GPU_TIMER_DEPTH` frames, which
        // is plenty -- this is sampling for a distribution, not a per-frame
        // reading each frame needs by the next frame.
        if let Some(timer) = &gpu_timer {
            let check_slot = (frame_index as usize) % GPU_TIMER_DEPTH;
            match timer.take_ms(check_slot) {
                Some(GpuSample::Ms(ms)) => gpu_ms.push(ms),
                Some(GpuSample::Invalid) => gpu_invalid += 1,
                None => {}
            }
        }
        virtual_t += VIRTUAL_DT;
        frame_index += 1;
    }
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let wall_secs = wall_start.elapsed().as_secs_f64();
    // The round-robin check above only visits slot `frame % GPU_TIMER_DEPTH`
    // once per frame, so whichever slots were written in the loop's last
    // `GPU_TIMER_DEPTH` frames never got their check-turn before the loop
    // ended -- their GPU work is done (the `Wait` above blocked until it
    // was), just never collected. One full scan here picks up that tail.
    if let Some(timer) = &gpu_timer {
        for slot in 0..GPU_TIMER_DEPTH {
            match timer.take_ms(slot) {
                Some(GpuSample::Ms(ms)) => gpu_ms.push(ms),
                Some(GpuSample::Invalid) => gpu_invalid += 1,
                None => {}
            }
        }
    }
    let avg_draws = draws_sum as f64 / MEASURE_FRAMES as f64;
    let avg_visible = visible_sum as f64 / MEASURE_FRAMES as f64;
    log::info!(
        "triangles drawn: avg {:.0} (faces turned away from the camera left out)",
        triangles_sum as f64 / MEASURE_FRAMES as f64
    );
    if far_terrain.is_some() {
        log::info!(
            "far terrain drawn: avg {:.0} patches, {:.0} triangles (skirts included), {:.0} vertices issued (padding included), quad scale x{}",
            far_patches_sum as f64 / MEASURE_FRAMES as f64,
            far_triangles_sum as f64 / MEASURE_FRAMES as f64,
            far_vertices_sum as f64 / MEASURE_FRAMES as f64,
            view.far_quad_scale
        );
        // Those on the squares in view (`cubara_render::far_trees::FarTrees`).
        // How many a frame shows is `far_trees_census`'s `far_trees_drawn`.
        log::info!(
            "far trees handed to the GPU: avg {:.0} trees of {} in reach, {:.0} vertex shader runs, {:.1} draws",
            far_trees_sum as f64 / MEASURE_FRAMES as f64,
            far_trees.as_ref().map_or(0, |t| t.in_reach()),
            far_tree_runs_sum as f64 / MEASURE_FRAMES as f64,
            far_tree_draws_sum as f64 / MEASURE_FRAMES as f64,
        );
    }

    log::info!(
        "near trees handed to the GPU: avg {:.0} triangles (of each model the faces toward the eye)",
        tree_triangles_sum as f64 / MEASURE_FRAMES as f64
    );
    log::info!(
        "{}",
        tree_work_line(tree_work, tree_rebuild_frames, MEASURE_FRAMES)
    );

    let fps = report(
        MEASURE_FRAMES,
        wall_secs,
        cpu_ms,
        gpu_ms,
        gpu_invalid,
        gpu_timing_disabled_reason,
        avg_draws,
        avg_visible,
        total_nodes,
        arena.usage(),
    );
    Outcome::Measured { fps }
}

/// **Where the voxel nodes' trees' CPU time went** (#392 decision 3): the
/// three parts of `TreeArena::prepare` as averages over the measured frames
/// -- the frustum test over the tree-bearing nodes, laying out and copying
/// the contributing nodes' instances, and handing them to the queue -- with
/// the work behind them: `work` is the frames' sum, `rebuilt` how many of
/// the `frames` wrote a list again.
pub fn tree_work_line(work: cubara_render::TreeWork, rebuilt: u32, frames: u32) -> String {
    let n = frames.max(1) as f64;
    let us = |d: std::time::Duration| d.as_secs_f64() * 1e6 / n;
    format!(
        "TREES: cull {:.2} us | flatten {:.2} us | upload {:.2} us a frame | \
         {:.0} nodes tested, {:.0} contributing, {:.0} instances written a frame; \
         a list written again in {rebuilt} of {frames} frames",
        us(work.cull),
        us(work.flatten),
        us(work.upload),
        work.tested as f64 / n,
        work.contributing as f64 / n,
        work.instances as f64 / n,
    )
}

/// The far-terrain qualities tried against `target_fps`, best-looking first,
/// each at every gate eye -- stopping at the first that holds it everywhere.
/// What `--bench gate` (at 1,000) and `--bench tune` (at the monitor's
/// refresh rate) both run, at the far quad scale given (the game's unless
/// `--far-quad-scale` asked for another). With `held`, that quality alone; under the
/// trees of `biomes`.
#[allow(clippy::too_many_arguments)]
pub fn try_qualities(
    target_fps: f64,
    size: (u32, u32),
    overlay: bool,
    gpu_timing: GpuTimingMode,
    fog: bool,
    (far_quad_scale, far_trees, light, biomes): (f64, bool, bool, Biomes),
    asked: Option<crate::ring_schedule::Rings>,
    eyes: &[GateEye],
    hour: Option<crate::day::Moment>,
    held: Option<crate::far_streaming::FarQuality>,
    ways: &Tries,
) -> Vec<(crate::far_streaming::FarQuality, Vec<(GateEye, Outcome)>)> {
    let mut tries = Vec::new();
    for quality in crate::far_streaming::FarQuality::BEST_FIRST {
        if held.is_some_and(|held| held != quality) {
            continue;
        }
        // As the game would stream at this quality, unless `asked` otherwise.
        let rings = crate::ring_schedule::Rings::at(quality, asked);
        let view_radius = rings.reach_chunks();
        let results: Vec<_> = eyes
            .iter()
            .map(|gate_eye| {
                log::info!(
                    "{}, gate eye {}: {:?}",
                    quality.name(),
                    gate_eye.name,
                    gate_eye.eye
                );
                let view = View {
                    floor: 0,
                    eye: Some(gate_eye.eye),
                    squash: Some(crate::streaming::VERTICAL_LOD_SQUASH),
                    far: Some(quality),
                    far_quad_scale,
                    far_trees,
                    biomes,
                    rings,
                    hour,
                    // The gate and the tuning judge the game.
                    water_look: cubara_voxel::WaterLook::GAME,
                    light,
                };
                (
                    *gate_eye,
                    run(view_radius, size, view, overlay, gpu_timing, fog, ways),
                )
            })
            .collect();
        let (met, line) = verdict_at(&results, target_fps);
        log::info!("TRY {}: {line}", quality.name());
        tries.push((quality, results));
        if met {
            break;
        }
    }
    tries
}

/// The wood eye's floor, in frames a second at [`WOOD_QUALITY`] on the M3
/// (`docs/BIOMES.md` §11: chosen, not derived).
pub const WOOD_FLOOR: f64 = 750.0;
/// The quality a wood is measured at, unless `--far-quality` asks for another.
pub const WOOD_QUALITY: crate::far_streaming::FarQuality = crate::far_streaming::FarQuality::Medium;

/// The wood eye (`cubara_world::eyes::wood_eye`) in the woods of `biomes`: over a forest
/// that fills the view.
pub fn wood_eye(biomes: Biomes) -> GateEye {
    let world = crate::biomes::world_of_the_bench(biomes);
    GateEye {
        name: "wood",
        eye: cubara_world::eyes::wood_eye(world.worldgen()).expect("a wood"),
        must_see: true,
    }
}

/// **What a wood costs a frame** (`docs/BIOMES.md` §11): the frames a second at the wood
/// eye without the wood and with it, one after the other. By turns, since a machine is
/// not as fast at noon as at one.
pub fn wood_runs(turns: usize, frames: impl Fn(bool) -> Outcome) -> Vec<[Outcome; 2]> {
    (0..turns).map(|_| [false, true].map(&frames)).collect()
}

/// [`wood_runs`] as the rows of `BENCHMARKS.md` record it: every run as it came out.
pub fn wood_line(eye: &GateEye, runs: &[[Outcome; 2]]) -> String {
    let side = |k: usize| {
        let each: Vec<String> = runs
            .iter()
            .map(|run| match run[k] {
                Outcome::Measured { fps } => format!("{fps:.0}"),
                Outcome::NothingInView => "nothing in view".to_string(),
            })
            .collect();
        each.join(" / ")
    };
    format!(
        "WOOD: without {} FPS, with {} FPS | the floor on the M3 is {WOOD_FLOOR:.0} | {}",
        side(0),
        side(1),
        eyes_line(std::slice::from_ref(eye))
    )
}

/// The gate's line over [`try_qualities`]' results: met at the best-looking
/// quality that held `target_fps` everywhere, or not met, with what each
/// quality tried measured. `Off` can never meet it -- the flight eye must see
/// something, and without the far terrain it sees nothing.
pub fn gate_line(
    tries: &[(crate::far_streaming::FarQuality, Vec<(GateEye, Outcome)>)],
    target_fps: f64,
) -> (bool, String) {
    for (quality, results) in tries {
        let (met, parts) = verdict_at(results, target_fps);
        if met {
            return (true, format!("GATE: MET at {} | {parts}", quality.name()));
        }
    }
    let tried: Vec<String> = tries
        .iter()
        .map(|(q, r)| format!("{}: {}", q.name(), verdict_at(r, target_fps).1))
        .collect();
    (false, format!("GATE: NOT MET | {}", tried.join(" ; ")))
}

/// **The gate's eyes that `--eyes` names**, with commas between them: all of them without it.
/// A few of them are a measurement and never the gate ([`some_eyes_line`]).
pub fn eyes_named(eyes: &[GateEye], names: Option<&str>) -> Result<Vec<GateEye>, String> {
    let Some(names) = names else {
        return Ok(eyes.to_vec());
    };
    let of = |name: &str| {
        let eye = eyes.iter().find(|eye| eye.name == name.trim());
        eye.copied()
            .ok_or_else(|| format!("--eyes: no eye is called {name:?}"))
    };
    names.split(',').map(of).collect()
}

/// What [`gate_line`] would say, for a run that is not the whole gate: some of its eyes, or
/// ways that are tried, whose rates stand in lines of their own. Never that the gate is met.
pub fn some_eyes_line(
    tries: &[(crate::far_streaming::FarQuality, Vec<(GateEye, Outcome)>)],
    ways: &Tries,
) -> String {
    if !ways.each.is_empty() {
        return "NOT THE GATE: read the lines that begin with WAY".to_string();
    }
    let each = tries.iter().map(|(quality, results)| {
        let (_, parts) = verdict_at(results, 1000.0);
        format!("{}: {parts}", quality.name())
    });
    let each: Vec<String> = each.collect();
    format!("NOT THE GATE, A PART OF IT: {}", each.join(" ; "))
}

/// The GPU a benchmark here would run on, by name -- what a tuned setting is
/// recorded against (`crate::settings::Tuned`).
pub fn adapter_name() -> Option<String> {
    let instance = cubara_render::new_instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    Some(adapter.get_info().name)
}

/// The best quality that held `target_fps` at every eye, from
/// [`try_qualities`]' results -- or `None` when none did.
pub fn best_quality(
    tries: &[(crate::far_streaming::FarQuality, Vec<(GateEye, Outcome)>)],
    target_fps: f64,
) -> Option<crate::far_streaming::FarQuality> {
    tries
        .iter()
        .find(|(_, results)| verdict_at(results, target_fps).0)
        .map(|(q, _)| *q)
}

/// One of the gate's fixed first-person eyes (`ROADMAP.md`, recorded
/// 2026-09-26: the 1000-FPS criterion measures what the player sees).
#[derive(Clone, Copy, Debug)]
pub struct GateEye {
    pub name: &'static str,
    pub eye: [f32; 3],
    /// Whether an empty view from here fails the gate. `false` only where the
    /// game is known not to draw anything yet, so the gate says so rather than
    /// failing phases that were closed before the owner asked for it.
    pub must_see: bool,
}

/// The owner's three eyes: on the ground, on a hill, and in flight -- each
/// at the full view distance, each at 1,000 FPS or more.
pub const GATE_EYES: [GateEye; 3] = [
    GateEye {
        name: "ground",
        eye: [8.0, 40.0, 8.0],
        must_see: true,
    },
    GateEye {
        name: "hill",
        eye: [8.0, 300.0, 8.0],
        must_see: true,
    },
    // The voxels reach 1,024 blocks down from here and the ground is further;
    // the far terrain (`docs/PROPOSAL_FAR_VIEW.md`, F3) is what this eye sees.
    GateEye {
        name: "flight",
        eye: [8.0, 3000.0, 8.0],
        must_see: true,
    },
];

/// The seed the gate's landscape eyes are resolved on: the default world's
/// (issue #349 decision 1).
pub const GATE_SEED: u64 = cubara_world::DEFAULT_SEED;

/// **PROVISIONAL (the owner's open question on #349):** the gate's eyes are
/// *rules* found on [`GATE_SEED`] -- answer (a), "rules, fixed now" -- not
/// coordinates written down. Until he answers, (a) is what the gate measures;
/// under (b) these four points would be frozen as constants and under (c)
/// frozen once the Alpine forms land. Every `BENCHMARKS.md` gate row records
/// where the rules found them.
///
/// The rules, `cubara_world::eyes`, resolved on [`GATE_SEED`]: a valley
/// floor, a pass, a peak, and a flight eye over all of it.
pub fn landscape_eyes() -> ([GateEye; 4], cubara_world::eyes::Landscape) {
    let gen = cubara_world::WorldGen::new(GATE_SEED);
    let landscape = cubara_world::eyes::resolve(&gen);
    (eyes_of(&landscape), landscape)
}

/// The four [`GateEye`]s of a resolved landscape.
pub fn eyes_of(l: &cubara_world::eyes::Landscape) -> [GateEye; 4] {
    use cubara_world::eyes::{flight_eye, ground_eye};
    let height = cubara_sim::physics::EYE_HEIGHT.to_f32();
    let at = |name, eye| GateEye {
        name,
        eye,
        must_see: true,
    };
    [
        at("valley", ground_eye(l.valley, height)),
        at("pass", ground_eye(l.pass, height)),
        at("peak", ground_eye(l.peak, height)),
        at("flight", flight_eye(l)),
    ]
}

/// The eyes as the rows of `BENCHMARKS.md` record them.
pub fn eyes_line(eyes: &[GateEye]) -> String {
    let parts: Vec<String> = eyes
        .iter()
        .map(|e| format!("{} [{}, {}, {}]", e.name, e.eye[0], e.eye[1], e.eye[2]))
        .collect();
    format!("eyes {}", parts.join(" "))
}

/// Whether every eye in `results` held `target_fps` -- an empty view failing
/// where the eye must see something -- and what each measured.
pub fn verdict_at(results: &[(GateEye, Outcome)], target_fps: f64) -> (bool, String) {
    let mut met = true;
    let parts: Vec<String> = results
        .iter()
        .map(|(eye, outcome)| match *outcome {
            Outcome::Measured { fps } => {
                if fps < target_fps {
                    met = false;
                }
                format!("{} {fps:.0} FPS", eye.name)
            }
            Outcome::NothingInView if eye.must_see => {
                met = false;
                format!("{} nothing in view (must see something)", eye.name)
            }
            Outcome::NothingInView => format!("{} nothing in view yet", eye.name),
        })
        .collect();
    (met, parts.join(" | "))
}

#[allow(clippy::too_many_arguments)]
fn report(
    frames: u32,
    wall_secs: f64,
    mut cpu_ms: Vec<f64>,
    mut gpu_ms: Vec<f64>,
    gpu_invalid: u64,
    gpu_timing_disabled_reason: Option<String>,
    avg_draws: f64,
    avg_visible: f64,
    total_nodes: usize,
    arena_usage: cubara_render::ArenaUsage,
) -> f64 {
    let throughput = frames as f64 / wall_secs;

    cpu_ms.sort_by(|a, b| a.partial_cmp(b).expect("no NaN frame times"));
    let n = cpu_ms.len();
    let cpu_avg = cpu_ms.iter().sum::<f64>() / n as f64;
    let cpu_p50 = cpu_ms[n / 2];
    let cpu_p99 = cpu_ms[((n as f64 * 0.99) as usize).min(n - 1)];

    // GPU/frame: how long the scene's passes took on the GPU, with what the
    // frame drew of the sky's maps before them (`GpuTimestamps`), separate
    // from `CPU submit / frame` above -- at high resolutions the two move
    // together (submit stalls on a full GPU), which is exactly the
    // GPU-backpressure `CPU/frame` alone can't tell apart from real CPU cost.
    // `None` when the device has no `TIMESTAMP_QUERY`, or
    // (in principle) if every readback is still in flight at report time.
    // How many of `frames` actually got a GPU reading -- the ring skips a
    // frame's timing rather than stall when a readback is still in flight
    // (see `GpuTimer::write_slot`), so a p99 built from far fewer samples
    // than `frames` would otherwise look identical to one from all of them.
    // `gpu_invalid` (a non-increasing begin/end pair, `GpuSample::Invalid`)
    // is counted separately and never folded into the average -- see
    // `GpuTimer::take_ms`.
    let gpu_sample_count = gpu_ms.len();
    let gpu_stats = gpu_stats_are_trustworthy(gpu_sample_count, gpu_invalid).then(|| {
        gpu_ms.sort_by(|a, b| a.partial_cmp(b).expect("no NaN GPU frame times"));
        let n = gpu_ms.len();
        let avg = gpu_ms.iter().sum::<f64>() / n as f64;
        let p99 = gpu_ms[((n as f64 * 0.99) as usize).min(n - 1)];
        (avg, p99)
    });
    let gpu_line = match (&gpu_stats, &gpu_timing_disabled_reason) {
        (Some((avg, p99)), _) => format!(
            "avg {avg:.3} ms | p99 {p99:.3} | samples {gpu_sample_count}/{frames} | invalid {gpu_invalid}"
        ),
        (None, Some(reason)) => format!("n/a ({reason})"),
        (None, None) if gpu_invalid > 0 && gpu_sample_count == 0 => {
            format!("n/a ({gpu_invalid} invalid samples, 0 valid)")
        }
        (None, None) if gpu_invalid > 0 => format!(
            "n/a ({gpu_sample_count} valid, {gpu_invalid} invalid -- too many invalid to trust an average)"
        ),
        (None, None) => "n/a".to_string(),
    };

    log::info!("=========== BENCHMARK RESULT ===========");
    log::info!("frames            : {frames}");
    log::info!("throughput        : {throughput:.0} FPS (sustained, pipelined)");
    log::info!("CPU submit / frame: avg {cpu_avg:.3} ms | p50 {cpu_p50:.3} | p99 {cpu_p99:.3}");
    log::info!("GPU pass / frame  : {gpu_line}");
    log::info!("draws issued      : avg {avg_draws:.1}");
    log::info!("nodes drawn       : avg {avg_visible:.1} / {total_nodes} (frustum-culled)");
    match peak_rss_mib() {
        Some(mib) => log::info!("peak RSS          : {mib:.0} MiB"),
        None => log::info!("peak RSS          : n/a"),
    }
    // Arena occupancy -- issue #390 decision 4, the row R1b never got
    // (BENCHMARKS.md). `visible_draws` is this run's actual per-frame draw
    // count, not the resident node count (#390 fixed the two being
    // conflated), so a draws-side regression shows up here even while nodes
    // has headroom.
    let vertex_pct =
        100.0 * arena_usage.vertices_used as f64 / arena_usage.vertices_capacity as f64;
    let index_pct = 100.0 * arena_usage.indices_used as f64 / arena_usage.indices_capacity as f64;
    log::info!(
        "arena occupancy   : vertices {vertex_pct:.1}%, indices {index_pct:.1}%, nodes {}/{}",
        arena_usage.resident_nodes,
        arena_usage.nodes_capacity,
    );
    log::info!("========================================");
    // Lead with the numbers so every run is a data point for the performance
    // history in BENCHMARKS.md; the 1000-FPS gate is just a trailing tag now.
    let gate = if throughput >= 1000.0 {
        "MET"
    } else {
        "NOT MET"
    };
    let gpu_summary = match (&gpu_stats, &gpu_timing_disabled_reason) {
        (Some((avg, p99)), _) if gpu_invalid > 0 => format!(
            "GPU/frame avg {avg:.3} ms (p99 {p99:.3}, {gpu_sample_count} samples, {gpu_invalid} invalid)"
        ),
        (Some((avg, p99)), _) => {
            format!("GPU/frame avg {avg:.3} ms (p99 {p99:.3}, {gpu_sample_count} samples)")
        }
        (None, Some(reason)) => format!("GPU/frame n/a ({reason})"),
        (None, None) => "GPU/frame n/a".to_string(),
    };
    log::info!(
        "SUMMARY: {throughput:.0} FPS | CPU/frame avg {cpu_avg:.3} ms (p99 {cpu_p99:.3}) | \
         {gpu_summary} | {avg_draws:.0} draws ({avg_visible:.0}/{total_nodes} nodes) | \
         1000-FPS gate {gate}"
    );
    log::info!(
        "ARENA: vertices {vertex_pct:.1}%, indices {index_pct:.1}%, nodes {}/{}",
        arena_usage.resident_nodes,
        arena_usage.nodes_capacity,
    );
    throughput
}

/// Peak resident set size since process start, in MiB -- `VmHWM` from
/// `/proc/self/status`. `None` off Linux: `getrusage`'s `ru_maxrss` would
/// cover macOS/Windows too, but that's a `libc` dependency this crate
/// doesn't otherwise need, so it's left for whoever next measures on those
/// platforms to add rather than pulled in for a `n/a` line to say less often.
fn peak_rss_mib() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmHWM:") {
                let kib: f64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
                return Some(kib / 1024.0);
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Parse a `--size` value: `WIDTHxHEIGHT`, both positive, e.g. `2560x1440`.
pub fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Where the orbit camera is at virtual time `t` -- the same path
/// `CameraUniform::view_proj_matrix` draws from.
fn orbit_eye(t: f32, center: [f32; 3], radius: f32) -> [f32; 3] {
    CameraUniform::orbit_eye(t, center, radius)
}

/// Whether the warm-up is done: at least [`WARMUP_FRAMES`] frames *and* at
/// least [`WARMUP_MIN`] of wall time -- the frames so every backend has
/// compiled and uploaded what the scene needs, the time so the CPU and GPU
/// have reached the clocks a player's sustained play runs at.
fn warmed_up(frames: u32, elapsed: Duration) -> bool {
    frames >= WARMUP_FRAMES && elapsed >= WARMUP_MIN
}

/// Where on the camera path warm-up frame `frame` is, in frames from the
/// start: the first [`WARMUP_FRAMES`] of the path, over and over, so however
/// long the warm-up runs, the measured frames start where they always did.
fn warmup_path_step(frame: u32) -> u32 {
    frame % WARMUP_FRAMES
}

/// Parse a `--eye` value: `X,Y,Z` in blocks, e.g. `8,40,8`.
pub fn parse_eye(text: &str) -> Option<[f32; 3]> {
    let parts: Vec<f32> = text
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    <[f32; 3]>::try_from(parts).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_render::{classify_sample, timestamp_indices};

    #[test]
    fn the_warm_up_needs_both_the_frames_and_the_time() {
        let second = Duration::from_secs(1);
        // Enough frames, not enough time: the ~50 ms that 200 frames take on a
        // fast machine is exactly what measured a CPU/GPU still clocking up.
        assert!(!warmed_up(WARMUP_FRAMES, Duration::from_millis(50)));
        assert!(!warmed_up(100_000, second - Duration::from_millis(1)));
        // Enough time, not enough frames: a slow machine still does all 200.
        assert!(!warmed_up(WARMUP_FRAMES - 1, 10 * second));
        // Both: done, from the first moment both hold.
        assert!(warmed_up(WARMUP_FRAMES, second));
        assert!(warmed_up(4_000, second + Duration::from_millis(1)));
    }

    #[test]
    fn a_long_warm_up_goes_round_the_same_stretch_of_path() {
        // However long the warm-up, it never leaves the first WARMUP_FRAMES
        // of the camera path -- the measured frames start where they always
        // did, so a longer warm-up cannot change the scene being measured.
        assert_eq!(warmup_path_step(0), 0);
        assert_eq!(warmup_path_step(WARMUP_FRAMES - 1), WARMUP_FRAMES - 1);
        assert_eq!(warmup_path_step(WARMUP_FRAMES), 0);
        assert_eq!(warmup_path_step(3 * WARMUP_FRAMES + 7), 7);
        assert!((0..20_000).all(|f| warmup_path_step(f) < WARMUP_FRAMES));
    }
    use crate::far_streaming::FarQuality;

    fn eye(name: &'static str, must_see: bool) -> GateEye {
        GateEye {
            name,
            eye: [0.0; 3],
            must_see,
        }
    }

    fn at(fps: f64) -> Outcome {
        Outcome::Measured { fps }
    }

    /// **A quality is measured with the sky the game shows at it**: no clouds at
    /// Low, nor without a far terrain.
    #[test]
    fn a_view_has_the_sky_of_its_quality() {
        use crate::far_streaming::FarQuality::{High, Low, Medium};
        let clouds = |far| {
            let view = View {
                floor: 0,
                eye: None,
                squash: None,
                far,
                far_quad_scale: 1.0,
                far_trees: true,
                biomes: Biomes::Off,
                rings: crate::ring_schedule::Rings::GAME,
                hour: Some(crate::day::Moment {
                    days: 0.5,
                    seed: 7,
                    sky: None,
                }),
                light: true,
                water_look: cubara_voxel::WaterLook::GAME,
            };
            let heavens = view.at_hour().heavens.expect("an hour has a sky");
            assert!(heavens.gradient);
            heavens.clouds.is_some()
        };
        let qualities = [None, Some(Low), Some(Medium), Some(High)];
        assert_eq!(qualities.map(clouds), [false, false, true, true]);
    }

    #[test]
    fn every_measured_eye_must_reach_the_target() {
        let (a, b) = (eye("ground", true), eye("hill", true));
        let (met, line) = verdict_at(&[(a, at(3482.0)), (b, at(3203.0))], 1000.0);
        assert!(met, "{line}");
        assert_eq!(line, "ground 3482 FPS | hill 3203 FPS");
        let (met, line) = verdict_at(&[(a, at(3482.0)), (b, at(999.0))], 1000.0);
        assert!(!met, "one eye under 1000 passed: {line}");
        // Exactly the target is the target, not under it.
        assert!(verdict_at(&[(a, at(1000.0))], 1000.0).0);
        // And the target is whatever is asked: a 144 Hz monitor's.
        assert!(verdict_at(&[(a, at(150.0))], 144.0).0);
        assert!(!verdict_at(&[(a, at(140.0))], 144.0).0);
    }

    #[test]
    fn an_empty_view_fails_where_something_must_be_seen() {
        let (met, line) = verdict_at(&[(eye("ground", true), Outcome::NothingInView)], 1000.0);
        assert!(!met, "an eye that must see drew nothing and passed: {line}");
    }

    #[test]
    fn an_empty_view_is_reported_not_counted_where_nothing_is_drawn_yet() {
        let quiet = eye("quiet", false);
        let (met, line) = verdict_at(
            &[
                (eye("ground", true), at(2000.0)),
                (quiet, Outcome::NothingInView),
            ],
            1000.0,
        );
        assert!(met, "{line}");
        assert!(line.contains("quiet nothing in view yet"), "{line}");
        assert!(
            !verdict_at(&[(quiet, at(500.0))], 1000.0).0,
            "once it draws, it counts"
        );
    }

    fn tries(fps: &[(FarQuality, f64)]) -> Vec<(FarQuality, Vec<(GateEye, Outcome)>)> {
        fps.iter()
            .map(|&(q, f)| {
                (
                    q,
                    vec![
                        (eye("ground", true), at(f)),
                        (eye("flight", true), at(f + 100.0)),
                    ],
                )
            })
            .collect()
    }

    /// The gate is met at the best-looking quality that holds 1,000, and says
    /// which; the benchmark picks the same way at any target.
    #[test]
    fn the_best_looking_quality_that_holds_the_target_is_chosen() {
        let t = tries(&[(FarQuality::High, 850.0), (FarQuality::Medium, 1050.0)]);
        let (met, line) = gate_line(&t, 1000.0);
        assert!(met);
        assert!(
            line.starts_with("GATE: MET at Medium | ground 1050 FPS"),
            "{line}"
        );
        assert_eq!(best_quality(&t, 1000.0), Some(FarQuality::Medium));
        assert_eq!(
            best_quality(&t, 60.0),
            Some(FarQuality::High),
            "a 60 Hz monitor takes High"
        );

        let t = tries(&[(FarQuality::High, 850.0), (FarQuality::Low, 900.0)]);
        let (met, line) = gate_line(&t, 1000.0);
        assert!(!met);
        assert!(
            line.starts_with("GATE: NOT MET | High: ground 850 FPS"),
            "{line}"
        );
        assert!(line.contains("Low: ground 900 FPS"), "{line}");
        assert_eq!(best_quality(&t, 1000.0), None);
    }

    /// Some of the gate's eyes, or a way that is tried, never read as the gate met.
    #[test]
    fn a_part_of_the_gate_is_not_the_gate() {
        let eyes = eyes_named(&GATE_EYES, Some("flight,ground")).expect("two eyes");
        assert_eq!([eyes[0].name, eyes[1].name], ["flight", "ground"]);
        assert_eq!(eyes_named(&GATE_EYES, None).map(|eyes| eyes.len()), Ok(3));
        assert!(eyes_named(&GATE_EYES, Some("ground,moon")).is_err());
        let fast = eyes
            .into_iter()
            .map(|eye| (eye, Outcome::Measured { fps: 5000.0 }));
        let fast = [(FarQuality::Low, fast.collect())];
        let line = some_eyes_line(&fast, &Tries::default());
        assert!(line.contains("flight 5000 FPS"), "{line}");
        assert!(!line.contains("GATE: MET"), "{line}");
        // (With ways tried the rate of the last one is nobody's result.)
        let ways = Tries::of(Some("game/no-near"), 1).expect("ways");
        let line = some_eyes_line(&fast, &ways);
        assert!(
            !line.contains("FPS") && !line.contains("GATE: MET"),
            "{line}"
        );
    }

    /// `Off` cannot pass the gate: without the far terrain the flight eye
    /// sees nothing, and it must see something.
    #[test]
    fn off_never_meets_the_gate() {
        let off = vec![(
            FarQuality::Off,
            vec![
                (eye("ground", true), at(5000.0)),
                (GATE_EYES[2], Outcome::NothingInView),
            ],
        )];
        assert!(!gate_line(&off, 1000.0).0);
    }

    /// The `TREES` line gives each part as its average over the frames, in
    /// microseconds, and the counts as averages too -- not the sums it is
    /// handed.
    #[test]
    fn the_trees_line_averages_each_part_over_the_frames() {
        let us = std::time::Duration::from_micros;
        let work = cubara_render::TreeWork {
            cull: us(3_000),
            flatten: us(5_000),
            upload: us(500),
            tested: 400_000,
            contributing: 100_000,
            rebuilt: 1_500,
            instances: 2_000_000,
        };
        assert_eq!(
            tree_work_line(work, 900, 1_000),
            "TREES: cull 3.00 us | flatten 5.00 us | upload 0.50 us a frame | \
             400 nodes tested, 100 contributing, 2000 instances written a frame; \
             a list written again in 900 of 1000 frames"
        );
    }

    /// The four points the rules find on [`GATE_SEED`] today (issue #349).
    /// A terrain PR that moves them updates this in a labelled commit and says
    /// why, as it would a golden: the rows of `BENCHMARKS.md` record the
    /// points they were measured at, so a moved point is a new baseline.
    #[test]
    fn the_gate_eyes_resolve_to_the_recorded_points() {
        use cubara_world::eyes::{Landscape, Spot};
        let spot = |x, z, surface| Spot { x, z, surface };
        let recorded = Landscape {
            // World version 18 (#357, the land with mountains): summits stand
            // alone and higher than the range did (1,100 at the most before),
            // and the flight eye 1,500 over the highest sample. The pass, the
            // highest sample on the way between two such summits, is the first
            // one down from the highest.
            peak: spot(5760, 6861, 1586),
            second_peak: spot(-7040, 5120, 1447),
            valley: spot(7788, 2816, 201),
            pass: spot(5824, 6784, 1513),
            flight_y: 3077,
        };
        let (eyes, found) = landscape_eyes();
        assert_eq!(found, recorded, "the rules moved: record the new points");
        let names: Vec<&str> = eyes.iter().map(|e| e.name).collect();
        assert_eq!(names, ["valley", "pass", "peak", "flight"]);
        assert!(eyes.iter().all(|e| e.must_see));
        // Each ground eye stands over its column's middle, one block over the
        // surface block plus the player's eye height.
        let height = cubara_sim::physics::EYE_HEIGHT.to_f32();
        for (eye, s) in eyes
            .iter()
            .zip([recorded.valley, recorded.pass, recorded.peak])
        {
            assert_eq!(
                eye.eye,
                [
                    s.x as f32 + 0.5,
                    (s.surface + 1) as f32 + height,
                    s.z as f32 + 0.5
                ]
            );
        }
        assert_eq!(eyes[3].eye, [0.5, 3077.0, 0.5]);
    }

    /// `--old-eyes` keeps the three fixed points every row before #349
    /// measured: the history does not break.
    #[test]
    fn the_old_eyes_are_still_the_three_fixed_points() {
        let old: Vec<([f32; 3], &str)> = GATE_EYES.iter().map(|e| (e.eye, e.name)).collect();
        assert_eq!(
            old,
            [
                ([8.0, 40.0, 8.0], "ground"),
                ([8.0, 300.0, 8.0], "hill"),
                ([8.0, 3000.0, 8.0], "flight")
            ]
        );
    }

    /// The wood is measured by turns, off first, and every run is written down.
    #[test]
    fn a_wood_is_measured_by_turns() {
        let asked = std::cell::RefCell::new(Vec::new());
        let runs = wood_runs(3, |wood| {
            asked.borrow_mut().push(wood);
            at(if wood { 800.0 } else { 1200.0 } + asked.borrow().len() as f64)
        });
        assert_eq!(*asked.borrow(), [false, true, false, true, false, true]);
        let eye = GateEye {
            name: "wood",
            eye: [1.0, 2.0, 3.0],
            must_see: true,
        };
        let line = wood_line(&eye, &runs);
        assert!(line.starts_with("WOOD: without 1201 / 1203 / 1205 FPS, with 802 / 804 / 806 FPS"));
        assert!(line.ends_with("eyes wood [1, 2, 3]"), "{line}");
    }

    /// The flight eye is the one the far terrain (block F3) exists for. When
    /// that lands, this test is the reminder to hold it to the gate.
    #[test]
    fn bench_gate_is_the_gate_and_anything_else_is_a_radius() {
        assert_eq!(parse_target(Some("gate")), Target::Gate);
        assert_eq!(parse_target(Some("wood")), Target::Wood);
        assert_eq!(parse_target(Some("tune")), Target::Tune);
        assert_eq!(parse_target(Some("flight")), Target::Flight);
        assert_eq!(parse_target(Some("reload")), Target::Reload);
        assert_eq!(parse_target(Some("edits")), Target::Edits);
        assert_eq!(parse_target(Some("worldgen")), Target::Worldgen);
        assert_eq!(parse_target(Some("64")), Target::Radius(64));
        assert_eq!(parse_target(None), Target::Radius(12));
        // A flag straight after `--bench` is not a radius.
        assert_eq!(parse_target(Some("--eye")), Target::Radius(12));
    }

    #[test]
    fn the_gate_eyes_are_the_owners_three() {
        let names: Vec<_> = GATE_EYES
            .iter()
            .map(|e| (e.name, e.eye[1], e.must_see))
            .collect();
        assert_eq!(
            names,
            [
                ("ground", 40.0, true),
                ("hill", 300.0, true),
                ("flight", 3000.0, true)
            ]
        );
    }

    #[test]
    fn each_slots_timestamp_indices_are_adjacent_and_slots_never_overlap() {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..GPU_TIMER_DEPTH {
            let (begin, end) = timestamp_indices(slot);
            assert_eq!(
                end,
                begin + 1,
                "slot {slot}'s end index must immediately follow its begin index"
            );
            assert!(
                seen.insert(begin) && seen.insert(end),
                "slot {slot}'s indices ({begin}, {end}) overlap an earlier slot's -- \
                 two slots would alias the same GPU timestamp"
            );
        }
    }

    /// Why [`test_gpu_timer_device`] couldn't produce a device -- kept
    /// distinct from a real device rather than collapsed to `None` (audit
    /// #5, PR #376): "no adapter at all" and "adapter present but missing
    /// `TIMESTAMP_QUERY`" are different runner conditions with different
    /// skip behaviour under `CUBARA_REQUIRE_GPU` (see
    /// `cubara_render::headless::skip_or_require_gpu` vs
    /// `skip_missing_feature`'s doc comments), and a `None` that meant
    /// either is exactly what made `CUBARA_REQUIRE_GPU=1` panic on the
    /// macOS runner, which has a Metal adapter without `TIMESTAMP_QUERY`.
    enum GpuTimerDevice {
        Device(wgpu::Device, wgpu::Queue),
        NoAdapter,
        MissingFeature(&'static str),
    }

    /// A real device, or the reason it couldn't be made -- see
    /// [`GpuTimerDevice`]. The same skip-loudly convention
    /// `mesh_arena_integration.rs` uses, split by reason.
    fn test_gpu_timer_device() -> GpuTimerDevice {
        let instance = cubara_render::new_instance();
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            }))
        else {
            return GpuTimerDevice::NoAdapter;
        };
        let (features, _) = gpu_driven_features(&adapter);
        if !features.contains(wgpu::Features::TIMESTAMP_QUERY) {
            return GpuTimerDevice::MissingFeature("TIMESTAMP_QUERY");
        }
        match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cubara-test-gpu-timer-device"),
            required_features: features,
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        })) {
            Ok((device, queue)) => GpuTimerDevice::Device(device, queue),
            Err(_) => GpuTimerDevice::NoAdapter,
        }
    }

    /// Pins `GpuTimer::take_ms`'s `take_ready` guard (the other half of the
    /// timestamp-ring safety the mutation check flagged as untested): it must
    /// return `None` both before anything was ever submitted for a slot and
    /// in the window after submit where the async map has not completed yet
    /// -- reading either would be reading a buffer that isn't mapped.
    #[test]
    fn take_ms_only_returns_a_value_once_the_slot_has_actually_finished_mapping() {
        // First, so it drops last -- after the device it protects (#475).
        let _gpu = crate::gpu_lifecycle::lock();
        const TEST_NAME: &str =
            "take_ms_only_returns_a_value_once_the_slot_has_actually_finished_mapping";
        let (device, queue) = match test_gpu_timer_device() {
            GpuTimerDevice::Device(device, queue) => (device, queue),
            GpuTimerDevice::NoAdapter => {
                cubara_render::headless::skip_or_require_gpu(TEST_NAME);
                return;
            }
            GpuTimerDevice::MissingFeature(feature) => {
                cubara_render::headless::skip_missing_feature(TEST_NAME, feature);
                return;
            }
        };
        let timer = GpuTimer::new(&device, &queue, GPU_TIMER_DEPTH);
        let slot = timer
            .write_slot(0)
            .expect("a fresh timer's slot 0 must be writable");
        assert_eq!(
            timer.take_ms(slot),
            None,
            "nothing has been submitted for this slot yet"
        );

        // A pass-scoped write, via an (empty) compute pass -- not a render
        // pass: `scripts/check-single-render-path.sh` refuses starting a
        // render pass of its own outside `scene.rs` (ARCHITECTURE.md Rule 5,
        // "the scene is encoded in one place"), and this test isn't the
        // scene, it's `GpuTimer`'s ring-safety guard. Whether pass-scoped
        // writes actually measure something real on every backend is
        // pinned separately, through the real single render path, by
        // `cubara-render`'s `gpu_timestamps.rs` integration test -- not
        // duplicated here. A compute pass's `timestamp_writes` needs the
        // same `TIMESTAMP_QUERY` feature this crate already
        // requests, so it exercises the identical write mechanism without
        // needing a render target or a texture array to bind.
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("test-gpu-timer-encoder"),
        });
        let ts = timer.timestamps(slot);
        {
            let _pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("test-gpu-timer-pass"),
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: Some(ts.begin),
                    end_of_pass_write_index: Some(ts.end),
                }),
            });
        }
        timer.resolve(&mut encoder, slot);
        queue.submit(std::iter::once(encoder.finish()));
        timer.begin_read(slot);

        assert_eq!(
            timer.take_ms(slot),
            None,
            "the async map cannot have completed synchronously with begin_read"
        );

        // Not a bare `Poll` loop with a fixed iteration count: on a software
        // adapter (lavapipe on Linux CI, WARP on Windows CI) that can spin
        // past any fixed count without the map ever completing, since
        // nothing forces the backend to make progress between polls (found
        // the hard way -- CI red on both). And not `Maintain::Wait` either:
        // wgpu gives it no timeout, so a mutation-tested build that broke
        // this path (checked directly -- this genuinely hangs the whole test
        // binary, not just a slow pass) blocks forever with no way for the
        // test harness to fail it. A wall-clock deadline gets both: real
        // adapters and CI's software ones finish in well under a second, so
        // 10s of slack costs nothing when things work and fails loudly,
        // rather than hanging, when they don't.
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut sample = None;
        while Instant::now() < deadline {
            let _ = device.poll(wgpu::PollType::Poll);
            if let Some(s) = timer.take_ms(slot) {
                sample = Some(s);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        match sample.expect("GPU map did not complete within 10s -- likely hung") {
            GpuSample::Ms(ms) => assert!(
                ms >= 0.0,
                "a pass duration read back off the GPU cannot be negative"
            ),
            // An empty 1x1 pass can legitimately resolve to `end == begin`
            // (zero elapsed time) on a fast adapter, which `take_ms` reports
            // as `Invalid` (it can't tell "zero" from "backend gave a bad
            // pair" -- see `take_ms`'s doc comment). Either outcome proves
            // the pass-scoped write path produced a real reading, which is
            // what this test is pinning.
            GpuSample::Invalid => {}
        }
    }

    #[test]
    fn gpu_timing_stays_enabled_in_auto_mode_only_when_warmup_was_entirely_clean() {
        // Nothing but bad readings.
        assert!(should_disable_gpu_timing(GpuTimingMode::Auto, 0, 5));
        // Nothing classified at all (Metal, immediately after `Wait`).
        assert!(should_disable_gpu_timing(GpuTimingMode::Auto, 0, 0));
        // The case that used to (wrongly) keep it enabled: at least one
        // "valid" sample, but not *only* valid ones -- on the M3 this was a
        // stale/shifted read landing on a neighbouring slot's begin value,
        // not a real reading, and a working backend simply produces zero
        // invalid samples. Any invalid sample at all disables it.
        assert!(should_disable_gpu_timing(GpuTimingMode::Auto, 1, 5));
        assert!(should_disable_gpu_timing(GpuTimingMode::Auto, 500, 1));
        // Entirely clean: every classified sample valid. This is the only
        // case that keeps it enabled.
        assert!(!should_disable_gpu_timing(GpuTimingMode::Auto, 1, 0));
        assert!(!should_disable_gpu_timing(GpuTimingMode::Auto, 1024, 0));
        // `On` forces it regardless of how bad warmup looked -- that is the
        // point of the override.
        assert!(!should_disable_gpu_timing(GpuTimingMode::On, 0, 5));
        // `Off` never has a timer to disable in the first place; the
        // function is still total, and should still say no.
        assert!(!should_disable_gpu_timing(GpuTimingMode::Off, 0, 5));
    }

    #[test]
    fn gpu_timer_is_only_created_when_requested_and_supported() {
        // Off never creates one, supported or not.
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::Off, true),
            GpuTimerDecision::Skip(_)
        ));
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::Off, false),
            GpuTimerDecision::Skip(_)
        ));
        // Auto and On both need the device to actually support it.
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::Auto, false),
            GpuTimerDecision::Skip(_)
        ));
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::On, false),
            GpuTimerDecision::Skip(_)
        ));
        // With support, both create one.
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::Auto, true),
            GpuTimerDecision::Create
        ));
        assert!(matches!(
            decide_gpu_timer(GpuTimingMode::On, true),
            GpuTimerDecision::Create
        ));
    }

    #[test]
    fn classify_sample_is_invalid_exactly_when_end_does_not_exceed_begin() {
        // The pattern observed on Metal: begin plausible, end always 0.
        assert_eq!(
            classify_sample(47_755_107_454_708, 0, 1.0),
            GpuSample::Invalid
        );
        // Equal counters: zero elapsed time is not distinguishable from a
        // backend that didn't resolve the end sample either -- treated the
        // same way, not as a valid 0ms reading.
        assert_eq!(classify_sample(10, 10, 1.0), GpuSample::Invalid);
        // A real, increasing pair converts through the period to ms.
        assert_eq!(classify_sample(100, 1_100, 2.0), GpuSample::Ms(0.002));
    }

    #[test]
    fn gpu_stats_need_at_least_as_many_valid_samples_as_invalid_ones() {
        // The case this exists for: almost everything invalid, a couple of
        // coincidental "valid" readings that are really garbage too.
        assert!(!gpu_stats_are_trustworthy(2, 1022));
        // Exactly balanced: valid is not outnumbered, so it counts.
        assert!(gpu_stats_are_trustworthy(5, 5));
        // Comfortably more valid than invalid.
        assert!(gpu_stats_are_trustworthy(1024, 0));
        // No valid samples at all is never trustworthy, however few invalid
        // ones there were (including zero of either).
        assert!(!gpu_stats_are_trustworthy(0, 0));
        assert!(!gpu_stats_are_trustworthy(0, 3));
    }

    #[test]
    fn gpu_timing_mode_parses_the_three_values_case_insensitively() {
        assert_eq!(parse_gpu_timing_mode("off"), Some(GpuTimingMode::Off));
        assert_eq!(parse_gpu_timing_mode("Auto"), Some(GpuTimingMode::Auto));
        assert_eq!(parse_gpu_timing_mode("ON"), Some(GpuTimingMode::On));
        for bad in ["", "yes", "auto ", " on"] {
            assert_eq!(parse_gpu_timing_mode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_eye_is_three_numbers() {
        assert_eq!(parse_eye("8,40.5,-3"), Some([8.0, 40.5, -3.0]));
        for bad in ["", "1,2", "1,2,3,4", "a,b,c"] {
            assert_eq!(parse_eye(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_size_is_width_x_height() {
        assert_eq!(parse_size("2560x1440"), Some((2560, 1440)));
        assert_eq!(parse_size("1280X720"), Some((1280, 720)));
    }

    #[test]
    fn a_malformed_size_is_refused_rather_than_guessed() {
        for bad in [
            "", "1920", "x1080", "1920x", "0x1080", "1920x0", "-1x5", "wide",
        ] {
            assert_eq!(parse_size(bad), None, "{bad:?}");
        }
    }
}
