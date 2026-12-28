//! Streams the far terrain around the camera (`docs/PROPOSAL_FAR_VIEW.md`,
//! block F3c): which patches the view wants ([`cubara_world::far::select`]),
//! generating the new ones on worker threads, and swapping them into the
//! renderer's [`cubara_render::FarTerrain`] without leaving holes.
//!
//! The same rule the voxel nodes learned in #262 holds here: nothing is taken
//! away before what replaces it exists. A patch the view no longer wants stays
//! drawn while any patch covering the same ground is still being generated.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};

use cubara_render::aggregate::Materials;
use cubara_render::{
    FarDir, FarFace, FarParams, FarPatch, FarRole, FarSlot, PreparedPatch, Renderer,
};
#[cfg(test)]
use cubara_voxel::ChunkCoord;
use cubara_world::far::{self, FarView, Hole, PatchHeights, PatchKey, WithTrees};
use cubara_world::mesh::NodeTree;
use cubara_world::node::{self, NodeKey};
use cubara_world::{TerrainBlocks, WorldGen};

use crate::frame_work::{Count, Laps, Phase};
use crate::threads::ThreadBudget;

/// How far the far terrain reaches, in blocks: the owner's "262 km first"
/// (2026-09-26, `PROPOSAL_FAR_VIEW.md`).
pub const FAR_VIEW_RADIUS: f64 = 262_144.0;

/// How finely the far terrain is drawn -- the per-PC choice between looks and
/// frame rate the owner asked for (2026-09-26): picked by a benchmark to stay
/// above the monitor's refresh rate, or by the player in the options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FarQuality {
    /// No far terrain: the world ends with the voxels, at 1 km.
    Off,
    Low,
    Medium,
    /// The settings `PROPOSAL_FAR_VIEW.md` §3.2 measured, and the default.
    #[default]
    High,
}

/// What a quality level means, in pixels on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Detail {
    /// Quads no wider than this, by distance alone.
    quad_px: f64,
    /// Split where a patch's 99th-percentile gap to its finer self would
    /// show more than this (`PROPOSAL_FAR_VIEW.md` §3.2).
    error_px: f64,
    /// ...but never into quads narrower than this.
    floor_px: f64,
}

impl FarQuality {
    /// From the best-looking down: the order a benchmark tries them in.
    pub const BEST_FIRST: [FarQuality; 4] = [Self::High, Self::Medium, Self::Low, Self::Off];

    fn detail(self) -> Option<Detail> {
        let (quad_px, error_px, floor_px) = match self {
            Self::Off => return None,
            Self::Low => (32.0, 6.0, 8.0),
            Self::Medium => (16.0, 4.0, 4.0),
            Self::High => (16.0, 2.0, 4.0),
        };
        Some(Detail {
            quad_px,
            error_px,
            floor_px,
        })
    }

    /// One step cheaper, or `Off` already.
    pub fn lower(self) -> Self {
        match self {
            Self::High => Self::Medium,
            Self::Medium => Self::Low,
            Self::Low | Self::Off => Self::Off,
        }
    }

    /// Whether drops jump up where water falls: from Medium on, as the clouds.
    /// Low is for a machine that has nothing to spare.
    pub fn shows_drops(self) -> bool {
        matches!(self, Self::Medium | Self::High)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    /// The quality of that name, in capitals or not (`--far-quality`).
    pub fn parse(name: &str) -> Option<Self> {
        Self::BEST_FIRST
            .into_iter()
            .find(|q| q.name().eq_ignore_ascii_case(name))
    }
}

/// The camera's vertical field of view (`render.rs`'s projection).
const FOV_Y: f64 = std::f64::consts::FRAC_PI_3;

/// **The selection is worked out again once the eye has moved this share of
/// its slack** ([`far::Selection::slack`]: how far the eye can move before
/// any decision of the walk could change), which makes the drawn selection
/// the one the eye itself selects on every frame (#398's plan A). It was a
/// fixed distance -- 32 blocks, then one -- and for up to that long a far
/// mountain stood a level coarser than the eye asks for: with blocks
/// (#422) a level coarser is quads twice as wide, and at the foot of a far
/// mountain a pixel of land turned to sky until the finer patch came (the
/// low flight's holes at t 3.0 s, and at t 11.29 s at a quad scale of 2.7).
/// **Chosen, not derived**: 99%, against rounding in the distances.
const RESELECT_SAFETY: f64 = 0.99;

/// **How much nearer than the eye the prefetch selects, as a share of each
/// distance** (#398's plan B): the far terrain's patches are generated for
/// a view in which everything is this much nearer, so the children a split
/// will want exist before the eye gets there. At 1,024 blocks it is 60
/// blocks ahead (2.5 s of flight); a patch takes 6 to 9 ms to generate,
/// 18 to 20 ms at the 99th percentile while flying (#398 step 1).
/// **Chosen, not derived**: the issue's starting value, which covers that
/// latency many times over.
const PREFETCH_MARGIN: f64 = 1.0 / 16.0;

/// **How far the eye moves before the prefetch is worked out again**, in
/// blocks -- a small part of the margin above at the distances the far
/// terrain starts at, and a walk saved on most frames. Also worked out
/// again when a patch it asked for arrives (its error may split more),
/// and when the voxels' box changes. **Chosen, not derived** (#398's plan).
const PREFETCH_RESELECT_BLOCKS: f64 = 8.0;

/// One coarsest voxel node across, in blocks: how far the voxels' box moves
/// at once (`cubara_world::node::covered_box_3d`), and so how much ground
/// round its edge the far terrain draws again when it moves on.
fn coarsest_node_blocks() -> f64 {
    let (level, _) = *node::DEFAULT_RING_SCHEDULE
        .last()
        .expect("the ring schedule has a coarsest ring");
    (16i64 << level) as f64
}

/// The view the prefetch walks ([`PREFETCH_MARGIN`]): `view` with every
/// distance that much nearer -- so it splits wherever the eye's own view
/// would split a little further on, and reaches a little further out --
/// and its hole one coarsest node smaller on every side: the ground the
/// voxels' box hands back when it moves on, which the far terrain must draw
/// the frame it does (`NodeStreaming::voxel_box` shrinks the hole at once).
///
/// Every patch the eye's own view keeps or splits, this one keeps or
/// splits too: each of its tests to split is the eye's or looser, and its
/// hole is inside the eye's. So what it walks holds every patch a nearby
/// eye selects.
fn ahead_view(view: &FarView) -> FarView {
    let grow = 1.0 + PREFETCH_MARGIN;
    FarView {
        split_ratio: view.split_ratio * grow,
        max_error: view.max_error / grow,
        min_quad: view.min_quad / grow,
        radius: view.radius * grow,
        hole: view
            .hole
            .and_then(|h| h.grown_across(-coarsest_node_blocks())),
        ..*view
    }
}

/// **How large the far terrain's quads are on screen**, as a factor on the
/// pixel sizes a quality names ([`FarQuality::detail`]): its quads, its
/// error bound and its floor are all this many times as wide as the sizes
/// `PROPOSAL_FAR_VIEW.md` §3.2 measured for the smooth surface (at Medium,
/// quads of at most 16 pixels). The one number for it: the window, the
/// benchmarks, the flights and the screenshot all draw at this unless
/// `--far-quad-scale F` says otherwise ([`far_view`]).
///
/// Above 1 because the far terrain is blocks now (issue #422): a block
/// surface costs about nine vertices a quad where the smooth one shared one
/// among four, and the far pass's cost follows the triangles it draws
/// (`docs/PHASE3_ARCHITECTURE.md` §9.8). At 1 the gate is not met at any
/// quality. **Chosen, not derived**: 3 was the smallest size a quiet M3 held
/// 1,000 FPS at Medium with, with room to spare (`BENCHMARKS.md` footnote
/// 96). Culled by tiles (`cubara_render::far::cull_runs`), the far terrain
/// sends fewer triangles -- but the ones tiles leave out are those the GPU
/// threw away early (facing away, off screen), about 1 ns each on the quiet
/// M3, and a finer scale adds ones that face the eye on screen, about 2 ns
/// each. 2.7 is the smallest size whose step in the gate's hill eye's
/// selection (47 patches, from 2.688 to 2.86) is expected to cost no more
/// there than 3 did before tiles, by more than the bench's noise: 146,586
/// triangles, 133,833 of them facing the eye on screen, against 193,641 and
/// 122,962 (`far_census_scale_scan`, `far_census_by_kind`): 3.6 to 4.3%
/// faster than that, by the two costs above. The steps below it -- 50
/// patches from 2.676, 52 from 2.62 -- come out 1.0 to 2.4% faster and 0.7%
/// slower to 1.1% faster, inside the bench's noise; 2.09 measured 1.6 and
/// 4.2% slower. The owner left the size to the engine ("as long as it is
/// good", 2026-11-21); the numbers are in §9.8.
///
/// **2.7 again since #398 closed the far selection's lag.** It was held at
/// 3 for a day (the lead, 2026-11-26): at 2.7 the quiet low flight showed a
/// hole in every run (2 pixels at (542, 388), t 11.29 to 11.36 s), the
/// selection splitting a level-4 patch into level 3 right after the
/// voxels' strip hand-over opened that pixel, and the live frame keeping
/// the parent for the 2 to 5 frames the children took to generate while the
/// finished frame had them at once. The plan now works its selection out
/// again within its slack and generates the patches a little ahead of the
/// eye ([`PREFETCH_MARGIN`]): on the low flight replayed without a GPU it
/// draws the eye's own selection on every frame at 2.7 and at 3
/// (`the_live_selection_is_the_exact_one_on_every_frame`).
pub const FAR_QUAD_SCALE: f64 = 2.7;

/// `--far-quad-scale F`: a factor for [`far_view_scaled`] in place of
/// [`FAR_QUAD_SCALE`], for measuring another size. Only a finite number from
/// 0.5 to 8 -- a typo is refused, not measured as the scale that was asked
/// for.
pub fn parse_quad_scale(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite() && (0.5..=8.0).contains(f))
}

/// The view the far terrain is selected for at `quality`, scaled to a screen
/// `screen_height` pixels tall, leaving `hole` to the voxels: the game's, at
/// [`FAR_QUAD_SCALE`]. `None` when the quality is `Off`.
///
/// Only tests ask this way: the window's plan, the benchmarks, the flights
/// and the screenshot each carry the scale they were started with (the
/// constant, or `--far-quad-scale`) to [`far_view_scaled`].
#[cfg(test)]
pub fn far_view(
    eye: [f64; 3],
    screen_height: u32,
    hole: Option<Hole>,
    quality: FarQuality,
) -> Option<FarView> {
    far_view_scaled(eye, screen_height, hole, quality, FAR_QUAD_SCALE)
}

/// [`far_view`] with every pixel size of the quality -- its quads, its error
/// bound and its floor -- `scale` times as large as the quality names them.
/// The game draws at [`FAR_QUAD_SCALE`]; `--far-quad-scale` and `far_census`
/// ask what the others would cost.
pub fn far_view_scaled(
    eye: [f64; 3],
    screen_height: u32,
    hole: Option<Hole>,
    quality: FarQuality,
    scale: f64,
) -> Option<FarView> {
    let d = quality.detail()?;
    let pixel = FOV_Y / screen_height.max(1) as f64 * scale;
    Some(FarView {
        eye,
        split_ratio: far::split_ratio_for(d.quad_px * scale, screen_height.max(1) as f64, FOV_Y),
        max_error: d.error_px * pixel,
        min_quad: d.floor_px * pixel,
        radius: FAR_VIEW_RADIUS,
        hole,
    })
}

/// A box of chunks (`max` exclusive) as the far terrain's hole, in blocks.
pub fn hole_in_blocks((min, max): ([i32; 3], [i32; 3])) -> Hole {
    let blocks = |c: [i32; 3]| c.map(|v| (v * 16) as f64);
    Hole {
        min: blocks(min),
        max: blocks(max),
    }
}

/// The box the voxel nodes around `eye` draw once loaded, in blocks
/// ([`node::covered_box_3d`] for the game's own schedule). What the hole
/// becomes; the game hands it over as the nodes arrive
/// (`NodeStreaming::voxel_box`).
#[cfg(test)]
pub fn voxel_hole(eye: [f32; 3]) -> Hole {
    hole_in_blocks(node::covered_box_3d(
        ChunkCoord::from_world_pos(eye),
        node::DEFAULT_RING_SCHEDULE,
    ))
}

/// The renderer's form of a patch's faces: the same rectangles, field for
/// field (the render crate does not know the world crate, Rule 3).
pub fn to_far_faces(p: &PatchHeights) -> Vec<FarFace> {
    far_faces_of(&p.faces)
}

/// [`to_far_faces`] of any faces of a patch: its resting ones, or those it
/// stands in with ([`PatchHeights::faces_standing_in`]).
pub fn far_faces_of(faces: &[far::Face]) -> Vec<FarFace> {
    faces
        .iter()
        .map(|f| FarFace {
            dir: match f.dir {
                far::FaceDir::Top => FarDir::Top,
                far::FaceDir::PosX => FarDir::PosX,
                far::FaceDir::NegX => FarDir::NegX,
                far::FaceDir::PosZ => FarDir::PosZ,
                far::FaceDir::NegZ => FarDir::NegZ,
            },
            i0: f.i0,
            j0: f.j0,
            i1: f.i1,
            j1: f.j1,
            top: f.top,
            rise: f.rise,
            border: f.border,
            mix: f.mix,
            open: f.open,
            trees: f.trees,
            water: f.water,
            rock: f.rock,
            surface: f.surface,
            mean: f.mean,
        })
        .collect()
}

/// The renderer's form of a patch, with its `faces` ([`to_far_faces`]).
/// `p`'s upload made ready ([`PreparedPatch::of`]): what a far worker
/// hands over with the heights it generated, so the main thread only writes
/// (#454).
pub fn prepare_patch(p: &PatchHeights) -> PreparedPatch {
    let faces = to_far_faces(p);
    PreparedPatch::of(to_far_patch(p, &faces))
}

pub fn to_far_patch<'a>(p: &PatchHeights, faces: &'a [FarFace]) -> FarPatch<'a> {
    FarPatch {
        // The integer it is: the renderer subtracts its anchor from it
        // exactly (issue #379).
        origin: p.key.origin(),
        quad: p.key.quad() as f32,
        faces,
        skirt: p.skirt_blocks() as f32,
    }
}

/// The renderer's form of a hole. A hole's edges are chunk edges
/// (`hole_in_blocks`), so the `f64`s are integers and the conversion is
/// exact; the renderer wants them integer to subtract its anchor exactly
/// (issue #379).
pub fn to_far_params(hole: Hole, materials: Materials) -> FarParams {
    FarParams {
        hole: Some((hole.min.map(|v| v as i32), hole.max.map(|v| v as i32))),
        materials,
    }
}

/// What the far terrain is made of: each block face's texture averaged, and
/// this world's soil depth, so a far riser shows what a near one would.
pub fn far_materials() -> Materials {
    cubara_render::far::ground_materials(cubara_world::SOIL_DEPTH as f32)
}

/// **The voxels' box, as the far terrain is told it each frame**
/// (`NodeStreaming::voxel_box`): the box the voxel nodes round the eye draw
/// once all of them are loaded, and the part of it they draw now. The two
/// differ for the few frames after the box has moved on -- by a whole
/// coarsest node on its far side, a kilometre ahead -- while the nodes of
/// the strip it gained are searched for, meshed and drawn. The far terrain
/// stands in for that strip ([`standin_keys`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelBox {
    /// The box the voxel nodes draw once loaded: what a finished frame
    /// leaves to them.
    pub wanted: Hole,
    /// The part of `wanted` every node of which is drawn now (inside it).
    pub drawn: Hole,
}

impl VoxelBox {
    /// A box whose nodes are all drawn.
    pub fn settled(hole: Hole) -> Self {
        Self {
            wanted: hole,
            drawn: hole,
        }
    }
}

/// Whether the square of ground from `(x, z)` to `(x + side, z + side)` is
/// inside `hole` across the ground (edges included).
fn within(hole: Hole, [x, z]: [f64; 2], side: f64) -> bool {
    hole.min[0] <= x && x + side <= hole.max[0] && hole.min[2] <= z && z + side <= hole.max[2]
}

/// The patches of the finest far level ([`far::FINEST_LEVEL`]) with ground
/// in `outer` and, when `inner` is given, outside it, across the ground --
/// in key order. An iterator: the stand-in's rule walks it every frame a
/// strip waits ([`standin_possible`]).
fn finest_patches(outer: Hole, inner: Option<Hole>) -> impl Iterator<Item = PatchKey> {
    let level = far::FINEST_LEVEL;
    let size = (far::PATCH_QUADS as i64) << level;
    let span = move |a: usize| {
        (outer.min[a].floor() as i64).div_euclid(size)
            ..=(outer.max[a].ceil() as i64 - 1).div_euclid(size)
    };
    span(2)
        .flat_map(move |z| span(0).map(move |x| (x, z)))
        .filter_map(move |(x, z)| {
            let key = PatchKey::new(level, x as i32, z as i32);
            let [ox, oz] = key.origin().map(|o| o as f64);
            // The patch's ground in `outer` (some: the span is of patches
            // that reach into it), and whether all of that is in `inner`.
            let lo = [ox.max(outer.min[0]), oz.max(outer.min[2])];
            let hi = [
                (ox + size as f64).min(outer.max[0]),
                (oz + size as f64).min(outer.max[2]),
            ];
            let all_inner = inner.is_some_and(|inner| {
                inner.min[0] <= lo[0]
                    && hi[0] <= inner.max[0]
                    && inner.min[2] <= lo[1]
                    && hi[1] <= inner.max[2]
            });
            (!all_inner).then_some(key)
        })
}

/// The patches of the finest far level with ground in `outer` and outside
/// `inner`, in key order.
fn finest_patches_between(outer: Hole, inner: Hole) -> Vec<PatchKey> {
    finest_patches(outer, Some(inner)).collect()
}

/// **Whether the far terrain can stand in for the strip as the voxels will
/// draw it**: the ground the stand-in speaks for lies inside both boxes
/// across the height -- so they differ across the ground only, where that
/// ground is, and every top over the strip is one the strip's nodes will
/// draw. `bound` is the maps' own answer for a patch ([`far::maps_bound`]:
/// the lowest and highest the patch draws, `None` where its regions are not
/// made -- which asks nothing of them, so it is cheap and makes none): not
/// the whole range the generator can make anywhere ([`far::ground_range`]),
/// which a world with kilometre peaks and a deep sea floor never fits in a
/// box. Otherwise (an eye high over its ground or deep under it, the box's
/// floor or ceiling through the hills) a move of the box up or down hands
/// over a slab of ground, and the far terrain stands in for that as it
/// always did: selected and holed at `drawn`.
///
/// The ground is the strip's own patches when the two boxes share a floor
/// and a ceiling; when they do not -- the box moved up or down as well --
/// every patch under `wanted`, since a slab of ground anywhere under it is
/// handed over with no stand-in. A patch whose bound is not known is no:
/// the far terrain stands in at its own quads until its regions are made.
///
/// **Nor while the box opens from nothing** (a first frame, a jump: issue
/// #465, `streaming::opening_far_hole`): the stand-in is for a strip, what
/// a move of the box gains on the side it moved to -- so on each ground
/// axis `drawn` still reaches one of `wanted`'s two sides. A box opening
/// round the camera reaches neither: the ground between the two is the
/// fine rings' as well, which level 3's cells are not, and it is far more
/// than the ring generates ahead ([`standin_ring`]). The far terrain draws
/// it at its own selection -- finer the nearer the eye.
fn standin_possible(voxels: VoxelBox, bound: impl Fn(PatchKey) -> far::Bound) -> bool {
    if !a_strip(voxels) {
        return false;
    }
    let (w, d) = (voxels.wanted, voxels.drawn);
    let inside = |k: PatchKey| {
        bound(k).is_some_and(|(lo, hi)| [w, d].iter().all(|b| b.min[1] < lo && hi <= b.max[1]))
    };
    if w.min[1] == d.min[1] && w.max[1] == d.max[1] {
        finest_patches(w, Some(d)).all(inside)
    } else {
        finest_patches(w, None).all(inside)
    }
}

/// The maps' bound of a patch ([`far::maps_bound`]) for a plan that may have
/// no world (`None`: every bound unknown, so nothing stands in), as the
/// selection and the stand-in both judge ground by it.
fn gen_bound(gen: Option<&WorldGen>) -> impl Fn(PatchKey) -> far::Bound + '_ {
    move |k| gen.and_then(|g| far::maps_bound(g)(k))
}

/// [`gen_bound`] for a test or a GPU scene with no workers: the regions a
/// patch's square lies on are made first, as the far workers do before the
/// plan asks.
#[cfg(test)]
pub(crate) fn made_bound(gen: &WorldGen) -> impl Fn(PatchKey) -> far::Bound + '_ {
    move |k| {
        let [ox, oz] = k.origin();
        let last = k.size() - 1;
        gen.maps().surface_bound(
            [ox as i32, oz as i32],
            [(ox + last) as i32, (oz + last) as i32],
        );
        far::maps_bound(gen)(k)
    }
}

/// Whether what the voxels do not draw yet is a **strip**, what a move of
/// their box gains on the side it moved to: on each ground axis `drawn`
/// still reaches one of `wanted`'s two sides. A box opening from nothing
/// round the camera (a first frame, a jump) reaches neither.
fn a_strip(voxels: VoxelBox) -> bool {
    let (w, d) = (voxels.wanted, voxels.drawn);
    [0, 2]
        .iter()
        .all(|&a| d.min[a] == w.min[a] || d.max[a] == w.max[a])
}

/// **The far terrain's stand-in for the strip** (`docs/PHASE3_ARCHITECTURE.md`
/// §9.11): the patches of the finest far level -- level 3's cells, top for
/// top and wall for wall (§9.8) -- over the ground inside `wanted` and
/// outside `drawn`, while the voxel nodes that will draw it load. `None`
/// when it cannot stand in ([`standin_possible`]); empty when nothing
/// waits. In key order.
///
/// Until it was there the far terrain stood in for the strip as it draws
/// it -- quads of 16 to 32 -- and a sliver of sky between two of its ridges
/// that level 3 covers slid over a pixel: land, sky, land, the owner's
/// flicker (the low flight's t 5.49 s at (211, 358), #443).
pub fn standin_keys(
    voxels: VoxelBox,
    bound: impl Fn(PatchKey) -> far::Bound,
) -> Option<Vec<PatchKey>> {
    if voxels.wanted == voxels.drawn {
        return Some(Vec::new());
    }
    standin_possible(voxels, bound).then(|| finest_patches_between(voxels.wanted, voxels.drawn))
}

/// **What the far terrain draws for the voxels' box `voxels`**, with the
/// patches `generated` says are: the box it is selected and holed at, and
/// the stand-in's patches. Once every patch of the stand-in is generated,
/// the finished frame's far terrain -- holed at the box the voxels want --
/// and level 3 over the strip ([`standin_keys`]); until then the far
/// terrain holed at the box they draw, standing in for the strip itself at
/// its own quads, as it always did. The one rule for it: [`FarPlan::step`]
/// draws by it, and the GPU test of the strip (`strip_standin`) draws what
/// it says.
pub fn far_stand(
    voxels: VoxelBox,
    bound: impl Fn(PatchKey) -> far::Bound,
    generated: impl Fn(PatchKey) -> bool,
) -> (Hole, Vec<PatchKey>) {
    match standin_keys(voxels, bound) {
        Some(keys) if keys.iter().all(|&k| generated(k)) => (voxels.wanted, keys),
        _ => (voxels.drawn, Vec::new()),
    }
}

/// The finest far level's patches round `wanted`, one coarsest voxel node
/// deep: the ground the voxels' box gains when it moves on
/// (`node::covered_box_3d` moves it a node at a time), whichever way --
/// generated before it moves, so the far terrain stands in for the strip
/// the frame it does ([`standin_keys`]).
pub(crate) fn standin_ring(wanted: Hole) -> Vec<PatchKey> {
    wanted
        .grown_across(coarsest_node_blocks())
        .map_or_else(Vec::new, |grown| finest_patches_between(grown, wanted))
}

/// **The faces of `patch` the voxel nodes of the strip will draw**: those of
/// a quad in it -- a top's own, a wall's the higher of the two it stands
/// between ([`FarFace::owner`]), as a voxel mesher gives a riser to the
/// column it is the side of. A wall on the strip's side towards the drawn
/// voxels is the strip's where the strip is the higher, and theirs
/// otherwise; one on its far side the strip's where it is the higher, and
/// the far terrain's beyond. So every face is drawn once: by the stand-in,
/// the voxels or the far terrain, as the finished frame draws it.
///
/// No face crosses a [`far::JOIN_GRID`] line and the boxes' sides are on
/// them, so a face's first quad says where all of it is.
#[cfg(test)]
pub fn standin_faces(patch: &PatchHeights, voxels: VoxelBox) -> Vec<FarFace> {
    let in_strip = in_strip(patch.key, voxels);
    to_far_faces(patch).into_iter().filter(in_strip).collect()
}

/// [`standin_faces`]' upload, cut out of the whole patch's (`resting`, which
/// its worker made ready): on the thread that draws, for every patch of a
/// strip in one frame, so neither its faces nor their order are made again
/// (#589).
fn standin_upload(key: PatchKey, resting: &PreparedPatch, voxels: VoxelBox) -> PreparedPatch {
    resting.only(in_strip(key, voxels))
}

/// Whether a face of the patch `key` is the stand-in's ([`standin_faces`]).
fn in_strip(key: PatchKey, voxels: VoxelBox) -> impl Fn(&FarFace) -> bool {
    let [ox, oz] = key.origin().map(|o| o as f64);
    let quad = key.quad() as f64;
    move |face| {
        let [i, j] = face.owner();
        let at = [ox + i as f64 * quad, oz + j as f64 * quad];
        within(voxels.wanted, at, quad) && !within(voxels.drawn, at, quad)
    }
}

/// How a drawn far patch stands in for something finer that is not drawn
/// yet ([`stands_in`]), and which of its quads do ([`raises`](Self::raises)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StandsIn {
    /// For its own finer patches, which the selection wants and which are
    /// not generated yet (#262's rule keeps it drawn): every quad of it on
    /// the far terrain's own ground. `Some` for a patch with ground in the
    /// voxels' box: of that ground only a strip's quads stand in, and
    /// `drawn` is `wanted` when no strip waits.
    Finer(Option<VoxelBox>),
    /// For the voxels' nodes of the strip their box gained, before the
    /// strip's level-3 stand-in is generated (§9.11): its quads in the
    /// strip of this box.
    Strip(VoxelBox),
}

impl StandsIn {
    /// Whether the quad `(i, j)` of the patch `key` is one that stands in:
    /// drawn on its envelope ([`PatchHeights::faces_standing_in`]).
    ///
    /// **Never a quad inside the sides of the hole the far terrain is drawn
    /// with.** There the renderer leaves a quad to the voxels by the height
    /// of its top (`cubara_render::far::join`: its middle inside the box's
    /// sides, its top between the box's floor and ceiling). A quad whose
    /// ground lies under the floor is the far terrain's to draw, and raised
    /// over the floor it was left to voxels that are not there: one saw
    /// through the ground after a jump, until the box had opened past it.
    pub fn raises(self, key: PatchKey, i: i32, j: i32) -> bool {
        let [ox, oz] = key.origin().map(|o| o as f64);
        let quad = key.quad() as f64;
        let at = [ox + i as f64 * quad, oz + j as f64 * quad];
        // Any of its ground in the box the voxels want, and not the part of
        // it they draw: a quad wider than the strip's edge lines stands in
        // whole.
        let in_strip = |v: VoxelBox| {
            v.wanted != v.drawn && overlaps(v.wanted, at, quad) && !holds_middle(v.drawn, at, quad)
        };
        match self {
            StandsIn::Finer(None) => true,
            StandsIn::Finer(Some(v)) => !holds_middle(v.wanted, at, quad) || in_strip(v),
            StandsIn::Strip(v) => in_strip(v),
        }
    }
}

/// Whether the middle of the square of ground from `(x, z)` to
/// `(x + side, z + side)` is inside `hole`'s sides: whose ground the
/// renderer takes the square for (`cubara_render::far::join`).
fn holds_middle(hole: Hole, [x, z]: [f64; 2], side: f64) -> bool {
    let (x, z) = (x + side / 2.0, z + side / 2.0);
    hole.min[0] < x && x < hole.max[0] && hole.min[2] < z && z < hole.max[2]
}

/// Whether the square of ground from `(x, z)` to `(x + side, z + side)` has
/// ground inside `hole` (edges excluded).
fn overlaps(hole: Hole, [x, z]: [f64; 2], side: f64) -> bool {
    hole.min[0] < x + side && x < hole.max[0] && hole.min[2] < z + side && z < hole.max[2]
}

/// **Whether the drawn far patch `key` stands in for something finer, and
/// how** (issue #478; the one place it is decided). `wanted` is the
/// selection, `hole` the box the far terrain is holed at ([`far_stand`]),
/// `voxels` the voxels' box.
///
/// - A drawn patch the selection does not want, with a patch under it that
///   the selection does want, is drawn in place of finer ones still being
///   generated ([`draw_set`]): [`StandsIn::Finer`]. Any other patch the
///   selection does not want rests: the finer one of a late merge (a
///   wanted patch over it, §9.14), or one about to leave.
/// - While the voxels' box has moved and the far terrain is still holed at
///   the box they draw, the strip's level-3 stand-in is not there
///   ([`far_stand`]) and the far terrain draws the strip with its own
///   quads: [`StandsIn::Strip`] for a patch with ground in it.
/// - **While the box opens from nothing there is no strip** ([`a_strip`]):
///   after a jump nothing has been drawn from this eye that a lower quad
///   could take away, so over the voxels' box the far terrain rests.
///
/// `None` at rest: every drawn patch wanted, the far terrain holed at the
/// box the voxels want.
pub fn stands_in(
    key: PatchKey,
    wanted: &HashSet<PatchKey>,
    hole: Hole,
    voxels: VoxelBox,
) -> Option<StandsIn> {
    let strip_waits = voxels.wanted != voxels.drawn && hole == voxels.drawn && a_strip(voxels);
    let at = key.origin().map(|o| o as f64);
    let size = key.size() as f64;
    let in_box = overlaps(voxels.wanted, at, size);
    if !wanted.contains(&key) {
        // Only for a patch drawn late, so the walk over the selection is
        // not a resting frame's.
        let under =
            |w: &PatchKey| w.level < key.level && ancestors(*w, key.level).last() == Some(key);
        if !wanted.iter().any(under) {
            return None;
        }
        let voxels = if strip_waits {
            voxels
        } else {
            VoxelBox::settled(voxels.wanted)
        };
        return Some(StandsIn::Finer(in_box.then_some(voxels)));
    }
    (strip_waits && in_box && !within(voxels.drawn, at, size)).then_some(StandsIn::Strip(voxels))
}

/// **The voxel level the stand-in draws the strip as**: the coarsest, the
/// level of the nodes a strip gains (`node::covered_box_3d` moves the box a
/// coarsest node on). The finest far level's quads are its cells (§9.8),
/// which is why [`far::FINEST_LEVEL`] is that level by definition.
pub const STANDIN_NODE_LEVEL: u32 = far::FINEST_LEVEL;

/// **The trees the coarsest voxel nodes over patch `key` draw** (#459):
/// [`WorldGen::node_trees`] of each node of [`STANDIN_NODE_LEVEL`] whose
/// ground is the patch's -- the generator's own placement, one tree per
/// chunk column at most, standing on its node's cell. What a node of the
/// level meshes (`cubara_world::mesh::node_trees`) with no morph to read:
/// the level does not morph (`morph::MORPH_LEVELS`), and in a world of woods
/// each is drawn by the same few boxes. Empty for a patch of any other level:
/// no stand-in draws one. In node order, then the generator's.
pub fn patch_trees(gen: &WorldGen, key: PatchKey, blocks: TerrainBlocks) -> Vec<NodeTree> {
    if key.level != far::FINEST_LEVEL {
        return Vec::new();
    }
    let node = (cubara_voxel::Chunk::SIZE as i64) << STANDIN_NODE_LEVEL;
    let [ox, oz] = key.origin().map(|o| o.div_euclid(node));
    let across = key.size() / node;
    let mut out = Vec::new();
    for z in oz..oz + across {
        for x in ox..ox + across {
            let at = NodeKey::new(STANDIN_NODE_LEVEL, [x as i32, 0, z as i32]);
            out.extend(gen.node_trees(at, blocks).into_iter().map(|site| NodeTree {
                site,
                morph: 0,
                rise: 0,
                drop: 0,
                boxes: gen.as_fewer_boxes(STANDIN_NODE_LEVEL),
            }));
        }
    }
    out
}

/// **The trees the stand-in draws for the strip of `voxels`** (#459): of
/// `trees` -- those of its patches ([`patch_trees`]) -- each whose trunk
/// stands in the strip, as the node that draws it will hand it to the
/// renderer (`streaming::tree_placements`: no morph at this level). A
/// tree's node is the one whose ground holds its trunk, and the boxes' sides
/// are on that level's node lines, so its trunk says where its node is --
/// as a face's first quad does ([`standin_faces`]). In the order given.
pub fn standin_trees<'a>(
    voxels: VoxelBox,
    trees: impl IntoIterator<Item = &'a NodeTree>,
) -> Vec<cubara_render::TreePlacement> {
    let trees: Vec<NodeTree> = trees
        .into_iter()
        .filter(|t| {
            let at = [t.site.x as f64, t.site.z as f64];
            within(voxels.wanted, at, 1.0) && !within(voxels.drawn, at, 1.0)
        })
        .copied()
        .collect();
    crate::streaming::tree_placements(&trees)
}

/// The most patches that begin to stand in on one frame
/// ([`FarStreaming::restand`]). **Chosen, not derived**: the frame the
/// voxels' box moves starts 52 at once, some 2 ms of meshing on the M3
/// (§9.28). Measured on the x10 slow flight, one run each: 12 and 24 read
/// one FLICKER frame (1 px), 36 and unbudgeted read none -- 36 is the
/// smallest that does, and it takes that frame down to some 1.4 ms.
const STARTS_PER_FRAME: usize = 36;

/// Whether a patch that stood as `was` and is to stand as `now` **begins**
/// to stand in: a start, which may wait a frame ([`schedule_starts`]). One
/// that stands in already and is to with other quads may not: the box moved,
/// and what the patch raises has to leave the hole in that same frame
/// ([`StandsIn::raises`]).
fn starts(was: Option<StandsIn>, now: Option<StandsIn>) -> bool {
    was.is_none() && now.is_some()
}

/// **Which of the patches that are to start standing in start this frame**:
/// the `budget` nearest the eye (the patch's centre; the key breaks a tie),
/// nearest first. The rest are asked again next frame.
fn schedule_starts(keys: &[PatchKey], eye: [f64; 3], budget: usize) -> Vec<PatchKey> {
    let distance = |k: &PatchKey| {
        let [ox, oz] = k.origin().map(|o| o as f64);
        let half = k.size() as f64 / 2.0;
        (ox + half - eye[0]).powi(2) + (oz + half - eye[2]).powi(2)
    };
    let mut order: Vec<PatchKey> = keys.to_vec();
    order.sort_by(|a, b| distance(a).total_cmp(&distance(b)).then(a.cmp(b)));
    order.truncate(budget);
    order
}

/// How many levels above a patch asked for a drawn patch is looked for, to
/// work its envelope out ahead of the standing in. **Chosen, not derived**:
/// the patch's parent, and the levels a late merge skips.
const ENVELOPE_AHEAD_LEVELS: u32 = 3;

/// Every coarser patch holding `key`, up to `top_level`.
fn ancestors(key: PatchKey, top_level: u32) -> impl Iterator<Item = PatchKey> {
    (key.level + 1..=top_level).map(move |level| {
        let shift = level - key.level;
        PatchKey::new(level, key.x >> shift, key.z >> shift)
    })
}

/// The coarsest level a selection reaches: the roots [`far::select`] starts from.
fn top_level(keys: &[PatchKey]) -> u32 {
    keys.iter().map(|k| k.level).max().unwrap_or(0)
}

/// Which patches to draw: every wanted one that is ready, and -- while any
/// wanted one is still being generated -- whatever is drawn now over the same
/// ground, so the ground never goes missing in between (#262's rule).
fn draw_set(
    wanted: &[PatchKey],
    ready: &impl Fn(PatchKey) -> bool,
    drawn: &HashSet<PatchKey>,
) -> HashSet<PatchKey> {
    let top = top_level(wanted).max(drawn.iter().map(|k| k.level).max().unwrap_or(0));
    let mut out: HashSet<PatchKey> = wanted.iter().copied().filter(|k| ready(*k)).collect();
    let missing: HashSet<PatchKey> = wanted.iter().copied().filter(|k| !ready(*k)).collect();
    if missing.is_empty() {
        return out;
    }
    // A drawn patch covers missing ground if it is a missing patch's ancestor,
    // or has a missing patch among its own ancestors.
    let above_missing: HashSet<PatchKey> =
        missing.iter().flat_map(|&m| ancestors(m, top)).collect();
    for &old in drawn {
        if out.contains(&old) {
            continue;
        }
        if above_missing.contains(&old) || ancestors(old, top).any(|a| missing.contains(&a)) {
            out.insert(old);
        }
    }
    out
}

/// **How far from `eye` the far terrain is drawn without a gap**, in blocks
/// along the ground (issue #491): the distance to the nearest patch the
/// selection `wanted` that nothing in `draw` draws -- not itself, no coarser
/// patch over it, no finer ones under it ([`draw_set`]'s own two cases) --
/// and `radius`, the far terrain's whole reach, when there is none. `0.0`
/// while the ground at the eye itself is missing, or nothing is wanted at
/// all: no far terrain, so nothing drawn beyond the voxels.
///
/// The nearest gap rather than "is everything there": the edge fog ends
/// where this says ([`crate::streaming::drawn_reach`]), and a patch missing
/// at the horizon while the eye flies must not pull it in to the voxels.
fn drawn_to(wanted: &[PatchKey], draw: &HashSet<PatchKey>, eye: [f64; 3], radius: f64) -> f64 {
    if wanted.is_empty() {
        return 0.0;
    }
    let missing: Vec<PatchKey> = wanted
        .iter()
        .copied()
        .filter(|k| !draw.contains(k))
        .collect();
    if missing.is_empty() {
        return radius;
    }
    let top = top_level(wanted).max(draw.iter().map(|k| k.level).max().unwrap_or(0));
    // Every patch with a drawn patch somewhere under it.
    let over_drawn: HashSet<PatchKey> = draw.iter().flat_map(|&d| ancestors(d, top)).collect();
    missing
        .into_iter()
        .filter(|m| !over_drawn.contains(m) && !ancestors(*m, top).any(|a| draw.contains(&a)))
        .map(|m| {
            let [x, z] = m.origin().map(|v| v as f64);
            let side = m.size() as f64;
            let dx = (x - eye[0]).max(eye[0] - (x + side)).max(0.0);
            let dz = (z - eye[2]).max(eye[2] - (z + side)).max(0.0);
            dx.hypot(dz)
        })
        .fold(radius, f64::min)
}

/// What changes on the renderer to go from drawing `drawn` to drawing `draw`:
/// the patches that leave, and the ones that arrive. A patch in both stays
/// where it is -- uploading it again would be work, and dropping it would be a
/// hole.
fn swap(drawn: &HashSet<PatchKey>, draw: &HashSet<PatchKey>) -> (Vec<PatchKey>, Vec<PatchKey>) {
    let mut leave: Vec<PatchKey> = drawn.difference(draw).copied().collect();
    let mut arrive: Vec<PatchKey> = draw.difference(drawn).copied().collect();
    leave.sort();
    arrive.sort();
    (leave, arrive)
}

/// Which generated patches are still of use: what is drawn, what is wanted,
/// and what decides a split -- every ancestor of a wanted patch, since its
/// error is what split it. Drop an ancestor and the next selection no longer
/// knows why its ground was split, merges it back, and then splits it again
/// once the ancestor is regenerated: a selection that never settles (review
/// of #284).
///
/// Every ancestor up to `root_level`, the level the selection walks down
/// from ([`far::root_level_for`]) -- not only up to the coarsest patch
/// wanted. A root split for its roughness alone, too far away to be split
/// by distance, is no wanted patch's level once all of them are split, and
/// was dropped: the plan then asked for it, split it and dropped it again,
/// for ever. Quads of 16 pixels split every root by distance, so it took
/// the wider quads of [`FAR_QUAD_SCALE`] to show it (at the tests' radius;
/// the game's roots are too large to be rough at their distance).
fn to_keep(wanted: &[PatchKey], draw: HashSet<PatchKey>, root_level: u32) -> HashSet<PatchKey> {
    let top = top_level(wanted).max(root_level);
    let mut keep = draw;
    for &k in wanted {
        keep.insert(k);
        keep.extend(ancestors(k, top));
    }
    keep
}

/// How soon a patch asked for is wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Urgency {
    /// The selection at the eye wants it: drawn ground waits for it.
    Now,
    /// The prefetch walked it: wanted a little further on, if at all.
    Ahead,
}

/// One patch to generate, and the generation (of [`FarStreaming`]) it was
/// asked for in -- with the blocks its trees are grown from, when the
/// stand-in draws trees ([`FarStreaming::with_trees`]), and the world's
/// trees for the far terrain itself, if it draws them
/// ([`FarStreaming::with_far_trees`], issue #433 item 1).
type Job = (
    u64,
    WorldGen,
    PatchKey,
    Option<TerrainBlocks>,
    Option<WithTrees>,
);

/// The pool's two queues: a worker takes from `now` while it has anything,
/// so a patch the eye wants never waits behind the prefetch.
#[derive(Default)]
struct Queues {
    now: VecDeque<Job>,
    ahead: VecDeque<Job>,
    /// Patches that are to stand in and need their envelope worked out
    /// ([`far::envelope_of`]): before any patch, a stand-in is late already.
    envelopes: VecDeque<EnvelopeJob>,
    closed: bool,
}

/// One patch's envelope to work out: the generation it was asked for in,
/// the world, the patch.
type EnvelopeJob = (u64, WorldGen, PatchKey);

/// What a worker does next.
enum Work {
    Patch(Box<Job>),
    Envelope(Box<EnvelopeJob>),
}

impl Queues {
    /// Generate `job`'s patch, after everything asked for as urgently.
    fn push(&mut self, job: Job, urgency: Urgency) {
        match urgency {
            Urgency::Now => self.now.push_back(job),
            Urgency::Ahead => self.ahead.push_back(job),
        }
    }

    /// A patch the prefetch asked for is wanted now: to the back of the
    /// urgent queue, if no worker has taken it yet.
    fn promote(&mut self, key: PatchKey) {
        if let Some(at) = self.ahead.iter().position(|j| j.2 == key) {
            let job = self.ahead.remove(at).expect("found it");
            self.now.push_back(job);
        }
    }

    /// Forget the jobs for `keys` no worker has taken yet (#465): the plan
    /// no longer needs them. Returns the keys of the jobs forgotten, in
    /// `keys`' order; a job a worker has taken still arrives.
    fn cancel(&mut self, keys: &[PatchKey]) -> Vec<PatchKey> {
        let unwanted: HashSet<PatchKey> = keys.iter().copied().collect();
        let mut gone = HashSet::new();
        for queue in [&mut self.now, &mut self.ahead] {
            queue.retain(|j| {
                let keep = !unwanted.contains(&j.2);
                if !keep {
                    gone.insert(j.2);
                }
                keep
            });
        }
        keys.iter().copied().filter(|k| gone.contains(k)).collect()
    }

    /// The oldest urgent job, else the oldest prefetch.
    fn take(&mut self) -> Option<Job> {
        self.now.pop_front().or_else(|| self.ahead.pop_front())
    }

    fn clear(&mut self) {
        self.now.clear();
        self.ahead.clear();
        self.envelopes.clear();
    }
}

/// A pool of threads generating patches. Each job carries the generation it
/// was asked for in, so a result from before a reset (a new world) is dropped.
struct Pool {
    queues: Arc<(Mutex<Queues>, Condvar)>,
    done: Receiver<(u64, PatchHeights, PreparedPatch, Vec<NodeTree>)>,
    /// The envelopes worked out ([`Work::Envelope`]): generation, patch,
    /// [`far::envelope_of`].
    enveloped: Receiver<(u64, PatchKey, Vec<i32>)>,
    done_tx: std::sync::mpsc::Sender<(u64, PatchHeights, PreparedPatch, Vec<NodeTree>)>,
    enveloped_tx: std::sync::mpsc::Sender<(u64, PatchKey, Vec<i32>)>,
    _workers: Vec<std::thread::JoinHandle<()>>,
    /// What the mesh workers help with ([`Pool::with_helpers`]).
    help: Arc<HelpState>,
    helpers: Option<(cubara_world::mesh::HelpOffers, cubara_world::mesh::HelpHook)>,
    /// Each patch is generated this many times ([`Pool::new`]).
    slow: u32,
}

impl Pool {
    /// `workers` threads (at least one): the far terrain's share of the
    /// game's one budget of threads ([`crate::threads::ThreadBudget`], issue
    /// #454), never a number of its own. It used to take half the hardware
    /// threads on top of the mesh pool's all-but-one.
    ///
    /// Each patch generated `slow` times (1 in the game; a slow machine's
    /// test sets more).
    fn new(workers: usize, slow: u32) -> Self {
        assert!(workers >= 1, "a far pool with no workers never generates");
        let queues = Arc::new((Mutex::new(Queues::default()), Condvar::new()));
        let (done_tx, done) = std::sync::mpsc::channel();
        let (enveloped_tx, enveloped) = std::sync::mpsc::channel();
        let help = Arc::new(HelpState {
            active: std::sync::atomic::AtomicUsize::new(0),
            max: std::sync::atomic::AtomicUsize::new(0),
            offered: std::sync::atomic::AtomicBool::new(false),
            helped: std::sync::atomic::AtomicUsize::new(0),
            peak: std::sync::atomic::AtomicUsize::new(0),
            calls: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            hold_until: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            released: std::sync::atomic::AtomicBool::new(false),
        });
        let _workers = (0..workers)
            .map(|_| {
                let queues = Arc::clone(&queues);
                let done = done_tx.clone();
                let enveloped = enveloped_tx.clone();
                std::thread::Builder::new()
                    .name("cubara-far".into())
                    .spawn(move || {
                        while let Some(work) = next_job(&queues) {
                            if !run_work(work, slow, &done, &enveloped) {
                                break;
                            }
                        }
                    })
                    .expect("spawn far-terrain worker")
            })
            .collect();
        Self {
            queues,
            done,
            enveloped,
            done_tx,
            enveloped_tx,
            _workers,
            help,
            helpers: None,
            slow,
        }
    }

    /// **Let idle mesh workers take jobs from this pool's queue**, nearest
    /// first like its own worker, and never more than all but one of them at
    /// once: after the near ring stands, five mesh workers would otherwise do
    /// nothing while one far worker has hundreds of patches. A helper looks
    /// for a waiting job of the mesh pool after every patch (a mesh job, or
    /// the offer to make the regions of the eye's list), so neither waits
    /// for more than one patch. In a flight, where near jobs always wait, they never get to.
    fn with_helpers(&mut self, offers: cubara_world::mesh::HelpOffers) {
        let max = offers.workers().saturating_sub(1);
        if max == 0 {
            return;
        }
        self.help.max.store(max, Ordering::Relaxed);
        let (queues, help, slow) = (Arc::clone(&self.queues), Arc::clone(&self.help), self.slow);
        let (done, enveloped) = (self.done_tx.clone(), self.enveloped_tx.clone());
        let hook: cubara_world::mesh::HelpHook = Arc::new(move || {
            help.calls.fetch_add(1, Ordering::Relaxed);
            // A closed pool has nothing more to give, whatever is queued.
            if queues.0.lock().expect("far queues").closed {
                return false;
            }
            let now = help.active.fetch_add(1, Ordering::AcqRel) + 1;
            if now > help.max.load(Ordering::Relaxed) {
                help.active.fetch_sub(1, Ordering::AcqRel);
                return false;
            }
            help.peak.fetch_max(now, Ordering::Relaxed);
            #[cfg(test)]
            help.hold_until_all_are_in();
            let did = match try_job(&queues) {
                Some(work) => {
                    run_work(work, slow, &done, &enveloped);
                    help.helped.fetch_add(1, Ordering::Relaxed);
                    true
                }
                None => {
                    // Offered again by the next ask; one that came in between
                    // is not lost.
                    help.offered.store(false, Ordering::Release);
                    let waits = {
                        let q = queues.0.lock().expect("far queues");
                        !q.envelopes.is_empty() || !q.now.is_empty() || !q.ahead.is_empty()
                    };
                    waits && !help.offered.swap(true, Ordering::AcqRel)
                }
            };
            help.active.fetch_sub(1, Ordering::AcqRel);
            did
        });
        self.helpers = Some((offers, hook));
    }

    /// Wake the helpers, unless a hook is out already.
    fn offer_help(&self) {
        if let Some((offers, hook)) = &self.helpers {
            if !self.help.offered.swap(true, Ordering::AcqRel) {
                offers.offer(hook);
            }
        }
    }

    /// How many worker threads the pool runs: what it was made with.
    #[cfg(test)]
    fn workers(&self) -> usize {
        self._workers.len()
    }

    fn with_queues(&self, change: impl FnOnce(&mut Queues)) {
        let (lock, wake) = &*self.queues;
        change(&mut lock.lock().expect("far queues"));
        wake.notify_all();
    }

    fn ask(&self, job: Job, urgency: Urgency) {
        self.with_queues(|q| q.push(job, urgency));
        self.offer_help();
    }

    fn promote(&self, key: PatchKey) {
        self.with_queues(|q| q.promote(key));
    }

    /// Work out `job`'s patch's envelope, before anything else queued.
    fn ask_envelope(&self, job: EnvelopeJob) {
        self.with_queues(|q| q.envelopes.push_back(job));
        self.offer_help();
    }

    /// [`Queues::cancel`]: the jobs for `keys` not taken yet, forgotten.
    fn cancel(&self, keys: &[PatchKey]) -> Vec<PatchKey> {
        if keys.is_empty() {
            return Vec::new();
        }
        let mut gone = Vec::new();
        self.with_queues(|q| gone = q.cancel(keys));
        gone
    }

    /// Forget everything not taken yet (a reset: a new world).
    fn clear(&self) {
        self.with_queues(Queues::clear);
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // The helpers let go of it: its hook holds the queues and the senders.
        if let Some((offers, hook)) = &self.helpers {
            offers.withdraw(hook);
        }
        self.with_queues(|q| q.closed = true);
    }
}

/// What a patch or envelope job is: generated `slow` times, the result sent.
/// False when the receiver is gone.
fn run_work(
    work: Work,
    slow: u32,
    done: &std::sync::mpsc::Sender<(u64, PatchHeights, PreparedPatch, Vec<NodeTree>)>,
    enveloped: &std::sync::mpsc::Sender<(u64, PatchKey, Vec<i32>)>,
) -> bool {
    let (generation, gen, key, blocks, far_trees) = match work {
        Work::Patch(job) => *job,
        Work::Envelope(job) => {
            let (generation, gen, key) = *job;
            far::prepare(&gen, key);
            // As slow as the patch it belongs to.
            let mut envelope = far::envelope_of(&gen, key);
            for _ in 1..slow {
                envelope = far::envelope_of(&gen, key);
            }
            return enveloped.send((generation, key, envelope)).is_ok();
        }
    };
    // The upload made ready here too: sorting and walking a patch's faces is a
    // worker's job, not the frame's (#454) -- and so are the trees the
    // stand-in draws on it (#459).
    far::prepare(&gen, key);
    let generate = || {
        let trees = blocks.map_or_else(Vec::new, |b| patch_trees(&gen, key, b));
        (far::generate_with(&gen, key, far_trees), trees)
    };
    let (mut patch, mut trees) = generate();
    for _ in 1..slow {
        (patch, trees) = generate();
    }
    let prepared = prepare_patch(&patch);
    done.send((generation, patch, prepared, trees)).is_ok()
}

/// The next job if there is one now: [`next_job`] that does not wait.
fn try_job(queues: &(Mutex<Queues>, Condvar)) -> Option<Work> {
    let mut q = queues.0.lock().expect("far queues");
    if q.closed {
        return None;
    }
    if let Some(job) = q.envelopes.pop_front() {
        return Some(Work::Envelope(Box::new(job)));
    }
    q.take().map(|job| Work::Patch(Box::new(job)))
}

/// How the mesh workers help the far terrain ([`Pool::helper`]).
struct HelpState {
    /// Helpers working a far job now.
    active: std::sync::atomic::AtomicUsize,
    /// The most at once: one mesh worker is always left for a near node.
    max: std::sync::atomic::AtomicUsize,
    /// A hook is out and has not yet found the queue empty: not offered again.
    offered: std::sync::atomic::AtomicBool,
    /// Jobs done by helpers, and the most helpers at once (what a test reads).
    helped: std::sync::atomic::AtomicUsize,
    peak: std::sync::atomic::AtomicUsize,
    /// Times a helper was asked to help (a closed pool must stop them).
    calls: std::sync::atomic::AtomicUsize,
    /// A test holds each helper at its first patch until this many are in.
    #[cfg(test)]
    hold_until: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    released: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl HelpState {
    /// What a test makes the overlap of helpers certain with: waits (at most
    /// 30 s) until `hold_until` helpers are in, once.
    fn hold_until_all_are_in(&self) {
        let want = self.hold_until.load(Ordering::Relaxed);
        if want == 0 || self.released.load(Ordering::Acquire) {
            return;
        }
        let start = std::time::Instant::now();
        while self.active.load(Ordering::Acquire) < want && start.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.released.store(true, Ordering::Release);
    }
}

/// A worker's next job: an envelope to work out, else the oldest urgent
/// patch, else the oldest prefetch,
/// waiting for one; `None` once the pool is closed.
fn next_job(queues: &(Mutex<Queues>, Condvar)) -> Option<Work> {
    let (lock, wake) = queues;
    let mut q = lock.lock().expect("far queues");
    loop {
        if q.closed {
            return None;
        }
        if let Some(job) = q.envelopes.pop_front() {
            return Some(Work::Envelope(Box::new(job)));
        }
        if let Some(job) = q.take() {
            return Some(Work::Patch(Box::new(job)));
        }
        q = wake.wait(q).expect("far queues");
    }
}

/// What one frame changes: patches to generate, slots to free, patches to
/// upload. Empty when nothing changed.
#[derive(Debug, Default, PartialEq)]
struct Step {
    /// What the selection at the eye wants and nobody is generating:
    /// generated before anything else.
    request: Vec<PatchKey>,
    /// What the prefetch walked and nobody is generating: generated when
    /// nothing is wanted now.
    prefetch: Vec<PatchKey>,
    /// Asked for by the prefetch, wanted now ([`Pool::promote`]).
    promote: Vec<PatchKey>,
    /// Asked for, and of no use any more (#465): not wanted, not deciding
    /// a split, not walked by the prefetch, not the ring's or the strip's
    /// -- what a box the voxels opened over has swallowed. Not generated
    /// if no worker has taken it yet ([`Pool::cancel`]).
    cancel: Vec<PatchKey>,
    leave: Vec<PatchKey>,
    arrive: Vec<PatchKey>,
    /// The stand-in for the strip to take away, and the one to draw, cut
    /// for `standin_box` ([`standin_faces`]).
    standin_leave: Vec<PatchKey>,
    standin_arrive: Vec<PatchKey>,
    standin_box: Option<VoxelBox>,
}

/// The far terrain's streaming decisions, with no GPU and no threads
/// (`ARCHITECTURE.md` rule 6: the timing of streaming can only be pinned by a
/// test if the decisions can run in one).
///
/// The plan does not hold what is drawn: [`FarStreaming`]'s `slots` is the one
/// source of truth for that, and is handed to [`step`](Self::step) each time.
///
/// **What is drawn is the selection the eye itself makes, on every frame**
/// (#398): the selection is worked out again before the eye can have moved
/// far enough to change it ([`RESELECT_SAFETY`]), and what it will want is
/// generated before it wants it ([`PREFETCH_MARGIN`]). A patch asked for
/// late still takes its frames to generate, and #262's rule holds while it
/// does ([`draw_set`]) -- the prefetch is what keeps that from happening.
struct FarPlan {
    /// The world's generator, for the maps' bound of each patch's box
    /// ([`far::maps_bound`]); `None` in a plan the tests make, which then
    /// selects with the whole range.
    gen: Option<WorldGen>,
    quality: FarQuality,
    /// [`FAR_VIEW_RADIUS`] in the game; tests use less.
    radius: f64,
    /// The quality's pixel sizes times this ([`far_view_scaled`]):
    /// [`FAR_QUAD_SCALE`] unless `--far-quad-scale` says otherwise.
    quad_scale: f64,
    /// Every patch generated and still of use: the ones drawn, the ones
    /// whose error decides whether their area is split, and the ones the
    /// prefetch walked.
    heights: HashMap<PatchKey, PatchHeights>,
    /// Asked for and not arrived yet, and how urgently.
    in_flight: HashMap<PatchKey, Urgency>,
    /// Where the eye was when the selection was last worked out, and how far
    /// it could move from there before the selection could change
    /// ([`far::Selection::slack`]).
    selected_at: Option<[f64; 3]>,
    slack: f64,
    /// The last selection.
    wanted: HashSet<PatchKey>,
    /// Counts every change of `wanted`: what [`FarStreaming::restand`]
    /// compares to know the selection moved.
    wanted_version: u64,
    /// Where the eye was when the prefetch was last worked out, and every
    /// patch it walked: the ones it keeps and the ones it splits
    /// ([`ahead_view`]).
    ahead_at: Option<[f64; 3]>,
    ahead: HashSet<PatchKey>,
    /// The hole the last selection left to the voxels: the box they want
    /// while the stand-in can stand in for the strip, else the box they
    /// draw ([`FarPlan::step`]).
    hole: Option<Hole>,
    /// The finest level's patches round the voxels' box ([`standin_ring`]),
    /// generated before the box moves on, and the box they were worked out
    /// for.
    ring: HashSet<PatchKey>,
    ring_for: Option<Hole>,
    /// The patches of the strip the voxels' box has now ([`standin_keys`]),
    /// generated or not: kept while it waits.
    strip: Vec<PatchKey>,
    /// What stands in for the strip now: the box it was cut for and its
    /// patches; `None` while nothing does.
    standin: Option<(VoxelBox, Vec<PatchKey>)>,
    /// The screen height the last selection was made for.
    screen_height: u32,
    /// A patch the selection wants arrived since it was last worked out.
    arrived: bool,
    /// A patch the prefetch walked arrived since it was last worked out.
    ahead_arrived: bool,
    /// How far from the eye the last selection's ground is drawn without a
    /// gap ([`drawn_to`]); `0.0` before the first.
    drawn_to: f64,
    /// How many times the selection and the prefetch have been worked out,
    /// for tests of what a frame costs.
    #[cfg(test)]
    selects: u64,
    #[cfg(test)]
    prefetches: u64,
}

/// How far apart two eyes are, in blocks.
fn eye_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

impl FarPlan {
    fn new(quality: FarQuality, radius: f64) -> Self {
        Self {
            gen: None,
            quality,
            radius,
            quad_scale: FAR_QUAD_SCALE,
            heights: HashMap::new(),
            in_flight: HashMap::new(),
            selected_at: None,
            slack: 0.0,
            wanted: HashSet::new(),
            wanted_version: 0,
            ahead_at: None,
            ahead: HashSet::new(),
            hole: None,
            ring: HashSet::new(),
            ring_for: None,
            strip: Vec::new(),
            standin: None,
            screen_height: 0,
            arrived: false,
            ahead_arrived: false,
            drawn_to: 0.0,
            #[cfg(test)]
            selects: 0,
            #[cfg(test)]
            prefetches: 0,
        }
    }

    /// Forget every patch, generated or generating, and start the selection
    /// again (a new world, a new quality).
    fn clear(&mut self) {
        self.heights.clear();
        self.in_flight.clear();
        self.selected_at = None;
        self.wanted.clear();
        self.wanted_version += 1;
        self.ahead_at = None;
        self.ahead.clear();
        self.ring.clear();
        self.ring_for = None;
        self.strip.clear();
        self.standin = None;
        self.arrived = false;
        self.ahead_arrived = false;
        self.drawn_to = 0.0;
    }

    /// A patch finished generating. The selection is worked out again only
    /// if it wants this patch: a patch it does not want changes none of its
    /// decisions (each reads the error of a patch it keeps, and those are
    /// the patches it wants), so nothing else can move it (#398 §6.2's
    /// lever). The prefetch is worked out again for one it walked.
    fn take(&mut self, patch: PatchHeights) {
        let key = patch.key;
        let urgency = self.in_flight.remove(&key);
        self.heights.insert(key, patch);
        self.arrived |= self.wanted.contains(&key);
        // A patch of the ring decides nothing the prefetch walks: it waits
        // for the box to move.
        self.ahead_arrived |= self.ahead.contains(&key)
            || (urgency == Some(Urgency::Ahead) && !self.ring.contains(&key));
    }

    /// Nothing generating, and the selection and the prefetch up to date
    /// with what has arrived.
    fn settled(&self) -> bool {
        self.in_flight.is_empty() && !self.arrived && !self.ahead_arrived
    }

    /// Work the selection out again on the next [`step`](Self::step), however
    /// little the eye has moved.
    fn reselect(&mut self) {
        self.selected_at = None;
    }

    /// The heights of a generated patch still held.
    fn patch(&self, key: PatchKey) -> Option<&PatchHeights> {
        self.heights.get(&key)
    }

    /// The heights of a generated patch still held, to fill in its envelope.
    fn patch_mut(&mut self, key: PatchKey) -> Option<&mut PatchHeights> {
        self.heights.get_mut(&key)
    }

    /// The hole the far terrain is drawn with now ([`step`](Self::step)).
    fn hole(&self) -> Option<Hole> {
        self.hole
    }

    /// Ask at once for every patch of the stand-in for the strip `voxels`
    /// has ([`standin_keys`]) that is not generated: the strip is in sight
    /// now. (The ring has them generated before the box moves; a box that
    /// moves twice before its first strip is drawn can outrun it.)
    fn ask_for_standin(&mut self, voxels: VoxelBox, step: &mut Step) {
        self.strip = standin_keys(voxels, gen_bound(self.gen.as_ref())).unwrap_or_default();
        for &k in &self.strip {
            if self.heights.contains_key(&k) {
                continue;
            }
            match self.in_flight.get(&k) {
                None => step.request.push(k),
                Some(Urgency::Ahead) => step.promote.push(k),
                Some(Urgency::Now) => continue,
            }
            self.in_flight.insert(k, Urgency::Now);
        }
        // In key order, ahead of the selection's own (`select`): the strip
        // is in sight now.
        step.request.sort();
        step.promote.sort();
    }

    /// The patches the pool forgot of those [`Step::cancel`] named: no
    /// longer in flight. (A patch a worker had taken still arrives, and is
    /// in flight until it does.)
    fn cancelled(&mut self, keys: &[PatchKey]) {
        for k in keys {
            self.in_flight.remove(k);
        }
    }

    /// Whether everything the stand-in of patches `keys` draws is drawn by
    /// something else now: by the voxels (`voxels.drawn`) -- or, unless a
    /// strip `waits` for a stand-in of its own, which will replace this one
    /// once it is generated, by a patch of the far terrain's selection that
    /// holds it and is generated.
    fn replaced(&self, keys: &[PatchKey], voxels: VoxelBox, waits: bool) -> bool {
        keys.iter().all(|&k| {
            let [ox, oz] = k.origin();
            let size = k.size();
            let d = voxels.drawn;
            let voxels_draw = d.min[0] <= ox as f64
                && (ox + size) as f64 <= d.max[0]
                && d.min[2] <= oz as f64
                && (oz + size) as f64 <= d.max[2];
            voxels_draw
                || !waits
                    && (k.level..=k.level + 16).any(|level| {
                        let p = PatchKey::containing(level, ox, oz);
                        self.wanted.contains(&p) && self.heights.contains_key(&p)
                    })
        })
    }

    /// Draw `now` as the stand-in from this frame on, if it is not what is
    /// drawn already: the old one leaves and the new one arrives in the
    /// same frame.
    fn show_standin(&mut self, now: Option<(VoxelBox, Vec<PatchKey>)>, step: &mut Step) {
        if now == self.standin {
            return;
        }
        if let Some((_, old)) = self.standin.take() {
            step.standin_leave = old;
        }
        if let Some((voxels, keys)) = &now {
            step.standin_arrive.clone_from(keys);
            step.standin_box = Some(*voxels);
        }
        self.standin = now;
    }

    /// Ask for the ring round `wanted` ([`standin_ring`]) when the box is a
    /// new one, behind what the eye wants.
    fn ring_round(&mut self, wanted: Hole, step: &mut Step) {
        if self.ring_for == Some(wanted) {
            return;
        }
        self.ring_for = Some(wanted);
        self.ring = standin_ring(wanted).into_iter().collect();
        let ask: Vec<PatchKey> = self
            .ring
            .iter()
            .copied()
            .filter(|k| !self.heights.contains_key(k) && !self.in_flight.contains_key(k))
            .collect();
        for &k in &ask {
            self.in_flight.insert(k, Urgency::Ahead);
        }
        step.prefetch.extend(ask);
        // Finest first, then in key order, with the prefetch's (rule 1).
        step.prefetch.sort();
    }

    /// Decide what this frame changes for an eye at `eye`: work the selection
    /// out again if the eye has moved as far as its slack, the hole or the
    /// screen changed, or a patch it wants arrived -- the prefetch likewise,
    /// on its own cadence -- and say what to ask for, free and upload.
    /// `drawn` is what the renderer holds now; it is called only if either
    /// is worked out.
    ///
    /// **While a strip of the voxels' box waits for its nodes** (`voxels`'
    /// two boxes differ) the far terrain is what the finished frame draws --
    /// selected and holed at the box the voxels want -- and the stand-in
    /// draws the strip as level 3 will ([`standin_keys`]), as soon as all of
    /// it is generated; until then the far terrain is selected and holed at
    /// the box they draw, and stands in for the strip itself.
    fn step(
        &mut self,
        eye: [f64; 3],
        screen_height: u32,
        voxels: VoxelBox,
        drawn: impl FnOnce() -> HashSet<PatchKey>,
    ) -> Step {
        let mut step = Step::default();
        let on = self.quality.detail().is_some();
        let (hole, standin) = if on {
            self.ask_for_standin(voxels, &mut step);
            far_stand(voxels, gen_bound(self.gen.as_ref()), |k| {
                self.heights.contains_key(&k)
            })
        } else {
            (voxels.drawn, Vec::new())
        };
        let mut step = self.select(eye, screen_height, hole, voxels.wanted, drawn, step);
        // **The stand-in drawn now stays until what replaces it is drawn**
        // (#454, the owner's rule of 2026-11-29): the next stand-in, or the
        // voxels -- or, once no strip waits any more, the far terrain's own
        // patches. The box can move on again before the next stand-in's
        // patches are generated -- on a slow machine it does, every time --
        // and taking this one down then left its strip to the far terrain:
        // to patches nobody had generated, or to its coarser quads, whose
        // peaks are lower than level 3's (#443). On the low flight with one
        // far worker ten times slow: a band of sky along the skyline across
        // the whole screen at t 10.91 s.
        let waits =
            standin_keys(voxels, gen_bound(self.gen.as_ref())).is_some_and(|keys| !keys.is_empty());
        let now = (!standin.is_empty()).then_some((voxels, standin));
        let now = match (&self.standin, now) {
            (Some(old), None) if !self.replaced(&old.1, voxels, waits) => Some(old.clone()),
            (_, now) => now,
        };
        self.show_standin(now, &mut step);
        // Last, so nothing the eye wants now is asked for behind it.
        if on {
            self.ring_round(voxels.wanted, &mut step);
        }
        step
    }

    /// [`step`](Self::step)'s far terrain: the selection and the prefetch
    /// for the voxels' box `hole`, into `step`. `box_wanted` is the box the
    /// voxels draw once loaded: ground in it is the far terrain's only
    /// until they do ([`ask_order`]).
    fn select(
        &mut self,
        eye: [f64; 3],
        screen_height: u32,
        hole: Hole,
        box_wanted: Hole,
        drawn: impl FnOnce() -> HashSet<PatchKey>,
        mut step: Step,
    ) -> Step {
        // The hole is the voxels' to say (`NodeStreaming::voxel_box`): where
        // it shrinks, patches it used to swallow are wanted at once.
        let hole_moved = self.hole != Some(hole);
        self.hole = Some(hole);
        let screen_moved = self.screen_height != screen_height;
        self.screen_height = screen_height;
        let changed = hole_moved || screen_moved;
        let select_due = changed
            || self.arrived
            || self.selected_at.is_none_or(|at| {
                let moved = eye_distance(at, eye);
                moved > 0.0 && moved >= self.slack * RESELECT_SAFETY
            });
        let prefetch_due = changed
            || self.ahead_arrived
            || self
                .ahead_at
                .is_none_or(|at| eye_distance(at, eye) > PREFETCH_RESELECT_BLOCKS);
        if !(select_due || prefetch_due) {
            return step;
        }
        let drawn = drawn();

        let Some(view) = far_view_scaled(
            eye,
            screen_height,
            Some(hole),
            self.quality,
            self.quad_scale,
        ) else {
            // Off: nothing beyond the voxels.
            self.selected_at = Some(eye);
            self.ahead_at = Some(eye);
            self.wanted.clear();
            self.wanted_version += 1;
            self.ahead.clear();
            self.drawn_to = 0.0;
            step.leave = drawn.into_iter().collect();
            step.leave.sort();
            return step;
        };
        let view = FarView {
            radius: self.radius,
            ..view
        };
        let error_of = |heights: &HashMap<PatchKey, PatchHeights>, k: PatchKey| {
            heights.get(&k).map(|p| p.error)
        };

        // The selection first, so what it wants is asked for urgently.
        let wanted = select_due.then(|| {
            self.selected_at = Some(eye);
            self.arrived = false;
            #[cfg(test)]
            {
                self.selects += 1;
            }
            let walk = far::select_walk_bounded(
                &view,
                |k| error_of(&self.heights, k),
                gen_bound(self.gen.as_ref()),
            );
            self.slack = walk.slack;
            // Ask for what is missing, in [`ask_order`]: ground nothing
            // drawn covers first, then the ground the far terrain keeps --
            // and ground the voxels will draw behind everything else, in
            // the prefetch's queue: drawn there only until they do, and
            // covered meanwhile (#465). What the prefetch asked for and no
            // worker has started moves to the urgent queue, unless the
            // voxels will draw it.
            let mut missing: Vec<PatchKey> = walk
                .patches
                .iter()
                .copied()
                .filter(|k| !self.heights.contains_key(k))
                .collect();
            if !missing.is_empty() {
                let order = ask_order(&drawn, box_wanted, far::root_level_for(view.radius));
                missing.sort_by_cached_key(|&k| (order(k), k));
                for k in missing {
                    let urgency = if order(k) == VOXELS_WILL_DRAW {
                        Urgency::Ahead
                    } else {
                        Urgency::Now
                    };
                    match (self.in_flight.get(&k), urgency) {
                        (None, Urgency::Now) => step.request.push(k),
                        (None, Urgency::Ahead) => step.prefetch.push(k),
                        (Some(Urgency::Ahead), Urgency::Now) => step.promote.push(k),
                        (Some(_), _) => continue,
                    }
                    self.in_flight.insert(k, urgency);
                }
            }
            walk.patches
        });

        if prefetch_due {
            self.ahead_at = Some(eye);
            self.ahead_arrived = false;
            #[cfg(test)]
            {
                self.prefetches += 1;
            }
            let walk = far::select_walk_bounded(
                &ahead_view(&view),
                |k| error_of(&self.heights, k),
                gen_bound(self.gen.as_ref()),
            );
            self.ahead = walk.patches.into_iter().chain(walk.split).collect();
            let mut ask: Vec<PatchKey> = self
                .ahead
                .iter()
                .copied()
                .filter(|k| !self.heights.contains_key(k) && !self.in_flight.contains_key(k))
                .collect();
            // Finest first, then in key order, so the order is a function of
            // the plan's state and not of the set's (rule 1).
            ask.sort();
            for &k in &ask {
                self.in_flight.insert(k, Urgency::Ahead);
            }
            step.prefetch.extend(ask);
            step.prefetch.sort();
        }

        if let Some(wanted) = wanted {
            // Swap the drawn set, never leaving ground uncovered.
            let draw = draw_set(&wanted, &|k| self.heights.contains_key(&k), &drawn);
            (step.leave, step.arrive) = swap(&drawn, &draw);
            self.drawn_to = drawn_to(&wanted, &draw, eye, self.radius);
            let mut keep = to_keep(&wanted, draw, far::root_level_for(view.radius));
            keep.extend(self.ahead.iter().copied());
            keep.extend(self.ring.iter().copied());
            keep.extend(self.strip.iter().copied());
            self.heights.retain(|k, _| keep.contains(k));
            // **What is of no use is not generated either** (#465): asked
            // for, and now neither wanted, nor deciding a split, nor walked
            // by the prefetch, nor the ring's or the strip's -- the rule the
            // heights are held by. After a jump the far terrain draws the
            // voxels' box until their frontier passes, and asks for the
            // ground there (`streaming::opening_far_hole`); what the box
            // has swallowed by the time a worker would take it is of use to
            // nobody, and generating it anyway kept the far worker busy for
            // seconds after the picture was finished.
            let mut cancel: Vec<PatchKey> = self
                .in_flight
                .keys()
                .copied()
                .filter(|k| !keep.contains(k))
                .collect();
            cancel.sort();
            step.cancel = cancel;
            let wanted: HashSet<PatchKey> = wanted.into_iter().collect();
            if wanted != self.wanted {
                self.wanted = wanted;
                self.wanted_version += 1;
            }
        }
        step
    }
}

/// Where the far terrain draws, for [`far_takes_over`]: whether it is on,
/// its hole, and the eye its selection was made at and how far that
/// reaches.
#[derive(Clone, Copy, Debug)]
struct FarReach {
    on: bool,
    hole: Option<Hole>,
    eye: Option<[f64; 3]>,
    radius: f64,
}

/// [`FarStreaming::takes_over`], apart from the far terrain's state:
/// `drawn` says which patches are drawn.
fn far_takes_over(reach: FarReach, drawn: impl Fn(PatchKey) -> bool, node: NodeKey) -> bool {
    if !reach.on {
        return true;
    }
    let origin = node.chunk_origin();
    let side = node.extent_chunks() as i64 * 16;
    let (x, z) = (origin.x as i64 * 16, origin.z as i64 * 16);
    let (lo, hi) = ([x as f64, z as f64], [(x + side) as f64, (z + side) as f64]);
    // Over or under the hole: the far terrain draws nothing there.
    let meets_hole = reach.hole.is_some_and(|h| {
        lo[0] < h.max[0] && h.min[0] < hi[0] && lo[1] < h.max[2] && h.min[2] < hi[1]
    });
    // Beyond its reach: nothing will draw it.
    let beyond_reach = reach.eye.is_some_and(|[ex, _, ez]| {
        let gap = |e: f64, a: usize| (lo[a] - e).max(e - hi[a]).max(0.0);
        gap(ex, 0).hypot(gap(ez, 1)) > reach.radius
    });
    if meets_hole || beyond_reach {
        return true;
    }
    (far::FINEST_LEVEL..=far::root_level_for(reach.radius)).any(|level| {
        let patch = PatchKey::containing(level, x, z);
        let [px, pz] = patch.origin();
        let size = patch.size();
        drawn(patch) && x + side <= px + size && z + side <= pz + size
    })
}

/// [`ask_order`]'s last class: ground the voxels will draw.
const VOXELS_WILL_DRAW: u8 = 2;

/// **The order the selection asks for missing patches in** (#465), as a
/// key to sort by -- the lower first, then the patch's own key (finest
/// first, rule 1):
///
/// - `0`: ground nothing `drawn` covers any of -- a hole until it comes.
///   After a jump that is the old box's ground, which its voxels drew and
///   let go of: the far band's holes after a jump of 1 to 1.5 km.
/// - `1`: ground outside `box_wanted`, the box the voxels draw once loaded:
///   the far terrain's own for as long as the eye stays.
/// - `2` ([`VOXELS_WILL_DRAW`]): ground inside it -- the far terrain's only
///   until the voxels draw it (after a jump, `streaming::opening_far_hole`;
///   or a strip whose stand-in is not generated yet). Asked for behind
///   everything, in the prefetch's queue.
///
/// By key alone the finest came first, and after a jump the finest patches
/// over the box -- ground the voxels were about to draw -- went ahead of
/// the horizon's.
///
/// `top` is the roots' level (`far::root_level_for`): a patch is covered
/// by any drawn patch up to there, and covers in part any drawn one under
/// it, whatever the drawn set's own coarsest level.
fn ask_order(
    drawn: &HashSet<PatchKey>,
    box_wanted: Hole,
    top: u32,
) -> impl Fn(PatchKey) -> u8 + '_ {
    // Every patch some drawn patch lies in: covered in part.
    let over_drawn: HashSet<PatchKey> = drawn.iter().flat_map(|&k| ancestors(k, top)).collect();
    move |k: PatchKey| {
        let covered = drawn.contains(&k)
            || over_drawn.contains(&k)
            || ancestors(k, top).any(|a| drawn.contains(&a));
        let [ox, oz] = k.origin().map(|o| o as f64);
        if !covered {
            0
        } else if !within(box_wanted, [ox, oz], k.size() as f64) {
            1
        } else {
            VOXELS_WILL_DRAW
        }
    }
}

/// The far terrain's streaming state. One per window, beside the voxel
/// [`crate::streaming::NodeStreaming`].
pub struct FarStreaming {
    gen: WorldGen,
    seed: u64,
    generation: u64,
    pool: Pool,
    plan: FarPlan,
    slots: HashMap<PatchKey, FarSlot>,
    /// The stand-in for the strip the voxels' box is loading
    /// ([`standin_keys`]): the same patches as the far terrain's when a key
    /// is both, in slots of their own, cut to the strip.
    standin_slots: HashMap<PatchKey, FarSlot>,
    /// Each patch's upload, made ready by the worker that generated it
    /// ([`prepare_patch`]), for as long as the plan holds the patch: it can
    /// arrive, leave and arrive again, and the main thread only writes.
    uploads: Uploads,
    /// The drawn patches standing in for something finer ([`stands_in`]),
    /// and how: uploaded with the faces they stand in with instead of their
    /// resting ones. Empty at rest.
    standing_in: HashMap<PatchKey, StandsIn>,
    /// What [`restand`](Self::restand) last looked at and found settled: the
    /// selection's version, the hole, the voxels' box and `revision`. The
    /// same again means the same answer, and the walk over the slots is not
    /// made -- at rest it costs nothing.
    restood: Option<(u64, Hole, VoxelBox, u64)>,
    /// Counts what changes which patches are drawn or have their envelope:
    /// arrivals, departures, an envelope that came.
    revision: u64,
    /// How often [`stands_in`] was asked, for the test that a resting
    /// frame asks never.
    #[cfg(test)]
    stands_in_asked: u64,
    /// Patches whose envelope a worker is working out ([`restand`](Self::restand)):
    /// asked for once, when the patch is first to stand in.
    enveloping: HashSet<PatchKey>,
    /// Patches no worker is asked for, so a test can hold a stand-in back
    /// (`strip_standin`): asked for and cancelled again on every frame.
    #[cfg(test)]
    withheld: HashSet<PatchKey>,
    /// The blocks the stand-in's trees grow from ([`with_trees`](Self::with_trees)):
    /// `None`, no trees.
    blocks: Option<TerrainBlocks>,
    /// Each finest patch's trees ([`patch_trees`]), from the worker that
    /// generated it, for as long as the plan holds the patch.
    trees: HashMap<PatchKey, Vec<NodeTree>>,
    materials: Materials,
    /// Said once when the renderer runs out of slots, not every frame.
    warned_full: bool,
    /// The world's trees, drawn on the far terrain (issue #433 item 1), and
    /// whether the renderer has been told how densely they stand.
    far_trees: Option<TerrainBlocks>,
    density_told: bool,
}

/// The far patches' uploads made ready off the main thread (#454), kept
/// beside the plan's heights and dropped with them.
#[derive(Default)]
struct Uploads {
    ready: HashMap<PatchKey, PreparedPatch>,
    /// Patches whose upload had to be made ready on the main thread after
    /// all: none, while every patch comes through the pool.
    made_here: u64,
}

impl Uploads {
    /// What a worker handed over with a patch.
    fn keep(&mut self, key: PatchKey, prepared: PreparedPatch) {
        self.ready.insert(key, prepared);
    }

    /// Drop the uploads of patches the plan no longer holds.
    fn follow(&mut self, plan: &FarPlan) {
        self.ready.retain(|k, _| plan.patch(*k).is_some());
    }

    /// The upload of `key`'s patch `patch`, made ready here if no worker
    /// did.
    fn of(&mut self, key: PatchKey, patch: &PatchHeights) -> &PreparedPatch {
        let made_here = &mut self.made_here;
        self.ready.entry(key).or_insert_with(|| {
            *made_here += 1;
            prepare_patch(patch)
        })
    }

    fn clear(&mut self) {
        self.ready.clear();
    }
}

impl FarStreaming {
    /// The far terrain for the world `world` generates (`World::worldgen`), drawn
    /// at `quality`, its patches generated by `threads.far` workers -- its share
    /// of the game's one budget of threads (issue #454).
    ///
    /// **It is handed the world's generator**, and takes two of the same world from
    /// it ([`WorldGen::fresh`]): what the ground wears and whether there are caves is
    /// said nowhere else. Its maps are the world's own with it, made once and
    /// shared with the world's other readers: a second set makes every region
    /// twice, and the plan's bound of a patch ([`gen_bound`]) sees only what the
    /// workers' patches made. A test of regions that are not made passes a
    /// generator over maps of its own.
    pub fn new(world: &WorldGen, quality: FarQuality, threads: ThreadBudget) -> Self {
        let mut far = Self {
            gen: world.fresh(),
            seed: world.seed(),
            generation: 0,
            pool: Pool::new(threads.far, threads.slow),
            plan: FarPlan::new(quality, FAR_VIEW_RADIUS),
            slots: HashMap::new(),
            standin_slots: HashMap::new(),
            standing_in: HashMap::new(),
            enveloping: HashSet::new(),
            restood: None,
            revision: 0,
            #[cfg(test)]
            stands_in_asked: 0,
            #[cfg(test)]
            withheld: HashSet::new(),
            uploads: Uploads::default(),
            blocks: None,
            trees: HashMap::new(),
            materials: far_materials(),
            warned_full: false,
            far_trees: None,
            density_told: false,
        };
        far.show(world);
        far
    }

    /// **Which world it shows**, a new far terrain's and one's that is handed another:
    /// the generators of its workers and of its plan, and the colours of its ground.
    fn show(&mut self, world: &WorldGen) {
        self.gen = world.fresh();
        self.plan.gen = Some(world.fresh());
        self.materials = crate::lands::far_materials(world, &Default::default());
        self.seed = world.seed();
    }

    /// **Let the mesh pool's idle workers generate patches too** (the
    /// pool's [`help_offers`](cubara_world::mesh::MeshPool::help_offers)):
    /// the one far thread has hundreds of patches to make at the start while
    /// the mesh workers have nothing to mesh once the near ground stands.
    pub fn lend_helpers(&mut self, offers: cubara_world::mesh::HelpOffers) {
        self.pool.with_helpers(offers);
    }

    /// The trees of the patches the renderer was handed and still draws:
    /// what it must hold (`far_trees`'s test of the wiring).
    #[cfg(test)]
    pub fn trees_of_drawn_patches(&self) -> usize {
        self.slots
            .keys()
            .filter_map(|k| self.plan.patch(*k))
            .map(|p| p.trees.len())
            .sum()
    }

    /// Draw `blocks`' trees on the far terrain (issue #433 item 1): every
    /// patch near enough to hold one carries its trees, and the tops show the
    /// ones no longer drawn one by one. Before the first frame.
    pub fn with_far_trees(mut self, blocks: TerrainBlocks) -> Self {
        self.far_trees = Some(blocks);
        self
    }

    /// Draw the far terrain out to `radius` in place of [`FAR_VIEW_RADIUS`]:
    /// for a test that needs patches, not the horizon.
    #[cfg(test)]
    pub fn with_radius(mut self, radius: f64) -> Self {
        self.plan.radius = radius;
        self
    }

    /// Draw with the quality's quads, error bound and floor `scale` times as
    /// wide on screen as it names them, in place of [`FAR_QUAD_SCALE`]
    /// (`--far-quad-scale`). Before the first frame: patches already drawn
    /// are not selected again.
    pub fn with_quad_scale(mut self, scale: f64) -> Self {
        self.plan.quad_scale = scale;
        self
    }

    /// **Grow the stand-in's trees from `blocks`** (#459): with them the
    /// stand-in draws the strip's trees as well as its ground -- every tree
    /// the strip's nodes will draw ([`standin_trees`]) -- so the hand-over to
    /// the nodes changes no pixel; without them (tests of the ground alone)
    /// it draws none. The voxels' own blocks (`NodeStreaming::blocks`).
    /// Before the first frame: patches already generated have no trees.
    pub fn with_trees(mut self, blocks: TerrainBlocks) -> Self {
        self.blocks = Some(blocks);
        self
    }

    /// The seed the far terrain is generated from.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Draw at a different quality from now on: every patch is dropped and
    /// the selection starts again, since a patch's heights do not depend on
    /// it but which patches are wanted does.
    pub fn set_quality(&mut self, quality: FarQuality, renderer: &mut Renderer) {
        if quality != self.plan.quality {
            self.plan.quality = quality;
            self.reset(&self.gen.fresh(), renderer);
        }
    }

    /// A different world -- New World, a load, joining a server: drop every
    /// patch, drawn or generating, and start again from the generator of the new
    /// `world` (as [`new`](Self::new)).
    pub fn reset(&mut self, world: &WorldGen, renderer: &mut Renderer) {
        self.standing_in.clear();
        self.enveloping.clear();
        self.restood = None;
        for (_, slot) in self.slots.drain().chain(self.standin_slots.drain()) {
            renderer.far_remove(slot);
        }
        renderer.set_standin_trees(STANDIN_NODE_LEVEL, standin_model(), Vec::new());
        self.plan.clear();
        self.uploads.clear();
        self.trees.clear();
        self.pool.clear();
        self.generation += 1;
        self.show(world);
    }

    /// Nothing generating, and the selection up to date with what has
    /// arrived (`crate::flight`).
    pub fn settled(&self) -> bool {
        self.plan.settled() && self.enveloping.is_empty()
    }

    /// **Whether the far terrain takes over the ground of `node`**, a voxel
    /// node whose space has left the voxels' box (#465,
    /// `NodeStreaming::hand_over`): a patch it draws holds all of the
    /// node's square, outside its hole -- or it never will draw there,
    /// and nothing is worth waiting for: it is off, the square is in its
    /// hole across the ground (the node is over or under the box), or it
    /// is beyond the far terrain's reach.
    ///
    /// Asked after [`update`](Self::update), so a patch counts in the very
    /// frame it is drawn: the node leaves in that frame, and the ground is
    /// drawn by one of the two in every frame.
    pub fn takes_over(&self, node: NodeKey) -> bool {
        far_takes_over(
            FarReach {
                on: self.plan.quality.detail().is_some(),
                hole: self.plan.hole(),
                eye: self.plan.selected_at,
                radius: self.plan.radius,
            },
            |p| self.slots.contains_key(&p),
            node,
        )
    }

    /// Whether there is a far terrain to draw at all: its quality is not
    /// off. What the voxels' veil asks (`NodeStreaming::voxel_box`, #465):
    /// ground no far terrain draws is not drawn twice.
    pub fn draws(&self) -> bool {
        self.plan.quality.detail().is_some()
    }

    /// **The patches drawn with quads wider than a chunk**, in key order:
    /// what the voxels' veil asks while their box opens
    /// (`streaming::cut_quads`, #465). A quad of a chunk or less has
    /// its lines on every chunk edge, where the box's sides are anyway.
    pub fn coarse_quads(&self) -> Vec<crate::streaming::FarQuads> {
        let mut keys: Vec<PatchKey> = self
            .slots
            .keys()
            .copied()
            .filter(|k| k.quad() > 16)
            .collect();
        keys.sort();
        keys.into_iter()
            .map(|k| crate::streaming::FarQuads {
                min: k.origin().map(|o| (o / 16) as i32),
                size: (k.size() / 16) as i32,
                quad: (k.quad() / 16) as i32,
            })
            .collect()
    }

    /// How far from the eye the far terrain is drawn without a gap, in
    /// blocks ([`drawn_to`], issue #491): [`FAR_VIEW_RADIUS`] once all the
    /// selection wants is drawn or stood in for, no farther than the
    /// voxels' edge while there is none there. What the edge fog follows
    /// (`NodeStreaming::fog_reach`).
    pub fn drawn_to(&self) -> f64 {
        self.plan.drawn_to
    }

    /// Patches held, patches still generating, and patches the renderer
    /// draws: a test waiting for [`settled`](Self::settled) gives up only
    /// when none of these has moved for its whole budget, so a machine
    /// that is merely busy is not taken for one that is stuck (#488).
    #[cfg(test)]
    pub fn progress(&self) -> (usize, usize, usize) {
        (
            self.plan.heights.len(),
            self.plan.in_flight.len(),
            self.slots.len() + self.standin_slots.len(),
        )
    }

    /// Work the selection out again on the next [`update`](Self::update),
    /// however little the eye has moved. The slack already makes it the
    /// eye's own; a finished frame asks anyway, so that what it compares
    /// against does not rest on that.
    pub fn reselect(&mut self) {
        self.plan.reselect();
    }

    /// Never generate `keys` (or generate them again once this is called
    /// with fewer): what holds a stand-in back in a test.
    #[cfg(test)]
    pub fn withhold(&mut self, keys: impl IntoIterator<Item = PatchKey>) {
        self.withheld = keys.into_iter().collect();
    }

    /// How many times [`stands_in`] was asked, in all.
    #[cfg(test)]
    pub fn stands_in_asked(&self) -> u64 {
        self.stands_in_asked
    }

    /// How many patches held have their envelope worked out: none at rest.
    #[cfg(test)]
    pub fn envelopes_held(&self) -> usize {
        self.plan
            .heights
            .values()
            .filter(|p| p.has_envelope())
            .count()
    }

    /// How many drawn patches stand in on their envelope now
    /// ([`stands_in`]).
    #[cfg(test)]
    pub fn standing_in(&self) -> usize {
        self.standing_in.len()
    }

    /// Bring the far terrain in line with the camera at `eye` and the
    /// voxels' box: take in what has been generated, work the selection out
    /// again if the eye has moved or new patches arrived, ask for what is
    /// missing -- and, a little ahead, for what will be -- and stand in for
    /// a strip of the box still loading ([`FarPlan::step`]).
    pub fn update(&mut self, renderer: &mut Renderer, eye: [f32; 3], voxels: VoxelBox) {
        self.update_lapped(renderer, eye, voxels, &mut ());
    }

    /// [`update`](Self::update), telling `laps` where its work went as it
    /// goes (issue #454): the patches taken, the plan, the asks, the uploads
    /// -- and how many of each. No clock in here: the caller's `laps` reads
    /// one or not, and the game's does not.
    pub fn update_lapped(
        &mut self,
        renderer: &mut Renderer,
        eye: [f32; 3],
        voxels: VoxelBox,
        laps: &mut impl Laps,
    ) {
        while let Ok((generation, patch, prepared, trees)) = self.pool.done.try_recv() {
            if generation != self.generation {
                continue;
            }
            laps.count(Count::FarArrivals, 1);
            self.uploads.keep(patch.key, prepared);
            if !trees.is_empty() {
                self.trees.insert(patch.key, trees);
            }
            self.plan.take(patch);
        }
        while let Ok((generation, key, envelope)) = self.pool.enveloped.try_recv() {
            if generation != self.generation {
                continue;
            }
            self.enveloping.remove(&key);
            self.revision += 1;
            // A patch that left meanwhile has no use for it.
            if let Some(patch) = self.plan.patch_mut(key) {
                patch.envelope = envelope;
            }
        }
        laps.lap(Phase::FarArrivals);
        if !self.density_told {
            let of = |blocks| cubara_world::far_trees::density_in(&self.gen, blocks);
            let density = self.far_trees.map(of);
            renderer.set_far_tree_density(&density.unwrap_or_default());
            self.density_told = true;
        }
        let trees = self.far_trees.and_then(|blocks| {
            let h = renderer.size().1;
            let view = far_view_scaled([0.0; 3], h, None, self.plan.quality, self.plan.quad_scale)?;
            crate::far_trees::with_trees(blocks, &view, h)
        });
        let eye64 = eye.map(|v| v as f64);
        let slots = &self.slots;
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut step = self.plan.step(eye64, renderer.size().1, voxels, || {
            slots.keys().copied().collect()
        });
        self.uploads.follow(&self.plan);
        laps.lap(Phase::FarPlan);
        let standin_changed = step.standin_box.is_some() || !step.standin_leave.is_empty();
        // The hole this frame's far terrain is drawn with: the box the
        // voxels want while the stand-in draws the strip, else the box they
        // draw.
        let hole = self.plan.hole().unwrap_or(voxels.drawn);
        renderer.set_far_params(to_far_params(hole, self.materials));
        for key in step.standin_leave {
            if let Some(slot) = self.standin_slots.remove(&key) {
                laps.count(Count::FarFreed, 1);
                renderer.far_remove(slot);
            }
        }
        if let Some(strip) = step.standin_box {
            for key in step.standin_arrive {
                let Some(patch) = self.plan.patch(key) else {
                    continue;
                };
                let cut = standin_upload(key, self.uploads.of(key, patch), strip);
                laps.count(Count::FarInserts, 1);
                laps.count(
                    Count::FarBytes,
                    (cut.faces() * std::mem::size_of::<FarFace>()) as u64,
                );
                match renderer.far_insert_prepared(&cut, FarRole::StandIn) {
                    Some(slot) => {
                        self.standin_slots.insert(key, slot);
                    }
                    None if !self.warned_full => {
                        log::warn!(
                            "far terrain: out of slots or vertices -- a strip of ground \
                             still loading is not drawn"
                        );
                        self.warned_full = true;
                    }
                    None => {}
                }
            }
        }
        if standin_changed {
            // The stand-in's trees change with it, in the same frame.
            let trees = self
                .plan
                .standin
                .as_ref()
                .map_or_else(Vec::new, |(voxels, keys)| {
                    standin_trees(
                        *voxels,
                        keys.iter().filter_map(|k| self.trees.get(k)).flatten(),
                    )
                });
            renderer.set_standin_trees(STANDIN_NODE_LEVEL, standin_model(), trees);
        }
        // Held as long as their patches are, after the stand-in took them.
        let plan = &self.plan;
        self.trees.retain(|k, _| plan.patch(*k).is_some());

        laps.lap(Phase::FarInserts);
        laps.count(
            Count::FarAsks,
            (step.promote.len() + step.request.len() + step.prefetch.len()) as u64,
        );
        #[cfg(test)]
        {
            let mut kept = Vec::new();
            for list in [&mut step.promote, &mut step.request, &mut step.prefetch] {
                let (held, rest): (Vec<_>, Vec<_>) =
                    list.drain(..).partition(|k| self.withheld.contains(k));
                *list = rest;
                kept.extend(held);
            }
            self.plan.cancelled(&kept);
        }
        // What no worker has taken of what is of no use any more is not
        // generated (#465).
        let cancelled = self.pool.cancel(&step.cancel);
        self.plan.cancelled(&cancelled);
        // **A drawn patch finer ones are asked for under is about to stand
        // in** (#478): its envelope is worked out now, ahead of them, so
        // that it is there when the selection stops wanting the patch.
        // Only what is asked for this frame is looked at: nothing at rest.
        for key in step.request.iter().chain(&step.prefetch) {
            for above in ancestors(*key, key.level + ENVELOPE_AHEAD_LEVELS) {
                if self.plan.patch(above).is_some_and(|p| !p.has_envelope())
                    && self.slots.contains_key(&above)
                    && self.enveloping.insert(above)
                {
                    self.pool
                        .ask_envelope((self.generation, self.gen.clone(), above));
                }
            }
        }
        for key in step.promote {
            self.pool.promote(key);
        }
        for key in step.request {
            self.pool.ask(
                (self.generation, self.gen.clone(), key, self.blocks, trees),
                Urgency::Now,
            );
        }
        for key in step.prefetch {
            self.pool.ask(
                (self.generation, self.gen.clone(), key, self.blocks, trees),
                Urgency::Ahead,
            );
        }
        laps.lap(Phase::FarAsks);
        self.revision += (step.leave.len() + step.arrive.len()) as u64;
        for key in step.leave {
            self.standing_in.remove(&key);
            if let Some(slot) = self.slots.remove(&key) {
                laps.count(Count::FarFreed, 1);
                renderer.far_remove(slot);
            }
        }
        for key in step.arrive {
            let Some(patch) = self.plan.patch(key) else {
                continue;
            };
            // Made ready by the worker: only the write is left.
            let prepared = self.uploads.of(key, patch);
            laps.count(Count::FarInserts, 1);
            laps.count(
                Count::FarBytes,
                (prepared.faces() * std::mem::size_of::<FarFace>()) as u64,
            );
            match renderer.far_insert_prepared(prepared, FarRole::Terrain) {
                Some(slot) => {
                    if !patch.trees.is_empty() {
                        renderer.far_trees_insert(slot, crate::far_trees::to_far_trees(patch));
                    }
                    self.slots.insert(key, slot);
                }
                None if !self.warned_full => {
                    log::warn!(
                        "far terrain: out of slots or vertices -- some distant ground is not drawn"
                    );
                    self.warned_full = true;
                }
                None => {}
            }
        }
        self.restand(renderer, eye64, voxels, hole, laps);
        laps.lap(Phase::FarInserts);
    }

    /// **Draw every patch that stands in on its envelope, and every one
    /// that no longer does at rest again** (issue #478): each drawn patch
    /// whose [`stands_in`] changed is uploaded again with the faces for it
    /// ([`PatchHeights::faces_standing_in`], or its resting upload) and its
    /// old slot freed, in this frame -- never a frame of neither. At rest
    /// nothing stands in and nothing changed: no upload, and the renderer
    /// draws what it drew.
    fn restand(
        &mut self,
        renderer: &mut Renderer,
        eye: [f64; 3],
        voxels: VoxelBox,
        hole: Hole,
        laps: &mut impl Laps,
    ) {
        // Nothing it reads has changed since it last found everything as it
        // should be: not a patch asked about. (Compared, not flagged: the
        // inputs are named here and nowhere else.)
        let inputs = (self.plan.wanted_version, hole, voxels, self.revision);
        if self.restood == Some(inputs) {
            return;
        }
        let mut unresolved = false;
        let wanted = &self.plan.wanted;
        let standing_in = &self.standing_in;
        #[cfg(test)]
        {
            self.stands_in_asked += self.slots.len() as u64;
        }
        let changed: Vec<(PatchKey, Option<StandsIn>)> = self
            .slots
            .keys()
            .map(|&key| (key, stands_in(key, wanted, hole, voxels)))
            .filter(|(key, now)| standing_in.get(key).copied() != *now)
            .collect();
        // At most [`STARTS_PER_FRAME`] patches begin to stand in on a frame,
        // the nearest the eye first: each is a mesh and an upload on the
        // main thread. Until something finer arrives nothing replaces a
        // patch, so the rest start on the frames after ([`starts`]).
        let starting: Vec<PatchKey> = changed
            .iter()
            .filter(|(key, now)| {
                starts(standing_in.get(key).copied(), *now)
                    && self
                        .plan
                        .patch(*key)
                        .is_some_and(PatchHeights::has_envelope)
            })
            .map(|(key, _)| *key)
            .collect();
        let allowed: HashSet<PatchKey> = schedule_starts(&starting, eye, STARTS_PER_FRAME)
            .into_iter()
            .collect();
        for (key, now) in changed {
            let Some(patch) = self.plan.patch(key) else {
                continue;
            };
            let starts = starts(self.standing_in.get(&key).copied(), now);
            if starts && patch.has_envelope() && !allowed.contains(&key) {
                // Next frame's, and until then not settled.
                unresolved = true;
                continue;
            }
            // A patch is first to stand in: its envelope is worked out by a
            // worker, ahead of everything else, and it stands in on the
            // frame after it arrives. Not at rest: nothing asks.
            if now.is_some() && !patch.has_envelope() {
                if self.enveloping.insert(key) {
                    self.pool
                        .ask_envelope((self.generation, self.gen.clone(), key));
                }
                // Its arrival bumps the revision.
                continue;
            }
            let slot = match now {
                Some(how) => {
                    let faces =
                        far_faces_of(&patch.faces_standing_in(|i, j| how.raises(key, i, j)));
                    laps.count(Count::FarBytes, face_bytes(&faces));
                    renderer.far_insert_as(to_far_patch(patch, &faces), FarRole::Terrain)
                }
                None => renderer.far_insert_prepared(self.uploads.of(key, patch), FarRole::Terrain),
            };
            // Out of slots or vertices: it stays drawn as it was.
            let Some(slot) = slot else {
                unresolved = true;
                continue;
            };
            laps.count(Count::FarInserts, 1);
            if !patch.trees.is_empty() {
                renderer.far_trees_insert(slot, crate::far_trees::to_far_trees(patch));
            }
            if let Some(old) = self.slots.insert(key, slot) {
                laps.count(Count::FarFreed, 1);
                renderer.far_remove(old);
            }
            match now {
                Some(how) => self.standing_in.insert(key, how),
                None => self.standing_in.remove(&key),
            };
        }
        // A patch left as it was for want of room is looked at again.
        self.restood = (!unresolved).then_some(inputs);
    }
}

/// The model the stand-in's trees are drawn with: its level's
/// (`streaming::tree_model_for`).
fn standin_model() -> cubara_render::TreeModel {
    crate::streaming::tree_model_for(STANDIN_NODE_LEVEL)
}

/// What a patch's faces come to, in bytes: what its upload writes
/// (`Renderer::far_insert`), for a measurement's count.
fn face_bytes(faces: &[FarFace]) -> u64 {
    std::mem::size_of_val(faces) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drops jump up under a fall from Medium on.
    #[test]
    fn low_has_no_drops() {
        let shows = FarQuality::BEST_FIRST.map(FarQuality::shows_drops);
        assert_eq!(shows, [true, true, false, false]);
    }

    /// What one strip patch costs the thread that draws before its write, in
    /// parts (#589).
    #[test]
    #[ignore = "a measurement: release build"]
    fn standin_cost_report() {
        use cubara_render::far::{stored_order, PatchCull};
        let maps = cubara_world::map::maps::Maps::with_canyons(4000);
        let plan = maps.canyon_cell(0, -2).expect("canyons");
        let gen = WorldGen::with_maps(1, maps.clone());
        let c = &plan.canyons[0];
        let mid = c.stretch[c.stretch.len() / 2];
        for level in [3, 4] {
            let key = PatchKey::containing(level, mid[0] as i64, mid[1] as i64);
            far::prepare(&gen, key);
            let patch = far::generate(&gen, key);
            let time = |name: &str, f: &mut dyn FnMut() -> usize| {
                let mut least = f64::MAX;
                let mut n = 0;
                for _ in 0..50 {
                    let t = std::time::Instant::now();
                    n = std::hint::black_box(f());
                    least = least.min(t.elapsed().as_secs_f64() * 1e6);
                }
                println!("level {level} {name}: {least:.1} us ({n})");
            };
            let faces = to_far_faces(&patch);
            let stored = stored_order(&faces);
            time("to_far_faces", &mut || to_far_faces(&patch).len());
            time("stored_order", &mut || stored_order(&faces).len());
            time("pack", &mut || {
                stored.iter().map(FarFace::pack).collect::<Vec<_>>().len()
            });
            time("cull", &mut || {
                PatchCull::of(&stored, 8.0).group_counts()[0] as usize
            });
            time("all", &mut || prepare_patch(&patch).faces());
            let resting = prepare_patch(&patch);
            time("cut", &mut || resting.only(|f| f.i0 >= 8).faces());
        }
    }

    /// **No more than [`STARTS_PER_FRAME`] patches start standing in on a
    /// frame**, nearest the eye first, all within `ceil(n / budget)` frames.
    #[test]
    fn at_most_a_budget_of_patches_start_standing_in_on_a_frame_nearest_the_eye_first() {
        let eye = [100.0, 50.0, -40.0];
        let mut left: Vec<PatchKey> = (0..52)
            .map(|n| PatchKey::new(4, (n * 7) % 13 - 6, (n * 5) % 11 - 5))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        left.sort();
        let n = left.len();
        let dist = |k: &PatchKey| {
            let [ox, oz] = k.origin().map(|o| o as f64);
            let h = k.size() as f64 / 2.0;
            (ox + h - eye[0]).powi(2) + (oz + h - eye[2]).powi(2)
        };
        let (mut frames, mut started, mut last) = (0, Vec::new(), 0.0f64);
        while !left.is_empty() {
            let now = schedule_starts(&left, eye, STARTS_PER_FRAME);
            assert!(now.len() <= STARTS_PER_FRAME, "{} on one frame", now.len());
            assert!(!now.is_empty(), "nothing starts and some are left");
            // Nearest first within a frame, and no later one nearer than an
            // earlier frame's farthest.
            for k in &now {
                assert!(dist(k) >= last, "{k:?} started after a farther one");
                last = dist(k);
            }
            left.retain(|k| !now.contains(k));
            started.extend(now);
            frames += 1;
        }
        assert_eq!(started.len(), n, "all of them start");
        assert_eq!(
            frames,
            n.div_ceil(STARTS_PER_FRAME),
            "within ceil(n / budget) frames"
        );
    }

    /// **A patch comes from the far pool with its upload made ready**
    /// (#454): the main thread only writes it. What the worker hands over
    /// is exactly what the upload would have worked out from the heights --
    /// and the heights are the patch as asked for, with the world's trees
    /// when the job carries them (issue #433 item 1).
    #[test]
    fn the_far_pool_hands_over_each_patch_with_its_upload_made_ready() {
        let pool = Pool::new(1, 1);
        let gen = WorldGen::new(7);
        let world = crate::lands::the_games_world().worldgen().fresh();
        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(&crate::game::load_structure_registry(), &registry);
        let far_trees = Some(WithTrees {
            blocks,
            up_to_level: far::FINEST_LEVEL,
        });
        let jobs = [
            (gen.clone(), PatchKey::new(3, 0, 0), None),
            (gen.clone(), PatchKey::new(5, -2, 1), None),
            (world, PatchKey::new(3, 4, -2), far_trees),
        ];
        for (gen, key, far_trees) in jobs.clone() {
            pool.ask((1, gen, key, None, far_trees), Urgency::Now);
        }
        for _ in 0..jobs.len() {
            let (generation, patch, prepared, _) = pool
                .done
                .recv_timeout(std::time::Duration::from_secs(60))
                .expect("a patch from the pool");
            assert_eq!(generation, 1);
            assert!(prepared.faces() > 0, "{:?} has no faces", patch.key);
            assert_eq!(prepared, prepare_patch(&patch), "{:?}", patch.key);
            let (gen, key, far_trees) = jobs
                .iter()
                .find(|(_, key, _)| *key == patch.key)
                .cloned()
                .expect("a patch asked for");
            assert_eq!(patch, far::generate_with(&gen, key, far_trees), "{key:?}");
            assert_eq!(
                patch.trees.is_empty(),
                far_trees.is_none(),
                "{key:?}: the far terrain's trees asked for, and only those"
            );
        }
        // With the blocks to grow them from, a finest patch comes with its
        // trees (#459): the ones `patch_trees` grows, worked out there too.
        let key = PatchKey::new(far::FINEST_LEVEL, 4, -1);
        pool.ask((1, gen.clone(), key, Some(blocks), None), Urgency::Now);
        let (_, patch, _, trees) = pool
            .done
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("a patch from the pool");
        assert_eq!(patch.key, key);
        assert!(
            !trees.is_empty(),
            "a finest patch with no trees tells nothing"
        );
        assert_eq!(trees, patch_trees(&gen, key, blocks));
    }

    /// **Idle mesh workers generate far patches** (part A of the cold start):
    /// with a far pool of one thread and a mesh pool beside it, the patches
    /// asked for are made by the helpers too (never more than all but one
    /// of the mesh workers at once), each exactly once, and what they hand
    /// over is what the far worker would have.
    #[test]
    fn idle_mesh_workers_generate_far_patches() {
        for mesh_workers in [2usize, 4] {
            let mesh = cubara_world::mesh::MeshPool::new(mesh_workers, 1);
            let mut pool = Pool::new(1, 1);
            pool.with_helpers(mesh.help_offers());
            // The overlap is made certain, not hoped for: each helper waits at
            // its first patch until all that may help (all but one) are in.
            pool.help
                .hold_until
                .store(mesh_workers - 1, Ordering::Relaxed);
            let gen = WorldGen::new(7);
            let keys: Vec<PatchKey> = (0..40).map(|i| PatchKey::new(3, i, 0)).collect();
            for key in &keys {
                pool.ask((1, gen.clone(), *key, None, None), Urgency::Now);
                // Other offers come in between (the regions of the eye's list
                // do, all the time): a helper that other work interrupts goes
                // on with the patches afterwards (seen in the game: helping
                // stopped after eight patches).
                mesh.help_offers()
                    .offer(&(Arc::new(|| false) as cubara_world::mesh::HelpHook));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let mut got = HashSet::new();
            for _ in &keys {
                let (_, patch, _, _) = pool
                    .done
                    .recv_timeout(std::time::Duration::from_secs(120))
                    .expect("a patch from the pool");
                assert!(got.insert(patch.key), "{:?} made twice", patch.key);
            }
            assert_eq!(got.len(), keys.len());
            assert!(pool.done.try_recv().is_err(), "a patch came twice");
            let helped = pool.help.helped.load(Ordering::Relaxed);
            let peak = pool.help.peak.load(Ordering::Relaxed);
            assert!(helped > 0, "{mesh_workers} mesh workers made no patch");
            assert_eq!(
                peak,
                mesh_workers - 1,
                "all but one of {mesh_workers} mesh workers help at once, not more"
            );
        }
    }

    /// **A pool that is dropped with jobs left stops the helpers** and leaves
    /// the bulletin: they do not go on asking a closed queue for work, and the
    /// mesh pool still meshes.
    #[test]
    fn a_dropped_pool_stops_its_helpers_and_the_mesh_pool_goes_on() {
        let mut mesh = cubara_world::mesh::MeshPool::new(3, 1);
        let offers = mesh.help_offers();
        let mut pool = Pool::new(1, 1);
        pool.with_helpers(offers.clone());
        let gen = WorldGen::new(7);
        for i in 0..60 {
            pool.ask(
                (1, gen.clone(), PatchKey::new(3, i, 0), None, None),
                Urgency::Now,
            );
        }
        assert_eq!(offers.hooks_on_bulletin(), 1, "the far hook is offered");
        let help = Arc::clone(&pool.help);
        drop(pool);
        assert_eq!(
            offers.hooks_on_bulletin(),
            0,
            "the dropped pool's hook left"
        );
        // The patches the helpers had begun (a debug build takes a while).
        let start = std::time::Instant::now();
        while help.active.load(Ordering::Relaxed) > 0 {
            assert!(start.elapsed().as_secs() < 120, "a helper never finished");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        let calls = help.calls.load(Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(
            calls,
            help.calls.load(Ordering::Relaxed),
            "the helpers still ask a closed pool"
        );
        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let layer_of: Arc<dyn Fn(&str) -> u32 + Send + Sync> = Arc::new(|_| 0);
        let world = Arc::new(cubara_world::World::new().snapshot());
        mesh.request(
            &world,
            &Arc::new(registry),
            &layer_of,
            cubara_world::node::NodeKey::new(0, [0, 0, 0]),
            blocks,
        );
        let start = std::time::Instant::now();
        while mesh.poll().is_empty() {
            assert!(
                start.elapsed().as_secs() < 30,
                "the mesh pool does not mesh"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The uploads made ready follow the plan: kept while it holds the
    /// patch, so one that leaves and arrives again is written straight
    /// away; dropped with it; and made ready here only for a patch no
    /// worker handed over.
    #[test]
    fn the_uploads_follow_the_plan() {
        let gen = WorldGen::new(7);
        let (held, dropped) = (PatchKey::new(3, 0, 0), PatchKey::new(3, 1, 0));
        let mut plan = FarPlan::new(FarQuality::High, FAR_VIEW_RADIUS);
        let mut uploads = Uploads::default();
        for key in [held, dropped] {
            let patch = far::generate(&gen, key);
            uploads.keep(key, prepare_patch(&patch));
            if key == held {
                plan.take(patch);
            }
        }
        uploads.follow(&plan);
        assert!(uploads.ready.contains_key(&held));
        assert!(!uploads.ready.contains_key(&dropped));
        let patch = plan.patch(held).expect("held").clone();
        assert_eq!(uploads.of(held, &patch), &prepare_patch(&patch));
        assert_eq!(uploads.made_here, 0, "a worker's upload made ready again");
        let other = far::generate(&gen, dropped);
        uploads.of(dropped, &other);
        assert_eq!(uploads.made_here, 1);
    }

    /// **The far terrain's pool runs the budget's workers**, not a number of
    /// its own (issue #454): two machines' budgets, so a pool that sized
    /// itself could not pass by matching the one it runs on.
    #[test]
    fn the_far_pool_takes_its_size_from_the_budget() {
        for cores in [4, 12] {
            let threads = ThreadBudget::for_cores(cores);
            let maps = cubara_world::map::maps::Maps::new(cubara_world::maps_seed(7));
            let world = WorldGen::with_maps(7, maps);
            let far = FarStreaming::new(&world, FarQuality::High, threads);
            assert_eq!(far.pool.workers(), threads.far, "{threads:?}");
        }
    }

    /// **The far terrain is of the land of the world it is handed** (`docs/BIOMES.md`
    /// §7.3), its ground and its woods: in the patches its workers make, in its plan and
    /// in its colours.
    #[test]
    fn the_far_terrain_wears_the_worlds_ground() {
        let worlds = [
            (cubara_world::World::new(), [false, false]),
            (crate::lands::world_of_the_bench(false), [true, false]),
            (crate::lands::the_games_world(), [true, true]),
        ];
        for (world, asked) in worlds {
            let far = FarStreaming::new(
                world.worldgen(),
                FarQuality::High,
                ThreadBudget::for_cores(4),
            );
            let has = |gen: &WorldGen| [gen.surfaces().is_some(), gen.wood().is_some()];
            assert_eq!(has(&far.gen), asked, "its workers'");
            assert_eq!(far.plan.gen.as_ref().map(has), Some(asked), "its plan's");
            let own = far.materials != far_materials();
            assert_eq!(own, asked[0], "its colours");
        }
    }

    /// Each step down is cheaper and never better: a coarser error bound, a
    /// coarser floor, quads no finer -- so stepping down when frames are
    /// missed can only help.
    #[test]
    fn every_step_down_is_cheaper() {
        let mut q = FarQuality::High;
        while q != FarQuality::Off {
            let lower = q.lower();
            let (a, b) = (q.detail().unwrap(), lower.detail());
            if let Some(b) = b {
                assert!(
                    b.error_px > a.error_px || b.floor_px > a.floor_px,
                    "{q:?} -> {lower:?}"
                );
                assert!(
                    b.error_px >= a.error_px && b.floor_px >= a.floor_px && b.quad_px >= a.quad_px
                );
            }
            q = lower;
        }
        assert_eq!(FarQuality::Off.lower(), FarQuality::Off);
        assert_eq!(FarQuality::BEST_FIRST[0], FarQuality::default());
        for q in FarQuality::BEST_FIRST {
            assert_eq!(FarQuality::parse(&q.name().to_lowercase()), Some(q));
        }
        assert_eq!(FarQuality::parse("best"), None);
    }

    /// Found by check-tests-can-fail.sh: skipping every insert survived, since
    /// nothing short of a window reached the swap. Now it is a function.
    #[test]
    fn the_swap_adds_what_is_new_drops_what_is_gone_and_keeps_the_rest() {
        let (a, b, c) = (
            PatchKey::new(3, 0, 0),
            PatchKey::new(3, 1, 0),
            PatchKey::new(3, 2, 0),
        );
        let drawn: HashSet<_> = [a, b].into();
        let draw: HashSet<_> = [b, c].into();
        let (leave, arrive) = swap(&drawn, &draw);
        assert_eq!(leave, vec![a]);
        assert_eq!(arrive, vec![c], "a new patch was not uploaded");
        let (leave, arrive) = swap(&draw, &draw);
        assert!(
            leave.is_empty() && arrive.is_empty(),
            "an unchanged set moved"
        );
        let (_, arrive) = swap(&HashSet::new(), &draw);
        assert_eq!(arrive, vec![b, c], "a fresh start uploaded nothing");
    }

    #[test]
    fn ancestors_climb_one_level_at_a_time() {
        let a: Vec<_> = ancestors(PatchKey::new(2, -5, 9), 5).collect();
        assert_eq!(
            a,
            vec![
                PatchKey::new(3, -3, 4),
                PatchKey::new(4, -2, 2),
                PatchKey::new(5, -1, 1),
            ]
        );
    }

    /// The camera came closer: a coarse patch is split into four children, and
    /// only two are generated yet. The parent must stay drawn until all four
    /// are -- dropping it would leave half its ground missing.
    #[test]
    fn a_coarse_patch_stays_until_every_child_has_arrived() {
        let parent = PatchKey::new(4, 2, 2);
        let kids = parent.children();
        let drawn: HashSet<_> = [parent].into();
        let ready = |k: PatchKey| k == kids[0] || k == kids[1];
        let draw = draw_set(&kids, &ready, &drawn);
        assert!(
            draw.contains(&parent),
            "the parent left before its children arrived"
        );
        assert!(draw.contains(&kids[0]) && draw.contains(&kids[1]));
        assert!(
            !draw.contains(&kids[2]),
            "a patch with no heights was drawn"
        );

        let all = |_: PatchKey| true;
        let draw = draw_set(&kids, &all, &drawn);
        assert!(
            !draw.contains(&parent),
            "the parent stayed after it was replaced"
        );
    }

    /// The camera moved away: four children merge into their parent, which is
    /// not generated yet. The children stay until it is.
    #[test]
    fn fine_patches_stay_until_the_coarse_one_replacing_them_has_arrived() {
        let parent = PatchKey::new(4, 2, 2);
        let drawn: HashSet<_> = parent.children().into_iter().collect();
        let draw = draw_set(&[parent], &|_| false, &drawn);
        assert_eq!(
            draw, drawn,
            "ground went missing while its replacement generated"
        );
        let draw = draw_set(&[parent], &|_| true, &drawn);
        assert_eq!(draw, [parent].into());
    }

    #[test]
    fn a_patch_nothing_replaces_leaves_at_once() {
        let far_away = PatchKey::new(4, 40, 40);
        let wanted = [PatchKey::new(4, 2, 2)];
        let draw = draw_set(&wanted, &|_| false, &[far_away].into());
        assert!(!draw.contains(&far_away));
    }

    /// The hole is the voxel nodes' own box, in blocks -- the far terrain must
    /// neither draw over them nor leave a gap at their edge.
    #[test]
    fn the_hole_is_the_voxel_region_in_blocks() {
        let hole = voxel_hole([8.0, 300.0, 8.0]);
        let (min, max) =
            node::covered_box_3d(ChunkCoord::new(0, 18, 0), node::DEFAULT_RING_SCHEDULE);
        assert_eq!(hole.min, min.map(|c| (c * 16) as f64));
        assert_eq!(hole.max, max.map(|c| (c * 16) as f64));
        assert!(hole.min[0] < -1000.0 && hole.max[0] > 1000.0, "{hole:?}");
    }

    /// The same numbers the far terrain module measured (`far.rs`, §3.2),
    /// every one of them [`FAR_QUAD_SCALE`] times as wide -- and the scale
    /// asked for where one is: the quads, the error bound and the floor all
    /// follow it.
    #[test]
    fn the_view_uses_the_measured_settings() {
        let pixel = FOV_Y / 1080.0;
        for q in FarQuality::BEST_FIRST {
            let Some(game) = far_view([0.0; 3], 1080, None, q) else {
                assert_eq!(q, FarQuality::Off, "only Off draws nothing");
                continue;
            };
            let d = q.detail().unwrap();
            for (v, scale) in [
                (game, FAR_QUAD_SCALE),
                (far_view_scaled([0.0; 3], 1080, None, q, 1.0).unwrap(), 1.0),
                (far_view_scaled([0.0; 3], 1080, None, q, 3.5).unwrap(), 3.5),
            ] {
                assert!((v.max_error / pixel - d.error_px * scale).abs() < 1e-9);
                assert!((v.min_quad / pixel - d.floor_px * scale).abs() < 1e-9);
                let quad_angle = 1.0 / (v.split_ratio * far::PATCH_QUADS as f64);
                assert!((quad_angle / pixel - d.quad_px * scale).abs() < 1e-6);
                assert_eq!(v.radius, FAR_VIEW_RADIUS);
            }
        }
        // High is what `PROPOSAL_FAR_VIEW.md` §3.2 measured.
        let high = FarQuality::High.detail().unwrap();
        assert_eq!(
            (high.quad_px, high.error_px, high.floor_px),
            (16.0, 2.0, 4.0)
        );
    }

    /// What is kept between selections is enough to make the same selection
    /// again -- and keeping less is not, which is what makes this a test.
    ///
    /// The cache also holds everything generated around a second eye far
    /// away, as it would after the player moved: that is what the rule has
    /// to drop, and what it must not drop with it.
    ///
    /// At the quality's own sizes ([`SIM_QUAD_SCALE`]): at the game's wider
    /// quads (3) no ancestor's split reaches this eye's selection, so keeping
    /// less moves nothing and the test would test nothing (its last assert).
    #[test]
    fn keeping_the_ancestors_keeps_the_selection_still() {
        // The walk and `to_keep` see an error and a bound per patch, and
        // nothing else, so this gives them those and no land: the error of
        // a patch above the finest level is too large to be kept for one key
        // in three (what its quads' error would be on rough ground), nought
        // for the rest; the bound is flat. (On the real land at (8, 8) not
        // one of 60 splits is decided by the error alone, so land is a poor
        // place to test this.)
        let error_of = |k: PatchKey| -> f32 {
            let rough = k.level > 0 && (7 * k.x + 13 * k.z + k.level as i32).rem_euclid(3) == 0;
            if rough {
                1.0e6
            } else {
                0.0
            }
        };
        let bound = |_: PatchKey| -> far::Bound { Some((0.0, 100.0)) };
        let view_at = |eye: [f64; 3]| FarView {
            radius: 20_000.0,
            ..far_view_scaled(
                eye,
                720,
                Some(voxel_hole(eye.map(|v| v as f32))),
                FarQuality::High,
                SIM_QUAD_SCALE,
            )
            .unwrap()
        };
        let select_at = |view: &FarView, known: &HashMap<PatchKey, f32>| {
            far::select_walk_bounded(view, |k| known.get(&k).copied(), bound)
        };
        let mut known: HashMap<PatchKey, f32> = HashMap::new();
        let converge = |view: &FarView, known: &mut HashMap<PatchKey, f32>| loop {
            let wanted = select_at(view, known).patches;
            let new: Vec<_> = wanted
                .iter()
                .filter(|k| !known.contains_key(k))
                .copied()
                .collect();
            if new.is_empty() {
                return wanted;
            }
            for k in new {
                known.insert(k, error_of(k));
            }
        };
        // The cache also holds everything made round a second eye far away:
        // what the rule has to drop, and what it must not drop with it.
        converge(&view_at([60_000.0, 300.0, 60_000.0]), &mut known);
        let here = view_at([8.0, 300.0, 8.0]);
        let wanted = converge(&here, &mut known);
        let selection = select_at(&here, &known);
        let by_distance = far::select_walk_bounded(&here, |_| Some(0.0), bound).split;
        let by_error = selection
            .split
            .iter()
            .filter(|k| !by_distance.contains(k))
            .count();
        println!(
            "{} patches wanted, {} split, {by_error} of them by the error alone",
            wanted.len(),
            selection.split.len()
        );
        assert!(by_error > 0, "no split is decided by the error alone");

        let keep = to_keep(
            &wanted,
            wanted.iter().copied().collect(),
            far::root_level_for(here.radius),
        );
        let mut kept = known.clone();
        kept.retain(|k, _| keep.contains(k));
        assert!(
            kept.len() < known.len(),
            "nothing was dropped, so nothing was tested"
        );
        assert_eq!(
            select_at(&here, &kept).patches,
            wanted,
            "the selection moved with only the kept patches"
        );

        let mut bare = known;
        bare.retain(|k, _| wanted.contains(k));
        assert_ne!(
            select_at(&here, &bare).patches,
            wanted,
            "without the ancestors it should have moved"
        );
    }

    /// **A root split for its roughness alone keeps its heights.** Its
    /// children are all that is wanted, so no wanted patch is of its level;
    /// kept only up to the coarsest wanted patch, it was dropped, selected
    /// again unsplit (its error unknown), generated, split and dropped
    /// again: `standing_still_selects_nothing` and six more never settled
    /// at [`FAR_QUAD_SCALE`], where a root can be too far to be split by
    /// distance.
    #[test]
    fn a_root_all_of_whose_ground_is_split_is_kept() {
        let root = PatchKey::new(7, 0, -1);
        let wanted: Vec<PatchKey> = root.children().to_vec();
        let keep = to_keep(&wanted, wanted.iter().copied().collect(), root.level);
        assert!(keep.contains(&root), "the root was dropped: {keep:?}");
        // Two levels down as well: every ancestor on the way up.
        let deeper: Vec<PatchKey> = wanted[0].children().to_vec();
        let keep = to_keep(&deeper, HashSet::new(), root.level);
        assert!(
            keep.contains(&root) && keep.contains(&wanted[0]),
            "{keep:?}"
        );
    }

    /// Fog ends at the far terrain's edge, not past it: past it, the edge of
    /// the world would be as hard as it was before fog existed.
    #[test]
    fn fog_finishes_inside_the_far_terrain() {
        let (_, fog_end) = cubara_render::Lighting::fog_range(FAR_VIEW_RADIUS as f32);
        assert!(fog_end < FAR_VIEW_RADIUS as f32 && fog_end > 0.5 * FAR_VIEW_RADIUS as f32);
    }

    #[test]
    fn the_renderer_and_the_world_agree_on_the_patch_size() {
        assert_eq!(cubara_render::FAR_QUADS, far::PATCH_QUADS);
        // A patch over a canyon has more faces than quads and lines (its walls
        // are cut by layer): the renderer refuses one over its own limit.
        assert_eq!(cubara_render::far::FAR_MAX_FACES, far::PATCH_MAX_FACES);
        // A face travels in three words (`FarFace::pack`): every height the
        // terrain can have, and the tallest step between two of them, must
        // fit their fields, or a mountain is drawn clamped.
        let (lo, hi) = far::surface_bounds();
        assert!(cubara_render::FAR_TOP_RANGE.contains(&(lo.floor() as i32 - 1)));
        assert!(cubara_render::FAR_TOP_RANGE.contains(&(hi.ceil() as i32 + 1)));
        // A wall can be taller than the field: the world's mesh draws it as
        // faces one above the other, none taller than the renderer holds.
        assert_eq!(far::FACE_MAX_RISE, cubara_render::FAR_MAX_RISE);
        // Lush grass, and how much closer its trees stand.
        assert_eq!(cubara_render::far::LUSH, far::LUSH);
        let closer = cubara_render::far::LUSH_TREES;
        assert_eq!(closer, cubara_world::LUSH_TREES as f32);
        // The colours of the woods: a row each green of a kind of tree, and one a land.
        use cubara_world::{far_wood, wood::Whose};
        let kinds = cubara_render::far::KINDS_OF_TREE;
        assert_eq!(kinds, usize::from(far_wood::KINDS));
        let last = Whose::Land(cubara_voxel::MAX_BIOMES as u8 - 1);
        let rows = usize::from(far_wood::row_of(last, 0)) + 1;
        assert_eq!(cubara_render::far::WOODS, rows);
        // And the renderer's face is the world's, field for field. The world's
        // is taken apart whole: a field added to it does not compile here
        // until it is compared.
        let patch = far::generate(&WorldGen::new(7), PatchKey::new(5, -27, 151));
        // The land has no canyon and may have no water or trees: faces that do.
        let mut theirs = patch.faces.clone();
        let odd = [
            (3, true, 0, (0, 0)),
            (0, false, 8, (4, 31)),
            (200, false, 1, (31, 4)),
        ];
        for (face, (trees, water, rock, (surface, mean))) in patch.faces.iter().zip(odd) {
            theirs.push(far::Face {
                trees,
                water,
                rock,
                surface,
                mean,
                ..*face
            });
        }
        let faces = far_faces_of(&theirs);
        assert_eq!(faces.len(), theirs.len());
        for (ours, theirs) in faces.iter().zip(&theirs) {
            let &far::Face {
                dir,
                i0,
                j0,
                i1,
                j1,
                top,
                rise,
                border,
                mix,
                open,
                trees,
                water,
                rock,
                surface,
                mean,
            } = theirs;
            assert_eq!(ours.dir as usize, dir as usize);
            assert_eq!((ours.i0, ours.j0, ours.i1, ours.j1), (i0, j0, i1, j1));
            assert_eq!((ours.top, ours.rise, ours.border), (top, rise, border));
            assert_eq!((ours.mix, ours.open, ours.trees), (mix, open, trees));
            assert_eq!(
                (ours.water, ours.rock, ours.surface, ours.mean),
                (water, rock, surface, mean)
            );
        }
        assert_eq!(to_far_faces(&patch), faces[..patch.faces.len()]);
        assert!(faces.len() <= cubara_render::far::FAR_MAX_FACES);
    }

    // --- The stand-in for the voxels' strip (§9.11) ----------------------

    /// The voxels' box on the low flight's move at t 5.27 s (x crosses 128):
    /// the box it wants, and what of it it draws while the strip loads --
    /// `NodeStreaming`'s own rule.
    fn low_flight_move() -> VoxelBox {
        let box_at = |c: [i32; 3]| {
            node::covered_box_3d(
                ChunkCoord::new(c[0], c[1], c[2]),
                node::DEFAULT_RING_SCHEDULE,
            )
        };
        let want = box_at([8, 6, 2]);
        let drawn = crate::streaming::next_far_hole(box_at([7, 6, 2]), want, |_| false);
        VoxelBox {
            wanted: hole_in_blocks(want),
            drawn: hole_in_blocks(drawn),
        }
    }

    /// The lowest and highest the ground of `voxels`' strip draws, by the
    /// maps' own bound (regions made first): the range a box has to hold for
    /// the stand-in to be possible.
    fn strip_ground(gen: &WorldGen, voxels: VoxelBox) -> (f64, f64) {
        let bound = made_bound(gen);
        finest_patches_between(voxels.wanted, voxels.drawn)
            .into_iter()
            .map(|k| bound(k).expect("made"))
            .fold((f64::MAX, f64::MIN), |(lo, hi), (l, h)| {
                (lo.min(l), hi.max(h))
            })
    }

    /// A strip of eight patches of ground, **found by rule** on the world's
    /// own maps: the nearest lattice square (rings outward from the origin)
    /// of 8 by 8 patches whose east column is the strip, and for which
    /// `wanted_of` -- given the strip's lowest and highest ground and the
    /// bounds of the other 56 patches -- builds the boxes, or says this
    /// square is not the place wanted. The boxes' ground is the maps' own.
    fn strip_place(
        gen: &WorldGen,
        boxes: impl Fn((f64, f64), &[(f64, f64)]) -> Option<(f64, f64, f64, f64)>,
    ) -> VoxelBox {
        let bound = made_bound(gen);
        let side = 8i32;
        for ring in 0i32..6 {
            for cz in -ring..=ring {
                for cx in -ring..=ring {
                    if cx.abs().max(cz.abs()) != ring {
                        continue;
                    }
                    let (px, pz) = (cx * side, cz * side);
                    let mut strip = (f64::MAX, f64::MIN);
                    let mut rest = Vec::new();
                    for z in pz..pz + side {
                        for x in px..px + side {
                            let b = bound(PatchKey::new(far::FINEST_LEVEL, x, z)).expect("made");
                            if x == px + side - 1 {
                                strip = (strip.0.min(b.0), strip.1.max(b.1));
                            } else {
                                rest.push(b);
                            }
                        }
                    }
                    let Some((wlo, whi, dlo, dhi)) = boxes(strip, &rest) else {
                        continue;
                    };
                    let size = 256.0;
                    let (x0, z0) = (f64::from(px) * size, f64::from(pz) * size);
                    let edge = f64::from(side) * size;
                    let hole = |lo: f64, hi: f64, x1: f64| Hole {
                        min: [x0, lo, z0],
                        max: [x1, hi, z0 + edge],
                    };
                    return VoxelBox {
                        wanted: hole(wlo, whi, x0 + edge),
                        drawn: hole(dlo, dhi, x0 + edge - size),
                    };
                }
            }
        }
        panic!("no square of the maps has the ground the test needs: the test tells nothing");
    }

    /// **The strip is judged by its own ground, not by what the generator
    /// can make anywhere**: a strip over low ground with a mountain
    /// elsewhere under the box, both boxes holding the strip's ground and
    /// nothing like the mountain, stands in. Judging every patch under
    /// `wanted` (or the whole [`far::ground_range`]) calls it impossible.
    #[test]
    fn a_strip_over_low_ground_stands_in_with_a_mountain_elsewhere_under_the_box() {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let voxels = strip_place(&gen, |(lo, hi), rest| {
            let taller = rest.iter().any(|b| b.1 > hi + 100.0);
            taller.then_some((lo - 1.0, hi, lo - 1.0, hi))
        });
        let bound = made_bound(&gen);
        let keys = standin_keys(voxels, &bound).expect("the strip's own ground is inside the box");
        assert_eq!(keys, finest_patches_between(voxels.wanted, voxels.drawn));
        assert_eq!(keys.len(), 8);
        let high = finest_patches(voxels.wanted, None)
            .filter_map(&bound)
            .any(|(_, hi)| hi > voxels.wanted.max[1]);
        assert!(high, "ground under the box does not fit it: not vacuous");
    }

    /// **A strip whose own ground sticks out of the box's top has no
    /// stand-in** -- nor one whose ground dips under the floor: the voxels
    /// will not draw that ground's top.
    #[test]
    fn a_strip_whose_ground_sticks_out_of_the_box_has_no_stand_in() {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let voxels = strip_place(&gen, |(lo, hi), _| {
            (hi > lo + 2.0).then_some((lo - 1.0, hi, lo - 1.0, hi))
        });
        let bound = made_bound(&gen);
        assert!(standin_keys(voxels, &bound).is_some(), "fits: not vacuous");
        let with_ceiling = |b: Hole, y: f64| Hole {
            max: [b.max[0], y, b.max[2]],
            ..b
        };
        let with_floor = |b: Hole, y: f64| Hole {
            min: [b.min[0], y, b.min[2]],
            ..b
        };
        let top = voxels.wanted.max[1];
        let floor = voxels.wanted.min[1];
        for (what, cut) in [
            (
                "a ceiling under the strip's highest top",
                VoxelBox {
                    wanted: with_ceiling(voxels.wanted, top - 1.0),
                    drawn: with_ceiling(voxels.drawn, top - 1.0),
                },
            ),
            (
                "a floor at the strip's lowest top",
                VoxelBox {
                    wanted: with_floor(voxels.wanted, floor + 1.0),
                    drawn: with_floor(voxels.drawn, floor + 1.0),
                },
            ),
        ] {
            assert_eq!(standin_keys(cut, &bound), None, "{what}");
        }
    }

    /// **Boxes that differ in height judge all the ground under `wanted`**:
    /// the box also moved up or down, and a slab of ground anywhere under it
    /// is handed over with no stand-in. The strip's own ground is inside
    /// both boxes here; lower ground away from the strip is under the drawn
    /// box's floor. With that ground inside, it stands in.
    #[test]
    fn boxes_that_differ_in_height_judge_the_ground_away_from_the_strip() {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let voxels = strip_place(&gen, |(lo, hi), rest| {
            let lowest = rest.iter().map(|b| b.0).fold(f64::MAX, f64::min);
            (lowest < lo - 20.0).then_some((lowest - 1.0, hi, lo - 1.0, hi))
        });
        let bound = made_bound(&gen);
        let strip_lo = finest_patches_between(voxels.wanted, voxels.drawn)
            .into_iter()
            .map(|k| bound(k).expect("made").0)
            .fold(f64::MAX, f64::min);
        assert!(voxels.drawn.min[1] < strip_lo, "the strip fits both boxes");
        assert_ne!(voxels.wanted.min[1], voxels.drawn.min[1], "heights differ");
        assert_eq!(standin_keys(voxels, &bound), None, "ground in the slab");
        // The same boxes with the drawn floor as low: all ground fits.
        let level = VoxelBox {
            drawn: Hole {
                min: [
                    voxels.drawn.min[0],
                    voxels.wanted.min[1],
                    voxels.drawn.min[2],
                ],
                ..voxels.drawn
            },
            ..voxels
        };
        assert!(standin_keys(level, &bound).is_some_and(|k| k.len() == 8));
    }

    /// **An unknown region is no, and asking makes none**: a world whose
    /// regions are not made answers `None` ([`far::maps_bound`]), the
    /// stand-in is not possible, the far terrain stands in at its own quads
    /// ([`far_stand`] falls back), and the maps hold the regions they held.
    #[test]
    fn a_strip_over_regions_not_made_has_no_stand_in_and_makes_none() {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let voxels = low_flight_move();
        let before = gen.maps().census();
        let bound = far::maps_bound(&gen);
        assert_eq!(standin_keys(voxels, &bound), None);
        assert_eq!(
            far_stand(voxels, &bound, |_| true),
            (voxels.drawn, Vec::new())
        );
        assert_eq!(gen.maps().census(), before, "asking made a region");
        assert!(
            finest_patches_between(voxels.wanted, voxels.drawn)
                .into_iter()
                .all(|k| bound(k).is_none()),
            "the regions were not made: not vacuous"
        );
    }

    /// **The stand-in is the finest far level over the strip and nothing
    /// else**: on the low flight's move, the strip x 1,152 to 1,280 the
    /// length of the box takes the column of nine patches of 256 blocks at
    /// x 1,024 -- none of the box's other edges, none beyond -- and nothing
    /// stands in while nothing waits.
    #[test]
    fn the_stand_in_is_the_finest_patches_over_the_strip() {
        let voxels = low_flight_move();
        let gen = crate::lands::the_games_world().worldgen().fresh();
        assert_eq!(
            (voxels.wanted.max[0], voxels.drawn.max[0]),
            (1280.0, 1152.0),
            "the move's strip"
        );
        let keys = standin_keys(voxels, made_bound(&gen))
            .expect("the boxes differ across the ground only");
        let column: Vec<PatchKey> = (-4..=4).map(|z| PatchKey::new(3, 4, z)).collect();
        assert_eq!(keys, column);
        const _: () = assert!(far::FINEST_LEVEL == 3, "level 3's cells are quads of 8");
        let settled = VoxelBox::settled(voxels.wanted);
        assert_eq!(
            standin_keys(settled, made_bound(&gen)),
            Some(Vec::new()),
            "nothing waits"
        );
    }

    /// **The strip is stood in for only while every top it can hold is inside
    /// both boxes**: a box whose floor or ceiling runs through the ground
    /// (an eye some 900 blocks above it or 770 under it) leaves a slab of
    /// ground under all of it to hand over, and the far terrain stands in
    /// for that as it always did ([`far_stand`] falls back).
    #[test]
    fn a_box_whose_floor_cuts_the_ground_has_no_stand_in() {
        let voxels = low_flight_move();
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let (lo, hi) = strip_ground(&gen, voxels);
        let with_floor = |b: Hole, y: f64| Hole {
            min: [b.min[0], y, b.min[2]],
            ..b
        };
        let with_ceiling = |b: Hole, y: f64| Hole {
            max: [b.max[0], y, b.max[2]],
            ..b
        };
        for (what, cut) in [
            (
                "a floor at the lowest top",
                VoxelBox {
                    wanted: with_floor(voxels.wanted, lo),
                    drawn: with_floor(voxels.drawn, lo),
                },
            ),
            (
                "a ceiling under the highest top",
                VoxelBox {
                    wanted: with_ceiling(voxels.wanted, hi - 1.0),
                    drawn: with_ceiling(voxels.drawn, hi - 1.0),
                },
            ),
            (
                "the drawn box's floor at the lowest top",
                VoxelBox {
                    drawn: with_floor(voxels.drawn, lo),
                    ..voxels
                },
            ),
        ] {
            assert_eq!(standin_keys(cut, made_bound(&gen)), None, "{what}");
            assert_eq!(
                far_stand(cut, made_bound(&gen), |_| true),
                (cut.drawn, Vec::new()),
                "{what}"
            );
        }
        // Just clear of the ground on both sides, it stands in.
        let clear = VoxelBox {
            wanted: with_ceiling(with_floor(voxels.wanted, lo - 1.0), hi),
            drawn: with_ceiling(with_floor(voxels.drawn, lo - 1.0), hi),
        };
        assert!(
            standin_keys(clear, made_bound(&gen)).is_some_and(|k| !k.is_empty()),
            "clear of the ground"
        );
    }

    /// **The far terrain is the finished frame's only with every patch of
    /// the stand-in generated** ([`far_stand`]): holed at the box the voxels
    /// want and the stand-in drawn; with one patch missing, holed at the box
    /// they draw and nothing standing in; with nothing waiting, the box
    /// they want.
    #[test]
    fn the_far_terrain_is_the_finished_frames_once_the_stand_in_is_generated() {
        let voxels = low_flight_move();
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let keys = standin_keys(voxels, made_bound(&gen)).unwrap();
        assert_eq!(
            far_stand(voxels, made_bound(&gen), |_| true),
            (voxels.wanted, keys.clone())
        );
        let missing = keys[4];
        assert_eq!(
            far_stand(voxels, made_bound(&gen), |k| k != missing),
            (voxels.drawn, Vec::new()),
            "one patch of the stand-in still to come"
        );
        let settled = VoxelBox::settled(voxels.wanted);
        assert_eq!(
            far_stand(settled, made_bound(&gen), |_| false),
            (voxels.wanted, Vec::new())
        );
    }

    /// **The ring holds every strip one move of the box can gain**: whichever
    /// way the eye crosses a chunk -- along x, along z, or both in one
    /// frame -- the box moves a coarsest node on, and every patch the
    /// stand-in then needs is in the ring round the box it left, so it was
    /// generated before the move.
    #[test]
    fn the_ring_holds_every_strip_a_move_can_gain() {
        let voxels = low_flight_move();
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let ring: HashSet<PatchKey> = standin_ring(voxels.wanted).into_iter().collect();
        let node = coarsest_node_blocks();
        let mut needed = 0;
        for (dx, dz) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let moved = Hole {
                min: [
                    voxels.wanted.min[0] + dx as f64 * node,
                    voxels.wanted.min[1],
                    voxels.wanted.min[2] + dz as f64 * node,
                ],
                max: [
                    voxels.wanted.max[0] + dx as f64 * node,
                    voxels.wanted.max[1],
                    voxels.wanted.max[2] + dz as f64 * node,
                ],
            };
            let drawn = overlap(voxels.wanted, moved).expect("a move keeps most of the box");
            let strip = standin_keys(
                VoxelBox {
                    wanted: moved,
                    drawn,
                },
                made_bound(&gen),
            )
            .expect("a move across the ground");
            for k in &strip {
                assert!(ring.contains(k), "({dx}, {dz}): {k:?} is not in the ring");
            }
            needed += strip.len();
        }
        assert!(
            needed >= 8 * 9,
            "{needed} patches over the eight moves' strips"
        );
        // The ring is the box's edge, not its ground: none of it wholly
        // inside the box.
        let inside = |k: &PatchKey| {
            let [x, z] = k.origin().map(|o| o as f64);
            let size = k.size() as f64;
            voxels.wanted.min[0] <= x
                && x + size <= voxels.wanted.max[0]
                && voxels.wanted.min[2] <= z
                && z + size <= voxels.wanted.max[2]
        };
        assert!(
            !ring.iter().any(inside),
            "a patch inside the box is in the ring"
        );
    }

    /// **Each face of the strip is the stand-in's exactly when the strip's
    /// nodes will draw it** ([`standin_faces`]): every top of the strip's
    /// quads, once; a wall on the strip's side towards the drawn voxels
    /// only where the strip is the higher (facing them), and one on its far
    /// side only where the strip is the higher (facing out) -- the rest are
    /// the voxels' and the far terrain's. On the patch of the strip the
    /// sliver looked through.
    #[test]
    fn the_stand_in_draws_each_face_the_strips_nodes_will_draw() {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        // The first place (a move of the low flight's box by whole patches
        // of 256 blocks, `dx`, `dz`) where the strip's patch has walls of its
        // own on both its sides, the drawn voxels never standing higher than
        // it everywhere, and the end patch has the walls the stand-in leaves
        // out: otherwise the test would tell nothing.
        let moved = |dx: i32, dz: i32| {
            let box_at = |c: [i32; 3]| {
                node::covered_box_3d(
                    ChunkCoord::new(c[0], c[1], c[2]),
                    node::DEFAULT_RING_SCHEDULE,
                )
            };
            let want = box_at([8 + 16 * dx, 6, 2 + 16 * dz]);
            let drawn = crate::streaming::next_far_hole(
                box_at([7 + 16 * dx, 6, 2 + 16 * dz]),
                want,
                |_| false,
            );
            VoxelBox {
                wanted: hole_in_blocks(want),
                drawn: hole_in_blocks(drawn),
            }
        };
        let mut found = None;
        'places: for ring in 0i32..=3 {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let voxels = moved(dx, dz);
                    let patch = far::generate(&gen, PatchKey::new(3, 4 + dx, -2 + dz));
                    let faces = standin_faces(&patch, voxels);
                    let count =
                        |dir, i0| faces.iter().filter(|f| f.dir == dir && f.i0 == i0).count();
                    let end = far::generate(&gen, PatchKey::new(3, 4 + dx, 4 + dz));
                    if count(FarDir::NegX, 16) > 0
                        && count(FarDir::PosX, 32) > 0
                        && to_far_faces(&patch)
                            .iter()
                            .any(|f| f.dir == FarDir::PosX && f.i0 == 16)
                        && to_far_faces(&end)
                            .iter()
                            .any(|f| f.dir == FarDir::NegZ && f.j0 == 16)
                    {
                        found = Some((voxels, dx, dz, patch));
                        break 'places;
                    }
                }
            }
        }
        let (voxels, dx, dz, patch) = found.expect("no place has the walls the test needs");
        let faces = standin_faces(&patch, voxels);
        // What is uploaded is those faces, cut out of the whole patch.
        assert_eq!(
            standin_upload(patch.key, &prepare_patch(&patch), voxels),
            PreparedPatch::of(to_far_patch(&patch, &faces))
        );
        let tops: u32 = faces
            .iter()
            .filter(|f| f.dir == FarDir::Top)
            .map(|f| (f.i1 - f.i0) as u32 * (f.j1 - f.j0) as u32)
            .sum();
        // The strip is the patch's high half in x (i 16 to 32), all of z.
        assert_eq!(tops, 16 * 32, "the strip's quads, each under one top");
        for f in &faces {
            let [i, _] = f.owner();
            assert!(i >= 16, "{f:?} belongs to a drawn voxel's quad");
            match (f.dir, f.i0) {
                (FarDir::PosX, 16) => panic!("{f:?}: the drawn voxel's riser"),
                (FarDir::NegX, 32) => panic!("{f:?}: the far terrain's wall beyond the box"),
                _ => {}
            }
        }
        // Not vacuous: both of the strip's sides have walls of its own.
        let count = |dir, i0| faces.iter().filter(|f| f.dir == dir && f.i0 == i0).count();
        assert!(
            count(FarDir::NegX, 16) > 0,
            "no wall faces the drawn voxels"
        );
        assert!(count(FarDir::PosX, 32) > 0, "no wall faces out of the box");
        let all = to_far_faces(&patch);
        assert!(
            all.iter().any(|f| f.dir == FarDir::PosX && f.i0 == 16),
            "the drawn voxels never stand higher here: the test tells nothing"
        );
        // The strip's end, where it meets the box's side z = 1,152 halfway
        // across its last patch: nothing beyond it, and the walls on it the
        // strip's only where it is the higher (facing out).
        let end = far::generate(&gen, PatchKey::new(3, 4 + dx, 4 + dz));
        let faces = standin_faces(&end, voxels);
        let tops: u32 = faces
            .iter()
            .filter(|f| f.dir == FarDir::Top)
            .map(|f| (f.i1 - f.i0) as u32 * (f.j1 - f.j0) as u32)
            .sum();
        assert_eq!(tops, 16 * 16, "the end patch's quads in the strip");
        for f in &faces {
            let [i, j] = f.owner();
            assert!(i >= 16 && j < 16, "{f:?} is not the strip's");
            assert!(
                !(f.dir == FarDir::NegZ && f.j0 == 16),
                "{f:?}: the far terrain's wall beyond the box"
            );
        }
        // Not vacuous: the ground beyond the box stands higher somewhere
        // along it, and the patch has the walls the stand-in leaves out.
        assert!(
            to_far_faces(&end)
                .iter()
                .any(|f| f.dir == FarDir::NegZ && f.j0 == 16),
            "nothing beyond the box stands higher: the test tells nothing"
        );
    }

    /// The voxels' box as the eye crosses from chunk `from` to `to`: the box
    /// it wants, and the part of it the box before drew.
    fn box_move(from: [i32; 3], to: [i32; 3]) -> VoxelBox {
        let box_at = |c: [i32; 3]| {
            node::covered_box_3d(
                ChunkCoord::new(c[0], c[1], c[2]),
                node::DEFAULT_RING_SCHEDULE,
            )
        };
        let want = box_at(to);
        let drawn = crate::streaming::next_far_hole(box_at(from), want, |_| false);
        VoxelBox {
            wanted: hole_in_blocks(want),
            drawn: hole_in_blocks(drawn),
        }
    }

    /// **The stand-in draws the trees the strip's nodes will draw** (#459):
    /// on the low flight's first two moves, the trees of its patches
    /// ([`patch_trees`], on the far workers) cut to the strip
    /// ([`standin_trees`]) are exactly the trees every node of the strip
    /// hands the renderer -- `mesh::node_trees` of each coarsest node over
    /// it, as a mesh job builds them, through `streaming::tree_placements`:
    /// the same trunks, heights and morph. Among them the tree on node
    /// (10, 0, -1) that pixel (530, 369) of the gate's low flight shows from
    /// t 11.14 s, and that the stand-in without trees left as nothing for
    /// thirteen frames after the move at t 10.91 s.
    #[test]
    fn the_stand_in_draws_the_trees_the_strips_nodes_will_draw() {
        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry)
            .with_oak(&crate::game::load_structure_registry(), &registry);
        let world = crate::lands::the_games_world();
        let gen = world.worldgen().fresh();
        let snapshot = world.snapshot();
        let node_blocks = 16i64 << STANDIN_NODE_LEVEL;
        let key = |t: &cubara_render::TreePlacement| (t.base, t.height, t.morph);
        for (from, to, defect) in [
            ([7, 6, 2], [8, 6, 2], None),
            ([15, 5, 5], [16, 5, 5], Some([10, -1])),
        ] {
            let voxels = box_move(from, to);
            let keys =
                standin_keys(voxels, made_bound(&gen)).expect("the low flight's box stands in");
            let sites: Vec<NodeTree> = keys
                .iter()
                .flat_map(|&k| patch_trees(&gen, k, blocks))
                .collect();
            let mut standin = standin_trees(voxels, &sites);
            // Every coarsest node over the strip, as its mesh job grows
            // its trees: each is drawn by the node its ground is in.
            let (w, d) = (voxels.wanted, voxels.drawn);
            let span = |a: usize| {
                (w.min[a] as i64).div_euclid(node_blocks)..(w.max[a] as i64).div_euclid(node_blocks)
            };
            let mut nodes = Vec::new();
            let mut columns = Vec::new();
            for z in span(2) {
                for x in span(0) {
                    let at = [(x * node_blocks) as f64, (z * node_blocks) as f64];
                    if within(d, at, node_blocks as f64) {
                        continue;
                    }
                    columns.push([x, z]);
                    for y in span(1) {
                        let node = [x, y, z].map(|v| v as i32);
                        let node = NodeKey::new(STANDIN_NODE_LEVEL, node);
                        nodes.extend(crate::streaming::tree_placements(
                            &cubara_world::mesh::node_trees(&snapshot, node, blocks, None, None),
                        ));
                    }
                }
            }
            standin.sort_by_key(key);
            nodes.sort_by_key(key);
            // A stand-in never stands late (issue #423: its one slot's
            // `node_late` is 0), so the rise and the drop a node's tree
            // sweeps by when the node is late are never read for it:
            // compared without them.
            for t in &mut nodes {
                t.rise = 0;
                t.drop = 0;
            }
            assert_eq!(
                standin, nodes,
                "the move from chunk {from:?}: the stand-in's trees are not the strip's nodes'"
            );
            // What the stand-in draws more (#459's cost): this many
            // instances, of level 3's silhouette.
            println!(
                "the move from chunk {from:?}: {} trees on the strip's {} columns of nodes, \
                 of {} on its {} patches",
                standin.len(),
                columns.len(),
                sites.len(),
                keys.len()
            );
            // Not vacuous: a strip of nodes with trees, and patches wider
            // than it with trees the cut leaves to the drawn voxels.
            assert!(columns.len() >= 8, "{} columns of nodes", columns.len());
            assert!(standin.len() >= 10, "{} trees on the strip", standin.len());
            assert!(
                sites.len() > standin.len(),
                "nothing beside the strip was cut"
            );
            if let Some([x, z]) = defect {
                let on = |t: &&cubara_render::TreePlacement| {
                    t.base[0].div_euclid(node_blocks as i32) == x
                        && t.base[2].div_euclid(node_blocks as i32) == z
                };
                assert!(
                    standin.iter().any(|t| on(&t)),
                    "no tree on node ({x}, {z}): the low flight's hole"
                );
            }
        }
    }

    /// The trees of a patch are its coarsest nodes' only at the finest far
    /// level, and none without an oak to grow.
    #[test]
    fn only_a_finest_patch_grows_the_stand_ins_trees() {
        let registry = cubara_render::load_registry();
        let bare = TerrainBlocks::from_registry(&registry);
        let blocks = bare.with_oak(&crate::game::load_structure_registry(), &registry);
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let finest = PatchKey::new(far::FINEST_LEVEL, 4, -1);
        assert!(!patch_trees(&gen, finest, blocks).is_empty());
        assert!(patch_trees(&gen, finest, bare).is_empty());
        let coarser = PatchKey::new(far::FINEST_LEVEL + 1, 2, -1);
        assert!(patch_trees(&gen, coarser, blocks).is_empty());
    }

    /// **A strip the ring does not hold is asked for at once**, and stood in
    /// for as soon as it is generated: the voxels' box moved twice before
    /// its first strip was drawn, so the second strip is a node beyond the
    /// ring round the box the plan last saw. Until it arrives the far
    /// terrain stands in itself, holed at the box the voxels draw.
    #[test]
    fn a_strip_the_ring_does_not_hold_is_asked_for_at_once() {
        let voxels = low_flight_move();
        let mut sim = Sim::at_scale(
            TEST_RADIUS,
            voxels.drawn,
            PoolModel::new(4, 2),
            FAR_QUAD_SCALE,
        )
        .with_maps_bound();
        let eye = [133.0, 101.0, 45.0];
        sim.settle(eye);
        // Two nodes on in +x at once: a strip two nodes wide, the outer one
        // beyond the ring round `drawn`.
        let node = coarsest_node_blocks();
        let wanted = Hole {
            min: [
                voxels.drawn.min[0] + 2.0 * node,
                voxels.drawn.min[1],
                voxels.drawn.min[2],
            ],
            max: [
                voxels.drawn.max[0] + 2.0 * node,
                voxels.drawn.max[1],
                voxels.drawn.max[2],
            ],
        };
        sim.voxels = VoxelBox {
            wanted,
            drawn: overlap(voxels.drawn, wanted).expect("a move keeps most of the box"),
        };
        let strip =
            standin_keys(sim.voxels, made_bound(&sim.gen)).expect("a strip across the ground");
        let ring = standin_ring(voxels.drawn);
        let beyond: Vec<PatchKey> = strip
            .iter()
            .copied()
            .filter(|k| !ring.contains(k))
            .collect();
        assert!(
            !beyond.is_empty(),
            "the ring holds the strip: the test tells nothing"
        );
        let step = sim.frame(eye, Vec::new());
        for k in &beyond {
            assert!(
                step.request.contains(k) || step.promote.contains(k),
                "{k:?} of the strip was not asked for at once"
            );
        }
        assert!(sim.standin.is_empty(), "stood in before it was generated");
        assert_eq!(
            sim.plan.hole(),
            Some(sim.voxels.drawn),
            "holed at the box they want too soon"
        );
        // The pool brings it; then the stand-in stands.
        for _ in 0..200 {
            let done = sim.pool.tick();
            sim.frame(eye, done);
            if !sim.standin.is_empty() {
                break;
            }
        }
        assert_eq!(
            sim.standin,
            strip.iter().copied().collect(),
            "the strip never stood in"
        );
        assert_eq!(sim.plan.hole(), Some(sim.voxels.wanted));
    }

    /// **The stand-in stays until the next one replaces it** (#454, the
    /// owner's rule of 2026-11-29). The box moves on again before the
    /// voxels drew its first strip, and beyond what the ring round it holds,
    /// so the next strip's stand-in is not generated -- on a slow machine
    /// that is every move. The first stand-in stays, frame after frame,
    /// until the next is generated and takes over in the same frame; taking
    /// it down at once left its strip to far patches nobody had generated,
    /// or to coarser quads whose peaks are lower than level 3's (#443): the
    /// low flight's band of sky along the skyline at t 10.91 s with one far
    /// worker ten times slow.
    #[test]
    fn the_stand_in_stays_until_the_next_one_replaces_it() {
        let voxels = low_flight_move();
        let mut sim = Sim::at_scale(
            TEST_RADIUS,
            voxels.drawn,
            PoolModel::new(4, 2),
            FAR_QUAD_SCALE,
        )
        .with_maps_bound();
        let eye = [133.0, 101.0, 45.0];
        sim.settle(eye);
        sim.voxels = voxels;
        let first: HashSet<PatchKey> = standin_keys(voxels, made_bound(&sim.gen))
            .unwrap()
            .into_iter()
            .collect();
        for _ in 0..400 {
            let done = sim.pool.tick();
            sim.frame(eye, done);
            if sim.standin == first {
                break;
            }
        }
        assert_eq!(sim.standin, first, "the first strip never stood in");
        // Two nodes on, the voxels still drawing what they drew.
        let node = coarsest_node_blocks();
        let wanted = Hole {
            min: [
                voxels.wanted.min[0] + 2.0 * node,
                voxels.wanted.min[1],
                voxels.wanted.min[2],
            ],
            max: [
                voxels.wanted.max[0] + 2.0 * node,
                voxels.wanted.max[1],
                voxels.wanted.max[2],
            ],
        };
        sim.voxels = VoxelBox {
            wanted,
            drawn: overlap(voxels.drawn, wanted).expect("a move keeps most of the box"),
        };
        let next: HashSet<PatchKey> = standin_keys(sim.voxels, made_bound(&sim.gen))
            .unwrap()
            .into_iter()
            .collect();
        let missing = next
            .iter()
            .filter(|&&k| sim.plan.patch(k).is_none())
            .count();
        assert!(
            missing > 0,
            "the next stand-in ({} patches) is generated already: the test tells nothing",
            next.len()
        );
        for frame in 0..3 {
            sim.frame(eye, Vec::new());
            assert_eq!(
                sim.standin, first,
                "frame {frame}: the strip's stand-in left before the next was generated"
            );
        }
        for _ in 0..400 {
            let done = sim.pool.tick();
            sim.frame(eye, done);
            if sim.standin != first {
                break;
            }
        }
        assert_eq!(sim.standin, next, "the next stand-in never took over");
    }

    // --- After a jump (#465), without a GPU ------------------------------

    /// How the voxels' box opens after a jump, as `NodeStreaming::voxel_box`
    /// hands it to the far terrain: modelled, frame by frame.
    #[derive(Clone, Copy, Debug)]
    enum Opens {
        /// The whole box on the frame of the jump (main before #465).
        AtOnce,
        /// What the old box and the new one share, then the whole box
        /// `after` frames on: a jump short enough for the boxes to overlap,
        /// a strip's hand-over (#318).
        Strip { after: usize },
        /// Behind the voxels' frontier: a box round the camera's chunk,
        /// grown 2 chunks every `every` frames (`FRONTIER_STEP`), half as
        /// high as wide -- and the whole box from frame `end` on, when
        /// the search is final and all it sees is drawn (#465).
        Frontier { every: usize, end: usize },
    }

    /// The jump's two eyes: home, and `away` blocks off along the low
    /// flight's look, level, above the ground there -- where
    /// `reload::reload` puts them.
    fn jump_eyes(gen: &WorldGen, away: f64) -> ([f64; 3], [f64; 3]) {
        let home = crate::flight::gate_flights(gen)[0].1.map(f64::from);
        let n = (1.0f64 + 0.09).sqrt();
        let (x, z) = (home[0] + away / n, home[2] + 0.3 * away / n);
        let ground = gen.surface_height(x.floor() as i32, z.floor() as i32) as f64;
        (home, [x, home[1].max(ground + 10.0), z])
    }

    /// A box in chunks, `(min, max)`, `max` exclusive.
    type Chunks = ([i32; 3], [i32; 3]);

    fn chunk_box(eye: [f64; 3]) -> Chunks {
        node::covered_box_3d(
            ChunkCoord::from_world_pos(eye.map(|v| v as f32)),
            node::DEFAULT_RING_SCHEDULE,
        )
    }

    fn chunks_meet(a: Chunks, b: Chunks) -> Chunks {
        let min = [0, 1, 2].map(|i| a.0[i].max(b.0[i]));
        let max = [0, 1, 2].map(|i| a.1[i].min(b.1[i]));
        if (0..3).all(|i| min[i] < max[i]) {
            (min, max)
        } else {
            ([0; 3], [0; 3])
        }
    }

    /// The voxels' box `f` frames after the jump to `home`, from the box
    /// `away` it left.
    fn opened(opens: Opens, f: usize, home: [f64; 3], away: Chunks) -> VoxelBox {
        let want = chunk_box(home);
        let drawn = match opens {
            Opens::AtOnce => want,
            Opens::Strip { after } if f >= after => want,
            Opens::Strip { .. } => chunks_meet(away, want),
            Opens::Frontier { end, .. } if f >= end => want,
            Opens::Frontier { every, .. } => {
                let c = ChunkCoord::from_world_pos(home.map(|v| v as f32));
                let w = (f / every) as i32 * 2;
                let frontier = if w == 0 {
                    ([0; 3], [0; 3])
                } else {
                    (
                        [c.x - w, c.y - w / 2, c.z - w],
                        [c.x + 1 + w, c.y + 1 + w / 2, c.z + 1 + w],
                    )
                };
                let met = chunks_meet(frontier, want);
                if met == want {
                    want
                } else {
                    met
                }
            }
        };
        VoxelBox {
            wanted: hole_in_blocks(want),
            drawn: hole_in_blocks(drawn),
        }
    }

    /// Whether `key`'s square of ground lies inside `hole`'s, across the
    /// ground only.
    fn ground_inside(key: PatchKey, hole: Hole) -> bool {
        let [ox, oz] = key.origin().map(|o| o as f64);
        let size = key.size() as f64;
        hole.min[0] <= ox
            && ox + size <= hole.max[0]
            && hole.min[2] <= oz
            && oz + size <= hole.max[2]
    }

    /// What one replayed jump showed, in frames after it.
    #[derive(Debug, Default)]
    struct JumpRun {
        /// From when every patch the finished frame draws outside the box
        /// is covered by something drawn: the far band without holes.
        far_covered: Option<usize>,
        /// From when every one of them is drawn itself: the far band
        /// finished.
        far_done: Option<usize>,
        /// Frames in which some of the box the voxels did not draw yet
        /// had no far patch over it: nothing at all drawn there.
        interior_uncovered: usize,
        /// From when the plan had nothing more to do.
        settled: Option<usize>,
        /// Patches generated after the jump; of them, inside the box the
        /// voxels want, and inside the part they drew when it arrived.
        generated: usize,
        in_box: usize,
        swallowed: usize,
        frames: usize,
    }

    /// Settle at `away` blocks off, jump home, open the box as `opens`
    /// says, and follow the far terrain frame by frame through `pool`
    /// until it has nothing left to do (or `cap` frames).
    fn far_jump(
        radius: f64,
        scale: f64,
        away: f64,
        opens: Opens,
        pool: PoolModel,
        cap: usize,
    ) -> JumpRun {
        let gen = crate::lands::the_games_world().worldgen().fresh();
        let (home, off) = jump_eyes(&gen, away);
        let mut sim = Sim::at_scale(radius, voxel_hole(off.map(|v| v as f32)), pool, scale);
        sim.settle(off);
        let away_box = chunk_box(off);
        let want = hole_in_blocks(chunk_box(home));
        let finished: Vec<PatchKey> = {
            let mut v: Vec<PatchKey> = sim.exact_holed(home, want).into_iter().collect();
            v.sort();
            v
        };
        // The finest patches over the box: what has to be drawn by one or
        // the other.
        let interior: Vec<PatchKey> = finest_patches_between(
            want,
            Hole {
                min: [0.0; 3],
                max: [0.0; 3],
            },
        );
        let mut run = JumpRun::default();
        if std::env::var("JUMP_DEBUG").is_ok() {
            let uncovered: Vec<PatchKey> = finished
                .iter()
                .copied()
                .filter(|&k| !covered(&sim.shown, k))
                .collect();
            let away_hole = hole_in_blocks(away_box);
            let in_away = finished
                .iter()
                .filter(|&&k| {
                    let [ox, oz] = k.origin().map(|o| o as f64);
                    let size = k.size() as f64;
                    ox < away_hole.max[0]
                        && away_hole.min[0] < ox + size
                        && oz < away_hole.max[2]
                        && away_hole.min[2] < oz + size
                })
                .count();
            println!(
                "away {away}: {} finished patches, {} meet the old box, {} not covered before the jump: {:?}; shown {}",
                finished.len(),
                in_away,
                uncovered.len(),
                &uncovered[..uncovered.len().min(8)],
                sim.shown.len()
            );
        }
        let mut covered_since = None;
        let mut done_since = None;
        for f in 0..cap {
            sim.voxels = opened(opens, f, home, away_box);
            let done = sim.pool.tick();
            run.generated += done.len();
            for &k in &done {
                run.in_box += usize::from(ground_inside(k, sim.voxels.wanted));
                run.swallowed += usize::from(ground_inside(k, sim.voxels.drawn));
            }
            sim.frame(home, done);
            let all_covered = finished.iter().all(|&k| covered(&sim.shown, k));
            covered_since = if all_covered {
                covered_since.or(Some(f))
            } else {
                None
            };
            let all_done = finished.iter().all(|k| sim.shown.contains(k));
            done_since = if all_done {
                done_since.or(Some(f))
            } else {
                None
            };
            let hole = sim.voxels.drawn;
            if interior
                .iter()
                .any(|&k| !ground_inside(k, hole) && !covered(&sim.shown, k))
            {
                run.interior_uncovered += 1;
            }
            run.frames = f + 1;
            if sim.voxels.drawn == sim.voxels.wanted
                && sim.plan.settled()
                && sim.pool.queued() == 0
                && sim.pool.busy.is_empty()
            {
                run.settled = Some(f);
                break;
            }
        }
        run.far_covered = covered_since;
        run.far_done = done_since;
        run
    }

    /// **After a jump the far terrain is as quick as with the box handed
    /// over at once** (#465), while it draws the voxels' box behind their
    /// frontier: it asks for the ground the voxels will draw behind the
    /// rest ([`ask_order`]), and what their box has swallowed by the time a
    /// worker would take it is not generated (`Step::cancel`). Replayed
    /// without a GPU, the voxels' box opening behind a frontier that
    /// reaches it in 7 s: as quick as the M3's one far worker (two patches
    /// a frame), the far band is finished no later; on a machine ten times
    /// slower (a patch every ten frames), no more is generated.
    ///
    /// Red without either change (#472 as it was): the box's finest
    /// patches went first, by key, and were generated whether or not the
    /// frontier had passed them -- the far band later, and more work.
    #[test]
    fn after_a_jump_the_far_terrain_is_as_quick_as_with_the_box_handed_over_at_once() {
        // Far enough to leave the box behind, near enough for the far
        // terrain at the old eye to reach the new box at the tests' radius.
        let away = 2500.0;
        let opening = Opens::Frontier { every: 6, end: 420 };
        let run = |opens, pool| far_jump(TEST_RADIUS, FAR_QUAD_SCALE, away, opens, pool, 6000);
        let (at_once, opened) = (
            run(Opens::AtOnce, PoolModel::new(2, 1)),
            run(opening, PoolModel::new(2, 1)),
        );
        println!("quick: at once {at_once:?}\nquick: opened {opened:?}");
        assert!(
            at_once.far_done.is_some() && opened.far_done <= at_once.far_done,
            "the far band finished at frame {:?} with the box opening, {:?} with it handed over",
            opened.far_done,
            at_once.far_done
        );
        // Not vacuous: the far terrain drew the box's ground, and asked for
        // some of it.
        assert!(opened.in_box > 0, "nothing of the box was generated");
        let (at_once, opened) = (
            run(Opens::AtOnce, PoolModel::new(1, 10)),
            run(opening, PoolModel::new(1, 10)),
        );
        println!("slow: at once {at_once:?}\nslow: opened {opened:?}");
        assert!(
            opened.generated <= at_once.generated,
            "{} patches generated with the box opening, {} with it handed over",
            opened.generated,
            at_once.generated
        );
        assert!(
            opened.settled.is_some(),
            "the slow far terrain never settled"
        );
    }

    /// **The far terrain asks for ground nothing drawn covers first, then
    /// its own, and ground the voxels will draw last** ([`ask_order`],
    /// #465).
    #[test]
    fn the_far_asks_for_uncovered_ground_first_and_the_voxels_box_last() {
        let drawn: HashSet<PatchKey> = [PatchKey::new(5, 0, 0)].into_iter().collect();
        let box_wanted = Hole {
            min: [0.0, -1000.0, 0.0],
            max: [384.0, 1000.0, 384.0],
        };
        // The roots' level: above every patch here, as in the game.
        let top = 10;
        let order = ask_order(&drawn, box_wanted, top);
        // Under the drawn patch and in the box: the voxels', soon.
        assert_eq!(order(PatchKey::new(3, 0, 0)), VOXELS_WILL_DRAW);
        // Under it and out of the box: the far terrain's own.
        assert_eq!(order(PatchKey::new(3, 3, 3)), 1);
        assert_eq!(order(PatchKey::new(3, 1, 0)), 1, "half in the box");
        // Over it: covered in part, the far terrain's own.
        assert_eq!(order(PatchKey::new(6, 0, 0)), 1);
        // Nothing drawn over any of it: first, in the box or not.
        assert_eq!(order(PatchKey::new(3, 10, 0)), 0);
        let nothing = HashSet::new();
        assert_eq!(
            ask_order(&nothing, box_wanted, top)(PatchKey::new(3, 0, 0)),
            0
        );
    }

    /// The pool forgets the cancelled jobs no worker has taken, in either
    /// queue, and nothing else (#465).
    #[test]
    fn the_pool_forgets_only_the_cancelled_jobs_no_worker_has_taken() {
        let gen = WorldGen::new(7);
        let job = |k: PatchKey| (0u64, gen.clone(), k, None, None);
        let (a, b, c, d) = (
            PatchKey::new(3, 0, 0),
            PatchKey::new(3, 1, 0),
            PatchKey::new(3, 2, 0),
            PatchKey::new(3, 3, 0),
        );
        let mut q = Queues::default();
        q.push(job(a), Urgency::Now);
        q.push(job(b), Urgency::Ahead);
        q.push(job(c), Urgency::Now);
        q.push(job(d), Urgency::Ahead);
        assert_eq!(q.take().map(|j| j.2), Some(a), "a worker took it");
        let never = PatchKey::new(3, 9, 9);
        assert_eq!(q.cancel(&[never, b, a, c]), vec![b, c]);
        assert_eq!(q.take().map(|j| j.2), Some(d));
        assert!(q.take().is_none());
    }

    /// **The far terrain takes over a voxel node's ground** only once a
    /// patch it draws holds all of the node's square -- or when it never
    /// will: off, the square in its hole (the node over or under the
    /// box), or beyond its reach ([`far_takes_over`], #465).
    #[test]
    fn the_far_terrain_takes_over_a_nodes_ground_once_it_draws_all_of_it() {
        let hole = Hole {
            min: [-1024.0, -1000.0, -1024.0],
            max: [1024.0, 1000.0, 1024.0],
        };
        let reach = FarReach {
            on: true,
            hole: Some(hole),
            eye: Some([0.0, 100.0, 0.0]),
            radius: 4096.0,
        };
        // A level-3 node 1,280 blocks out: in the finest patch (3, 5, 0).
        let node = NodeKey::new(3, [10, 0, 0]);
        let none = |_: PatchKey| false;
        assert!(
            !far_takes_over(reach, none, node),
            "nothing drawn: it waits"
        );
        let fine = PatchKey::new(3, 5, 0);
        assert!(far_takes_over(reach, |p| p == fine, node));
        assert!(
            far_takes_over(reach, |p| p == PatchKey::new(6, 0, 0), node),
            "a coarser one"
        );
        assert!(
            !far_takes_over(reach, |p| p == PatchKey::new(3, 4, 0), node),
            "a patch beside it"
        );
        // A level-2 node straddles no patch line, but a drawn patch must
        // hold it whole: the finest one it is in.
        let small = NodeKey::new(2, [20, 0, 1]);
        assert!(far_takes_over(reach, |p| p == fine, small));
        // Never drawn by the far terrain: nothing to wait for.
        assert!(
            far_takes_over(FarReach { on: false, ..reach }, none, node),
            "off"
        );
        let over_the_box = NodeKey::new(3, [0, 40, 0]);
        assert!(
            far_takes_over(reach, none, over_the_box),
            "in the hole across the ground"
        );
        let far_off = NodeKey::new(3, [400, 0, 0]);
        assert!(
            far_takes_over(reach, none, far_off),
            "beyond the far terrain's reach"
        );
        // Before any selection, the reach is not known: it waits.
        assert!(!far_takes_over(
            FarReach { eye: None, ..reach },
            none,
            far_off
        ));
    }

    /// **What the far terrain does after a jump** (#465), replayed without
    /// a GPU: how long the far band has holes, how long until it is
    /// finished and the plan has nothing left to do, and how much of what
    /// the far worker generated was inside the voxels' box. Asserts
    /// nothing.
    #[test]
    #[ignore = "a report, minutes at the game's radius: cargo test -p cubara --release far_jump_report -- --ignored --nocapture"]
    fn far_jump_report() {
        let s =
            |f: Option<usize>| f.map_or("   -".to_string(), |f| format!("{:5.2}", f as f64 / 60.0));
        let only: Option<f64> = std::env::var("JUMP_AWAY").ok().and_then(|v| v.parse().ok());
        for (radius, name) in [
            (TEST_RADIUS, "test radius"),
            (FAR_VIEW_RADIUS, "game radius"),
        ] {
            if std::env::var("JUMP_GAME_ONLY").is_ok() && radius != FAR_VIEW_RADIUS {
                continue;
            }
            for away in [1000.0, 1500.0, 5000.0, 20000.0] {
                if only.is_some_and(|o| o != away) {
                    continue;
                }
                let rules: Vec<(&str, Opens)> = if away < 2000.0 {
                    vec![("strip, 6 s", Opens::Strip { after: 360 })]
                } else {
                    vec![
                        ("at once", Opens::AtOnce),
                        ("frontier, 7 s", Opens::Frontier { every: 6, end: 420 }),
                    ]
                };
                for (rule, opens) in rules {
                    for (pool, workers, service) in [
                        ("1 x 1 frame", 1, 1),
                        ("2 x 1 frame", 2, 1),
                        ("1 x 10 frames", 1, 10),
                    ] {
                        let r = far_jump(
                            radius,
                            FAR_QUAD_SCALE,
                            away,
                            opens,
                            PoolModel::new(workers, service),
                            6000,
                        );
                        println!(
                            "{name}, {away:>6} blocks, {rule:<14} {pool:<13}: far covered {} s, finished {} s, settled {} s; \
                             box uncovered in {} frames; generated {} ({} in the box, {} already drawn by the voxels)",
                            s(r.far_covered),
                            s(r.far_done),
                            s(r.settled),
                            r.interior_uncovered,
                            r.generated,
                            r.in_box,
                            r.swallowed,
                        );
                    }
                }
            }
        }
    }

    // --- The plan without a GPU (#398, rule 6) --------------------------

    use std::cell::RefCell;

    /// Smaller than the game's radius so a flight runs in seconds; the cost
    /// report uses the game's. Far enough for what changes along the low
    /// flight -- the splits within 1 to 3 km -- to be the game's: a patch is
    /// split by its own distance and error, whatever the radius.
    const TEST_RADIUS: f64 = 4096.0;

    /// The places the flights start from, **found by rule** (#350): (8, 8)
    /// first, where they were made for, then the lattice squares of 2,048
    /// round it, ring by ring. A test whose land has to be of a kind
    /// (rough enough that a root is split, a ridge the plan has to follow)
    /// takes the first of them that is, and says so when none is.
    fn flight_places() -> Vec<[f64; 2]> {
        let mut places = vec![[8.0, 8.0]];
        for ring in 1i32..=3 {
            for gz in -ring..=ring {
                for gx in -ring..=ring {
                    if gx.abs().max(gz.abs()) == ring {
                        places.push([8.0 + 2048.0 * f64::from(gx), 8.0 + 2048.0 * f64::from(gz)]);
                    }
                }
            }
        }
        places
    }

    /// The gate's low flight: from (8, 120, 8) along (1, -0.15, 0.3) at the
    /// speed `flight::FLY_SPEED`, one eye per frame at 60 Hz.
    fn low_flight(frames: usize) -> Vec<[f64; 3]> {
        low_flight_from([8.0, 8.0], frames)
    }

    fn low_flight_from(at: [f64; 2], frames: usize) -> Vec<[f64; 3]> {
        let (dx, dy, dz) = (1.0f64, -0.15f64, 0.3f64);
        let n = (dx * dx + dy * dy + dz * dz).sqrt();
        let y0 =
            f64::from(cubara_world::World::new().surface_height(at[0] as i32, at[1] as i32)) + 90.0;
        (0..frames)
            .map(|f| {
                let s = crate::flight::FLY_SPEED as f64 * f as f64 / 60.0 / n;
                [at[0] + dx * s, y0 + dy * s, at[1] + dz * s]
            })
            .collect()
    }

    /// What the worker pool does, in frames: `workers` workers over the
    /// pool's two queues ([`Queues`]) in request order, the urgent one
    /// first, each patch taking `service_frames` frames.
    struct PoolModel {
        workers: usize,
        service_frames: u32,
        now: VecDeque<PatchKey>,
        ahead: VecDeque<PatchKey>,
        busy: Vec<(PatchKey, u32)>,
    }

    impl PoolModel {
        fn new(workers: usize, service_frames: u32) -> Self {
            Self {
                workers,
                service_frames,
                now: VecDeque::new(),
                ahead: VecDeque::new(),
                busy: Vec::new(),
            }
        }

        /// Every worker is as fast as a frame and there are plenty: what
        /// arrives is what was asked for in the frame before.
        fn instant() -> Self {
            Self::new(100_000, 1)
        }

        fn fill(&mut self) {
            while self.busy.len() < self.workers {
                let Some(key) = self.now.pop_front().or_else(|| self.ahead.pop_front()) else {
                    break;
                };
                self.busy.push((key, self.service_frames));
            }
        }

        /// What a [`Step`] asks of the pool, as [`FarStreaming::update`]
        /// asks it of [`Pool`].
        fn apply(&mut self, step: &Step) {
            for key in &step.promote {
                if let Some(at) = self.ahead.iter().position(|k| k == key) {
                    self.ahead.remove(at);
                    self.now.push_back(*key);
                }
            }
            self.now.extend(step.request.iter().copied());
            self.ahead.extend(step.prefetch.iter().copied());
            self.fill();
        }

        fn queued(&self) -> usize {
            self.now.len() + self.ahead.len()
        }

        /// What [`Pool::cancel`] does: the queued ones of `keys` forgotten,
        /// returned in `keys`' order; a busy one still finishes.
        fn cancel(&mut self, keys: &[PatchKey]) -> Vec<PatchKey> {
            let gone: Vec<PatchKey> = keys
                .iter()
                .copied()
                .filter(|k| self.now.contains(k) || self.ahead.contains(k))
                .collect();
            self.now.retain(|k| !gone.contains(k));
            self.ahead.retain(|k| !gone.contains(k));
            gone
        }

        /// One frame passes: what finished.
        fn tick(&mut self) -> Vec<PatchKey> {
            for (_, left) in &mut self.busy {
                *left -= 1;
            }
            let done = self
                .busy
                .iter()
                .filter(|(_, left)| *left == 0)
                .map(|(k, _)| *k)
                .collect();
            self.busy.retain(|(_, left)| *left > 0);
            self.fill();
            done
        }

        /// Everything asked for, finished now.
        fn flush(&mut self) -> Vec<PatchKey> {
            let mut all: Vec<PatchKey> = self.busy.drain(..).map(|(k, _)| k).collect();
            all.extend(self.now.drain(..));
            all.extend(self.ahead.drain(..));
            all
        }
    }

    /// A plan, a pool, and what a renderer would hold. Tests compare `shown`
    /// and `standin`, never anything the plan believes.
    struct Sim {
        plan: FarPlan,
        pool: PoolModel,
        shown: HashSet<PatchKey>,
        /// What the renderer holds as the stand-in for a strip, and the box
        /// it was cut for.
        standin: HashSet<PatchKey>,
        standin_box: Option<VoxelBox>,
        /// Generated heights, shared by the pool and the reference (a
        /// per-test cache, not a static: rule 2).
        memo: RefCell<HashMap<PatchKey, PatchHeights>>,
        gen: WorldGen,
        /// The voxels' box, as `NodeStreaming::voxel_box` hands it over.
        voxels: VoxelBox,
        radius: f64,
        /// The quad scale the plan and the reference ([`Sim::exact`]) both
        /// select at.
        scale: f64,
        /// `fly` asserts that drawn, still-wanted ground stays covered.
        check_coverage: bool,
    }

    /// The quad scale the plan's mechanics are tried at: quads of 16 pixels,
    /// the scenario these tests were written on. What they pin -- what is
    /// asked for, kept, swapped and dropped, and when -- does not depend on
    /// the scale; whether anything happens in three seconds of flight inside
    /// [`TEST_RADIUS`] does, and at [`FAR_QUAD_SCALE`] little would (the
    /// tests' own guards against proving nothing say so). The tests of what
    /// is drawn while flying fly the game's.
    const SIM_QUAD_SCALE: f64 = 1.0;

    /// Is the ground of `key` covered by `shown`: by `key` itself, by a
    /// coarser patch holding it, or by finer patches that together fill it?
    fn covered(shown: &HashSet<PatchKey>, key: PatchKey) -> bool {
        shown.contains(&key)
            || ancestors(key, 20).any(|a| shown.contains(&a))
            || (key.level > 0 && key.children().iter().all(|c| covered(shown, *c)))
    }

    impl Sim {
        fn new(radius: f64, hole: Hole, pool: PoolModel) -> Self {
            Self::at_scale(radius, hole, pool, SIM_QUAD_SCALE)
        }

        fn at_scale(radius: f64, hole: Hole, pool: PoolModel, scale: f64) -> Self {
            let seed = cubara_world::World::new().seed();
            let mut plan = FarPlan::new(FarQuality::High, radius);
            plan.quad_scale = scale;
            Self {
                plan,
                pool,
                shown: HashSet::new(),
                standin: HashSet::new(),
                standin_box: None,
                memo: RefCell::new(HashMap::new()),
                gen: WorldGen::new(seed),
                voxels: VoxelBox::settled(hole),
                radius,
                scale,
                check_coverage: false,
            }
        }

        /// The plan judging ground by the maps the pool's patches are made
        /// from, as the game's does: its selection and the stand-in both use
        /// the maps' bound ([`gen_bound`]), so [`exact`](Self::exact) does.
        fn with_maps_bound(mut self) -> Self {
            let seed = cubara_world::World::new().seed();
            self.plan.gen = Some(WorldGen::with_maps(seed, Arc::clone(self.gen.maps())));
            self
        }

        fn heights(&self, key: PatchKey) -> PatchHeights {
            self.memo
                .borrow_mut()
                .entry(key)
                .or_insert_with(|| far::generate(&self.gen, key))
                .clone()
        }

        /// The converged selection at `eye`, holed at the box the voxels
        /// want -- the finished frame's: select against what is known,
        /// generate what is missing, repeat (the loop of `far::build`, and of
        /// `keeping_the_ancestors_keeps_the_selection_still`).
        fn exact(&self, eye: [f64; 3]) -> HashSet<PatchKey> {
            self.exact_holed(eye, self.voxels.wanted)
        }

        /// [`exact`](Self::exact) with the voxels' box `hole`.
        fn exact_holed(&self, eye: [f64; 3], hole: Hole) -> HashSet<PatchKey> {
            let view = FarView {
                radius: self.radius,
                ..far_view_scaled(eye, 1080, Some(hole), FarQuality::High, self.scale).unwrap()
            };
            loop {
                let wanted = far::select_walk_bounded(
                    &view,
                    |k| self.memo.borrow().get(&k).map(|p| p.error),
                    gen_bound(self.plan.gen.as_ref()),
                )
                .patches;
                let missing: Vec<PatchKey> = wanted
                    .iter()
                    .copied()
                    .filter(|k| !self.memo.borrow().contains_key(k))
                    .collect();
                if missing.is_empty() {
                    return wanted.into_iter().collect();
                }
                for k in missing {
                    self.heights(k);
                }
            }
        }

        /// One frame: what the pool finished arrives, the plan decides, the
        /// renderer applies it (asserting it is consistent), and the new
        /// requests go to the pool.
        fn frame(&mut self, eye: [f64; 3], finished: Vec<PatchKey>) -> Step {
            for key in finished {
                let patch = self.heights(key);
                self.plan.take(patch);
            }
            let shown = &self.shown;
            let step = self.plan.step(eye, 1080, self.voxels, || shown.clone());
            self.apply(&step);
            step
        }

        /// What the renderer and the pool do with a frame's [`Step`]
        /// (asserting the renderer's side is consistent).
        fn apply(&mut self, step: &Step) {
            for key in &step.leave {
                assert!(self.shown.remove(key), "{key:?} left but was not shown");
            }
            for key in &step.arrive {
                assert!(
                    self.plan.patch(*key).is_some(),
                    "{key:?} arrived without heights"
                );
                assert!(self.shown.insert(*key), "{key:?} arrived twice");
            }
            for key in &step.standin_leave {
                assert!(
                    self.standin.remove(key),
                    "{key:?} left the stand-in but was not in it"
                );
            }
            if !step.standin_leave.is_empty() && step.standin_arrive.is_empty() {
                self.standin_box = None;
            }
            if let Some(strip) = step.standin_box {
                assert!(self.standin.is_empty(), "a stand-in arrived over another");
                for key in &step.standin_arrive {
                    assert!(
                        self.plan.patch(*key).is_some(),
                        "{key:?} stood in without heights"
                    );
                    self.standin.insert(*key);
                }
                self.standin_box = Some(strip);
            }
            let cancelled = self.pool.cancel(&step.cancel);
            self.plan.cancelled(&cancelled);
            self.pool.apply(step);
        }

        /// Fly `eyes` through the modelled pool; `shown` after each frame.
        ///
        /// With `check_coverage`, every frame also asserts #262's rule at the
        /// renderer: ground that was covered by something shown last frame
        /// and is still wanted (by the exact selection at this eye) is still
        /// covered -- by the same patch, a coarser one, or finer ones.
        fn fly(&mut self, eyes: &[[f64; 3]]) -> Vec<HashSet<PatchKey>> {
            let check = self.check_coverage;
            eyes.iter()
                .enumerate()
                .map(|(frame, &eye)| {
                    let before = self.shown.clone();
                    let done = self.pool.tick();
                    self.frame(eye, done);
                    if check {
                        for want in self.exact(eye) {
                            assert!(
                                !covered(&before, want) || covered(&self.shown, want),
                                "frame {frame}: ground of {want:?} was drawn and is wanted, \
                                 and the renderer no longer covers it"
                            );
                        }
                    }
                    self.shown.clone()
                })
                .collect()
        }

        /// What a finished frame at `eye` is (`FarStreaming::settled`): ask
        /// again, and wait for everything with an instant pool.
        fn settle(&mut self, eye: [f64; 3]) {
            self.plan.reselect();
            for _ in 0..500 {
                let done = self.pool.flush();
                let step = self.frame(eye, done);
                if step == Step::default() && self.plan.settled() && self.pool.queued() == 0 {
                    return;
                }
            }
            panic!("the plan never settled");
        }
    }

    fn sim_at_start(pool: PoolModel) -> (Sim, [f64; 3]) {
        let start = low_flight(1)[0];
        let hole = voxel_hole(start.map(|v| v as f32));
        (Sim::new(TEST_RADIUS, hole, pool), start)
    }

    /// The overlap of two boxes, `None` when they do not overlap.
    fn overlap(a: Hole, b: Hole) -> Option<Hole> {
        let min = [0, 1, 2].map(|i| a.min[i].max(b.min[i]));
        let max = [0, 1, 2].map(|i| a.max[i].min(b.max[i]));
        (0..3).all(|i| min[i] < max[i]).then_some(Hole { min, max })
    }

    /// The voxels' box as `NodeStreaming::voxel_box` hands it over while the
    /// eye flies: the voxels want the box round the eye's chunk; when it
    /// moves, the part they draw is cut down to what the old and new boxes
    /// share at once, and grows to the new box `lag` frames later -- the
    /// frames its nodes take to be searched for, meshed and drawn.
    struct HoleLag {
        hole: Hole,
        wanted: Hole,
        since: usize,
        lag: usize,
        moves: usize,
    }

    impl HoleLag {
        fn new(eye: [f64; 3], lag: usize) -> Self {
            let hole = voxel_hole(eye.map(|v| v as f32));
            Self {
                hole,
                wanted: hole,
                since: 0,
                lag,
                moves: 0,
            }
        }

        /// The two boxes now.
        fn voxels(&self) -> VoxelBox {
            VoxelBox {
                wanted: self.wanted,
                drawn: self.hole,
            }
        }

        fn at(&mut self, eye: [f64; 3]) -> VoxelBox {
            let want = voxel_hole(eye.map(|v| v as f32));
            if want != self.wanted {
                self.moves += 1;
                self.since = 0;
                self.hole = overlap(self.hole, want).unwrap_or(want);
                self.wanted = want;
            } else {
                self.since += 1;
                if self.since >= self.lag {
                    self.hole = want;
                }
            }
            self.voxels()
        }
    }

    /// The low flight's frames whose drawn far terrain is not the exact
    /// selection at their own eye, flown at `scale` through a pool of 4
    /// workers taking 2 frames a patch (the M3's `cores / 2`, slower than
    /// the 6 to 9 ms a patch #398 step 1 measured), the voxels' box handed
    /// over 12 frames after each move. Also how often what was drawn
    /// changed, and how many patches were asked for, to show it was tried.
    fn frames_behind_from(at: [f64; 2], scale: f64, frames: usize) -> Behind {
        let eyes = low_flight_from(at, frames);
        let mut holes = HoleLag::new(eyes[0], 12);
        let mut sim =
            Sim::at_scale(TEST_RADIUS, holes.wanted, PoolModel::new(4, 2), scale).with_maps_bound();
        sim.settle(eyes[0]);
        let mut out = Behind::default();
        let mut waited = false;
        for (f, &eye) in eyes.iter().enumerate() {
            sim.voxels = holes.at(eye);
            let before = sim.shown.clone();
            let done = sim.pool.tick();
            let step = sim.frame(eye, done);
            out.asked += step.request.len() + step.prefetch.len();
            out.changes += usize::from(sim.shown != before);
            let at = format!("frame {f} (t {:.2} s)", f as f64 / 60.0);
            // The finished frame's far terrain: the eye's own selection,
            // holed at the box the voxels want.
            let exact = sim.exact(eye);
            if sim.shown != exact {
                let mut drawn: Vec<_> = sim.shown.difference(&exact).copied().collect();
                let mut wanted: Vec<_> = exact.difference(&sim.shown).copied().collect();
                drawn.sort();
                wanted.sort();
                out.behind
                    .push(format!("{at}: drawn {drawn:?}, the eye's own {wanted:?}"));
            }
            // ...and over the strip the box still loads, level 3.
            let strip: HashSet<PatchKey> = standin_keys(sim.voxels, made_bound(&sim.gen))
                .expect("the low flight's boxes differ across the ground only")
                .into_iter()
                .collect();
            out.strips += usize::from(!strip.is_empty() && !waited);
            waited = !strip.is_empty();
            out.waiting += usize::from(!strip.is_empty());
            let cut_for = if strip.is_empty() {
                None
            } else {
                Some(sim.voxels)
            };
            if sim.standin != strip || sim.standin_box != cut_for {
                out.behind.push(format!(
                    "{at}: the stand-in is {:?} cut for {:?}, the strip's {strip:?}",
                    sim.standin, sim.standin_box
                ));
            }
        }
        out.moves = holes.moves;
        out
    }

    /// What [`frames_behind`] found.
    #[derive(Default)]
    struct Behind {
        /// The frames whose far terrain is not the finished frame's, and why.
        behind: Vec<String>,
        /// Frames in which the drawn set changed.
        changes: usize,
        /// Patches asked for in flight.
        asked: usize,
        /// Frames with a strip of the voxels' box waiting for its nodes.
        waiting: usize,
        /// Moves of the voxels' box.
        moves: usize,
        /// The waits a strip began: a box that moves in height only has none.
        strips: usize,
    }

    /// **What is drawn is the far terrain the eye itself selects, on every
    /// frame of the low flight** (#398), at the game's quad scale and at
    /// 3. The low flight's holes were frames where it was not: at 3 a
    /// level-5 patch split at t 2.98 s and was drawn whole for two more
    /// frames while its children were generated (the quiet M3's hole at
    /// (1804, 352) and 600 stale pixels at t 3.0); at 2.7 a level-4 patch at
    /// t 11.30 s ((542, 388)); and at every move of the voxels' box the
    /// patches the hole had swallowed behind it were drawn a frame late.
    /// The plan as it was showed 21 such frames at 3 and 10 at 2.7 (the
    /// game's radius, four workers at a frame a patch). The selection is
    /// now worked out again within its slack and the patches a little
    /// ahead of the eye are generated before it wants them.
    ///
    /// **And while a strip of the voxels' box waits for its nodes, the far
    /// terrain is still the finished frame's**, holed at the box the voxels
    /// want, with level 3's stand-in over the strip (§9.11) -- from the
    /// frame the box moves, because the ring round it was generated before.
    /// Until then the far terrain was selected and holed at the box the
    /// voxels draw, and stood in for the strip at its own quads.
    #[test]
    fn the_live_selection_is_the_exact_one_on_every_frame() {
        // The first place (`flight_places`) whose flight has something to
        // follow at both scales; the rest of the rule is asserted at it.
        let mut skipped = Vec::new();
        for at in flight_places() {
            let mut vacuous = None;
            for scale in [FAR_QUAD_SCALE, 3.0] {
                let found = frames_behind_from(at, scale, 1800);
                println!(
                    "{at:?} x{scale}: {} of 1800 frames behind; drawn set changed in {}; {} patches \
                     asked for; the voxels' box moved {} times, a strip waited in {} frames",
                    found.behind.len(),
                    found.changes,
                    found.asked,
                    found.moves,
                    found.waiting,
                );
                assert!(
                    found.behind.is_empty(),
                    "{at:?} x{scale}: {} frames draw other far terrain than the finished frame:\n{}",
                    found.behind.len(),
                    found.behind.join("\n")
                );
                // Not vacuous: the far terrain changed under the eye,
                // patches had to be generated on the way (most were
                // generated ahead, while the plan settled at the start),
                // the voxels' box moved, and its strips waited (12 frames a
                // move).
                if found.changes < 8
                    || found.asked == 0
                    || found.moves < 3
                    || found.waiting < 12 * found.strips
                {
                    vacuous = Some(format!(
                        "{at:?} x{scale}: changed {}, asked {}, moved {}, waited {}",
                        found.changes, found.asked, found.moves, found.waiting
                    ));
                    break;
                }
            }
            match vacuous {
                None => return,
                Some(why) => skipped.push(why),
            }
        }
        panic!("no place has a flight that tells something: {skipped:#?}");
    }

    /// With everything arrived and the eye where it was, what is shown is the
    /// converged selection -- the reference the flight's settled pass uses.
    #[test]
    fn a_settled_plan_shows_the_exact_selection() {
        let (mut sim, start) = sim_at_start(PoolModel::new(4, 2));
        sim.settle(start);
        assert_eq!(sim.shown, sim.exact(start));
        assert!(sim.shown.len() > 100, "{} patches", sim.shown.len());
        // And it is drawn to its radius, exactly: where the fog then ends
        // (issue #491, `drawn_to`).
        assert_eq!(sim.plan.drawn_to, TEST_RADIUS);
        // Flying on from there, no frame's far terrain has a gap near the
        // eye: the prefetch has what the selection comes to want, and a
        // patch asked for late has a drawn one over or under it meanwhile.
        for eye in low_flight(30) {
            let done = sim.pool.flush();
            sim.frame(eye, done);
            assert!(
                sim.plan.drawn_to >= 0.5 * TEST_RADIUS,
                "at {eye:?} the far terrain is drawn only to {}",
                sim.plan.drawn_to
            );
        }
    }

    /// **At the game's quad scale the plan settles, on the exact
    /// selection.** With quads this wide a root of the test's radius is too
    /// far to be split by distance and is split for its roughness alone;
    /// its heights were then dropped (`to_keep` kept ancestors only up to
    /// the coarsest wanted patch), and the plan asked for it, split it and
    /// dropped it again without end -- "the plan never settled", which this
    /// was red with. Not vacuous: some root here is split, all of it.
    #[test]
    fn a_plan_at_the_games_quad_scale_settles_on_the_exact_selection() {
        // The first place (`flight_places`) where a root is split for its
        // roughness alone: with all of them drawn whole, none of their
        // heights were needed, and the test would tell nothing.
        let root_level = far::root_level_for(TEST_RADIUS);
        let mut found = None;
        for at in flight_places() {
            let start = low_flight_from(at, 1)[0];
            let hole = voxel_hole(start.map(|v| v as f32));
            let mut sim = Sim::at_scale(TEST_RADIUS, hole, PoolModel::new(4, 2), FAR_QUAD_SCALE);
            sim.settle(start);
            assert_eq!(sim.shown, sim.exact(start));
            if sim.shown.iter().all(|k| k.level < root_level) {
                found = Some((sim, start));
                break;
            }
        }
        let (mut sim, start) =
            found.expect("a root is drawn whole everywhere, so no root's heights were needed");
        // And it stays settled: nothing more is selected, asked for or moved.
        let (selects, prefetches) = (sim.plan.selects, sim.plan.prefetches);
        for _ in 0..20 {
            let done = sim.pool.tick();
            assert_eq!(sim.frame(start, done), Step::default());
        }
        assert_eq!(
            (sim.plan.selects, sim.plan.prefetches),
            (selects, prefetches)
        );
    }

    /// A settled plan at a standing eye costs nothing: no step, no select,
    /// no prefetch.
    #[test]
    fn standing_still_selects_nothing() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        let (selects, prefetches) = (sim.plan.selects, sim.plan.prefetches);
        for _ in 0..100 {
            let done = sim.pool.tick();
            assert_eq!(sim.frame(start, done), Step::default());
        }
        assert_eq!(sim.plan.selects, selects, "a standing eye selected again");
        assert_eq!(
            sim.plan.prefetches, prefetches,
            "a standing eye prefetched again"
        );
    }

    /// The things that make the plan work again besides the eye: a new hole,
    /// a new screen height, and `reselect`.
    #[test]
    fn a_new_hole_screen_height_or_reselect_works_the_selection_out_again() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        let n = sim.plan.selects;
        let (hole, shown) = (sim.voxels.wanted, sim.shown.clone());
        sim.plan.reselect();
        let settled = VoxelBox::settled;
        sim.plan.step(start, 1080, settled(hole), || shown.clone());
        assert_eq!(sim.plan.selects, n + 1, "reselect did nothing");
        sim.plan.step(start, 720, settled(hole), || shown.clone());
        assert_eq!(sim.plan.selects, n + 2, "a new screen height did nothing");
        let hole = Hole {
            min: [hole.min[0] + 16.0, hole.min[1], hole.min[2]],
            ..hole
        };
        sim.plan.step(start, 720, settled(hole), || shown.clone());
        assert_eq!(sim.plan.selects, n + 3, "a new hole did nothing");
        sim.plan.step(start, 720, settled(hole), || shown.clone());
        assert_eq!(sim.plan.selects, n + 3, "nothing changed but it selected");
    }

    /// **The selection is worked out again only once the eye has moved as
    /// far as its slack**, and then at once: half the slack away nothing is
    /// selected, a little past it the plan selects. A standing eye whose
    /// slack is nothing at all selects nothing either.
    #[test]
    fn the_selection_is_worked_out_again_once_the_eye_has_moved_its_slack() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        let slack = sim.plan.slack;
        assert!(
            slack > 0.5 && slack.is_finite(),
            "a slack of {slack} blocks tests nothing"
        );
        let n = sim.plan.selects;
        let (hole, shown) = (sim.voxels, sim.shown.clone());
        let at = |d: f64| [start[0] + d, start[1], start[2]];
        sim.plan.step(at(slack * 0.5), 1080, hole, || shown.clone());
        assert_eq!(sim.plan.selects, n, "half the slack away it selected");
        sim.plan
            .step(at(slack * 1.01), 1080, hole, || shown.clone());
        assert_eq!(sim.plan.selects, n + 1, "past the slack it did not select");
        sim.plan.slack = 0.0;
        let here = at(slack * 1.01);
        sim.plan.step(here, 1080, hole, || shown.clone());
        assert_eq!(sim.plan.selects, n + 1, "a standing eye selected");
    }

    /// **A patch the selection does not want selects nothing when it
    /// arrives** (#398 §6.2's lever): none of the selection's decisions read
    /// its error. One it wants does, and one the prefetch walked works the
    /// prefetch out again.
    #[test]
    fn only_an_arrival_the_selection_wants_works_it_out_again() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        let (n, p) = (sim.plan.selects, sim.plan.prefetches);
        let (hole, shown) = (sim.voxels, sim.shown.clone());
        // A patch nobody wants, far off.
        let stray = PatchKey::new(5, 40, 40);
        sim.plan.take(sim.heights(stray));
        sim.plan.step(start, 1080, hole, || shown.clone());
        assert_eq!(
            (sim.plan.selects, sim.plan.prefetches),
            (n, p),
            "a stray arrival"
        );
        // One the selection wants, generated again. (The prefetch walks
        // every patch the selection does, so it is worked out again too.)
        let wanted = *sim.plan.wanted.iter().min().expect("something is wanted");
        sim.plan.take(sim.heights(wanted));
        sim.plan.step(start, 1080, hole, || shown.clone());
        assert_eq!(sim.plan.selects, n + 1, "a wanted arrival selected nothing");
        let p = sim.plan.prefetches;
        // One the prefetch walked and the selection does not want.
        let ahead = *sim
            .plan
            .ahead
            .iter()
            .filter(|k| !sim.plan.wanted.contains(k))
            .min()
            .expect("the prefetch walks more than is wanted");
        sim.plan.take(sim.heights(ahead));
        sim.plan.step(start, 1080, hole, || shown.clone());
        assert_eq!(sim.plan.selects, n + 1, "a prefetch arrival selected");
        assert_eq!(
            sim.plan.prefetches,
            p + 1,
            "a prefetch arrival did not prefetch"
        );
    }

    /// **The prefetch walks every patch a nearby eye selects** -- the
    /// promise [`ahead_view`] makes. By distance alone (no errors known, so
    /// every split is the split distance's or the width floor's), at the low
    /// flight's start and halfway, the patches the eye selects from 24
    /// blocks away in each of eight directions are all among the patches the
    /// prefetch walks from here, kept or split; and from a point a whole
    /// margin further on they are not, which is what makes the margin the
    /// thing tested.
    #[test]
    fn the_prefetch_walks_every_patch_a_nearby_eye_selects() {
        let view_at = |eye: [f64; 3]| FarView {
            radius: TEST_RADIUS,
            ..far_view_scaled(
                eye,
                1080,
                Some(voxel_hole([8.0, 120.0, 8.0])),
                FarQuality::High,
                SIM_QUAD_SCALE,
            )
            .unwrap()
        };
        let mut missed_far_off = 0;
        for eye in [[8.0, 120.0, 8.0], [240.0, 85.0, 75.0]] {
            let ahead = far::select_walk(&ahead_view(&view_at(eye)), |_| None);
            let walked: HashSet<PatchKey> = ahead.patches.into_iter().chain(ahead.split).collect();
            for (dx, dz) in [
                (1.0, 0.0),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (0.7, 0.7),
                (-0.7, 0.7),
                (0.7, -0.7),
                (-0.7, -0.7),
            ] {
                let near = [eye[0] + 24.0 * dx, eye[1], eye[2] + 24.0 * dz];
                for k in far::select(&view_at(near), |_| None) {
                    assert!(
                        walked.contains(&k),
                        "{k:?}, selected 24 blocks from {eye:?}, was not prefetched there"
                    );
                }
                let far_off = [eye[0] + 400.0 * dx, eye[1], eye[2] + 400.0 * dz];
                missed_far_off += far::select(&view_at(far_off), |_| None)
                    .into_iter()
                    .filter(|k| !walked.contains(k))
                    .count();
            }
        }
        assert!(
            missed_far_off > 0,
            "the prefetch held every patch even 400 blocks off: the margin tests nothing"
        );
    }

    /// **The prefetch waits behind what the eye wants**: the pool's workers
    /// take the urgent queue first, and a patch the prefetch asked for that
    /// the eye now wants moves to it.
    #[test]
    fn the_prefetch_waits_behind_what_the_eye_wants() {
        let (a, b, c) = (
            PatchKey::new(4, 0, 0),
            PatchKey::new(4, 1, 0),
            PatchKey::new(4, 2, 0),
        );
        let mut pool = PoolModel::new(1, 1);
        // The worker is busy with `a`; `b` and `c` wait for the prefetch.
        pool.apply(&Step {
            request: vec![a],
            prefetch: vec![b, c],
            ..Step::default()
        });
        // `c` is wanted now.
        pool.apply(&Step {
            promote: vec![c],
            ..Step::default()
        });
        assert_eq!(pool.tick(), vec![a]);
        assert_eq!(pool.tick(), vec![c], "the promoted patch did not go first");
        assert_eq!(pool.tick(), vec![b]);
        // And the plan asks so: a wanted patch already asked for by the
        // prefetch is promoted, not asked for twice.
        let (mut sim, start) = sim_at_start(PoolModel::new(1, 50));
        let first = sim.frame(start, Vec::new());
        assert!(!first.request.is_empty() && !first.prefetch.is_empty());
        assert!(
            first.request.iter().all(|k| !first.prefetch.contains(k)),
            "a patch was asked for urgently and for the prefetch at once"
        );
    }

    /// The real pool's queues: the urgent one first, a promoted prefetch
    /// at its back, each queue in the order asked; and a closed pool hands
    /// its workers nothing.
    #[test]
    fn the_pool_takes_the_urgent_queue_first() {
        let gen = WorldGen::new(1);
        let job = |x: i32| (0u64, gen.clone(), PatchKey::new(4, x, 0), None, None);
        let mut q = Queues::default();
        q.push(job(1), Urgency::Ahead);
        q.push(job(2), Urgency::Ahead);
        q.push(job(3), Urgency::Now);
        q.push(job(4), Urgency::Ahead);
        q.promote(PatchKey::new(4, 2, 0));
        q.promote(PatchKey::new(4, 9, 0));
        let order: Vec<i32> = std::iter::from_fn(|| q.take()).map(|j| j.2.x).collect();
        assert_eq!(order, vec![3, 2, 1, 4]);
        q.push(job(5), Urgency::Now);
        q.clear();
        assert!(q.take().is_none(), "clear left a job");
        let closed = (
            Mutex::new(Queues {
                closed: true,
                ..Queues::default()
            }),
            Condvar::new(),
        );
        assert!(
            next_job(&closed).is_none(),
            "a closed pool handed out a job"
        );
        let open = (Mutex::new(Queues::default()), Condvar::new());
        open.0.lock().unwrap().push(job(6), Urgency::Ahead);
        assert!(
            matches!(next_job(&open), Some(Work::Patch(j)) if j.2.x == 6),
            "the open pool's job"
        );
        // An envelope to work out goes before any patch.
        open.0
            .lock()
            .unwrap()
            .envelopes
            .push_back((0, gen, PatchKey::new(4, 7, 0)));
        assert!(matches!(next_job(&open), Some(Work::Envelope(_))));
    }

    /// **A patch the prefetch asked for and the eye now wants is promoted**,
    /// not asked for a second time; the plan then counts it as urgent.
    #[test]
    fn a_wanted_patch_the_prefetch_asked_for_is_promoted() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        // One the voxels do not draw (they are asked for in the prefetch's
        // queue, and left there): the finest of the rest.
        let k = *sim
            .plan
            .wanted
            .iter()
            .filter(|k| {
                !within(
                    sim.voxels.wanted,
                    k.origin().map(|o| o as f64),
                    k.size() as f64,
                )
            })
            .min()
            .expect("something outside the voxels' box is wanted");
        sim.plan.heights.remove(&k);
        sim.plan.in_flight.insert(k, Urgency::Ahead);
        sim.plan.reselect();
        let shown = sim.shown.clone();
        let step = sim.plan.step(start, 1080, sim.voxels, || shown.clone());
        assert_eq!(step.promote, vec![k], "not promoted");
        assert!(!step.request.contains(&k), "asked for twice");
        assert_eq!(sim.plan.in_flight.get(&k), Some(&Urgency::Now));
    }

    /// **When the voxels' box moves, the far terrain it hands back is
    /// already generated**: the patches its hole swallowed on the side it
    /// leaves are drawn on the frame of the move, and nothing is asked for
    /// urgently. The plan as it was drew that side a frame or more late,
    /// with nothing in its place (behind the eye on the low flight; in sight
    /// of anyone looking back).
    #[test]
    fn a_box_move_finds_what_it_hands_back_generated() {
        // x crosses 128 between these two eyes: the box moves +x by a
        // coarsest node.
        let (before, after) = ([127.0, 102.0, 44.0], [129.0, 102.0, 44.0]);
        let mut holes = HoleLag::new(before, 1000);
        let mut sim = Sim::at_scale(
            TEST_RADIUS,
            holes.wanted,
            PoolModel::new(4, 2),
            FAR_QUAD_SCALE,
        )
        .with_maps_bound();
        sim.settle(before);
        let old = sim.voxels.wanted;
        sim.voxels = holes.at(after);
        assert_eq!(holes.moves, 1, "the box did not move");
        let step = sim.frame(after, Vec::new());
        assert!(
            step.request.is_empty() && step.promote.is_empty(),
            "the move needed {:?} and {:?}",
            step.request,
            step.promote
        );
        assert_eq!(sim.shown, sim.exact(after), "the move drew late");
        // ...and the strip the box gained stands in as level 3 from that
        // frame (§9.11): the ring round the old box had it generated.
        let strip =
            standin_keys(sim.voxels, made_bound(&sim.gen)).expect("a strip across the ground only");
        assert!(!strip.is_empty(), "the move gained no strip");
        assert_eq!(
            sim.standin,
            strip.iter().copied().collect(),
            "the strip did not stand in on the frame of the move"
        );
        // Not vacuous: ground the old hole swallowed arrived.
        assert!(
            step.arrive
                .iter()
                .any(|k| (k.origin()[0] as f64) < old.min[0] + coarsest_node_blocks()),
            "nothing arrived on the side the box left: {:?}",
            step.arrive
        );
    }

    /// **The plan selects at the quad scale it is given** -- the game's
    /// ([`FAR_QUAD_SCALE`]) unless told another (`--far-quad-scale`, through
    /// [`FarStreaming::with_quad_scale`]): what it first asks for is what
    /// [`far_view_scaled`] at that scale selects, and a finer scale asks for
    /// more.
    #[test]
    fn the_plan_selects_at_its_quad_scale() {
        let eye = [8.0, 120.0, 8.0];
        let hole = voxel_hole(eye.map(|v| v as f32));
        let asked = |scale: Option<f64>| -> HashSet<PatchKey> {
            let mut plan = FarPlan::new(FarQuality::Medium, TEST_RADIUS);
            if let Some(scale) = scale {
                plan.quad_scale = scale;
            }
            let step = plan.step(eye, 1080, VoxelBox::settled(hole), HashSet::new);
            step.request.into_iter().collect()
        };
        let selected = |scale: f64| -> HashSet<PatchKey> {
            let view = FarView {
                radius: TEST_RADIUS,
                ..far_view_scaled(eye, 1080, Some(hole), FarQuality::Medium, scale).unwrap()
            };
            far::select(&view, |_| None).into_iter().collect()
        };
        assert_eq!(asked(None), selected(FAR_QUAD_SCALE), "the game's scale");
        assert_eq!(asked(Some(1.0)), selected(1.0), "a scale asked for");
        assert!(
            selected(1.0).len() > selected(FAR_QUAD_SCALE).len(),
            "the two scales select alike, and the test tells nothing"
        );
    }

    /// `--far-quad-scale` takes a number from 0.5 to 8 and refuses the rest:
    /// a typo must not be measured as some other scale.
    #[test]
    fn a_quad_scale_is_a_number_in_range_or_refused() {
        assert_eq!(parse_quad_scale("2.5"), Some(2.5));
        assert_eq!(parse_quad_scale("3"), Some(3.0));
        assert_eq!(parse_quad_scale("0.5"), Some(0.5));
        assert_eq!(parse_quad_scale("8"), Some(8.0));
        for wrong in ["", "x3", "3x", "0", "0.4", "8.5", "-2", "nan", "inf"] {
            assert_eq!(parse_quad_scale(wrong), None, "{wrong:?}");
        }
    }

    /// `Off` draws nothing beyond the voxels: everything shown leaves, and
    /// nothing is asked for -- nor stood in for a strip still loading.
    #[test]
    fn off_removes_everything_and_asks_for_nothing() {
        let mut plan = FarPlan::new(FarQuality::Off, TEST_RADIUS);
        let drawn: HashSet<PatchKey> = [
            PatchKey::new(3, 2, 2),
            PatchKey::new(3, 1, 5),
            PatchKey::new(4, 0, 0),
        ]
        .into();
        let step = plan.step([133.0, 101.0, 45.0], 1080, low_flight_move(), || {
            drawn.clone()
        });
        let mut sorted: Vec<_> = drawn.into_iter().collect();
        sorted.sort();
        assert_eq!(step.leave, sorted);
        assert!(step.request.is_empty() && step.prefetch.is_empty() && step.arrive.is_empty());
        assert!(
            step.standin_arrive.is_empty() && step.promote.is_empty(),
            "a stand-in"
        );
    }

    /// A patch asked for is not asked for again while it is generating, and
    /// the ones nearest the eye (finest levels) go first.
    #[test]
    fn requests_are_made_once_and_finest_first() {
        let (mut sim, start) = sim_at_start(PoolModel::new(4, 2));
        let step = sim.frame(start, Vec::new());
        assert!(!step.request.is_empty());
        for asked in [&step.request, &step.prefetch] {
            assert!(
                asked.windows(2).all(|w| w[0].level <= w[1].level),
                "not finest first"
            );
        }
        sim.plan.reselect();
        let again = sim.frame(start, Vec::new());
        let before: HashSet<_> = step.request.iter().chain(&step.prefetch).collect();
        assert!(
            again
                .request
                .iter()
                .chain(&again.prefetch)
                .all(|k| !before.contains(k)),
            "a patch still generating was asked for again"
        );
    }

    /// `far_plan_cost_report`'s flight, timed: what one `step` costs on the
    /// main thread (#398 §6.2). Not a check -- a machine's clock is not CI's:
    ///
    /// ```text
    /// cargo test --release -p cubara --bin cubara -- --ignored --nocapture far_plan_cost_report
    /// ```
    ///
    /// The game's radius, the low flight at 60 Hz for 600 frames, the pool
    /// modelled as 4 workers (the M3's `cores / 2`) at 2 frames a patch. The
    /// memo is warmed by a first, untimed flight so generation is not in the
    /// numbers.
    #[test]
    #[ignore = "a measurement, not a check: prints what the plan's step costs"]
    fn far_plan_cost_report() {
        let eyes = low_flight(600);
        let start = eyes[0];
        let hole = voxel_hole(start.map(|v| v as f32));
        let scale = std::env::var("FAR_PLAN_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(FAR_QUAD_SCALE);
        let game = |pool| Sim::at_scale(FAR_VIEW_RADIUS, hole, pool, scale);
        let mut sim = game(PoolModel::new(4, 2));
        sim.settle(start);
        sim.fly(&eyes);
        // The timed flight, from a fresh plan over the warm memo.
        let memo = std::mem::take(&mut sim.memo);
        let mut sim = game(PoolModel::new(4, 2));
        sim.memo = memo;
        sim.settle(start);
        let (selects_before, prefetches_before) = (sim.plan.selects, sim.plan.prefetches);
        let mut holes = HoleLag::new(start, 12);
        let mut times = Vec::new();
        for &eye in &eyes {
            sim.voxels = holes.at(eye);
            let finished = sim.pool.tick();
            for key in finished {
                let patch = sim.heights(key);
                sim.plan.take(patch);
            }
            let shown = &sim.shown;
            let t = std::time::Instant::now();
            let step = sim.plan.step(eye, 1080, sim.voxels, || shown.clone());
            times.push(t.elapsed());
            for key in &step.leave {
                sim.shown.remove(key);
            }
            sim.shown.extend(step.arrive.iter().copied());
            sim.pool.apply(&step);
        }
        let ms = |d: &std::time::Duration| d.as_secs_f64() * 1e3;
        let sum: f64 = times.iter().map(ms).sum();
        let mut sorted: Vec<f64> = times.iter().map(ms).collect();
        sorted.sort_by(f64::total_cmp);
        let p99 = sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)];
        println!(
            "FAR_PLAN_COST x{scale} frames {} sum {sum:.2} ms mean {:.4} ms p99 {p99:.3} ms \
             max {:.3} ms; selects {} prefetches {}; shown {}; held {}",
            times.len(),
            sum / times.len() as f64,
            sorted.last().unwrap(),
            sim.plan.selects - selects_before,
            sim.plan.prefetches - prefetches_before,
            sim.shown.len(),
            sim.plan.heights.len(),
        );
    }

    /// A patch taken in is not "settled" until a selection has seen it; and
    /// clearing forgets what was being generated.
    /// **How far the far terrain is drawn is the distance to its nearest
    /// gap** (issue #491, [`drawn_to`]): nothing while the ground at the eye
    /// is missing, the whole reach once every wanted patch is drawn or has a
    /// drawn patch over or under it -- and a patch missing far off costs
    /// only the distance beyond it, not all of it.
    #[test]
    fn the_far_terrain_is_drawn_as_far_as_its_nearest_gap() {
        let eye = [100.0, 80.0, 100.0];
        let radius = 50_000.0;
        let near = PatchKey::containing(2, 100, 100);
        let side = near.size();
        let beside = PatchKey::new(2, near.x + 1, near.z);
        let far_off = PatchKey::new(2, near.x + 40, near.z);
        let wanted = [near, beside, far_off];
        let set = |keys: &[PatchKey]| keys.iter().copied().collect::<HashSet<_>>();

        // Nothing wanted is no far terrain; nothing drawn is none at the eye.
        assert_eq!(drawn_to(&[], &set(&wanted), eye, radius), 0.0);
        assert_eq!(drawn_to(&wanted, &HashSet::new(), eye, radius), 0.0);
        // All of it drawn: the whole reach, exactly.
        assert_eq!(drawn_to(&wanted, &set(&wanted), eye, radius), radius);
        // The patch beside the eye's missing: as far as its near edge.
        let to_beside = (beside.origin()[0] as f64) - eye[0];
        assert_eq!(
            drawn_to(&wanted, &set(&[near, far_off]), eye, radius),
            to_beside
        );
        // The one far off missing: as far as that, not back to the voxels.
        let to_far_off = (far_off.origin()[0] as f64) - eye[0];
        assert_eq!(
            drawn_to(&wanted, &set(&[near, beside]), eye, radius),
            to_far_off
        );
        assert!(to_far_off > 30.0 * side as f64);
        // A coarser patch drawn over a missing one stands in for it, and so
        // do finer ones under it (#262's rule, `draw_set`).
        let parent = PatchKey::new(3, beside.x >> 1, beside.z >> 1);
        let child = beside.children()[0];
        for stand_in in [parent, child] {
            assert_eq!(
                drawn_to(&wanted, &set(&[near, far_off, stand_in]), eye, radius),
                radius,
                "{stand_in:?} draws the ground of {beside:?}"
            );
        }
    }

    /// **A plan that has not begun is drawn nowhere beyond the voxels**
    /// (issue #491): what `NodeStreaming::fog_reach` reads at a cold start,
    /// with the far terrain off, and in a new world. A settled one is drawn
    /// to its radius (`a_settled_plan_shows_the_exact_selection`).
    #[test]
    fn a_cold_plan_is_drawn_nowhere_beyond_the_voxels() {
        let (mut sim, start) = sim_at_start(PoolModel::new(4, 2));
        assert_eq!(sim.plan.drawn_to, 0.0, "before the first selection");
        sim.frame(start, Vec::new());
        // Asked for, none generated: the nearest gap is the first patch
        // past the voxels' box, so the land ends at the voxels' edge.
        let edge = (crate::streaming::render_radius_chunks() * 16) as f32;
        assert!(
            sim.plan.drawn_to <= f64::from(edge),
            "{}",
            sim.plan.drawn_to
        );
        assert_eq!(crate::streaming::drawn_reach(edge, sim.plan.drawn_to), edge);
        // The far terrain off: nothing wanted, nothing drawn.
        sim.plan.drawn_to = 1.0;
        sim.plan.quality = FarQuality::Off;
        sim.plan.reselect();
        sim.frame(start, Vec::new());
        assert_eq!(sim.plan.drawn_to, 0.0, "off");
        sim.plan.drawn_to = 1.0;
        sim.plan.clear();
        assert_eq!(sim.plan.drawn_to, 0.0, "a new world");
    }

    #[test]
    fn settled_means_nothing_generating_and_nothing_unseen() {
        let (mut sim, start) = sim_at_start(PoolModel::new(4, 2));
        let step = sim.frame(start, Vec::new());
        assert!(!sim.plan.settled(), "patches are generating");
        sim.plan.clear();
        assert!(sim.plan.settled(), "clear kept what was generating");
        // A wanted patch arriving, which no selection has seen yet.
        sim.plan.wanted.insert(step.request[0]);
        let patch = sim.heights(step.request[0]);
        sim.plan.take(patch);
        assert!(!sim.plan.settled(), "an arrival no selection has seen");
        // A patch the prefetch walked, arriving: its error may split more
        // of what the prefetch walks, so not settled until it has seen it.
        sim.plan.clear();
        let ahead = step.prefetch[0];
        sim.plan.ahead.insert(ahead);
        let patch = sim.heights(ahead);
        sim.plan.take(patch);
        assert!(
            !sim.plan.settled(),
            "a prefetch arrival no prefetch has seen"
        );
    }

    /// Patches nothing wants any more are dropped: after moving far away and
    /// settling, the plan holds the exact selection's patches, their
    /// ancestors and what the prefetch walked -- not everything it ever
    /// generated.
    #[test]
    fn what_is_no_longer_wanted_is_dropped() {
        let (mut sim, start) = sim_at_start(PoolModel::instant());
        sim.settle(start);
        let there = [start[0] + 3_000.0, start[1], start[2] + 900.0];
        sim.voxels = VoxelBox::settled(voxel_hole(there.map(|v| v as f32)));
        sim.settle(there);
        assert_eq!(sim.shown, sim.exact(there));
        let ever = sim.memo.borrow().len();
        assert!(
            sim.plan.heights.len() < ever,
            "{} held of {ever} generated: nothing was dropped",
            sim.plan.heights.len()
        );
        assert!(sim.shown.iter().all(|k| sim.plan.heights.contains_key(k)));
    }

    /// #262's rule, seen from the renderer: nothing is taken away before what
    /// replaces it exists. Flown through the modelled pool (4 workers, 2
    /// frames a patch), so patches do arrive late and `draw_set` has to hold
    /// the old ones; `fly` asserts the coverage on every frame.
    #[test]
    fn drawn_ground_stays_covered_while_flying() {
        let (mut sim, start) = sim_at_start(PoolModel::new(4, 2));
        sim.settle(start);
        sim.check_coverage = true;
        // Six seconds: over the gentle land a world starts on since #357, three
        // of them changed the drawn set only twice.
        let eyes = low_flight(360);
        let shown = sim.fly(&eyes);
        // Not vacuous: the drawn set really changed while flying.
        let changes: Vec<usize> = (1..shown.len())
            .filter(|&f| shown[f] != shown[f - 1])
            .collect();
        println!("what is shown changed at the frames {changes:?}");
        let changes = changes.len();
        assert!(changes >= 3, "only {changes} frames changed what is shown");
    }

    /// **What the far terrain asks of the main thread, frame by frame, along
    /// the gate's four flights** (issue #454: rare frames of 17-34 ms, and
    /// which main-thread work grows with a burst). GPU-free, at the game's
    /// radius, quad scale and screen height (`bench::DEFAULT_SIZE`'s 1080):
    /// the flight's eye at 60 frames a second, the voxels' box handed over 12
    /// frames after each move ([`HoleLag`]), and a pool of two and a half
    /// workers a frame a patch (rounded down) for each of the pool's real
    /// ones on the M3 ([`ThreadBudget::for_cores`]`(8).far`, #454) -- a
    /// real worker's rate at the 6-9 ms a patch #398 step 1 measured, which
    /// a model with whole frames can only give as more workers (it was 10
    /// for the 4 workers `Pool::new` took on its own before the budget;
    /// [`far_patch_latency_report`] times every patch instead). Per frame: the patches taken, asked
    /// for, uploaded (with their faces' bytes) and freed, the plan's own
    /// time ([`FarPlan::step`], the selection and the prefetch) and the time
    /// the uploads' faces take to build (`to_far_faces`/`standin_faces`, the
    /// CPU half of `FarStreaming::update`'s upload; the GPU write is not
    /// here). The start is settled first, as the bench does. Prints the
    /// worst frame of each; asserts nothing.
    #[test]
    #[ignore = "generates every patch four flights select at the game's radius: cargo test -p cubara --release far_burst_report -- --ignored --nocapture"]
    fn far_burst_report() {
        use crate::flight::{eye_at, gate_flights, Flight, FLY_SPEED};
        use std::time::Instant;

        /// The worst of one quantity, and when.
        #[derive(Clone, Copy, Default)]
        struct Worst {
            value: f64,
            t: f32,
        }
        impl Worst {
            fn offer(&mut self, value: f64, t: f32) {
                if value > self.value {
                    *self = Worst { value, t };
                }
            }
        }
        impl std::fmt::Display for Worst {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{:.0} (t {:.2} s)", self.value, self.t)
            }
        }

        let seed = cubara_world::World::new().seed();
        let flights = gate_flights(&WorldGen::new(seed));
        for (name, start, look, seconds) in flights {
            let flight = Flight {
                hour: None,
                start,
                look,
                speed: FLY_SPEED,
                seconds,
                fps: 60,
                every: 1.0,
                size: (1, 1),
                quality: FarQuality::High,
                far_quad_scale: FAR_QUAD_SCALE,
                far_trees: true,
                morph: true,
                transition: cubara_render::Transition::Morph,
                swap_fade: cubara_render::FADE,
                rings: crate::ring_schedule::Rings::GAME,
            };
            let frames = (seconds * 60.0) as u32;
            let eye = |f: u32| eye_at(&flight, f as f32 / 60.0).map(f64::from);
            let mut holes = HoleLag::new(eye(0), 12);
            let mut sim = Sim::at_scale(
                FAR_VIEW_RADIUS,
                holes.wanted,
                PoolModel::new(ThreadBudget::for_cores(8).far * 5 / 2, 1),
                FAR_QUAD_SCALE,
            );
            sim.settle(eye(0));
            let (mut arrivals, mut asks, mut inserts, mut mb, mut freed) = (
                Worst::default(),
                Worst::default(),
                Worst::default(),
                Worst::default(),
                Worst::default(),
            );
            let (mut plan_ms, mut faces_ms, mut both_ms, mut heights) = (
                Worst::default(),
                Worst::default(),
                Worst::default(),
                Worst::default(),
            );
            // The uploads as `FarStreaming` keeps them now (#454): made
            // ready where the patch is generated -- here outside the clock,
            // as the pool's work -- and only looked up on the main thread.
            let (mut uploads, mut now_ms) = (Uploads::default(), Worst::default());
            let mut standin_worst = Worst::default();
            // The start's patches came through the pool in the game too.
            for (&key, patch) in &sim.plan.heights {
                uploads.keep(key, prepare_patch(patch));
            }
            let (mut busy, mut total_inserts, mut steps) = (0u32, 0u64, 0u32);
            for f in 1..=frames {
                let t = f as f32 / 60.0;
                sim.voxels = holes.at(eye(f));
                let done = sim.pool.tick();
                arrivals.offer(done.len() as f64, t);
                // The pool's work, not the main thread's: generated here,
                // outside the clock, and taken as `update` takes it.
                for key in done {
                    let patch = sim.heights(key);
                    uploads.keep(key, prepare_patch(&patch));
                    sim.plan.take(patch);
                }
                let shown = &sim.shown;
                let began = Instant::now();
                let step = sim.plan.step(eye(f), 1080, sim.voxels, || shown.clone());
                let planned = began.elapsed().as_secs_f64() * 1000.0;
                // The CPU half of the uploads as it was: every patch's
                // faces made ready here ([`prepare_patch`]: converted,
                // sorted, packed, walked for culling).
                let began = Instant::now();
                let mut faces = 0usize;
                for key in &step.arrive {
                    if let Some(p) = sim.plan.patch(*key) {
                        faces += std::hint::black_box(prepare_patch(p)).faces();
                    }
                }
                let standin_began = Instant::now();
                if let Some(strip) = step.standin_box {
                    for key in &step.standin_arrive {
                        if let Some(p) = sim.plan.patch(*key) {
                            let cut = standin_faces(p, strip);
                            let prepared = PreparedPatch::of(to_far_patch(p, &cut));
                            faces += std::hint::black_box(prepared).faces();
                        }
                    }
                }
                let standin_ms = standin_began.elapsed().as_secs_f64() * 1000.0;
                standin_worst.offer(standin_ms, t);
                let built = began.elapsed().as_secs_f64() * 1000.0;
                // And now: the arrivals' uploads looked up, the plan's
                // dropped patches' uploads dropped; the stand-in, cut to the
                // strip as it is shown, is still made ready here.
                let began = Instant::now();
                uploads.follow(&sim.plan);
                for key in &step.arrive {
                    if let Some(p) = sim.plan.patch(*key) {
                        std::hint::black_box(uploads.of(*key, p));
                    }
                }
                now_ms.offer(began.elapsed().as_secs_f64() * 1000.0 + standin_ms, t);
                let n_in = step.arrive.len() + step.standin_arrive.len();
                asks.offer(
                    (step.request.len() + step.prefetch.len() + step.promote.len()) as f64,
                    t,
                );
                inserts.offer(n_in as f64, t);
                mb.offer(
                    (faces * std::mem::size_of::<FarFace>()) as f64 / (1024.0 * 1024.0),
                    t,
                );
                freed.offer((step.leave.len() + step.standin_leave.len()) as f64, t);
                plan_ms.offer(planned, t);
                faces_ms.offer(built, t);
                both_ms.offer(planned + built, t);
                heights.offer(sim.plan.heights.len() as f64, t);
                busy += u32::from(n_in > 0);
                total_inserts += n_in as u64;
                steps += u32::from(step != Step::default());
                sim.apply(&step);
            }
            println!(
                "FAR {name} ({seconds} s, {frames} frames, {steps} that changed something, {busy} \
                 that uploaded, {total_inserts} patches uploaded): per frame, worst: patches \
                 taken {arrivals}, asked {asks}, uploaded {inserts}, their faces {:.2} MB (t \
                 {:.2} s), freed {freed}; the plan {:.2} ms (t {:.2} s), the uploads made \
                 ready here {:.2} ms (t {:.2} s), both {:.2} ms (t {:.2} s); patches held \
                 {heights}; NOW (made ready by the workers, #454) the uploads' main-thread \
                 work {:.2} ms (t {:.2} s), of which the strip's stand-in, cut as it is shown, at \
                 most {:.2} ms (t {:.2} s); {} made ready here after all",
                mb.value,
                mb.t,
                plan_ms.value,
                plan_ms.t,
                faces_ms.value,
                faces_ms.t,
                both_ms.value,
                both_ms.t,
                now_ms.value,
                now_ms.t,
                standin_worst.value,
                standin_worst.t,
                uploads.made_here,
            );
        }
    }

    /// The far pool in time rather than whole frames, for
    /// [`far_patch_latency_report`]: `free.len()` workers over the pool's
    /// two queues ([`Queues`]), each taking the oldest urgent patch, else
    /// the oldest prefetch, the moment it is free, and taking as long as
    /// the patch's measured generation. Times in ms from the flight's start.
    struct TimedPool {
        free: Vec<f64>,
        now: VecDeque<PatchKey>,
        ahead: VecDeque<PatchKey>,
        busy: Vec<(PatchKey, f64)>,
        /// The frame each patch wanted now was first asked for (or promoted)
        /// in: its latency runs from there.
        wanted_since: HashMap<PatchKey, u32>,
        /// The same for each patch the prefetch asked for and nothing has
        /// wanted now yet.
        ahead_since: HashMap<PatchKey, u32>,
    }

    impl TimedPool {
        fn new(workers: usize) -> Self {
            Self {
                free: vec![0.0; workers],
                now: VecDeque::new(),
                ahead: VecDeque::new(),
                busy: Vec::new(),
                wanted_since: HashMap::new(),
                ahead_since: HashMap::new(),
            }
        }

        /// What a [`Step`] asks of the pool in frame `frame`, as
        /// [`FarStreaming::update`] asks it of [`Pool`].
        fn apply(&mut self, step: &Step, frame: u32) {
            for key in &step.promote {
                if let Some(at) = self.ahead.iter().position(|k| k == key) {
                    self.ahead.remove(at);
                    self.now.push_back(*key);
                }
                self.ahead_since.remove(key);
                self.wanted_since.entry(*key).or_insert(frame);
            }
            for key in &step.request {
                self.now.push_back(*key);
                self.wanted_since.entry(*key).or_insert(frame);
            }
            for key in &step.prefetch {
                self.ahead.push_back(*key);
                self.ahead_since.entry(*key).or_insert(frame);
            }
        }

        /// The workers from `from` to `until`: each, once free, takes the
        /// next patch and is busy for its `cost`.
        fn run(&mut self, from: f64, until: f64, mut cost: impl FnMut(PatchKey) -> f64) {
            for f in &mut self.free {
                *f = f.max(from);
            }
            loop {
                let (w, at) = self
                    .free
                    .iter()
                    .copied()
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .expect("a worker");
                if at >= until {
                    return;
                }
                let Some(key) = self.now.pop_front().or_else(|| self.ahead.pop_front()) else {
                    return;
                };
                self.free[w] = at + cost(key);
                self.busy.push((key, self.free[w]));
            }
        }

        /// The patches finished by `t`, taken.
        fn take(&mut self, t: f64) -> Vec<PatchKey> {
            let (done, busy): (Vec<_>, Vec<_>) = self.busy.drain(..).partition(|b| b.1 <= t);
            self.busy = busy;
            done.into_iter().map(|(k, _)| k).collect()
        }
    }

    /// **How long the far terrain's patches wait for the pool along the
    /// gate's four flights, at each pool size the thread budget gives and
    /// the pool took before it** (issue #454: the pools shared out one
    /// budget of threads, the far terrain's became smaller). GPU-free, as
    /// [`far_burst_report`] flies them (the game's radius, quad scale and
    /// 1,080 rows; the voxels' box 12 frames behind each move), but with a
    /// pool in time ([`TimedPool`]) whose every patch takes its own measured
    /// generation (`far::generate` on this thread, once per patch, the times
    /// shared by every pool size so they differ in nothing else). Prints,
    /// per flight and size, the latency of every patch the selection wanted
    /// now -- from the frame it was asked for (or promoted from the
    /// prefetch) to the frame it was taken -- and the generation work the
    /// flight asked of the pool. The start is settled first. Asserts
    /// nothing.
    #[test]
    #[ignore = "generates every patch four flights select at the game's radius: cargo test -p cubara --release far_patch_latency_report -- --ignored --nocapture"]
    fn far_patch_latency_report() {
        use crate::flight::{eye_at, gate_flights, Flight, FLY_SPEED};
        use std::time::Instant;
        const FRAME_MS: f64 = 1000.0 / 60.0;

        // The far workers the budget gives the M3's 8 hardware threads and
        // the Linux laptop's 12, what `Pool::new` took on its own before it
        // (half the hardware threads), and the fewest a pool can have.
        let models = [
            ("budget at 8 threads", ThreadBudget::for_cores(8).far),
            ("before at 8 threads", 4),
            ("budget at 12 threads", ThreadBudget::for_cores(12).far),
            ("before at 12 threads", 6),
            ("the fewest", 1),
        ];
        let seed = cubara_world::World::new().seed();
        let flights = gate_flights(&WorldGen::new(seed));
        // Each patch's generation on this thread, measured once, and the
        // heights it made, handed from one replay's `Sim` to the next.
        let mut costs: HashMap<PatchKey, f64> = HashMap::new();
        let mut generated: HashMap<PatchKey, PatchHeights> = HashMap::new();
        for (name, start, look, seconds) in flights {
            for (model, workers) in models {
                let flight = Flight {
                    hour: None,
                    start,
                    look,
                    speed: FLY_SPEED,
                    seconds,
                    fps: 60,
                    every: 1.0,
                    size: (1, 1),
                    quality: FarQuality::High,
                    far_quad_scale: FAR_QUAD_SCALE,
                    far_trees: true,
                    morph: true,
                    transition: cubara_render::Transition::Morph,
                    swap_fade: cubara_render::FADE,
                    rings: crate::ring_schedule::Rings::GAME,
                };
                let frames = (seconds * 60.0) as u32;
                let eye = |f: u32| eye_at(&flight, f as f32 / 60.0).map(f64::from);
                let mut holes = HoleLag::new(eye(0), 12);
                let mut sim = Sim::at_scale(
                    FAR_VIEW_RADIUS,
                    holes.wanted,
                    PoolModel::instant(),
                    FAR_QUAD_SCALE,
                );
                std::mem::swap(&mut *sim.memo.borrow_mut(), &mut generated);
                // The start's patches, generated here the first time a
                // flight is replayed: what the pool has to do before the
                // first frame of a game, or after a quality change (one
                // thread's time; the pool shares it out).
                let (known, began) = (sim.memo.borrow().len(), Instant::now());
                sim.settle(eye(0));
                let start_patches = sim.memo.borrow().len() - known;
                let start_ms = began.elapsed().as_secs_f64() * 1000.0;
                let mut pool = TimedPool::new(workers);
                let (mut latencies, mut jobs, mut work) = (Vec::new(), 0u32, 0.0f64);
                let (mut ahead_lat, mut prefetched) = (Vec::new(), 0usize);
                for f in 1..=frames {
                    let t = f64::from(f) * FRAME_MS;
                    sim.voxels = holes.at(eye(f));
                    for key in pool.take(t) {
                        if let Some(since) = pool.wanted_since.remove(&key) {
                            latencies.push(u64::from(f - since));
                        }
                        if let Some(since) = pool.ahead_since.remove(&key) {
                            ahead_lat.push(u64::from(f - since));
                        }
                        let patch = sim.heights(key);
                        sim.plan.take(patch);
                    }
                    let shown = &sim.shown;
                    let step = sim.plan.step(eye(f), 1080, sim.voxels, || shown.clone());
                    sim.apply(&step);
                    // The frame-quantized model `Sim` carries is not this
                    // one: forget what was asked of it.
                    sim.pool.flush();
                    prefetched += step.prefetch.len();
                    pool.apply(&step, f);
                    pool.run(t, t + FRAME_MS, |key| {
                        let ms = *costs.entry(key).or_insert_with(|| {
                            let began = Instant::now();
                            let patch = far::generate(&sim.gen, key);
                            let ms = began.elapsed().as_secs_f64() * 1000.0;
                            sim.memo.borrow_mut().entry(key).or_insert(patch);
                            ms
                        });
                        jobs += 1;
                        work += ms;
                        ms
                    });
                }
                std::mem::swap(&mut *sim.memo.borrow_mut(), &mut generated);
                // A patch still waiting when the flight ends has waited at
                // least this long: counted, so a slower pool's backlog is not
                // left out of its own latency.
                let waiting = pool.wanted_since.len();
                latencies.extend(
                    pool.wanted_since
                        .values()
                        .map(|&since| u64::from(frames + 1 - since)),
                );
                let ahead_waiting = pool.ahead_since.len();
                ahead_lat.extend(
                    pool.ahead_since
                        .values()
                        .map(|&since| u64::from(frames + 1 - since)),
                );
                // The latency in frames, through the bench's own quantiles.
                let lag = crate::flight::SwapLagStats::of(&latencies, 60.0, FLY_SPEED);
                let ahead = crate::flight::SwapLagStats::of(&ahead_lat, 60.0, FLY_SPEED);
                println!(
                    "FAR LATENCY {name}, {model} ({workers} far workers): {} patches wanted \
                     now ({waiting} still waiting at the end, counted to it), p50/p90/p99/max \
                     {:.0}/{:.0}/{:.0}/{:.0} ms; {prefetched} prefetched, {} taken before \
                     anything wanted them ({ahead_waiting} still waiting), p50/p90/p99/max \
                     {:.0}/{:.0}/{:.0}/{:.0} ms; {jobs} patches generated, {:.0} ms of work, \
                     {:.2} ms a patch, {:.0} ms per second of flight; the start {start_patches} \
                     patches, {start_ms:.0} ms on one thread",
                    lag.count,
                    lag.p50_ms,
                    lag.p90_ms,
                    lag.p99_ms,
                    lag.max_ms,
                    ahead.count,
                    ahead.p50_ms,
                    ahead.p90_ms,
                    ahead.p99_ms,
                    ahead.max_ms,
                    work,
                    work / f64::from(jobs.max(1)),
                    work / f64::from(seconds),
                );
            }
        }
    }

    /// The voxels' drawn top in the level-3 cell of the box's edge that
    /// holds the column `(x, z)`: one above the highest block row the cell
    /// draws solid (`World::certainly_solid_at_v`, the voxels' own rule --
    /// a cave row under the top leaves the top where it is; a top row a
    /// cave has opened lowers it).
    fn edge_cell_top(world: &cubara_world::World, x: i32, z: i32) -> i32 {
        let level = far::FINEST_LEVEL;
        let w = 1i32 << level;
        let cell = world.cell_ground(x.div_euclid(w) * w, z.div_euclid(w) * w, w);
        (cell.top - 64..=cell.top)
            .rev()
            .find(|&y| world.certainly_solid_at_v(y, level, &cell))
            .map_or(cell.top - 64, |y| y + 1)
    }

    /// **The seam to the voxels is closed on every side of their box**, at
    /// any distance and any height (`cubara_render::far::place`, the join of
    /// `docs/PROPOSAL_FAR_VIEW.md` §3.4). A line of sight from an eye in the
    /// box that crosses one of its sides between the voxels' ground just
    /// inside and the far terrain's top just outside must meet a far face
    /// standing on that side and facing in -- the first ring of tops inside
    /// folded into a skirt, or the wall between the quads on either side.
    /// Without one it passes under the far terrain's surface, which has no
    /// underside: sky, or the far terrain's inside, in a line along the box
    /// (the static pinholes the 2026-11-27 tour looked for here).
    ///
    /// Against the ground the voxels actually draw at the edge (level 3's
    /// cells, `edge_cell_top`), not the far terrain's idea of it, for the
    /// game's own box, view and quad scale, at the tour's stands and on the
    /// steepest ground near the highest peak; every block column of all
    /// four sides.
    ///
    /// Over water both sides are compared at the water, because neither the
    /// far terrain nor an eye above it has a seabed there. (The seam was
    /// also looked at from 60 over, 400 over and 5 under the surface at two
    /// places, drawn into a colour that occurs nowhere: no pixel of nothing.)
    #[test]
    fn the_far_terrain_closes_the_seam_to_the_voxels_on_every_side() {
        use cubara_render::far::{hidden_height, lowest_over, patch_box, place, QUAD_INDICES};
        use glam::Vec3;
        let world = crate::lands::the_games_world();
        let gen = world.worldgen().fresh();
        // (x, z) of the stand, the eye a player's standing one: the twelve
        // places of the 2026-11-27 player-view tour (spawn, the highest peak
        // and the foot of its steepest face, the largest cliff, the densest
        // forest and its edge, the flattest plain, the largest pit's rim, the
        // deepest valley, the highest ridge, the owner's spot, a pit under a
        // tree).
        let stands = [
            (0, 0),
            (-961, -3336),
            (-887, -3138),
            (1752, -552),
            (3298, -2154),
            (3360, 3834),
            (176, -1008),
            (328, 59),
            (-816, -3616),
            (-3072, -3232),
            (5376, 3408),
            (334, -253),
        ];
        let (mut columns, mut needed, mut skirted) = (0usize, 0usize, 0usize);
        let mut open: Vec<String> = Vec::new();
        // The gate's screen and the owner's fullscreen one: the far quads at
        // the box's side are sized by the screen's rows.
        for ((sx, sz), rows) in stands.into_iter().flat_map(|s| [(s, 1080), (s, 1846)]) {
            let eye = [
                sx as f64 + 0.5,
                gen.column_top(sx, sz) as f64 + 2.62,
                sz as f64 + 0.5,
            ];
            let hole = voxel_hole(eye.map(|v| v as f32));
            let view = far_view_scaled(eye, rows, Some(hole), FarQuality::High, FAR_QUAD_SCALE)
                .expect("High draws");
            // Only the patches over the box's sides, and what they split from.
            let touches = |k: PatchKey| {
                let [ox, oz] = k.origin().map(|v| v as f64);
                let size = k.size() as f64;
                let (x0, x1, z0, z1) = (ox, ox + size, oz, oz + size);
                let over = |lo: f64, hi: f64, v: f64| lo <= v && v <= hi;
                let in_x = x0 <= hole.max[0] && x1 >= hole.min[0];
                let in_z = z0 <= hole.max[2] && z1 >= hole.min[2];
                (in_z && (over(x0, x1, hole.min[0]) || over(x0, x1, hole.max[0])))
                    || (in_x && (over(z0, z1, hole.min[2]) || over(z0, z1, hole.max[2])))
            };
            let mut have = HashMap::new();
            let keys = far::build_where(&gen, &view, None, &mut have, touches);
            let patches: Vec<&PatchHeights> = keys.iter().map(|k| &have[k]).collect();
            let faces: Vec<Vec<FarFace>> = patches.iter().map(|p| to_far_faces(p)).collect();
            let fps: Vec<FarPatch<'_>> = patches
                .iter()
                .zip(&faces)
                .map(|(p, f)| to_far_patch(p, f))
                .collect();
            let (min, max) = (
                Vec3::from(hole.min.map(|v| v as f32)),
                Vec3::from(hole.max.map(|v| v as f32)),
            );
            let boxes: Vec<_> = fps.iter().map(|p| Some(patch_box(p))).collect();
            let eye_v = Vec3::from(eye.map(|v| v as f32));
            let hole_box = cubara_render::Aabb { min, max };
            let hidden = hidden_height(min, max, eye_v, lowest_over(&boxes, &hole_box));
            // Every far triangle that lies in a side's plane facing into the
            // box, as (side, its corners as (along, y)).
            let mut on_sides: Vec<(usize, [[f32; 2]; 3])> = Vec::new();
            for p in &fps {
                let placement = ([p.origin[0] as f32, p.origin[1] as f32], p.quad, p.skirt);
                for f in p.faces {
                    let c = f
                        .corners()
                        .map(|v| place(&v, placement, Some((min, max)), hidden));
                    for t in QUAD_INDICES.chunks(3) {
                        let t = [c[t[0] as usize], c[t[1] as usize], c[t[2] as usize]];
                        let n = (t[1] - t[0]).cross(t[2] - t[0]);
                        // Sides: x = min (in: +x), x = max (in: -x), z = min, z = max.
                        for (side, axis, at, inward) in [
                            (0, 0, min.x, 1.0f32),
                            (1, 0, max.x, -1.0),
                            (2, 2, min.z, 1.0),
                            (3, 2, max.z, -1.0),
                        ] {
                            if t.iter().all(|v| v[axis] == at) && n[axis] * inward > 0.0 {
                                let along = 2 - axis;
                                on_sides.push((side, t.map(|v| [v[along], v.y])));
                            }
                        }
                    }
                }
            }
            // The heights a triangle on a side covers over `along`, if any.
            let cut = |t: &[[f32; 2]; 3], along: f32| -> Option<(f32, f32)> {
                let mut ys = Vec::new();
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
                    if along < lo || along > hi {
                        continue;
                    }
                    if a[0] == b[0] {
                        ys.extend([a[1], b[1]]);
                    } else {
                        ys.push(a[1] + (b[1] - a[1]) * (along - a[0]) / (b[0] - a[0]));
                    }
                }
                let foot = ys.iter().copied().fold(f32::MAX, f32::min);
                let top = ys.iter().copied().fold(f32::MIN, f32::max);
                (!ys.is_empty()).then_some((foot, top))
            };
            // Where the far terrain stands over a column (its water, else its
            // top), from the patch holding it.
            let far_top = |x: i64, z: i64| {
                patches.iter().find_map(|p| {
                    let [ox, oz] = p.key.origin();
                    let (q, n) = (p.key.quad(), p.key.size());
                    ((ox..ox + n).contains(&x) && (oz..oz + n).contains(&z))
                        .then(|| p.stands(((x - ox) / q) as i32, ((z - oz) / q) as i32).0)
                })
            };
            for (side, axis, at, inward) in [
                (0usize, 0usize, hole.min[0] as i64, 1i64),
                (1, 0, hole.max[0] as i64, -1),
                (2, 2, hole.min[2] as i64, 1),
                (3, 2, hole.max[2] as i64, -1),
            ] {
                let (lo, hi) = if axis == 0 {
                    (hole.min[2] as i64, hole.max[2] as i64)
                } else {
                    (hole.min[0] as i64, hole.max[0] as i64)
                };
                for a in lo..hi {
                    // The column just inside (the voxels') and just outside.
                    let inside = if inward > 0 { at } else { at - 1 };
                    let outside = if inward > 0 { at - 1 } else { at };
                    let (ix, iz, ox, oz) = if axis == 0 {
                        (inside, a, outside, a)
                    } else {
                        (a, inside, a, outside)
                    };
                    // What is drawn, not the ground under it: the voxels'
                    // top or their water's, the far terrain's quad where it
                    // stands (`PatchHeights::stands`: water, else its top).
                    let voxels = {
                        let ground = edge_cell_top(&world, ix as i32, iz as i32);
                        gen.column(ix as i32, iz as i32)
                            .water_top
                            .map_or(ground, |w| ground.max(w))
                    };
                    let far = far_top(ox, oz).expect("the far terrain reaches the box");
                    columns += 1;
                    if far <= voxels {
                        continue;
                    }
                    needed += 1;
                    // The faces over this column, merged from the top down.
                    let mid = a as f32 + 0.5;
                    let mut spans: Vec<(f32, f32)> = on_sides
                        .iter()
                        .filter(|s| s.0 == side)
                        .filter_map(|s| cut(&s.1, mid))
                        .collect();
                    spans.sort_by(|x, y| y.1.total_cmp(&x.1));
                    let mut reach = far as f32;
                    for (foot, top) in spans {
                        if top >= reach {
                            reach = reach.min(foot);
                        }
                    }
                    if reach > voxels as f32 {
                        open.push(format!(
                            "stand ({sx}, {sz}) at {rows} rows, side {side}, column {a} ({} from the \
                             corner): the far terrain stands at {far} outside and the voxels at \
                             {voxels} inside, but the faces on the side reach down only to {reach}",
                            (a - lo).min(hi - 1 - a)
                        ));
                    }
                    // The far terrain's own top over the edge cell, where a
                    // patch reaches over the side: above the voxels, only
                    // the folded first ring can close the seam there.
                    if far_top(ix, iz).is_some_and(|inner| inner > voxels) {
                        skirted += 1;
                    }
                }
            }
        }
        println!("{columns} columns, {needed} with the far terrain higher, {skirted} closed by the skirt");
        for o in open.iter().take(20) {
            println!("OPEN {o}");
        }
        assert!(
            open.is_empty(),
            "{} columns of the seam are open",
            open.len()
        );
        // Not vacuous: the join had work to do, and the skirt did some of it.
        assert!(
            needed > 1_000,
            "only {needed} columns needed the seam closed"
        );
        assert!(skirted > 500, "only {skirted} columns needed the skirt");
    }

    /// Issue #478's rule for which drawn patch stands in: one the selection
    /// does not want and has nothing wanted over it (drawn for its finer
    /// ones, late), all of it; one with ground in a strip the far terrain
    /// still draws itself, its quads there; and nothing at rest -- a late
    /// merge's finer patches included, and every patch once the far terrain
    /// is holed at the box the voxels want.
    #[test]
    fn a_drawn_patch_stands_in_only_for_something_finer_that_is_late() {
        let box_of = |x0: f64, x1: f64| Hole {
            min: [x0, -512.0, -1024.0],
            max: [x1, 512.0, 1024.0],
        };
        let rest = VoxelBox::settled(box_of(-1024.0, 1024.0));
        let moved = VoxelBox {
            wanted: box_of(-896.0, 1152.0),
            drawn: box_of(-896.0, 1024.0),
        };
        // Level 4: patches of 512 blocks, quads of 16. This one is x 1024
        // to 1536, z 0 to 512: the strip is its quads 0 to 7 along x.
        let beside = PatchKey::new(4, 2, 0);
        let parent = PatchKey::new(5, 1, 0);
        let far_off = PatchKey::new(4, 6, 0);
        let wanted: HashSet<PatchKey> = [beside, far_off].into_iter().collect();
        let at =
            |key, wanted: &HashSet<PatchKey>, hole, voxels| stands_in(key, wanted, hole, voxels);
        // At rest: nothing.
        assert_eq!(at(beside, &wanted, rest.drawn, rest), None);
        // The box moved, the far terrain still holed at what is drawn.
        let strip = at(beside, &wanted, moved.drawn, moved);
        assert_eq!(strip, Some(StandsIn::Strip(moved)));
        assert_eq!(at(far_off, &wanted, moved.drawn, moved), None);
        let how = strip.unwrap();
        for j in [0, 31] {
            assert!(how.raises(beside, 0, j) && how.raises(beside, 7, j));
            assert!(!how.raises(beside, 8, j) && !how.raises(beside, 31, j));
        }
        // The level-3 stand-in took the strip: holed at the wanted box.
        assert_eq!(at(beside, &wanted, moved.wanted, moved), None);
        // Drawn for its finer patches: all of it that is the far terrain's
        // own ground. This one is x 1024 to 2048, quads of 32: beside the
        // box at rest, its quads 0 to 3 along x in the strip once it moved.
        let late = at(parent, &wanted, rest.drawn, rest);
        assert_eq!(late, Some(StandsIn::Finer(None)));
        assert!(late.unwrap().raises(parent, 0, 0) && late.unwrap().raises(parent, 31, 31));
        let late = at(parent, &wanted, moved.drawn, moved);
        assert_eq!(late, Some(StandsIn::Finer(Some(moved))));
        assert!(late.unwrap().raises(parent, 0, 0) && late.unwrap().raises(parent, 31, 31));
        // The strip taken: its ground is the voxels', and rests.
        let late = at(parent, &wanted, moved.wanted, moved);
        let taken = VoxelBox::settled(moved.wanted);
        assert_eq!(late, Some(StandsIn::Finer(Some(taken))));
        assert!(!late.unwrap().raises(parent, 3, 0) && late.unwrap().raises(parent, 4, 0));
        // **A box opening from nothing is no strip**: over it a wanted patch
        // rests, and one drawn for its finer patches raises nothing.
        let opening = VoxelBox {
            wanted: rest.wanted,
            drawn: Hole {
                min: [-64.0, 64.0, -64.0],
                max: [64.0, 192.0, 64.0],
            },
        };
        let (near, over) = (PatchKey::new(4, 0, 0), PatchKey::new(5, 0, 0));
        let near_wanted: HashSet<PatchKey> = [near].into_iter().collect();
        assert_eq!(at(near, &near_wanted, opening.drawn, opening), None);
        let late = at(over, &near_wanted, opening.drawn, opening);
        assert_eq!(late, Some(StandsIn::Finer(Some(rest))));
        assert!((0..32).all(|j| (0..32).all(|i| !late.unwrap().raises(over, i, j))));
        // Drawn and not wanted, with nothing wanted under it: leaving.
        assert_eq!(at(PatchKey::new(5, 9, 9), &wanted, rest.drawn, rest), None);
        // Only a patch that rested may wait for the frame's budget: one that
        // stood in and is to with other quads may not, nor one that is to rest.
        assert!(starts(None, strip));
        assert!(!starts(strip, late) && !starts(strip, strip) && !starts(strip, None));
        assert!(!starts(None, None));
        // A late merge: the finer patch drawn while its parent is wanted.
        let merged: HashSet<PatchKey> = [parent].into_iter().collect();
        assert_eq!(at(beside, &merged, rest.drawn, rest), None);
    }

    /// **No quad that stands in lies inside the hole's sides** -- where the
    /// renderer leaves a quad to the voxels by its top's height, so a raised
    /// one is taken out of the picture over ground the voxels do not draw.
    /// That is what a jump of 5 km showed before the rule held: 3 to 6% of
    /// the nearest band nothing at all for one to two seconds, in 11 of 17
    /// runs of `--bench reload --away 5000`.
    ///
    /// Over every box an opening passes and every strip a move of the box
    /// gains, for every patch of levels 4 to 9 (quads of 16 to 512, wider
    /// than a strip) with ground near the box, wanted and drawn late.
    #[test]
    fn no_quad_that_stands_in_lies_inside_the_hole() {
        // Two places of the box, so that quads wider than a strip lie across
        // its sides with their middle on either side of them.
        let mut boxes = Vec::new();
        for shift in [0.0, 384.0] {
            let cube = |lo: [f64; 2], hi: [f64; 2], half: f64| Hole {
                min: [lo[0] + shift, 128.0 - half, lo[1]],
                max: [hi[0] + shift, 128.0 + half, hi[1]],
            };
            let wanted = cube([-1152.0; 2], [1152.0; 2], 640.0);
            boxes.push((VoxelBox::settled(wanted), false));
            // An opening: round the camera, four chunks further out at a
            // time, and one that has reached one side of the box only.
            for within in (64..1152).step_by(64).map(f64::from) {
                let drawn = cube([-within; 2], [within; 2], within / 2.0);
                boxes.push((VoxelBox { wanted, drawn }, false));
                let drawn = cube([-1152.0, -within], [within; 2], within / 2.0);
                boxes.push((VoxelBox { wanted, drawn }, false));
            }
            // A strip: a coarsest node on one side, or on two at once.
            for (lo, hi) in [
                ([-1024.0, -1152.0], [1152.0, 1152.0]),
                ([-1152.0, -1152.0], [1024.0, 1152.0]),
                ([-1152.0, -1024.0], [1152.0, 1152.0]),
                ([-1152.0, -1152.0], [1024.0, 1024.0]),
            ] {
                let drawn = cube(lo, hi, 640.0);
                boxes.push((VoxelBox { wanted, drawn }, true));
            }
        }
        let (mut raised, mut raised_in_a_strip) = (0, 0);
        for (voxels, is_a_strip) in boxes {
            // What the far terrain is holed at: what the voxels draw, or the
            // box they want once the strip's level-3 stand-in is there.
            for hole in [voxels.drawn, voxels.wanted] {
                for level in 4..=9 {
                    let reach = (2048 / PatchKey::new(level, 0, 0).size()).max(1) as i32;
                    for (x, z) in (-reach..reach).flat_map(|x| (-reach..reach).map(move |z| (x, z)))
                    {
                        let key = PatchKey::new(level, x, z);
                        let finer = PatchKey::new(level - 1, 2 * x, 2 * z);
                        for wanted in [key, finer] {
                            let selection: HashSet<PatchKey> = [wanted].into_iter().collect();
                            let Some(how) = stands_in(key, &selection, hole, voxels) else {
                                continue;
                            };
                            let [ox, oz] = key.origin().map(|o| o as f64);
                            let quad = key.quad() as f64;
                            for (i, j) in (0..32).flat_map(|i| (0..32).map(move |j| (i, j))) {
                                if !how.raises(key, i, j) {
                                    continue;
                                }
                                let middle =
                                    [ox + (i as f64 + 0.5) * quad, oz + (j as f64 + 0.5) * quad];
                                let inside = hole.min[0] < middle[0]
                                    && middle[0] < hole.max[0]
                                    && hole.min[2] < middle[1]
                                    && middle[1] < hole.max[2];
                                assert!(
                                    !inside,
                                    "{key:?} quad ({i}, {j}) stands in inside {hole:?} ({how:?})"
                                );
                                raised += 1;
                                raised_in_a_strip += (is_a_strip && wanted == key) as u32;
                            }
                        }
                    }
                }
            }
        }
        // It asked something: the far terrain's own ground stands in, and
        // the strip of a wanted patch does.
        assert!(raised > 100_000, "only {raised} quads stood in");
        assert!(
            raised_in_a_strip > 100,
            "only {raised_in_a_strip} in a strip"
        );
    }

    /// Measurement, not a check (#478): what a patch costs the far worker
    /// to generate (`generate`: no envelope), and what its envelope costs
    /// when the patch is to stand in (`envelope_of`: run once, by a worker,
    /// only for a patch that stands in), in milliseconds, the median of
    /// five over four patches. Before this issue's change `generate` was
    /// the sum of the two. Release only; quiet machine:
    ///
    /// ```text
    /// cargo test --release -p cubara --bin cubara envelope_cost_report -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "a measurement: prints the milliseconds a patch costs"]
    fn envelope_cost_report() {
        use std::time::Instant;
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        for level in far::FINEST_LEVEL..far::FINEST_LEVEL + 5 {
            let (mut whole, mut env) = (Vec::new(), Vec::new());
            for (x, z) in [(8, 8), (-848, 4832), (5000, -3000), (-20_000, 9000)] {
                let key = PatchKey::containing(level, x, z);
                for _ in 0..5 {
                    let t = Instant::now();
                    let patch = far::generate(&gen, key);
                    whole.push(t.elapsed().as_secs_f64() * 1e3);
                    std::hint::black_box(&patch);
                    let t = Instant::now();
                    let envelope = far::envelope_of(&gen, key);
                    env.push(t.elapsed().as_secs_f64() * 1e3);
                    std::hint::black_box(envelope);
                }
            }
            let (w, e) = (median(whole), median(env));
            println!(
                "ENVELOPE_COST level {level} (quads of {}): generate {w:.2} ms, the envelope \
                 of a patch that stands in {e:.2} ms ({:.0}% of what generate cost before)",
                far::PatchKey::new(level, 0, 0).quad(),
                100.0 * e / (w + e),
            );
        }
    }
}
